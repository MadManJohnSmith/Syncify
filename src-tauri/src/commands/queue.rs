use super::{
    load_service_credentials, resolve_qobuz_user_auth_token, DownloadPreflightStatus,
    PreflightBatchResponse, PreflightSummaryCounts, TrackPreflightResult,
};
use crate::AppState;
use serde::{Deserialize, Serialize};
use syncify_core_domain::quality::{classify_audio_tier, QualityDecisionKind, QualityPolicy};
use tauri::State;
// Queue Commands - submodule of crate::commands
//
// Persistent download queue, worker control

// ==============================================
// PERSISTENT QUEUE MANAGEMENT COMMANDS
// ==============================================

/// Queue item for frontend display
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct QueueItem {
    pub id: i64,
    pub track_id: i64,
    pub service_id: Option<i64>,
    pub service_name: Option<String>,
    pub service_track_id: Option<String>,
    pub service_album_id: Option<String>,
    pub target_title: Option<String>,
    pub target_artist: Option<String>,
    pub target_album: Option<String>,
    pub target_isrc: Option<String>,
    pub quality_preference: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    // Portada para la cola: el schema no guarda imagen en `tracks` (0073 la
    // normaliza vía album_id), así que llega de `albums.cover_art_url`.
    pub cover_art_url: Option<String>,
    pub status: String,
    pub priority: i64,
    pub progress_percent: f64,
    pub bytes_downloaded: Option<i64>,
    pub total_bytes: Option<i64>,
    pub error_message: Option<String>,
    pub last_error: Option<String>,
    pub retry_count: i64,
    pub position: Option<i64>,
    pub resumable: Option<i64>,
    pub staging_path: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub requested_quality: Option<String>,
    pub effective_quality: Option<String>,
    pub requested_format: Option<String>,
    pub effective_format: Option<String>,
    pub quality_decision: Option<String>,
    pub provider_fallback_used: Option<i64>,
    pub quality_fallback_used: Option<i64>,
    pub decision_reason: Option<String>,
    /// #737: quién entregó (fila o libro de entregas) y de dónde venía.
    pub effective_service: Option<String>,
    pub original_service: Option<String>,
    /// #736: el fichero verificado de una fila completada (libro de entregas).
    pub file_format: Option<String>,
    pub bit_depth: Option<i64>,
    pub sample_rate: Option<i64>,
    /// #766: clase estable del fallo (`worker::failure_class_for`). La UI elige
    /// con ella el mensaje y la acción; no adivina por el texto.
    pub failure_class: Option<String>,
    /// Raw JSON column `download_queue.failure_detail`; parsed into `failure_detail` after fetch.
    #[serde(skip)]
    #[sqlx(rename = "failure_detail", default)]
    pub failure_detail_json: Option<String>,
    /// Structured, plain-language failure detail payload for the UI.
    #[sqlx(skip)]
    pub failure_detail: Option<crate::worker::FailureDetail>,
    pub job_id: Option<i64>,
    pub resolved_account_id: Option<i64>,
    /// Reintento automático programado, si lo hay.
    pub next_attempt_at: Option<String>,
    /// Álbum pedido o, en filas de job (sin `target_album`), el de la pista.
    pub album: Option<String>,
    /// D-29: el fichero entregado ya no está (`downloads.missing_since`).
    #[sqlx(default)]
    pub missing_since: Option<String>,
    /// D-04: por qué el worker no puede reclamar la fila (`auth` o
    /// `provider_down`). No sale de la BD: se calcula al leer.
    #[sqlx(default)]
    pub blocked_reason: Option<String>,
}

/// Canonical normalization for download_queue quality_preference CHECK constraint
/// Valid values allowed by SQLite CHECK constraint: 'hires', 'lossless', 'high', 'any', or NULL
pub fn normalize_quality_preference(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }

    match s.to_ascii_lowercase().as_str() {
        "hires" | "hi_res" | "hi-res" | "hi_res_lossless" | "hires_lossless" | "flac_hires"
        | "flac_24" => Some("hires".to_string()),
        "lossless" | "cd" | "flac" | "flac_16" => Some("lossless".to_string()),
        "high" | "320" | "320kbps" | "aac" | "mp3" | "lossy" | "standard" | "low" | "medium"
        | "ogg" => Some("high".to_string()),
        "any" | "best" | "auto" => Some("any".to_string()),
        unknown => {
            tracing::warn!(
                raw_quality = %unknown,
                "Unknown quality preference string encountered, degrading safely to NULL/None for DB CHECK constraint"
            );
            None
        }
    }
}

/// Helper normalization strictly tailored for `download_queue` CHECK constraint:
/// `CHECK(quality_preference IN ('hires', 'lossless', 'high', 'any') OR quality_preference IS NULL)`
pub fn normalize_queue_quality_preference(raw: Option<String>) -> Option<String> {
    raw.map(|q| {
        let lower = q.trim().to_lowercase();
        match lower.as_str() {
            "hires" | "hi_res" | "hi-res" | "flac_24" => "hires".to_string(),
            "lossless" | "flac" | "flac_16" | "cd" => "lossless".to_string(),
            "lossy" | "high" | "standard" | "low" | "medium" | "mp3" | "aac" | "ogg" => {
                "high".to_string()
            }
            "any" => "any".to_string(),
            _ => "any".to_string(),
        }
    })
}

/// Match result from preventive queue guardrail
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueGuardrailMatch {
    AlreadyDownloaded {
        track_id: i64,
        file_path: String,
    },
    AlreadyQueued {
        queue_id: i64,
        track_id: i64,
        status: String,
    },
}

/// Un fallo de lectura no es «no hay filas»: tomarlo así volvía a encolar pistas
/// ya descargadas o las daba por «sin proveedor».
fn preflight_read_error(error: sqlx::Error) -> String {
    format!("Could not read the library to check the download: {error}")
}

/// Guardrail preventivo en cola (Mitiga C3):
/// Verifica si ya existe una pista descargada (en `downloads`) o encolada
/// (en `download_queue` con status NOT IN ('cancelled', 'failed')) con:
/// 1. El mismo track_id
/// 2. El mismo ISRC (comparando UPPER y sin guiones)
/// 3. O la misma firma canónica: LOWER(title) + mismo artista principal + |Δdur| <= 2000 ms.
///
/// Sin calidad pedida, cualquier fichero existente bloquea. Para comparar la
/// calidad existente con la pedida usa [`check_queue_guardrail_for_quality`].
pub async fn check_queue_guardrail(
    db: &crate::DbPool,
    candidate_track_id: i64,
    fallback_title: Option<&str>,
    fallback_artist: Option<&str>,
    fallback_isrc: Option<&str>,
) -> Result<Option<QueueGuardrailMatch>, sqlx::Error> {
    check_queue_guardrail_for_quality(
        db,
        candidate_track_id,
        fallback_title,
        fallback_artist,
        fallback_isrc,
        None,
    )
    .await
}

/// Nivel pedido por una preferencia de calidad de cola. `any` o una
/// preferencia desconocida no piden nivel: cualquier fichero la satisface.
fn requested_audio_tier(raw: Option<&str>) -> Option<syncify_core_domain::quality::AudioTier> {
    use syncify_core_domain::quality::AudioTier;
    match normalize_quality_preference(raw)?.as_str() {
        "hires" => Some(AudioTier::HiRes),
        "lossless" => Some(AudioTier::Lossless),
        "high" => Some(AudioTier::Lossy),
        _ => None,
    }
}

/// Nivel del fichero descargado según el ledger. Sin formato ni profundidad
/// se mira la extensión; si sigue siendo ambiguo (`.m4a`) devuelve `None` y el
/// fichero no se trata como mejorable.
fn existing_audio_tier(
    file_format: Option<&str>,
    bit_depth: Option<i64>,
    sample_rate: Option<i64>,
    file_path: &str,
) -> Option<syncify_core_domain::quality::AudioTier> {
    let extension = std::path::Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_uppercase());
    let codec = file_format
        .map(str::to_string)
        .filter(|fmt| !fmt.trim().is_empty())
        .or_else(|| match extension.as_deref() {
            Some("FLAC" | "WAV" | "AIFF" | "AIF" | "APE" | "MP3" | "OGG" | "OPUS" | "AAC") => {
                extension.clone()
            }
            _ => None,
        });
    if codec.is_none() && bit_depth.is_none() {
        return None;
    }
    Some(classify_audio_tier(
        bit_depth.map(|v| v as i32),
        sample_rate.map(|v| v as i32),
        None,
        codec.as_deref(),
    ))
}

/// Guardrail C3 con mejora de calidad (#459): un fichero por `track_id`.
///
/// Si el fichero existente ya alcanza `requested_quality` se omite
/// (`AlreadyDownloaded`). Si es peor, la petición es una mejora: el fichero no
/// bloquea y la fila `complete` que lo produjo tampoco cuenta como encolada.
/// Una mejora a un nivel que ya se pidió y no se obtuvo (una fila `complete`
/// de esa pista con preferencia igual o mayor) se omite, para que un
/// proveedor que no la sirve no re-descargue la pista en cada pasada.
pub async fn check_queue_guardrail_for_quality(
    db: &crate::DbPool,
    candidate_track_id: i64,
    fallback_title: Option<&str>,
    fallback_artist: Option<&str>,
    fallback_isrc: Option<&str>,
    requested_quality: Option<&str>,
) -> Result<Option<QueueGuardrailMatch>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct TrackMeta {
        title: Option<String>,
        duration_ms: Option<i64>,
        isrc: Option<String>,
        primary_artist_id: Option<i64>,
        primary_artist_name: Option<String>,
    }

    let meta: Option<TrackMeta> = sqlx::query_as(
        r#"
        SELECT t.title,
               t.duration_ms,
               t.isrc,
               (SELECT ta.artist_id FROM track_artists ta WHERE ta.track_id = t.id ORDER BY CASE ta.role WHEN 'primary' THEN 1 WHEN 'main' THEN 2 ELSE 3 END, ta.artist_id ASC LIMIT 1) as primary_artist_id,
               (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id ORDER BY CASE ta.role WHEN 'primary' THEN 1 WHEN 'main' THEN 2 ELSE 3 END, ta.artist_id ASC LIMIT 1) as primary_artist_name
        FROM tracks t
        WHERE t.id = ?
        "#
    )
    .bind(candidate_track_id)
    .fetch_optional(db)
    .await?;

    let (t_title, t_dur, t_isrc, t_art_id, t_art_name) = match meta {
        Some(m) => (
            m.title.or_else(|| fallback_title.map(|s| s.to_string())),
            m.duration_ms,
            m.isrc.or_else(|| fallback_isrc.map(|s| s.to_string())),
            m.primary_artist_id,
            m.primary_artist_name
                .or_else(|| fallback_artist.map(|s| s.to_string())),
        ),
        None => (
            fallback_title.map(|s| s.to_string()),
            None,
            fallback_isrc.map(|s| s.to_string()),
            None,
            fallback_artist.map(|s| s.to_string()),
        ),
    };

    // A recording signature is not an edition identity. Only the concrete track
    // can block this enqueue; ISRC/title/duration may be shared by two releases.
    let _recording_hint = (
        t_title,
        t_dur,
        t_isrc,
        t_art_id,
        t_art_name,
        fallback_artist,
        fallback_isrc,
    );
    let norm_isrc = None::<String>;
    let norm_title = None::<String>;
    let norm_artist = None::<String>;
    let t_dur = None::<i64>;
    let t_art_id = None::<i64>;

    // A download row may outlive its file; check every equivalent row before skipping.
    #[allow(clippy::type_complexity)]
    let dl_matches: Vec<(i64, String, Option<String>, Option<i64>, Option<i64>)> = sqlx::query_as(
        r#"
        SELECT COALESCE(d.track_id, 0), d.file_path, d.file_format, d.bit_depth, d.sample_rate
        FROM downloads d
        LEFT JOIN tracks t ON t.id = d.track_id
        WHERE d.file_path IS NOT NULL AND TRIM(d.file_path) != ''
          AND (
              d.track_id = ?1
              OR (?2 IS NOT NULL AND t.isrc IS NOT NULL AND REPLACE(UPPER(t.isrc), '-', '') = ?2)
              OR (
                  ?3 IS NOT NULL AND ?4 IS NOT NULL AND ?4 > 0
                  AND t.title IS NOT NULL AND LOWER(TRIM(t.title)) = ?3
                  AND t.duration_ms IS NOT NULL AND t.duration_ms > 0
                  AND ABS(t.duration_ms - ?4) <= 2000
                  AND (
                      (?5 IS NOT NULL AND EXISTS (
                          SELECT 1 FROM track_artists ta
                          WHERE ta.track_id = t.id AND ta.artist_id = ?5
                      ))
                      OR (?6 IS NOT NULL AND EXISTS (
                          SELECT 1 FROM track_artists ta
                          JOIN artists a ON a.id = ta.artist_id
                          WHERE ta.track_id = t.id AND LOWER(TRIM(a.name)) = ?6
                      ))
                  )
              )
          )
        "#,
    )
    .bind(candidate_track_id)
    .bind(&norm_isrc)
    .bind(&norm_title)
    .bind(t_dur)
    .bind(t_art_id)
    .bind(&norm_artist)
    .fetch_all(db)
    .await?;

    let requested_tier = requested_audio_tier(requested_quality);
    for (matched_track_id, file_path, file_format, bit_depth, sample_rate) in dl_matches {
        match tokio::fs::metadata(&file_path).await {
            Ok(metadata) if metadata.is_file() => {
                let existing_tier =
                    existing_audio_tier(file_format.as_deref(), bit_depth, sample_rate, &file_path);
                let is_upgrade = match (requested_tier, existing_tier) {
                    (Some(requested), Some(existing)) => {
                        requested > existing
                            && !upgrade_already_attempted(db, matched_track_id, requested).await?
                    }
                    _ => false,
                };
                if is_upgrade {
                    continue;
                }
                return Ok(Some(QueueGuardrailMatch::AlreadyDownloaded {
                    track_id: matched_track_id,
                    file_path,
                }));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(sqlx::Error::Io(error)),
        }
    }

    // 2. Check if already active in download queue (status not failed/cancelled).
    // #828: una fila `complete` nunca cuenta como encolada. Si llegamos aquí
    // sin un fichero existente que la respalde (carpeta borrada, o una mejora
    // de calidad pedida), reutilizarla saltaría la descarga en silencio.
    let q_match: Option<(i64, i64, String)> = sqlx::query_as(
        r#"
        SELECT dq.id, dq.track_id, dq.status
        FROM download_queue dq
        LEFT JOIN tracks t ON t.id = dq.track_id
        WHERE dq.status NOT IN ('cancelled', 'failed')
          AND dq.status != 'complete'
          AND (
              dq.track_id = ?1
              OR (
                  ?2 IS NOT NULL AND (
                      (dq.target_isrc IS NOT NULL AND REPLACE(UPPER(dq.target_isrc), '-', '') = ?2)
                      OR (t.isrc IS NOT NULL AND REPLACE(UPPER(t.isrc), '-', '') = ?2)
                  )
              )
              OR (
                  ?3 IS NOT NULL AND ?4 IS NOT NULL AND ?4 > 0
                  AND (
                      (t.title IS NOT NULL AND LOWER(TRIM(t.title)) = ?3)
                      OR (dq.target_title IS NOT NULL AND LOWER(TRIM(dq.target_title)) = ?3)
                  )
                  AND t.duration_ms IS NOT NULL AND t.duration_ms > 0
                  AND ABS(t.duration_ms - ?4) <= 2000
                  AND (
                      (?5 IS NOT NULL AND EXISTS (
                          SELECT 1 FROM track_artists ta
                          WHERE ta.track_id = dq.track_id AND ta.artist_id = ?5
                      ))
                      OR (?6 IS NOT NULL AND (
                          (dq.target_artist IS NOT NULL AND LOWER(TRIM(dq.target_artist)) = ?6)
                          OR EXISTS (
                              SELECT 1 FROM track_artists ta
                              JOIN artists a ON a.id = ta.artist_id
                              WHERE ta.track_id = dq.track_id AND LOWER(TRIM(a.name)) = ?6
                          )
                      ))
                  )
              )
          )
        ORDER BY dq.id DESC
        LIMIT 1
        "#,
    )
    .bind(candidate_track_id)
    .bind(&norm_isrc)
    .bind(&norm_title)
    .bind(t_dur)
    .bind(t_art_id)
    .bind(&norm_artist)
    .fetch_optional(db)
    .await?;

    if let Some((queue_id, matched_track_id, status)) = q_match {
        return Ok(Some(QueueGuardrailMatch::AlreadyQueued {
            queue_id,
            track_id: matched_track_id,
            status,
        }));
    }

    Ok(None)
}

/// Una fila `complete` de la pista que ya pidió `requested` o más: esa
/// calidad se intentó y el proveedor entregó menos.
async fn upgrade_already_attempted(
    db: &crate::DbPool,
    track_id: i64,
    requested: syncify_core_domain::quality::AudioTier,
) -> Result<bool, sqlx::Error> {
    let preferences: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT quality_preference FROM download_queue WHERE track_id = ? AND status = 'complete'",
    )
    .bind(track_id)
    .fetch_all(db)
    .await?;
    Ok(preferences
        .iter()
        .filter_map(|preference| requested_audio_tier(preference.as_deref()))
        .any(|attempted| attempted >= requested))
}

/// Perform add a track to the download queue with source identity locking
pub async fn perform_add_to_queue(
    db: &crate::DbPool,
    track_id: i64,
    priority: Option<i64>,
    quality_preference: Option<String>,
    quality: Option<String>,
    service_id: Option<i64>,
    service_name: Option<String>,
    service: Option<String>,
    service_track_id: Option<String>,
    service_album_id: Option<String>,
    target_title: Option<String>,
    target_artist: Option<String>,
    target_album: Option<String>,
    target_isrc: Option<String>,
    smart_studio_origin: Option<bool>,
    allow_fallback: Option<bool>,
    _output_dir: Option<String>,
    job_id: Option<i64>,
) -> Result<i64, String> {
    perform_add_to_queue_inner(
        db,
        track_id,
        priority,
        quality_preference,
        quality,
        service_id,
        service_name,
        service,
        service_track_id,
        service_album_id,
        target_title,
        target_artist,
        target_album,
        target_isrc,
        smart_studio_origin,
        allow_fallback,
        _output_dir,
        job_id,
        false,
    )
    .await
}

/// Implementación común del encolado. `force_redownload` omite el guardrail
/// C3 de «ya descargado»: una re-descarga forzada conserva la fila y el
/// fichero anteriores hasta que la entrega nueva se promueva (#563).
async fn perform_add_to_queue_inner(
    db: &crate::DbPool,
    track_id: i64,
    priority: Option<i64>,
    quality_preference: Option<String>,
    quality: Option<String>,
    service_id: Option<i64>,
    service_name: Option<String>,
    service: Option<String>,
    service_track_id: Option<String>,
    service_album_id: Option<String>,
    target_title: Option<String>,
    target_artist: Option<String>,
    target_album: Option<String>,
    target_isrc: Option<String>,
    smart_studio_origin: Option<bool>,
    allow_fallback: Option<bool>,
    _output_dir: Option<String>,
    job_id: Option<i64>,
    force_redownload: bool,
) -> Result<i64, String> {
    let eff_quality = normalize_quality_preference(quality_preference.or(quality).as_deref());
    let eff_service = service_name.or(service).and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed == "all" || trimmed == "local" {
            None
        } else {
            Some(trimmed.to_string())
        }
    });
    let passed_service_track_id = service_track_id.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });

    tracing::info!(
        "perform_add_to_queue called: track_id={}, service={:?}, service_track_id={:?}, target_title={:?}, quality={:?}",
        track_id, eff_service, passed_service_track_id, target_title, eff_quality
    );

    // Guardrail C3: Check if already downloaded or in queue via ISRC (NOCASE) or canonical signature.
    // #459: a better requested quality than the file on disk is an upgrade, not a duplicate.
    // Una re-descarga forzada no reutiliza la fila anterior: el worker la
    // reemplaza al promover la entrega nueva (#563).
    if !force_redownload {
        match check_queue_guardrail_for_quality(
            db,
            track_id,
            target_title.as_deref(),
            target_artist.as_deref(),
            target_isrc.as_deref(),
            eff_quality.as_deref(),
        )
        .await
        {
            Ok(Some(QueueGuardrailMatch::AlreadyQueued { queue_id, .. })) => {
                tracing::info!(
                "[perform_add_to_queue] Track {} already in download queue (queue_id: {}); reusing",
                track_id,
                queue_id
            );
                return Ok(queue_id);
            }
            Ok(Some(QueueGuardrailMatch::AlreadyDownloaded {
                track_id: dl_track_id,
                ..
            })) => {
                tracing::info!(
                "[perform_add_to_queue] Track {} already downloaded (dl track_id: {}); reusing/aborting redundant enqueue",
                track_id,
                dl_track_id
            );
                if let Ok(Some((q_id,))) = sqlx::query_as::<_, (i64,)>(
                    "SELECT id FROM download_queue WHERE track_id = ? ORDER BY id DESC LIMIT 1",
                )
                .bind(dl_track_id)
                .fetch_optional(db)
                .await
                {
                    return Ok(q_id);
                }
                return Err(format!(
                    "AlreadyDownloaded: Track {} is already downloaded (matched track {})",
                    track_id, dl_track_id
                ));
            }
            Ok(None) => {}
            // Sin esta lectura no se sabe si ya está descargada: encolarla
            // podría bajarla otra vez.
            Err(e) => return Err(preflight_read_error(e)),
        }
    }

    // #891: dos clics en «Download again» son la misma petición.
    if force_redownload {
        let same_request: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM download_queue WHERE track_id = ? \
             AND status IN ('queued', 'downloading') AND quality_preference IS ? \
             AND (? IS NULL OR LOWER(service_name) = LOWER(?)) ORDER BY id DESC LIMIT 1",
        )
        .bind(track_id)
        .bind(normalize_queue_quality_preference(eff_quality.clone()))
        .bind(&eff_service)
        .bind(&eff_service)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        if let Some(queue_id) = same_request {
            return Ok(queue_id);
        }
    }

    // Resolve source identity
    let (
        final_service_id,
        final_service_name,
        final_service_track_id,
        final_service_album_id,
        final_quality,
    ) = if let (Some(srv), Some(strk_id)) = (&eff_service, &passed_service_track_id) {
        // Explicit service and service_track_id provided
        let s_id = if let Some(sid) = service_id {
            sid
        } else {
            let s_id_opt: Option<(i64,)> = sqlx::query_as("SELECT id FROM services WHERE name = ?")
                .bind(srv)
                .fetch_optional(db)
                .await
                .map_err(|e| e.to_string())?;
            s_id_opt.map(|r| r.0).unwrap_or(0)
        };
        (
            s_id,
            srv.clone(),
            strk_id.clone(),
            service_album_id,
            eff_quality.clone(),
        )
    } else {
        // Query candidate sources from track_sources for this track
        #[derive(sqlx::FromRow)]
        struct CandidateSourceRow {
            service_id: i64,
            service_name: String,
            service_track_id: Option<String>,
            format: Option<String>,
            bit_depth: Option<i64>,
            sample_rate: Option<i64>,
            quality_score: Option<i64>,
            available: i64,
            active_accounts: i64,
        }

        let raw_candidates: Vec<CandidateSourceRow> = sqlx::query_as(
                r#"
                SELECT ts.service_id, s.name as service_name, ts.service_track_id,
                       ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
                       COALESCE(ts.available, 1) as available,
                       (SELECT COUNT(*) FROM accounts a WHERE a.service_id = ts.service_id AND a.is_active = 1) as active_accounts
                FROM track_sources ts
                JOIN services s ON s.id = ts.service_id
                WHERE ts.track_id = ?
                "#
            )
            .bind(track_id)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;

        if raw_candidates.is_empty() {
            return Err(format!(
                "SourceIdentityMissing: No track_sources available for track {}",
                track_id
            ));
        }

        // Filter valid candidate sources: non-empty service_track_id and available == 1
        let valid_candidates: Vec<CandidateSourceRow> = raw_candidates
            .into_iter()
            .filter(|c| {
                c.available == 1
                    && c.service_track_id
                        .as_deref()
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
            })
            .collect();

        if valid_candidates.is_empty() {
            return Err(format!(
                "SourceIdentityMissing: Track {} has sources but missing valid service_track_id",
                track_id
            ));
        }

        // If a specific service was requested
        let chosen_candidate: CandidateSourceRow = if let Some(ref requested_service) = eff_service
        {
            let mut matching: Vec<CandidateSourceRow> = valid_candidates
                .into_iter()
                .filter(|c| c.service_name.eq_ignore_ascii_case(requested_service))
                .collect();

            if matching.is_empty() {
                return Err(format!(
                        "SourceIdentityMissing: No locked source available for track {} on service '{}'",
                        track_id, requested_service
                    ));
            }

            if matching.len() == 1 {
                matching.remove(0)
            } else {
                matching.sort_by(|a, b| {
                    b.active_accounts
                        .cmp(&a.active_accounts)
                        .then_with(|| {
                            b.quality_score
                                .unwrap_or(0)
                                .cmp(&a.quality_score.unwrap_or(0))
                        })
                        .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
                });
                matching.remove(0)
            }
        } else {
            // No specific service requested
            // A4: guarded by len()==1 — next() is total here; kept without unwrap_or
            // fallback because no synthetic CandidateSourceRow may be invented.
            if valid_candidates.len() == 1 {
                valid_candidates.into_iter().next().unwrap()
            } else {
                // Multiple candidates across services
                // 1. Check active accounts
                let mut with_active: Vec<CandidateSourceRow> = valid_candidates
                    .into_iter()
                    .filter(|c| c.active_accounts > 0)
                    .collect();

                if with_active.len() == 1 {
                    with_active.remove(0)
                } else if with_active.len() > 1 {
                    // Check if track has a specific source locked on tracks table (e.g. qobuz_id)
                    let track_qobuz: Option<(Option<String>,)> =
                        sqlx::query_as("SELECT qobuz_id FROM tracks WHERE id = ?")
                            .bind(track_id)
                            .fetch_optional(db)
                            .await
                            .map_err(preflight_read_error)?;

                    let mut found_exact_pos = None;
                    if let Some((Some(ref qid),)) = track_qobuz {
                        if !qid.trim().is_empty() {
                            found_exact_pos = with_active.iter().position(|c| {
                                c.service_name == "qobuz"
                                    && c.service_track_id.as_deref() == Some(qid.as_str())
                            });
                        }
                    }

                    if let Some(pos) = found_exact_pos {
                        with_active.remove(pos)
                    } else {
                        // Sort with_active by service_preferences priority, then quality
                        let svc_prefs: std::collections::HashMap<String, i64> =
                            sqlx::query_as::<_, (String, i64)>(
                                "SELECT service_name, priority FROM service_preferences",
                            )
                            .fetch_all(db)
                            .await
                            .map_err(preflight_read_error)?
                            .into_iter()
                            .collect();

                        with_active.sort_by(|a, b| {
                            let prio_a =
                                svc_prefs.get(&a.service_name).copied().unwrap_or_else(|| {
                                    if a.service_name == "qobuz" {
                                        1
                                    } else if a.service_name == "tidal" {
                                        2
                                    } else {
                                        99
                                    }
                                });
                            let prio_b =
                                svc_prefs.get(&b.service_name).copied().unwrap_or_else(|| {
                                    if b.service_name == "qobuz" {
                                        1
                                    } else if b.service_name == "tidal" {
                                        2
                                    } else {
                                        99
                                    }
                                });
                            prio_a
                                .cmp(&prio_b)
                                .then_with(|| {
                                    b.quality_score
                                        .unwrap_or(0)
                                        .cmp(&a.quality_score.unwrap_or(0))
                                })
                                .then_with(|| {
                                    b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0))
                                })
                        });
                        with_active.remove(0)
                    }
                } else {
                    // with_active is empty (no active accounts configured), but multiple sources exist
                    // Sort by priority and return top candidate
                    let svc_prefs: std::collections::HashMap<String, i64> =
                        sqlx::query_as::<_, (String, i64)>(
                            "SELECT service_name, priority FROM service_preferences",
                        )
                        .fetch_all(db)
                        .await
                        .map_err(preflight_read_error)?
                        .into_iter()
                        .collect();

                    let mut all_candidates: Vec<CandidateSourceRow> = sqlx::query_as(
                            r#"
                            SELECT ts.service_id, s.name as service_name, ts.service_track_id,
                                   ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
                                   COALESCE(ts.available, 1) as available,
                                   0 as active_accounts
                            FROM track_sources ts
                            JOIN services s ON s.id = ts.service_id
                            WHERE ts.track_id = ? AND ts.available = 1 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''
                            "#
                        )
                        .bind(track_id)
                        .fetch_all(db)
                        .await
.map_err(preflight_read_error)?;

                    if all_candidates.is_empty() {
                        return Err(format!(
                            "SourceIdentityMissing: No valid track_sources available for track {}",
                            track_id
                        ));
                    }

                    all_candidates.sort_by(|a, b| {
                        let prio_a = svc_prefs.get(&a.service_name).copied().unwrap_or_else(|| {
                            if a.service_name == "qobuz" {
                                1
                            } else if a.service_name == "tidal" {
                                2
                            } else {
                                99
                            }
                        });
                        let prio_b = svc_prefs.get(&b.service_name).copied().unwrap_or_else(|| {
                            if b.service_name == "qobuz" {
                                1
                            } else if b.service_name == "tidal" {
                                2
                            } else {
                                99
                            }
                        });
                        prio_a
                            .cmp(&prio_b)
                            .then_with(|| {
                                b.quality_score
                                    .unwrap_or(0)
                                    .cmp(&a.quality_score.unwrap_or(0))
                            })
                            .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
                    });
                    all_candidates.remove(0)
                }
            }
        };

        let resolved_quality = eff_quality.or_else(|| {
            let tier = classify_audio_tier(
                chosen_candidate.bit_depth.map(|v| v as i32),
                chosen_candidate.sample_rate.map(|v| v as i32),
                None,
                chosen_candidate.format.as_deref(),
            );
            let tier_str = match tier.as_str() {
                "lossy" => "high",
                other => other,
            };
            Some(tier_str.to_string())
        });

        (
            chosen_candidate.service_id,
            chosen_candidate.service_name,
            chosen_candidate.service_track_id.unwrap_or_default(),
            service_album_id,
            resolved_quality,
        )
    };

    // Resolve metadata if not fully passed
    let (t_title, t_artist, t_album, t_isrc) = if target_title.is_some() && target_artist.is_some()
    {
        (target_title, target_artist, target_album, target_isrc)
    } else {
        let meta: Option<(String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            r#"
            SELECT t.title,
                   (SELECT GROUP_CONCAT(ar.name, ', ') FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = t.id) as artist,
                   alb.title as album,
                   t.isrc
            FROM tracks t
            LEFT JOIN albums alb ON alb.id = t.album_id
            WHERE t.id = ?
            "#
        )
        .bind(track_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        if let Some((t, a, alb, isrc)) = meta {
            (
                target_title.or(Some(t)),
                target_artist.or(a),
                target_album.or(alb),
                target_isrc.or(isrc),
            )
        } else {
            (target_title, target_artist, target_album, target_isrc)
        }
    };

    // Get maximum existing position to append to end
    let max_pos: Option<(i64,)> = sqlx::query_as(
        "SELECT COALESCE(MAX(position), 0) FROM download_queue WHERE status = 'queued'",
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);
    let next_pos = max_pos.map(|(p,)| p + 1).unwrap_or(0);

    let final_quality_normalized = normalize_queue_quality_preference(final_quality);

    let id_result: Result<i64, String> = sqlx::query_scalar(
        r#"INSERT INTO download_queue (
            track_id, priority, quality_preference, status, progress_percent, retry_count, position, resumable,
            service_id, service_name, service_track_id, service_album_id,
            target_title, target_artist, target_album, target_isrc,
            smart_studio_origin, allow_fallback, job_id,
            created_at
           )
           VALUES (?, ?, ?, 'queued', 0.0, 0, ?, 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP) RETURNING id"#
    )
    .bind(track_id)
    .bind(priority.unwrap_or(50))
    .bind(final_quality_normalized)
    .bind(next_pos)
    .bind(final_service_id)
    .bind(final_service_name)
    .bind(final_service_track_id)
    .bind(final_service_album_id)
    .bind(t_title)
    .bind(t_artist)
    .bind(t_album)
    .bind(t_isrc)
    .bind(smart_studio_origin.unwrap_or(false) as i64)
    .bind(allow_fallback.unwrap_or(true) as i64)
    .bind(job_id)
    .fetch_one(db)
    .await
    .map_err(|error| error.to_string());
    // #604: un bloqueo por contención con el sync sale a la UI como aviso
    // claro, nunca como el código SQLite crudo.
    let id: i64 = match id_result {
        Ok(id) => id,
        Err(error) => return Err(crate::db::friendly_db_create_job_error_message(db, &error).await),
    };

    Ok(id)
}

/// Input item for transactional bulk enqueue via [`perform_add_to_queue_batch`].
#[derive(Debug, Clone)]
pub struct BulkQueueEnqueueItem {
    pub track_id: i64,
    pub priority: Option<i64>,
    pub quality_preference: Option<String>,
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
    pub service_album_id: Option<String>,
    pub target_title: Option<String>,
    pub target_artist: Option<String>,
    pub target_album: Option<String>,
    pub target_isrc: Option<String>,
    pub smart_studio_origin: Option<bool>,
    pub allow_fallback: Option<bool>,
    pub job_id: Option<i64>,
}

/// Outcome for an individual item processed by [`perform_add_to_queue_batch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkQueueEnqueueOutcome {
    pub queue_id: i64,
    pub already_queued: bool,
}

/// Inserts a batch of preflight-eligible tracks into `download_queue` inside a
/// single `BEGIN IMMEDIATE` transaction.
///
/// Reads `COALESCE(MAX(position), 0)` once, increments `position` sequentially
/// per inserted row and skips the per-track `check_queue_guardrail_for_quality`
/// SQL calls. Active rows are read again inside the transaction: the preflight
/// may have waited on catalogue searches, and an overlapping request can have
/// queued the same tracks meanwhile. Only the concrete track deduplicates; two
/// editions may share an ISRC.
pub async fn perform_add_to_queue_batch(
    db: &crate::DbPool,
    items: &[BulkQueueEnqueueItem],
) -> Result<Vec<Result<BulkQueueEnqueueOutcome, String>>, String> {
    if items.is_empty() {
        return Ok(Vec::new());
    }

    let mut tx = match db.begin_with("BEGIN IMMEDIATE").await {
        Ok(tx) => tx,
        Err(error) => {
            return Err(
                crate::db::friendly_db_create_job_error_message(db, &error.to_string()).await,
            );
        }
    };

    let max_pos: Option<(i64,)> = sqlx::query_as(
        "SELECT COALESCE(MAX(position), 0) FROM download_queue WHERE status = 'queued'",
    )
    .fetch_optional(&mut *tx)
    .await
    .unwrap_or(None);
    let mut next_pos = max_pos.map(|(p,)| p + 1).unwrap_or(0);

    let mut seen_track_ids = std::collections::HashMap::<i64, i64>::with_capacity(items.len());
    for chunk in items.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
        let mut qb = sqlx::QueryBuilder::new(
            "SELECT track_id, MAX(id) FROM download_queue \
             WHERE status NOT IN ('cancelled', 'failed', 'complete') AND track_id IN (",
        );
        let mut sep = qb.separated(", ");
        for item in chunk {
            sep.push_bind(item.track_id);
        }
        qb.push(") GROUP BY track_id");
        let active: Vec<(i64, i64)> = qb
            .build_query_as()
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        seen_track_ids.extend(active);
    }
    let mut outcomes = Vec::with_capacity(items.len());

    for item in items {
        if let Some(&existing_queue_id) = seen_track_ids.get(&item.track_id) {
            outcomes.push(Ok(BulkQueueEnqueueOutcome {
                queue_id: existing_queue_id,
                already_queued: true,
            }));
            continue;
        }

        let eff_quality = normalize_quality_preference(item.quality_preference.as_deref());
        let final_quality_normalized = normalize_queue_quality_preference(eff_quality);

        let id_result: Result<i64, String> = sqlx::query_scalar(
            r#"INSERT INTO download_queue (
                track_id, priority, quality_preference, status, progress_percent, retry_count, position, resumable,
                service_id, service_name, service_track_id, service_album_id,
                target_title, target_artist, target_album, target_isrc,
                smart_studio_origin, allow_fallback, job_id,
                created_at
               )
               VALUES (?1, ?2, ?3, 'queued', 0.0, 0, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                       COALESCE(?12, CASE WHEN ?10 IS NULL THEN (SELECT isrc FROM tracks WHERE id = ?1) END),
                       ?13, ?14, ?15, CURRENT_TIMESTAMP) RETURNING id"#
        )
        .bind(item.track_id)
        .bind(item.priority.unwrap_or(50))
        .bind(final_quality_normalized)
        .bind(next_pos)
        .bind(item.service_id)
        .bind(&item.service_name)
        .bind(&item.service_track_id)
        .bind(&item.service_album_id)
        .bind(&item.target_title)
        .bind(&item.target_artist)
        .bind(&item.target_album)
        .bind(&item.target_isrc)
        .bind(item.smart_studio_origin.unwrap_or(false) as i64)
        .bind(item.allow_fallback.unwrap_or(true) as i64)
        .bind(item.job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| error.to_string());

        match id_result {
            Ok(queue_id) => {
                next_pos += 1;
                seen_track_ids.insert(item.track_id, queue_id);
                outcomes.push(Ok(BulkQueueEnqueueOutcome {
                    queue_id,
                    already_queued: false,
                }));
            }
            Err(error) => {
                outcomes.push(Err(error));
            }
        }
    }

    if let Err(error) = tx.commit().await {
        return Err(crate::db::friendly_db_create_job_error_message(db, &error.to_string()).await);
    }

    Ok(outcomes)
}

/// `LOWER(TRIM(x))` as SQLite computes it: ASCII case only, spaces only. Folding
/// more here would miss titles such as "ÉXITO", which SQLite leaves accented.
fn sqlite_lower_trim(value: &str) -> String {
    value.trim_matches(' ').to_ascii_lowercase()
}

/// Chunk size for SQLite `IN (...)` batch queries (well below SQLite's bind limit).
pub(crate) const PREFLIGHT_SQL_CHUNK_SIZE: usize = 500;
/// Maximum concurrent live catalog HTTP lookups per batch preflight call.
pub(crate) const BATCH_LIVE_RESOLUTION_CONCURRENCY: usize = 5;

// ==============================================
// ==============================================
// PREFLIGHT DOWNLOADABILITY & SAFE BATCH (S138A)
// ==============================================

/// Evaluates a single track's downloadability status without downloading audio
///
/// S197: thin public wrapper kept signature-compatible with all existing callers;
/// the actual body lives in [`evaluate_track_preflight_inner`] so the last-resort
/// live ISRC resolution can re-run the untouched pipeline exactly once.
pub async fn evaluate_track_preflight(
    db: &crate::DbPool,
    track_id: i64,
    requested_service: Option<&str>,
    requested_quality: Option<&str>,
    strict_quality: bool,
    allow_fallback: bool,
) -> Result<TrackPreflightResult, String> {
    evaluate_track_preflight_inner(
        db,
        track_id,
        requested_service,
        requested_quality,
        strict_quality,
        allow_fallback,
        true,
    )
    .await
}

/// Internal body of [`evaluate_track_preflight`] (S197).
///
/// `allow_live_resolution` permits exactly one live-resolution round: after
/// a live hit is persisted into `track_sources`, the caller re-enters with
/// `false`, guaranteeing termination while letting the pre-existing steps
/// (candidates, QualityPolicy, statuses) decide with zero behavior change.
#[allow(clippy::too_many_arguments)]
async fn evaluate_track_preflight_inner(
    db: &crate::DbPool,
    track_id: i64,
    requested_service: Option<&str>,
    requested_quality: Option<&str>,
    strict_quality: bool,
    allow_fallback: bool,
    allow_live_resolution: bool,
) -> Result<TrackPreflightResult, String> {
    // 1. Fetch metadata for track
    #[derive(sqlx::FromRow)]
    struct TrackMeta {
        title: String,
        artist: Option<String>,
        album: Option<String>,
        isrc: Option<String>,
        musicbrainz_id: Option<String>,
        duration_ms: Option<i64>,
        track_number: Option<i32>,
    }

    let meta: Option<TrackMeta> = sqlx::query_as(
        r#"
        SELECT t.title,
               (SELECT GROUP_CONCAT(ar.name, ', ') FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = t.id) as artist,
               alb.title as album,
               t.isrc,
               t.musicbrainz_id,
               t.album_id,
               t.duration_ms,
               t.track_number
        FROM tracks t
        LEFT JOIN albums alb ON alb.id = t.album_id
        WHERE t.id = ?
        "#
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("DB error reading track {}: {}", track_id, e))?;

    let meta = match meta {
        Some(m) => m,
        None => {
            return Ok(TrackPreflightResult {
                track_id,
                title: format!("Track #{}", track_id),
                artist: None,
                album: None,
                status: DownloadPreflightStatus::NoDownloadProvider,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: format!("Track {} not found in library", track_id),
                match_method: None,
                quality_decision: None,
            });
        }
    };

    let title = meta.title;
    let artist = meta.artist;
    let album = meta.album;
    // S197: la duración canónica es la segunda prueba de identidad al desempatar
    // ISRCs duplicados en catálogo (ver `download::identity`).
    let duration_ms = meta.duration_ms.unwrap_or(0);
    let track_number = meta.track_number;
    let isrc = meta.isrc.filter(|s| !s.trim().is_empty());
    let mbid = meta.musicbrainz_id.filter(|s| !s.trim().is_empty());

    // 2 & 3. Check AlreadyDownloaded & AlreadyQueued via Guardrail C3
    // (#459: an upgrade over the downloaded quality is not AlreadyDownloaded).
    match check_queue_guardrail_for_quality(
        db,
        track_id,
        Some(&title),
        artist.as_deref(),
        isrc.as_deref(),
        requested_quality,
    )
    .await
    {
        Ok(Some(QueueGuardrailMatch::AlreadyDownloaded {
            track_id: dl_track_id,
            ..
        })) => {
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::AlreadyDownloaded,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: format!(
                    "Track is already downloaded in local library (matched track {})",
                    dl_track_id
                ),
                match_method: None,
                quality_decision: None,
            });
        }
        Ok(Some(QueueGuardrailMatch::AlreadyQueued { queue_id, .. })) => {
            let q_info: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
                "SELECT service_name, service_track_id, quality_preference FROM download_queue WHERE id = ?",
            )
            .bind(queue_id)
            .fetch_optional(db)
            .await
.map_err(preflight_read_error)?;

            let (s_name, s_trk_id, q_pref) = q_info.unwrap_or((None, None, None));
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::AlreadyQueued,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: s_name,
                resolved_service_track_id: s_trk_id,
                resolved_quality: q_pref,
                reason: format!(
                    "Track is already in download queue (queue_id: {})",
                    queue_id
                ),
                match_method: None,
                quality_decision: None,
            });
        }
        Ok(None) => {}
        Err(e) => return Err(preflight_read_error(e)),
    }

    let queue_row: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT error_message FROM download_queue WHERE track_id = ? AND status = 'failed' ORDER BY id DESC LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
.map_err(preflight_read_error)?;

    let last_queue_failed_error: Option<String> = queue_row.and_then(|r| r.0);

    // 4. Query candidate sources for this track
    #[derive(sqlx::FromRow, Clone, Debug)]
    struct CandSource {
        service_id: i64,
        service_name: String,
        service_track_id: Option<String>,
        format: Option<String>,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
        quality_score: Option<i64>,
        available: i64,
        availability_status: Option<String>,
        active_accounts: i64,
        supports_download: i64,
    }

    let all_sources: Vec<CandSource> = sqlx::query_as(
        r#"
        SELECT ts.service_id, s.name as service_name, ts.service_track_id,
               ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
               COALESCE(ts.available, 1) as available,
               ts.availability_status,
               ts.availability_reason,
               (SELECT COUNT(*) FROM accounts a WHERE a.service_id = ts.service_id AND a.is_active = 1) as active_accounts,
               COALESCE(s.supports_download, 0) as supports_download
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ?
        "#
    )
    .bind(track_id)
    .fetch_all(db)
    .await
.map_err(preflight_read_error)?;

    let eff_req_service = requested_service.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed == "all" || trimmed == "local" {
            None
        } else {
            Some(trimmed.to_lowercase())
        }
    });
    let eff_svc_ref = eff_req_service.as_deref();

    // Query origin service (e.g. spotify, tidal, qobuz)
    let origin_service_opt: Option<(String,)> = sqlx::query_as(
        r#"
        SELECT s.name FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ?
        ORDER BY ts.id ASC LIMIT 1
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(preflight_read_error)?;
    let origin_service_name = origin_service_opt
        .map(|r| r.0)
        .unwrap_or_else(|| "unknown".to_string());

    // 5. Evaluate direct candidates on downloadable services
    // S-04: un servicio apagado en Ajustes no se presenta como listo.
    let disabled = crate::download::resolver::disabled_download_services(db)
        .await
        .map_err(|e| format!("Could not read the library to check the download: {e}"))?;
    let switched_off = |name: &str| disabled.contains(&name.to_ascii_lowercase());
    let switched_off_source = all_sources
        .iter()
        .find(|c| c.supports_download == 1 && switched_off(&c.service_name))
        .map(|c| c.service_name.clone());
    let downloadable_sources: Vec<CandSource> = all_sources
        .iter()
        .filter(|c| {
            c.supports_download == 1
                && !switched_off(&c.service_name)
                && c.available == 1
                && c.service_track_id
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
        })
        .cloned()
        .collect();

    let direct_candidates: Vec<CandSource> = if let Some(ref req_svc) = eff_req_service {
        downloadable_sources
            .iter()
            .filter(|c| c.service_name.eq_ignore_ascii_case(req_svc))
            .cloned()
            .collect()
    } else {
        downloadable_sources
    };

    if !direct_candidates.is_empty() {
        let has_active_account = direct_candidates.iter().any(|c| c.active_accounts > 0);
        if !has_active_account {
            let svc_name = direct_candidates[0].service_name.clone();
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::RequiresAuth,
                is_eligible: false,
                resolved_service_id: Some(direct_candidates[0].service_id),
                resolved_service_name: Some(svc_name.clone()),
                resolved_service_track_id: direct_candidates[0].service_track_id.clone(),
                resolved_quality: None,
                reason: format!("No active account connected for provider '{}'", svc_name),
                match_method: Some("direct_source".to_string()),
                quality_decision: None,
            });
        }

        let active_direct: Vec<CandSource> = direct_candidates
            .into_iter()
            .filter(|c| c.active_accounts > 0)
            .collect();

        let is_stale = active_direct.iter().all(|c| {
            c.availability_status.as_deref() == Some("stale_404")
                || c.availability_status.as_deref() == Some("not_found")
        });

        if !is_stale {
            let mut sorted_active = active_direct;
            let svc_prefs: std::collections::HashMap<String, i64> =
                sqlx::query_as::<_, (String, i64)>(
                    "SELECT service_name, priority FROM service_preferences",
                )
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?
                .into_iter()
                .collect();

            sorted_active.sort_by(|a, b| {
                let prio_a = svc_prefs.get(&a.service_name).copied().unwrap_or_else(|| {
                    if a.service_name == "qobuz" {
                        1
                    } else if a.service_name == "tidal" {
                        2
                    } else {
                        99
                    }
                });
                let prio_b = svc_prefs.get(&b.service_name).copied().unwrap_or_else(|| {
                    if b.service_name == "qobuz" {
                        1
                    } else if b.service_name == "tidal" {
                        2
                    } else {
                        99
                    }
                });
                prio_a
                    .cmp(&prio_b)
                    .then_with(|| {
                        b.quality_score
                            .unwrap_or(0)
                            .cmp(&a.quality_score.unwrap_or(0))
                    })
                    .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
            });

            // WF-RES-01: el candidato que presenta este preflight sale del
            // resolutor único, así que lo que aquí se propone es lo que el worker
            // volverá a calcular antes de tocar la red. Es una PROPUESTA, no una
            // promesa de stream: si el proveedor falla, el worker re-resuelve.
            let resolver_primary = crate::download::resolve_download_plan(
                db,
                &crate::download::DownloadIntent {
                    canonical_track_id: track_id,
                    requested_service: eff_req_service.clone(),
                    destination_service: eff_req_service.clone(),
                    source_service: None,
                    requested_quality: requested_quality.map(|q| q.to_string()),
                    strict_quality,
                    allow_fallback,
                    locked_track_source_id: None,
                    preferred_account_id: None,
                },
                &crate::download::ResolutionExclusions::default(),
            )
            .await
            .ok()
            .and_then(|plan| plan.primary().cloned());

            let chosen = match resolver_primary.as_ref().and_then(|candidate| {
                sorted_active
                    .iter()
                    .find(|c| {
                        c.service_id == candidate.service_id
                            && c.service_track_id.as_deref()
                                == Some(candidate.service_track_id.as_str())
                    })
                    .cloned()
            }) {
                Some(candidate) => candidate,
                None => sorted_active[0].clone(),
            };

            let cand_tier = classify_audio_tier(
                chosen.bit_depth.map(|v| v as i32),
                chosen.sample_rate.map(|v| v as i32),
                None,
                chosen.format.as_deref(),
            );
            let cand_quality_label = cand_tier.as_str();

            let req_q = requested_quality.unwrap_or(cand_quality_label);
            let q_decision = QualityPolicy::evaluate_preflight(
                req_q,
                Some(cand_quality_label),
                chosen.format.as_deref(),
                chosen.bit_depth,
                &origin_service_name,
                &chosen.service_name,
                strict_quality,
                allow_fallback,
            );

            if q_decision.decision == QualityDecisionKind::RejectedQuality {
                return Ok(TrackPreflightResult {
                    track_id,
                    title,
                    artist,
                    album,
                    status: DownloadPreflightStatus::RejectedQuality,
                    is_eligible: false,
                    resolved_service_id: Some(chosen.service_id),
                    resolved_service_name: Some(chosen.service_name),
                    resolved_service_track_id: chosen.service_track_id,
                    resolved_quality: Some(cand_quality_label.to_string()),
                    reason: q_decision.user_message.clone(),
                    match_method: Some("direct_source".to_string()),
                    quality_decision: Some(q_decision),
                });
            }

            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::ReadyExactSource,
                is_eligible: true,
                resolved_service_id: Some(chosen.service_id),
                resolved_service_name: Some(chosen.service_name),
                resolved_service_track_id: chosen.service_track_id,
                resolved_quality: Some(q_decision.effective_quality.clone()),
                reason: "Direct source available and verified".to_string(),
                match_method: Some("exact_source".to_string()),
                quality_decision: Some(q_decision),
            });
        }
    }

    // 6. Fallback Exact Identity Resolution (if direct source is missing/stale and allow_fallback == true)
    if allow_fallback {
        // A) Exact ISRC match on downloadable services
        if let Some(ref isrc_code) = isrc {
            let isrc_matches: Vec<CandSource> = sqlx::query_as(
                r#"
                SELECT ts.service_id, s.name as service_name, ts.service_track_id,
                       ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
                       COALESCE(ts.available, 1) as available,
                       ts.availability_status,
                       ts.availability_reason,
                       (SELECT COUNT(*) FROM accounts a WHERE a.service_id = ts.service_id AND a.is_active = 1) as active_accounts,
                       1 as supports_download
                FROM track_sources ts
                JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
                JOIN tracks t2 ON t2.id = ts.track_id
                WHERE t2.isrc = ? AND ts.available = 1 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''
                  AND COALESCE(ts.availability_status, '') NOT IN ('stale_404', 'not_found')
                ORDER BY
                    (SELECT COALESCE(sp.priority, 999) FROM service_preferences sp WHERE sp.service_name = s.name) ASC,
                    COALESCE(ts.quality_score, 0) DESC,
                    COALESCE(ts.bit_depth, 0) DESC
                "#
            )
            .bind(isrc_code)
            .fetch_all(db)
            .await
.map_err(preflight_read_error)?;

            if isrc_matches.iter().any(|c| !switched_off(&c.service_name)) {
                let with_active: Vec<CandSource> = isrc_matches
                    .into_iter()
                    .filter(|c| {
                        c.active_accounts > 0
                            && !switched_off(&c.service_name)
                            && eff_svc_ref
                                .is_none_or(|req| !c.service_name.eq_ignore_ascii_case(req))
                    })
                    .collect();

                if with_active.is_empty() {
                    return Ok(TrackPreflightResult {
                        track_id,
                        title,
                        artist,
                        album,
                        status: DownloadPreflightStatus::RequiresAuth,
                        is_eligible: false,
                        resolved_service_id: None,
                        resolved_service_name: None,
                        resolved_service_track_id: None,
                        resolved_quality: None,
                        reason:
                            "Exact ISRC match found on provider but no active authenticated account"
                                .to_string(),
                        match_method: Some("exact_isrc".to_string()),
                        quality_decision: None,
                    });
                }

                let matched = with_active[0].clone();
                let cand_tier = classify_audio_tier(
                    matched.bit_depth.map(|v| v as i32),
                    matched.sample_rate.map(|v| v as i32),
                    None,
                    matched.format.as_deref(),
                );
                let cand_q = cand_tier.as_str();

                let req_q = requested_quality.unwrap_or(cand_q);
                let q_decision = QualityPolicy::evaluate_preflight(
                    req_q,
                    Some(cand_q),
                    matched.format.as_deref(),
                    matched.bit_depth,
                    &origin_service_name,
                    &matched.service_name,
                    strict_quality,
                    allow_fallback,
                );

                if q_decision.decision == QualityDecisionKind::RejectedQuality {
                    return Ok(TrackPreflightResult {
                        track_id,
                        title,
                        artist,
                        album,
                        status: DownloadPreflightStatus::RejectedQuality,
                        is_eligible: false,
                        resolved_service_id: Some(matched.service_id),
                        resolved_service_name: Some(matched.service_name),
                        resolved_service_track_id: matched.service_track_id,
                        resolved_quality: Some(cand_q.to_string()),
                        reason: q_decision.user_message.clone(),
                        match_method: Some("exact_isrc".to_string()),
                        quality_decision: Some(q_decision),
                    });
                }

                return Ok(TrackPreflightResult {
                    track_id,
                    title,
                    artist,
                    album,
                    status: DownloadPreflightStatus::ReadyFallbackExactIdentity,
                    is_eligible: true,
                    resolved_service_id: Some(matched.service_id),
                    resolved_service_name: Some(matched.service_name),
                    resolved_service_track_id: matched.service_track_id,
                    resolved_quality: Some(q_decision.effective_quality.clone()),
                    reason: format!("Resolved fallback via exact ISRC ({})", isrc_code),
                    match_method: Some("exact_isrc".to_string()),
                    quality_decision: Some(q_decision),
                });
            }
        }

        // B) Exact MusicBrainz Recording ID match
        if let Some(ref mb_code) = mbid {
            let mb_matches: Vec<CandSource> = sqlx::query_as(
                r#"
                SELECT ts.service_id, s.name as service_name, ts.service_track_id,
                       ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
                       COALESCE(ts.available, 1) as available,
                       ts.availability_status,
                       ts.availability_reason,
                       (SELECT COUNT(*) FROM accounts a WHERE a.service_id = ts.service_id AND a.is_active = 1) as active_accounts,
                       1 as supports_download
                FROM track_sources ts
                JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
                JOIN tracks t2 ON t2.id = ts.track_id
                WHERE t2.musicbrainz_id = ? AND ts.available = 1 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''
                  AND COALESCE(ts.availability_status, '') NOT IN ('stale_404', 'not_found')
                ORDER BY
                    (SELECT COALESCE(sp.priority, 999) FROM service_preferences sp WHERE sp.service_name = s.name) ASC,
                    COALESCE(ts.quality_score, 0) DESC,
                    COALESCE(ts.bit_depth, 0) DESC
                "#
            )
            .bind(mb_code)
            .fetch_all(db)
            .await
.map_err(preflight_read_error)?;

            if mb_matches.iter().any(|c| !switched_off(&c.service_name)) {
                let with_active: Vec<CandSource> = mb_matches
                    .into_iter()
                    .filter(|c| {
                        c.active_accounts > 0
                            && !switched_off(&c.service_name)
                            && eff_svc_ref
                                .is_none_or(|req| !c.service_name.eq_ignore_ascii_case(req))
                    })
                    .collect();

                if with_active.is_empty() {
                    return Ok(TrackPreflightResult {
                        track_id,
                        title,
                        artist,
                        album,
                        status: DownloadPreflightStatus::RequiresAuth,
                        is_eligible: false,
                        resolved_service_id: None,
                        resolved_service_name: None,
                        resolved_service_track_id: None,
                        resolved_quality: None,
                        reason: "Exact MusicBrainz match found on provider but no active authenticated account".to_string(),
                        match_method: Some("musicbrainz_recording_id".to_string()),
                        quality_decision: None,
                    });
                }

                let matched = with_active[0].clone();
                let cand_tier = classify_audio_tier(
                    matched.bit_depth.map(|v| v as i32),
                    matched.sample_rate.map(|v| v as i32),
                    None,
                    matched.format.as_deref(),
                );
                let cand_q = cand_tier.as_str();

                let req_q = requested_quality.unwrap_or(cand_q);
                let q_decision = QualityPolicy::evaluate_preflight(
                    req_q,
                    Some(cand_q),
                    matched.format.as_deref(),
                    matched.bit_depth,
                    &origin_service_name,
                    &matched.service_name,
                    strict_quality,
                    allow_fallback,
                );

                if q_decision.decision == QualityDecisionKind::RejectedQuality {
                    return Ok(TrackPreflightResult {
                        track_id,
                        title,
                        artist,
                        album,
                        status: DownloadPreflightStatus::RejectedQuality,
                        is_eligible: false,
                        resolved_service_id: Some(matched.service_id),
                        resolved_service_name: Some(matched.service_name),
                        resolved_service_track_id: matched.service_track_id,
                        resolved_quality: Some(cand_q.to_string()),
                        reason: q_decision.user_message.clone(),
                        match_method: Some("musicbrainz_recording_id".to_string()),
                        quality_decision: Some(q_decision),
                    });
                }

                return Ok(TrackPreflightResult {
                    track_id,
                    title,
                    artist,
                    album,
                    status: DownloadPreflightStatus::ReadyFallbackExactIdentity,
                    is_eligible: true,
                    resolved_service_id: Some(matched.service_id),
                    resolved_service_name: Some(matched.service_name),
                    resolved_service_track_id: matched.service_track_id,
                    resolved_quality: Some(q_decision.effective_quality.clone()),
                    reason: format!(
                        "Resolved fallback via MusicBrainz Recording ID ({})",
                        mb_code
                    ),
                    match_method: Some("musicbrainz_recording_id".to_string()),
                    quality_decision: Some(q_decision),
                });
            }
        }
    }

    // 6b. S197/#739: no exact local proof, so ask the connected catalogues
    // (ISRC, then metadata) before calling the track undownloadable. A loose
    // title match in the library says nothing about what the catalogue has.
    // An explicit request for a non-downloadable provider skips the round.
    // A claimed hit is persisted and the whole pipeline re-runs ONCE against it
    // (the flag guards recursion), so quality evaluation and statuses stay
    // exactly the existing code paths.
    let searchable =
        isrc.is_some() || (artist.is_some() && duration_ms > 0 && !title.trim().is_empty());
    if allow_live_resolution && s197_should_attempt_live_resolution(searchable, eff_svc_ref) {
        let expected_identity = crate::download::identity::IdentityCandidate::new(
            title.clone(),
            artist.clone().unwrap_or_default(),
            duration_ms,
        )
        .with_release(album.clone(), track_number);
        match resolve_catalog_source(
            db,
            track_id,
            isrc.as_deref(),
            &expected_identity,
            eff_svc_ref,
        )
        .await
        {
            Some(hit) if hit.borrowed => {
                let cand_tier = classify_audio_tier(hit.bit_depth, hit.sample_rate, None, None);
                let cand_q = cand_tier.as_str();
                let q_decision = QualityPolicy::evaluate_preflight(
                    requested_quality.unwrap_or(cand_q),
                    Some(cand_q),
                    Some("FLAC"),
                    hit.bit_depth.map(i64::from),
                    &origin_service_name,
                    &hit.service_name,
                    strict_quality,
                    allow_fallback,
                );
                let rejected = q_decision.decision == QualityDecisionKind::RejectedQuality;
                return Ok(TrackPreflightResult {
                    track_id,
                    title,
                    artist,
                    album,
                    status: if rejected {
                        DownloadPreflightStatus::RejectedQuality
                    } else {
                        DownloadPreflightStatus::ReadyFallbackExactIdentity
                    },
                    is_eligible: !rejected,
                    resolved_service_id: Some(hit.service_id),
                    resolved_service_name: Some(hit.service_name),
                    resolved_service_track_id: Some(hit.service_track_id),
                    resolved_quality: Some(q_decision.effective_quality.clone()),
                    reason: if rejected {
                        q_decision.user_message.clone()
                    } else {
                        "Resolved from the provider catalogue".to_string()
                    },
                    match_method: Some("catalog_search".to_string()),
                    quality_decision: Some(q_decision),
                });
            }
            Some(_) => {
                return std::boxed::Box::pin(evaluate_track_preflight_inner(
                    db,
                    track_id,
                    requested_service,
                    requested_quality,
                    strict_quality,
                    allow_fallback,
                    false,
                ))
                .await;
            }
            None => {}
        }
    }

    if allow_fallback {
        // C) Check for loose metadata (Title + Artist) match
        let loose_matches: Vec<CandSource> = sqlx::query_as(
            r#"
            SELECT ts.service_id, s.name as service_name, ts.service_track_id,
                   ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
                   COALESCE(ts.available, 1) as available,
                   ts.availability_status,
                   ts.availability_reason,
                   (SELECT COUNT(*) FROM accounts a WHERE a.service_id = ts.service_id AND a.is_active = 1) as active_accounts,
                   1 as supports_download
            FROM track_sources ts
            JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
            JOIN tracks t2 ON t2.id = ts.track_id
            WHERE LOWER(TRIM(t2.title)) = LOWER(TRIM(?)) AND ts.available = 1 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''
            "#
        )
        .bind(&title)
        .fetch_all(db)
        .await
.map_err(preflight_read_error)?;

        if loose_matches.iter().any(|c| !switched_off(&c.service_name)) {
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::AmbiguousSource,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: "Only loose title/artist candidate exists without exact ISRC or MusicBrainz identity proof; automatic enqueuing blocked".to_string(),
                match_method: Some("loose_title_artist".to_string()),
                quality_decision: None,
            });
        }
    }

    // 7. Determine reason for remaining unresolvable cases
    if let Some(service) = switched_off_source {
        return Ok(TrackPreflightResult {
            track_id,
            title,
            artist,
            album,
            status: DownloadPreflightStatus::NoDownloadProvider,
            is_eligible: false,
            resolved_service_id: None,
            resolved_service_name: None,
            resolved_service_track_id: None,
            resolved_quality: None,
            reason: format!("Downloads are turned off for {service} in Settings › Services"),
            match_method: None,
            quality_decision: None,
        });
    }
    if let Some(err) = last_queue_failed_error {
        if err.contains("404") || err.contains("NotFound") || err.contains("StaleSource") {
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::StaleSource,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: "Source is stale/404 on streaming provider and no exact fallback was found"
                    .to_string(),
                match_method: None,
                quality_decision: None,
            });
        } else if err.contains("429") || err.contains("Network") || err.contains("timeout") {
            return Ok(TrackPreflightResult {
                track_id,
                title,
                artist,
                album,
                status: DownloadPreflightStatus::NetworkRetryable,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: "Transient network or rate limit failure retryable".to_string(),
                match_method: None,
                quality_decision: None,
            });
        }
    }

    // Default: NoDownloadProvider (Spotify or tracks with no downloadable mapping)
    Ok(TrackPreflightResult {
        track_id,
        title,
        artist,
        album,
        status: DownloadPreflightStatus::NoDownloadProvider,
        is_eligible: false,
        resolved_service_id: None,
        resolved_service_name: None,
        resolved_service_track_id: None,
        resolved_quality: None,
        reason: "Spotify tracks cannot be downloaded directly and no matching downloadable provider source (Qobuz/Tidal) was found".to_string(),
        match_method: None,
        quality_decision: None,
    })
}

/// Shared batch preflight evaluator used by `perform_enqueue_tracks`,
/// `preflight_download_batch`, and `perform_reconcile_queue`.
///
/// Hoists invariant lookups (`service_preferences`, active account counts,
/// disabled services, and resolver accounts/entitlements) once per batch,
/// loads track metadata, sources, failed queue history, and Guardrail C3 state
/// in chunked `IN (...)` queries, runs live catalog resolution with bounded
/// concurrency (`BATCH_LIVE_RESOLUTION_CONCURRENCY`), and returns results in
/// the exact input `track_ids` order.
pub async fn evaluate_tracks_preflight_batch(
    db: &crate::DbPool,
    track_ids: &[i64],
    requested_service: Option<&str>,
    requested_quality: Option<&str>,
    strict_quality: bool,
    allow_fallback: bool,
) -> Result<Vec<TrackPreflightResult>, String> {
    use futures::stream::{self, StreamExt};
    use std::collections::{HashMap, HashSet};

    if track_ids.is_empty() {
        return Ok(Vec::new());
    }

    // Deduplicate track IDs for batch SQL queries while preserving input order
    // for final output reassembly.
    let mut unique_ids = Vec::with_capacity(track_ids.len());
    let mut seen_unique = HashSet::with_capacity(track_ids.len());
    for &tid in track_ids {
        if seen_unique.insert(tid) {
            unique_ids.push(tid);
        }
    }

    let eff_req_service = requested_service.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed == "all" || trimmed == "local" {
            None
        } else {
            Some(trimmed.to_lowercase())
        }
    });
    let eff_svc_ref = eff_req_service.as_deref();

    // 1. Hoist invariant lookups ONCE per batch call.
    let svc_prefs: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT service_name, priority FROM service_preferences",
    )
    .fetch_all(db)
    .await
    .map_err(preflight_read_error)?
    .into_iter()
    .collect();

    let disabled = crate::download::resolver::disabled_download_services(db)
        .await
        .map_err(|e| format!("Could not read the library to check the download: {e}"))?;

    let active_accounts_by_service: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>(
        "SELECT service_id, COUNT(*) FROM accounts WHERE is_active = 1 GROUP BY service_id",
    )
    .fetch_all(db)
    .await
    .map_err(preflight_read_error)?
    .into_iter()
    .collect();

    // Hoist catalog_services_by_priority using the already-loaded svc_prefs and disabled set.
    let catalog_services: Vec<(String, i64)> = {
        let raw_services: Vec<(String, i64)> = sqlx::query_as(
            "SELECT s.name, s.id FROM services s \
             WHERE LOWER(s.name) IN ('qobuz', 'tidal') AND COALESCE(s.supports_download, 0) = 1",
        )
        .fetch_all(db)
        .await
        .map_err(preflight_read_error)?;

        let mut filtered: Vec<(String, String, i64)> = raw_services
            .into_iter()
            .filter_map(|(name, id)| {
                let lower = name.to_ascii_lowercase();
                if disabled.contains(&lower) {
                    None
                } else {
                    Some((name, lower, id))
                }
            })
            .collect();

        filtered.sort_by(|a, b| {
            let prio_a = svc_prefs
                .get(&a.0)
                .copied()
                .unwrap_or(if a.1 == "qobuz" { 1 } else { 2 });
            let prio_b = svc_prefs
                .get(&b.0)
                .copied()
                .unwrap_or(if b.1 == "qobuz" { 1 } else { 2 });
            prio_a.cmp(&prio_b).then_with(|| a.2.cmp(&b.2))
        });

        filtered
            .into_iter()
            .map(|(_, lower, id)| (lower, id))
            .collect()
    };

    // Without the resolver the preflight still proposes the best ranked source,
    // as `evaluate_track_preflight` does; the worker resolves again anyway.
    let resolver_ctx = match crate::download::resolver::BatchResolverContext::load(
        db,
        &unique_ids,
        disabled.clone(),
        PREFLIGHT_SQL_CHUNK_SIZE,
    )
    .await
    {
        Ok(ctx) => Some(ctx),
        Err(error) => {
            tracing::warn!("[preflight] batch resolver unavailable: {error}");
            None
        }
    };

    // 2. Chunked batch snapshots of tracks, downloads, queue state, and track_sources.
    #[derive(sqlx::FromRow, Clone)]
    struct BatchTrackMeta {
        id: i64,
        title: String,
        artist: Option<String>,
        album: Option<String>,
        isrc: Option<String>,
        musicbrainz_id: Option<String>,
        duration_ms: Option<i64>,
        track_number: Option<i32>,
    }

    #[derive(sqlx::FromRow, Clone)]
    struct BatchDownloadRow {
        track_id: i64,
        file_path: String,
        file_format: Option<String>,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
    }

    #[derive(sqlx::FromRow, Clone)]
    struct BatchActiveQueueRow {
        id: i64,
        track_id: i64,
        service_name: Option<String>,
        service_track_id: Option<String>,
        quality_preference: Option<String>,
    }

    #[derive(sqlx::FromRow, Clone)]
    struct BatchSourceRow {
        id: i64,
        track_id: i64,
        service_id: i64,
        service_name: String,
        service_track_id: Option<String>,
        format: Option<String>,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
        quality_score: Option<i64>,
        available: i64,
        availability_status: Option<String>,
        supports_download: i64,
    }

    #[derive(Clone)]
    struct BatchCandSource {
        id: i64,
        service_id: i64,
        service_name: String,
        service_track_id: Option<String>,
        format: Option<String>,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
        quality_score: Option<i64>,
        available: i64,
        availability_status: Option<String>,
        active_accounts: i64,
        supports_download: i64,
    }

    let mut meta_by_id: HashMap<i64, BatchTrackMeta> = HashMap::with_capacity(unique_ids.len());
    let mut downloads_by_id: HashMap<i64, Vec<BatchDownloadRow>> = HashMap::new();
    let mut complete_prefs_by_id: HashMap<i64, Vec<Option<String>>> = HashMap::new();
    let mut active_queue_by_id: HashMap<i64, BatchActiveQueueRow> = HashMap::new();
    let mut failed_error_by_id: HashMap<i64, Option<String>> = HashMap::new();
    let mut sources_by_id: HashMap<i64, Vec<BatchCandSource>> = HashMap::new();
    let mut origin_service_by_id: HashMap<i64, String> = HashMap::new();

    for chunk in unique_ids.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
        // 2a. Tracks + artists + albums metadata
        {
            let mut qb = sqlx::QueryBuilder::new(
                r#"
                SELECT t.id,
                       t.title,
                       (SELECT GROUP_CONCAT(ar.name, ', ')
                        FROM track_artists ta
                        JOIN artists ar ON ar.id = ta.artist_id
                        WHERE ta.track_id = t.id) as artist,
                       alb.title as album,
                       t.isrc,
                       t.musicbrainz_id,
                       t.duration_ms,
                       t.track_number
                FROM tracks t
                LEFT JOIN albums alb ON alb.id = t.album_id
                WHERE t.id IN (
                "#,
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(")");
            let rows: Vec<BatchTrackMeta> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(|e| format!("DB error reading batch tracks: {}", e))?;
            for row in rows {
                meta_by_id.insert(row.id, row);
            }
        }

        // 2b. Guardrail C3: downloads rows
        {
            let mut qb = sqlx::QueryBuilder::new(
                "SELECT d.track_id, d.file_path, d.file_format, d.bit_depth, d.sample_rate \
                 FROM downloads d \
                 WHERE d.file_path IS NOT NULL AND TRIM(d.file_path) != '' AND d.track_id IN (",
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(")");
            let rows: Vec<BatchDownloadRow> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for row in rows {
                downloads_by_id.entry(row.track_id).or_default().push(row);
            }
        }

        // 2c. Guardrail C3: active queue rows (ORDER BY id DESC -> keep first per track_id)
        {
            let mut qb = sqlx::QueryBuilder::new(
                "SELECT dq.id, dq.track_id, dq.service_name, dq.service_track_id, dq.quality_preference \
                 FROM download_queue dq \
                 WHERE dq.status NOT IN ('cancelled', 'failed', 'complete') AND dq.track_id IN (",
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(") ORDER BY dq.id DESC");
            let rows: Vec<BatchActiveQueueRow> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for row in rows {
                active_queue_by_id.entry(row.track_id).or_insert(row);
            }
        }

        // 2d. Failed download_queue history (ORDER BY id DESC -> keep latest per track_id)
        {
            let mut qb = sqlx::QueryBuilder::new(
                "SELECT track_id, error_message FROM download_queue \
                 WHERE status = 'failed' AND track_id IN (",
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(") ORDER BY id DESC");
            let rows: Vec<(i64, Option<String>)> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for (tid, err_msg) in rows {
                failed_error_by_id.entry(tid).or_insert(err_msg);
            }
        }

        // 2e. Track sources (ORDER BY ts.id ASC -> first row is also origin_service_name)
        {
            let mut qb = sqlx::QueryBuilder::new(
                r#"
                SELECT ts.id,
                       ts.track_id,
                       ts.service_id,
                       s.name as service_name,
                       ts.service_track_id,
                       ts.format,
                       ts.bit_depth,
                       ts.sample_rate,
                       ts.quality_score,
                       COALESCE(ts.available, 1) as available,
                       ts.availability_status,
                       COALESCE(s.supports_download, 0) as supports_download
                FROM track_sources ts
                JOIN services s ON s.id = ts.service_id
                WHERE ts.track_id IN (
                "#,
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(") ORDER BY ts.id ASC");
            let rows: Vec<BatchSourceRow> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for row in rows {
                origin_service_by_id
                    .entry(row.track_id)
                    .or_insert_with(|| row.service_name.clone());
                let active_accounts = active_accounts_by_service
                    .get(&row.service_id)
                    .copied()
                    .unwrap_or(0);
                sources_by_id
                    .entry(row.track_id)
                    .or_default()
                    .push(BatchCandSource {
                        id: row.id,
                        service_id: row.service_id,
                        service_name: row.service_name,
                        service_track_id: row.service_track_id,
                        format: row.format,
                        bit_depth: row.bit_depth,
                        sample_rate: row.sample_rate,
                        quality_score: row.quality_score,
                        available: row.available,
                        availability_status: row.availability_status,
                        active_accounts,
                        supports_download: row.supports_download,
                    });
            }
        }
    }

    // 2f. Only query complete download_queue preferences if requested_quality could trigger an upgrade
    // and at least one track in the batch has a downloads row.
    let requested_tier = requested_audio_tier(requested_quality);
    if requested_tier.is_some() && !downloads_by_id.is_empty() {
        let dl_track_ids: Vec<i64> = downloads_by_id.keys().copied().collect();
        for chunk in dl_track_ids.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
            let mut qb = sqlx::QueryBuilder::new(
                "SELECT track_id, quality_preference FROM download_queue \
                 WHERE status = 'complete' AND track_id IN (",
            );
            let mut sep = qb.separated(", ");
            for &tid in chunk {
                sep.push_bind(tid);
            }
            qb.push(")");
            let rows: Vec<(i64, Option<String>)> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for (tid, q_pref) in rows {
                complete_prefs_by_id.entry(tid).or_default().push(q_pref);
            }
        }
    }

    let switched_off = |name: &str| disabled.contains(&name.to_ascii_lowercase());

    // Helper: evaluate direct candidates for a track using hoisted state.
    let evaluate_direct = |tid: i64,
                           meta: &BatchTrackMeta,
                           all_sources: &[BatchCandSource],
                           origin_service_name: &str|
     -> Option<TrackPreflightResult> {
        let downloadable_sources: Vec<BatchCandSource> = all_sources
            .iter()
            .filter(|c| {
                c.supports_download == 1
                    && !switched_off(&c.service_name)
                    && c.available == 1
                    && c.service_track_id
                        .as_deref()
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
            })
            .cloned()
            .collect();

        let direct_candidates: Vec<BatchCandSource> = if let Some(ref req_svc) = eff_req_service {
            downloadable_sources
                .iter()
                .filter(|c| c.service_name.eq_ignore_ascii_case(req_svc))
                .cloned()
                .collect()
        } else {
            downloadable_sources
        };

        if direct_candidates.is_empty() {
            return None;
        }

        let has_active_account = direct_candidates.iter().any(|c| c.active_accounts > 0);
        if !has_active_account {
            let svc_name = direct_candidates[0].service_name.clone();
            return Some(TrackPreflightResult {
                track_id: tid,
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                album: meta.album.clone(),
                status: DownloadPreflightStatus::RequiresAuth,
                is_eligible: false,
                resolved_service_id: Some(direct_candidates[0].service_id),
                resolved_service_name: Some(svc_name.clone()),
                resolved_service_track_id: direct_candidates[0].service_track_id.clone(),
                resolved_quality: None,
                reason: format!("No active account connected for provider '{}'", svc_name),
                match_method: Some("direct_source".to_string()),
                quality_decision: None,
            });
        }

        let active_direct: Vec<BatchCandSource> = direct_candidates
            .into_iter()
            .filter(|c| c.active_accounts > 0)
            .collect();

        let is_stale = active_direct.iter().all(|c| {
            c.availability_status.as_deref() == Some("stale_404")
                || c.availability_status.as_deref() == Some("not_found")
        });

        if is_stale {
            return None;
        }

        let mut sorted_active = active_direct;
        sorted_active.sort_by(|a, b| {
            let prio_a = svc_prefs.get(&a.service_name).copied().unwrap_or_else(|| {
                if a.service_name == "qobuz" {
                    1
                } else if a.service_name == "tidal" {
                    2
                } else {
                    99
                }
            });
            let prio_b = svc_prefs.get(&b.service_name).copied().unwrap_or_else(|| {
                if b.service_name == "qobuz" {
                    1
                } else if b.service_name == "tidal" {
                    2
                } else {
                    99
                }
            });
            prio_a
                .cmp(&prio_b)
                .then_with(|| {
                    b.quality_score
                        .unwrap_or(0)
                        .cmp(&a.quality_score.unwrap_or(0))
                })
                .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
        });

        let resolver_inputs: Vec<crate::download::resolver::BatchSourceInput> = all_sources
            .iter()
            .filter_map(|s| {
                let stid = s.service_track_id.as_ref()?.clone();
                Some(crate::download::resolver::BatchSourceInput {
                    id: s.id,
                    service_id: s.service_id,
                    service_name: s.service_name.clone(),
                    service_track_id: stid,
                    format: s.format.clone(),
                    bit_depth: s.bit_depth,
                    sample_rate: s.sample_rate,
                    quality_score: s.quality_score,
                    available: s.available,
                    availability_status: s.availability_status.clone(),
                    supports_download: s.supports_download,
                    service_priority: svc_prefs.get(&s.service_name).copied(),
                    isrc: meta.isrc.clone(),
                })
            })
            .collect();

        let resolver_primary = resolver_ctx.as_ref().and_then(|ctx| {
            ctx.select_primary_candidate(tid, &resolver_inputs, eff_svc_ref, allow_fallback)
        });

        let chosen = match resolver_primary.as_ref().and_then(|(s_id, st_id)| {
            sorted_active
                .iter()
                .find(|c| {
                    c.service_id == *s_id && c.service_track_id.as_deref() == Some(st_id.as_str())
                })
                .cloned()
        }) {
            Some(candidate) => candidate,
            None => sorted_active[0].clone(),
        };

        let cand_tier = classify_audio_tier(
            chosen.bit_depth.map(|v| v as i32),
            chosen.sample_rate.map(|v| v as i32),
            None,
            chosen.format.as_deref(),
        );
        let cand_quality_label = cand_tier.as_str();

        let req_q = requested_quality.unwrap_or(cand_quality_label);
        let q_decision = QualityPolicy::evaluate_preflight(
            req_q,
            Some(cand_quality_label),
            chosen.format.as_deref(),
            chosen.bit_depth,
            origin_service_name,
            &chosen.service_name,
            strict_quality,
            allow_fallback,
        );

        if q_decision.decision == QualityDecisionKind::RejectedQuality {
            return Some(TrackPreflightResult {
                track_id: tid,
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                album: meta.album.clone(),
                status: DownloadPreflightStatus::RejectedQuality,
                is_eligible: false,
                resolved_service_id: Some(chosen.service_id),
                resolved_service_name: Some(chosen.service_name),
                resolved_service_track_id: chosen.service_track_id,
                resolved_quality: Some(cand_quality_label.to_string()),
                reason: q_decision.user_message.clone(),
                match_method: Some("direct_source".to_string()),
                quality_decision: Some(q_decision),
            });
        }

        Some(TrackPreflightResult {
            track_id: tid,
            title: meta.title.clone(),
            artist: meta.artist.clone(),
            album: meta.album.clone(),
            status: DownloadPreflightStatus::ReadyExactSource,
            is_eligible: true,
            resolved_service_id: Some(chosen.service_id),
            resolved_service_name: Some(chosen.service_name),
            resolved_service_track_id: chosen.service_track_id,
            resolved_quality: Some(q_decision.effective_quality.clone()),
            reason: "Direct source available and verified".to_string(),
            match_method: Some("exact_source".to_string()),
            quality_decision: Some(q_decision),
        })
    };

    // 3. Phase 1: Missing tracks, Guardrail C3, and direct candidates.
    let mut results_by_id: HashMap<i64, TrackPreflightResult> =
        HashMap::with_capacity(unique_ids.len());
    let mut unresolved_ids: Vec<i64> = Vec::new();

    for &tid in &unique_ids {
        let Some(meta) = meta_by_id.get(&tid) else {
            results_by_id.insert(
                tid,
                TrackPreflightResult {
                    track_id: tid,
                    title: format!("Track #{}", tid),
                    artist: None,
                    album: None,
                    status: DownloadPreflightStatus::NoDownloadProvider,
                    is_eligible: false,
                    resolved_service_id: None,
                    resolved_service_name: None,
                    resolved_service_track_id: None,
                    resolved_quality: None,
                    reason: format!("Track {} not found in library", tid),
                    match_method: None,
                    quality_decision: None,
                },
            );
            continue;
        };

        // Guardrail C3: AlreadyDownloaded check
        let mut already_downloaded_match: Option<i64> = None;
        if let Some(dl_rows) = downloads_by_id.get(&tid) {
            for dl in dl_rows {
                match tokio::fs::metadata(&dl.file_path).await {
                    Ok(metadata) if metadata.is_file() => {
                        let existing_tier = existing_audio_tier(
                            dl.file_format.as_deref(),
                            dl.bit_depth,
                            dl.sample_rate,
                            &dl.file_path,
                        );
                        let is_upgrade = match (requested_tier, existing_tier) {
                            (Some(requested), Some(existing)) => {
                                let already_attempted = complete_prefs_by_id
                                    .get(&dl.track_id)
                                    .map(|prefs| {
                                        prefs
                                            .iter()
                                            .filter_map(|p| requested_audio_tier(p.as_deref()))
                                            .any(|attempted| attempted >= requested)
                                    })
                                    .unwrap_or(false);
                                requested > existing && !already_attempted
                            }
                            _ => false,
                        };
                        if is_upgrade {
                            continue;
                        }
                        already_downloaded_match = Some(dl.track_id);
                        break;
                    }
                    _ => {}
                }
            }
        }

        if let Some(dl_track_id) = already_downloaded_match {
            results_by_id.insert(
                tid,
                TrackPreflightResult {
                    track_id: tid,
                    title: meta.title.clone(),
                    artist: meta.artist.clone(),
                    album: meta.album.clone(),
                    status: DownloadPreflightStatus::AlreadyDownloaded,
                    is_eligible: false,
                    resolved_service_id: None,
                    resolved_service_name: None,
                    resolved_service_track_id: None,
                    resolved_quality: None,
                    reason: format!(
                        "Track is already downloaded in local library (matched track {})",
                        dl_track_id
                    ),
                    match_method: None,
                    quality_decision: None,
                },
            );
            continue;
        }

        // Guardrail C3: AlreadyQueued check
        if let Some(q_row) = active_queue_by_id.get(&tid) {
            results_by_id.insert(
                tid,
                TrackPreflightResult {
                    track_id: tid,
                    title: meta.title.clone(),
                    artist: meta.artist.clone(),
                    album: meta.album.clone(),
                    status: DownloadPreflightStatus::AlreadyQueued,
                    is_eligible: false,
                    resolved_service_id: None,
                    resolved_service_name: q_row.service_name.clone(),
                    resolved_service_track_id: q_row.service_track_id.clone(),
                    resolved_quality: q_row.quality_preference.clone(),
                    reason: format!(
                        "Track is already in download queue (queue_id: {})",
                        q_row.id
                    ),
                    match_method: None,
                    quality_decision: None,
                },
            );
            continue;
        }

        // Direct candidates check
        let all_sources = sources_by_id.get(&tid).map(Vec::as_slice).unwrap_or(&[]);
        let origin_service_name = origin_service_by_id
            .get(&tid)
            .map(String::as_str)
            .unwrap_or("unknown");

        if let Some(res) = evaluate_direct(tid, meta, all_sources, origin_service_name) {
            results_by_id.insert(tid, res);
            continue;
        }

        unresolved_ids.push(tid);
    }

    // 4. Phase 2: Chunked batch exact identity fallback (ISRC, then MusicBrainz ID)
    #[derive(sqlx::FromRow)]
    struct FallbackKeySourceRow {
        match_key: String,
        service_id: i64,
        service_name: String,
        service_track_id: Option<String>,
        format: Option<String>,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
        quality_score: Option<i64>,
    }

    let sort_fallback_candidates = |cands: &mut Vec<BatchCandSource>| {
        cands.sort_by(|a, b| {
            let prio_a = svc_prefs.get(&a.service_name).copied();
            let prio_b = svc_prefs.get(&b.service_name).copied();
            prio_a
                .cmp(&prio_b)
                .then_with(|| {
                    b.quality_score
                        .unwrap_or(0)
                        .cmp(&a.quality_score.unwrap_or(0))
                })
                .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
        });
    };

    if allow_fallback && !unresolved_ids.is_empty() {
        // 4A. Exact ISRC batch lookup
        let mut unique_isrcs: Vec<String> = Vec::new();
        let mut seen_isrc_keys: HashSet<String> = HashSet::new();
        for &tid in &unresolved_ids {
            if let Some(isrc_code) = meta_by_id
                .get(&tid)
                .and_then(|m| m.isrc.as_deref())
                .filter(|s| !s.trim().is_empty())
            {
                if seen_isrc_keys.insert(isrc_code.to_string()) {
                    unique_isrcs.push(isrc_code.to_string());
                }
            }
        }

        if !unique_isrcs.is_empty() {
            let mut isrc_matches_map: HashMap<String, Vec<BatchCandSource>> = HashMap::new();
            for chunk in unique_isrcs.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
                let mut qb = sqlx::QueryBuilder::new(
                    r#"
                    SELECT t2.isrc as match_key,
                           ts.service_id,
                           s.name as service_name,
                           ts.service_track_id,
                           ts.format,
                           ts.bit_depth,
                           ts.sample_rate,
                           ts.quality_score
                    FROM track_sources ts
                    JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
                    JOIN tracks t2 ON t2.id = ts.track_id
                    WHERE t2.isrc IN (
                    "#,
                );
                let mut sep = qb.separated(", ");
                for code in chunk {
                    sep.push_bind(code);
                }
                qb.push(
                    ") AND ts.available = 1 \
                     AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != '' \
                     AND COALESCE(ts.availability_status, '') NOT IN ('stale_404', 'not_found')",
                );
                let rows: Vec<FallbackKeySourceRow> = qb
                    .build_query_as()
                    .fetch_all(db)
                    .await
                    .map_err(preflight_read_error)?;
                for row in rows {
                    let active_accounts = active_accounts_by_service
                        .get(&row.service_id)
                        .copied()
                        .unwrap_or(0);
                    isrc_matches_map
                        .entry(row.match_key)
                        .or_default()
                        .push(BatchCandSource {
                            id: 0,
                            service_id: row.service_id,
                            service_name: row.service_name,
                            service_track_id: row.service_track_id,
                            format: row.format,
                            bit_depth: row.bit_depth,
                            sample_rate: row.sample_rate,
                            quality_score: row.quality_score,
                            available: 1,
                            availability_status: None,
                            active_accounts,
                            supports_download: 1,
                        });
                }
            }
            for cands in isrc_matches_map.values_mut() {
                sort_fallback_candidates(cands);
            }

            let mut still_unresolved = Vec::with_capacity(unresolved_ids.len());
            for tid in unresolved_ids {
                let meta = &meta_by_id[&tid];
                let isrc_code = meta.isrc.as_deref().filter(|s| !s.trim().is_empty());
                let matched_list = isrc_code.and_then(|c| isrc_matches_map.get(c));

                if let (Some(isrc_code), Some(isrc_matches)) = (isrc_code, matched_list) {
                    if isrc_matches.iter().any(|c| !switched_off(&c.service_name)) {
                        let with_active: Vec<&BatchCandSource> = isrc_matches
                            .iter()
                            .filter(|c| {
                                c.active_accounts > 0
                                    && !switched_off(&c.service_name)
                                    && eff_svc_ref
                                        .is_none_or(|req| !c.service_name.eq_ignore_ascii_case(req))
                            })
                            .collect();

                        if with_active.is_empty() {
                            results_by_id.insert(
                                tid,
                                TrackPreflightResult {
                                    track_id: tid,
                                    title: meta.title.clone(),
                                    artist: meta.artist.clone(),
                                    album: meta.album.clone(),
                                    status: DownloadPreflightStatus::RequiresAuth,
                                    is_eligible: false,
                                    resolved_service_id: None,
                                    resolved_service_name: None,
                                    resolved_service_track_id: None,
                                    resolved_quality: None,
                                    reason: "Exact ISRC match found on provider but no active authenticated account".to_string(),
                                    match_method: Some("exact_isrc".to_string()),
                                    quality_decision: None,
                                },
                            );
                            continue;
                        }

                        let matched = with_active[0];
                        let cand_tier = classify_audio_tier(
                            matched.bit_depth.map(|v| v as i32),
                            matched.sample_rate.map(|v| v as i32),
                            None,
                            matched.format.as_deref(),
                        );
                        let cand_q = cand_tier.as_str();
                        let req_q = requested_quality.unwrap_or(cand_q);
                        let origin_service_name = origin_service_by_id
                            .get(&tid)
                            .map(String::as_str)
                            .unwrap_or("unknown");
                        let q_decision = QualityPolicy::evaluate_preflight(
                            req_q,
                            Some(cand_q),
                            matched.format.as_deref(),
                            matched.bit_depth,
                            origin_service_name,
                            &matched.service_name,
                            strict_quality,
                            allow_fallback,
                        );

                        if q_decision.decision == QualityDecisionKind::RejectedQuality {
                            results_by_id.insert(
                                tid,
                                TrackPreflightResult {
                                    track_id: tid,
                                    title: meta.title.clone(),
                                    artist: meta.artist.clone(),
                                    album: meta.album.clone(),
                                    status: DownloadPreflightStatus::RejectedQuality,
                                    is_eligible: false,
                                    resolved_service_id: Some(matched.service_id),
                                    resolved_service_name: Some(matched.service_name.clone()),
                                    resolved_service_track_id: matched.service_track_id.clone(),
                                    resolved_quality: Some(cand_q.to_string()),
                                    reason: q_decision.user_message.clone(),
                                    match_method: Some("exact_isrc".to_string()),
                                    quality_decision: Some(q_decision),
                                },
                            );
                        } else {
                            results_by_id.insert(
                                tid,
                                TrackPreflightResult {
                                    track_id: tid,
                                    title: meta.title.clone(),
                                    artist: meta.artist.clone(),
                                    album: meta.album.clone(),
                                    status: DownloadPreflightStatus::ReadyFallbackExactIdentity,
                                    is_eligible: true,
                                    resolved_service_id: Some(matched.service_id),
                                    resolved_service_name: Some(matched.service_name.clone()),
                                    resolved_service_track_id: matched.service_track_id.clone(),
                                    resolved_quality: Some(q_decision.effective_quality.clone()),
                                    reason: format!(
                                        "Resolved fallback via exact ISRC ({})",
                                        isrc_code
                                    ),
                                    match_method: Some("exact_isrc".to_string()),
                                    quality_decision: Some(q_decision),
                                },
                            );
                        }
                        continue;
                    }
                }
                still_unresolved.push(tid);
            }
            unresolved_ids = still_unresolved;
        }

        // 4B. Exact MusicBrainz Recording ID batch lookup
        if !unresolved_ids.is_empty() {
            let mut unique_mbids: Vec<String> = Vec::new();
            let mut seen_mbid_keys: HashSet<String> = HashSet::new();
            for &tid in &unresolved_ids {
                if let Some(mb_code) = meta_by_id
                    .get(&tid)
                    .and_then(|m| m.musicbrainz_id.as_deref())
                    .filter(|s| !s.trim().is_empty())
                {
                    if seen_mbid_keys.insert(mb_code.to_string()) {
                        unique_mbids.push(mb_code.to_string());
                    }
                }
            }

            if !unique_mbids.is_empty() {
                let mut mb_matches_map: HashMap<String, Vec<BatchCandSource>> = HashMap::new();
                for chunk in unique_mbids.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
                    let mut qb = sqlx::QueryBuilder::new(
                        r#"
                        SELECT t2.musicbrainz_id as match_key,
                               ts.service_id,
                               s.name as service_name,
                               ts.service_track_id,
                               ts.format,
                               ts.bit_depth,
                               ts.sample_rate,
                               ts.quality_score
                        FROM track_sources ts
                        JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
                        JOIN tracks t2 ON t2.id = ts.track_id
                        WHERE t2.musicbrainz_id IN (
                        "#,
                    );
                    let mut sep = qb.separated(", ");
                    for code in chunk {
                        sep.push_bind(code);
                    }
                    qb.push(
                        ") AND ts.available = 1 \
                         AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != '' \
                         AND COALESCE(ts.availability_status, '') NOT IN ('stale_404', 'not_found')",
                    );
                    let rows: Vec<FallbackKeySourceRow> = qb
                        .build_query_as()
                        .fetch_all(db)
                        .await
                        .map_err(preflight_read_error)?;
                    for row in rows {
                        let active_accounts = active_accounts_by_service
                            .get(&row.service_id)
                            .copied()
                            .unwrap_or(0);
                        mb_matches_map
                            .entry(row.match_key)
                            .or_default()
                            .push(BatchCandSource {
                                id: 0,
                                service_id: row.service_id,
                                service_name: row.service_name,
                                service_track_id: row.service_track_id,
                                format: row.format,
                                bit_depth: row.bit_depth,
                                sample_rate: row.sample_rate,
                                quality_score: row.quality_score,
                                available: 1,
                                availability_status: None,
                                active_accounts,
                                supports_download: 1,
                            });
                    }
                }
                for cands in mb_matches_map.values_mut() {
                    sort_fallback_candidates(cands);
                }

                let mut still_unresolved = Vec::with_capacity(unresolved_ids.len());
                for tid in unresolved_ids {
                    let meta = &meta_by_id[&tid];
                    let mb_code = meta
                        .musicbrainz_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty());
                    let matched_list = mb_code.and_then(|c| mb_matches_map.get(c));

                    if let (Some(mb_code), Some(mb_matches)) = (mb_code, matched_list) {
                        if mb_matches.iter().any(|c| !switched_off(&c.service_name)) {
                            let with_active: Vec<&BatchCandSource> = mb_matches
                                .iter()
                                .filter(|c| {
                                    c.active_accounts > 0
                                        && !switched_off(&c.service_name)
                                        && eff_svc_ref.is_none_or(|req| {
                                            !c.service_name.eq_ignore_ascii_case(req)
                                        })
                                })
                                .collect();

                            if with_active.is_empty() {
                                results_by_id.insert(
                                    tid,
                                    TrackPreflightResult {
                                        track_id: tid,
                                        title: meta.title.clone(),
                                        artist: meta.artist.clone(),
                                        album: meta.album.clone(),
                                        status: DownloadPreflightStatus::RequiresAuth,
                                        is_eligible: false,
                                        resolved_service_id: None,
                                        resolved_service_name: None,
                                        resolved_service_track_id: None,
                                        resolved_quality: None,
                                        reason: "Exact MusicBrainz match found on provider but no active authenticated account".to_string(),
                                        match_method: Some("musicbrainz_recording_id".to_string()),
                                        quality_decision: None,
                                    },
                                );
                                continue;
                            }

                            let matched = with_active[0];
                            let cand_tier = classify_audio_tier(
                                matched.bit_depth.map(|v| v as i32),
                                matched.sample_rate.map(|v| v as i32),
                                None,
                                matched.format.as_deref(),
                            );
                            let cand_q = cand_tier.as_str();
                            let req_q = requested_quality.unwrap_or(cand_q);
                            let origin_service_name = origin_service_by_id
                                .get(&tid)
                                .map(String::as_str)
                                .unwrap_or("unknown");
                            let q_decision = QualityPolicy::evaluate_preflight(
                                req_q,
                                Some(cand_q),
                                matched.format.as_deref(),
                                matched.bit_depth,
                                origin_service_name,
                                &matched.service_name,
                                strict_quality,
                                allow_fallback,
                            );

                            if q_decision.decision == QualityDecisionKind::RejectedQuality {
                                results_by_id.insert(
                                    tid,
                                    TrackPreflightResult {
                                        track_id: tid,
                                        title: meta.title.clone(),
                                        artist: meta.artist.clone(),
                                        album: meta.album.clone(),
                                        status: DownloadPreflightStatus::RejectedQuality,
                                        is_eligible: false,
                                        resolved_service_id: Some(matched.service_id),
                                        resolved_service_name: Some(matched.service_name.clone()),
                                        resolved_service_track_id: matched.service_track_id.clone(),
                                        resolved_quality: Some(cand_q.to_string()),
                                        reason: q_decision.user_message.clone(),
                                        match_method: Some("musicbrainz_recording_id".to_string()),
                                        quality_decision: Some(q_decision),
                                    },
                                );
                            } else {
                                results_by_id.insert(
                                    tid,
                                    TrackPreflightResult {
                                        track_id: tid,
                                        title: meta.title.clone(),
                                        artist: meta.artist.clone(),
                                        album: meta.album.clone(),
                                        status: DownloadPreflightStatus::ReadyFallbackExactIdentity,
                                        is_eligible: true,
                                        resolved_service_id: Some(matched.service_id),
                                        resolved_service_name: Some(matched.service_name.clone()),
                                        resolved_service_track_id: matched.service_track_id.clone(),
                                        resolved_quality: Some(
                                            q_decision.effective_quality.clone(),
                                        ),
                                        reason: format!(
                                            "Resolved fallback via MusicBrainz Recording ID ({})",
                                            mb_code
                                        ),
                                        match_method: Some("musicbrainz_recording_id".to_string()),
                                        quality_decision: Some(q_decision),
                                    },
                                );
                            }
                            continue;
                        }
                    }
                    still_unresolved.push(tid);
                }
                unresolved_ids = still_unresolved;
            }
        }
    }

    // 5. Phase 3: Bounded-concurrency live catalog resolution (S197/#739).
    // No SQLite write transaction is held across any HTTP await.
    if !unresolved_ids.is_empty() && !catalog_services.is_empty() {
        let mut live_candidates = Vec::new();
        let mut non_live_unresolved = Vec::new();

        for tid in unresolved_ids {
            let meta = &meta_by_id[&tid];
            let duration_ms = meta.duration_ms.unwrap_or(0);
            let isrc = meta.isrc.as_deref().filter(|s| !s.trim().is_empty());
            let searchable = isrc.is_some()
                || (meta.artist.is_some() && duration_ms > 0 && !meta.title.trim().is_empty());
            if s197_should_attempt_live_resolution(searchable, eff_svc_ref) {
                live_candidates.push(tid);
            } else {
                non_live_unresolved.push(tid);
            }
        }

        let live_results: Vec<(i64, Option<CatalogSource>)> = stream::iter(live_candidates)
            .map(|tid| {
                let meta = meta_by_id[&tid].clone();
                let services = catalog_services.clone();
                async move {
                    let duration_ms = meta.duration_ms.unwrap_or(0);
                    let isrc = meta.isrc.as_deref().filter(|s| !s.trim().is_empty());
                    let expected_identity = crate::download::identity::IdentityCandidate::new(
                        meta.title.clone(),
                        meta.artist.clone().unwrap_or_default(),
                        duration_ms,
                    )
                    .with_release(meta.album.clone(), meta.track_number);
                    let hit = resolve_catalog_source_with_services(
                        db,
                        tid,
                        isrc,
                        &expected_identity,
                        eff_svc_ref,
                        &services,
                    )
                    .await;
                    (tid, hit)
                }
            })
            .buffer_unordered(BATCH_LIVE_RESOLUTION_CONCURRENCY)
            .collect()
            .await;

        let mut persisted_recheck_ids = Vec::new();
        let mut next_unresolved = non_live_unresolved;

        for (tid, hit) in live_results {
            match hit {
                Some(hit) if hit.borrowed => {
                    let meta = &meta_by_id[&tid];
                    let origin_service_name = origin_service_by_id
                        .get(&tid)
                        .map(String::as_str)
                        .unwrap_or("unknown");
                    let cand_tier = classify_audio_tier(hit.bit_depth, hit.sample_rate, None, None);
                    let cand_q = cand_tier.as_str();
                    let q_decision = QualityPolicy::evaluate_preflight(
                        requested_quality.unwrap_or(cand_q),
                        Some(cand_q),
                        Some("FLAC"),
                        hit.bit_depth.map(i64::from),
                        origin_service_name,
                        &hit.service_name,
                        strict_quality,
                        allow_fallback,
                    );
                    let rejected = q_decision.decision == QualityDecisionKind::RejectedQuality;
                    results_by_id.insert(
                        tid,
                        TrackPreflightResult {
                            track_id: tid,
                            title: meta.title.clone(),
                            artist: meta.artist.clone(),
                            album: meta.album.clone(),
                            status: if rejected {
                                DownloadPreflightStatus::RejectedQuality
                            } else {
                                DownloadPreflightStatus::ReadyFallbackExactIdentity
                            },
                            is_eligible: !rejected,
                            resolved_service_id: Some(hit.service_id),
                            resolved_service_name: Some(hit.service_name),
                            resolved_service_track_id: Some(hit.service_track_id),
                            resolved_quality: Some(q_decision.effective_quality.clone()),
                            reason: if rejected {
                                q_decision.user_message.clone()
                            } else {
                                "Resolved from the provider catalogue".to_string()
                            },
                            match_method: Some("catalog_search".to_string()),
                            quality_decision: Some(q_decision),
                        },
                    );
                }
                Some(_) => {
                    persisted_recheck_ids.push(tid);
                }
                None => {
                    next_unresolved.push(tid);
                }
            }
        }

        // Re-evaluate tracks whose live catalog hit was persisted into track_sources
        // using a single chunked refresh (never re-querying service_preferences).
        if !persisted_recheck_ids.is_empty() {
            for &tid in &persisted_recheck_ids {
                sources_by_id.remove(&tid);
                origin_service_by_id.remove(&tid);
            }
            for chunk in persisted_recheck_ids.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
                let mut qb = sqlx::QueryBuilder::new(
                    r#"
                    SELECT ts.id,
                           ts.track_id,
                           ts.service_id,
                           s.name as service_name,
                           ts.service_track_id,
                           ts.format,
                           ts.bit_depth,
                           ts.sample_rate,
                           ts.quality_score,
                           COALESCE(ts.available, 1) as available,
                           ts.availability_status,
                           COALESCE(s.supports_download, 0) as supports_download
                    FROM track_sources ts
                    JOIN services s ON s.id = ts.service_id
                    WHERE ts.track_id IN (
                    "#,
                );
                let mut sep = qb.separated(", ");
                for &tid in chunk {
                    sep.push_bind(tid);
                }
                qb.push(") ORDER BY ts.id ASC");
                let rows: Vec<BatchSourceRow> = qb
                    .build_query_as()
                    .fetch_all(db)
                    .await
                    .map_err(preflight_read_error)?;
                for row in rows {
                    origin_service_by_id
                        .entry(row.track_id)
                        .or_insert_with(|| row.service_name.clone());
                    let active_accounts = active_accounts_by_service
                        .get(&row.service_id)
                        .copied()
                        .unwrap_or(0);
                    sources_by_id
                        .entry(row.track_id)
                        .or_default()
                        .push(BatchCandSource {
                            id: row.id,
                            service_id: row.service_id,
                            service_name: row.service_name,
                            service_track_id: row.service_track_id,
                            format: row.format,
                            bit_depth: row.bit_depth,
                            sample_rate: row.sample_rate,
                            quality_score: row.quality_score,
                            available: row.available,
                            availability_status: row.availability_status,
                            active_accounts,
                            supports_download: row.supports_download,
                        });
                }
            }

            for tid in persisted_recheck_ids {
                let meta = &meta_by_id[&tid];
                let all_sources = sources_by_id.get(&tid).map(Vec::as_slice).unwrap_or(&[]);
                let origin_service_name = origin_service_by_id
                    .get(&tid)
                    .map(String::as_str)
                    .unwrap_or("unknown");
                if let Some(res) = evaluate_direct(tid, meta, all_sources, origin_service_name) {
                    results_by_id.insert(tid, res);
                } else {
                    next_unresolved.push(tid);
                }
            }
        }

        unresolved_ids = next_unresolved;
    }

    // 6. Phase 4: Chunked loose-title fallback using the expression index
    // `idx_tracks_lower_trim_title` on `tracks(LOWER(TRIM(title)))`.
    if allow_fallback && !unresolved_ids.is_empty() {
        let mut unique_norm_titles: Vec<String> = Vec::new();
        let mut seen_titles: HashSet<String> = HashSet::new();
        for &tid in &unresolved_ids {
            let norm_title = sqlite_lower_trim(&meta_by_id[&tid].title);
            if seen_titles.insert(norm_title.clone()) {
                unique_norm_titles.push(norm_title);
            }
        }

        let mut loose_title_hits: HashSet<String> = HashSet::new();
        for chunk in unique_norm_titles.chunks(PREFLIGHT_SQL_CHUNK_SIZE) {
            let mut qb = sqlx::QueryBuilder::new(
                r#"
                SELECT DISTINCT LOWER(TRIM(t2.title)) as norm_title, s.name as service_name
                FROM tracks t2
                JOIN track_sources ts ON ts.track_id = t2.id
                JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
                WHERE LOWER(TRIM(t2.title)) IN (
                "#,
            );
            let mut sep = qb.separated(", ");
            for nt in chunk {
                sep.push_bind(nt);
            }
            qb.push(
                ") AND ts.available = 1 \
                 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''",
            );
            let rows: Vec<(String, String)> = qb
                .build_query_as()
                .fetch_all(db)
                .await
                .map_err(preflight_read_error)?;
            for (norm_title, service_name) in rows {
                if !switched_off(&service_name) {
                    loose_title_hits.insert(norm_title);
                }
            }
        }

        let mut still_unresolved = Vec::with_capacity(unresolved_ids.len());
        for tid in unresolved_ids {
            let meta = &meta_by_id[&tid];
            let norm_title = sqlite_lower_trim(&meta.title);
            if loose_title_hits.contains(&norm_title) {
                results_by_id.insert(
                    tid,
                    TrackPreflightResult {
                        track_id: tid,
                        title: meta.title.clone(),
                        artist: meta.artist.clone(),
                        album: meta.album.clone(),
                        status: DownloadPreflightStatus::AmbiguousSource,
                        is_eligible: false,
                        resolved_service_id: None,
                        resolved_service_name: None,
                        resolved_service_track_id: None,
                        resolved_quality: None,
                        reason: "Only loose title/artist candidate exists without exact ISRC or MusicBrainz identity proof; automatic enqueuing blocked".to_string(),
                        match_method: Some("loose_title_artist".to_string()),
                        quality_decision: None,
                    },
                );
            } else {
                still_unresolved.push(tid);
            }
        }
        unresolved_ids = still_unresolved;
    }

    // 7. Phase 5: Determine reason for remaining unresolvable cases.
    for tid in unresolved_ids {
        let meta = &meta_by_id[&tid];
        let all_sources = sources_by_id.get(&tid).map(Vec::as_slice).unwrap_or(&[]);
        let switched_off_source = all_sources
            .iter()
            .find(|c| c.supports_download == 1 && switched_off(&c.service_name))
            .map(|c| c.service_name.clone());

        if let Some(service) = switched_off_source {
            results_by_id.insert(
                tid,
                TrackPreflightResult {
                    track_id: tid,
                    title: meta.title.clone(),
                    artist: meta.artist.clone(),
                    album: meta.album.clone(),
                    status: DownloadPreflightStatus::NoDownloadProvider,
                    is_eligible: false,
                    resolved_service_id: None,
                    resolved_service_name: None,
                    resolved_service_track_id: None,
                    resolved_quality: None,
                    reason: format!(
                        "Downloads are turned off for {service} in Settings › Services"
                    ),
                    match_method: None,
                    quality_decision: None,
                },
            );
            continue;
        }

        if let Some(Some(err)) = failed_error_by_id.get(&tid) {
            if err.contains("404") || err.contains("NotFound") || err.contains("StaleSource") {
                results_by_id.insert(
                    tid,
                    TrackPreflightResult {
                        track_id: tid,
                        title: meta.title.clone(),
                        artist: meta.artist.clone(),
                        album: meta.album.clone(),
                        status: DownloadPreflightStatus::StaleSource,
                        is_eligible: false,
                        resolved_service_id: None,
                        resolved_service_name: None,
                        resolved_service_track_id: None,
                        resolved_quality: None,
                        reason: "Source is stale/404 on streaming provider and no exact fallback was found".to_string(),
                        match_method: None,
                        quality_decision: None,
                    },
                );
                continue;
            } else if err.contains("429") || err.contains("Network") || err.contains("timeout") {
                results_by_id.insert(
                    tid,
                    TrackPreflightResult {
                        track_id: tid,
                        title: meta.title.clone(),
                        artist: meta.artist.clone(),
                        album: meta.album.clone(),
                        status: DownloadPreflightStatus::NetworkRetryable,
                        is_eligible: false,
                        resolved_service_id: None,
                        resolved_service_name: None,
                        resolved_service_track_id: None,
                        resolved_quality: None,
                        reason: "Transient network or rate limit failure retryable".to_string(),
                        match_method: None,
                        quality_decision: None,
                    },
                );
                continue;
            }
        }

        results_by_id.insert(
            tid,
            TrackPreflightResult {
                track_id: tid,
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                album: meta.album.clone(),
                status: DownloadPreflightStatus::NoDownloadProvider,
                is_eligible: false,
                resolved_service_id: None,
                resolved_service_name: None,
                resolved_service_track_id: None,
                resolved_quality: None,
                reason: "Spotify tracks cannot be downloaded directly and no matching downloadable provider source (Qobuz/Tidal) was found".to_string(),
                match_method: None,
                quality_decision: None,
            },
        );
    }

    // 8. Reassemble in the exact input `track_ids` order.
    let mut ordered = Vec::with_capacity(track_ids.len());
    for &tid in track_ids {
        if let Some(res) = results_by_id.get(&tid) {
            ordered.push(res.clone());
        }
    }

    Ok(ordered)
}

// ==============================================
// S197: LIVE ISRC RESOLUTION HELPERS
// ==============================================

/// S197: pure decision — should this preflight run a catalogue search round?
///
/// Only when there is an identity to search with (an ISRC, or title, artist
/// and duration) and no explicit service request excludes both live-capable
/// providers. Extracted pure so regression tests can
/// cover the Qobuz side without network access (QobuzClient has no injectable
/// base URL, so only the Tidal leg is exercised over mock HTTP).
pub fn s197_should_attempt_live_resolution(
    searchable: bool,
    eff_req_service: Option<&str>,
) -> bool {
    if !searchable {
        return false;
    }
    match eff_req_service {
        None => true,
        Some(req) => req.eq_ignore_ascii_case("tidal") || req.eq_ignore_ascii_case("qobuz"),
    }
}

/// S197: mirror of `QobuzClient::compute_quality_score` + column mapping used by
/// the Qobuz import path (`format='FLAC'`, sample rate stored in Hz).
pub fn s197_qobuz_quality_fields(
    bit_depth: Option<i32>,
    sample_rate_khz: Option<f64>,
) -> (Option<i32>, Option<i32>, i32) {
    let quality_score =
        1000 + bit_depth.map_or(0, |d| d * 10) + sample_rate_khz.map_or(0, |r| (r as i32).min(200));
    (
        bit_depth,
        sample_rate_khz.map(|r| (r * 1000.0) as i32),
        quality_score,
    )
}

/// True for credential errors that mean "no usable connected session" — these
/// are silent skips per the S197 contract, unlike search/network failures.
fn s197_is_missing_session_error(err: &str) -> bool {
    err.contains("account not connected") || err.starts_with("RequiresAuth")
}

/// Un 401 de una búsqueda es un veredicto sobre la cuenta: se comprueba y,
/// confirmado, la cuenta queda marcada y las búsquedas siguientes ni salen.
async fn session_expired_on_search(db: &crate::DbPool, service: &str, error: &str) -> bool {
    use crate::services::session_verdict;
    if !session_verdict::mentions_unauthorized(error)
        && !session_verdict::is_blocked_response(error)
    {
        return false;
    }
    let transport = crate::commands::account_refresh::ProductionRefreshTransport::default();
    matches!(
        session_verdict::verify(db, service, None, &transport).await,
        session_verdict::Verdict::Expired | session_verdict::Verdict::Blocked
    )
}

/// S197: the identity rule `download::edition_gate` orders catalogue hits with.
/// Pure selector over same-ISRC provider hits. Never picks a hit whose
/// provider metadata contradicts the canonical track on BOTH title and
/// duration (observed live: two different Qobuz recordings sharing one ISRC);
/// among the rest the strongest evidence wins, ties keep catalogue order.
/// `None` means "do not lock any of these": either no hits or every hit
/// contradicted the canonical track.
pub fn s197_pick_identity_hit(
    expected: &crate::download::identity::IdentityCandidate,
    candidates: &[crate::download::identity::IdentityCandidate],
) -> Option<usize> {
    crate::download::identity::pick_identity_candidate_for(expected, candidates)
}

/// Page size of the same-ISRC copies Tidal lookup. Compilations can number in
/// the hundreds (191 for one Motown single); the API accepts this page size and
/// further pages are read when one fills up (#578).
const S197_TIDAL_ISRC_COPIES: i32 = 300;
/// Page size of the text search used when a track has no usable ISRC.
const CATALOG_TEXT_SEARCH_LIMIT: i32 = 25;
/// Same-ISRC copies asked to Qobuz.
const S197_QOBUZ_ISRC_COPIES: i32 = 50;
/// Releases looked up to tell an album from a compilation (#664). Past this the
/// delivery gate re-decides with the downloaded release.
const S197_TIDAL_ALBUM_LOOKUPS: usize = 12;

/// A downloadable source found in a provider catalogue.
#[derive(Clone)]
pub(crate) struct CatalogSource {
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    quality_score: Option<i32>,
    /// The provider item is already the source of another library track (the
    /// same recording imported on another release). It is not moved there:
    /// the queue row carries the identity and the resolver reads it back.
    pub borrowed: bool,
    /// What the provider says the item's release is (#830).
    pub release_kind: crate::download::resolver::ReleaseKind,
    /// Catalogue duration of the item, for the ±2 s text rule of #830.
    pub duration_ms: i64,
    /// Title of the item and of its release as the catalogue spells them (#860).
    pub title: String,
    pub release_title: Option<String>,
}

/// How a catalogue is searched: the exact identifier first, then the text.
#[derive(Clone, Copy)]
enum CatalogQuery<'a> {
    Isrc(&'a str),
    Metadata,
}

async fn s197_tidal_client(db: &crate::DbPool) -> Result<crate::services::TidalClient, String> {
    // Client acquisition copied verbatim from import_tidal_library (commands/service.rs):
    // load_service_credentials → access_token/user_id/country_code → TidalClient.
    let (_account_id, creds) = load_service_credentials(db, "tidal").await?;
    let access_token = creds["access_token"]
        .as_str()
        .ok_or("Missing access token in stored credentials")?
        .to_string();
    let user_id = creds["user_id"]
        .as_str()
        .or_else(|| creds["user"]["userId"].as_str())
        .unwrap_or("0")
        .to_string();
    let country = creds["country_code"]
        .as_str()
        .or_else(|| creds["user"]["countryCode"].as_str())
        .unwrap_or("US")
        .to_string();

    let mut client =
        crate::services::TidalClient::new(access_token).with_user(user_id.clone(), country.clone());
    // S197 test seam: redirect the API base to a local mock server. Never set in
    // production; production traffic keeps TIDAL_API_BASE untouched.
    if let Ok(base) = std::env::var("SYNCIFY_S197_TIDAL_BASE_URL") {
        if !base.trim().is_empty() {
            client = client.with_base_url(base);
        }
    }
    Ok(client)
}

/// Text sent to the catalogue search: first credited artist plus the title.
fn catalog_search_text(expected: &crate::download::identity::IdentityCandidate) -> String {
    let artist = expected.artist.split(',').next().unwrap_or("").trim();
    format!("{} {}", artist, expected.title.trim())
}

/// A text hit's title with its separate `version` field, so "Live" and
/// "Acoustic" are visible to the identity gate.
fn title_with_version(title: &str, version: Option<&str>) -> String {
    match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(version) => format!("{title} ({version})"),
        None => title.to_string(),
    }
}

/// Provider hits that may be locked for `expected`, best first, through the
/// shared identity and edition gate (#664). Logs why none can.
/// Ranks catalogue hits through the identity and edition gate. A text query
/// with a known `catalog_isrc` then puts the hits with that ISRC first (#939
/// point 2): album title and track position never outrank the ISRC.
fn rank_catalog_hits<'a>(
    provider: &str,
    query: CatalogQuery<'_>,
    expected: &crate::download::identity::IdentityCandidate,
    editions: &[crate::download::edition_gate::CatalogEdition],
    coverage: crate::download::resolver::DiscoveryCoverage,
    catalog_isrc: Option<&str>,
    hit_isrc: impl Fn(usize) -> Option<&'a str>,
) -> Vec<usize> {
    use crate::download::edition_gate::{prefer_catalog_isrc, rank_editions, CatalogProof};
    let proof = match query {
        CatalogQuery::Isrc(_) => CatalogProof::Isrc,
        CatalogQuery::Metadata => CatalogProof::Text,
    };
    let ranked = rank_editions(expected, proof, editions, coverage).unwrap_or_else(|reason| {
        if !editions.is_empty() {
            tracing::warn!(
                "[S197] {} returned {} catalogue hit(s) for '{}' ({} ms); none can be locked: {:?}",
                provider,
                editions.len(),
                expected.title,
                expected.duration_ms,
                reason
            );
        }
        Vec::new()
    });
    match query {
        CatalogQuery::Metadata => prefer_catalog_isrc(ranked, catalog_isrc, hit_isrc),
        CatalogQuery::Isrc(_) => ranked,
    }
}

/// Whether the choice of `top` depends on knowing if its release is a
/// compilation.
fn s197_release_matters(
    expected: &crate::download::identity::IdentityCandidate,
    top: &crate::download::edition_gate::CatalogEdition,
    ranked: usize,
) -> bool {
    if top.release_kind != crate::download::resolver::ReleaseKind::Unknown {
        return false;
    }
    match expected.album.as_deref() {
        Some(want) => !top
            .identity
            .album
            .as_deref()
            .is_some_and(|got| crate::download::identity::same_release_title(want, got)),
        None => ranked > 1,
    }
}

async fn search_tidal_catalog(
    db: &crate::DbPool,
    query: CatalogQuery<'_>,
    expected: &crate::download::identity::IdentityCandidate,
    classify_releases: bool,
    catalog_isrc: Option<&str>,
) -> Result<Vec<CatalogSource>, String> {
    use crate::download::edition_gate::{coverage_of, CatalogEdition};
    use crate::download::resolver::ReleaseKind;
    let client = s197_tidal_client(db).await?;

    let (mut candidates, page_size) = match query {
        // One ISRC can sit on the album, its reissues and hundreds of
        // compilations: fetch them all so the canonical release is among them.
        CatalogQuery::Isrc(isrc) => (
            client
                .search_isrc_candidates_all(isrc, S197_TIDAL_ISRC_COPIES)
                .await?,
            S197_TIDAL_ISRC_COPIES * 10,
        ),
        CatalogQuery::Metadata => (
            client
                .search_track(&catalog_search_text(expected), CATALOG_TEXT_SEARCH_LIMIT)
                .await?,
            CATALOG_TEXT_SEARCH_LIMIT,
        ),
    };
    let coverage = coverage_of(candidates.len(), page_size as usize);
    // Ties keep catalogue order, so list the HIRES_LOSSLESS copies first: the
    // device-code session streams those as FLAC and the CD-only ones as AAC.
    candidates.sort_by_key(|hit| !hit.hires);
    let mut editions: Vec<CatalogEdition> = candidates
        .iter()
        .map(|hit| {
            let title = match query {
                CatalogQuery::Isrc(_) => hit.title.clone(),
                CatalogQuery::Metadata => title_with_version(&hit.title, hit.version.as_deref()),
            };
            CatalogEdition {
                service_track_id: hit.track_id.clone(),
                identity: crate::download::identity::IdentityCandidate::new(
                    title,
                    hit.artist.clone(),
                    hit.duration_ms,
                )
                .with_release(hit.album.clone(), hit.track_number),
                release_kind: ReleaseKind::from_provider_evidence(
                    hit.release_type.as_deref(),
                    hit.release_artist.as_deref(),
                ),
            }
        })
        .collect();

    let mut ranked = rank_catalog_hits(
        "Tidal",
        query,
        expected,
        &editions,
        coverage,
        catalog_isrc,
        |i| candidates[i].isrc.as_deref(),
    );
    // Track listings usually omit what kind of release a copy is on.
    let mut asked = std::collections::HashSet::new();
    while let Some(&top) = ranked.first() {
        if asked.len() >= S197_TIDAL_ALBUM_LOOKUPS
            || !s197_release_matters(expected, &editions[top], ranked.len())
        {
            break;
        }
        let Some(album_id) = candidates[top].album_id else {
            break;
        };
        if !asked.insert(album_id) {
            break;
        }
        let kind = match client.get_album(album_id).await {
            Ok(album) => ReleaseKind::from_provider_evidence(
                album.album_type.as_deref(),
                album.release_artist().as_deref(),
            ),
            Err(e) => {
                tracing::warn!(album_id, error = %e, "[S197] Tidal release lookup failed");
                break;
            }
        };
        for (edition, hit) in editions.iter_mut().zip(&candidates) {
            if hit.album_id == Some(album_id) {
                edition.release_kind = kind;
            }
        }
        ranked = rank_catalog_hits(
            "Tidal",
            query,
            expected,
            &editions,
            coverage,
            catalog_isrc,
            |i| candidates[i].isrc.as_deref(),
        );
    }

    // #830: choosing the original release needs every copy's kind, not only the
    // top one's. One lookup per distinct release, bounded like the loop above.
    if classify_releases {
        for &i in &ranked {
            if asked.len() >= S197_TIDAL_ALBUM_LOOKUPS {
                break;
            }
            let Some(album_id) = candidates[i].album_id else {
                continue;
            };
            if editions[i].release_kind != ReleaseKind::Unknown || !asked.insert(album_id) {
                continue;
            }
            match client.get_album(album_id).await {
                Ok(album) => {
                    let kind = ReleaseKind::from_provider_evidence(
                        album.album_type.as_deref(),
                        album.release_artist().as_deref(),
                    );
                    for (edition, hit) in editions.iter_mut().zip(&candidates) {
                        if hit.album_id == Some(album_id) {
                            edition.release_kind = kind;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(album_id, error = %e, "[S197] Tidal release lookup failed");
                }
            }
        }
        ranked = rank_catalog_hits(
            "Tidal",
            query,
            expected,
            &editions,
            coverage,
            catalog_isrc,
            |i| candidates[i].isrc.as_deref(),
        );
    }

    Ok(ranked
        .into_iter()
        .map(|i| {
            let hit = &candidates[i];
            let (bit_depth, sample_rate) = client.parse_quality(&hit.quality);
            CatalogSource {
                service_id: 0,
                service_name: "tidal".to_string(),
                service_track_id: hit.track_id.clone(),
                bit_depth,
                sample_rate,
                quality_score: None,
                borrowed: false,
                release_kind: editions[i].release_kind,
                duration_ms: hit.duration_ms,
                title: editions[i].identity.title.clone(),
                release_title: editions[i].identity.album.clone(),
            }
        })
        .collect())
}

async fn search_qobuz_catalog(
    db: &crate::DbPool,
    query: CatalogQuery<'_>,
    expected: &crate::download::identity::IdentityCandidate,
    catalog_isrc: Option<&str>,
) -> Result<Vec<CatalogSource>, String> {
    use crate::download::edition_gate::{coverage_of, CatalogEdition};
    // Con una cuenta bloqueada no se busca con otra del mismo servicio.
    if crate::services::session_verdict::is_provider_blocked(db, "qobuz").await {
        return Err("RequiresAuth: Qobuz blocked this account".to_string());
    }
    // Client acquisition copied verbatim from import_qobuz_library / sync paths:
    // load_service_credentials → app_id/secret (env fallback) → shared S186 token
    // resolver → QobuzClient::new_with_token.
    let (account_id, creds) = load_service_credentials(db, "qobuz").await?;
    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
    let user_auth_token = resolve_qobuz_user_auth_token(db, account_id, &creds).await?;
    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, user_auth_token);

    let (text, page_size) = match query {
        CatalogQuery::Isrc(isrc) => (isrc.to_string(), S197_QOBUZ_ISRC_COPIES),
        CatalogQuery::Metadata => (catalog_search_text(expected), CATALOG_TEXT_SEARCH_LIMIT),
    };
    let mut candidates = client.search_track(&text, page_size).await?;
    let coverage = coverage_of(candidates.len(), page_size as usize);
    if let CatalogQuery::Isrc(isrc) = query {
        candidates.retain(|hit| {
            hit.isrc
                .as_deref()
                .is_some_and(|found| found.eq_ignore_ascii_case(isrc))
        });
    }
    let editions: Vec<CatalogEdition> = candidates
        .iter()
        .map(|hit| {
            let title = match query {
                CatalogQuery::Isrc(_) => hit.title.clone(),
                CatalogQuery::Metadata => title_with_version(&hit.title, hit.version.as_deref()),
            };
            CatalogEdition {
                service_track_id: hit.track_id.clone(),
                identity: crate::download::identity::IdentityCandidate::new(
                    title,
                    hit.artist.clone(),
                    hit.duration_ms,
                )
                .with_release(hit.album.clone(), None),
                release_kind: crate::download::resolver::ReleaseKind::from_provider_evidence(
                    hit.release_type.as_deref(),
                    hit.release_artist.as_deref(),
                ),
            }
        })
        .collect();

    Ok(rank_catalog_hits(
        "Qobuz",
        query,
        expected,
        &editions,
        coverage,
        catalog_isrc,
        |i| candidates[i].isrc.as_deref(),
    )
    .into_iter()
    .map(|i| {
        let hit = &candidates[i];
        let (bit_depth, sample_rate, quality_score) =
            s197_qobuz_quality_fields(hit.bit_depth, hit.sample_rate);
        CatalogSource {
            service_id: 0,
            service_name: "qobuz".to_string(),
            service_track_id: hit.track_id.clone(),
            bit_depth,
            sample_rate,
            quality_score: Some(quality_score),
            borrowed: false,
            release_kind: editions[i].release_kind,
            duration_ms: hit.duration_ms,
            title: editions[i].identity.title.clone(),
            release_title: editions[i].identity.album.clone(),
        }
    })
    .collect())
}

/// S197 core (#739): find a downloadable source for a track that has none.
///
/// Providers are tried in the configured download priority. Each one is asked
/// by ISRC first and then by text; either way the hit passes the identity gate
/// (see `download::identity`). A hit nobody owns is persisted into
/// `track_sources` with the shape of the import paths; a hit that is already
/// another library track's source is returned as `borrowed` and left where it
/// is. Missing sessions skip silently; search failures log a warning and fall
/// through to the next provider.
///
/// Used by the preflight and, before giving a queue item up, by the worker.
/// `only_service` limits the search to a provider the caller asked for.
pub(crate) async fn resolve_catalog_source(
    db: &crate::DbPool,
    track_id: i64,
    isrc: Option<&str>,
    expected: &crate::download::identity::IdentityCandidate,
    only_service: Option<&str>,
) -> Option<CatalogSource> {
    resolve_catalog_source_skipping(db, track_id, isrc, expected, only_service, &[]).await
}

/// [`resolve_catalog_source`] that never returns a `(service, item)` listed in
/// `skip`: the items the delivery gate already rejected for this track (#939
/// point 1), so the search lands on another edition or another service.
pub(crate) async fn resolve_catalog_source_skipping(
    db: &crate::DbPool,
    track_id: i64,
    isrc: Option<&str>,
    expected: &crate::download::identity::IdentityCandidate,
    only_service: Option<&str>,
    skip: &[(String, String)],
) -> Option<CatalogSource> {
    let services = catalog_services_by_priority(db).await;
    resolve_catalog_source_with_services_skipping(
        db,
        track_id,
        isrc,
        expected,
        only_service,
        skip,
        &services,
    )
    .await
}

/// [`resolve_catalog_source`] using a pre-loaded `catalog_services` slice so
/// batch preflight does not re-query `service_preferences` per track.
async fn resolve_catalog_source_with_services(
    db: &crate::DbPool,
    track_id: i64,
    isrc: Option<&str>,
    expected: &crate::download::identity::IdentityCandidate,
    only_service: Option<&str>,
    catalog_services: &[(String, i64)],
) -> Option<CatalogSource> {
    resolve_catalog_source_with_services_skipping(
        db,
        track_id,
        isrc,
        expected,
        only_service,
        &[],
        catalog_services,
    )
    .await
}

async fn resolve_catalog_source_with_services_skipping(
    db: &crate::DbPool,
    track_id: i64,
    isrc: Option<&str>,
    expected: &crate::download::identity::IdentityCandidate,
    only_service: Option<&str>,
    skip: &[(String, String)],
    catalog_services: &[(String, i64)],
) -> Option<CatalogSource> {
    let isrc = isrc.map(str::trim).filter(|s| !s.is_empty());
    let text_searchable = !expected.title.trim().is_empty()
        && !expected.artist.trim().is_empty()
        && expected.duration_ms > 0;
    let queries: Vec<CatalogQuery<'_>> = isrc
        .map(CatalogQuery::Isrc)
        .into_iter()
        .chain(text_searchable.then_some(CatalogQuery::Metadata))
        .collect();
    if queries.is_empty() {
        return None;
    }
    // #872: el álbum de la biblioteca es una compilación: no puede ser «el álbum
    // del catálogo» que gana a todo. Sin él, el edition gate prefiere el
    // lanzamiento del artista y deja la compilación como último recurso.
    let without_compilation_album;
    let expected = if expected.album.is_some()
        && crate::download::source_refinement::library_album_is_compilation(db, track_id).await
    {
        without_compilation_album = crate::download::identity::IdentityCandidate {
            album: None,
            track_number: None,
            ..expected.clone()
        };
        &without_compilation_album
    } else {
        expected
    };

    for &(ref service_name, service_id) in catalog_services {
        if only_service.is_some_and(|only| !only.eq_ignore_ascii_case(&service_name)) {
            continue;
        }
        for query in &queries {
            let hits = match service_name.as_str() {
                "qobuz" => search_qobuz_catalog(db, *query, expected, isrc).await,
                _ => search_tidal_catalog(db, *query, expected, false, isrc).await,
            };
            let hits = match hits {
                Ok(hits) => hits,
                Err(e) if s197_is_missing_session_error(&e) => {
                    tracing::debug!("[S197] {} skipped (no active session): {}", service_name, e);
                    session_expired_on_search(db, service_name, &e).await;
                    break;
                }
                Err(e) => {
                    tracing::warn!("[S197] {} catalogue search failed: {}", service_name, e);
                    if session_expired_on_search(db, service_name, &e).await {
                        break;
                    }
                    continue;
                }
            };
            for mut hit in hits {
                if skip.iter().any(|(service, item)| {
                    service.eq_ignore_ascii_case(&hit.service_name) && *item == hit.service_track_id
                }) {
                    tracing::debug!(
                        track_id,
                        service = %hit.service_name,
                        service_track_id = %hit.service_track_id,
                        "[939] Catalogue hit already rejected by the delivery gate; skipped"
                    );
                    continue;
                }
                hit.service_id = service_id;
                match claim_catalog_source(db, track_id, &mut hit).await {
                    Ok(true) => {
                        tracing::info!(
                            track_id,
                            service = %hit.service_name,
                            service_track_id = %hit.service_track_id,
                            borrowed = hit.borrowed,
                            "[S197] Catalogue source resolved"
                        );
                        return Some(hit);
                    }
                    Ok(false) => {}
                    Err(e) => tracing::warn!(
                        "[S197] Failed to persist {} source for track {}: {}",
                        hit.service_name,
                        track_id,
                        e
                    ),
                }
            }
        }
    }

    None
}

/// #830: the same recording on a release of the artist's own, for a track whose
/// library album is a compilation.
///
/// Asks `service` by ISRC and then by text (same identity gate as
/// [`resolve_catalog_source`], the text hit also within ±2 s) and keeps the
/// copies on an album, EP or single, best kind first. Compilations and copies of
/// unknown kind never count as the original. The library album is not passed to
/// the ranking: it names a compilation and would pull its own copies to the top.
/// `current_item` is the item the plan already uses on `service`: when it is as
/// good as the best original it stays (`None`: nothing to change).
pub(crate) async fn resolve_original_release_source(
    db: &crate::DbPool,
    track_id: i64,
    isrc: Option<&str>,
    expected: &crate::download::identity::IdentityCandidate,
    service: &str,
    current_item: Option<&str>,
) -> Option<CatalogSource> {
    use crate::download::edition_gate::{
        order_original_releases, original_candidate_kind, original_release_rank,
        simplified_search_title, CatalogProof,
    };
    let isrc = isrc.map(str::trim).filter(|s| !s.is_empty());
    let text_searchable = !expected.title.trim().is_empty()
        && !expected.artist.trim().is_empty()
        && expected.duration_ms > 0;
    // #872: por ISRC, luego por texto con el título completo y después con el
    // título sin sufijo de remaster ni feat. La segunda consulta solo cambia lo
    // que se pregunta al catálogo; la copia se juzga contra el título completo.
    let mut queries: Vec<(CatalogQuery<'_>, Option<String>)> = Vec::new();
    if let Some(isrc) = isrc {
        queries.push((CatalogQuery::Isrc(isrc), None));
    }
    if text_searchable {
        queries.push((CatalogQuery::Metadata, None));
        if let Some(simplified) = simplified_search_title(&expected.title) {
            queries.push((CatalogQuery::Metadata, Some(simplified)));
        }
    }
    let (service_name, service_id) = catalog_services_by_priority(db)
        .await
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(service))?;
    let expected = crate::download::identity::IdentityCandidate {
        album: None,
        track_number: None,
        ..expected.clone()
    };

    for (query, search_title) in &queries {
        let search_expected = crate::download::identity::IdentityCandidate {
            title: search_title
                .clone()
                .unwrap_or_else(|| expected.title.clone()),
            ..expected.clone()
        };
        let hits = match service_name.as_str() {
            "qobuz" => search_qobuz_catalog(db, *query, &search_expected, isrc).await,
            _ => search_tidal_catalog(db, *query, &search_expected, true, isrc).await,
        };
        let hits = match hits {
            Ok(hits) => hits,
            Err(e) if s197_is_missing_session_error(&e) => {
                tracing::debug!("[S197] {} skipped (no active session): {}", service_name, e);
                session_expired_on_search(db, &service_name, &e).await;
                return None;
            }
            Err(e) => {
                tracing::warn!("[S197] {} catalogue search failed: {}", service_name, e);
                if session_expired_on_search(db, &service_name, &e).await {
                    return None;
                }
                continue;
            }
        };
        let proof = match query {
            CatalogQuery::Isrc(_) => CatalogProof::Isrc,
            CatalogQuery::Metadata => CatalogProof::Text,
        };
        // #860: el tipo que declara el proveedor no basta: un best-of llega como
        // `album`, y por texto la toma ha de ser la misma (sin «Remaster» ajeno).
        let kinds: Vec<_> = hits
            .iter()
            .map(|hit| {
                original_candidate_kind(
                    hit.release_kind,
                    hit.release_title.as_deref(),
                    proof,
                    &expected.title,
                    &hit.title,
                )
            })
            .collect();
        let copies: Vec<_> = hits
            .iter()
            .zip(&kinds)
            .map(|(hit, kind)| (*kind, hit.duration_ms))
            .collect();
        let mut order = order_original_releases(expected.duration_ms, proof, &copies);
        let best_rank = order.first().and_then(|&i| original_release_rank(kinds[i]));
        if let Some(position) = current_item.and_then(|current| {
            order.iter().position(|&i| {
                hits[i].service_track_id == current && original_release_rank(kinds[i]) == best_rank
            })
        }) {
            // The item in use is already an original of the best kind.
            order.swap(0, position);
        }
        for i in order {
            let mut hit = hits[i].clone();
            if current_item == Some(hit.service_track_id.as_str()) {
                return None;
            }
            hit.service_id = service_id;
            match claim_catalog_source(db, track_id, &mut hit).await {
                Ok(true) => {
                    tracing::info!(
                        track_id,
                        service = %hit.service_name,
                        service_track_id = %hit.service_track_id,
                        borrowed = hit.borrowed,
                        "[S197] Original release source resolved"
                    );
                    return Some(hit);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(
                    "[S197] Failed to persist {} source for track {}: {}",
                    hit.service_name,
                    track_id,
                    e
                ),
            }
        }
    }
    None
}

/// Downloadable catalogues that can be searched, in the configured priority,
/// without those switched off in Settings › Services (S-04).
pub(crate) async fn catalog_services_by_priority(db: &crate::DbPool) -> Vec<(String, i64)> {
    let mut services: Vec<(String, i64)> = sqlx::query_as(
        r#"
        SELECT LOWER(s.name), s.id
        FROM services s
        WHERE LOWER(s.name) IN ('qobuz', 'tidal') AND COALESCE(s.supports_download, 0) = 1
        ORDER BY COALESCE(
                     (SELECT sp.priority FROM service_preferences sp WHERE sp.service_name = s.name),
                     CASE LOWER(s.name) WHEN 'qobuz' THEN 1 ELSE 2 END),
                 s.id
        "#,
    )
    .fetch_all(db)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!("[S197] Failed to read download services: {}", e);
        Vec::new()
    });
    let disabled = crate::download::resolver::disabled_download_services_or_none(db).await;
    services.retain(|(name, _)| !disabled.contains(name));
    services
}

/// Records `hit` for `track_id`. `track_sources` holds one track per provider
/// item, so an item another track already has is never moved (that would take
/// the source away from it): it is borrowed when both are the same recording.
async fn claim_catalog_source(
    db: &crate::DbPool,
    track_id: i64,
    hit: &mut CatalogSource,
) -> Result<bool, sqlx::Error> {
    let owner: Option<i64> = sqlx::query_scalar(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ?",
    )
    .bind(hit.service_id)
    .bind(&hit.service_track_id)
    .fetch_optional(db)
    .await?;

    if let Some(owner) = owner.filter(|owner| *owner != track_id) {
        hit.borrowed =
            crate::download::resolver::same_library_recording(db, track_id, owner).await?;
        return Ok(hit.borrowed);
    }

    sqlx::query(
        r#"
        INSERT INTO track_sources
            (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available)
        VALUES (?, ?, ?, 'FLAC', ?, ?, ?, 1)
        ON CONFLICT(track_id, service_id) DO UPDATE SET
            service_track_id = excluded.service_track_id,
            format = excluded.format,
            bit_depth = excluded.bit_depth,
            sample_rate = excluded.sample_rate,
            quality_score = excluded.quality_score,
            available = 1,
            availability_status = 'unknown_unchecked',
            availability_reason = NULL,
            last_checked = CURRENT_TIMESTAMP
        "#,
    )
    .bind(track_id)
    .bind(hit.service_id)
    .bind(&hit.service_track_id)
    .bind(hit.bit_depth)
    .bind(hit.sample_rate)
    .bind(hit.quality_score)
    .execute(db)
    .await?;
    Ok(true)
}

/// Core logic for batch preflight evaluation without downloading audio.
pub async fn perform_preflight_download_batch(
    db: &crate::DbPool,
    track_ids: Vec<i64>,
    service_name: Option<String>,
    quality_preference: Option<String>,
    strict_quality: Option<bool>,
    allow_fallback: Option<bool>,
) -> Result<PreflightBatchResponse, String> {
    let requested_service = service_name.as_deref();
    let requested_quality = quality_preference.as_deref();
    let strict = strict_quality.unwrap_or(false);
    let fallback = allow_fallback.unwrap_or(true);

    let mut summary = PreflightSummaryCounts::default();
    summary.requested_total = track_ids.len() as i64;

    let tracks_result = evaluate_tracks_preflight_batch(
        db,
        &track_ids,
        requested_service,
        requested_quality,
        strict,
        fallback,
    )
    .await?;

    for res in &tracks_result {
        match res.status {
            DownloadPreflightStatus::ReadyExactSource => {
                summary.ready_exact += 1;
                summary.eligible_total += 1;
            }
            DownloadPreflightStatus::ReadyFallbackExactIdentity => {
                summary.ready_fallback += 1;
                summary.eligible_total += 1;
            }
            DownloadPreflightStatus::AlreadyDownloaded => {
                summary.already_downloaded += 1;
            }
            DownloadPreflightStatus::AlreadyQueued => {
                summary.already_queued += 1;
            }
            DownloadPreflightStatus::NoDownloadProvider => {
                summary.no_download_provider += 1;
            }
            DownloadPreflightStatus::AmbiguousSource => {
                summary.ambiguous_source += 1;
            }
            DownloadPreflightStatus::RejectedQuality => {
                summary.rejected_quality += 1;
            }
            DownloadPreflightStatus::StaleSource => {
                summary.stale_source += 1;
            }
            DownloadPreflightStatus::RequiresAuth => {
                summary.requires_auth += 1;
            }
            DownloadPreflightStatus::NetworkRetryable => {
                summary.network_retryable += 1;
            }
        }
    }

    let est_mb = (summary.eligible_total as f64) * 35.0;

    Ok(PreflightBatchResponse {
        summary,
        tracks: tracks_result,
        estimated_size_mb: est_mb,
    })
}

/// Preflight evaluation for a batch of track IDs (dry-run without downloading audio)
#[tauri::command]
pub async fn preflight_download_batch(
    track_ids: Vec<i64>,
    service_name: Option<String>,
    quality_preference: Option<String>,
    strict_quality: Option<bool>,
    allow_fallback: Option<bool>,
    state: State<'_, AppState>,
) -> Result<PreflightBatchResponse, String> {
    perform_preflight_download_batch(
        &state.db,
        track_ids,
        service_name,
        quality_preference,
        strict_quality,
        allow_fallback,
    )
    .await
}

/// Get the full download queue with track info and source identity
#[tauri::command]
pub async fn get_queue(
    status_filter: Option<String>,
    limit: Option<i64>,
    after_id: Option<i64>,
    order_by_id: Option<bool>,
    ids: Option<Vec<i64>>,
    history: Option<HistoryQuery>,
    state: State<'_, AppState>,
) -> Result<Vec<QueueItem>, String> {
    let newest_first = history.is_some();
    let (before_id, search, job_id, service, failure_classes) = match history {
        Some(h) => (
            h.before_id,
            h.search,
            h.job_id,
            h.service,
            h.failure_classes,
        ),
        None => (None, None, None, None, None),
    };
    let mut items = perform_get_queue_page(
        &state.db,
        QueuePage {
            status_filter,
            limit,
            after_id,
            order_by_id: order_by_id.unwrap_or(false),
            ids,
            newest_first,
            before_id,
            search,
            job_id,
            service,
            failure_classes,
        },
    )
    .await?;
    annotate_blocked_rows(&state.db, &mut items, &state.worker_state.open_providers()).await?;
    Ok(items)
}

/// D-02/D-31: lectura del historial, de la fila más nueva a la más vieja.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQuery {
    pub before_id: Option<i64>,
    pub search: Option<String>,
    pub job_id: Option<i64>,
    pub service: Option<String>,
    pub failure_classes: Option<Vec<String>>,
}

/// Qué parte de la cola leer.
#[derive(Debug, Default)]
pub struct QueuePage {
    /// Un estado de la fila, o [`RETRY_SCHEDULED`].
    pub status_filter: Option<String>,
    pub limit: Option<i64>,
    pub after_id: Option<i64>,
    pub order_by_id: bool,
    pub ids: Option<Vec<i64>>,
    /// Cursor del historial: solo ids menores.
    pub before_id: Option<i64>,
    /// D-02: el historial se lee de la fila más nueva a la más vieja.
    pub newest_first: bool,
    /// D-31: texto buscado en título, artista, álbum, servicio y error.
    pub search: Option<String>,
    /// Filtro por trabajo de descarga (`download_queue.job_id`).
    pub job_id: Option<i64>,
    /// Filtro por servicio normalizado, siguiendo la misma cadena que `itemService`.
    pub service: Option<String>,
    /// Filtro por clases de fallo en filas `failed` (`NULL` mapeado a `unknown`).
    pub failure_classes: Option<Vec<String>>,
}

/// Seudoestado: fallidas con un reintento automático aún por llegar (D-03).
pub const RETRY_SCHEDULED: &str = "retry_scheduled";

/// Filas de la cola. `after_id` limita a las posteriores a ese id (los ids son
/// crecientes): Downloads lo usa para traer solo las filas que no conoce en vez
/// de releer la cola entera.
///
/// `order_by_id` ordena por `id` ascendente (#609) y `newest_first` descendente:
/// el historial pagina con un cursor sobre `id`, y el orden de página y el
/// cursor deben compartir clave o una página salta filas. Sin ellos se conserva
/// el orden de cola (priority/position) que pintan activos y en cola.
pub async fn perform_get_queue(
    db: &crate::DbPool,
    status_filter: Option<String>,
    limit: Option<i64>,
    after_id: Option<i64>,
    order_by_id: Option<bool>,
) -> Result<Vec<QueueItem>, String> {
    perform_get_queue_filtered(db, status_filter, limit, after_id, order_by_id, None).await
}

/// [`perform_get_queue`] acotado, además, a unas filas concretas (`ids`).
pub async fn perform_get_queue_filtered(
    db: &crate::DbPool,
    status_filter: Option<String>,
    limit: Option<i64>,
    after_id: Option<i64>,
    order_by_id: Option<bool>,
    ids: Option<Vec<i64>>,
) -> Result<Vec<QueueItem>, String> {
    perform_get_queue_page(
        db,
        QueuePage {
            status_filter,
            limit,
            after_id,
            order_by_id: order_by_id.unwrap_or(false),
            ids,
            ..QueuePage::default()
        },
    )
    .await
}

pub async fn perform_get_queue_page(
    db: &crate::DbPool,
    page: QueuePage,
) -> Result<Vec<QueueItem>, String> {
    let limit = match page.limit {
        Some(0) | None => 50000,
        Some(l) => l,
    };
    let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        r#"SELECT dq.id, dq.track_id, dq.service_id, dq.service_name, dq.service_track_id, dq.service_album_id,
                  dq.target_title, dq.target_artist, dq.target_album, dq.target_isrc, dq.quality_preference,
                  COALESCE(dq.target_title, t.title) as title,
                  COALESCE(dq.target_artist, (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                   JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id)) as artist,
                  NULLIF(al.cover_art_url, '') as cover_art_url,
                  dq.status, dq.priority, dq.progress_percent, dq.bytes_downloaded,
                  dq.total_bytes, dq.error_message, dq.last_error, dq.retry_count,
                  dq.position, dq.resumable, dq.staging_path,
                  dq.created_at, dq.started_at, dq.completed_at,
                  dq.requested_quality, dq.effective_quality, dq.requested_format, dq.effective_format,
                  dq.quality_decision, dq.provider_fallback_used, dq.quality_fallback_used, dq.decision_reason,
                  COALESCE(dq.effective_service,
                           CASE WHEN dq.status = 'complete' THEN
                               COALESCE(d.effective_service, ds.name) END) as effective_service,
                  COALESCE(dq.origin_service, dq.service_name) as original_service,
                  CASE WHEN dq.status = 'complete' THEN d.file_format END as file_format,
                  CASE WHEN dq.status = 'complete' THEN d.bit_depth END as bit_depth,
                  CASE WHEN dq.status = 'complete' THEN CAST(d.sample_rate AS INTEGER) END as sample_rate,
                  CASE WHEN dq.status = 'complete' THEN d.missing_since END as missing_since,
                  dq.failure_class, dq.failure_detail, dq.job_id, dq.resolved_account_id, dq.next_attempt_at,
                  COALESCE(dq.target_album, al.title) as album
           FROM download_queue dq
           LEFT JOIN tracks t ON t.id = dq.track_id
           LEFT JOIN albums al ON al.id = t.album_id
           LEFT JOIN downloads d ON d.track_id = dq.track_id
           LEFT JOIN services ds ON ds.id = d.source_service_id
           WHERE 1 = 1"#,
    );
    match page.status_filter.as_deref() {
        Some(RETRY_SCHEDULED) => {
            query.push(" AND dq.status = 'failed' AND dq.next_attempt_at > datetime('now')");
        }
        Some(status) => {
            query
                .push(" AND dq.status = ")
                .push_bind(status.to_string());
        }
        None => {}
    }
    if let Some(after_id) = page.after_id {
        query.push(" AND dq.id > ").push_bind(after_id);
    }
    if let Some(before_id) = page.before_id {
        query.push(" AND dq.id < ").push_bind(before_id);
    }
    if let Some(ids) = page.ids {
        query
            .push(" AND dq.id IN (SELECT value FROM json_each(")
            .push_bind(serde_json::json!(ids).to_string())
            .push("))");
    }
    if let Some(job_id) = page.job_id {
        query.push(" AND dq.job_id = ").push_bind(job_id);
    }
    if let Some(service) = page
        .service
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
    {
        query
            .push(
                " AND LOWER(COALESCE(dq.effective_service, \
                 CASE WHEN dq.status = 'complete' THEN COALESCE(d.effective_service, ds.name) END, \
                 dq.service_name, '')) = ",
            )
            .push_bind(service);
    }
    if let Some(classes) = page.failure_classes.filter(|c| !c.is_empty()) {
        query
            .push(" AND dq.status = 'failed' AND COALESCE(dq.failure_class, ")
            .push_bind(UNCLASSIFIED_FAILURE)
            .push(") IN (SELECT value FROM json_each(")
            .push_bind(serde_json::json!(classes).to_string())
            .push("))");
    }
    if let Some(needle) = page
        .search
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        query
            .push(
                " AND instr(LOWER(COALESCE(dq.target_title, t.title, '') || char(10) || \
                 COALESCE(dq.target_artist, (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                 JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id), '') || char(10) || \
                 COALESCE(dq.target_album, al.title, '') || char(10) || \
                 COALESCE(dq.effective_service, dq.service_name, '') || char(10) || \
                 COALESCE(dq.error_message, '')), LOWER(",
            )
            .push_bind(needle)
            .push(")) > 0");
    }
    query.push(if page.newest_first {
        " ORDER BY dq.id DESC"
    } else if page.order_by_id {
        " ORDER BY dq.id ASC"
    } else if page.status_filter.is_some() {
        " ORDER BY dq.priority DESC, dq.position ASC, dq.created_at ASC"
    } else {
        // Sin estado: activos y en cola agrupan arriba.
        " ORDER BY CASE dq.status WHEN 'downloading' THEN 1 WHEN 'queued' THEN 2 \
         WHEN 'failed' THEN 3 ELSE 4 END, dq.priority DESC, dq.position ASC, dq.created_at ASC"
    });
    query.push(" LIMIT ").push_bind(limit);

    let mut items: Vec<QueueItem> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    for item in &mut items {
        item.failure_detail = item
            .failure_detail_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok());
    }
    Ok(items)
}

/// D-04: marca las filas en espera que el claim del worker está saltando, con
/// la misma regla que `DownloadWorker::claim_next_item`.
pub async fn annotate_blocked_rows(
    db: &crate::DbPool,
    items: &mut [QueueItem],
    open_providers: &[String],
) -> Result<(), String> {
    let waiting = |item: &QueueItem| {
        item.status == "queued" || (item.status == "failed" && item.next_attempt_at.is_some())
    };
    if !items.iter().any(waiting) {
        return Ok(());
    }
    let auth_paused: Vec<String> = sqlx::query_scalar(
        "SELECT LOWER(s.name) FROM services s \
         WHERE EXISTS (SELECT 1 FROM accounts a WHERE a.service_id = s.id AND a.state = 'enabled') \
           AND NOT EXISTS (SELECT 1 FROM accounts a WHERE a.service_id = s.id \
                 AND a.state = 'enabled' AND IFNULL(a.credentials_invalid, 0) = 0)",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let can_cross: std::collections::HashSet<i64> = sqlx::query_scalar(
        "SELECT id FROM download_queue WHERE allow_fallback = 1 AND status IN ('queued', 'failed')",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?
    .into_iter()
    .collect();

    let provider_blocked: Vec<String> = sqlx::query_scalar(
        "SELECT LOWER(s.name) FROM services s JOIN accounts a ON a.service_id = s.id \
         WHERE a.state = 'enabled' AND a.invalid_reason = 'account_blocked'",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    for item in items.iter_mut().filter(|item| waiting(item)) {
        let service = item.service_name.as_deref().unwrap_or("").to_lowercase();
        let marked = item
            .failure_class
            .as_deref()
            .and_then(|class| class.strip_prefix("waiting_reconnect:"))
            .is_some_and(|services| {
                // Si lo parado es otro servicio, la fila conserva el mensaje
                // del worker, que lo nombra.
                services.split(',').any(|waited| waited == service)
                    && services
                        .split(',')
                        .all(|service| auth_paused.iter().any(|paused| paused == service))
            });
        // Con `allow_fallback` la fila aún puede salir por otro servicio: no
        // está detenida hasta que el worker lo comprueba y la marca.
        let blocked = provider_blocked.contains(&service)
            || item
                .failure_class
                .as_deref()
                .and_then(|class| class.strip_prefix("waiting_reconnect:"))
                .is_some_and(|services| {
                    services
                        .split(',')
                        .any(|service| provider_blocked.iter().any(|b| b == service))
                });
        let paused = crate::services::session_verdict::is_paused(&service)
            || item
                .failure_class
                .as_deref()
                .and_then(|class| class.strip_prefix("waiting_reconnect:"))
                .is_some_and(|services| {
                    services
                        .split(',')
                        .any(crate::services::session_verdict::is_paused)
                });
        item.blocked_reason = if paused {
            Some("provider_down".to_string())
        } else if blocked {
            Some("account_blocked".to_string())
        } else if marked || (!can_cross.contains(&item.id) && auth_paused.contains(&service)) {
            Some("auth".to_string())
        } else if open_providers.contains(&service) {
            Some("provider_down".to_string())
        } else {
            None
        };
    }
    Ok(())
}

/// Reorder download queue (manual drag-and-drop ordering)
#[tauri::command]
pub async fn reorder_queue(queue_ids: Vec<i64>, state: State<'_, AppState>) -> Result<(), String> {
    perform_reorder_download_queue(&state.db, &queue_ids).await
}

/// D-13: el worker y la vista ordenan por `priority` antes que por `position`,
/// así que escribir solo la posición devolvía la fila a su sitio. Las
/// prioridades que ya había se reparten en el orden nuevo (la fila que sube
/// toma la de su vecina) y la posición desempata.
pub async fn perform_reorder_download_queue(
    db: &crate::DbPool,
    queue_ids: &[i64],
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    let mut priorities: Vec<i64> = sqlx::query_scalar(
        "SELECT priority FROM download_queue WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::json!(queue_ids).to_string())
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    priorities.sort_unstable_by(|a, b| b.cmp(a));

    let mut priorities = priorities.into_iter();
    let mut priority = priorities.next().unwrap_or(0);
    for (pos, id) in queue_ids.iter().enumerate() {
        let updated =
            sqlx::query("UPDATE download_queue SET position = ?, priority = ? WHERE id = ?")
                .bind(pos as i64)
                .bind(priority)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
        // Un id que ya no existe no consume la prioridad de otra fila.
        if updated.rows_affected() > 0 {
            priority = priorities.next().unwrap_or(priority);
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Get queue statistics with full count reconciliation
#[tauri::command]
pub async fn get_queue_stats(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    perform_get_queue_stats(&state.db).await
}

pub async fn perform_get_queue_stats(db: &crate::DbPool) -> Result<serde_json::Value, String> {
    let stats: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        r#"SELECT
            (SELECT COUNT(*) FROM download_queue WHERE status = 'queued') as queued,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'downloading') as downloading,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'complete') as complete,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'failed') as failed,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'cancelled') as cancelled,
            (SELECT COALESCE(SUM(total_bytes), 0) FROM download_queue WHERE status = 'complete') as total_bytes_completed"#,
    )
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let queued = stats.0;
    let downloading = stats.1;
    let complete = stats.2;
    let failed = stats.3;
    let cancelled = stats.4;
    let total_bytes_completed = stats.5;
    let total = queued + downloading + complete + failed + cancelled;

    // Ficheros en disco: un descargado marcado como perdido ya no cuenta.
    let physical_files: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE missing_since IS NULL")
            .fetch_one(db)
            .await
            .unwrap_or(0);

    // Stale, Ambiguous, and Missing sources (from failed items)
    let (stale_count, ambiguous_count, missing_count): (i64, i64, i64) = sqlx::query_as(
        r#"SELECT
            (SELECT COUNT(*) FROM download_queue WHERE status = 'failed' AND (error_message LIKE '%404%' OR error_message LIKE '%NotFound%' OR error_message LIKE '%StaleSource%')),
            (SELECT COUNT(*) FROM download_queue WHERE status = 'failed' AND error_message LIKE '%AmbiguousSource%'),
            (SELECT COUNT(*) FROM download_queue WHERE status = 'failed' AND error_message LIKE '%SourceIdentityMissing%')"#
    )
    .fetch_one(db)
    .await
    .unwrap_or((0, 0, 0));

    let skipped = stale_count + ambiguous_count + missing_count;

    let failure_classes = perform_count_failure_classes(db).await?;

    let total_finished = complete + failed;
    let success_rate = if total_finished > 0 {
        (complete as f64 / total_finished as f64) * 100.0
    } else {
        100.0
    };

    // D-03: fallidas que el worker reintentará solo; la vista las lista en cola.
    let retry_scheduled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM download_queue WHERE status = 'failed' AND next_attempt_at > datetime('now')",
    )
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    // D-07: lo que el encolado de cada job descartó por estar ya en cola o descargado.
    let deduplicated: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(COALESCE(json_extract(skip_breakdown_json, '$.already_queued'), 0) \
             + COALESCE(json_extract(skip_breakdown_json, '$.already_downloaded'), 0) \
             + COALESCE(json_extract(skip_breakdown_json, '$.duplicate_input'), 0)), 0) \
         FROM download_jobs WHERE json_valid(skip_breakdown_json)",
    )
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    // Pedidas y aptas salen del mismo sitio (los jobs), así que la resta de
    // ambas nunca es negativa. Las filas de cola no sirven: se limpian aparte.
    let (job_selected, job_eligible): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(requested_count), 0), \
                COALESCE(SUM(MAX(requested_count - skipped_count, 0)), 0) \
         FROM download_jobs",
    )
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let missing_sources: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM download_queue WHERE \
         (status = 'cancelled' AND failure_class = 'no_provider') \
         OR (status = 'failed' AND failure_class IN ('no_downloadable_source', 'unavailable_from_provider'))",
    )
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(serde_json::json!({
        "submitted": total,
        "queued": queued,
        "downloading": downloading,
        "active": downloading,
        "completed": complete,
        "failed": failed,
        "cancelled": cancelled,
        "skipped": skipped,
        "deduplicated": deduplicated,
        "job_selected": job_selected,
        "job_eligible": job_eligible,
        "retry_scheduled": retry_scheduled,
        "missing_sources": missing_sources,
        "physical_files": physical_files,
        "downloads_count": physical_files,
        "total": total,
        "total_bytes_completed": total_bytes_completed,
        "success_rate": success_rate,
        "failure_classes": failure_classes,
    }))
}

/// Clase con la que se cuentan y reintentan las filas `failed` sin clasificar.
const UNCLASSIFIED_FAILURE: &str = "unknown";

/// #766: cuántas filas `failed` hay de cada clase, sobre toda la cola (la UI
/// solo carga una ventana del historial).
pub async fn perform_count_failure_classes(
    db: &crate::DbPool,
) -> Result<std::collections::BTreeMap<String, i64>, String> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT COALESCE(failure_class, ?) AS class, COUNT(*) FROM download_queue \
         WHERE status = 'failed' AND (next_attempt_at IS NULL OR next_attempt_at <= datetime('now')) \
         GROUP BY class",
    )
    .bind(UNCLASSIFIED_FAILURE)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().collect())
}

/// ManualRetry (ADR-0022) de las filas que cumplen `closed`: vuelven a empezar
/// de cero, una por pista (#891).
fn manual_retry_sql(closed: &str) -> String {
    format!(
        "UPDATE download_queue SET status = 'queued', error_message = NULL, last_error = NULL, \
         decision_reason = NULL, failure_class = NULL, failure_detail = NULL, progress_percent = 0, started_at = NULL, \
         retry_count = 0, next_attempt_at = NULL WHERE {}",
        crate::download::job::retryable_rows_sql(closed)
    )
}

/// ManualRetry de las filas `failed` de unas clases concretas (#766,
/// «reintentar los de esta causa»).
pub async fn perform_retry_failed_by_class(
    db: &crate::DbPool,
    classes: &[String],
) -> Result<i64, String> {
    let updated = sqlx::query(&manual_retry_sql(
        "f.status = 'failed' AND COALESCE(f.failure_class, ?) IN (SELECT value FROM json_each(?))",
    ))
    .bind(UNCLASSIFIED_FAILURE)
    .bind(serde_json::json!(classes).to_string())
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(updated.rows_affected() as i64)
}

#[tauri::command]
pub async fn retry_failed_by_class(
    classes: Vec<String>,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    let retried = perform_retry_failed_by_class(&state.db, &classes).await?;
    if retried > 0 {
        state.worker_state.notify_available();
    }
    Ok(retried)
}

/// Update queue item priority
#[tauri::command]
pub async fn update_queue_priority(
    queue_id: i64,
    priority: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    sqlx::query("UPDATE download_queue SET priority = ? WHERE id = ? AND status = 'queued'")
        .bind(priority)
        .bind(queue_id)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Cancel a download (canonical command with staging cleanup)
#[tauri::command]
pub async fn cancel_download(queue_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    perform_cancel_download(&state.db, &state.worker_state, queue_id).await
}

pub async fn perform_cancel_download(
    db: &crate::DbPool,
    worker: &crate::worker::DownloadWorkerState,
    queue_id: i64,
) -> Result<(), String> {
    // Primero se corta la transferencia; borrar antes su staging la dejaría
    // escribiendo en un fichero suelto.
    perform_cancel_queue_item(db, worker, queue_id).await?;
    remove_cancelled_staging(db, queue_id).await
}

/// Borra el staging de una fila ya cancelada. Solo ficheros de staging: la ruta
/// sale de la BD.
async fn remove_cancelled_staging(db: &crate::DbPool, queue_id: i64) -> Result<(), String> {
    let staging: Option<String> = sqlx::query_scalar(
        "SELECT staging_path FROM download_queue \
         WHERE id = ? AND status = 'cancelled' AND staging_path IS NOT NULL",
    )
    .bind(queue_id)
    .fetch_optional(db)
    .await
    .map_err(|e| {
        format!("Download cancelled, but its temporary file could not be looked up: {e}")
    })?;
    if let Some(path) = staging {
        crate::services::operation_recovery::remove_staging_file(std::path::Path::new(&path), None)
            .await;
    }
    Ok(())
}

/// Cancel a queued or downloading item
#[tauri::command]
pub async fn cancel_queue_item(queue_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    perform_cancel_queue_item(&state.db, &state.worker_state, queue_id).await
}

async fn perform_cancel_queue_item(
    db: &crate::DbPool,
    worker: &crate::worker::DownloadWorkerState,
    queue_id: i64,
) -> Result<(), String> {
    let track_id: Option<i64> =
        sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
            .bind(queue_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;

    let result = sqlx::query("UPDATE download_queue SET status = 'cancelled' WHERE id = ? AND status IN ('queued', 'downloading')")
        .bind(queue_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

    // ADR-0022: si la fila estaba en vuelo, abortar la transferencia real.
    // `cancel` devuelve false cuando el job aún no estaba registrado; la
    // comprobación de estado del worker evita iniciarlo entonces.
    if result.rows_affected() > 0 {
        worker.cancellations().cancel(queue_id);
        if let Some(track_id) = track_id {
            let db = db.clone();
            tokio::spawn(async move {
                crate::services::download_replaygain::refresh_album_gain(&db, track_id).await;
            });
        }
    }

    Ok(())
}

/// Retry a failed download
#[tauri::command]
pub async fn retry_queue_item(queue_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    perform_retry_queue_item(&state.db, queue_id)
        .await
        .map(|_| ())
}

/// ManualRetry: devuelve a la cola una fila `failed` sin tope de intentos.
///
/// La máquina de estados permite el reintento manual desde `failed` siempre,
/// incluidas las clases terminales (el usuario puede haber arreglado la cuenta
/// o la conexión). Limpia el error, el contador y la ventana de reintento para
/// que el job vuelva a empezar de cero; nunca toca una fila ya reencolada.
pub async fn perform_retry_queue_item(db: &crate::DbPool, queue_id: i64) -> Result<i64, String> {
    let updated = sqlx::query(&manual_retry_sql("f.id = ? AND f.status = 'failed'"))
        .bind(queue_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if updated == 0 {
        let in_progress: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM download_queue f JOIN download_queue live \
                 ON live.track_id = f.track_id AND live.status IN ('queued', 'downloading') \
             WHERE f.id = ? AND f.status = 'failed')",
        )
        .bind(queue_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
        if in_progress {
            return Err("This track is already in the download queue".to_string());
        }
    }

    Ok(updated as i64)
}

/// Retry failed downloads (canonical command, single or all).
///
/// `queue_id: None` reencola todas las filas `failed`. Es el mismo ManualRetry
/// que el individual: no hay filtro por clase ni por número de intentos.
#[tauri::command]
pub async fn retry_failed(
    queue_id: Option<i64>,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    if let Some(id) = queue_id {
        perform_retry_queue_item(&state.db, id).await
    } else {
        perform_retry_all_failed(&state.db).await
    }
}

/// ManualRetry masivo: una sola transición para todas las filas `failed`.
pub async fn perform_retry_all_failed(db: &crate::DbPool) -> Result<i64, String> {
    let updated = sqlx::query(&manual_retry_sql("f.status = 'failed'"))
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

    Ok(updated.rows_affected() as i64)
}

/// Filas `complete` cuyo fichero final (`downloads.file_path`) ya no existe.
///
/// Solo lectura: no borra nada ni toca el sistema de ficheros. La ruta se lee
/// de la misma unión que usa `download::file_identity::current_file_for_queue_row`:
/// `download_queue` no guarda la ruta final, la escribe el worker en el ledger
/// `downloads` al promover la fila a `complete`.
pub async fn perform_count_missing_download_files(db: &crate::DbPool) -> Result<i64, String> {
    Ok(missing_completed_download_ids(db).await?.len() as i64)
}

/// Comando de solo lectura: cuenta las filas completadas sin fichero.
#[tauri::command]
pub async fn count_missing_download_files(state: State<'_, AppState>) -> Result<i64, String> {
    perform_count_missing_download_files(&state.db).await
}

/// Borra únicamente las filas `download_queue` completadas cuyo fichero final
/// ya no existe. Nunca borra ficheros del disco ni filas de otras tablas.
pub async fn perform_remove_missing_download_rows(db: &crate::DbPool) -> Result<i64, String> {
    let ids = missing_completed_download_ids(db).await?;
    if ids.is_empty() {
        return Ok(0);
    }

    // SQLite limita las variables por consulta: agrupa los ids. Una sola
    // transacción evita que un fallo intermedio deje la limpieza a medias.
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let mut removed = 0u64;
    for chunk in ids.chunks(500) {
        let mut query =
            sqlx::QueryBuilder::<sqlx::Sqlite>::new("DELETE FROM download_queue WHERE id IN (");
        {
            let mut separated = query.separated(", ");
            for id in chunk {
                separated.push_bind(*id);
            }
        }
        query.push(")");
        let result = query
            .build()
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        removed += result.rows_affected();
    }
    tx.commit().await.map_err(|e| e.to_string())?;

    Ok(removed as i64)
}

/// Comando explícito: elimina las filas completadas sin fichero.
#[tauri::command]
pub async fn remove_missing_download_rows(state: State<'_, AppState>) -> Result<i64, String> {
    perform_remove_missing_download_rows(&state.db).await
}

/// Ids de filas `complete` cuya ruta final en `downloads` no apunta a un
/// fichero existente.
///
/// `tokio::fs::metadata` no bloquea el runtime y se limita a 16 comprobaciones
/// en vuelo para no abrir un descriptor por cada fila de un historial grande.
/// Un error de E/S distinto de «no existe» aborta el recuento en vez de contar
/// como huérfana una ruta que no se pudo comprobar.
async fn missing_completed_download_ids(db: &crate::DbPool) -> Result<Vec<i64>, String> {
    use futures::stream::{self, StreamExt};

    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT dq.id, d.file_path FROM download_queue dq \
         JOIN downloads d ON d.track_id = dq.track_id \
         WHERE dq.status = 'complete' \
           AND d.file_path IS NOT NULL AND TRIM(d.file_path) != ''",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let checks = stream::iter(rows.into_iter().map(|(id, path)| async move {
        match tokio::fs::metadata(&path).await {
            Ok(metadata) if metadata.is_file() => Ok(None),
            Ok(_) => Ok(Some(id)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Some(id)),
            Err(error) => Err(format!(
                "Could not check the downloaded file '{path}': {error}"
            )),
        }
    }))
    .buffer_unordered(16)
    .collect::<Vec<_>>()
    .await;

    let mut ids = Vec::new();
    for check in checks {
        if let Some(id) = check? {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

/// Clear completed/cancelled downloads (canonical command)
#[tauri::command]
pub async fn clear_completed(
    status: Option<String>,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    clear_queue(status, state).await
}

/// Clear completed/cancelled items from queue
#[tauri::command]
pub async fn clear_queue(
    status: Option<String>,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    perform_clear_download_queue(&state.db, status).await
}

/// `Some("queued")` cancela lo pendiente sin borrarlo (D-09); el resto son
/// limpiezas del historial y sí borran filas.
pub async fn perform_clear_download_queue(
    db: &crate::DbPool,
    status: Option<String>,
) -> Result<i64, String> {
    let result = match status.as_deref() {
        Some("queued") => return cancel_queued_rows(db).await,
        Some(s) => {
            sqlx::query("DELETE FROM download_queue WHERE status = ?")
                .bind(s)
                .execute(db)
                .await
        }
        // Clear completed and cancelled by default
        None => {
            sqlx::query("DELETE FROM download_queue WHERE status IN ('complete', 'cancelled')")
                .execute(db)
                .await
        }
    };

    Ok(result.map_err(|e| e.to_string())?.rows_affected() as i64)
}

/// Cancela lo que aún no ha empezado. Las filas `queued` quedan `cancelled`.
/// Las fallidas con reintento programado siguen `failed` (ADR-0022 no tiene
/// `failed` → `cancelled`): solo pierden el reintento.
async fn cancel_queued_rows(db: &crate::DbPool) -> Result<i64, String> {
    let jobs: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT job_id FROM download_queue WHERE job_id IS NOT NULL \
         AND (status = 'queued' OR (status = 'failed' AND next_attempt_at IS NOT NULL))",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let unscheduled = sqlx::query(
        "UPDATE download_queue SET next_attempt_at = NULL \
         WHERE status = 'failed' AND next_attempt_at IS NOT NULL",
    )
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected() as i64;

    let cancelled_tracks: Vec<i64> =
        sqlx::query_scalar("SELECT DISTINCT track_id FROM download_queue WHERE status = 'queued'")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;

    let cancelled =
        sqlx::query("UPDATE download_queue SET status = 'cancelled' WHERE status = 'queued'")
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected() as i64;

    if cancelled > 0 && !cancelled_tracks.is_empty() {
        let db = db.clone();
        tokio::spawn(async move {
            for track_id in cancelled_tracks {
                crate::services::download_replaygain::refresh_album_gain(&db, track_id).await;
            }
        });
    }

    for job_id in jobs {
        crate::download::jobs::refresh_job_status(db, job_id, Some(true))
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(cancelled + unscheduled)
}

/// Remove a specific item from queue
#[tauri::command]
pub async fn remove_from_queue(queue_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    sqlx::query("DELETE FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Restore interrupted downloads on startup (mark 'downloading' as 'queued')
#[tauri::command]
pub async fn restore_interrupted_downloads(state: State<'_, AppState>) -> Result<i64, String> {
    let restored = crate::download::recover_interrupted_jobs(&state.db).await as i64;
    tracing::info!("Restored {} interrupted downloads", restored);
    Ok(restored)
}

// ==============================================
// DOWNLOAD WORKER CONTROL COMMANDS
// ==============================================

use crate::worker::WorkerStatus;

/// Get download worker status
#[tauri::command]
pub fn get_worker_status(state: State<'_, AppState>) -> WorkerStatus {
    state.worker_state.status()
}

/// Pause the download worker
#[tauri::command]
pub fn pause_downloads(state: State<'_, AppState>) {
    state.worker_state.pause();
    tracing::info!("Download worker paused");
}

/// Resume the download worker
#[tauri::command]
pub fn resume_downloads(state: State<'_, AppState>) {
    state.worker_state.resume();
    tracing::info!("Download worker resumed");
}

/// Start the download worker (explicit alias)
#[tauri::command]
pub fn start_worker(state: State<'_, AppState>) {
    state.worker_state.resume();
    tracing::info!("Download worker started");
}

/// Resume the download worker (explicit alias)
#[tauri::command]
pub fn resume_worker(state: State<'_, AppState>) {
    state.worker_state.resume();
    tracing::info!("Download worker resumed");
}

/// Pause the download worker (explicit alias)
#[tauri::command]
pub fn pause_worker(state: State<'_, AppState>) {
    state.worker_state.pause();
    tracing::info!("Download worker paused");
}

/// Perform set maximum concurrent downloads. SB01 (#199): sync_settings es la
/// única superficie persistida (error propagado; antes había 3 escrituras
/// silenciosas repartidas en advanced_settings y la KV); el worker recibe el
/// valor en vivo como estado de ejecución.
pub async fn perform_set_max_concurrent_downloads(
    state: &AppState,
    max: usize,
) -> Result<usize, String> {
    state.worker_state.set_max_concurrent(max);
    sqlx::query("UPDATE sync_settings SET max_concurrent_downloads = ?, updated_at = CURRENT_TIMESTAMP WHERE id = 1")
        .bind(max as i32)
        .execute(&state.db)
        .await
        .map_err(|e| format!("Failed to persist max concurrent downloads: {}", e))?;
    tracing::info!("Max concurrent downloads set to {} and persisted", max);
    Ok(max)
}

/// Set maximum concurrent downloads
#[tauri::command]
pub async fn set_max_concurrent_downloads(
    state: State<'_, AppState>,
    max: usize,
) -> Result<usize, String> {
    perform_set_max_concurrent_downloads(&state, max).await
}

/// Perform force re-download of tracks (clears finished queue entries, then
/// re-queues). La fila y el fichero de `downloads` se conservan hasta que la
/// entrega nueva se promueva; un fallo o cancelación deja la pista local
/// intacta (#563).
pub async fn perform_force_redownload_tracks(
    state: &AppState,
    track_ids: Vec<i64>,
    priority: Option<i64>,
    quality_preference: Option<String>,
) -> Result<i64, String> {
    let job_request = crate::download::jobs::DownloadJobRequest {
        kind: "selection".to_string(),
        quality_preference: quality_preference.clone(),
        filter: crate::download::jobs::DownloadJobFilter {
            track_ids: Some(track_ids.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    let job_id = crate::download::jobs::create_job(&state.db, &job_request)
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(
        "force_redownload_tracks called for {} tracks",
        track_ids.len()
    );
    let mut re_queued = 0;

    for tid in &track_ids {
        // Query previous download or queue record to preserve service and service_track_id if
        // available. BD-1 fix: `downloads` has no `service`/`service_track_id` columns — the
        // ledger stores the identity in `effective_service`/`effective_service_track_id`
        // (falling back to `origin_service`/`origin_service_track_id` and the `services` name
        // behind `source_service_id`). The queue arm prefers the most recent attempt that still
        // carries a usable (service_name, service_track_id) pair. A failing lookup is logged and
        // degrades to "no locked identity" instead of being swallowed.
        let prev_source: Option<(Option<String>, Option<String>)> = match sqlx::query_as(
            r#"SELECT service_name, service_track_id FROM (
                SELECT service_name, service_track_id, 1 as ord FROM (
                    SELECT service_name, service_track_id
                    FROM download_queue
                    WHERE track_id = ?
                      AND service_name IS NOT NULL AND TRIM(service_name) != ''
                      AND service_track_id IS NOT NULL AND TRIM(service_track_id) != ''
                    ORDER BY id DESC LIMIT 1
                )
                UNION ALL
                SELECT COALESCE(
                           d.effective_service,
                           d.origin_service,
                           (SELECT s.name FROM services s WHERE s.id = d.source_service_id)
                       ) as service_name,
                       COALESCE(d.effective_service_track_id, d.origin_service_track_id) as service_track_id,
                       2 as ord
                FROM downloads d
                WHERE d.track_id = ?
            ) ORDER BY ord ASC LIMIT 1"#,
        )
        .bind(tid)
        .bind(tid)
        .fetch_optional(&state.db)
        .await
        {
            Ok(row) => row,
            Err(e) => {
                tracing::warn!(
                    "force_redownload_tracks: could not read previous service identity for track {} ({}); re-queuing without a locked source",
                    tid,
                    e
                );
                None
            }
        };

        let (prev_service, prev_service_track_id) = match prev_source {
            Some((s, stid)) => (s, stid),
            None => (None, None),
        };

        // #828: una descarga en curso no se pisa. Borrar su fila hacía que el
        // worker descartara la entrega («queue row disappeared») y dejaba el
        // job que la pidió sin filas ni contadores. La descarga en vuelo ya
        // entrega un fichero nuevo: se reutiliza y la pista cuenta como
        // omitida en este job.
        let in_flight: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM download_queue WHERE track_id = ? AND status = 'downloading' \
             ORDER BY id DESC LIMIT 1",
        )
        .bind(tid)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| format!("Failed to check the in-flight download of track {tid}: {e}"))?;
        if let Some(queue_id) = in_flight {
            tracing::info!(
                track_id = *tid,
                queue_id,
                "force_redownload_tracks: track is already downloading; reusing the in-flight row"
            );
            continue;
        }

        // 1. Remove existing queue items for this track. La fila de
        // `downloads` no se toca: el worker la reemplaza al promover la
        // entrega nueva, y si el intento falla la pista sigue siendo local.
        // El filtro por estado cubre la carrera con un claim del worker entre
        // la comprobación de arriba y este borrado.
        let _ = crate::db::write_or_log(
            "perform_force_redownload_tracks",
            sqlx::query(
                "DELETE FROM download_queue WHERE track_id = ? AND status != 'downloading'",
            )
            .bind(tid)
            .execute(&state.db),
        )
        .await;

        let add_result = perform_add_to_queue_inner(
            &state.db,
            *tid,
            priority.or(Some(60)),
            quality_preference.clone(),
            None,
            None,
            prev_service,
            None,
            prev_service_track_id,
            None,
            None,
            None,
            None,
            None,
            Some(false),
            Some(false),
            None,
            Some(job_id),
            true,
        )
        .await;
        match add_result {
            Ok(queue_id) => {
                // Otra petición simultánea pudo encolarla: su fila es de aquel job.
                let own: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM download_queue WHERE id = ? AND job_id = ?)",
                )
                .bind(queue_id)
                .bind(job_id)
                .fetch_one(&state.db)
                .await
                .map_err(|e| e.to_string())?;
                re_queued += i64::from(own);
            }
            Err(error) => {
                if let Err(warn) =
                    crate::download::jobs::mark_job_failed(&state.db, job_id, &error).await
                {
                    tracing::warn!(
                        "[force_redownload_tracks] could not mark job {} failed: {}",
                        job_id,
                        warn
                    );
                }
                return Err(error);
            }
        }
    }

    let requested = track_ids.len() as i64;
    let breakdown = serde_json::json!({ "already_queued": requested - re_queued });
    sqlx::query(
        "UPDATE download_jobs SET requested_count = ?, estimated_count = ?, skipped_count = ?, \
         skip_breakdown_json = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(requested)
    .bind(0_i64)
    .bind(requested - re_queued)
    .bind(breakdown.to_string())
    .bind(job_id)
    .execute(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    // Sin filas propias (todo reutilizado o saltado) el job no tiene nada que
    // lo cierre: se resuelve ya, con los contadores reales (#828).
    crate::download::jobs::refresh_job_status(&state.db, job_id, Some(true))
        .await
        .map_err(|e| e.to_string())?;

    Ok(job_id)
}

/// Perform clear download history records (clears completed/failed queue entries, preserving downloads ledger)
pub async fn perform_clear_download_history(
    db: &crate::DbPool,
    track_ids: Option<Vec<i64>>,
) -> Result<u64, String> {
    tracing::info!("clear_download_history called");
    let rows_affected = if let Some(ids) = track_ids {
        let mut count = 0u64;
        for id in ids {
            let res = sqlx::query(
                "DELETE FROM download_queue WHERE track_id = ? AND status IN ('complete', 'failed', 'cancelled')"
            )
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;
            count += res.rows_affected();
        }
        count
    } else {
        let res = sqlx::query(
            "DELETE FROM download_queue WHERE status IN ('complete', 'failed', 'cancelled')",
        )
        .execute(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
        res.rows_affected()
    };

    Ok(rows_affected)
}

/// Clear download history records
#[tauri::command]
pub async fn clear_download_history(
    state: State<'_, AppState>,
    track_ids: Option<Vec<i64>>,
) -> Result<u64, String> {
    perform_clear_download_history(&state.db, track_ids).await
}

/// Perform reset download history and finished queue entries (preserves downloads ledger)
#[cfg(any(test, feature = "test-helpers"))]
pub async fn perform_reset_download_history(db: &crate::DbPool) -> Result<String, String> {
    tracing::info!("reset_download_history called");
    sqlx::query("DELETE FROM download_queue WHERE status IN ('complete', 'failed', 'cancelled')")
        .execute(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    Ok("Download history and finished queue items reset successfully".to_string())
}

// ==============================================
// HEALTH CHECK COMMAND
// ==============================================

/// Application Health Check
#[derive(Debug, serde::Serialize)]
pub struct HealthCheck {
    pub database_ok: bool,
    pub python_ok: bool,
    pub ffmpeg_available: bool,
    pub chromaprint_available: bool,
    pub services_configured: Vec<String>,
    pub errors: Vec<String>,
}

/// Run health check with explicit probe binaries and timeout (testable entry point).
pub async fn run_health_check_with_probes(
    db: &crate::db::DbPool,
    python_cmd: &str,
    ffmpeg_cmd: &str,
    fpcalc_cmd: &str,
    probe_timeout: std::time::Duration,
) -> Result<HealthCheck, String> {
    // 1. Check Database connection
    let database_ok = sqlx::query("SELECT 1").execute(db).await.is_ok();

    // 2 & 3. Python runtime and external tools: probe concurrently via
    // `create_tokio_command` (which resolves bundled copies before PATH),
    // with `Stdio::null()`, `kill_on_drop(true)`, and a bounded timeout.
    let (python_ok, ffmpeg_available, chromaprint_available) = tokio::join!(
        crate::cmd_utils::probe_tool_status(python_cmd, &["--version"], probe_timeout),
        crate::cmd_utils::probe_tool_status(ffmpeg_cmd, &["-version"], probe_timeout),
        crate::cmd_utils::probe_tool_status(fpcalc_cmd, &["-v"], probe_timeout),
    );

    Ok(HealthCheck {
        database_ok,
        python_ok,
        ffmpeg_available,
        chromaprint_available,
        services_configured: vec![],
        errors: vec![],
    })
}

/// Run health check and return status
#[tauri::command]
pub async fn run_health_check(state: State<'_, AppState>) -> Result<HealthCheck, String> {
    // Python runtime: resolve it exactly like the bridges do (bundled
    // runtime -> .venv -> system interpreter). CWD-relative `.venv` paths made
    // packaged Windows builds report "Python not found" while the bundled
    // interpreter was in place.
    let python_cmd = crate::commands::get_python_executable();
    run_health_check_with_probes(
        &state.db,
        &python_cmd,
        "ffmpeg",
        "fpcalc",
        crate::cmd_utils::DEFAULT_TOOL_PROBE_TIMEOUT,
    )
    .await
}

/// Audit summary report for download_queue
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueAuditReport {
    pub total_items: i64,
    pub ready_count: i64,
    pub source_locked_count: i64,
    pub legacy_unresolved_count: i64,
    pub stale_source_count: i64,
    pub ambiguous_source_count: i64,
    pub source_identity_missing_count: i64,
    pub completed_count: i64,
    pub failed_count: i64,
    pub downloading_count: i64,
    /// D-07: ficheros que hoy existen en disco para las filas completadas.
    pub audio_files: i64,
    pub lrc_files: i64,
    pub cover_files: i64,
    pub booklet_files: i64,
}

/// Cuenta el audio y sus sidecars de las filas completadas. Portadas y libretos
/// se cuentan una vez por carpeta de álbum.
fn count_delivered_files(paths: Vec<String>) -> (i64, i64, i64, i64) {
    let mut audio = 0;
    let mut lrc = 0;
    let mut folders = std::collections::BTreeSet::new();
    for path in paths {
        let path = std::path::PathBuf::from(path);
        if !path.is_file() {
            continue;
        }
        audio += 1;
        if crate::download::sidecars::is_non_empty_file(&path.with_extension("lrc")) {
            lrc += 1;
        }
        if let Some(folder) = path.parent() {
            let album = crate::download::sidecars::album_root_of_disc(folder).unwrap_or(folder);
            folders.insert(album.to_path_buf());
        }
    }
    let covers = folders
        .iter()
        .filter(|folder| {
            [
                "cover.jpg",
                "cover.png",
                "folder.jpg",
                "folder.webp",
                "cover.webp",
            ]
            .iter()
            .any(|name| folder.join(name).is_file())
        })
        .count() as i64;
    let booklets = folders
        .iter()
        .filter(|folder| {
            std::fs::read_dir(folder).is_ok_and(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                })
            })
        })
        .count() as i64;
    (audio, lrc, covers, booklets)
}

/// Perform read-only audit analyzing the current download queue state and identity compliance
pub async fn perform_audit_download_queue(db: &crate::DbPool) -> Result<QueueAuditReport, String> {
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT status, service_track_id, error_message FROM download_queue")
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to audit queue: {}", e))?;

    let total_items = rows.len() as i64;
    let mut ready_count = 0i64;
    let mut source_locked_count = 0i64;
    let mut legacy_unresolved_count = 0i64;
    let mut stale_source_count = 0i64;
    let mut ambiguous_source_count = 0i64;
    let mut source_identity_missing_count = 0i64;
    let mut completed_count = 0i64;
    let mut failed_count = 0i64;
    let mut downloading_count = 0i64;

    for (status, s_track_id, err_opt) in rows {
        let is_locked = s_track_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if is_locked {
            source_locked_count += 1;
        }

        match status.as_str() {
            "queued" => {
                if is_locked {
                    ready_count += 1;
                } else {
                    legacy_unresolved_count += 1;
                }
            }
            "downloading" => {
                downloading_count += 1;
            }
            "complete" => {
                completed_count += 1;
            }
            "failed" => {
                failed_count += 1;
                let err = err_opt.unwrap_or_default();
                if err.contains("404") || err.contains("NotFound") || err.contains("StaleSource") {
                    stale_source_count += 1;
                } else if err.contains("AmbiguousSource") {
                    ambiguous_source_count += 1;
                } else if err.contains("SourceIdentityMissing") {
                    source_identity_missing_count += 1;
                }
            }
            _ => {}
        }
    }

    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT d.file_path FROM download_queue dq \
         JOIN downloads d ON d.track_id = dq.track_id \
         WHERE dq.status = 'complete' AND d.file_path IS NOT NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to audit delivered files: {}", e))?;
    let (audio_files, lrc_files, cover_files, booklet_files) =
        tokio::task::spawn_blocking(move || count_delivered_files(paths))
            .await
            .map_err(|e| format!("Failed to audit delivered files: {}", e))?;

    Ok(QueueAuditReport {
        audio_files,
        lrc_files,
        cover_files,
        booklet_files,
        total_items,
        ready_count,
        source_locked_count,
        legacy_unresolved_count,
        stale_source_count,
        ambiguous_source_count,
        source_identity_missing_count,
        completed_count,
        failed_count,
        downloading_count,
    })
}

/// Read-only audit command analyzing the current download queue state and identity compliance
#[tauri::command]
pub async fn audit_download_queue(state: State<'_, AppState>) -> Result<QueueAuditReport, String> {
    perform_audit_download_queue(&state.db).await
}

#[cfg(test)]
mod catalog_isrc_tests {
    use super::{rank_catalog_hits, CatalogQuery};
    use crate::download::edition_gate::CatalogEdition;
    use crate::download::identity::IdentityCandidate;
    use crate::download::resolver::{DiscoveryCoverage, ReleaseKind};

    fn copy(id: &str, album: &str, track_number: i32) -> CatalogEdition {
        CatalogEdition {
            service_track_id: id.to_string(),
            identity: IdentityCandidate::new("Mr. Sandman", "The Chordettes", 150_000)
                .with_release(Some(album.to_string()), Some(track_number)),
            release_kind: ReleaseKind::Unknown,
        }
    }

    /// #939 (punto 2): en la búsqueda por texto del catálogo, el hit con el
    /// ISRC de la pista va antes que el que solo coincide por álbum y posición.
    #[test]
    fn text_catalog_hits_put_the_catalog_isrc_first() {
        let expected = IdentityCandidate::new("Mr. Sandman", "The Chordettes", 150_000)
            .with_release(Some("Golden Memories".to_string()), Some(7));
        let editions = [
            copy("same-album", "Golden Memories", 7),
            copy("same-isrc", "Oldies Collection", 3),
        ];
        let isrcs = [Some("USA560790989"), Some("ES64E2403644")];

        let without_isrc = rank_catalog_hits(
            "Tidal",
            CatalogQuery::Metadata,
            &expected,
            &editions,
            DiscoveryCoverage::Complete,
            None,
            |i| isrcs[i],
        );
        assert_eq!(without_isrc.first(), Some(&0), "sin ISRC manda el álbum");

        let with_isrc = rank_catalog_hits(
            "Tidal",
            CatalogQuery::Metadata,
            &expected,
            &editions,
            DiscoveryCoverage::Complete,
            Some("ES64E2403644"),
            |i| isrcs[i],
        );
        assert_eq!(with_isrc, vec![1, 0], "el ISRC del catálogo va primero");
    }
}

#[cfg(test)]
mod queue_filter_tests {
    use super::{perform_get_queue_page, HistoryQuery, QueuePage};
    use sqlx::SqlitePool;

    async fn setup_db() -> SqlitePool {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query(
            "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) \
             VALUES (2, 'qobuz', 1, 'hires'), (3, 'tidal', 1, 'hires'), (4, 'spotify', 0, 'lossy')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn insert_job(db: &SqlitePool, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO download_jobs (kind, label, requested_count) VALUES ('album', ?, 1) RETURNING id",
        )
        .bind(label)
        .fetch_one(db)
        .await
        .unwrap()
    }

    struct QueueRowSpec<'a> {
        title: &'a str,
        status: &'a str,
        service_name: &'a str,
        effective_service: Option<&'a str>,
        job_id: Option<i64>,
        failure_class: Option<&'a str>,
    }

    async fn insert_queue_row(db: &SqlitePool, spec: QueueRowSpec<'_>) -> (i64, i64) {
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(spec.title)
                .fetch_one(db)
                .await
                .unwrap();
        let queue_id: i64 = sqlx::query_scalar(
            "INSERT INTO download_queue \
             (track_id, status, priority, position, service_name, effective_service, job_id, failure_class) \
             VALUES (?, ?, 50, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(track_id)
        .bind(spec.status)
        .bind(track_id)
        .bind(spec.service_name)
        .bind(spec.effective_service)
        .bind(spec.job_id)
        .bind(spec.failure_class)
        .fetch_one(db)
        .await
        .unwrap();
        (queue_id, track_id)
    }

    async fn titles(db: &SqlitePool, page: QueuePage) -> Vec<String> {
        perform_get_queue_page(db, page)
            .await
            .unwrap()
            .into_iter()
            .map(|item| item.title.unwrap_or_default())
            .collect()
    }

    #[test]
    fn history_query_deserializes_camel_case_filter_fields() {
        let q: HistoryQuery = serde_json::from_str(
            r#"{"beforeId":42,"search":"miles","jobId":7,"service":"tidal","failureClasses":["timeout","unknown"]}"#,
        )
        .unwrap();
        assert_eq!(q.before_id, Some(42));
        assert_eq!(q.search.as_deref(), Some("miles"));
        assert_eq!(q.job_id, Some(7));
        assert_eq!(q.service.as_deref(), Some("tidal"));
        assert_eq!(
            q.failure_classes,
            Some(vec!["timeout".to_string(), "unknown".to_string()])
        );
    }

    #[tokio::test]
    async fn filter_by_job_id_returns_only_matching_job_rows() {
        let db = setup_db().await;
        let job_a = insert_job(&db, "Job A").await;
        let job_b = insert_job(&db, "Job B").await;

        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "A1",
                status: "complete",
                service_name: "qobuz",
                effective_service: None,
                job_id: Some(job_a),
                failure_class: None,
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "B1",
                status: "complete",
                service_name: "qobuz",
                effective_service: None,
                job_id: Some(job_b),
                failure_class: None,
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "NoJob",
                status: "queued",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "A2",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: Some(job_a),
                failure_class: Some("timeout"),
            },
        )
        .await;

        let found = titles(
            &db,
            QueuePage {
                job_id: Some(job_a),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(found, vec!["A2", "A1"]);
    }

    #[tokio::test]
    async fn filter_by_service_follows_item_service_fallback_chain() {
        let db = setup_db().await;

        // 1. dq.effective_service wins over dq.service_name (and downloads)
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "EffectiveWins",
                status: "complete",
                service_name: "spotify",
                effective_service: Some("Tidal"),
                job_id: None,
                failure_class: None,
            },
        )
        .await;

        // 2. Completed row with NULL dq.effective_service falls back to d.effective_service
        let (_, t_dl_eff) = insert_queue_row(
            &db,
            QueueRowSpec {
                title: "DownloadEffective",
                status: "complete",
                service_name: "spotify",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, source_service_id, effective_service, file_format) \
             VALUES (?, '/tmp/a.flac', 2, 'tidal', 'FLAC')",
        )
        .bind(t_dl_eff)
        .execute(&db)
        .await
        .unwrap();

        // 3. Completed row with NULL dq.effective_service and NULL d.effective_service falls back to ds.name
        let (_, t_dl_src) = insert_queue_row(
            &db,
            QueueRowSpec {
                title: "DownloadSource",
                status: "complete",
                service_name: "spotify",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, source_service_id, effective_service, file_format) \
             VALUES (?, '/tmp/b.flac', 3, NULL, 'FLAC')",
        )
        .bind(t_dl_src)
        .execute(&db)
        .await
        .unwrap();

        // 4. Non-complete row ignores downloads table and falls back to dq.service_name
        let (_, t_failed) = insert_queue_row(
            &db,
            QueueRowSpec {
                title: "FailedServiceName",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, source_service_id, effective_service, file_format) \
             VALUES (?, '/tmp/c.flac', 3, 'tidal', 'FLAC')",
        )
        .bind(t_failed)
        .execute(&db)
        .await
        .unwrap();

        // 5. Direct dq.service_name match
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "DirectTidal",
                status: "queued",
                service_name: "TIDAL",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;

        let tidal_rows = titles(
            &db,
            QueuePage {
                service: Some("  TIDAL ".into()),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(
            tidal_rows,
            vec![
                "DirectTidal",
                "DownloadSource",
                "DownloadEffective",
                "EffectiveWins"
            ]
        );

        let qobuz_rows = titles(
            &db,
            QueuePage {
                service: Some("qobuz".into()),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(qobuz_rows, vec!["FailedServiceName"]);

        // Whitespace-only service is treated as no filter.
        let all_rows = titles(
            &db,
            QueuePage {
                service: Some("   ".into()),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(all_rows.len(), 5);
    }

    #[tokio::test]
    async fn filter_by_failure_classes_matches_failed_and_maps_null_to_unknown() {
        let db = setup_db().await;

        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "TimeoutFail",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: Some("timeout"),
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "NullFail",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "AuthFail",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: Some("auth_invalid"),
            },
        )
        .await;
        // Cancelled row with failure_class must not match failure_classes filter.
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "CancelledNoProvider",
                status: "cancelled",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: Some("no_provider"),
            },
        )
        .await;
        // Complete row with NULL failure_class must not match "unknown".
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "CompleteOk",
                status: "complete",
                service_name: "qobuz",
                effective_service: None,
                job_id: None,
                failure_class: None,
            },
        )
        .await;

        let unknown_and_timeout = titles(
            &db,
            QueuePage {
                failure_classes: Some(vec!["timeout".into(), "unknown".into()]),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(unknown_and_timeout, vec!["NullFail", "TimeoutFail"]);

        let no_provider = titles(
            &db,
            QueuePage {
                failure_classes: Some(vec!["no_provider".into()]),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert!(no_provider.is_empty());

        // Empty failure_classes list is a no-op.
        let all_rows = titles(
            &db,
            QueuePage {
                failure_classes: Some(vec![]),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(all_rows.len(), 5);
    }

    #[tokio::test]
    async fn combined_search_and_server_filters_apply_all_predicates() {
        let db = setup_db().await;
        let job_1 = insert_job(&db, "Job 1").await;
        let job_2 = insert_job(&db, "Job 2").await;

        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "Blue in Green",
                status: "failed",
                service_name: "qobuz",
                effective_service: Some("tidal"),
                job_id: Some(job_1),
                failure_class: Some("network_exhausted"),
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "Blue in Green (other job)",
                status: "failed",
                service_name: "qobuz",
                effective_service: Some("tidal"),
                job_id: Some(job_2),
                failure_class: Some("network_exhausted"),
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "Blue in Green (wrong service)",
                status: "failed",
                service_name: "qobuz",
                effective_service: None,
                job_id: Some(job_1),
                failure_class: Some("network_exhausted"),
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "Blue in Green (wrong class)",
                status: "failed",
                service_name: "qobuz",
                effective_service: Some("tidal"),
                job_id: Some(job_1),
                failure_class: Some("timeout"),
            },
        )
        .await;
        insert_queue_row(
            &db,
            QueueRowSpec {
                title: "So What",
                status: "failed",
                service_name: "qobuz",
                effective_service: Some("tidal"),
                job_id: Some(job_1),
                failure_class: Some("network_exhausted"),
            },
        )
        .await;

        let combined = titles(
            &db,
            QueuePage {
                search: Some("blue".into()),
                job_id: Some(job_1),
                service: Some("tidal".into()),
                failure_classes: Some(vec!["network_exhausted".into()]),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await;
        assert_eq!(combined, vec!["Blue in Green"]);

        // Omitting all filters returns all rows in default order.
        let unfiltered = titles(&db, QueuePage::default()).await;
        assert_eq!(unfiltered.len(), 5);
    }

    #[tokio::test]
    async fn benchmark_30k_queue_server_filters_vs_250_row_backfill() {
        let db = setup_db().await;
        let target_job = insert_job(&db, "Target Job").await;
        let other_job = insert_job(&db, "Other Job").await;

        let mut tx = db.begin().await.unwrap();
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Benchmark Track')")
            .execute(&mut *tx)
            .await
            .unwrap();
        for i in 1..=30_000_i64 {
            let status = if i % 20 == 0 { "failed" } else { "complete" };
            let service = if i % 100 == 0 { "tidal" } else { "qobuz" };
            let job_id = if i % 150 == 0 { target_job } else { other_job };
            let failure_class: Option<&str> = if status == "failed" {
                match i % 3 {
                    0 => Some("timeout"),
                    1 => None,
                    _ => Some("auth_invalid"),
                }
            } else {
                None
            };
            sqlx::query(
                "INSERT INTO download_queue \
                 (track_id, status, priority, position, service_name, job_id, failure_class) \
                 VALUES (1, ?, 50, ?, ?, ?, ?)",
            )
            .bind(status)
            .bind(i)
            .bind(service)
            .bind(job_id)
            .bind(failure_class)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();

        // Before: sequential 250-row cursor backfill across all 30,000 rows.
        let backfill_start = std::time::Instant::now();
        let mut backfill_calls = 0usize;
        let mut backfill_rows = 0usize;
        for status in ["complete", "failed"] {
            let mut before_id: Option<i64> = None;
            loop {
                backfill_calls += 1;
                let page = perform_get_queue_page(
                    &db,
                    QueuePage {
                        status_filter: Some(status.into()),
                        limit: Some(250),
                        before_id,
                        newest_first: true,
                        ..QueuePage::default()
                    },
                )
                .await
                .unwrap();
                backfill_rows += page.len();
                if page.len() < 250 {
                    break;
                }
                before_id = page.last().map(|r| r.id);
            }
        }
        let backfill_ms = backfill_start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(backfill_rows, 30_000);
        assert!(backfill_calls >= 120);

        // After: single bounded server-side filtered query (SEARCH_LIMIT = 2000).
        let job_start = std::time::Instant::now();
        let job_rows = perform_get_queue_page(
            &db,
            QueuePage {
                job_id: Some(target_job),
                limit: Some(2000),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await
        .unwrap();
        let job_ms = job_start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(job_rows.len(), 200);

        let service_start = std::time::Instant::now();
        let service_rows = perform_get_queue_page(
            &db,
            QueuePage {
                service: Some("tidal".into()),
                limit: Some(2000),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await
        .unwrap();
        let service_ms = service_start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(service_rows.len(), 300);

        let failure_start = std::time::Instant::now();
        let failure_rows = perform_get_queue_page(
            &db,
            QueuePage {
                failure_classes: Some(vec!["timeout".into(), "unknown".into()]),
                limit: Some(2000),
                newest_first: true,
                ..QueuePage::default()
            },
        )
        .await
        .unwrap();
        let failure_ms = failure_start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(failure_rows.len(), 1000);

        eprintln!(
            "[30k benchmark] before: {backfill_calls} IPC calls ({backfill_rows} rows) in {backfill_ms:.1} ms | \
             after: 1 IPC call — job={job_ms:.1} ms ({} rows), service={service_ms:.1} ms ({} rows), failure={failure_ms:.1} ms ({} rows)",
            job_rows.len(),
            service_rows.len(),
            failure_rows.len()
        );
    }
}
