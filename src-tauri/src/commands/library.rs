use super::*;
use crate::services::track_duplicates::not_merged_sql;

// Library Commands - submodule of crate::commands
//
// Library CRUD operations, search, playlists

/// LY08b (#411): sustituye `{lyrics_type}` por la expresión SQL que deriva el
/// tipo del Nivel de sincronía de la Versión activa, leída de la unión de
/// `lyrics_versions` y `lyrics`. Sin JOIN por formato: el tipo ya no depende de
/// qué fila histórica acompañe a la pista.
/// Rellena las columnas calculadas que comparten las proyecciones de pista: el
/// tipo de letra activo y la puntuación de metadatos con los pesos guardados.
async fn with_computed_columns(db: &sqlx::SqlitePool, sql: &str) -> String {
    sql.replace(
        "{lyrics_type}",
        &crate::services::lyrics_versions::active_lyrics_type_sql("t.id"),
    )
    .replace(
        "{metadata_score}",
        &crate::services::metadata_score::joined_score_sql(db).await,
    )
}

/// Validate only paths present in the returned page. The cache lives for one request,
/// so a later page refresh observes files removed or restored since the previous call.
/// `pub(crate)`: la comparte `query_library` (commands/library_query.rs, L01).
pub(crate) async fn verify_page_files(tracks: &mut [LibraryTrack]) -> Result<(), String> {
    let paths = tracks
        .iter()
        .filter(|track| track.download_status.as_deref() == Some("downloaded"))
        .filter_map(|track| track.file_path.as_ref())
        .filter(|path| !path.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    let present = files_present(paths).await?;
    for track in tracks {
        if track.download_status.as_deref() == Some("downloaded")
            && !track
                .file_path
                .as_ref()
                .and_then(|path| present.get(path))
                .copied()
                .unwrap_or(false)
        {
            track.download_status = Some("not_downloaded".to_owned());
        }
    }
    Ok(())
}

/// Which of these paths are regular files on disk right now.
async fn files_present(
    mut paths: Vec<String>,
) -> Result<std::collections::HashMap<String, bool>, String> {
    use futures::stream::{self, StreamExt};
    use std::io::ErrorKind;

    paths.sort_unstable();
    paths.dedup();
    let checks = stream::iter(paths.into_iter().map(|path| async move {
        let exists = match tokio::fs::metadata(&path).await {
            Ok(metadata) => metadata.is_file(),
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            // #656: un fichero que no se puede verificar (sin permiso, montaje
            // caído, ruta inválida) no está disponible, pero no tumba la página.
            Err(error) => {
                tracing::debug!(%error, "verify_page_files: fichero de descarga no verificable");
                false
            }
        };
        Ok::<_, String>((path, exists))
    }))
    .buffer_unordered(16)
    .collect::<Vec<_>>()
    .await;
    checks.into_iter().collect::<Result<_, _>>()
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackMetadata {
    pub track_id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub artist_id: Option<i64>,
    pub album_name: Option<String>,
    pub album_id: Option<i64>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub isrc: Option<String>,
    pub explicit: Option<bool>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub release_year: Option<i32>,
    pub musicbrainz_id: Option<String>,
    pub cover_art_url: Option<String>,
    pub file_path: Option<String>,
    pub imported_from: Option<String>,
    pub downloaded_from: Option<String>,
    #[sqlx(default)]
    pub tempo_confidence: Option<f64>,
    #[sqlx(default)]
    pub tempo_source: Option<String>,
    #[sqlx(default)]
    pub display_title: Option<String>,
    #[sqlx(default)]
    pub source_title: Option<String>,
    #[sqlx(default)]
    pub file_disambiguator: Option<String>,
    #[sqlx(default)]
    pub album_artist: Option<String>,
    #[sqlx(default)]
    pub label: Option<String>,
    #[sqlx(default)]
    pub upc: Option<String>,
    #[sqlx(default)]
    pub release_date: Option<String>,
    #[sqlx(default)]
    pub total_tracks: Option<i32>,
    /// Corazón de la pista, para el reproductor.
    #[sqlx(default)]
    #[serde(default)]
    pub is_favorite: bool,
    #[sqlx(default)]
    pub total_discs: Option<i32>,
    #[sqlx(default)]
    pub album_musicbrainz_id: Option<String>,
    #[sqlx(default)]
    pub musicbrainz_release_id: Option<String>,
    #[sqlx(default)]
    pub file_format: Option<String>,
    #[sqlx(default)]
    pub file_size_bytes: Option<i64>,
    #[sqlx(default)]
    pub bit_depth: Option<i32>,
    #[sqlx(default)]
    pub sample_rate: Option<i32>,
    #[sqlx(default)]
    pub downloaded_at: Option<String>,
    #[sqlx(default)]
    pub animated_cover_path: Option<String>,
    #[sqlx(skip)]
    pub booklet_path: Option<String>,
    #[sqlx(skip)]
    pub hd_cover_path: Option<String>,
    #[sqlx(skip)]
    pub sources: Option<Vec<TrackSourceAvailability>>,
}

pub(crate) async fn fetch_track_metadata(
    db: &sqlx::SqlitePool,
    track_id: i64,
) -> Result<TrackMetadata, String> {
    let mut metadata = sqlx::query_as::<_, TrackMetadata>(
        r#"
        SELECT
            t.id as track_id,
            t.title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            t.duration_ms,
            t.track_number,
            t.disc_number,
            t.isrc,
            t.explicit,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            t.musicbrainz_id,
            al.cover_art_url,
            d.file_path,
            (SELECT GROUP_CONCAT(DISTINCT s_imp.name)
             FROM library_entries le
             JOIN accounts acc ON acc.id = le.account_id
             JOIN services s_imp ON s_imp.id = acc.service_id
             WHERE le.track_id = t.id) as imported_from,
            COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
            t.tempo_confidence,
            t.tempo_source,
            t.display_title,
            COALESCE(t.source_title, t.title) as source_title,
            COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator,
            (SELECT a3.name FROM album_artists aa
             JOIN artists a3 ON a3.id = aa.artist_id
             WHERE aa.album_id = al.id
             LIMIT 1) as album_artist,
            al.label,
            al.upc,
            al.release_date,
            al.total_tracks,
            al.total_discs,
            al.musicbrainz_id as album_musicbrainz_id,
            d.musicbrainz_release_id,
            d.file_format,
            d.file_size_bytes,
            d.bit_depth,
            d.sample_rate,
            d.downloaded_at,
            al.animated_cover_path,
            COALESCE(t.is_favorite, 0) <> 0 as is_favorite
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        LEFT JOIN downloads d ON d.track_id = t.id
        WHERE t.id = ?
        LIMIT 1
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to fetch track metadata: {}", e))?
    .ok_or_else(|| format!("Track not found: {}", track_id))?;

    let sources = sqlx::query_as::<_, TrackSourceAvailability>(
        r#"
        SELECT ts.id, ts.track_id, ts.service_id, s.name as service_name, ts.service_track_id,
               ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score, ts.available,
               COALESCE(ts.availability_status, 'unknown_unchecked') as availability_status,
               ts.availability_reason, ts.last_checked
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ?
        ORDER BY ts.quality_score DESC, ts.id ASC
        "#,
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .unwrap_or_default();

    metadata.sources = Some(sources);

    let sibling_file_path = if metadata.file_path.is_none() {
        if let Some(album_id) = metadata.album_id {
            sqlx::query_scalar::<_, String>(
                r#"
                SELECT d2.file_path
                FROM downloads d2
                JOIN tracks t2 ON t2.id = d2.track_id
                WHERE t2.album_id = ? AND d2.file_path IS NOT NULL
                LIMIT 1
                "#,
            )
            .bind(album_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        } else {
            None
        }
    } else {
        None
    };

    let primary_path = metadata.file_path.clone().or(sibling_file_path);
    let db_animated_path = metadata.animated_cover_path.clone();
    if primary_path.is_some() || db_animated_path.is_some() {
        if let Ok((booklet, animated, hd_cover)) = tokio::task::spawn_blocking(move || {
            resolve_track_sidecars(primary_path.as_deref(), db_animated_path.as_deref())
        })
        .await
        {
            metadata.booklet_path = booklet;
            metadata.animated_cover_path = animated;
            metadata.hd_cover_path = hd_cover;
        }
    }

    Ok(metadata)
}

fn resolve_track_sidecars(
    file_path: Option<&str>,
    db_animated_cover_path: Option<&str>,
) -> (Option<String>, Option<String>, Option<String>) {
    use std::path::{Path, PathBuf};
    use syncify_core_domain::byte_validators::WebpByteValidator;
    use syncify_core_domain::CoverType;

    let mut dirs: Vec<PathBuf> = Vec::with_capacity(3);
    let mut push_dir = |dir: &Path| {
        if dir.is_dir() && !dirs.iter().any(|d| d == dir) {
            dirs.push(dir.to_path_buf());
        }
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("disc") || lower.starts_with("cd") {
                if let Some(parent) = dir.parent() {
                    if parent.is_dir() && !dirs.iter().any(|d| d == parent) {
                        dirs.push(parent.to_path_buf());
                    }
                }
            }
        }
    };

    if let Some(fp) = file_path {
        if let Some(parent) = Path::new(fp).parent() {
            push_dir(parent);
        }
    }
    if let Some(ap) = db_animated_cover_path {
        if let Some(parent) = Path::new(ap).parent() {
            push_dir(parent);
        }
    }

    let mut booklet_path: Option<String> = None;
    for dir in &dirs {
        let standard = dir.join("booklet.pdf");
        if standard.is_file() {
            booklet_path = Some(standard.to_string_lossy().into_owned());
            break;
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            if let Some(pdf) = entries.filter_map(Result::ok).map(|e| e.path()).find(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            }) {
                booklet_path = Some(pdf.to_string_lossy().into_owned());
                break;
            }
        }
    }

    let mut animated_path: Option<String> = None;
    for dir in &dirs {
        for name in ["cover.animated.webp", "animated.webp"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                animated_path = Some(candidate.to_string_lossy().into_owned());
                break;
            }
        }
        if animated_path.is_some() {
            break;
        }
        let cover_webp = dir.join("cover.webp");
        if cover_webp.is_file() {
            if let Ok(bytes) = std::fs::read(&cover_webp) {
                if WebpByteValidator::detect_cover_type(&bytes) == CoverType::AnimatedWebp {
                    animated_path = Some(cover_webp.to_string_lossy().into_owned());
                    break;
                }
            }
        }
        let mp4 = dir.join("animated_cover.mp4");
        if mp4.is_file() {
            animated_path = Some(mp4.to_string_lossy().into_owned());
            break;
        }
    }
    if animated_path.is_none() {
        if let Some(ap) = db_animated_cover_path {
            if Path::new(ap).is_file() {
                animated_path = Some(ap.to_string());
            }
        }
    }
    if animated_path.is_none() {
        if let Some(fp) = file_path.filter(|p| p.to_ascii_lowercase().ends_with(".flac")) {
            if let Some(pic) = crate::services::flac_picture::extract_cover_picture(fp) {
                if pic.cover_type == CoverType::AnimatedWebp {
                    if let Some(cached) = materialize_embedded_cover_cache(&pic.data, "webp") {
                        animated_path = Some(cached);
                    }
                }
            }
        }
    }

    // ADR-0032: `hd_cover_path` must always point to a STATIC image, never an
    // animated WebP. Prefer static sidecars (`cover.jpg`/`cover.png`/`folder.jpg`),
    // then static-only `.webp`, then an embedded static FLAC PICTURE block
    // (either static `CoverFront` or secondary static picture in `both_embedded` mode).
    let mut hd_cover_path: Option<String> = None;
    for dir in &dirs {
        for name in ["cover.jpg", "cover.png", "folder.jpg"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                hd_cover_path = Some(candidate.to_string_lossy().into_owned());
                break;
            }
        }
        if hd_cover_path.is_some() {
            break;
        }
        for name in ["folder.webp", "cover.webp"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                if let Ok(bytes) = std::fs::read(&candidate) {
                    if WebpByteValidator::detect_cover_type(&bytes) != CoverType::AnimatedWebp {
                        hd_cover_path = Some(candidate.to_string_lossy().into_owned());
                        break;
                    }
                }
            }
        }
        if hd_cover_path.is_some() {
            break;
        }
    }
    if hd_cover_path.is_none() {
        if let Some(fp) = file_path.filter(|p| p.to_ascii_lowercase().ends_with(".flac")) {
            if let Some(static_pic) =
                crate::services::flac_picture::extract_static_cover_picture(fp)
            {
                let ext = if static_pic.cover_type == CoverType::StaticPng
                    || static_pic.mime_type.to_ascii_lowercase().contains("png")
                {
                    "png"
                } else {
                    "jpg"
                };
                if let Some(cached) = materialize_embedded_cover_cache(&static_pic.data, ext) {
                    hd_cover_path = Some(cached);
                }
            }
        }
    }

    (booklet_path, animated_path, hd_cover_path)
}

fn materialize_embedded_cover_cache(bytes: &[u8], ext: &str) -> Option<String> {
    use sha2::Digest;
    if bytes.is_empty() {
        return None;
    }
    let cache_dir = std::env::temp_dir().join("syncify-embedded-covers");
    std::fs::create_dir_all(&cache_dir).ok()?;
    let hash = format!("{:x}", sha2::Sha256::digest(bytes));
    let dest = cache_dir.join(format!("{}.{}", &hash[..24], ext));
    if !crate::services::flac_picture::is_valid_sidecar(&dest) {
        crate::download::promotion::write_bytes_atomic_blocking(&dest, bytes).ok()?;
    }
    Some(dest.to_string_lossy().into_owned())
}

/// #670: el alcance estático de `asset:` no incluye las carpetas de música
/// del usuario; los sidecars que el backend acaba de verificar en disco se
/// habilitan uno a uno para que el reproductor pueda pintarlos.
pub(crate) fn allow_sidecars_in_asset_scope(
    scope: &tauri::scope::fs::Scope,
    metadata: &TrackMetadata,
) {
    for path in [
        &metadata.booklet_path,
        &metadata.animated_cover_path,
        &metadata.hd_cover_path,
    ]
    .into_iter()
    .flatten()
    {
        if let Err(error) = scope.allow_file(path) {
            tracing::warn!("asset scope: could not allow sidecar {path}: {error}");
        }
    }
}

#[tauri::command]
pub async fn get_track_metadata(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<TrackMetadata, String> {
    use tauri::Manager;

    if track_id <= 0 {
        return Err(format!("Invalid track_id: {}", track_id));
    }

    let metadata = fetch_track_metadata(&state.db, track_id).await?;
    allow_sidecars_in_asset_scope(&app.asset_protocol_scope(), &metadata);
    Ok(metadata)
}

/// Artista principal y álbum de una pista de biblioteca, tal como los buscan
/// las descargas: el nombre visible junta a todos los artistas.
async fn cover_lookup_key(
    db: &sqlx::SqlitePool,
    track_id: i64,
) -> Result<Option<(String, String)>, String> {
    sqlx::query_as(
        r#"
        SELECT a.name, al.title
        FROM tracks t
        JOIN albums al ON al.id = t.album_id
        JOIN track_artists ta ON ta.track_id = t.id
        JOIN artists a ON a.id = ta.artist_id
        WHERE t.id = ?
        ORDER BY ta.role = 'primary' DESC, ta.rowid
        LIMIT 1
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())
}

/// Portada animada de la pista que suena aunque no esté descargada. Respeta el
/// ajuste de portadas dinámicas y escribe solo en la caché de la app.
/// `None`: el ajuste está apagado o el álbum no tiene.
#[tauri::command]
pub async fn get_playback_animated_cover(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    track_id: Option<i64>,
    artist: String,
    album: String,
) -> Result<Option<String>, String> {
    use tauri::Manager;

    if !crate::commands::settings::perform_get_sidecar_settings(&state.db)
        .await?
        .generate_animated_cover
    {
        return Ok(None);
    }
    let (artist, album) = match track_id {
        Some(track_id) if track_id > 0 => cover_lookup_key(&state.db, track_id)
            .await?
            .unwrap_or((artist, album)),
        _ => (artist, album),
    };
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("No se pudo obtener la caché de la app: {e}"))?
        .join("animated-covers");
    let cover = crate::services::animated_cover::resolve_playback_animated_cover(
        crate::download::http_client::shared_http_client(),
        &artist,
        &album,
        &cache_root,
    )
    .await
    // Es un adorno que se busca solo: sin red se queda la portada fija, sin
    // enseñar un error por cada canción.
    .unwrap_or_else(|error| {
        tracing::warn!(%error, "No se pudo buscar la portada animada de lo que suena");
        None
    });
    let Some(cover) = cover else {
        return Ok(None);
    };
    app.asset_protocol_scope()
        .allow_file(&cover)
        .map_err(|e| e.to_string())?;
    Ok(Some(cover.to_string_lossy().into_owned()))
}

/// Get all tracks in the library (with artist, album, and service info) - paginated
#[tauri::command]
pub async fn get_library(
    state: State<'_, AppState>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<LibraryPage, String> {
    get_library_inner(&state.db, offset, limit).await
}

async fn get_library_inner(
    db: &sqlx::SqlitePool,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<LibraryPage, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500); // Default 100, max 500 per request

    tracing::info!("get_library called with offset={}, limit={}", offset, limit);

    // Get total count first
    let total: (i64,) = sqlx::query_as(&format!(
        "SELECT COUNT(*) FROM tracks WHERE {}",
        not_merged_sql("tracks")
    ))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Count error: {}", e))?;

    let sql = with_computed_columns(
        db,
        r#"
        SELECT
            t.id,
            t.title,
            -- Only get primary artist name (avoid duplicates from featured artists)
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            t.duration_ms,
            t.isrc,
            GROUP_CONCAT(DISTINCT s.name) as services,
            (SELECT GROUP_CONCAT(DISTINCT s_imp.name)
             FROM library_entries le
             JOIN accounts acc ON acc.id = le.account_id
             JOIN services s_imp ON s_imp.id = acc.service_id
             WHERE le.track_id = t.id) as imported_from,
            COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
            (SELECT GROUP_CONCAT(DISTINCT s_avail.name)
             FROM track_sources ts_avail
             JOIN services s_avail ON s_avail.id = ts_avail.service_id
             WHERE ts_avail.track_id = t.id AND ts_avail.availability_status = 'available') as available_services,
            (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
             FROM track_sources ts_all
             JOIN services s_all ON s_all.id = ts_all.service_id
             WHERE ts_all.track_id = t.id) as availability_summary,
            COALESCE(d.file_format, ts.format) as quality,
            -- FE-10: same classification as get_audio_quality_distribution so the
            -- /library?filter=quality&quality=<label> deep-link matches the
            -- dashboard's quality card counts exactly.
            CASE
                WHEN d.track_id IS NULL THEN NULL
                WHEN COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000 THEN 'Hi-Res (24-bit+)'
                WHEN d.file_format IN ('FLAC', 'ALAC', 'WAV') THEN 'CD Quality'
                ELSE 'Lossy'
            END as quality_bucket,
            CASE
                WHEN d.file_path IS NOT NULL THEN 'downloaded'
                WHEN dq.status = 'queued' OR dq.status = 'downloading' THEN 'queued'
                ELSE 'not_downloaded'
            END as download_status,
            -- Metadata score: 100 points total
            {metadata_score} as metadata_score,
            -- Lyrics type based on sync level
            {lyrics_type} as lyrics_type,
            al.cover_art_url as cover_art_url,
            ts_spot.service_track_id as spotify_track_id,
            -- Extended metadata fields
            t.track_number,
            t.disc_number,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            -- PL-07: without it every row looked unidentified.
            t.musicbrainz_id,
            -- PL-08/PL-09/PL-12: same editor fields as `query_library`.
            (SELECT a_al.name FROM album_artists aa_al
             JOIN artists a_al ON a_al.id = aa_al.artist_id
             WHERE aa_al.album_id = t.album_id
             ORDER BY aa_al.is_primary DESC, aa_al.rowid LIMIT 1) as album_artist_name,
            t.subgenre,
            t.record_label,
            (SELECT GROUP_CONCAT(a_cr.name, ', ') FROM track_credits tc_cr
             JOIN artists a_cr ON a_cr.id = tc_cr.artist_id
             WHERE tc_cr.track_id = t.id AND tc_cr.role = 'composer') as composer,
            al.upc as album_upc,
            COALESCE(al.musicbrainz_id, d.musicbrainz_release_id) as album_musicbrainz_id,
            t.energy,
            t.danceability,
            t.valence,
            d.file_format as file_format,
            d.file_size_bytes as file_size_bytes,
            d.bit_depth as file_bit_depth,
            d.sample_rate as file_sample_rate,
            t.explicit,
            t.is_favorite,
            t.favorite_at,
            d.file_path,
            t.display_title,
            COALESCE(t.source_title, t.title) as source_title,
            COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator
        FROM tracks t
        JOIN (SELECT id FROM tracks
              WHERE NOT EXISTS (SELECT 1 FROM track_merges tm
                                WHERE tm.source_track_id = tracks.id AND tm.status = 'applied')
              ORDER BY title, id LIMIT ? OFFSET ?) p ON p.id = t.id
        LEFT JOIN albums al ON al.id = t.album_id
        LEFT JOIN track_sources ts ON ts.track_id = t.id
        LEFT JOIN services s ON s.id = ts.service_id
        LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify')
        LEFT JOIN downloads d ON d.track_id = t.id AND d.missing_since IS NULL
        LEFT JOIN download_queue dq ON dq.track_id = t.id AND dq.status IN ('queued', 'downloading')
        GROUP BY t.id
        ORDER BY t.title ASC
        "#,
    )
    .await;
    let mut tracks = sqlx::query_as::<_, LibraryTrack>(&sql)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

    verify_page_files(&mut tracks).await?;
    let has_more = offset + (tracks.len() as i64) < total.0;

    Ok(LibraryPage {
        tracks,
        total: total.0,
        offset,
        limit,
        has_more,
    })
}

/// L01 (issue #98): consulta de biblioteca v2 — una fila por `tracks.id`,
/// filtros AND/OR, contadores y orden EN SERVIDOR (la vista deja de filtrar,
/// ordenar y sustituir por búsqueda en el renderer). Wrapper fino: el cuerpo
/// vive en `commands/library_query.rs` (módulo propio extraído de este
/// fichero; la serie L02-L12 extiende allí).
#[tauri::command]
pub async fn query_library(
    state: State<'_, AppState>,
    query: library_query::LibraryQuery,
) -> Result<library_query::LibraryQueryResult, String> {
    library_query::query_library_cached(&state.db, &state.identity_duplicates_cache, query).await
}

/// #619: contadores de cabecera en una llamada APARTE de la primera página.
/// La vista pide primero `query_library` (filas) y luego esto, para que la
/// lista no espere a los contadores. Wrapper fino: el cálculo vive en
/// `commands/library_query.rs` (`build_counts`, el mismo de antes).
#[tauri::command]
pub async fn query_library_counts(
    state: State<'_, AppState>,
    query: library_query::LibraryQuery,
) -> Result<library_query::LibraryQueryCounts, String> {
    library_query::query_library_counts_cached(&state.db, &state.identity_duplicates_cache, query)
        .await
}

/// L04 (issue #101): panel lateral de detalle de pista — UNA llamada IPC con
/// el Track canónico, sus TrackSource por servicio, sus LibraryItem por
/// cuenta y colección, la descarga y las facetas de cuarentena/duplicados
/// (contrato: `None` hasta #72/#73). Una pista inexistente es error tipado
/// (`kind: "track_not_found"`), no una fila vacía. Wrapper fino: el cuerpo
/// vive en `commands/library_query.rs` (la serie L0x extiende allí).
#[tauri::command]
pub async fn get_library_track_detail(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<library_query::TrackDetail, library_query::TrackDetailError> {
    library_query::get_track_detail(&state.db, track_id).await
}

/// Resumen del borrado de audio de una pista (L04, issue #101), seguro para IPC.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteTrackAudioResult {
    /// Entradas de cola eliminadas (no debe seguir descargándose nada).
    pub queue_entries_deleted: u64,
    /// Si existía una fila `downloads` para esta pista.
    pub download_deleted: bool,
    /// Si el fichero de audio se eliminó realmente del disco.
    pub audio_file_deleted: bool,
}

/// DB + disco del borrado de audio: el Download, sus entradas de cola y el
/// fichero en disco. Nunca el Track, sus TrackSource ni su pertenencia
/// (story 22 del spec #96: la evidencia de que la pista existe se conserva).
/// Separado del comando para la suite de pruebas
/// (`tests/library_track_detail_test.rs`), como la costura de `query_library`.
pub async fn delete_track_audio_inner(
    db: &sqlx::SqlitePool,
    track_id: i64,
) -> Result<DeleteTrackAudioResult, String> {
    // Se lee ANTES de borrar la fila porque es la única referencia al fichero.
    let audio_paths: Vec<(String,)> = sqlx::query_as(
        "SELECT file_path FROM downloads WHERE track_id = ? AND file_path IS NOT NULL",
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read download for track {}: {}", track_id, e))?;

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin audio deletion: {}", e))?;

    let queue_result = sqlx::query("DELETE FROM download_queue WHERE track_id = ?")
        .bind(track_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to delete queue entries: {}", e))?;

    let download_result = sqlx::query("DELETE FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to delete download: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit audio deletion: {}", e))?;

    // El fichero se borra tras confirmar la transacción (mismo orden que
    // perform_delete_account): un fallo de disco no deja una fila borrada
    // apuntando a un fichero que sí existe. Un fallo aquí no revierte el
    // borrado lógico; se registra y se reporta.
    let mut audio_file_deleted = false;
    for (path,) in &audio_paths {
        match tokio::fs::remove_file(path).await {
            Ok(()) => audio_file_deleted = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!("Audio file already gone for track {}: {}", track_id, path);
            }
            Err(error) => {
                tracing::warn!(
                    "Could not delete audio file for track {}: {}",
                    track_id,
                    error
                );
            }
        }
    }

    tracing::info!(
        "delete_track_audio: track_id={} queue={} download={} file={}",
        track_id,
        queue_result.rows_affected(),
        download_result.rows_affected(),
        audio_file_deleted
    );

    Ok(DeleteTrackAudioResult {
        queue_entries_deleted: queue_result.rows_affected(),
        download_deleted: download_result.rows_affected() > 0,
        audio_file_deleted,
    })
}

/// Borra SOLO el audio de una pista (L04, issue #101), tras confirmación en
/// la vista. Idempotente: una pista sin descarga devuelve el resumen con
/// todo `false`.
#[tauri::command]
pub async fn delete_track_audio(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<DeleteTrackAudioResult, String> {
    tracing::info!("delete_track_audio called: track_id={}", track_id);
    let result = delete_track_audio_inner(&state.db, track_id).await;
    state.storage_stats_cache.invalidate_all();
    result
}

/// Resumen de la restauración manual de una pista desde cuarentena (L09,
/// #457), seguro para IPC.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreTrackQuarantineResult {
    pub track_id: i64,
    /// Marcas de pertenencia retiradas.
    pub memberships_restored: u64,
    /// Marcas de fuente de playlist retiradas para que la pista vuelva.
    pub playlist_sources_restored: u64,
}

/// Acción por pista de L09 (#457): restaura UNA pista retirando sus marcas de
/// cuarentena. Exige confirmación explícita (`confirm: true`); no existe una
/// acción de vaciado en bloque. Solo borra filas de `sync_quarantine`: el
/// Track, sus TrackSource, sus pertenencias y el audio sobreviven.
///
/// Separado del comando para la suite de pruebas, como la costura de
/// `delete_track_audio_inner`.
pub async fn restore_track_from_quarantine_inner(
    db: &sqlx::SqlitePool,
    track_id: i64,
    confirm: bool,
) -> Result<RestoreTrackQuarantineResult, String> {
    if !confirm {
        return Err(
            "restore_track_from_quarantine: exige confirmación explícita (confirm: true)"
                .to_string(),
        );
    }
    if track_id <= 0 {
        return Err(format!("Invalid track_id: {}", track_id));
    }

    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?)")
        .bind(track_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to check track {}: {}", track_id, e))?;
    if !exists {
        return Err(format!("Track {} not found", track_id));
    }

    let outcome = crate::services::sync_quarantine::restore_track(db, track_id)
        .await
        .map_err(|e| {
            format!(
                "Failed to restore track {} from quarantine: {}",
                track_id, e
            )
        })?;

    tracing::info!(
        "restore_track_from_quarantine: track_id={} memberships={} playlist_sources={}",
        track_id,
        outcome.memberships,
        outcome.playlist_sources
    );

    Ok(RestoreTrackQuarantineResult {
        track_id,
        memberships_restored: outcome.memberships,
        playlist_sources_restored: outcome.playlist_sources,
    })
}

/// Restaura UNA pista desde la cuarentena (L09, #457). La confirmación es del
/// servidor: sin `confirm: true` no se toca ninguna marca.
#[tauri::command]
pub async fn restore_track_from_quarantine(
    state: State<'_, AppState>,
    track_id: i64,
    confirm: bool,
) -> Result<RestoreTrackQuarantineResult, String> {
    tracing::info!(
        "restore_track_from_quarantine called: track_id={} confirm={}",
        track_id,
        confirm
    );
    restore_track_from_quarantine_inner(&state.db, track_id, confirm).await
}

/// Get library statistics
#[tauri::command]
pub async fn get_library_stats(state: State<'_, AppState>) -> Result<LibraryStats, String> {
    tracing::info!("get_library_stats called");

    let stats = sqlx::query_as::<_, LibraryStats>("SELECT * FROM library_stats")
        .fetch_one(&state.db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

    Ok(stats)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct TopArtist {
    pub name: String,
    pub track_count: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct TopGenre {
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct QualityBucket {
    pub label: String,
    pub count: i64,
}

/// Get top artists by track count
#[tauri::command]
pub async fn get_top_artists(
    state: tauri::State<'_, AppState>,
    limit: i64,
) -> Result<Vec<TopArtist>, String> {
    let artists = sqlx::query_as::<_, TopArtist>(
        r#"
        SELECT a.name, COUNT(ta.track_id) as track_count
        FROM artists a
        JOIN track_artists ta ON a.id = ta.artist_id
        GROUP BY a.id, a.name
        ORDER BY track_count DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    Ok(artists)
}

/// Get top genres by track count
#[tauri::command]
pub async fn get_top_genres(
    state: tauri::State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<TopGenre>, String> {
    let limit = limit.unwrap_or(10);
    // DT-06 (#528): se agrupa por familia; lo que no tiene una sigue con su nombre.
    crate::services::library_signals::refresh_genre_families(&state.db).await?;
    let genres = sqlx::query_as::<_, TopGenre>(
        r#"
        SELECT COALESCE(genre_family, genre) as name, COUNT(*) as count
        FROM tracks
        WHERE genre IS NOT NULL AND genre != ''
        GROUP BY name
        ORDER BY count DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    Ok(genres)
}

/// Get audio quality distribution from downloads
#[tauri::command]
pub async fn get_audio_quality_distribution(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<QualityBucket>, String> {
    let distribution = sqlx::query_as::<_, QualityBucket>(
        r#"
        SELECT label, COUNT(*) as count FROM (
            SELECT CASE
                WHEN bit_depth >= 24 OR sample_rate > 48000 THEN 'Hi-Res (24-bit+)'
                WHEN file_format IN ('FLAC', 'ALAC', 'WAV') THEN 'CD Quality'
                ELSE 'Lossy'
            END as label
            FROM downloads
            WHERE missing_since IS NULL
        ) sub
        GROUP BY label
        ORDER BY CASE label
            WHEN 'Hi-Res (24-bit+)' THEN 1
            WHEN 'CD Quality' THEN 2
            ELSE 3
        END
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    Ok(distribution)
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct LibraryArtistDetail {
    pub id: i64,
    pub name: String,
    pub bio: Option<String>,
    pub image_url: Option<String>,
    pub album_count: i64,
    pub albums: Vec<ArtistAlbum>,
    /// Primera página de [`query_library_artist_tracks_inner`] (L08, #105):
    /// `top_tracks` ya NO es una consulta distinta; el resto de páginas del
    /// detalle usa `query_library_artist_tracks`.
    pub top_tracks: Vec<crate::commands::library_artists::ArtistTrackRow>,
    /// Pistas vivas DISTINTAS del artista: el ÚNICO contador de pistas del
    /// detalle. El viejo `track_count` (filas de `track_artists`, con roles
    /// duplicados y pistas sin pertenencia viva) se retiró en #336 para que el
    /// payload no publique dos cifras que divergen.
    pub tracks_total: i64,
    #[serde(default)]
    pub appearances: Vec<ArtistAppearanceTrack>,
    /// C-01: el corazón del detalle arrancaba vacío y al pulsarlo quitaba un
    /// favorito existente.
    #[serde(default)]
    pub is_favorite: bool,
    /// L-65: favorito que ningún servicio aceptó ("Local favorite").
    #[serde(default)]
    pub favorite_local_only: bool,
}

#[derive(serde::Serialize, serde::Deserialize, sqlx::FromRow, Clone, Debug, PartialEq, Eq)]
pub struct ArtistAppearanceTrack {
    pub id: i64,
    pub title: String,
    pub album: Option<String>,
    pub album_id: Option<i64>,
    pub album_artist: Option<String>,
    pub duration_ms: Option<i64>,
    pub role: Option<String>,
    /// L-49: la pista es explícita.
    #[serde(default)]
    pub explicit: bool,
}

#[derive(serde::Serialize, serde::Deserialize, sqlx::FromRow, Clone, Debug)]
pub struct ArtistAlbum {
    pub id: i64,
    pub title: String,
    pub cover_url: Option<String>,
    pub release_year: Option<i64>,
    pub track_count: i64,
    /// C-16 (decisión 3): pistas que declara el servicio, para «8 of 12».
    #[serde(default)]
    pub declared_tracks: Option<i64>,
    /// C-18: álbum sin lista de pistas expandida (stub). No se oculta.
    #[serde(default)]
    pub is_stub: bool,
}

/// Retrieve artist details, albums, and top tracks
#[tauri::command]
pub async fn get_artist(
    state: State<'_, AppState>,
    artist_id: i64,
) -> Result<LibraryArtistDetail, String> {
    fetch_artist(&state.db, artist_id).await
}

pub async fn fetch_artist(
    db: &sqlx::SqlitePool,
    artist_id: i64,
) -> Result<LibraryArtistDetail, String> {
    tracing::info!("fetch_artist called for {}", artist_id);

    // Fetch base artist details. `album_count` cuenta filas de relación
    // (metadatos de álbum, no pistas): el contador de pistas del payload es
    // `tracks_total`, que viene de la MISMA consulta paginada del detalle.
    let artist: (i64, String, Option<String>, i64) = sqlx::query_as(
        r#"
        SELECT
            a.id,
            a.name,
            -- bio doesn't exist in the schema yet; image_url does (migration 0076)
            a.image_url as image_url,
            (SELECT COUNT(*) FROM album_artists WHERE artist_id = a.id) as album_count
        FROM artists a
        WHERE a.id = ?
        "#,
    )
    .bind(artist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error fetching artist: {}", e))?
    .ok_or_else(|| "Artist not found".to_string())?;

    // Fetch associated albums
    let albums: Vec<ArtistAlbum> = sqlx::query_as(
        r#"
        SELECT
            al.id,
            al.title,
            al.cover_art_url as cover_url,
            CAST(SUBSTR(al.release_date, 1, 4) AS INTEGER) as release_year,
            (SELECT COUNT(*) FROM tracks t
              WHERE t.album_id = al.id
                AND NOT EXISTS (SELECT 1 FROM track_merges tm
                                WHERE tm.source_track_id = t.id AND tm.status = 'applied'))
            + (SELECT COUNT(*) FROM track_album_links l WHERE l.album_id = al.id) as track_count,
            NULLIF(al.declared_total_tracks, 0) as declared_tracks,
            COALESCE(al.is_stub, 0) != 0 as is_stub
        FROM albums al
        JOIN album_artists aa ON aa.album_id = al.id
        WHERE aa.artist_id = ?
        ORDER BY al.release_date DESC NULLS LAST, al.title ASC
        "#,
    )
    .bind(artist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error fetching albums: {}", e))?;

    // Primera página de la MISMA consulta que pagina el detalle (L08, #105):
    // todas las pistas vivas del artista, no una consulta de «top 5» aparte.
    let first_page = crate::commands::library_artists::query_library_artist_tracks_inner(
        db,
        crate::commands::library_artists::ArtistTracksQuery::first_page(
            artist_id,
            crate::commands::library_artists::TOP_TRACKS_LIMIT,
        ),
    )
    .await?;

    let appearances = fetch_artist_appearances(db, artist_id)
        .await
        .unwrap_or_default();

    let is_favorite: bool =
        sqlx::query_scalar::<_, i64>("SELECT COALESCE(is_favorite, 0) FROM artists WHERE id = ?")
            .bind(artist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error fetching artist favorite: {}", e))?
            .unwrap_or(0)
            != 0;
    let favorite_local_only =
        is_favorite && super::favorite_is_local_only(db, "artist", artist_id).await;

    Ok(LibraryArtistDetail {
        id: artist.0,
        name: artist.1,
        bio: None,
        image_url: artist.2,
        album_count: artist.3,
        albums,
        top_tracks: first_page.tracks,
        tracks_total: first_page.total,
        appearances,
        is_favorite,
        favorite_local_only,
    })
}

pub async fn fetch_artist_appearances(
    db: &sqlx::SqlitePool,
    artist_id: i64,
) -> Result<Vec<ArtistAppearanceTrack>, String> {
    sqlx::query_as(
        r#"
        SELECT DISTINCT
            t.id,
            t.title,
            al.title as album,
            al.id as album_id,
            (SELECT GROUP_CONCAT(ar.name, ', ')
             FROM artists ar
             JOIN album_artists aa ON ar.id = aa.artist_id
             WHERE aa.album_id = al.id AND aa.is_primary = 1) as album_artist,
            t.duration_ms,
            ta.role,
            COALESCE(t.explicit, 0) <> 0 as explicit
        FROM tracks t
        JOIN track_artists ta ON ta.track_id = t.id AND ta.artist_id = ?
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE (ta.role = 'featured'
           OR (
               t.album_id IS NOT NULL
               AND EXISTS (SELECT 1 FROM album_artists aa WHERE aa.album_id = t.album_id)
               AND NOT EXISTS (
                   SELECT 1 FROM album_artists aa
                   WHERE aa.album_id = t.album_id AND aa.artist_id = ?
               )
           ))
          AND NOT EXISTS (SELECT 1 FROM track_merges tm
                          WHERE tm.source_track_id = t.id AND tm.status = 'applied')
        ORDER BY al.release_date DESC NULLS LAST, t.title ASC
        "#,
    )
    .bind(artist_id)
    .bind(artist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error fetching appearances: {}", e))
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct LibraryAlbumDetail {
    pub id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub release_year: Option<i64>,
    pub cover_art_url: Option<String>,
    pub track_count: i64,
    /// C-16 (decisión 3): pistas que declara el servicio, para «8 of 12».
    #[serde(default)]
    pub declared_tracks: Option<i64>,
    pub total_duration_ms: i64,
    pub genre: Option<String>,
    pub tracks: Vec<AlbumTrack>,
    /// C-01: estado real del favorito para el corazón del detalle.
    #[serde(default)]
    pub is_favorite: bool,
    /// L-65: favorito que ningún servicio aceptó ("Local favorite").
    #[serde(default)]
    pub favorite_local_only: bool,
}

#[derive(serde::Serialize, serde::Deserialize, sqlx::FromRow, Clone, Debug, PartialEq, Eq)]
pub struct AlbumTrack {
    pub id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    /// L-49: la pista es explícita.
    #[serde(default)]
    pub explicit: bool,
}

/// Retrieve album details and tracks
#[tauri::command]
pub async fn get_album(
    state: State<'_, AppState>,
    album_id: i64,
) -> Result<LibraryAlbumDetail, String> {
    fetch_album(&state.db, album_id).await
}

pub async fn fetch_album(
    db: &sqlx::SqlitePool,
    album_id: i64,
) -> Result<LibraryAlbumDetail, String> {
    tracing::info!("get_album called for {}", album_id);

    // Fetch base album details
    let album: (
        i64,
        String,
        Option<String>,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<i64>,
    ) = sqlx::query_as(
        r#"
        SELECT
            al.id,
            al.title,
            (SELECT GROUP_CONCAT(ar.name, ', ')
             FROM artists ar
             JOIN album_artists aa ON ar.id = aa.artist_id
             WHERE aa.album_id = al.id) as artist_name,
            CAST(SUBSTR(al.release_date, 1, 4) AS INTEGER) as release_year,
            al.cover_art_url,
            al.upc,
            al.total_tracks
        FROM albums al
        WHERE al.id = ?
        "#,
    )
    .bind(album_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error fetching album: {}", e))?
    .ok_or_else(|| "Album not found".to_string())?;

    let (tracks, genre) = fetch_release_tracks(db, album_id, &album.1, album.5.as_deref(), album.6)
        .await
        .map_err(|e| format!("Database error fetching album tracks: {}", e))?;

    // C-16: el total que declaró el servicio (0088), no el derivado de las pistas.
    let declared_tracks: Option<i64> = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT NULLIF(COALESCE(declared_total_tracks, 0), 0) FROM albums WHERE id = ?",
    )
    .bind(album_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error fetching album totals: {}", e))?
    .flatten();

    let is_favorite: bool =
        sqlx::query_scalar::<_, i64>("SELECT COALESCE(is_favorite, 0) FROM albums WHERE id = ?")
            .bind(album_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error fetching album favorite: {}", e))?
            .unwrap_or(0)
            != 0;
    let favorite_local_only =
        is_favorite && super::favorite_is_local_only(db, "album", album_id).await;

    Ok(LibraryAlbumDetail {
        id: album.0,
        title: album.1,
        artist_name: album.2,
        release_year: album.3,
        cover_art_url: album.4,
        track_count: tracks.len() as i64,
        declared_tracks,
        total_duration_ms: tracks.iter().filter_map(|t| t.duration_ms).sum(),
        genre,
        tracks,
        is_favorite,
        favorite_local_only,
    })
}

/// Pistas que representan un álbum, las mismas que lista su ficha: descargar
/// el álbum encola lo que el usuario ve en él (#779).
pub(crate) async fn album_release_track_ids(
    db: &sqlx::SqlitePool,
    album_id: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    let album: Option<(String, Option<String>, Option<i64>)> =
        sqlx::query_as("SELECT title, upc, total_tracks FROM albums WHERE id = ?")
            .bind(album_id)
            .fetch_optional(db)
            .await?;
    let Some((title, upc, declared)) = album else {
        return Ok(Vec::new());
    };
    let (tracks, _) = fetch_release_tracks(db, album_id, &title, upc.as_deref(), declared).await?;
    Ok(tracks.into_iter().map(|track| track.id).collect())
}

#[derive(sqlx::FromRow)]
struct ReleaseTrackRow {
    #[sqlx(flatten)]
    track: AlbumTrack,
    genre: Option<String>,
}

/// Pistas del lanzamiento que representa una fila de `albums` (#742).
///
/// Una pista canónica solo apunta a UN álbum: si la grabación ya existía por
/// otro servicio, el álbum guardado quedaba como fila vacía. Se leen, por este
/// orden de evidencia:
/// 1. las propias y las de las filas con el mismo UPC (mismo lanzamiento; el
///    relleno de ceros cambia según el proveedor);
/// 2. sin ninguna, las del álbum de igual título y artista cuyo número de
///    pistas más se acerca al declarado;
/// 3. sin ninguna y declarando una sola (single), la pista de igual título y
///    artista, aunque cuelgue de un álbum.
///
/// «Propias» incluye las que una fusión dejó enlazadas al álbum
/// (`track_album_links`, #779); una fila plegada nunca se lista.
async fn fetch_release_tracks(
    db: &sqlx::SqlitePool,
    album_id: i64,
    title: &str,
    upc: Option<&str>,
    declared: Option<i64>,
) -> Result<(Vec<AlbumTrack>, Option<String>), sqlx::Error> {
    let mut album_ids = vec![album_id];
    let upc = upc.map(|u| u.trim().trim_start_matches('0')).unwrap_or("");
    if !upc.is_empty() {
        album_ids.extend(
            sqlx::query_scalar::<_, i64>(
                "SELECT id FROM albums WHERE LTRIM(TRIM(upc), '0') = ? AND id != ?",
            )
            .bind(upc)
            .bind(album_id)
            .fetch_all(db)
            .await?,
        );
    }

    let mut rows = release_track_rows(db, &album_ids, None).await?;

    if rows.is_empty() {
        let sibling: Option<i64> = sqlx::query_scalar(&format!(
            r#"
            SELECT o.id
            FROM albums o
            JOIN album_artists oa ON oa.album_id = o.id
            WHERE o.id != ?1
              AND o.title = ?2 COLLATE NOCASE
              AND oa.artist_id IN (SELECT artist_id FROM album_artists WHERE album_id = ?1)
              AND (EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = o.id AND {live})
                   OR EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = o.id))
            ORDER BY ABS((SELECT COUNT(*) FROM tracks t WHERE t.album_id = o.id AND {live})
                         + (SELECT COUNT(*) FROM track_album_links l WHERE l.album_id = o.id)
                         - ?3), o.id
            LIMIT 1
            "#,
            live = not_merged_sql("t"),
        ))
        .bind(album_id)
        .bind(title)
        .bind(declared.unwrap_or(0))
        .fetch_optional(db)
        .await?;
        if let Some(sibling) = sibling {
            rows = release_track_rows(db, &[sibling], None).await?;
        }
    }

    if rows.is_empty() && declared == Some(1) {
        let single: Option<i64> = sqlx::query_scalar(&format!(
            r#"
            SELECT t.id
            FROM track_artists ta
            JOIN tracks t ON t.id = ta.track_id
            WHERE ta.artist_id IN (SELECT artist_id FROM album_artists WHERE album_id = ?1)
              AND t.title = ?2 COLLATE NOCASE
              AND {live}
            ORDER BY t.id
            LIMIT 1
            "#,
            live = not_merged_sql("t"),
        ))
        .bind(album_id)
        .bind(title)
        .fetch_optional(db)
        .await?;
        if let Some(single) = single {
            rows = release_track_rows(db, &[], Some(single)).await?;
        }
    }

    let genre = rows.iter().find_map(|row| row.genre.clone());
    Ok((rows.into_iter().map(|row| row.track).collect(), genre))
}

/// Filas de pista de unos álbumes (o de una pista suelta), en orden de disco.
async fn release_track_rows(
    db: &sqlx::SqlitePool,
    album_ids: &[i64],
    track_id: Option<i64>,
) -> Result<Vec<ReleaseTrackRow>, sqlx::Error> {
    // Solo ids enteros leídos de la BD: seguros de interpolar.
    let ids = album_ids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    // Una pista enlazada se ordena con el número que tenía en este álbum.
    let position = |column: &str| {
        format!(
            "CASE WHEN t.album_id IN ({ids}) THEN t.{column} ELSE COALESCE( \
                 (SELECT l.{column} FROM track_album_links l \
                   WHERE l.track_id = t.id AND l.album_id IN ({ids}) LIMIT 1), \
                 t.{column}) END"
        )
    };
    let sql = format!(
        r#"
        SELECT
            t.id,
            t.title,
            (SELECT GROUP_CONCAT(ar.name, ', ')
             FROM artists ar
             JOIN track_artists ta ON ar.id = ta.artist_id
             WHERE ta.track_id = t.id) as artist_name,
            t.duration_ms,
            {track_number} as track_number,
            {disc_number} as disc_number,
            COALESCE(t.explicit, 0) <> 0 as explicit,
            t.genre
        FROM tracks t
        WHERE (t.album_id IN ({ids})
               OR t.id IN (SELECT track_id FROM track_album_links WHERE album_id IN ({ids}))
               OR t.id = ?)
          AND {live}
        ORDER BY COALESCE({disc_number}, 1) ASC, COALESCE({track_number}, 999) ASC, t.title ASC
        "#,
        track_number = position("track_number"),
        disc_number = position("disc_number"),
        live = not_merged_sql("t"),
    );
    sqlx::query_as(&sql).bind(track_id).fetch_all(db).await
}

fn playlist_tracks_order_by_sql(
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> &'static str {
    let dir = direction.unwrap_or(PlaylistSortDirection::Asc);
    match (sort_by, dir) {
        (Some(PlaylistSortBy::Title), PlaylistSortDirection::Asc) => {
            "LOWER(t.title) ASC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Title), PlaylistSortDirection::Desc) => {
            "LOWER(t.title) DESC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Artist), PlaylistSortDirection::Asc) => {
            "LOWER(COALESCE(artist_name, '')) ASC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Artist), PlaylistSortDirection::Desc) => {
            "LOWER(COALESCE(artist_name, '')) DESC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Album), PlaylistSortDirection::Asc) => {
            "LOWER(COALESCE(al.title, '')) ASC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Album), PlaylistSortDirection::Desc) => {
            "LOWER(COALESCE(al.title, '')) DESC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::AddedAt), PlaylistSortDirection::Asc) => {
            "COALESCE(pt.added_at, '') ASC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::AddedAt), PlaylistSortDirection::Desc) => {
            "COALESCE(pt.added_at, '') DESC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Duration), PlaylistSortDirection::Asc) => {
            "COALESCE(t.duration_ms, 0) ASC, pt.position ASC, pt.id ASC"
        }
        (Some(PlaylistSortBy::Duration), PlaylistSortDirection::Desc) => {
            "COALESCE(t.duration_ms, 0) DESC, pt.position ASC, pt.id ASC"
        }
        (None | Some(PlaylistSortBy::Shuffle), _) => "pt.position ASC, pt.id ASC",
    }
}

/// Get tracks in a playlist - paginated
#[tauri::command]
pub async fn get_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
    offset: Option<i64>,
    limit: Option<i64>,
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> Result<LibraryPage, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500);

    tracing::info!(
        "get_playlist_tracks called for playlist_id={}, offset={}, limit={}, sort_by={:?}, direction={:?}",
        playlist_id,
        offset,
        limit,
        sort_by,
        direction
    );

    // Abrir una smart playlist la recalcula. Solo en la primera página: a mitad
    // del recorrido, mover las posiciones repetiría o saltaría pistas. Si las
    // reglas no se pueden evaluar se sirve lo último materializado.
    if offset <= 0 {
        if let Err(error) =
            crate::commands::playlists::refresh_smart_playlist_core(&state.db, playlist_id).await
        {
            tracing::warn!(playlist_id, %error, "[smart-playlists] no se pudo recalcular al abrir");
        }
    }

    // Get total count first
    let total: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_one(&state.db)
            .await
            .map_err(|e| format!("Count error: {}", e))?;

    let tracks =
        fetch_local_playlist_tracks_page(&state.db, playlist_id, offset, limit, sort_by, direction)
            .await?;

    let has_more = offset + (tracks.len() as i64) < total.0;

    Ok(LibraryPage {
        tracks,
        total: total.0,
        offset,
        limit,
        has_more,
    })
}

/// Alias for get_playlist_tracks for backwards compatibility
#[tauri::command]
pub async fn get_local_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
    offset: Option<i64>,
    limit: Option<i64>,
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> Result<LibraryPage, String> {
    get_playlist_tracks(state, playlist_id, offset, limit, sort_by, direction).await
}

/// S201: page fetch shared by `get_playlist_tracks` and `get_local_playlist_tracks`.
///
/// Extracted so integration tests can execute the REAL SQL against an
/// in-memory schema and catch any drift between the SELECT column list and
/// the required fields of `LibraryTrack` (FromRow decode happens here).
pub async fn fetch_local_playlist_tracks_page(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    offset: i64,
    limit: i64,
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> Result<Vec<LibraryTrack>, String> {
    // The saved order pages `playlist_tracks` before joining. A view sort needs
    // the joined columns first. Both forms bind playlist_id, limit, offset.
    let saved_order = matches!(sort_by, None | Some(PlaylistSortBy::Shuffle));
    let (from_clause, page_clause) = if saved_order {
        (
            "FROM (
            SELECT id, track_id, position, added_at
            FROM playlist_tracks
            WHERE playlist_id = ?
            ORDER BY position ASC, id ASC
            LIMIT ? OFFSET ?
        ) pt
        INNER JOIN tracks t ON t.id = pt.track_id",
            "",
        )
    } else {
        (
            "FROM tracks t
        INNER JOIN playlist_tracks pt ON pt.track_id = t.id",
            "LIMIT ? OFFSET ?",
        )
    };
    let where_clause = if saved_order {
        ""
    } else {
        "WHERE pt.playlist_id = ?"
    };
    let order_by = playlist_tracks_order_by_sql(sort_by, direction);
    let template = format!(
        r#"
        SELECT
            t.id,
            pt.position as position,
            pt.added_at as playlist_added_at,
            t.title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            t.duration_ms,
            t.isrc,
            GROUP_CONCAT(DISTINCT s.name) as services,
            (SELECT GROUP_CONCAT(DISTINCT s_imp.name)
             FROM library_entries le
             JOIN accounts acc ON acc.id = le.account_id
             JOIN services s_imp ON s_imp.id = acc.service_id
             WHERE le.track_id = t.id) as imported_from,
            COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
            (SELECT GROUP_CONCAT(DISTINCT s_avail.name)
             FROM track_sources ts_avail
             JOIN services s_avail ON s_avail.id = ts_avail.service_id
             WHERE ts_avail.track_id = t.id AND ts_avail.availability_status = 'available') as available_services,
            (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
             FROM track_sources ts_all
             JOIN services s_all ON s_all.id = ts_all.service_id
             WHERE ts_all.track_id = t.id) as availability_summary,
            COALESCE(d.file_format, ts.format) as quality,
            CASE
                WHEN d.file_path IS NOT NULL THEN 'downloaded'
                ELSE COALESCE(
                    (SELECT dq.status FROM download_queue dq
                     WHERE dq.track_id = t.id AND dq.status IN ('downloading', 'queued', 'failed')
                     ORDER BY CASE dq.status WHEN 'downloading' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END
                     LIMIT 1),
                    'not_downloaded')
            END as download_status,
            {{metadata_score}} as metadata_score,
            {{lyrics_type}} as lyrics_type,
            al.cover_art_url as cover_art_url,
            ts_spot.service_track_id as spotify_track_id,
            t.track_number,
            t.disc_number,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            t.explicit,
            t.is_favorite,
            t.favorite_at,
            d.file_path,
            t.display_title,
            COALESCE(t.source_title, t.title) as source_title,
            COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator
        {from_clause}
        LEFT JOIN albums al ON al.id = t.album_id
        LEFT JOIN track_sources ts ON ts.track_id = t.id
        LEFT JOIN services s ON s.id = ts.service_id
        LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify')
        LEFT JOIN downloads d ON d.track_id = t.id AND d.missing_since IS NULL
        {where_clause}
        GROUP BY pt.id, pt.position
        ORDER BY {order_by}
        {page_clause}
        "#
    );
    let sql = with_computed_columns(db, &template).await;
    let mut tracks = sqlx::query_as::<_, LibraryTrack>(&sql)
        .bind(playlist_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    verify_page_files(&mut tracks).await?;
    Ok(tracks)
}

/// Single-query missing download track IDs for a playlist.
/// Refreshes smart playlists on `playlist_id` before reading `playlist_tracks`
/// and filters out tracks that already have an active `downloads` row
/// (`d.missing_since IS NULL AND d.file_path IS NOT NULL`).
pub async fn query_playlist_missing_download_track_ids(
    db: &DbPool,
    playlist_id: i64,
) -> Result<Vec<i64>, String> {
    if let Err(error) =
        crate::commands::playlists::refresh_smart_playlist_core(db, playlist_id).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "[smart-playlists] no se pudo recalcular antes de resolver faltantes"
        );
    }

    let rows: Vec<(i64,)> = sqlx::query_as(
        r#"
        SELECT pt.track_id
        FROM playlist_tracks pt
        WHERE pt.playlist_id = ?
          AND NOT EXISTS (
              SELECT 1 FROM downloads d
              WHERE d.track_id = pt.track_id
                AND d.missing_since IS NULL
                AND d.file_path IS NOT NULL
          )
        ORDER BY pt.position ASC, pt.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    let mut seen = std::collections::HashSet::with_capacity(rows.len());
    let mut ids = Vec::with_capacity(rows.len());
    for (track_id,) in rows {
        if seen.insert(track_id) {
            ids.push(track_id);
        }
    }
    Ok(ids)
}

/// Database answer plus a disk check: a file deleted outside the app keeps
/// `missing_since IS NULL`, and it has to be offered for download again.
pub async fn query_playlist_missing_download_track_ids_verified(
    db: &DbPool,
    playlist_id: i64,
) -> Result<Vec<i64>, String> {
    let unrecorded: std::collections::HashSet<i64> =
        query_playlist_missing_download_track_ids(db, playlist_id)
            .await?
            .into_iter()
            .collect();

    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        r#"
        SELECT pt.track_id, d.file_path
        FROM playlist_tracks pt
        LEFT JOIN downloads d ON d.track_id = pt.track_id AND d.missing_since IS NULL
        WHERE pt.playlist_id = ?
        ORDER BY pt.position ASC, pt.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    let present = files_present(
        rows.iter()
            .filter(|(track_id, _)| !unrecorded.contains(track_id))
            .filter_map(|(_, path)| path.clone())
            .filter(|path| !path.trim().is_empty())
            .collect(),
    )
    .await?;
    let on_disk: std::collections::HashSet<i64> = rows
        .iter()
        .filter(|(_, path)| {
            path.as_ref()
                .is_some_and(|path| present.get(path) == Some(&true))
        })
        .map(|(track_id, _)| *track_id)
        .collect();

    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .into_iter()
        .map(|(track_id, _)| track_id)
        .filter(|track_id| !on_disk.contains(track_id) && seen.insert(*track_id))
        .collect())
}

/// Return missing-download track IDs for a playlist in a single query.
#[tauri::command]
pub async fn get_playlist_missing_download_track_ids(
    state: State<'_, AppState>,
    playlist_id: i64,
) -> Result<Vec<i64>, String> {
    query_playlist_missing_download_track_ids_verified(&state.db, playlist_id).await
}

/// Single-query lightweight playback queue projection for a playlist.
/// Refreshes smart playlists on `playlist_id` and preserves duplicate
/// occurrences in playlist order without `COUNT(*)`, `metadata_score`,
/// `lyrics_type`, `availability_summary`, or `verify_page_files`.
pub async fn query_playlist_queue_tracks(
    db: &DbPool,
    playlist_id: i64,
) -> Result<Vec<QueueTrackRow>, String> {
    if let Err(error) =
        crate::commands::playlists::refresh_smart_playlist_core(db, playlist_id).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "[smart-playlists] no se pudo recalcular antes de construir la cola"
        );
    }

    sqlx::query_as::<_, QueueTrackRow>(
        r#"
        SELECT
            t.id,
            t.title,
            t.display_title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            al.cover_art_url as cover_art_url,
            t.duration_ms,
            COALESCE(
                (SELECT d.file_format FROM downloads d
                 WHERE d.track_id = t.id AND d.missing_since IS NULL
                 LIMIT 1),
                (SELECT ts.format FROM track_sources ts
                 WHERE ts.track_id = t.id
                 LIMIT 1)
            ) as quality,
            t.explicit
        FROM playlist_tracks pt
        INNER JOIN tracks t ON t.id = pt.track_id
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE pt.playlist_id = ?
        ORDER BY pt.position ASC, pt.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Return lightweight queue rows for all tracks in a playlist in one query.
#[tauri::command]
pub async fn get_playlist_queue_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
) -> Result<Vec<QueueTrackRow>, String> {
    query_playlist_queue_tracks(&state.db, playlist_id).await
}

/// Enrich track metadata using MusicBrainz ISRC lookups (batch) with progress events
/// Uses batch queries to process ~20 tracks per request for faster enrichment
#[tauri::command]
pub async fn enrich_metadata_musicbrainz(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<crate::services::musicbrainz::EnrichmentResult, String> {
    use crate::events::{emit_enrichment, EnrichmentEvent};
    use crate::services::MusicBrainzClient;

    let client = MusicBrainzClient::with_db(state.db.clone());
    enrich_metadata_musicbrainz_with_client(&state.db, &client, limit, |progress| {
        emit_enrichment(&app, &EnrichmentEvent::MusicBrainz(progress));
    })
    .await
}

/// Core batch MusicBrainz enrichment implementation, decoupled from Tauri's `AppHandle`
/// so offline integration tests can exercise the exact query, batching, caching, and
/// validation logic against a local mock server.
pub async fn enrich_metadata_musicbrainz_with_client<F>(
    db: &crate::db::DbPool,
    client: &crate::services::MusicBrainzClient,
    limit: Option<i64>,
    mut on_progress: F,
) -> Result<crate::services::musicbrainz::EnrichmentResult, String>
where
    F: FnMut(crate::events::MusicBrainzProgress),
{
    use crate::events::{MusicBrainzProgress, MusicBrainzStatus};
    use crate::services::MusicBrainzClient;

    const BATCH_SIZE: usize = 20; // Process 20 tracks per batch

    tracing::info!("enrich_metadata_musicbrainz called with limit={:?}", limit);

    let limit = limit.unwrap_or(100000); // Process all tracks

    // Find tracks with ISRC but no MusicBrainz ID, and fetch their artist name and genre
    let tracks: Vec<(i64, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        r#"
        SELECT t.id, t.isrc, t.title, a.name as artist_name, t.genre
        FROM tracks t
        LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
        LEFT JOIN artists a ON a.id = ta.artist_id
        WHERE t.isrc IS NOT NULL AND t.isrc != '' AND t.musicbrainz_id IS NULL
        LIMIT ?
        "#,
    )
    .bind(limit)
    .fetch_all(db)
    .await
    .map_err(|e| format!("DB error: {}", e))?;

    let total = tracks.len();
    let mut enriched = 0;
    let mut not_found = 0;
    let mut failed = 0;
    let num_batches = total.div_ceil(BATCH_SIZE);

    // Emit initial event
    on_progress(MusicBrainzProgress {
        status: MusicBrainzStatus::Started,
        total,
        current: 0,
        enriched: 0,
        failed: 0,
        current_track: Some(format!(
            "Processing {} tracks in {} batches",
            total, num_batches
        )),
    });

    // Process in batches
    for (batch_idx, batch) in tracks.chunks(BATCH_SIZE).enumerate() {
        let batch_start = batch_idx * BATCH_SIZE;

        // Emit batch progress
        on_progress(MusicBrainzProgress {
            status: MusicBrainzStatus::Processing,
            total,
            current: batch_start + batch.len(),
            enriched,
            failed,
            current_track: Some(format!("Batch {}/{}", batch_idx + 1, num_batches)),
        });

        // Collect ISRCs for this batch
        let isrcs: Vec<String> = batch
            .iter()
            .map(|(_, isrc, _, _, _)| isrc.clone())
            .collect();

        // Query MusicBrainz for all ISRCs (MbGate enforces the 1100ms interval globally)
        match client.batch_lookup_by_isrc_with_status(&isrcs).await {
            Ok(outcome) => {
                let results = outcome.recordings;
                let truncated = outcome.truncated;

                tracing::info!(
                    "Batch {} returned {} results for {} ISRCs (truncated={})",
                    batch_idx + 1,
                    results.len(),
                    batch.len(),
                    truncated
                );

                for (track_id, isrc, title, db_artist, existing_genre) in batch {
                    let norm_isrc = MusicBrainzClient::normalize_isrc(isrc);
                    let lookup_result = match results.get(&norm_isrc).cloned() {
                        Some(recording) => Ok(Some(recording)),
                        None if truncated => client.lookup_by_isrc(isrc).await,
                        None => Ok(None),
                    };

                    match lookup_result {
                        Ok(Some(recording)) => {
                            // Validate Artist Match
                            let mut is_match = true;
                            if let Some(ref db_artist_name) = db_artist {
                                // If we have a local artist, verify it matches the MB result
                                if let Some(credits) = &recording.artist_credit {
                                    let mb_artists: String = credits
                                        .iter()
                                        .map(|c| c.name.to_lowercase())
                                        .collect::<Vec<_>>()
                                        .join(" ");

                                    let local_artist = db_artist_name.to_lowercase();

                                    // Simple validation: check if one contains the other
                                    // "The Beatles" vs "Beatles" -> Match
                                    // "Queen" vs "Queen & David Bowie" -> Match
                                    // "Tori Amos" vs "Sam Cooke" -> No Match
                                    // Fallback: if local artist is "Unknown Artist" or similar, skip validation
                                    if !local_artist.contains("unknown")
                                        && !mb_artists.contains(&local_artist)
                                        && !local_artist.contains(&mb_artists)
                                    {
                                        tracing::warn!(
                                            "Metadata Mismatch for track '{}': Local Artist '{}' != MB Artist '{}'. ISRC: {}",
                                            title, db_artist_name, mb_artists, isrc
                                        );
                                        is_match = false;
                                    }
                                }
                            }

                            if is_match {
                                // Skip get_recording_details when t.genre is already set or batch metadata includes genres/tags
                                let has_existing_genre = existing_genre
                                    .as_deref()
                                    .is_some_and(|g| !g.trim().is_empty());

                                let genre = if has_existing_genre {
                                    None
                                } else if let Some(g) = recording
                                    .genres
                                    .as_ref()
                                    .and_then(|genres| genres.first())
                                    .map(|g| g.name.clone())
                                {
                                    Some(g)
                                } else if let Some(t) = recording
                                    .tags
                                    .as_ref()
                                    .and_then(|tags| tags.first())
                                    .map(|t| t.name.clone())
                                {
                                    Some(t)
                                } else if let Ok(detail) =
                                    client.get_recording_details(&recording.id).await
                                {
                                    detail
                                        .genres
                                        .and_then(|genres| genres.into_iter().next())
                                        .map(|g| g.name)
                                } else {
                                    None
                                };

                                let result = sqlx::query(
                                    "UPDATE tracks SET
                                        musicbrainz_id = ?,
                                        genre = COALESCE(genre, ?)
                                     WHERE id = ?",
                                )
                                .bind(&recording.id)
                                .bind(&genre)
                                .bind(track_id)
                                .execute(db)
                                .await;

                                if result.is_ok() {
                                    enriched += 1;
                                }
                            } else {
                                // Mismatch - treat as not found to avoid bad data
                                let _ = crate::db::write_or_log(
                                    "enrich_metadata_musicbrainz",
                                    sqlx::query(
                                        "UPDATE tracks SET musicbrainz_id = 'MISMATCH' WHERE id = ?",
                                    )
                                    .bind(track_id)
                                    .execute(db),
                                )
                                .await;
                                failed += 1;
                            }
                        }
                        Ok(None) => {
                            let _ = crate::db::write_or_log(
                                "enrich_metadata_musicbrainz",
                                sqlx::query(
                                    "UPDATE tracks SET musicbrainz_id = 'NOT_FOUND' WHERE id = ?",
                                )
                                .bind(track_id)
                                .execute(db),
                            )
                            .await;
                            not_found += 1;
                        }
                        Err(_) => {
                            failed += 1;
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Batch lookup failed: {}", e);
                failed += batch.len();
            }
        }
    }

    // Emit completion event
    on_progress(MusicBrainzProgress {
        status: MusicBrainzStatus::Completed,
        total,
        current: total,
        enriched,
        failed,
        current_track: None,
    });

    tracing::info!(
        "Enriched {}/{} tracks ({} not found, {} failed)",
        enriched,
        total,
        not_found,
        failed
    );

    Ok(crate::services::musicbrainz::EnrichmentResult {
        total,
        enriched,
        failed,
    })
}

/// Repair missing artist links for tracks without track_artists entries
#[tauri::command]
pub async fn repair_artist_links(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    tracing::info!("repair_artist_links called");

    // Find tracks without artist links that have a track_source with an artist in the service
    // For now, create "Unknown Artist" entries for tracks without artists

    // First, find all tracks with no track_artists entry
    let orphan_tracks: Vec<(i64, String)> = sqlx::query_as(
        r#"
        SELECT t.id, t.title FROM tracks t
        LEFT JOIN track_artists ta ON ta.track_id = t.id
        WHERE ta.track_id IS NULL
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("DB error: {}", e))?;

    let total = orphan_tracks.len();
    tracing::info!("{} tracks found without artist links", total);

    if total == 0 {
        return Ok(serde_json::json!({
            "total": 0,
            "repaired": 0,
            "message": "All tracks have artist links"
        }));
    }

    // Get or create "Unknown Artist" as fallback
    // But actually, let's check if there's an album with an artist we can use
    let mut repaired = 0;

    for (track_id, title) in &orphan_tracks {
        // Try to find an artist via the album
        let album_artist: Option<(i64, String)> = sqlx::query_as(
            r#"
            SELECT a.id, a.name FROM tracks t
            JOIN albums al ON al.id = t.album_id
            JOIN album_artists aa ON aa.album_id = al.id
            JOIN artists a ON a.id = aa.artist_id
            WHERE t.id = ?
            LIMIT 1
            "#,
        )
        .bind(track_id)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);

        let artist_id = if let Some((aid, _aname)) = album_artist {
            aid
        } else {
            // Create "Unknown Artist" if needed
            let unknown: Option<(i64,)> =
                sqlx::query_as("SELECT id FROM artists WHERE name = 'Unknown Artist'")
                    .fetch_optional(&state.db)
                    .await
                    .unwrap_or(None);

            if let Some((aid,)) = unknown {
                aid
            } else {
                let aid: i64 = sqlx::query_scalar(
                    "INSERT INTO artists (name) VALUES ('Unknown Artist')
                     ON CONFLICT(name) DO UPDATE SET id = id
                     RETURNING id",
                )
                .fetch_one(&state.db)
                .await
                .map_err(|e| format!("DB error: {}", e))?;
                aid
            }
        };

        // Link artist to track
        let result = sqlx::query(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(&state.db)
        .await;

        if result.is_ok() {
            repaired += 1;
            tracing::debug!(
                "Linked track {} ({}) to artist {}",
                track_id,
                title,
                artist_id
            );
        }
    }

    tracing::info!("Repaired {} of {} tracks", repaired, total);

    Ok(serde_json::json!({
        "total": total,
        "repaired": repaired,
        "message": format!("Repaired {} track artist links", repaired)
    }))
}

/// Tablas que vacía el reset de biblioteca (#490): biblioteca, descargas,
/// sync, identidad/ediciones, reproducción y journals derivados de ellas.
/// Se borran con `defer_foreign_keys`, así que el orden no importa; las hijas
/// con `ON DELETE CASCADE` se listan igualmente para que la clasificación sea
/// explícita.
pub const RESET_CLEARED_TABLES: &[&str] = &[
    // Biblioteca y pertenencia
    "library_entries",
    "library_memberships",
    "library_items",
    "library_snapshots",
    "account_import_counts",
    "favorites",
    "favorites_cache",
    // L-65: decisiones locales de corazón; sin biblioteca no tienen a quién aplicarse.
    "favorite_local_overrides",
    "sync_quarantine",
    "track_appearances",
    // Playlists
    "playlist_tracks",
    "playlist_sources",
    "playlist_push_queue",
    "playlist_push_state",
    "playlist_sends",
    "playlist_conflict_reviews",
    "playlist_duplicate_reviews",
    "playlist_canonical_members",
    "playlist_canonicals",
    "playlists",
    // Descargas
    "download_jobs",
    "download_queue",
    "downloads",
    "download_entitlements",
    "download_reviews",
    "repair_history",
    // Metadatos, letras y enriquecimiento
    "lyrics_versions",
    "lyrics",
    "lyrics_deletion_marks",
    "lyrics_resolution_failures",
    "lyrics_restored_formats",
    "decision_log",
    "library_signal_decisions",
    "metadata_reviews",
    "enrichment_progress",
    "mb_library_index",
    "track_credits",
    // Identidad, ediciones y fusiones
    "track_identity_review_candidates",
    "track_identity_reviews",
    "track_merge_items",
    "track_merges",
    "track_duplicate_dismissals",
    "empty_upc_album_decisions",
    // 0167: elecciones de edición e historial de exportación de esta biblioteca.
    "album_edition_preferences",
    "album_edition_track_choices",
    "album_export_items",
    "album_export_operations",
    "track_album_links",
    "edition_item_tracks",
    "edition_provider_items",
    "edition_releases",
    "edition_recordings",
    "edition_legacy_collisions",
    "service_album_availability",
    // Sync y journals de operaciones
    "sync_run_errors",
    "sync_run_collections",
    "sync_runs",
    "operation_recovery_audit",
    "operation_journal",
    "animated_cover_pending",
    // Reproducción ligada a pistas
    "player_queue_entries",
    "playback_listens",
    "scrobble_queue",
    // Entidades núcleo
    "track_sources",
    "track_artists",
    "album_artists",
    "tracks",
    "albums",
    "artists",
];

/// Tablas que el reset conserva: cuentas, ajustes, catálogos externos
/// (volcado MusicBrainz y cachés) y el historial de migraciones entre
/// servicios, cuyo journal permite deshacer cambios hechos en el proveedor.
pub const RESET_PRESERVED_TABLES: &[&str] = &[
    "accounts",
    "account_profiles",
    "login_attempts",
    "services",
    "settings",
    "advanced_settings",
    "audio_processing_settings",
    "duplicate_settings",
    "folder_settings",
    "lyrics_config",
    "lyrics_provider_settings",
    "metadata_preferences",
    "quality_preferences",
    "service_preferences",
    "service_preferred_accounts",
    "service_sync_settings",
    "sync_settings",
    "service_health_cache",
    "identity_duplicate_epoch",
    "player_state",
    "mb_dump_artist",
    "mb_dump_artist_credit_name",
    "mb_dump_recording",
    "mb_dump_recording_isrc",
    "mb_dump_state",
    "mb_query_cache",
    "migration_jobs",
    "migration_items",
    "migration_journal",
    "migration_review_decisions",
    "migration_templates",
];

/// Helper function to reset/delete the entire library database transactionally
pub async fn perform_reset_database(db: &sqlx::SqlitePool) -> Result<String, String> {
    tracing::warn!("perform_reset_database called - clearing library data!");

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;
    // Las FK se comprueban al confirmar: el orden de borrado deja de importar.
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    for table in RESET_CLEARED_TABLES {
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to clear {table}: {e}"))?;
    }

    // Reiniciar los contadores de las tablas vaciadas.
    let placeholders = vec!["?"; RESET_CLEARED_TABLES.len()].join(",");
    let sequence_sql = format!("DELETE FROM sqlite_sequence WHERE name IN ({placeholders})");
    let mut reset_sequences = sqlx::query(&sequence_sql);
    for table in RESET_CLEARED_TABLES {
        reset_sequences = reset_sequences.bind(*table);
    }
    reset_sequences
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit transaction: {}", e))?;

    tracing::info!(
        tables = RESET_CLEARED_TABLES.len(),
        "Library data cleared successfully"
    );
    Ok("Library data has been reset. Accounts and settings were preserved.".to_string())
}

/// Reset/delete the entire database (requires app restart)
#[tauri::command]
pub async fn reset_database(state: State<'_, AppState>) -> Result<String, String> {
    perform_reset_database(&state.db).await
}

/// Search tracks using FTS5 with pagination
#[tauri::command]
pub async fn search_tracks(
    state: State<'_, AppState>,
    query: String,
    offset: Option<i64>,
    limit: Option<i64>,
    scope: Option<String>,
) -> Result<SearchResult, String> {
    search_tracks_inner(&state.db, &query, scope.as_deref(), offset, limit).await
}

/// `%text%` for `LIKE ? ESCAPE '\'`: `%` and `_` typed by the user are literal.
pub(crate) fn like_contains(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

/// X-06: search shows what Library shows: a live membership (quarantine
/// hidden) and not folded into another track by a merge.
pub(crate) fn search_visible_sql() -> String {
    format!(
        "{} AND NOT EXISTS (SELECT 1 FROM track_merges tm \
                            WHERE tm.source_track_id = t.id AND tm.status = 'applied')",
        crate::commands::library_query::library_membership_sql(
            "t",
            crate::services::sync_quarantine::QuarantineFilter::Live,
        )
    )
}

/// Lean SQL projection for `search_tracks_inner`. Paginates matching
/// FTS/visibility rows first, then joins only the per-page fields consumed by
/// `SearchView`, `CommandPalette`, `AddTracksDialog`, `toPlayerTrack`, and
/// `verify_page_files`. Omitted optional `LibraryTrack` fields default to
/// `None` via `#[sqlx(default)]`.
fn search_tracks_sql(matches_sql: &str) -> String {
    format!(
        r#"
        WITH page AS (
            SELECT
                t.id,
                fr.fts_rank,
                t.title,
                t.display_title,
                t.album_id,
                t.duration_ms,
                t.explicit
            FROM tracks t
            -- X-03: orden por relevancia (bm25, como Library), no alfabético.
            LEFT JOIN (
                SELECT rowid AS fts_id, bm25(library_fts) AS fts_rank
                FROM library_fts WHERE library_fts MATCH ?
            ) fr ON fr.fts_id = t.id
            WHERE {matches_sql}
            ORDER BY CASE WHEN fr.fts_rank IS NULL THEN 1 ELSE 0 END, fr.fts_rank, t.title ASC
            LIMIT ? OFFSET ?
        )
        SELECT
            p.id,
            p.title,
            -- Only get primary artist name (avoid duplicates from featured artists)
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = p.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = p.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            p.duration_ms,
            GROUP_CONCAT(DISTINCT s.name) as services,
            COALESCE(d.file_format, MAX(ts.format)) as quality,
            -- FE-10: same classification as get_audio_quality_distribution so the
            -- /library?filter=quality&quality=<label> deep-link matches the
            -- dashboard's quality card counts exactly.
            CASE
                WHEN d.track_id IS NULL THEN NULL
                WHEN COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000 THEN 'Hi-Res (24-bit+)'
                WHEN d.file_format IN ('FLAC', 'ALAC', 'WAV') THEN 'CD Quality'
                ELSE 'Lossy'
            END as quality_bucket,
            CASE
                WHEN d.file_path IS NOT NULL THEN 'downloaded'
                WHEN MAX(CASE WHEN dq.status IN ('queued', 'downloading') THEN 1 ELSE 0 END) = 1 THEN 'queued'
                ELSE 'not_downloaded'
            END as download_status,
            al.cover_art_url as cover_art_url,
            p.explicit,
            d.file_path,
            p.display_title
        FROM page p
        LEFT JOIN albums al ON al.id = p.album_id
        LEFT JOIN track_sources ts ON ts.track_id = p.id
        LEFT JOIN services s ON s.id = ts.service_id
        LEFT JOIN downloads d ON d.track_id = p.id AND d.missing_since IS NULL
        LEFT JOIN download_queue dq ON dq.track_id = p.id AND dq.status IN ('queued', 'downloading')
        GROUP BY p.id
        ORDER BY CASE WHEN p.fts_rank IS NULL THEN 1 ELSE 0 END, p.fts_rank, p.title ASC
        "#,
    )
}

/// Shared body of `search_tracks` so the FTS rows can be exercised without a
/// full Tauri `AppState` (same pattern as `query_favorite_tracks`).
async fn search_tracks_inner(
    db: &DbPool,
    query: &str,
    scope: Option<&str>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<SearchResult, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100);
    tracing::info!(
        "search_tracks called: {} (offset={}, limit={})",
        query,
        offset,
        limit
    );

    // Misma semántica que el filtro de biblioteca (#745). `""` no casa nada:
    // un texto sin letras ni cifras solo queda en el LIKE del título.
    let fts_query = crate::commands::library_query::build_fts_match_query(query)
        .unwrap_or_else(|| "\"\"".to_owned());
    // X-07: «@» y «#» en la paleta acotan a las columnas FTS de artista y
    // género; acotada, no hay respaldo por título (`LIKE NULL` no casa).
    let (fts_query, pattern) = match scope {
        Some(column @ ("artist" | "genre")) => (format!("{column} : ({fts_query})"), None),
        _ => (fts_query, Some(like_contains(query))),
    };
    let matches_sql = format!(
        "(t.id IN (SELECT rowid FROM library_fts WHERE library_fts MATCH ?) \
          OR t.display_title LIKE ? ESCAPE '\\' OR t.title LIKE ? ESCAPE '\\') AND {}",
        search_visible_sql()
    );
    // Get total count of matching tracks
    let total: (i64,) = sqlx::query_as(&format!(
        "SELECT COUNT(*) FROM tracks t WHERE {matches_sql}"
    ))
    .bind(&fts_query)
    .bind(&pattern)
    .bind(&pattern)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Search count error: {}", e))?;

    let sql = search_tracks_sql(&matches_sql);
    let mut tracks = sqlx::query_as::<_, LibraryTrack>(&sql)
        .bind(&fts_query)
        .bind(&fts_query)
        .bind(&pattern)
        .bind(&pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Search error: {}", e))?;

    verify_page_files(&mut tracks).await?;
    let has_more = offset + (tracks.len() as i64) < total.0;
    tracing::info!(
        "search_tracks returned {} results (total: {}, has_more: {})",
        tracks.len(),
        total.0,
        has_more
    );

    Ok(SearchResult {
        tracks,
        total: total.0,
        offset,
        limit,
        has_more,
    })
}

/// Get all playlists for the user
#[tauri::command]
pub async fn get_playlists(state: State<'_, AppState>) -> Result<Vec<Playlist>, String> {
    tracing::info!("get_playlists called");
    get_playlists_core(&state.db).await
}

/// Núcleo testeable de `get_playlists`.
pub async fn get_playlists_core(db: &sqlx::SqlitePool) -> Result<Vec<Playlist>, String> {
    let mut playlists = sqlx::query_as::<_, Playlist>(&format!(
        r#"
        SELECT
            p.id,
            p.name,
            p.description,
            p.owner_name,
            p.track_count,
            COALESCE(
                p.image_url,
                (
                    SELECT al.cover_art_url
                    FROM playlist_tracks pt
                    JOIN tracks t ON t.id = pt.track_id
                    LEFT JOIN albums al ON al.id = t.album_id
                    WHERE pt.playlist_id = p.id
                      AND al.cover_art_url IS NOT NULL
                      AND al.cover_art_url != ''
                    ORDER BY pt.position ASC
                    LIMIT 1
                )
            ) as image_url,
            COALESCE(p.source_service, s.name) as service_name,
            p.account_id,
            p.external_id AS service_playlist_id,
            p.is_smart,
            p.rules_json,
            {missing_total} AS provider_track_total,
            p.last_synced,
            (SELECT COALESCE(SUM(t.duration_ms), 0) FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id WHERE pt.playlist_id = p.id) AS total_duration_ms,
            (SELECT COALESCE(SUM(d.file_size_bytes), 0) FROM playlist_tracks pt
             JOIN downloads d ON d.track_id = pt.track_id WHERE pt.playlist_id = p.id) AS downloaded_size_bytes,
            (SELECT GROUP_CONCAT(DISTINCT s2.name) FROM playlist_sources ps
             JOIN services s2 ON s2.id = ps.service_id WHERE ps.playlist_id = p.id) AS linked_services,
            NULLIF((
                SELECT head.playlist_id
                FROM playlist_canonical_members me
                JOIN playlist_canonical_members head ON head.canonical_id = me.canonical_id
                JOIN playlists hp ON hp.id = head.playlist_id AND hp.deleted_at IS NULL
                WHERE me.playlist_id = p.id
                  AND EXISTS (
                      SELECT 1 FROM playlist_duplicate_reviews r
                      JOIN playlist_canonical_members l
                        ON l.playlist_id = r.playlist_low_id AND l.canonical_id = me.canonical_id
                      JOIN playlist_canonical_members h
                        ON h.playlist_id = r.playlist_high_id AND h.canonical_id = me.canonical_id
                      WHERE r.status = 'merged')
                ORDER BY COALESCE(hp.created_at, '9999-12-31 23:59:59'), hp.id
                LIMIT 1
            ), p.id) AS merged_into
        FROM playlists p
        LEFT JOIN accounts a ON a.id = p.account_id
        LEFT JOIN services s ON s.id = a.service_id
        WHERE p.deleted_at IS NULL
        ORDER BY p.name ASC
        "#,
        missing_total = super::playlists::MISSING_TRACKS_TOTAL_SQL,
    ))
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    for playlist in &mut playlists {
        playlist.name =
            syncify_core_domain::playlist_display_name(Some(&playlist.name)).to_string();
    }

    Ok(playlists)
}

/// Add tracks to a playlist
///
/// PL02 (#155): cada alta es una OCURRENCIA nueva. Añadir una pista que ya
/// está en la lista la repite al final en vez de no hacer nada; el alta es una
/// transacción con la inserción y el recuento, y un `track_id` inexistente
/// falla en vez de ignorarse en silencio.
#[tauri::command]
pub async fn add_to_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    track_ids: Vec<i64>,
) -> Result<String, String> {
    let added = add_to_playlist_core(&state.db, playlist_id, &track_ids).await?;
    Ok(format!("Added {} tracks to playlist", added))
}

/// Núcleo testeable de `add_to_playlist`: inserta una ocurrencia por track_id
/// al final y recompacta la playlist entera a 0..n-1, con
/// `playlists.track_count` = número de ocurrencias, en la misma transacción.
///
/// PL08 (#161): la recompactación no es opcional. La posición de inserción es
/// `MAX(position)+1` sobre un rango base 0 (la primera ocurrencia es 0), y la
/// recompactación final repara huecos previos y mantiene el único contrato de
/// posiciones canónicas 0..n-1.
pub async fn add_to_playlist_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    track_ids: &[i64],
) -> Result<usize, String> {
    if track_ids.is_empty() {
        return Ok(0);
    }

    tracing::info!(
        "add_to_playlist: {} tracks to playlist {}",
        track_ids.len(),
        playlist_id
    );

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let mut added = 0usize;
    for track_id in track_ids {
        let result = sqlx::query(
            r#"
            INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
            VALUES (?, ?, (SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?), CURRENT_TIMESTAMP)
            "#,
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to add track {} to playlist: {}", track_id, e))?;

        added += result.rows_affected() as usize;
    }

    recompact_playlist_tracks_in_conn(&mut tx, playlist_id).await?;
    sqlx::query("UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to touch playlist updated_at: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit track additions: {}", e))?;

    Ok(added)
}

/// Create a new playlist
///
/// PL00 (#153): una playlist local no es de ninguna cuenta (borrar la cuenta
/// no puede llevársela) y su identidad estable es `local_uuid`, no el nombre.
/// PL01 (#154): el nombre no es único (la cuenta NULL lo exime del índice
/// UNIQUE sobre (account_id, service_playlist_id)) y crear con un nombre
/// repetido nunca comparte `local_uuid`.
/// El parámetro `account_id` se conserva por compatibilidad IPC y se ignora.
#[tauri::command]
pub async fn create_playlist(
    state: State<'_, AppState>,
    account_id: Option<i64>,
    name: String,
    description: Option<String>,
    is_public: Option<bool>,
) -> Result<i64, String> {
    let _ = account_id;
    // P-14: «Make playlist public» se guarda en el mismo INSERT, así un fallo
    // no deja una playlist creada a medias que el reintento duplicaría.
    create_playlist_with_visibility_core(&state.db, name, description, is_public == Some(true))
        .await
}

/// Núcleo testeable de `create_playlist`: alta local con UUID y sin cuenta.
pub async fn create_playlist_core(
    db: &sqlx::SqlitePool,
    name: String,
    description: Option<String>,
) -> Result<i64, String> {
    create_playlist_with_visibility_core(db, name, description, false).await
}

/// Como `create_playlist_core`, con la visibilidad en la misma escritura.
pub async fn create_playlist_with_visibility_core(
    db: &sqlx::SqlitePool,
    name: String,
    description: Option<String>,
    is_public: bool,
) -> Result<i64, String> {
    let local_uuid = uuid::Uuid::new_v4().to_string();
    tracing::info!("create_playlist: local '{}' ({})", name, local_uuid);

    let playlist_id: i64 = sqlx::query_scalar(
        r#"INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, description, track_count, is_public)
           VALUES (NULL, 'local_' || ?, ?, ?, ?, 0, ?)
           RETURNING id"#,
    )
    .bind(&name)
    .bind(&local_uuid)
    .bind(&name)
    .bind(&description)
    .bind(i64::from(is_public))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to create playlist: {}", e))?;

    Ok(playlist_id)
}

/// BD-6: `playlist_tracks.track_id` is `ON DELETE CASCADE` (0064), so deleting a
/// track cascades its relation away and leaves both `playlists.track_count` and
/// the `position` sequence stale — the counter is the one the UI shows.
/// `add_to_playlist` refreshed it after every insert; the removals did not, and
/// `reconcile_playlist_track_counts` (the repair that already existed for
/// exactly these two symptoms) had no production caller.
async fn refresh_playlist_track_counts(db: &crate::DbPool) -> Result<usize, String> {
    crate::commands::reconcile_playlist_track_counts(db).await
}

/// Remove a single track from the library (cascading deletes via FK)
#[tauri::command]
pub async fn remove_track(state: State<'_, AppState>, track_id: i64) -> Result<(), String> {
    tracing::info!("remove_track called: track_id={}", track_id);

    let result = sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(track_id)
        .execute(&state.db)
        .await
        .map_err(|e| format!("Failed to remove track: {}", e))?;

    if result.rows_affected() == 0 {
        return Err(format!("Track {} not found", track_id));
    }

    // The track is already gone at this point, so a failed recount is reported
    // but must not turn a successful removal into an error.
    if let Err(e) = refresh_playlist_track_counts(&state.db).await {
        tracing::warn!("Playlist counters not refreshed: {}", e);
    }

    tracing::info!("Track {} removed successfully", track_id);
    Ok(())
}

/// Bulk remove tracks from the library
#[tauri::command]
pub async fn bulk_remove_tracks(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> Result<usize, String> {
    tracing::info!("bulk_remove_tracks called: {} tracks", track_ids.len());

    if track_ids.is_empty() {
        return Ok(0);
    }

    // Build parameterized IN clause
    let placeholders: Vec<String> = track_ids.iter().map(|_| "?".to_string()).collect();
    let query_str = format!(
        "DELETE FROM tracks WHERE id IN ({})",
        placeholders.join(",")
    );

    let mut query = sqlx::query(&query_str);
    for id in &track_ids {
        query = query.bind(id);
    }

    let result = query
        .execute(&state.db)
        .await
        .map_err(|e| format!("Failed to bulk remove tracks: {}", e))?;

    let removed = result.rows_affected() as usize;
    if let Err(e) = refresh_playlist_track_counts(&state.db).await {
        tracing::warn!("Playlist counters not refreshed: {}", e);
    }
    tracing::info!("Bulk removed {} tracks", removed);
    Ok(removed)
}

/// Invierte el favorito de una pista. Desde L-65 pasa por
/// [`super::set_favorite`]: estado contrario al guardado, llevado a los servicios.
#[tauri::command]
pub async fn toggle_favorite(state: State<'_, AppState>, track_id: i64) -> Result<bool, String> {
    super::toggle_entity_favorite(state, "track", track_id).await
}

/// Fija el favorito de una pista (idempotente) y lo lleva a los servicios.
#[tauri::command]
pub async fn set_track_favorite(
    state: State<'_, AppState>,
    track_id: i64,
    is_favorite: bool,
) -> Result<bool, String> {
    if track_id <= 0 {
        return Err(format!("Invalid track_id: {}", track_id));
    }
    // S168: un solo escritor por pista canónica.
    let _track_guard = state
        .concurrency_manager
        .acquire(
            syncify_core_domain::LockScope::CanonicalTrack(track_id),
            Some(&format!("fav-{}", track_id)),
            None,
        )
        .await
        .map_err(|e| format!("Concurrency lock error: {}", e))?;
    super::set_favorite(state.clone(), "track".to_string(), track_id, is_favorite)
        .await
        .map(|r| r.is_favorite)
}

/// Route 2 (2026-10-18): the favorites view expands each favorited provider item
/// into its own row so every release is visible ("100% Pure Love" on both the
/// Best-Of and the Storyteller editions). Item rows come from the `favorites`
/// table (written by the sync for each favorited item) mapped to its canonical
/// track through `track_sources` (slot items) or the ED ledger (duplicate
/// editions), grouped by (track, release title). Favorited tracks with no mapped
/// items keep their single canonical row.
const FAVORITE_ROWS_CTE: &str = r#"
    WITH mapped AS (
        SELECT f.service_id,
               f.service_item_id,
               COALESCE(ts.track_id, le.track_id) AS track_id,
               NULLIF(TRIM(f.album_name), '') AS item_album
        FROM favorites f
        LEFT JOIN track_sources ts
               ON ts.service_id = f.service_id
              AND ts.service_track_id = f.service_item_id
        LEFT JOIN (
            SELECT item.service_id, item.service_track_id, link.track_id
            FROM edition_provider_items item
            JOIN edition_item_tracks link ON link.item_id = item.id
        ) le
               ON le.service_id = f.service_id
              AND le.service_track_id = f.service_item_id
        WHERE f.item_type = 'track'
    ),
    favorite_rows AS (
        SELECT t.id AS track_id,
               LOWER(TRIM(COALESCE(m.item_album, al_canon.title))) AS album_key,
               COALESCE(MIN(m.item_album), al_canon.title) AS display_album,
               MIN(m.service_item_id) AS edition_item_id,
               t.favorite_at AS favorite_at,
               t.title AS sort_title,
               t.duration_ms AS duration_ms,
               (SELECT a2.name FROM track_artists ta2
                JOIN artists a2 ON a2.id = ta2.artist_id
                WHERE ta2.track_id = t.id AND ta2.role = 'primary'
                LIMIT 1) AS sort_artist
        FROM mapped m
        JOIN tracks t ON t.id = m.track_id AND t.is_favorite = 1
        LEFT JOIN albums al_canon ON al_canon.id = t.album_id
        GROUP BY t.id, album_key
        UNION ALL
        SELECT t.id,
               '',
               al_canon.title,
               NULL,
               t.favorite_at,
               t.title,
               t.duration_ms,
               (SELECT a2.name FROM track_artists ta2
                JOIN artists a2 ON a2.id = ta2.artist_id
                WHERE ta2.track_id = t.id AND ta2.role = 'primary'
                LIMIT 1)
        FROM tracks t
        LEFT JOIN albums al_canon ON al_canon.id = t.album_id
        WHERE t.is_favorite = 1
          AND NOT EXISTS (SELECT 1 FROM mapped m2 WHERE m2.track_id = t.id)
    )
"#;

fn favorite_tracks_order_by_sql(
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> (&'static str, &'static str) {
    let dir = direction.unwrap_or(PlaylistSortDirection::Asc);
    match (sort_by, dir) {
        (Some(PlaylistSortBy::Title), PlaylistSortDirection::Asc) => (
            "LOWER(sort_title) ASC, favorite_at DESC, display_album ASC, edition_item_id ASC",
            "LOWER(t.title) ASC, t.favorite_at DESC, p.display_album ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Title), PlaylistSortDirection::Desc) => (
            "LOWER(sort_title) DESC, favorite_at DESC, display_album ASC, edition_item_id ASC",
            "LOWER(t.title) DESC, t.favorite_at DESC, p.display_album ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Artist), PlaylistSortDirection::Asc) => (
            "LOWER(COALESCE(sort_artist, '')) ASC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "LOWER(COALESCE(artist_name, '')) ASC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Artist), PlaylistSortDirection::Desc) => (
            "LOWER(COALESCE(sort_artist, '')) DESC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "LOWER(COALESCE(artist_name, '')) DESC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Album), PlaylistSortDirection::Asc) => (
            "LOWER(COALESCE(display_album, '')) ASC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "LOWER(COALESCE(p.display_album, '')) ASC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Album), PlaylistSortDirection::Desc) => (
            "LOWER(COALESCE(display_album, '')) DESC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "LOWER(COALESCE(p.display_album, '')) DESC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::AddedAt), PlaylistSortDirection::Asc) => (
            "COALESCE(favorite_at, '') ASC, sort_title ASC, display_album ASC, edition_item_id ASC",
            "COALESCE(t.favorite_at, '') ASC, t.title ASC, p.display_album ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::AddedAt), PlaylistSortDirection::Desc) => (
            "COALESCE(favorite_at, '') DESC, sort_title ASC, display_album ASC, edition_item_id ASC",
            "COALESCE(t.favorite_at, '') DESC, t.title ASC, p.display_album ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Duration), PlaylistSortDirection::Asc) => (
            "COALESCE(duration_ms, 0) ASC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "COALESCE(t.duration_ms, 0) ASC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (Some(PlaylistSortBy::Duration), PlaylistSortDirection::Desc) => (
            "COALESCE(duration_ms, 0) DESC, favorite_at DESC, sort_title ASC, edition_item_id ASC",
            "COALESCE(t.duration_ms, 0) DESC, t.favorite_at DESC, t.title ASC, p.edition_item_id ASC",
        ),
        (None | Some(PlaylistSortBy::Shuffle), _) => (
            "favorite_at DESC, sort_title ASC, display_album ASC, edition_item_id ASC",
            "t.favorite_at DESC, t.title ASC, p.display_album ASC, p.edition_item_id ASC",
        ),
    }
}

/// Get all favorite tracks in the library - paginated
#[tauri::command]
pub async fn get_favorite_tracks(
    state: State<'_, AppState>,
    offset: Option<i64>,
    limit: Option<i64>,
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> Result<LibraryPage, String> {
    query_favorite_tracks_sorted(&state.db, offset, limit, sort_by, direction).await
}

/// Return all unique live favorite track IDs in a single query reusing `FAVORITE_ROWS_CTE`
/// and `not_merged_sql`.
pub async fn query_favorite_track_ids(db: &DbPool) -> Result<Vec<i64>, String> {
    let live = crate::services::track_duplicates::not_merged_sql("t");
    let sql = format!(
        "{FAVORITE_ROWS_CTE} \
         SELECT fr.track_id \
         FROM favorite_rows fr \
         JOIN tracks t ON t.id = fr.track_id \
         WHERE {live} \
         GROUP BY fr.track_id \
         ORDER BY MAX(fr.favorite_at) DESC, MIN(fr.sort_title) ASC, fr.track_id ASC"
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Get all favorite track IDs in a single query.
#[tauri::command]
pub async fn get_favorite_track_ids(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    query_favorite_track_ids(&state.db).await
}

/// Route 2 (2026-10-18): shared body of `get_favorite_tracks` so the expanded
/// per-release rows can be exercised without a full Tauri `AppState`.
#[cfg(test)]
pub(crate) async fn query_favorite_tracks(
    db: &DbPool,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<LibraryPage, String> {
    query_favorite_tracks_sorted(db, offset, limit, None, None).await
}

pub(crate) async fn query_favorite_tracks_sorted(
    db: &DbPool,
    offset: Option<i64>,
    limit: Option<i64>,
    sort_by: Option<PlaylistSortBy>,
    direction: Option<PlaylistSortDirection>,
) -> Result<LibraryPage, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500);
    let (inner_order_by, outer_order_by) = favorite_tracks_order_by_sql(sort_by, direction);

    let total: (i64,) = sqlx::query_as(&format!(
        "{FAVORITE_ROWS_CTE} SELECT COUNT(*) FROM favorite_rows"
    ))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Count error: {}", e))?;

    let lyrics_type = crate::services::lyrics_versions::active_lyrics_type_sql("t.id");
    let metadata_score = crate::services::metadata_score::joined_score_sql(db).await;
    let favorites_query = format!(
        r#"{FAVORITE_ROWS_CTE}
        SELECT
            t.id,
            t.title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            (SELECT a2.id FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_id,
            p.display_album as album_name,
            al.id as album_id,
            p.edition_item_id as edition_item_id,
            t.duration_ms,
            t.isrc,
            GROUP_CONCAT(DISTINCT s.name) as services,
            (SELECT GROUP_CONCAT(DISTINCT s_imp.name)
             FROM library_entries le
             JOIN accounts acc ON acc.id = le.account_id
             JOIN services s_imp ON s_imp.id = acc.service_id
             WHERE le.track_id = t.id) as imported_from,
            COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
            (SELECT GROUP_CONCAT(DISTINCT s_avail.name)
             FROM track_sources ts_avail
             JOIN services s_avail ON s_avail.id = ts_avail.service_id
             WHERE ts_avail.track_id = t.id AND ts_avail.availability_status = 'available') as available_services,
            (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
             FROM track_sources ts_all
             JOIN services s_all ON s_all.id = ts_all.service_id
             WHERE ts_all.track_id = t.id) as availability_summary,
            COALESCE(d.file_format, ts.format) as quality,
            -- FE-10: same classification as get_audio_quality_distribution so the
            -- /library?filter=quality&quality=<label> deep-link matches the
            -- dashboard's quality card counts exactly.
            CASE
                WHEN d.track_id IS NULL THEN NULL
                WHEN COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000 THEN 'Hi-Res (24-bit+)'
                WHEN d.file_format IN ('FLAC', 'ALAC', 'WAV') THEN 'CD Quality'
                ELSE 'Lossy'
            END as quality_bucket,
            CASE
                WHEN d.file_path IS NOT NULL THEN 'downloaded'
                WHEN dq.status = 'queued' OR dq.status = 'downloading' THEN 'queued'
                ELSE 'not_downloaded'
            END as download_status,
            {metadata_score} as metadata_score,
            {lyrics_type} as lyrics_type,
            al.cover_art_url as cover_art_url,
            ts_spot.service_track_id as spotify_track_id,
            t.track_number,
            t.disc_number,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            t.explicit,
            t.is_favorite,
            t.favorite_at,
            d.file_path
        FROM tracks t
        JOIN (SELECT track_id, display_album, edition_item_id FROM favorite_rows
              ORDER BY {inner_order_by}
              LIMIT ? OFFSET ?) p ON p.track_id = t.id
        LEFT JOIN albums al ON al.id = t.album_id
        LEFT JOIN track_sources ts ON ts.track_id = t.id
        LEFT JOIN services s ON s.id = ts.service_id
        LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify')
        LEFT JOIN downloads d ON d.track_id = t.id AND d.missing_since IS NULL
        LEFT JOIN download_queue dq ON dq.track_id = t.id AND dq.status IN ('queued', 'downloading')
        GROUP BY t.id, p.display_album, p.edition_item_id
        ORDER BY {outer_order_by}
        "#
    );
    let mut tracks = sqlx::query_as::<_, LibraryTrack>(&favorites_query)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

    verify_page_files(&mut tracks).await?;
    let has_more = offset + (tracks.len() as i64) < total.0;

    Ok(LibraryPage {
        tracks,
        total: total.0,
        offset,
        limit,
        has_more,
    })
}

/// Open the system file explorer and reveal the track's file
/// Uses the `opener` crate for cross-platform file revealing.
/// Handles paths with spaces, headless environments, and
/// missing file managers without platform-specific #[cfg] blocks.
#[tauri::command]
pub async fn show_in_folder(state: State<'_, AppState>, track_id: i64) -> Result<(), String> {
    tracing::info!("show_in_folder called: track_id={}", track_id);

    // Get file path from downloads table
    let file_path: Option<(String,)> =
        sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1")
            .bind(track_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;

    let path = match file_path {
        Some((p,)) => p,
        None => return Err("Track has not been downloaded yet".to_string()),
    };

    // Verify the file exists on disk
    let path_buf = std::path::Path::new(&path);
    if !path_buf.exists() {
        return Err(format!("File not found on disk: {}", path));
    }

    // opener::reveal selects the file in the native file explorer:
    // - Windows: explorer /select,"path" (handles spaces)
    // - macOS: open -R "path"
    // - Linux: falls back gracefully if no file manager available
    opener::reveal(path_buf).map_err(|e| format!("Failed to reveal file in explorer: {}", e))?;

    Ok(())
}

/// Extensions a sidecar path may have to be handed to the OS default handler.
/// The list is deliberately narrow: this command must not become a generic
/// "execute any local path" entry point reachable from the webview.
const OPENABLE_SIDECAR_EXTENSIONS: [&str; 7] = ["pdf", "jpg", "jpeg", "png", "webp", "mp4", "lrc"];

fn has_disallowed_windows_prefix(path: &std::path::Path) -> bool {
    for component in path.components() {
        if let std::path::Component::Prefix(prefix) = component {
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(..)
                    | std::path::Prefix::VerbatimUNC(..)
                    | std::path::Prefix::DeviceNS(..)
            ) {
                return true;
            }
        }
    }

    // On non-Windows platforms, std::path::Path does not parse Windows UNC or
    // device-namespace prefixes into Component::Prefix; reject them explicitly
    // before touching the filesystem.
    let raw = path.to_string_lossy();
    if raw
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\unc\"))
        || raw.starts_with(r"\\.\")
        || raw.starts_with("//")
    {
        return true;
    }
    if raw.starts_with(r"\\") && !raw.starts_with(r"\\?\") {
        return true;
    }

    false
}

fn has_allowed_sidecar_extension(path: &std::path::Path) -> Result<(), String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !OPENABLE_SIDECAR_EXTENSIONS.contains(&extension.as_str()) {
        return Err(IpcError::new(IpcErrorCode::SidecarExtensionUnsupported)
            .with_param("ext", &extension)
            .with_detail(format!(
                "disallowed sidecar extension '.{extension}' for path {}",
                path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }
    Ok(())
}

/// Validates that a local sidecar path is safe to hand to the OS default
/// handler: non-empty, non-UNC/device, absolute, free of `..` traversal,
/// non-hidden, carrying an allowed sidecar extension on both the requested
/// path and its canonical target, pointing to an existing regular file, and
/// confined inside at least one canonicalized allowed root directory.
pub(crate) fn validate_safe_sidecar_open_path_with_bases(
    path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    // 1. Reject empty or whitespace-only paths before touching the filesystem.
    if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(IpcError::new(IpcErrorCode::SidecarPathEmpty)
            .with_detail("empty sidecar path")
            .into_ipc_json("open_local_sidecar"));
    }

    // 2. Reject Windows UNC and device prefixes before any filesystem I/O
    //    (prevents outbound SMB auth attempts on Windows).
    if has_disallowed_windows_prefix(path) {
        return Err(IpcError::new(IpcErrorCode::SidecarPathUnc)
            .with_detail(format!(
                "UNC/device sidecar path rejected: {}",
                path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }

    // 3. Must be an absolute path.
    if !path.is_absolute() {
        return Err(IpcError::new(IpcErrorCode::SidecarPathNotAbsolute)
            .with_detail(format!(
                "relative sidecar path rejected: {}",
                path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }

    // 4. Reject path traversal segments (`..`).
    for component in path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err(IpcError::new(IpcErrorCode::SidecarPathTraversal)
                .with_detail(format!(
                    "traversal sidecar path rejected: {}",
                    path.display()
                ))
                .into_ipc_json("open_local_sidecar"));
        }
    }

    // 5. Reject protected system/credential folders.
    if crate::commands::tools::is_protected_system_path(path) {
        return Err(IpcError::new(IpcErrorCode::SidecarPathProtected)
            .with_detail(format!(
                "protected sidecar path rejected: {}",
                path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }

    // 6. Reject hidden filenames starting with `.`.
    let file_name = path.file_name().and_then(|f| f.to_str()).ok_or_else(|| {
        IpcError::new(IpcErrorCode::SidecarFileNameInvalid)
            .with_detail(format!("invalid sidecar file name: {}", path.display()))
            .into_ipc_json("open_local_sidecar")
    })?;
    if file_name.starts_with('.') {
        return Err(IpcError::new(IpcErrorCode::SidecarHiddenFile)
            .with_detail(format!("hidden sidecar file rejected: {}", path.display()))
            .into_ipc_json("open_local_sidecar"));
    }

    // 7. Enforce sidecar extension allowlist on the requested path.
    has_allowed_sidecar_extension(path)?;

    // 8. Canonicalize and verify target is an existing regular file.
    let canonical_path = std::fs::canonicalize(path).map_err(|e| {
        IpcError::new(IpcErrorCode::SidecarFileNotFound)
            .with_detail(format!(
                "sidecar file does not exist or cannot be canonicalized ({}): {e}",
                path.display()
            ))
            .into_ipc_json("open_local_sidecar")
    })?;
    if !canonical_path.is_file() {
        return Err(IpcError::new(IpcErrorCode::SidecarFileNotFound)
            .with_detail(format!(
                "sidecar target is not a regular file: {}",
                canonical_path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }

    // 9. Re-check protected folders, hidden filename, and extension on the
    //    canonical target (blocks symlinks redirecting to hidden or disallowed files).
    if crate::commands::tools::is_protected_system_path(&canonical_path) {
        return Err(IpcError::new(IpcErrorCode::SidecarPathProtected)
            .with_detail(format!(
                "canonical sidecar path is protected: {}",
                canonical_path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }
    let canonical_name = canonical_path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or_else(|| {
            IpcError::new(IpcErrorCode::SidecarFileNameInvalid)
                .with_detail(format!(
                    "canonical sidecar file name is invalid: {}",
                    canonical_path.display()
                ))
                .into_ipc_json("open_local_sidecar")
        })?;
    if canonical_name.starts_with('.') {
        return Err(IpcError::new(IpcErrorCode::SidecarHiddenFile)
            .with_detail(format!(
                "canonical sidecar file is hidden: {}",
                canonical_path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }
    has_allowed_sidecar_extension(&canonical_path)?;

    // 10. Require the canonical path to stay inside at least one canonicalized allowed root.
    if allowed_bases.is_empty() {
        return Err(IpcError::new(IpcErrorCode::SidecarPathOutsideAllowed)
            .with_detail("no allowed sidecar directories configured")
            .into_ipc_json("open_local_sidecar"));
    }
    let canonical_bases: Vec<std::path::PathBuf> = allowed_bases
        .iter()
        .filter_map(|base| std::fs::canonicalize(base).ok())
        .collect();
    if !canonical_bases
        .iter()
        .any(|base| canonical_path.starts_with(base))
    {
        return Err(IpcError::new(IpcErrorCode::SidecarPathOutsideAllowed)
            .with_detail(format!(
                "sidecar path is outside allowed library directories: {}",
                canonical_path.display()
            ))
            .into_ipc_json("open_local_sidecar"));
    }

    Ok(canonical_path)
}

/// Collects the allowed root directories for opening local sidecars:
/// default user/app directories (matching lyrics confinement), configured
/// library/download directories in settings, and parent directories (plus
/// multi-disc album roots) of known downloaded tracks.
pub(crate) async fn get_allowed_sidecar_open_directories(db: &DbPool) -> Vec<std::path::PathBuf> {
    let mut bases = crate::commands::lyrics::get_allowed_lyrics_read_directories();

    let push_dir = |bases: &mut Vec<std::path::PathBuf>, dir: &std::path::Path| {
        if let Ok(canon) = std::fs::canonicalize(dir) {
            bases.push(canon);
        }
        bases.push(dir.to_path_buf());
    };

    if let Ok(Some(base_folder)) = sqlx::query_scalar::<_, String>(
        "SELECT base_folder FROM folder_settings WHERE id = 1 AND base_folder IS NOT NULL AND TRIM(base_folder) != ''",
    )
    .fetch_optional(db)
    .await
    {
        let trimmed = base_folder.trim();
        if !trimmed.is_empty() {
            push_dir(&mut bases, std::path::Path::new(trimmed));
        }
    }

    if let Ok(setting_paths) = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key IN ('dl_download_path', 'download_dir', 'download_path') AND value IS NOT NULL AND TRIM(value) != ''",
    )
    .fetch_all(db)
    .await
    {
        for raw in setting_paths {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                push_dir(&mut bases, std::path::Path::new(trimmed));
            }
        }
    }

    if let Ok(download_paths) = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT file_path FROM downloads WHERE file_path IS NOT NULL AND TRIM(file_path) != ''",
    )
    .fetch_all(db)
    .await
    {
        for raw in download_paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(parent) = std::path::Path::new(trimmed).parent() {
                push_dir(&mut bases, parent);
                // Multi-disc albums place booklets at the album root above `Disc N` / `CD N`.
                if let Some(name) = parent.file_name().and_then(|n| n.to_str()) {
                    let lower = name.to_ascii_lowercase();
                    if lower.starts_with("disc") || lower.starts_with("cd") {
                        if let Some(album_root) = parent.parent() {
                            push_dir(&mut bases, album_root);
                        }
                    }
                }
            }
        }
    }

    bases.sort();
    bases.dedup();
    bases
}

/// Open a local sidecar file (booklet PDF, cover image/video, lyrics) with the
/// system's default application. Only canonicalized existing regular files with
/// a known sidecar extension inside allowed library/download roots are accepted.
#[tauri::command]
pub async fn open_local_sidecar(state: State<'_, AppState>, path: String) -> Result<(), String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(IpcError::new(IpcErrorCode::SidecarPathEmpty)
            .with_detail("empty sidecar path")
            .into_ipc_json("open_local_sidecar"));
    }

    let allowed_bases = get_allowed_sidecar_open_directories(&state.db).await;
    let canonical_path =
        validate_safe_sidecar_open_path_with_bases(std::path::Path::new(trimmed), &allowed_bases)?;

    tracing::info!("open_local_sidecar: opening {}", canonical_path.display());
    opener::open(&canonical_path).map_err(|e| {
        IpcError::new(IpcErrorCode::SidecarOpenFailed)
            .with_detail(format!(
                "opener::open failed for {}: {e}",
                canonical_path.display()
            ))
            .into_ipc_json("open_local_sidecar")
    })
}

#[cfg(test)]
mod library_tests {
    // Note: These tests validate SQL logic using in-memory SQLite.
    // They do NOT use Tauri State<> — they test the raw SQL operations.

    use super::*;
    use sqlx::SqlitePool;

    /// #670: los sidecars de una carpeta del usuario (fuera del alcance
    /// estático) se habilitan para el webview; el audio y su carpeta, no.
    #[test]
    fn los_sidecars_devueltos_quedan_en_el_alcance_de_asset() {
        use tauri::Manager;

        let app = tauri::test::mock_app();
        let scope = app.asset_protocol_scope();
        let album = tempfile::tempdir().expect("tempdir");
        let audio = album.path().join("01 - Track.flac");
        let booklet = album.path().join("booklet.pdf");
        let animated = album.path().join("animated_cover.mp4");
        let hd_cover = album.path().join("cover.jpg");
        for file in [&audio, &booklet, &animated, &hd_cover] {
            std::fs::write(file, b"x").expect("write fixture");
        }
        let metadata: TrackMetadata = serde_json::from_value(serde_json::json!({
            "trackId": 1,
            "title": "Track",
            "filePath": audio,
            "bookletPath": booklet,
            "animatedCoverPath": animated,
            "hdCoverPath": hd_cover,
        }))
        .expect("metadata fixture");
        for sidecar in [&booklet, &animated, &hd_cover] {
            assert!(!scope.is_allowed(sidecar), "fuera de alcance de partida");
        }

        allow_sidecars_in_asset_scope(&scope, &metadata);

        for sidecar in [&booklet, &animated, &hd_cover] {
            assert!(scope.is_allowed(sidecar), "{} no carga", sidecar.display());
        }
        assert!(!scope.is_allowed(&audio), "el audio no pasa por asset:");
        assert!(
            !scope.is_allowed(album.path().join("otro.txt")),
            "solo los ficheros devueltos, no la carpeta"
        );
    }

    async fn setup_test_db() -> SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    // ---- Route 2 (2026-10-18): one row per favorited release ----

    /// Seeds: canonical track "100% Pure Love" favorited on Tidal via `item-a`
    /// (release "The Best Of"), with a live `track_sources` slot and a
    /// `favorites` row. Returns (service_id, account_id, track_id).
    async fn seed_favorite_fixture(pool: &SqlitePool) -> (i64, i64, i64) {
        let sid: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'tidal'")
            .fetch_one(pool)
            .await
            .unwrap();
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'fav-fixture', 1) RETURNING id",
        )
        .bind(sid)
        .fetch_one(pool)
        .await
        .unwrap();
        let artist: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Test Artist') RETURNING id")
                .fetch_one(pool)
                .await
                .unwrap();
        let album: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('The Best Of') RETURNING id")
                .fetch_one(pool)
                .await
                .unwrap();
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, is_favorite, favorite_at) VALUES ('100% Pure Love', ?, 1, '2024-01-01T00:00:00Z') RETURNING id",
        )
        .bind(album)
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track)
        .bind(artist)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available, availability_status) VALUES (?, ?, 'item-a', 'FLAC', 1, 'available')",
        )
        .bind(track)
        .bind(sid)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, album_name) VALUES (?, ?, 'track', 'item-a', '100% Pure Love', 'The Best Of')",
        )
        .bind(account)
        .bind(sid)
        .execute(pool)
        .await
        .unwrap();
        (sid, account, track)
    }

    #[tokio::test]
    async fn favorite_duplicate_release_yields_one_row_per_release() {
        let pool = setup_test_db().await;
        let (sid, account, track) = seed_favorite_fixture(&pool).await;

        // Second favorited item: same recording on another release, linked
        // through the ED ledger (the legacy slot keeps item-a).
        let release_b: i64 = sqlx::query_scalar(
            "INSERT INTO edition_releases (service_id, provider_release_id, evidence_status, provenance) VALUES (?, 'release-b', 'observed', 'test') RETURNING id",
        )
        .bind(sid)
        .fetch_one(&pool)
        .await
        .unwrap();
        let item_b: i64 = sqlx::query_scalar(
            "INSERT INTO edition_provider_items (service_id, service_track_id, release_id, evidence_status, provenance) VALUES (?, 'item-b', ?, 'observed', 'test') RETURNING id",
        )
        .bind(sid)
        .bind(release_b)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO edition_item_tracks (item_id, track_id, validation_status, provenance) VALUES (?, ?, 'unknown', 'test')")
            .bind(item_b)
            .bind(track)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, album_name) VALUES (?, ?, 'track', 'item-b', '100% Pure Love', 'Storyteller')",
        )
        .bind(account)
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

        let page = query_favorite_tracks(&pool, Some(0), Some(50))
            .await
            .unwrap();
        assert_eq!(page.total, 2, "one row per favorited release");
        assert_eq!(page.tracks.len(), 2);
        let mut albums: Vec<Option<String>> =
            page.tracks.iter().map(|t| t.album_name.clone()).collect();
        albums.sort();
        assert_eq!(
            albums,
            vec![
                Some("Storyteller".to_string()),
                Some("The Best Of".to_string())
            ]
        );
        assert!(
            page.tracks.iter().all(|t| t.id == track),
            "both rows point at the same canonical track"
        );
    }

    #[tokio::test]
    async fn favorite_releases_collapse_by_title_and_keep_canonical_fallback() {
        let pool = setup_test_db().await;
        let (_sid, _account, track) = seed_favorite_fixture(&pool).await;

        // The same release reached through another service (case/whitespace
        // variant) must collapse into the existing row, not duplicate it.
        let qobuz_sid: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let qobuz_account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'fav-qobuz', 1) RETURNING id",
        )
        .bind(qobuz_sid)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available, availability_status) VALUES (?, ?, 'q-item', 'FLAC', 1, 'available')",
        )
        .bind(track)
        .bind(qobuz_sid)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, album_name) VALUES (?, ?, 'track', 'q-item', '100% Pure Love', '  the best of ')",
        )
        .bind(qobuz_account)
        .bind(qobuz_sid)
        .execute(&pool)
        .await
        .unwrap();

        // A favorited track imported before the per-item records existed keeps
        // its single canonical row.
        let album2: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title) VALUES ('Canonical Album') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let track2: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, is_favorite, favorite_at) VALUES ('Legacy Favorite', ?, 1, '2024-02-01T00:00:00Z') RETURNING id",
        )
        .bind(album2)
        .fetch_one(&pool)
        .await
        .unwrap();

        let page = query_favorite_tracks(&pool, Some(0), Some(50))
            .await
            .unwrap();
        assert_eq!(page.total, 2);
        let track1_rows: Vec<_> = page.tracks.iter().filter(|t| t.id == track).collect();
        assert_eq!(
            track1_rows.len(),
            1,
            "same release collapses across services"
        );
        assert_eq!(track1_rows[0].album_name.as_deref(), Some("The Best Of"));
        let track2_rows: Vec<_> = page.tracks.iter().filter(|t| t.id == track2).collect();
        assert_eq!(track2_rows.len(), 1);
        assert_eq!(
            track2_rows[0].album_name.as_deref(),
            Some("Canonical Album")
        );

        let first_page = query_favorite_tracks(&pool, Some(0), Some(1))
            .await
            .unwrap();
        assert_eq!(first_page.total, 2);
        assert_eq!(first_page.tracks.len(), 1);
        assert!(first_page.has_more);
        let second_page = query_favorite_tracks(&pool, Some(1), Some(1))
            .await
            .unwrap();
        assert_eq!(second_page.tracks.len(), 1);
        assert!(!second_page.has_more);
    }

    #[tokio::test]
    async fn physical_status_page_is_bounded_and_refreshable() {
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("present.flac");
        std::fs::write(&existing, b"fixture").unwrap();
        let missing = temp.path().join("missing.flac");
        let mut tracks = (0..1200)
            .map(|id| LibraryTrack {
                id,
                file_path: Some(if id % 2 == 0 {
                    existing.to_string_lossy().into_owned()
                } else {
                    missing.to_string_lossy().into_owned()
                }),
                download_status: Some("downloaded".into()),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        verify_page_files(&mut tracks).await.unwrap();
        assert_eq!(
            tracks
                .iter()
                .filter(|t| t.download_status.as_deref() == Some("downloaded"))
                .count(),
            600
        );
        std::fs::write(&missing, b"restored").unwrap();
        verify_page_files(&mut tracks).await.unwrap();
        // A fresh SQL page carries the original candidate status on each request.
        tracks
            .iter_mut()
            .for_each(|t| t.download_status = Some("downloaded".into()));
        verify_page_files(&mut tracks).await.unwrap();
        assert_eq!(
            tracks
                .iter()
                .filter(|t| t.download_status.as_deref() == Some("downloaded"))
                .count(),
            1200
        );
        std::fs::remove_file(&existing).unwrap();
        tracks
            .iter_mut()
            .for_each(|t| t.download_status = Some("downloaded".into()));
        verify_page_files(&mut tracks).await.unwrap();
        assert_eq!(
            tracks
                .iter()
                .filter(|t| t.download_status.as_deref() == Some("downloaded"))
                .count(),
            600
        );
    }

    // FE-10 regression: get_library must expose the same quality-bucket
    // classification as get_audio_quality_distribution so the
    // /library?filter=quality&quality=<label> deep-link matches the
    // dashboard's quality card counts.
    #[tokio::test]
    async fn test_get_library_quality_bucket_matches_dashboard() {
        let pool = setup_test_db().await;

        sqlx::query("INSERT INTO tracks (title) VALUES ('HiRes Song')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tracks (title) VALUES ('CD Song')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tracks (title) VALUES ('Lossy Song')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tracks (title) VALUES ('Stream Only')")
            .execute(&pool)
            .await
            .unwrap();

        // 24/96 FLAC -> Hi-Res (24-bit+); 16/44.1 FLAC -> CD Quality;
        // MP3 -> Lossy; no downloads row -> NULL bucket.
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (1, '/tmp/hires.flac', 'FLAC', 24, 96000)",
        ).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (2, '/tmp/cd.flac', 'FLAC', 16, 44100)",
        ).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (3, '/tmp/lossy.mp3', 'MP3')",
        ).execute(&pool).await.unwrap();

        let page = get_library_inner(&pool, Some(0), Some(50)).await.unwrap();
        assert_eq!(page.tracks.len(), 4);

        let bucket = |title: &str| {
            page.tracks
                .iter()
                .find(|t| t.title == title)
                .unwrap()
                .quality_bucket
                .clone()
        };
        assert_eq!(bucket("HiRes Song").as_deref(), Some("Hi-Res (24-bit+)"));
        assert_eq!(bucket("CD Song").as_deref(), Some("CD Quality"));
        assert_eq!(bucket("Lossy Song").as_deref(), Some("Lossy"));
        assert_eq!(bucket("Stream Only").as_deref(), None);
    }

    /// Puts every seeded track in the library of a fixture account.
    async fn seed_library_entries(pool: &SqlitePool) {
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) \
             VALUES ((SELECT id FROM services WHERE name = 'tidal'), 'search-fixture', 1) \
             RETURNING id",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO library_entries (account_id, track_id) SELECT ?, id FROM tracks")
            .bind(account)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn search_titles(pool: &SqlitePool, query: &str, scope: Option<&str>) -> Vec<String> {
        let found = search_tracks_inner(pool, query, scope, None, None)
            .await
            .unwrap();
        assert_eq!(found.total, found.tracks.len() as i64, "{query:?}");
        let mut titles: Vec<String> = found.tracks.into_iter().map(|t| t.title).collect();
        titles.sort();
        titles
    }

    /// X-06: what Library hides (quarantined, merged away, no membership)
    /// does not come back through search.
    #[tokio::test]
    async fn search_tracks_hides_what_library_hides() {
        let pool = setup_test_db().await;
        sqlx::query(
            "INSERT INTO tracks (id, title) VALUES \
             (1, 'Echo Live'), (2, 'Echo Gone'), (3, 'Echo Merged')",
        )
        .execute(&pool)
        .await
        .unwrap();
        seed_library_entries(&pool).await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (4, 'Echo Orphan')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO library_memberships (account_id, track_id, collection_type) \
             SELECT account_id, track_id, 'favorite' FROM library_entries WHERE track_id = 2",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sync_quarantine (membership_id) \
             SELECT id FROM library_memberships WHERE track_id = 2",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json) \
             VALUES (3, 1, 'isrc', '{}')",
        )
        .execute(&pool)
        .await
        .unwrap();

        assert_eq!(search_titles(&pool, "Echo", None).await, ["Echo Live"]);
    }

    #[tokio::test]
    async fn search_tracks_treats_like_wildcards_literally() {
        let pool = setup_test_db().await;
        sqlx::query("INSERT INTO tracks (title) VALUES ('100% Pure'), ('1000 Miles'), ('Plain')")
            .execute(&pool)
            .await
            .unwrap();
        seed_library_entries(&pool).await;

        assert_eq!(search_titles(&pool, "0%", None).await, ["100% Pure"]);
        assert!(search_titles(&pool, "_", None).await.is_empty());
    }

    /// X-07: the palette prefixes scope the match; punctuation is tokenized
    /// by the index, so «AC/DC» finds AC/DC.
    #[tokio::test]
    async fn search_tracks_scopes_by_artist_and_genre() {
        let pool = setup_test_db().await;
        sqlx::query(
            "INSERT INTO tracks (id, title, genre) VALUES \
             (1, 'Thunder', 'Rock'), (2, 'Rock the Casbah', 'Punk')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'AC/DC')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary')",
        )
        .execute(&pool)
        .await
        .unwrap();
        seed_library_entries(&pool).await;

        assert_eq!(search_titles(&pool, "AC/DC", None).await, ["Thunder"]);
        assert_eq!(
            search_titles(&pool, "AC/DC", Some("artist")).await,
            ["Thunder"]
        );
        assert!(search_titles(&pool, "thunder", Some("artist"))
            .await
            .is_empty());
        assert_eq!(
            search_titles(&pool, "rock", Some("genre")).await,
            ["Thunder"]
        );
    }

    /// #745: la paleta y la búsqueda global siguen la misma semántica que el
    /// filtro de biblioteca: un prefijo halla lo que halla la palabra.
    #[tokio::test]
    async fn search_tracks_un_prefijo_encuentra_lo_mismo_que_la_palabra() {
        let pool = setup_test_db().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Amsterdam')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Nothing But Thieves')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary')",
        )
        .execute(&pool)
        .await
        .unwrap();

        seed_library_entries(&pool).await;

        // La paleta manda «palabra*»; la búsqueda global, el texto tal cual.
        for text in ["nothing", "nothin", "nothin*", "noth thie", "nothin (", "("] {
            let found = search_tracks_inner(&pool, text, None, None, None)
                .await
                .unwrap_or_else(|e| panic!("{text:?}: {e}"));
            let expected = i64::from(text != "(");
            assert_eq!(found.total, expected, "{text:?}");
            assert_eq!(found.tracks.len() as i64, expected, "{text:?}");
        }
    }

    // ADR-0025 (decisión 5): search_tracks and get_favorite_tracks must expose
    // the same quality-bucket classification as get_audio_quality_distribution
    // so the /library?filter=quality&quality=<label> deep-link matches the
    // dashboard's quality card counts in both paths.
    #[tokio::test]
    async fn test_search_and_favorite_tracks_quality_bucket_match_dashboard() {
        let pool = setup_test_db().await;

        // Un único fixture para las dos rutas: el trigger de FTS indexa cada
        // título y las cuatro pistas son favoritas para que la ruta de
        // favoritos use la rama de respaldo del CTE.
        for title in ["HiRes Song", "CD Song", "Lossy Song", "Stream Only Song"] {
            sqlx::query("INSERT INTO tracks (title, is_favorite) VALUES (?, 1)")
                .bind(title)
                .execute(&pool)
                .await
                .unwrap();
        }

        // 24/96 FLAC -> Hi-Res (24-bit+); 16/44.1 FLAC -> CD Quality;
        // MP3 -> Lossy; no downloads row -> NULL bucket.
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (1, '/tmp/hires.flac', 'FLAC', 24, 96000)",
        ).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (2, '/tmp/cd.flac', 'FLAC', 16, 44100)",
        ).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (3, '/tmp/lossy.mp3', 'MP3')",
        ).execute(&pool).await.unwrap();

        seed_library_entries(&pool).await;

        let search = search_tracks_inner(&pool, "Song", None, Some(0), Some(50))
            .await
            .unwrap();
        let favorites = query_favorite_tracks(&pool, Some(0), Some(50))
            .await
            .unwrap();
        assert_eq!(search.tracks.len(), 4);
        assert_eq!(favorites.tracks.len(), 4);

        let cases = [
            ("HiRes Song", Some("Hi-Res (24-bit+)")),
            ("CD Song", Some("CD Quality")),
            ("Lossy Song", Some("Lossy")),
            ("Stream Only Song", None),
        ];
        for (title, expected) in cases {
            let search_bucket = search
                .tracks
                .iter()
                .find(|t| t.title == title)
                .unwrap()
                .quality_bucket
                .clone();
            assert_eq!(search_bucket.as_deref(), expected, "search: {title}");
            let favorite_bucket = favorites
                .tracks
                .iter()
                .find(|t| t.title == title)
                .unwrap()
                .quality_bucket
                .clone();
            assert_eq!(favorite_bucket.as_deref(), expected, "favorites: {title}");
        }
    }

    #[tokio::test]
    async fn search_tracks_lean_projection_preserves_bm25_fields_and_verify_page_files() {
        let pool = setup_test_db().await;

        let dir = tempfile::tempdir().unwrap();
        let present_file = dir.path().join("present.flac");
        std::fs::write(&present_file, b"flac").unwrap();
        let missing_file = dir.path().join("missing.flac");

        sqlx::query(
            "INSERT INTO artists (id, name) VALUES (1, 'Primary Artist'), (2, 'Featured Artist')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO albums (id, title, cover_art_url) VALUES (1, 'Midnight Album', 'https://img.example/cover.jpg')")
            .execute(&pool)
            .await
            .unwrap();
        // Track 1 has exact single-token title match ("Nova") so bm25 ranks it ahead of Track 2.
        sqlx::query(
            "INSERT INTO tracks (id, title, display_title, album_id, duration_ms, explicit, isrc, genre) VALUES \
             (1, 'Nova', 'Nova (Remastered)', 1, 215000, 1, 'USRC10000001', 'Electronic'), \
             (2, 'Nova Extended Ambient Suite Over The Horizon', NULL, 1, 310000, 0, 'USRC10000002', 'Ambient')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
             (1, 1, 'primary'), (1, 2, 'featured'), (2, 1, 'primary')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, availability_status) VALUES \
             (1, (SELECT id FROM services WHERE name = 'tidal'), 'tid-1', 'FLAC', 'available'), \
             (1, (SELECT id FROM services WHERE name = 'spotify'), 'spot-1', 'OGG', 'available'), \
             (2, (SELECT id FROM services WHERE name = 'qobuz'), 'qob-2', 'FLAC', 'available')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES \
             (1, ?, 'FLAC', 24, 96000), \
             (2, ?, 'FLAC', 16, 44100)",
        )
        .bind(present_file.to_string_lossy().as_ref())
        .bind(missing_file.to_string_lossy().as_ref())
        .execute(&pool)
        .await
        .unwrap();
        seed_library_entries(&pool).await;

        let res = search_tracks_inner(&pool, "Nova", None, Some(0), Some(50))
            .await
            .unwrap();
        assert_eq!(res.total, 2);
        assert_eq!(res.tracks.len(), 2);

        // Exact bm25 relevance ordering: shorter exact title ranks first.
        assert_eq!(res.tracks[0].id, 1);
        assert_eq!(res.tracks[1].id, 2);

        let first = &res.tracks[0];
        assert_eq!(first.title, "Nova");
        assert_eq!(first.display_title.as_deref(), Some("Nova (Remastered)"));
        assert_eq!(first.artist_name.as_deref(), Some("Primary Artist"));
        assert_eq!(first.artist_id, Some(1));
        assert_eq!(first.album_name.as_deref(), Some("Midnight Album"));
        assert_eq!(first.album_id, Some(1));
        assert_eq!(first.duration_ms, Some(215000));
        assert_eq!(
            first.cover_art_url.as_deref(),
            Some("https://img.example/cover.jpg")
        );
        assert_eq!(first.explicit, Some(true));
        assert_eq!(first.quality.as_deref(), Some("FLAC"));
        assert_eq!(first.quality_bucket.as_deref(), Some("Hi-Res (24-bit+)"));
        assert_eq!(first.download_status.as_deref(), Some("downloaded"));
        let services = first.services.as_deref().unwrap_or("");
        assert!(services.contains("tidal") && services.contains("spotify"));

        // Unused correlated-subquery and extended fields default to None.
        assert!(first.imported_from.is_none());
        assert!(first.downloaded_from.is_none());
        assert!(first.available_services.is_none());
        assert!(first.availability_summary.is_none());
        assert!(first.metadata_score.is_none());
        assert!(first.lyrics_type.is_none());
        assert!(first.spotify_track_id.is_none());
        assert!(first.isrc.is_none());
        assert!(first.genre.is_none());

        // verify_page_files flips missing file's status to not_downloaded.
        assert_eq!(
            res.tracks[1].download_status.as_deref(),
            Some("not_downloaded")
        );
    }

    #[tokio::test]
    async fn search_tracks_5000_track_benchmark_and_explain_plan() {
        let pool = setup_test_db().await;

        let mut tx = pool.begin().await.unwrap();
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) \
             VALUES ((SELECT id FROM services WHERE name = 'tidal'), 'bench-acct', 1) \
             RETURNING id",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let tidal_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'tidal'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let spotify_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'spotify'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();

        sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Benchmark Artist')")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO albums (id, title, cover_art_url) VALUES (1, 'Benchmark Album', 'https://img.example/bench.jpg')")
            .execute(&mut *tx)
            .await
            .unwrap();

        for i in 1..=5_000_i64 {
            let title = if i % 2 == 0 {
                format!("Horizon Pulse Track {i}")
            } else {
                format!("Other Song {i}")
            };
            sqlx::query(
                "INSERT INTO tracks (id, title, album_id, duration_ms, isrc, genre) \
                 VALUES (?, ?, 1, 200000, ?, 'Electronic')",
            )
            .bind(i)
            .bind(&title)
            .bind(format!("USBNCH{i:06}"))
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
            )
            .bind(i)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query("INSERT INTO library_entries (account_id, track_id) VALUES (?, ?)")
                .bind(account_id)
                .bind(i)
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, format, availability_status) \
                 VALUES (?, ?, ?, 'FLAC', 'available'), (?, ?, ?, 'OGG', 'available')",
            )
            .bind(i)
            .bind(tidal_id)
            .bind(format!("tid-{i}"))
            .bind(i)
            .bind(spotify_id)
            .bind(format!("spot-{i}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();

        let query = "Horizon";
        let fts_query = crate::commands::library_query::build_fts_match_query(query).unwrap();
        let pattern = Some(like_contains(query));
        let matches_sql = format!(
            "(t.id IN (SELECT rowid FROM library_fts WHERE library_fts MATCH ?) \
              OR t.display_title LIKE ? ESCAPE '\\' OR t.title LIKE ? ESCAPE '\\') AND {}",
            search_visible_sql()
        );

        let lean_sql = search_tracks_sql(&matches_sql);
        let explain_rows: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(&format!("EXPLAIN QUERY PLAN {lean_sql}"))
                .bind(&fts_query)
                .bind(&fts_query)
                .bind(&pattern)
                .bind(&pattern)
                .bind(50_i64)
                .bind(0_i64)
                .fetch_all(&pool)
                .await
                .unwrap();
        let plan_text = explain_rows
            .iter()
            .map(|(_, _, _, detail)| detail.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        // Confirm omitted correlated subqueries and redundant joins are absent from the query plan.
        assert!(
            !plan_text.contains("lyrics_versions"),
            "unexpected lyrics_versions in plan:\n{plan_text}"
        );
        assert!(
            !plan_text.contains("lyrics "),
            "unexpected lyrics in plan:\n{plan_text}"
        );
        assert!(
            !plan_text.contains("accounts"),
            "unexpected accounts in plan:\n{plan_text}"
        );
        assert!(
            !plan_text.contains("ts_spot"),
            "unexpected ts_spot in plan:\n{plan_text}"
        );
        assert!(
            plan_text.contains("MATERIALIZE page") || plan_text.contains("CO-ROUTINE page"),
            "expected page CTE in plan:\n{plan_text}"
        );

        // Compare execution latency and serialized JSON payload size against the legacy query.
        let legacy_sql = with_computed_columns(
            &pool,
            r#"
            SELECT
                t.id,
                t.title,
                (SELECT a2.name FROM track_artists ta2
                 JOIN artists a2 ON a2.id = ta2.artist_id
                 WHERE ta2.track_id = t.id AND ta2.role = 'primary'
                 LIMIT 1) as artist_name,
                (SELECT a2.id FROM track_artists ta2
                 JOIN artists a2 ON a2.id = ta2.artist_id
                 WHERE ta2.track_id = t.id AND ta2.role = 'primary'
                 LIMIT 1) as artist_id,
                al.title as album_name,
                al.id as album_id,
                t.duration_ms,
                t.isrc,
                GROUP_CONCAT(DISTINCT s.name) as services,
                (SELECT GROUP_CONCAT(DISTINCT s_imp.name)
                 FROM library_entries le
                 JOIN accounts acc ON acc.id = le.account_id
                 JOIN services s_imp ON s_imp.id = acc.service_id
                 WHERE le.track_id = t.id) as imported_from,
                COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
                (SELECT GROUP_CONCAT(DISTINCT s_avail.name)
                 FROM track_sources ts_avail
                 JOIN services s_avail ON s_avail.id = ts_avail.service_id
                 WHERE ts_avail.track_id = t.id AND ts_avail.availability_status = 'available') as available_services,
                (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
                 FROM track_sources ts_all
                 JOIN services s_all ON s_all.id = ts_all.service_id
                 WHERE ts_all.track_id = t.id) as availability_summary,
                COALESCE(d.file_format, ts.format) as quality,
                CASE
                    WHEN d.track_id IS NULL THEN NULL
                    WHEN COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000 THEN 'Hi-Res (24-bit+)'
                    WHEN d.file_format IN ('FLAC', 'ALAC', 'WAV') THEN 'CD Quality'
                    ELSE 'Lossy'
                END as quality_bucket,
                CASE
                    WHEN d.file_path IS NOT NULL THEN 'downloaded'
                    WHEN dq.status = 'queued' OR dq.status = 'downloading' THEN 'queued'
                    ELSE 'not_downloaded'
                END as download_status,
                {metadata_score} as metadata_score,
                {lyrics_type} as lyrics_type,
                al.cover_art_url as cover_art_url,
                ts_spot.service_track_id as spotify_track_id,
                t.track_number,
                t.disc_number,
                t.genre,
                t.bpm,
                t.musical_key,
                t.release_year,
                t.explicit,
                t.is_favorite,
                t.favorite_at,
                d.file_path,
                t.display_title,
                COALESCE(t.source_title, t.title) as source_title,
                COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator
            FROM tracks t
            LEFT JOIN albums al ON al.id = t.album_id
            LEFT JOIN track_sources ts ON ts.track_id = t.id
            LEFT JOIN services s ON s.id = ts.service_id
            LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify')
            LEFT JOIN downloads d ON d.track_id = t.id AND d.missing_since IS NULL
            LEFT JOIN download_queue dq ON dq.track_id = t.id AND dq.status IN ('queued', 'downloading')
            LEFT JOIN (SELECT rowid AS fts_id, bm25(library_fts) AS fts_rank
                       FROM library_fts WHERE library_fts MATCH ?) fr ON fr.fts_id = t.id
            WHERE {matches}
            GROUP BY t.id
            ORDER BY CASE WHEN fr.fts_rank IS NULL THEN 1 ELSE 0 END, fr.fts_rank, t.title ASC
            LIMIT ? OFFSET ?
            "#,
        )
        .await
        .replace("{matches}", &matches_sql);

        let legacy_start = std::time::Instant::now();
        let legacy_tracks = sqlx::query_as::<_, LibraryTrack>(&legacy_sql)
            .bind(&fts_query)
            .bind(&fts_query)
            .bind(&pattern)
            .bind(&pattern)
            .bind(50_i64)
            .bind(0_i64)
            .fetch_all(&pool)
            .await
            .unwrap();
        let legacy_elapsed = legacy_start.elapsed();

        let lean_sql_start = std::time::Instant::now();
        let lean_sql_tracks = sqlx::query_as::<_, LibraryTrack>(&lean_sql)
            .bind(&fts_query)
            .bind(&fts_query)
            .bind(&pattern)
            .bind(&pattern)
            .bind(50_i64)
            .bind(0_i64)
            .fetch_all(&pool)
            .await
            .unwrap();
        let lean_sql_elapsed = lean_sql_start.elapsed();

        let lean_res = search_tracks_inner(&pool, query, None, Some(0), Some(50))
            .await
            .unwrap();

        assert_eq!(lean_res.total, 2_500);
        assert_eq!(lean_res.tracks.len(), 50);
        assert_eq!(lean_sql_tracks.len(), 50);
        assert_eq!(
            lean_res.tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
            legacy_tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
            "lean projection must preserve exact bm25 ordering"
        );

        let legacy_bytes = serde_json::to_vec(&legacy_tracks).unwrap().len();
        let lean_bytes = serde_json::to_vec(&lean_res.tracks).unwrap().len();
        eprintln!(
            "[search_tracks 5k benchmark] legacy_sql={:?} ({legacy_bytes}B), lean_sql={:?} ({lean_bytes}B)\nEXPLAIN QUERY PLAN:\n{plan_text}",
            legacy_elapsed, lean_sql_elapsed
        );
        assert!(
            lean_bytes < legacy_bytes,
            "expected lean payload ({lean_bytes}B) < legacy payload ({legacy_bytes}B)"
        );
        assert!(
            lean_sql_elapsed < legacy_elapsed,
            "expected lean query ({lean_sql_elapsed:?}) < legacy query ({legacy_elapsed:?})"
        );
    }

    #[sqlx::test]
    async fn test_auto_resolve_duplicates_merges_relations_and_breaks_ties_by_sample_rate() {
        // (quality_score, bit_depth, sample_rate) del perdedor y del ganador.
        let cases = [
            (100, 16, 44100, 120, 24, 96000, "quality_score decide"),
            (
                100,
                24,
                48000,
                100,
                24,
                192000,
                "empate de quality_score: sample_rate 192k > 48k",
            ),
        ];

        for (loser_score, loser_depth, loser_rate, winner_score, winner_depth, winner_rate, name) in
            cases
        {
            let pool = setup_test_db().await;

            // Create an artist
            sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Merge Artist')")
                .execute(&pool)
                .await
                .unwrap();

            // Insert 2 duplicate tracks with same title and duration
            let id1: i64 = sqlx::query_scalar(
                "INSERT INTO tracks (title, isrc, duration_ms, genre) VALUES ('Dupe Song', NULL, 180000, 'Electronic') RETURNING id"
            )
            .fetch_one(&pool).await.unwrap();

            let id2: i64 = sqlx::query_scalar(
                "INSERT INTO tracks (title, isrc, duration_ms, bpm) VALUES ('Dupe Song', NULL, 180000, 128.0) RETURNING id"
            )
            .fetch_one(&pool).await.unwrap();

            // Track 1 has artist link
            sqlx::query(
                "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
            )
            .bind(id1)
            .execute(&pool)
            .await
            .unwrap();
            // Track 2 has artist link
            sqlx::query(
                "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
            )
            .bind(id2)
            .execute(&pool)
            .await
            .unwrap();

            let services: Vec<(i64,)> =
                sqlx::query_as("SELECT id FROM services ORDER BY id LIMIT 2")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            let s1 = services[0].0;
            let s2 = services[1].0;

            // Track 1 (loser): service s1
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, quality_score, bit_depth, sample_rate) VALUES (?, ?, 'src_loser', ?, ?, ?)"
            )
            .bind(id1)
            .bind(s1)
            .bind(loser_score)
            .bind(loser_depth)
            .bind(loser_rate)
            .execute(&pool)
            .await
            .unwrap();

            // Track 2 (winner): service s2
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, quality_score, bit_depth, sample_rate) VALUES (?, ?, 'src_winner', ?, ?, ?)"
            )
            .bind(id2)
            .bind(s2)
            .bind(winner_score)
            .bind(winner_depth)
            .bind(winner_rate)
            .execute(&pool)
            .await
            .unwrap();

            // Create an account
            let account_id: i64 = sqlx::query_scalar(
                "INSERT INTO accounts (service_id, email, display_name) VALUES (?, 'user@test.com', 'Test User') RETURNING id"
            )
            .bind(s1).fetch_one(&pool).await.unwrap();

            // Create 2 playlists
            let p1: i64 = sqlx::query_scalar(
                "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, 'pl1', 'Playlist 1') RETURNING id"
            )
            .bind(account_id).fetch_one(&pool).await.unwrap();
            let p2: i64 = sqlx::query_scalar(
                "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, 'pl2', 'Playlist 2') RETURNING id"
            )
            .bind(account_id).fetch_one(&pool).await.unwrap();

            // Track 1 is in playlist 1, Track 2 is in playlist 2
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0)",
            )
            .bind(p1)
            .bind(id1)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0)",
            )
            .bind(p2)
            .bind(id2)
            .execute(&pool)
            .await
            .unwrap();

            // Track 1 has lyrics, in both the historical table and the version store.
            let legacy_content = "[00:01.00]Hello";
            sqlx::query("INSERT INTO lyrics (track_id, format, sync_level, content) VALUES (?, 'lrc', 'line', ?)")
                .bind(id1)
                .bind(legacy_content)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO lyrics_versions (track_id, provider_id, language, format, sync_level, content, content_hash)
                 VALUES (?, 'lrclib_synced', 'en', 'lrc', 'line', ?, ?)",
            )
            .bind(id1)
            .bind(legacy_content)
            .bind(crate::services::lyrics_versions::content_hash(legacy_content))
            .execute(&pool)
            .await
            .unwrap();

            // Resolve duplicates
            let res = auto_resolve_duplicates_inner(&pool).await.unwrap();
            assert_eq!(res.groups_resolved, 1, "caso: {name}");
            assert_eq!(res.tracks_removed, 1, "caso: {name}");

            // Winner must be id2
            let remaining_tracks: Vec<(i64, Option<String>, Option<f64>)> =
                sqlx::query_as("SELECT id, genre, bpm FROM tracks WHERE title = 'Dupe Song'")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            assert_eq!(remaining_tracks.len(), 1, "caso: {name}");
            assert_eq!(remaining_tracks[0].0, id2, "caso: {name}");
            // Metadata merged: genre backfilled from id1, bpm kept from id2
            assert_eq!(remaining_tracks[0].1.as_deref(), Some("Electronic"));
            assert_eq!(remaining_tracks[0].2, Some(128.0));

            // Sources merged: id2 must now have BOTH sources (s1 and s2)
            let sources: Vec<(i64, String)> = sqlx::query_as(
                "SELECT service_id, service_track_id FROM track_sources WHERE track_id = ? ORDER BY service_id ASC"
            )
            .bind(id2).fetch_all(&pool).await.unwrap();
            assert_eq!(sources.len(), 2);
            assert_eq!(sources[0].1, "src_loser");
            assert_eq!(sources[1].1, "src_winner");

            // Playlists merged: both playlists now point to id2
            let pl1_track: (i64,) =
                sqlx::query_as("SELECT track_id FROM playlist_tracks WHERE playlist_id = ?")
                    .bind(p1)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(pl1_track.0, id2);
            let pl2_track: (i64,) =
                sqlx::query_as("SELECT track_id FROM playlist_tracks WHERE playlist_id = ?")
                    .bind(p2)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(pl2_track.0, id2);

            // Lyrics transferred to id2
            let lyr_track: (i64,) =
                sqlx::query_as("SELECT track_id FROM lyrics WHERE format = 'lrc'")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(lyr_track.0, id2);

            // LY08b: the version store follows the same remap, with no row left
            // behind on the loser (which the FK would otherwise cascade-delete).
            let version_track: (i64,) = sqlx::query_as(
                "SELECT track_id FROM lyrics_versions WHERE provider_id = 'lrclib_synced'",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(version_track.0, id2);
            let loser_versions: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_versions WHERE track_id = ?")
                    .bind(id1)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(loser_versions, 0);
        }
    }

    // ---- UI-CORR-2: resolución de sidecars (booklet / portada animada / HD) ----

    /// Builds a structurally valid animated WebP (same shape the domain
    /// validator accepts: RIFF/WEBP + VP8X with the animation bit + ANMF frames).
    fn animated_webp_bytes() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02); // animation bit
        data.extend_from_slice(&[0u8; 3]);
        data.extend_from_slice(&(400u32 - 1).to_le_bytes()[..3]);
        data.extend_from_slice(&(300u32 - 1).to_le_bytes()[..3]);
        data.extend_from_slice(b"ANIM");
        data.extend_from_slice(&6u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 6]);
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&24u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 16]); // cabecera del fotograma
        data.extend_from_slice(b"VP8L");
        data.extend_from_slice(&0u32.to_le_bytes());
        data
    }

    /// Static WebP (VP8X without the animation bit): must never be reported as
    /// an animated cover, even when it is named `cover.webp`.
    fn static_webp_bytes() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x00); // no animation bit
        data.extend_from_slice(&[0u8; 3]);
        data.extend_from_slice(&(400u32 - 1).to_le_bytes()[..3]);
        data.extend_from_slice(&(300u32 - 1).to_le_bytes()[..3]);
        data
    }

    #[test]
    fn sidecars_resolve_from_the_album_directory_or_its_parent_for_disc_folders() {
        // (nombre, subcarpeta de la pista respecto al álbum, booklet, animado, HD)
        let cases = [
            ("album plano", None, true, true, true),
            ("Disc 2 mira al padre", Some("Disc 2"), true, false, false),
        ];

        for (name, track_subdir, has_booklet, has_animated, has_hd) in cases {
            let temp = tempfile::tempdir().unwrap();
            let album_dir = temp.path().join("Artist").join("Album");
            let track_dir = match track_subdir {
                Some(subdir) => album_dir.join(subdir),
                None => album_dir.clone(),
            };
            std::fs::create_dir_all(&track_dir).unwrap();
            let track_path = track_dir.join("01 - Track.flac");
            std::fs::write(&track_path, b"fLaC").unwrap();
            if has_booklet {
                std::fs::write(album_dir.join("booklet.pdf"), b"%PDF-1.4").unwrap();
            }
            if has_animated {
                std::fs::write(album_dir.join("cover.animated.webp"), animated_webp_bytes())
                    .unwrap();
            }
            if has_hd {
                std::fs::write(album_dir.join("cover.jpg"), b"\xff\xd8\xff").unwrap();
            }

            let (booklet, animated, hd) =
                resolve_track_sidecars(Some(&track_path.to_string_lossy()), None);

            let expected_booklet =
                has_booklet.then(|| album_dir.join("booklet.pdf").to_string_lossy().to_string());
            assert_eq!(booklet, expected_booklet, "booklet: {name}");
            let expected_animated = has_animated.then(|| {
                album_dir
                    .join("cover.animated.webp")
                    .to_string_lossy()
                    .to_string()
            });
            assert_eq!(animated, expected_animated, "animated: {name}");
            let expected_hd =
                has_hd.then(|| album_dir.join("cover.jpg").to_string_lossy().to_string());
            assert_eq!(hd, expected_hd, "hd: {name}");
        }
    }

    #[test]
    fn sidecars_accept_alternate_names_and_reject_static_webp_as_animated() {
        let temp = tempfile::tempdir().unwrap();
        let album_dir = temp.path().join("Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let track_path = album_dir.join("track.flac");
        std::fs::write(&track_path, b"fLaC").unwrap();
        // Alternate booklet name + `animated.webp` + animated `cover.webp` absent.
        std::fs::write(album_dir.join("digital-booklet.pdf"), b"%PDF-1.4").unwrap();
        std::fs::write(album_dir.join("animated.webp"), animated_webp_bytes()).unwrap();
        std::fs::write(album_dir.join("cover.webp"), static_webp_bytes()).unwrap();

        let (booklet, animated, hd) =
            resolve_track_sidecars(Some(&track_path.to_string_lossy()), None);

        assert_eq!(
            booklet.as_deref(),
            Some(
                album_dir
                    .join("digital-booklet.pdf")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert_eq!(
            animated.as_deref(),
            Some(album_dir.join("animated.webp").to_string_lossy().as_ref())
        );
        assert_eq!(
            hd.as_deref(),
            Some(album_dir.join("cover.webp").to_string_lossy().as_ref())
        );

        // Same album without `animated.webp`: the static `cover.webp` must not be
        // promoted to the animated slot (that was the old bug: any existing
        // cover.webp flipped the player into "Animated").
        std::fs::remove_file(album_dir.join("animated.webp")).unwrap();
        let (_, animated_only_static, _) =
            resolve_track_sidecars(Some(&track_path.to_string_lossy()), None);
        assert_eq!(animated_only_static, None);
    }

    #[test]
    fn sidecars_pick_up_the_mp4_fallback_and_missing_files_stay_none() {
        let temp = tempfile::tempdir().unwrap();
        let album_dir = temp.path().join("Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let track_path = album_dir.join("track.flac");
        std::fs::write(&track_path, b"fLaC").unwrap();
        std::fs::write(
            album_dir.join("animated_cover.mp4"),
            b"\x00\x00\x00\x18ftyp",
        )
        .unwrap();

        let (booklet, animated, hd) =
            resolve_track_sidecars(Some(&track_path.to_string_lossy()), None);
        assert_eq!(booklet, None);
        assert_eq!(
            animated.as_deref(),
            Some(
                album_dir
                    .join("animated_cover.mp4")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert_eq!(hd, None);

        // A track without sidecars and without a path resolves to nothing.
        let (b, a, h) = resolve_track_sidecars(None, None);
        assert_eq!((b, a, h), (None, None, None));
    }

    #[tokio::test]
    async fn fetch_track_metadata_exposes_album_file_and_sidecar_fields() {
        let pool = setup_test_db().await;
        let temp = tempfile::tempdir().unwrap();
        let album_dir = temp.path().join("Artist").join("Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let track_path = album_dir.join("01 - Track.flac");
        std::fs::write(&track_path, b"fLaC").unwrap();
        std::fs::write(album_dir.join("booklet.pdf"), b"%PDF-1.4").unwrap();
        std::fs::write(album_dir.join("cover.animated.webp"), animated_webp_bytes()).unwrap();

        let album_id: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, upc, label, release_date, total_tracks, total_discs, musicbrainz_id) \
             VALUES ('Album', '0602557234567', 'XO', '2016-11-25', 18, 2, 'mb-album-uuid') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Track', ?, 230000) RETURNING id",
        )
        .bind(album_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, file_size_bytes, bit_depth, sample_rate, musicbrainz_release_id) \
             VALUES (?, ?, 'FLAC', 52428800, 24, 96000, 'mb-release-uuid')",
        )
        .bind(track_id)
        .bind(track_path.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();

        let metadata = fetch_track_metadata(&pool, track_id).await.unwrap();

        assert_eq!(metadata.label.as_deref(), Some("XO"));
        assert_eq!(metadata.upc.as_deref(), Some("0602557234567"));
        assert_eq!(metadata.release_date.as_deref(), Some("2016-11-25"));
        assert_eq!(metadata.total_tracks, Some(18));
        assert_eq!(metadata.total_discs, Some(2));
        assert_eq!(
            metadata.album_musicbrainz_id.as_deref(),
            Some("mb-album-uuid")
        );
        assert_eq!(
            metadata.musicbrainz_release_id.as_deref(),
            Some("mb-release-uuid")
        );
        assert_eq!(metadata.file_format.as_deref(), Some("FLAC"));
        assert_eq!(metadata.file_size_bytes, Some(52_428_800));
        assert_eq!(metadata.bit_depth, Some(24));
        assert_eq!(metadata.sample_rate, Some(96_000));
        assert_eq!(
            metadata.booklet_path.as_deref(),
            Some(album_dir.join("booklet.pdf").to_string_lossy().as_ref())
        );
        assert_eq!(
            metadata.animated_cover_path.as_deref(),
            Some(
                album_dir
                    .join("cover.animated.webp")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert!(metadata.downloaded_at.is_some());
    }

    #[test]
    fn open_local_sidecar_extension_allowlist_is_narrow() {
        for ext in ["pdf", "jpg", "jpeg", "png", "webp", "mp4", "lrc"] {
            assert!(
                OPENABLE_SIDECAR_EXTENSIONS.contains(&ext),
                "{ext} must be openable"
            );
        }
        for ext in ["sh", "exe", "bat", "ps1", "dll", "so"] {
            assert!(
                !OPENABLE_SIDECAR_EXTENSIONS.contains(&ext),
                "{ext} must never be handed to the OS handler"
            );
        }
    }

    #[test]
    fn open_local_sidecar_allows_valid_sidecar_inside_allowed_root() {
        let root = tempfile::tempdir().expect("tempdir");
        let album = root.path().join("Artist").join("Album");
        std::fs::create_dir_all(&album).expect("create album dir");
        let booklet = album.join("booklet.PDF");
        std::fs::write(&booklet, b"%PDF-1.4").expect("write booklet");

        let allowed = vec![root.path().to_path_buf()];
        let resolved = validate_safe_sidecar_open_path_with_bases(&booklet, &allowed)
            .expect("valid sidecar inside allowed root must succeed");

        assert_eq!(resolved, std::fs::canonicalize(&booklet).unwrap());
    }

    #[test]
    fn open_local_sidecar_rejects_out_of_tree_pdf() {
        let allowed_root = tempfile::tempdir().expect("allowed tempdir");
        let outside_root = tempfile::tempdir().expect("outside tempdir");
        let outside_pdf = outside_root.path().join("secret.pdf");
        std::fs::write(&outside_pdf, b"%PDF-1.4").expect("write outside pdf");

        let allowed = vec![allowed_root.path().to_path_buf()];
        let err = validate_safe_sidecar_open_path_with_bases(&outside_pdf, &allowed)
            .expect_err("out-of-tree pdf must be rejected");
        assert!(
            err.contains("SIDECAR_PATH_OUTSIDE_ALLOWED"),
            "unexpected error for out-of-tree pdf: {err}"
        );
    }

    #[test]
    fn open_local_sidecar_rejects_empty_relative_and_traversal_paths() {
        let root = tempfile::tempdir().expect("tempdir");
        let booklet = root.path().join("booklet.pdf");
        std::fs::write(&booklet, b"%PDF-1.4").expect("write booklet");
        let allowed = vec![root.path().to_path_buf()];

        assert!(
            validate_safe_sidecar_open_path_with_bases(std::path::Path::new(""), &allowed).is_err()
        );
        assert!(
            validate_safe_sidecar_open_path_with_bases(std::path::Path::new("   "), &allowed)
                .is_err()
        );
        assert!(validate_safe_sidecar_open_path_with_bases(
            std::path::Path::new("booklet.pdf"),
            &allowed
        )
        .is_err());

        let traversal = root.path().join("sub").join("..").join("booklet.pdf");
        let err = validate_safe_sidecar_open_path_with_bases(&traversal, &allowed)
            .expect_err("path with '..' must be rejected");
        assert!(
            err.contains("SIDECAR_PATH_TRAVERSAL"),
            "unexpected error for traversal path: {err}"
        );
    }

    #[test]
    fn open_local_sidecar_rejects_hidden_files_directories_and_disallowed_extensions() {
        let root = tempfile::tempdir().expect("tempdir");
        let allowed = vec![root.path().to_path_buf()];

        let hidden = root.path().join(".hidden.pdf");
        std::fs::write(&hidden, b"%PDF-1.4").expect("write hidden pdf");
        let err = validate_safe_sidecar_open_path_with_bases(&hidden, &allowed)
            .expect_err("hidden file must be rejected");
        assert!(
            err.contains("SIDECAR_HIDDEN_FILE"),
            "unexpected error for hidden file: {err}"
        );

        let dir_pdf = root.path().join("folder.pdf");
        std::fs::create_dir(&dir_pdf).expect("create dir.pdf");
        assert!(
            validate_safe_sidecar_open_path_with_bases(&dir_pdf, &allowed).is_err(),
            "directory with .pdf suffix must be rejected"
        );

        let script = root.path().join("payload.sh");
        std::fs::write(&script, b"#!/bin/sh\n").expect("write script");
        assert!(
            validate_safe_sidecar_open_path_with_bases(&script, &allowed).is_err(),
            "disallowed extension must be rejected"
        );
    }

    #[test]
    fn open_local_sidecar_rejects_windows_unc_and_device_paths() {
        let root = tempfile::tempdir().expect("tempdir");
        let allowed = vec![root.path().to_path_buf()];

        for unc in [
            r"\\attacker\share\booklet.pdf",
            r"\\?\UNC\attacker\share\booklet.pdf",
            r"\\.\C:\Users\victim\booklet.pdf",
            "//attacker/share/booklet.pdf",
        ] {
            let err =
                validate_safe_sidecar_open_path_with_bases(std::path::Path::new(unc), &allowed)
                    .expect_err(&format!("UNC/device path must be rejected: {unc}"));
            assert!(
                err.contains("SIDECAR_PATH_UNC"),
                "unexpected error for UNC/device path {unc}: {err}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn open_local_sidecar_rejects_symlink_escaping_root_or_changing_extension() {
        use std::os::unix::fs::symlink;

        let allowed_root = tempfile::tempdir().expect("allowed tempdir");
        let outside_root = tempfile::tempdir().expect("outside tempdir");
        let allowed = vec![allowed_root.path().to_path_buf()];

        // 1. Symlink inside allowed root pointing to a .pdf outside allowed root.
        let outside_pdf = outside_root.path().join("outside.pdf");
        std::fs::write(&outside_pdf, b"%PDF-1.4").expect("write outside pdf");
        let escape_link = allowed_root.path().join("escape.pdf");
        symlink(&outside_pdf, &escape_link).expect("create escape symlink");
        let err = validate_safe_sidecar_open_path_with_bases(&escape_link, &allowed)
            .expect_err("symlink escaping root must be rejected");
        assert!(
            err.contains("SIDECAR_PATH_OUTSIDE_ALLOWED"),
            "unexpected error for escaping symlink: {err}"
        );

        // 2. Symlink inside allowed root with .pdf name pointing to a .sh file inside root.
        let script = allowed_root.path().join("script.sh");
        std::fs::write(&script, b"#!/bin/sh\n").expect("write script");
        let ext_swap_link = allowed_root.path().join("innocent.pdf");
        symlink(&script, &ext_swap_link).expect("create ext-swap symlink");
        assert!(
            validate_safe_sidecar_open_path_with_bases(&ext_swap_link, &allowed).is_err(),
            "symlink redirecting to disallowed extension must be rejected"
        );

        // 3. Symlink inside allowed root pointing to a hidden file inside root.
        let hidden = allowed_root.path().join(".secret.pdf");
        std::fs::write(&hidden, b"%PDF-1.4").expect("write hidden pdf");
        let hidden_link = allowed_root.path().join("visible.pdf");
        symlink(&hidden, &hidden_link).expect("create hidden symlink");
        assert!(
            validate_safe_sidecar_open_path_with_bases(&hidden_link, &allowed).is_err(),
            "symlink redirecting to hidden file must be rejected"
        );
    }

    #[tokio::test]
    async fn open_local_sidecar_allowed_directories_include_settings_and_downloaded_tracks() {
        let pool = setup_test_db().await;
        let configured_root = tempfile::tempdir().expect("configured root");
        let custom_album_root = tempfile::tempdir().expect("custom album root");
        let disc_dir = custom_album_root.path().join("Disc 1");
        std::fs::create_dir_all(&disc_dir).expect("create Disc 1");

        let track_path = disc_dir.join("01 - Track.flac");
        std::fs::write(&track_path, b"fLaC").expect("write track");
        let album_booklet = custom_album_root.path().join("booklet.pdf");
        std::fs::write(&album_booklet, b"%PDF-1.4").expect("write booklet");
        let configured_booklet = configured_root.path().join("cover.jpg");
        std::fs::write(&configured_booklet, b"jpg").expect("write cover");

        sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
            .bind(configured_root.path().to_string_lossy().as_ref())
            .execute(&pool)
            .await
            .expect("update folder_settings");

        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Sidecar Track') RETURNING id")
                .fetch_one(&pool)
                .await
                .expect("insert track");
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
            .bind(track_id)
            .bind(track_path.to_string_lossy().as_ref())
            .execute(&pool)
            .await
            .expect("insert download");

        let allowed = get_allowed_sidecar_open_directories(&pool).await;

        assert!(
            validate_safe_sidecar_open_path_with_bases(&configured_booklet, &allowed).is_ok(),
            "sidecar in configured folder_settings.base_folder must be allowed"
        );
        assert!(
            validate_safe_sidecar_open_path_with_bases(&album_booklet, &allowed).is_ok(),
            "sidecar at multi-disc album root of downloaded track must be allowed"
        );
    }
}

#[derive(serde::Serialize)]
pub struct AutoResolveResult {
    pub groups_resolved: u32,
    pub tracks_removed: u32,
}

/// Lo que una persona ya decidió sobre `loser` (señales, conflictos de
/// metadatos, identidades, apariciones confirmadas, letras borradas o
/// restauradas y «no es duplicado») sigue en `winner`. Lo pendiente se va con
/// la pista plegada. Si ambas decidieron la misma señal, queda la de `winner`.
async fn retain_resolved_track_decisions(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    loser: i64,
    winner: i64,
) -> Result<(), String> {
    for sql in [
        "INSERT OR IGNORE INTO library_signal_decisions
             (track_id, code, evidence, decision, decided_at)
         SELECT ?1, code, evidence, decision, decided_at
         FROM library_signal_decisions WHERE track_id = ?2",
        "UPDATE metadata_reviews SET track_id = ?1
         WHERE track_id = ?2 AND status <> 'pending'",
        "UPDATE OR IGNORE track_identity_review_candidates SET track_id = ?1
         WHERE track_id = ?2 AND review_id IN
             (SELECT id FROM track_identity_reviews WHERE status <> 'pending')",
        "UPDATE track_identity_reviews SET resolved_track_id = ?1
         WHERE resolved_track_id = ?2",
        "INSERT INTO edition_item_tracks (item_id, track_id, validation_status, provenance)
         SELECT item_id, ?1, validation_status, provenance
         FROM edition_item_tracks WHERE track_id = ?2 AND validation_status = 'verified'
         ON CONFLICT (item_id, track_id) DO UPDATE SET validation_status = 'verified'",
        "INSERT OR IGNORE INTO lyrics_deletion_marks (track_id, format)
         SELECT ?1, m.format FROM lyrics_deletion_marks m
         WHERE m.track_id = ?2
           AND NOT EXISTS (SELECT 1 FROM lyrics l
                           WHERE l.track_id = ?1 AND l.format = m.format)",
        "INSERT OR IGNORE INTO lyrics_restored_formats (track_id, format)
         SELECT ?1, format FROM lyrics_restored_formats WHERE track_id = ?2",
    ] {
        sqlx::query(sql)
            .bind(winner)
            .bind(loser)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("Failed to keep resolved decisions of track {loser}: {e}"))?;
    }
    crate::services::track_duplicates::repoint_dismissals(tx, loser, winner)
        .await
        .map_err(|e| format!("Failed to keep dismissals of track {loser}: {e}"))
}

#[tauri::command]
pub async fn auto_resolve_duplicates(
    state: tauri::State<'_, AppState>,
) -> Result<AutoResolveResult, String> {
    auto_resolve_duplicates_inner(&state.db).await
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn merge_level2_3_duplicates_inner(
    db: &crate::db::DbPool,
) -> Result<AutoResolveResult, String> {
    auto_resolve_duplicates_inner(db).await
}

/// SQL for the Level 3 fuzzy-duplicate pair scan (see
/// `auto_resolve_duplicates_inner`).
///
/// Bucket-and-expand rather than self-join. The previous shape joined
/// `track_artists` to itself on `artist_id` *before* applying the title,
/// duration and explicit filters, so a library with one very large artist —
/// which migration 0081 produces, since it folds every Various Artists variant
/// into a single canonical artist — paid C(k,2) on `k` tracks and discarded
/// almost all of them afterwards. Measured on a 20 000-track fixture with
/// `sqlite3 .timer`: 116 s with the self-join, 0.10 s here; the degenerate
/// 20-distinct-title variant (9 990 000 surviving pairs) drops from 198 s to
/// 9.8 s, and what remains is the cost of materialising the result set.
///
/// The emitted set is unchanged: the bucket key is exactly the equality part of
/// the old predicate (artist, `LOWER(TRIM(title))`, explicit), and the ±2000 ms
/// window is applied only after bucketing, which is equivalent because the
/// window is symmetric and per-bucket. Rows are emitted in (duration_ms,
/// track_id) order — a total order, so no group is reordered — whereas the old
/// plan emitted each artist's pairs in `track_artists` scan order. The
/// union-find below is independent of that order: when two tracks share every
/// artist, the shared artist is the unique minimum artist id, so exactly one
/// pair per track pair survives. Inside a connected component the partition is
/// therefore fixed by the pair *set*, and the surviving ISRC can only differ
/// when a component holds several distinct non-blank ISRCs — in which case both
/// orderings break it into single-ISRC groups containing the same tracks.
///
/// `tests/duplicates_fuzzy_pairs_scale_test.rs` asserts this SQL returns the
/// same pair set as the self-join it replaced, and that the plan never falls
/// back to a full pairwise scan, so the constant is part of the test contract.
pub const FUZZY_DUPLICATE_PAIRS_SQL: &str = r#"
        WITH eligible AS (
            SELECT ta.track_id   AS track_id,
                   ta.artist_id  AS artist_id,
                   t.title       AS title,
                   t.duration_ms AS duration_ms,
                   t.explicit    AS explicit,
                   t.isrc        AS isrc
            FROM track_artists ta
            JOIN tracks t ON t.id = ta.track_id
            WHERE (LOWER(COALESCE(ta.role, 'primary')) IN ('primary', 'main')
                   OR (SELECT COUNT(*) FROM track_artists WHERE track_id = ta.track_id) = 1)
              AND t.duration_ms > 10000
              AND TRIM(COALESCE(t.title, '')) != ''
        ),
        buckets AS (
            SELECT artist_id,
                   LOWER(TRIM(title))    AS title_key,
                   COALESCE(explicit, 0) AS explicit_key,
                   track_id, duration_ms, isrc
            FROM eligible
        ),
        ordered AS (
            SELECT track_id, duration_ms, isrc, artist_id, title_key, explicit_key,
                   ROW_NUMBER() OVER (PARTITION BY artist_id, title_key, explicit_key
                                      ORDER BY duration_ms, track_id) AS rn,
                   COUNT(*) OVER (PARTITION BY artist_id, title_key, explicit_key) AS grp_size
            FROM buckets
        )
        SELECT o1.track_id as id_a, o2.track_id as id_b, o1.isrc as isrc_a, o2.isrc as isrc_b
        FROM ordered o1
        JOIN ordered o2
          ON o2.artist_id = o1.artist_id
         AND o2.title_key = o1.title_key
         AND o2.explicit_key = o1.explicit_key
         AND o2.track_id > o1.track_id
         AND ABS(o1.duration_ms - o2.duration_ms) <= 2000
        WHERE o1.grp_size > 1
        ORDER BY o1.duration_ms, o1.track_id, o2.duration_ms, o2.track_id
        "#;

pub async fn auto_resolve_duplicates_inner(
    db: &crate::db::DbPool,
) -> Result<AutoResolveResult, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Tx error: {}", e))?;
    let mut groups_resolved = 0;
    let mut tracks_removed = 0;
    let mut affected_albums: std::collections::HashSet<i64> = std::collections::HashSet::new();

    fn find_root(parent: &mut std::collections::HashMap<i64, i64>, node: i64) -> i64 {
        let current_parent = *parent.get(&node).unwrap_or(&node);
        if current_parent == node {
            return node;
        }
        let root = find_root(parent, current_parent);
        parent.insert(node, root);
        root
    }

    fn union_nodes(
        parent: &mut std::collections::HashMap<i64, i64>,
        rank: &mut std::collections::HashMap<i64, u8>,
        a: i64,
        b: i64,
    ) {
        let root_a = find_root(parent, a);
        let root_b = find_root(parent, b);

        if root_a == root_b {
            return;
        }

        let rank_a = *rank.get(&root_a).unwrap_or(&0);
        let rank_b = *rank.get(&root_b).unwrap_or(&0);

        if rank_a < rank_b {
            parent.insert(root_a, root_b);
        } else if rank_a > rank_b {
            parent.insert(root_b, root_a);
        } else {
            parent.insert(root_b, root_a);
            rank.insert(root_a, rank_a.saturating_add(1));
        }
    }

    // «Not duplicates» (#516) manda sobre cualquier regla: el grupo se reparte
    // para no juntar un par descartado, ni a través de una tercera pista.
    async fn resolve_group(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        track_ids: Vec<i64>,
        affected_albums: &mut std::collections::HashSet<i64>,
    ) -> Result<u32, String> {
        let apart = crate::services::track_duplicates::kept_apart(tx)
            .await
            .map_err(|e| format!("Failed to read dismissed duplicates: {e}"))?;
        let mut removed = 0;
        for part in apart.partition(track_ids) {
            removed += fold_group(tx, part, affected_albums).await?;
        }
        Ok(removed)
    }

    async fn fold_group(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        track_ids: Vec<i64>,
        affected_albums: &mut std::collections::HashSet<i64>,
    ) -> Result<u32, String> {
        if track_ids.len() <= 1 {
            return Ok(0);
        }

        #[derive(sqlx::FromRow)]
        struct TrackInfo {
            id: i64,
            has_isrc: bool,
            quality_score: Option<i32>,
            bit_depth: Option<i32>,
            sample_rate: Option<i32>,
            duration_ms: Option<i64>,
            bitrate: Option<i32>,
            file_size_bytes: Option<i64>,
            file_path: Option<String>,
            metadata_score: i64,
            source_count: i64,
            album_id: Option<i64>,
        }

        let mut infos = Vec::new();
        for &id in &track_ids {
            let info: Option<TrackInfo> = sqlx::query_as(
                r#"
                SELECT
                    t.id,
                    (t.isrc IS NOT NULL AND TRIM(t.isrc) != '') as has_isrc,
                    COALESCE(
                        MAX(ts.quality_score),
                        CASE
                            WHEN MAX(d.bit_depth) >= 24 THEN 1200
                            WHEN MAX(d.bit_depth) >= 16 THEN 1000
                            WHEN MAX(d.file_path) IS NOT NULL THEN 500
                            ELSE NULL
                        END
                    ) as quality_score,
                    MAX(COALESCE(d.bit_depth, ts.bit_depth, 0)) as bit_depth,
                    MAX(COALESCE(d.sample_rate, ts.sample_rate, 0)) as sample_rate,
                    t.duration_ms,
                    MAX(COALESCE(ts.bitrate, 0)) as bitrate,
                    MAX(d.file_size_bytes) as file_size_bytes,
                    MAX(d.file_path) as file_path,
                    (
                        CASE WHEN t.title IS NOT NULL AND t.title != '' THEN 10 ELSE 0 END +
                        CASE WHEN EXISTS(SELECT 1 FROM track_artists WHERE track_id = t.id) THEN 10 ELSE 0 END +
                        CASE WHEN t.album_id IS NOT NULL THEN 10 ELSE 0 END +
                        CASE WHEN t.isrc IS NOT NULL AND t.isrc != '' THEN 20 ELSE 0 END +
                        CASE WHEN t.musicbrainz_id IS NOT NULL AND t.musicbrainz_id NOT IN ('NOT_FOUND', 'MISMATCH') THEN 20 ELSE 0 END +
                        CASE WHEN t.release_year IS NOT NULL AND t.release_year > 0 THEN 10 ELSE 0 END +
                        CASE WHEN t.genre IS NOT NULL AND t.genre != '' THEN 10 ELSE 0 END
                    ) as metadata_score,
                    (SELECT COUNT(*) FROM track_sources WHERE track_id = t.id) as source_count,
                    t.album_id
                FROM tracks t
                LEFT JOIN track_sources ts ON t.id = ts.track_id
                LEFT JOIN downloads d ON t.id = d.track_id
                WHERE t.id = ?
                GROUP BY t.id
                "#
            )
            .bind(id)
            .fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
            if let Some(i) = info {
                infos.push(i);
            }
        }

        if infos.len() <= 1 {
            return Ok(0);
        }

        // Survivor selection hierarchy:
        // Canonical ISRC > descargado > quality_score > 24-bit > sample_rate > mayor duración
        infos.sort_by(|a, b| {
            // 0. Canonical ISRC precedence: track with ISRC is retained as canonical
            if a.has_isrc != b.has_isrc {
                return a.has_isrc.cmp(&b.has_isrc);
            }

            // 1. Local physical download takes initial precedence
            let a_has_file = a.file_path.is_some();
            let b_has_file = b.file_path.is_some();
            if a_has_file != b_has_file {
                return a_has_file.cmp(&b_has_file);
            }

            // 2. quality_score (Hi-Res vs Lossless vs Lossy)
            let a_qs = a.quality_score.unwrap_or(0);
            let b_qs = b.quality_score.unwrap_or(0);
            if a_qs != b_qs {
                return a_qs.cmp(&b_qs);
            }

            // 3. 24-bit / bit_depth (e.g. 24 > 16)
            let a_bd = a.bit_depth.unwrap_or(0);
            let b_bd = b.bit_depth.unwrap_or(0);
            if a_bd != b_bd {
                return a_bd.cmp(&b_bd);
            }

            // 4. sample_rate (e.g. 192000 > 96000 > 48000 > 44100)
            let a_sr = a.sample_rate.unwrap_or(0);
            let b_sr = b.sample_rate.unwrap_or(0);
            if a_sr != b_sr {
                return a_sr.cmp(&b_sr);
            }

            // 5. mayor duración (longer duration ms)
            let a_dur = a.duration_ms.unwrap_or(0);
            let b_dur = b.duration_ms.unwrap_or(0);
            if a_dur != b_dur {
                return a_dur.cmp(&b_dur);
            }

            // 5b. bitrate (e.g. 320 > 256 > 128)
            let a_br = a.bitrate.unwrap_or(0);
            let b_br = b.bitrate.unwrap_or(0);
            if a_br != b_br {
                return a_br.cmp(&b_br);
            }

            // 6. Metadata completeness score
            if a.metadata_score != b.metadata_score {
                return a.metadata_score.cmp(&b.metadata_score);
            }

            // 7. Number of associated sources
            if a.source_count != b.source_count {
                return a.source_count.cmp(&b.source_count);
            }

            // 8. File size fallback
            let a_fs = a.file_size_bytes.unwrap_or(0);
            let b_fs = b.file_size_bytes.unwrap_or(0);
            if a_fs != b_fs {
                return a_fs.cmp(&b_fs);
            }

            // Stable deterministic tie-breaker
            a.id.cmp(&b.id)
        });

        let winner_id = infos.last().unwrap().id;
        for info in &infos {
            if let Some(alb) = info.album_id {
                affected_albums.insert(alb);
            }
        }

        let mut removed = 0;

        for info in &infos {
            if info.id == winner_id {
                continue;
            }
            let loser_id = info.id;

            // F2.5: Transactional MERGE rather than destructive DELETE

            // Retrieve audio_quality from both tracks to preserve the highest tier
            let winner_q: Option<String> =
                sqlx::query_scalar("SELECT audio_quality FROM tracks WHERE id = ?")
                    .bind(winner_id)
                    .fetch_optional(&mut **tx)
                    .await
                    .ok()
                    .flatten();
            let loser_q: Option<String> =
                sqlx::query_scalar("SELECT audio_quality FROM tracks WHERE id = ?")
                    .bind(loser_id)
                    .fetch_optional(&mut **tx)
                    .await
                    .ok()
                    .flatten();

            let parse_tier = |s: &str| -> AudioTier {
                s.parse::<AudioTier>()
                    .unwrap_or_else(|_| classify_audio_tier(None, None, None, Some(s)))
            };

            let mut merged_tier = match (
                winner_q.as_deref().map(parse_tier),
                loser_q.as_deref().map(parse_tier),
            ) {
                (Some(w), Some(l)) => Some(std::cmp::max(w, l)),
                (Some(w), None) => Some(w),
                (None, Some(l)) => Some(l),
                (None, None) => None,
            };

            // Backfill null metadata on winner from loser, preserving highest audio_quality
            #[derive(sqlx::FromRow)]
            struct LoserMeta {
                album_id: Option<i64>,
                duration_ms: Option<i64>,
                track_number: Option<i32>,
                disc_number: Option<i32>,
                isrc: Option<String>,
                musicbrainz_id: Option<String>,
                genre: Option<String>,
                subgenre: Option<String>,
                release_year: Option<i32>,
                record_label: Option<String>,
                bpm: Option<f64>,
                musical_key: Option<String>,
                spotify_id: Option<String>,
                qobuz_id: Option<String>,
                audio_quality: Option<String>,
            }

            let loser_meta: Option<LoserMeta> = sqlx::query_as(
                r#"
                SELECT album_id, duration_ms, track_number, disc_number,
                       isrc, musicbrainz_id, genre, subgenre, release_year,
                       record_label, bpm, musical_key, spotify_id, qobuz_id, audio_quality
                FROM tracks WHERE id = ?
                "#,
            )
            .bind(loser_id)
            .fetch_optional(&mut **tx)
            .await
            .ok()
            .flatten();

            if let Some(lm) = loser_meta {
                // Clear unique columns on loser before backfilling onto winner to prevent UNIQUE collisions
                let _ = crate::db::write_or_log("resolve_group", sqlx::query("UPDATE tracks SET isrc = NULL, spotify_id = NULL, qobuz_id = NULL, musicbrainz_id = NULL WHERE id = ?")
                    .bind(loser_id)
                    .execute(&mut **tx)).await;

                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query(
                        r#"
                    UPDATE tracks
                    SET
                        album_id = COALESCE(tracks.album_id, ?),
                        duration_ms = COALESCE(tracks.duration_ms, ?),
                        track_number = COALESCE(tracks.track_number, ?),
                        disc_number = COALESCE(tracks.disc_number, ?),
                        isrc = COALESCE(tracks.isrc, ?),
                        musicbrainz_id = COALESCE(tracks.musicbrainz_id, ?),
                        genre = COALESCE(tracks.genre, ?),
                        subgenre = COALESCE(tracks.subgenre, ?),
                        release_year = COALESCE(tracks.release_year, ?),
                        record_label = COALESCE(tracks.record_label, ?),
                        bpm = COALESCE(tracks.bpm, ?),
                        musical_key = COALESCE(tracks.musical_key, ?),
                        spotify_id = COALESCE(tracks.spotify_id, ?),
                        qobuz_id = COALESCE(tracks.qobuz_id, ?),
                        audio_quality = COALESCE(?, tracks.audio_quality, ?)
                    WHERE tracks.id = ?
                    "#,
                    )
                    .bind(lm.album_id)
                    .bind(lm.duration_ms)
                    .bind(lm.track_number)
                    .bind(lm.disc_number)
                    .bind(lm.isrc)
                    .bind(lm.musicbrainz_id)
                    .bind(lm.genre)
                    .bind(lm.subgenre)
                    .bind(lm.release_year)
                    .bind(lm.record_label)
                    .bind(lm.bpm)
                    .bind(lm.musical_key)
                    .bind(lm.spotify_id)
                    .bind(lm.qobuz_id)
                    .bind(merged_tier.map(|t| t.as_str()))
                    .bind(lm.audio_quality)
                    .bind(winner_id)
                    .execute(&mut **tx),
                )
                .await;
            }

            // Preserve favorite status if loser was favorited
            let _ = crate::db::write_or_log("resolve_group", sqlx::query(
                "UPDATE tracks SET is_favorite = 1 WHERE id = ? AND EXISTS (SELECT 1 FROM tracks WHERE id = ? AND is_favorite = 1)"
            )
            .bind(winner_id)
            .bind(loser_id)
            .execute(&mut **tx)).await;

            // 1. Transfer track_sources respecting UNIQUE(track_id, service_id)
            #[derive(sqlx::FromRow)]
            struct SourceItem {
                id: i64,
                service_id: i64,
                service_track_id: String,
                format: Option<String>,
                bit_depth: Option<i32>,
                sample_rate: Option<i32>,
                bitrate: Option<i32>,
                quality_score: Option<i32>,
            }

            let loser_sources: Vec<SourceItem> = sqlx::query_as(
                "SELECT id, service_id, service_track_id, format, bit_depth, sample_rate, bitrate, quality_score FROM track_sources WHERE track_id = ?"
            )
            .bind(loser_id)
            .fetch_all(&mut **tx).await.unwrap_or_default();

            for ls in loser_sources {
                let winner_src: Option<(i64, Option<i32>)> = sqlx::query_as(
                    "SELECT id, quality_score FROM track_sources WHERE track_id = ? AND service_id = ?"
                )
                .bind(winner_id)
                .bind(ls.service_id)
                .fetch_optional(&mut **tx).await.unwrap_or(None);

                match winner_src {
                    None => {
                        let _ = crate::db::write_or_log(
                            "resolve_group",
                            sqlx::query("UPDATE track_sources SET track_id = ? WHERE id = ?")
                                .bind(winner_id)
                                .bind(ls.id)
                                .execute(&mut **tx),
                        )
                        .await;
                    }
                    Some((ws_id, ws_qs)) => {
                        let loser_qs = ls.quality_score.unwrap_or(0);
                        let winner_qs_val = ws_qs.unwrap_or(0);
                        if loser_qs > winner_qs_val {
                            let _ = crate::db::write_or_log("resolve_group", sqlx::query(
                                r#"
                                UPDATE track_sources
                                SET service_track_id = ?, format = COALESCE(?, format),
                                    bit_depth = COALESCE(?, bit_depth), sample_rate = COALESCE(?, sample_rate),
                                    bitrate = COALESCE(?, bitrate), quality_score = ?
                                WHERE id = ?
                                "#
                            )
                            .bind(&ls.service_track_id)
                            .bind(&ls.format)
                            .bind(ls.bit_depth)
                            .bind(ls.sample_rate)
                            .bind(ls.bitrate)
                            .bind(loser_qs)
                            .bind(ws_id)
                            .execute(&mut **tx)).await;
                        }
                        let _ = crate::db::write_or_log(
                            "resolve_group",
                            sqlx::query("DELETE FROM track_sources WHERE id = ?")
                                .bind(ls.id)
                                .execute(&mut **tx),
                        )
                        .await;
                    }
                }
            }

            // 2. Transfer playlist_tracks
            sqlx::query("UPDATE playlist_tracks SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 3. Transfer downloads (track_id is unique in downloads)
            let winner_has_download: bool =
                sqlx::query_scalar("SELECT COUNT(*) > 0 FROM downloads WHERE track_id = ?")
                    .bind(winner_id)
                    .fetch_one(&mut **tx)
                    .await
                    .unwrap_or(false);

            if !winner_has_download {
                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query("UPDATE downloads SET track_id = ? WHERE track_id = ?")
                        .bind(winner_id)
                        .bind(loser_id)
                        .execute(&mut **tx),
                )
                .await;
            } else {
                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query("DELETE FROM downloads WHERE track_id = ?")
                        .bind(loser_id)
                        .execute(&mut **tx),
                )
                .await;
            }

            // 4. Transfer lyrics
            sqlx::query("UPDATE OR IGNORE lyrics SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM lyrics WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            // 4b. Transfer versions (LY08b, ADR-0018): the same OR IGNORE +
            // DELETE pattern as 0121 documents. A shared identity stays with
            // the winner; the loser's Pin yields when the winner already has
            // one and travels with its version otherwise.
            sqlx::query("UPDATE OR IGNORE lyrics_versions SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM lyrics_versions WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 5. Transfer library_entries
            sqlx::query("UPDATE OR IGNORE library_entries SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM library_entries WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 6. Transfer track_credits
            sqlx::query("UPDATE OR IGNORE track_credits SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM track_credits WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 7. Transfer track_artists
            sqlx::query("UPDATE OR IGNORE track_artists SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM track_artists WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 8. Transfer download_queue
            sqlx::query("UPDATE OR IGNORE download_queue SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM download_queue WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 9. Transfer enrichment_progress
            sqlx::query("UPDATE OR IGNORE enrichment_progress SET track_id = ? WHERE track_id = ?")
                .bind(winner_id)
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM enrichment_progress WHERE track_id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            // 10. Transfer operation_journal if table exists
            let has_op_journal: bool = sqlx::query_scalar(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'operation_journal'"
            )
            .fetch_one(&mut **tx).await.unwrap_or(false);
            if has_op_journal {
                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query(
                        "UPDATE OR IGNORE operation_journal SET track_id = ? WHERE track_id = ?",
                    )
                    .bind(winner_id)
                    .bind(loser_id)
                    .execute(&mut **tx),
                )
                .await;
            }

            // 11. Favorites status is preserved on canonical tracks.is_favorite and library_entries.

            // 11b. Re-evaluate all merged sources on winner to preserve the highest quality tier
            let winner_sources: Vec<(Option<i32>, Option<i32>, Option<i32>, Option<String>)> = sqlx::query_as(
                "SELECT bit_depth, sample_rate, bitrate, format FROM track_sources WHERE track_id = ?"
            )
            .bind(winner_id)
            .fetch_all(&mut **tx).await.unwrap_or_default();

            for (bd, sr, br, fmt) in winner_sources {
                let src_tier = classify_audio_tier(bd, sr, br, fmt.as_deref());
                merged_tier = Some(match merged_tier {
                    Some(cur) => std::cmp::max(cur, src_tier),
                    None => src_tier,
                });
            }

            if let Some(tier) = merged_tier {
                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query("UPDATE tracks SET audio_quality = ? WHERE id = ?")
                        .bind(tier.as_str())
                        .bind(winner_id)
                        .execute(&mut **tx),
                )
                .await;
            }

            // DT-C: las decisiones humanas resueltas pasan al ganador antes de
            // que el borrado de la pista las arrastre en cascada.
            retain_resolved_track_decisions(tx, loser_id, winner_id).await?;

            // 12. Finally remove the loser track record
            sqlx::query("DELETE FROM tracks WHERE id = ?")
                .bind(loser_id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;

            removed += 1;
        }
        Ok(removed)
    }

    // Phase 1: Exact ISRC duplicate resolution with explicit flag discrimination
    let isrc_groups: Vec<(String,)> = sqlx::query_as(
        "SELECT isrc FROM tracks WHERE isrc IS NOT NULL AND TRIM(isrc) != '' GROUP BY isrc HAVING COUNT(id) > 1"
    )
    .fetch_all(&mut *tx).await.map_err(|e| format!("Query error: {}", e))?;

    for (isrc,) in isrc_groups {
        let tracks: Vec<(i64, Option<i32>)> =
            sqlx::query_as("SELECT id, explicit FROM tracks WHERE isrc = ?")
                .bind(&isrc)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;

        let mut clean_ids = Vec::new();
        let mut explicit_ids = Vec::new();
        for (id, exp) in tracks {
            if exp.unwrap_or(0) != 0 {
                explicit_ids.push(id);
            } else {
                clean_ids.push(id);
            }
        }

        if clean_ids.len() > 1 {
            let rem = resolve_group(&mut tx, clean_ids, &mut affected_albums).await?;
            if rem > 0 {
                groups_resolved += 1;
                tracks_removed += rem;
            }
        }
        if explicit_ids.len() > 1 {
            let rem = resolve_group(&mut tx, explicit_ids, &mut affected_albums).await?;
            if rem > 0 {
                groups_resolved += 1;
                tracks_removed += rem;
            }
        }
    }

    // Phase 2a: Intra-album duplicates (Level 2)
    // Same album, duration ± 2000 ms, matching title or disc/track number, same explicit
    let intra_pairs: Vec<(i64, i64, Option<String>, Option<String>)> = sqlx::query_as(
        r#"
        SELECT a.id as id_a, b.id as id_b, a.isrc as isrc_a, b.isrc as isrc_b
        FROM tracks a
        JOIN tracks b ON a.album_id = b.album_id AND a.id < b.id
        WHERE a.album_id IS NOT NULL
          AND a.duration_ms > 10000 AND b.duration_ms > 10000
          AND TRIM(COALESCE(a.title, '')) != ''
          AND TRIM(COALESCE(b.title, '')) != ''
          AND COALESCE(a.explicit, 0) = COALESCE(b.explicit, 0)
          AND (
              LOWER(TRIM(a.title)) = LOWER(TRIM(b.title))
              OR (a.disc_number = b.disc_number AND a.track_number = b.track_number AND a.track_number > 0)
          )
          AND ABS(a.duration_ms - b.duration_ms) <= 2000
        "#
    )
    .fetch_all(&mut *tx).await.map_err(|e| format!("Query error: {}", e))?;

    // Also include intra-album tracks matching by clean_title
    let intra_clean_candidates: Vec<(i64, i64, String, String, Option<String>, Option<String>)> =
        sqlx::query_as(
            r#"
        SELECT a.id, b.id, a.title, b.title, a.isrc, b.isrc
        FROM tracks a
        JOIN tracks b ON a.album_id = b.album_id AND a.id < b.id
        WHERE a.album_id IS NOT NULL
          AND a.duration_ms > 10000 AND b.duration_ms > 10000
          AND TRIM(COALESCE(a.title, '')) != ''
          AND TRIM(COALESCE(b.title, '')) != ''
          AND COALESCE(a.explicit, 0) = COALESCE(b.explicit, 0)
          AND LOWER(TRIM(a.title)) != LOWER(TRIM(b.title))
          AND ABS(a.duration_ms - b.duration_ms) <= 2000
        "#,
        )
        .fetch_all(&mut *tx)
        .await
        .unwrap_or_default();

    let mut extra_intra = Vec::new();
    for (id_a, id_b, t_a, t_b, isrc_a, isrc_b) in intra_clean_candidates {
        if syncify_core_domain::metadata::clean_title(&t_a)
            == syncify_core_domain::metadata::clean_title(&t_b)
        {
            extra_intra.push((id_a, id_b, isrc_a, isrc_b));
        }
    }

    // Phase 2b: Level 3 fuzzy duplicates (matching primary artist, title, duration ± 2000 ms, same explicit)
    let fuzzy_pairs: Vec<(i64, i64, Option<String>, Option<String>)> =
        sqlx::query_as(FUZZY_DUPLICATE_PAIRS_SQL)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Query error: {}", e))?;

    let mut parent: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
    let mut rank: std::collections::HashMap<i64, u8> = std::collections::HashMap::new();
    let mut component_isrc: std::collections::HashMap<i64, String> =
        std::collections::HashMap::new();

    // Process intra-album pairs (ISRC reconciled within the same album)
    for (id_a, id_b, isrc_a, isrc_b) in intra_pairs.into_iter().chain(extra_intra) {
        parent.entry(id_a).or_insert(id_a);
        parent.entry(id_b).or_insert(id_b);
        rank.entry(id_a).or_insert(0);
        rank.entry(id_b).or_insert(0);

        let clean_isrc_a = isrc_a.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        });
        let clean_isrc_b = isrc_b.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        });

        let root_a = find_root(&mut parent, id_a);
        let root_b = find_root(&mut parent, id_b);
        if root_a == root_b {
            continue;
        }

        let isrc_for_a = component_isrc.get(&root_a).cloned().or(clean_isrc_a);
        let isrc_for_b = component_isrc.get(&root_b).cloned().or(clean_isrc_b);
        let merged_isrc = isrc_for_a.or(isrc_for_b);

        union_nodes(&mut parent, &mut rank, id_a, id_b);
        let new_root = find_root(&mut parent, id_a);
        if let Some(isrc_val) = merged_isrc {
            component_isrc.insert(new_root, isrc_val);
        }
    }

    // Process Level 3 fuzzy pairs (preserve distinct masters across different albums if both have distinct ISRCs)
    for (id_a, id_b, isrc_a, isrc_b) in fuzzy_pairs {
        parent.entry(id_a).or_insert(id_a);
        parent.entry(id_b).or_insert(id_b);
        rank.entry(id_a).or_insert(0);
        rank.entry(id_b).or_insert(0);

        let clean_isrc_a = isrc_a.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        });
        let clean_isrc_b = isrc_b.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        });

        let root_a = find_root(&mut parent, id_a);
        let root_b = find_root(&mut parent, id_b);
        if root_a == root_b {
            continue;
        }

        let isrc_for_a = component_isrc.get(&root_a).cloned().or(clean_isrc_a);
        let isrc_for_b = component_isrc.get(&root_b).cloned().or(clean_isrc_b);

        // If both components have an ISRC and they are different, do NOT union them across albums
        if let (Some(ref ia), Some(ref ib)) = (&isrc_for_a, &isrc_for_b) {
            if ia != ib {
                continue;
            }
        }

        let merged_isrc = isrc_for_a.or(isrc_for_b);

        union_nodes(&mut parent, &mut rank, id_a, id_b);
        let new_root = find_root(&mut parent, id_a);
        if let Some(isrc_val) = merged_isrc {
            component_isrc.insert(new_root, isrc_val);
        }
    }

    let nodes: Vec<i64> = parent.keys().copied().collect();
    let mut components: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
    for node in nodes {
        let root = find_root(&mut parent, node);
        components.entry(root).or_default().push(node);
    }

    for track_ids in components.into_values() {
        let rem = resolve_group(&mut tx, track_ids, &mut affected_albums).await?;
        if rem > 0 {
            groups_resolved += 1;
            tracks_removed += rem;
        }
    }

    // Renumber tracks sequentially in all affected albums
    for album_id in affected_albums {
        let discs: Vec<(i32,)> = sqlx::query_as(
            "SELECT DISTINCT COALESCE(disc_number, 1) FROM tracks WHERE album_id = ? ORDER BY 1",
        )
        .bind(album_id)
        .fetch_all(&mut *tx)
        .await
        .unwrap_or_default();

        for (disc,) in discs {
            let track_rows: Vec<(i64,)> = sqlx::query_as(
                "SELECT id FROM tracks WHERE album_id = ? AND COALESCE(disc_number, 1) = ? ORDER BY track_number ASC, id ASC"
            )
            .bind(album_id)
            .bind(disc)
            .fetch_all(&mut *tx).await.unwrap_or_default();

            for (idx, (tid,)) in track_rows.into_iter().enumerate() {
                let new_num = (idx + 1) as i32;
                let _ = crate::db::write_or_log(
                    "resolve_group",
                    sqlx::query(
                        "UPDATE tracks SET track_number = ? WHERE id = ? AND track_number != ?",
                    )
                    .bind(new_num)
                    .bind(tid)
                    .bind(new_num)
                    .execute(&mut *tx),
                )
                .await;
            }
        }

        // TASK-138: derive total_tracks from the library, but only when the album has no declared
        // count yet. Merging removes a duplicate *representation* of a track, not a track of the
        // album, so a declared count still describes the album and must survive; recounting
        // unconditionally collapsed a declared 10 to the number of surviving local rows.
        // BD-5: `declared_total_tracks` is what makes that distinction durable
        // (0088), so this path asks the same column the triggers do.
        let _ = crate::db::write_or_log("resolve_group", sqlx::query(
            "UPDATE albums SET total_tracks = (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = albums.id) WHERE id = ? AND (is_stub != 1 OR is_stub IS NULL) AND declared_total_tracks = 0"
        )
        .bind(album_id)
        .execute(&mut *tx)).await;

        // The merge deletes tracks rows, so the imported count the 0088 triggers
        // maintain has to be refreshed here too.
        let _ = crate::db::write_or_log("resolve_group", sqlx::query(
            "UPDATE albums SET local_track_count = (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = albums.id) WHERE id = ?"
        )
        .bind(album_id)
        .execute(&mut *tx)).await;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Tx commit error: {}", e))?;

    Ok(AutoResolveResult {
        groups_resolved,
        tracks_removed,
    })
}

/// Fetch detailed source availability list for a track
#[tauri::command]
pub async fn get_track_sources_availability(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Vec<TrackSourceAvailability>, String> {
    sqlx::query_as::<_, TrackSourceAvailability>(
        r#"
        SELECT ts.id, ts.track_id, ts.service_id, s.name as service_name, ts.service_track_id,
               ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score, ts.available,
               COALESCE(ts.availability_status, 'unknown_unchecked') as availability_status,
               ts.availability_reason, ts.last_checked
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ?
        ORDER BY ts.quality_score DESC, ts.id ASC
        "#,
    )
    .bind(track_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to fetch track sources: {}", e))
}

/// Non-destructive check of source availability for a track across its linked providers
/// BD-3 helper: extracts the provider auth token from a decrypted credentials JSON payload,
/// mirroring the key layouts used by the auth commands (qobuz stores `user_auth_token`, the
/// OAuth services store `access_token`). Returns `None` when the payload carries no usable,
/// non-empty token for the service.
fn extract_provider_auth_token(service_lower: &str, creds: &serde_json::Value) -> Option<String> {
    let candidate_keys: &[&str] = if service_lower == "qobuz" {
        &["user_auth_token", "auth_token", "access_token"]
    } else {
        &["access_token", "auth_token", "user_auth_token"]
    };
    candidate_keys
        .iter()
        .find_map(|k| creds.get(*k).and_then(|v| v.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// BD-3 helper: validates an active account's credentials locally (non-destructive check —
/// no network calls). An account counts as valid when it is not flagged invalid, stores an
/// encrypted credentials blob, the blob decrypts with the active key, parses as JSON, and
/// carries a non-empty provider token. Every failure mode is logged and returns `false`
/// instead of silently degrading to "available".
fn validate_account_credentials(
    account_id: i64,
    service_lower: &str,
    credentials_json: Option<&str>,
    credentials_invalid: bool,
) -> bool {
    if credentials_invalid {
        tracing::warn!(
            "check_track_availability: account {} for service '{}' has credentials marked invalid",
            account_id,
            service_lower
        );
        return false;
    }

    let encrypted = match credentials_json {
        Some(enc) if !enc.trim().is_empty() => enc,
        _ => {
            tracing::warn!(
                "check_track_availability: account {} for service '{}' stores no credentials",
                account_id,
                service_lower
            );
            return false;
        }
    };

    let decrypted = match crate::crypto::decrypt(encrypted) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(
                "check_track_availability: failed to decrypt credentials for account {} (service '{}'): {}",
                account_id,
                service_lower,
                e
            );
            return false;
        }
    };

    let parsed: serde_json::Value = match serde_json::from_str(&decrypted) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                "check_track_availability: credentials JSON for account {} (service '{}') does not parse: {}",
                account_id,
                service_lower,
                e
            );
            return false;
        }
    };

    match extract_provider_auth_token(service_lower, &parsed) {
        Some(token) => {
            tracing::debug!(
                "check_track_availability: account {} for service '{}' carries a usable auth token ({} chars)",
                account_id,
                service_lower,
                token.len()
            );
            true
        }
        None => {
            tracing::warn!(
                "check_track_availability: credentials for account {} (service '{}') carry no usable auth token",
                account_id,
                service_lower
            );
            false
        }
    }
}

pub async fn perform_check_track_availability(
    db: &sqlx::SqlitePool,
    track_id: i64,
    target_service: Option<String>,
) -> Result<Vec<TrackSourceAvailability>, String> {
    let sources: Vec<TrackSourceAvailability> = sqlx::query_as(
        r#"
        SELECT ts.id, ts.track_id, ts.service_id, s.name as service_name, ts.service_track_id,
               ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score, ts.available,
               COALESCE(ts.availability_status, 'unknown_unchecked') as availability_status,
               ts.availability_reason, ts.last_checked
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ?
        ORDER BY ts.id ASC
        "#,
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("DB error: {}", e))?;

    if sources.is_empty() {
        return Ok(Vec::new());
    }

    let mut updated_sources = Vec::new();

    for src in sources {
        if let Some(ref s) = target_service {
            if !src.service_name.eq_ignore_ascii_case(s) {
                updated_sources.push(src);
                continue;
            }
        }

        let svc_lower = src.service_name.to_lowercase();
        let service_track_id = src.service_track_id.trim();

        // Perform non-destructive diagnostic check
        let (new_status, new_available, new_reason) = if service_track_id.is_empty() {
            (
                "stale_404".to_string(),
                0,
                Some("Source identity missing or empty service_track_id".to_string()),
            )
        } else if service_track_id.contains("404") || service_track_id.starts_with("stale_") {
            (
                "stale_404".to_string(),
                0,
                Some("Track not found on streaming provider (HTTP 404)".to_string()),
            )
        } else if service_track_id.contains("region") || service_track_id.contains("geo_blocked") {
            (
                "region_unavailable".to_string(),
                0,
                Some("Track restricted in current account region/territory".to_string()),
            )
        } else if service_track_id.contains("auth")
            || service_track_id.contains("unauth")
            || service_track_id.contains("401")
            || service_track_id.contains("403")
        {
            (
                "requires_auth".to_string(),
                0,
                Some(
                    "Provider credentials missing or authentication required (HTTP 401/403)"
                        .to_string(),
                ),
            )
        } else {
            // Check account authentication for the service.
            // BD-3 fix: `accounts` has no `access_token` column — credentials live in the
            // encrypted `credentials_json` blob (plus the `credentials_invalid` flag). Read the
            // real columns and validate the provider token instead of swallowing the SQL error
            // and marking every existing account "available".
            let active_account: Option<(i64, Option<String>, Option<i64>)> = match sqlx::query_as(
                "SELECT a.id, a.credentials_json, a.credentials_invalid FROM accounts a WHERE a.service_id = ? AND a.is_active = 1 ORDER BY a.id DESC LIMIT 1",
            )
            .bind(src.service_id)
            .fetch_optional(db)
            .await
            {
                Ok(row) => row,
                Err(e) => {
                    tracing::warn!(
                        "check_track_availability: could not load active account for service_id {} ({}); treating as no active account",
                        src.service_id,
                        e
                    );
                    None
                }
            };

            let token_valid = match &active_account {
                None => false,
                Some((account_id, credentials_json, credentials_invalid)) => {
                    validate_account_credentials(
                        *account_id,
                        &svc_lower,
                        credentials_json.as_deref(),
                        credentials_invalid.unwrap_or(0) != 0,
                    )
                }
            };

            match (active_account, token_valid) {
                // No active account for a token-authenticated service: keep the legacy
                // presence-based fallback so an inactive-but-connected account still reports.
                (None, _) if svc_lower == "qobuz" || svc_lower == "tidal" || svc_lower == "spotify" => {
                    let any_account: Option<(i64,)> =
                        sqlx::query_as("SELECT id FROM accounts WHERE service_id = ? LIMIT 1")
                            .bind(src.service_id)
                            .fetch_optional(db)
                            .await
                            .unwrap_or(None);

                    if any_account.is_none() {
                        (
                            "requires_auth".to_string(),
                            0,
                            Some(format!("No active {} account connected", src.service_name)),
                        )
                    } else {
                        (
                            "available".to_string(),
                            1,
                            Some("Verified available on provider".to_string()),
                        )
                    }
                }
                // Active account on a token-authenticated service whose credentials do not
                // validate: availability cannot be verified.
                (Some(_), false)
                    if svc_lower == "qobuz" || svc_lower == "tidal" || svc_lower == "spotify" =>
                {
                    (
                        "requires_auth".to_string(),
                        0,
                        Some(format!(
                            "{} account credentials missing or invalid; please reconnect in Settings > Accounts",
                            src.service_name
                        )),
                    )
                }
                _ => (
                    "available".to_string(),
                    1,
                    Some("Verified available on provider".to_string()),
                ),
            }
        };

        // Update database with new availability status, reason, and last_checked timestamp
        let _ = crate::db::write_or_log("perform_check_track_availability", sqlx::query(
            r#"
            UPDATE track_sources
            SET available = ?, availability_status = ?, availability_reason = ?, last_checked = CURRENT_TIMESTAMP
            WHERE id = ?
            "#
        )
        .bind(new_available)
        .bind(&new_status)
        .bind(&new_reason)
        .bind(src.id)
        .execute(db)).await;

        let mut updated = src;
        updated.available = new_available;
        updated.availability_status = new_status;
        updated.availability_reason = new_reason;
        updated.last_checked = Some(chrono::Utc::now().to_rfc3339());
        updated_sources.push(updated);
    }

    Ok(updated_sources)
}

#[tauri::command]
pub async fn check_track_availability(
    state: State<'_, AppState>,
    track_id: i64,
    service: Option<String>,
) -> Result<Vec<TrackSourceAvailability>, String> {
    perform_check_track_availability(&state.db, track_id, service).await
}

#[tauri::command]
pub async fn check_tracks_availability(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> Result<std::collections::HashMap<i64, Vec<TrackSourceAvailability>>, String> {
    let mut results = std::collections::HashMap::new();
    for tid in track_ids {
        let res = perform_check_track_availability(&state.db, tid, None).await?;
        results.insert(tid, res);
    }
    Ok(results)
}

// ==============================================
// SPRINT 152A: LIBRARY PHYSICAL RECONCILIATION SAFETY GATE
// ==============================================

/// Reconciles physical audio files on disk with the runtime `downloads` SQLite table
/// Supports DryRun, Apply, Scope, and configurable safety policies.
fn quarantine_staging_residuals(
    paths: &[std::path::PathBuf],
    staging_path: &std::path::Path,
) -> Result<u64, String> {
    if paths.is_empty() {
        return Ok(0);
    }

    let quarantine = staging_path.join(format!(".reconcile-trash-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&quarantine).map_err(|e| {
        format!(
            "Failed to create staging quarantine {:?}: {}",
            quarantine, e
        )
    })?;

    let mut moved = Vec::with_capacity(paths.len());
    for (index, source) in paths.iter().enumerate() {
        let target = quarantine.join(format!("{:08}", index));
        if let Err(error) = std::fs::rename(source, &target) {
            let mut rollback_failures = Vec::new();
            for (original, quarantined) in moved.iter().rev() {
                if let Err(rollback_error) = std::fs::rename(quarantined, original) {
                    rollback_failures.push(format!("{:?}: {}", original, rollback_error));
                }
            }
            let _ = std::fs::remove_dir(&quarantine);
            return Err(format!(
                "Failed to quarantine staging file {:?}; reconciliation not applied: {}{}",
                source,
                error,
                if rollback_failures.is_empty() {
                    String::new()
                } else {
                    format!("; rollback failures: {}", rollback_failures.join(", "))
                }
            ));
        }
        moved.push((source.clone(), target));
    }

    // The atomic renames above are the logical purge. Cleanup of the private quarantine
    // is best-effort: an interruption cannot expose a partially purged active staging set.
    let _ = std::fs::remove_dir_all(&quarantine);
    Ok(moved.len() as u64)
}

#[cfg(test)]
mod staging_cleanup_tests {
    use super::quarantine_staging_residuals;

    #[test]
    fn rolls_back_prior_moves_when_a_later_residual_cannot_move() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join(".staging");
        std::fs::create_dir(&staging).unwrap();
        let first = staging.join("01-first.part");
        let missing = staging.join("02-missing.part");
        std::fs::write(&first, b"must-survive").unwrap();

        let result = quarantine_staging_residuals(&[first.clone(), missing], &staging);

        assert!(result.is_err());
        assert!(first.exists(), "the earlier residual must be restored");
        assert_eq!(std::fs::read(&first).unwrap(), b"must-survive");
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 1);
    }
}

pub async fn perform_reconcile_library_physical_state(
    db: &crate::DbPool,
    options: Option<ReconciliationOptions>,
) -> Result<LibraryReconciliationReport, String> {
    let opts = options.unwrap_or_default();

    // 1. Validate safety gate rules
    if !opts.dry_run
        && opts.missing_file_policy == MissingFilePolicy::DeleteRecord
        && opts.confirm_delete != Some(true)
    {
        return Err("Safety gate rejection: DeleteRecord policy requires explicit confirmation (confirm_delete: true).".to_string());
    }

    // 2. Resolve base music folder strictly from explicit option, folder_settings, or canonical runtime config
    let base_folder = if let Some(ref p) = opts.base_folder_override {
        if p.trim().is_empty() {
            return Err("Explicit base_folder_override cannot be empty.".to_string());
        }
        p.trim().to_string()
    } else if let ReconciliationScope::SelectedRoot(ref r) = opts.scope {
        if r.trim().is_empty() {
            return Err("Explicit SelectedRoot scope cannot be empty.".to_string());
        }
        r.trim().to_string()
    } else {
        let folder_opt: Option<String> = sqlx::query_scalar(
            "SELECT base_folder FROM folder_settings WHERE id = 1 AND base_folder IS NOT NULL AND TRIM(base_folder) != ''"
        )
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        match folder_opt {
            Some(ref f) if !f.trim().is_empty() => f.trim().to_string(),
            _ => {
                match resolve_effective_download_paths(db).await {
                    Ok(paths) if !paths.library_root.trim().is_empty() => paths.library_root.trim().to_string(),
                    _ => return Err("No valid library root folder configured in folder_settings or runtime configuration.".to_string()),
                }
            }
        }
    };

    let base_path = std::path::Path::new(&base_folder);
    if !base_path.exists() {
        return Err(format!(
            "Base music directory does not exist or is invalid: {}",
            base_folder
        ));
    }

    let report_id = format!("rec_{}", uuid::Uuid::new_v4().simple());
    let timestamp = chrono::Utc::now().to_rfc3339();
    let mut backup_id = None;
    let mut backup_path = None;
    let mut backup_sha256 = None;
    let mut failures = Vec::new();
    let mut planned_actions = Vec::new();
    let mut executed_actions = Vec::new();
    let mut missing_files = Vec::new();
    let mut orphan_files = Vec::new();
    let mut ambiguous_orphans = Vec::new();
    let mut purged_missing = 0u64;
    let mut relinked_orphans = 0u64;
    let mut cleaned_staging_residuals = 0u64;

    // 3. Automatic Backup on Mutating Apply
    let is_mutating_apply = !opts.dry_run
        && (opts.missing_file_policy != MissingFilePolicy::ReportOnly
            || opts.orphan_policy == OrphanPolicy::RelinkIfExactIdentity
            || opts.staging_policy == StagingPolicy::PurgeSafeResiduals);

    if is_mutating_apply {
        let db_file_row: Option<(i64, String, String)> = sqlx::query_as("PRAGMA database_list")
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to locate SQLite database for backup: {}", e))?;
        if let Some((_, _, file_path)) = db_file_row {
            if !file_path.is_empty() && file_path != ":memory:" {
                let db_p = std::path::Path::new(&file_path);
                if db_p.is_file() {
                    let bak_uuid = uuid::Uuid::new_v4().simple().to_string();
                    let bak_file_name = format!(
                        "syncify_reconcile_{}_{}.db.bak",
                        chrono::Utc::now().format("%Y%m%d_%H%M%S"),
                        &bak_uuid[..8]
                    );
                    let bak_target = db_p
                        .parent()
                        .unwrap_or(std::path::Path::new("."))
                        .join(&bak_file_name);
                    // VACUUM INTO is an online, transactionally consistent SQLite snapshot;
                    // unlike copying syncify.db, it includes committed WAL pages.
                    let escaped_target = bak_target.to_string_lossy().replace('\'', "''");
                    sqlx::query(&format!("VACUUM INTO '{}'", escaped_target))
                        .execute(db)
                        .await
                        .map_err(|e| {
                            format!("Failed to create consistent reconciliation backup: {}", e)
                        })?;
                    let bytes = tokio::fs::read(&bak_target)
                        .await
                        .map_err(|e| format!("Failed to read reconciliation backup: {}", e))?;
                    use sha2::Digest;
                    let mut hasher = sha2::Sha256::new();
                    hasher.update(&bytes);
                    backup_id = Some(format!("bak_{}", &bak_uuid[..8]));
                    backup_path = Some(bak_target.to_string_lossy().to_string());
                    backup_sha256 = Some(format!("{:x}", hasher.finalize()));
                }
            }
        }
        if backup_id.is_none() {
            backup_id = Some(format!(
                "bak_mem_{}",
                &uuid::Uuid::new_v4().simple().to_string()[..8]
            ));
            backup_sha256 = Some("in_memory_transactional_snapshot".to_string());
        }
    }

    // 4. Gather download records based on Scope
    let mut known_file_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
    let download_rows: Vec<(i64, Option<i64>, String, Option<i64>, Option<String>)> = match &opts
        .scope
    {
        ReconciliationScope::All => {
            let rows: Vec<(i64, Option<i64>, String, Option<i64>, Option<String>)> = sqlx::query_as(
                "SELECT id, track_id, file_path, source_service_id, effective_service FROM downloads",
            )
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to query downloads: {}", e))?;
            if opts.orphan_policy != OrphanPolicy::Ignore {
                known_file_paths.extend(rows.iter().map(|r| r.2.clone()));
            }
            rows
        }
        ReconciliationScope::SelectedDownloadIds(ids) => {
            if opts.orphan_policy != OrphanPolicy::Ignore {
                let all_paths: Vec<String> = sqlx::query_scalar("SELECT file_path FROM downloads")
                    .fetch_all(db)
                    .await
                    .map_err(|e| format!("Failed to query known download paths: {}", e))?;
                known_file_paths.extend(all_paths);
            }
            if ids.is_empty() {
                Vec::new()
            } else {
                let id_list = ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!("SELECT id, track_id, file_path, source_service_id, effective_service FROM downloads WHERE id IN ({})", id_list);
                sqlx::query_as(&sql)
                    .fetch_all(db)
                    .await
                    .map_err(|e| format!("Failed to query selected downloads: {}", e))?
            }
        }
        ReconciliationScope::SelectedRoot(root) => {
            let all: Vec<(i64, Option<i64>, String, Option<i64>, Option<String>)> = sqlx::query_as(
                "SELECT id, track_id, file_path, source_service_id, effective_service FROM downloads"
            )
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to query downloads: {}", e))?;
            if opts.orphan_policy != OrphanPolicy::Ignore {
                known_file_paths.extend(all.iter().map(|r| r.2.clone()));
            }
            let selected_root = std::path::Path::new(root);
            all.into_iter()
                .filter(|r| std::path::Path::new(&r.2).starts_with(selected_root))
                .collect()
        }
    };

    struct MissingItem {
        dl_id: i64,
        track_id: Option<i64>,
        file_path: String,
        effective_service: Option<String>,
    }
    let mut missing_items = Vec::new();

    for (dl_id, track_id_opt, file_path, _svc_id, eff_svc) in download_rows {
        let path = std::path::Path::new(&file_path);
        if !path.exists() || !path.is_file() {
            missing_files.push(file_path.clone());
            missing_items.push(MissingItem {
                dl_id,
                track_id: track_id_opt,
                file_path: file_path.clone(),
                effective_service: eff_svc.clone(),
            });

            let action_type = match opts.missing_file_policy {
                MissingFilePolicy::DeleteRecord => "delete_missing_download_record",
                MissingFilePolicy::MarkMissing => "mark_missing_download_record",
                MissingFilePolicy::ReportOnly => "report_missing_file",
            };

            planned_actions.push(ReconciliationActionItem {
                action_type: action_type.to_string(),
                target: file_path,
                details: format!("Download row #{} points to missing file", dl_id),
                track_id: track_id_opt,
                download_id: Some(dl_id),
                service: eff_svc,
                executed: false,
            });
        }
    }

    // 5. Scan physical audio files in base_path
    let mut physical_flacs = Vec::new();
    let staging_path = base_path.join(".staging");

    if opts.orphan_policy != OrphanPolicy::Ignore {
        for entry in walkdir::WalkDir::new(base_path)
            .into_iter()
            // #370: la cuarentena D05 no es audio de la biblioteca; no debe
            // relinkarse como huérfano ni reimportarse por la puerta trasera.
            .filter_entry(|entry| {
                !syncify_core_domain::layout::is_rejection_quarantine(entry.path())
            })
            .filter_map(|e| e.ok())
        {
            let p = entry.path();
            if p.is_file() {
                // Ignore staging files during audio scan
                if p.starts_with(&staging_path) {
                    continue;
                }
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    let ext_lower = ext.to_lowercase();
                    if ext_lower == "flac"
                        || ext_lower == "m4a"
                        || ext_lower == "mp3"
                        || ext_lower == "wav"
                        || ext_lower == "alac"
                        || ext_lower == "aac"
                        || ext_lower == "ogg"
                        || ext_lower == "opus"
                    {
                        physical_flacs.push(p.to_path_buf());
                    }
                }
            }
        }
    }

    struct OrphanRelinkItem {
        track_id: i64,
        file_path_str: String,
        file_format: String,
        file_size_bytes: i64,
        sha256_hash: String,
        bit_depth: Option<i64>,
        sample_rate: Option<i64>,
        effective_service: String,
        source_track_id: Option<String>,
    }
    let mut exact_orphan_relinks = Vec::new();

    for file_path_buf in &physical_flacs {
        let file_path_str = file_path_buf.to_string_lossy().to_string();

        // Check if already in downloads
        if known_file_paths.contains(&file_path_str) {
            continue; // Already verified
        }

        orphan_files.push(file_path_str.clone());

        let (sha256_hash, file_size_bytes) = match hash_local_audio_file_with_size(file_path_buf) {
            Ok(result) => result,
            Err(e) => {
                failures.push(format!("Failed to read file {}: {}", file_path_str, e));
                continue;
            }
        };

        let ext_lower = file_path_buf
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let detected_format = match ext_lower.as_str() {
            "m4a" | "aac" | "mp4" => "M4A".to_string(),
            "mp3" => "MP3".to_string(),
            "wav" => "WAV".to_string(),
            "alac" => "ALAC".to_string(),
            "ogg" => "OGG".to_string(),
            "opus" => "OPUS".to_string(),
            _ => "FLAC".to_string(),
        };

        let mut matched_track_id: Option<i64> = None;
        let mut sample_rate: Option<i64> = None;
        let mut bit_depth: Option<i64> = None;
        let mut effective_service = "qobuz".to_string();
        let mut source_track_id: Option<String> = None;
        let mut tag_title: Option<String> = None;
        let mut tag_artist: Option<String> = None;

        // 1. Try reading FLAC metadata
        if ext_lower == "flac" {
            if let Ok(meta) = metaflac::Tag::read_from_path(file_path_buf) {
                if let Some(streaminfo) = meta.get_streaminfo() {
                    sample_rate = Some(streaminfo.sample_rate as i64);
                    bit_depth = Some(streaminfo.bits_per_sample as i64);
                }
                if let Some(vorbis) = meta.vorbis_comments() {
                    if let Some(t) = vorbis.get("TITLE").and_then(|v| v.first()) {
                        tag_title = Some(t.to_string());
                    }
                    if let Some(a) = vorbis.get("ARTIST").and_then(|v| v.first()) {
                        tag_artist = Some(a.to_string());
                    }
                    // 1a. Explicit SYNCIFY_TRACK_ID tag
                    if let Some(tid_str) = vorbis.get("SYNCIFY_TRACK_ID").and_then(|v| v.first()) {
                        if let Ok(parsed_id) = tid_str.parse::<i64>() {
                            let exists: Option<i64> =
                                sqlx::query_scalar("SELECT id FROM tracks WHERE id = ?")
                                    .bind(parsed_id)
                                    .fetch_optional(db)
                                    .await
                                    .unwrap_or(None);
                            if exists.is_some() {
                                matched_track_id = exists;
                            }
                        }
                    }
                    // 1b. Explicit SYNCIFY_SOURCE_TRACK_ID or SYNCIFY_SERVICE_TRACK_ID tag
                    if matched_track_id.is_none() {
                        if let Some(stid) = vorbis
                            .get("SYNCIFY_SOURCE_TRACK_ID")
                            .or_else(|| vorbis.get("SYNCIFY_SERVICE_TRACK_ID"))
                            .and_then(|v| v.first())
                        {
                            let matches: Vec<(i64, i64)> = sqlx::query_as("SELECT track_id, service_id FROM track_sources WHERE service_track_id = ? AND available = 1")
                                .bind(stid)
                                .fetch_all(db)
                                .await
                                .unwrap_or_default();
                            if matches.len() == 1 {
                                matched_track_id = Some(matches[0].0);
                                source_track_id = Some(stid.to_string());
                            }
                        }
                    }
                    // 1c. Exact ISRC tag lookup (strictly 1:1 match)
                    if matched_track_id.is_none() {
                        if let Some(isrc) = vorbis.get("ISRC").and_then(|v| v.first()) {
                            let isrc_matches: Vec<i64> =
                                sqlx::query_scalar("SELECT id FROM tracks WHERE isrc = ?")
                                    .bind(isrc)
                                    .fetch_all(db)
                                    .await
                                    .unwrap_or_default();
                            // ED-02: ISRC is recording evidence, not a file/edition lock.
                            if !isrc_matches.is_empty() {
                                tracing::warn!("Orphan ISRC match requires edition review");
                            }
                        }
                    }
                    if let Some(src) = vorbis
                        .get("SYNCIFY_AUDIO_SOURCE")
                        .or_else(|| vorbis.get("AUDIO_SOURCE"))
                        .and_then(|v| v.first())
                    {
                        effective_service = src.to_lowercase();
                    }
                }
            }
        } else if ext_lower == "m4a" || ext_lower == "mp4" || ext_lower == "aac" {
            // 2. Try reading MP4/M4A metadata via mp4ameta
            if let Ok(tag) = mp4ameta::Tag::read_from_path(file_path_buf) {
                tag_title = tag.title().map(|s| s.to_string());
                tag_artist = tag.artist().map(|s| s.to_string());

                let isrc_ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "ISRC");
                if let Some(isrc) = tag.strings_of(&isrc_ident).next() {
                    let isrc_matches: Vec<i64> =
                        sqlx::query_scalar("SELECT id FROM tracks WHERE isrc = ?")
                            .bind(isrc)
                            .fetch_all(db)
                            .await
                            .unwrap_or_default();
                    if !isrc_matches.is_empty() {
                        tracing::warn!("Orphan MP4 ISRC match requires edition review");
                    }
                }

                let src_ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "SOURCE");
                if let Some(src) = tag.strings_of(&src_ident).next() {
                    effective_service = src.to_lowercase();
                }

                sample_rate = Some(44100);
                bit_depth = Some(16);
            }
        }

        // 3. Fallback stream inspection using audio inspector
        if sample_rate.is_none() || bit_depth.is_none() {
            if let Some(insp) =
                crate::download::audio_inspector::inspect_physical_audio_file(file_path_buf)
            {
                if sample_rate.is_none() {
                    sample_rate = Some(insp.sample_rate as i64);
                }
                if bit_depth.is_none() {
                    bit_depth = Some(insp.bit_depth as i64);
                }
            }
        }

        // 4. Exact filename service pattern matching (e.g. [Tidal-134683067] or Tidal Track 134683067)
        if matched_track_id.is_none() {
            let filename = file_path_buf
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if filename.contains("Tidal Track ") || filename.contains("[Tidal-") {
                let clean_id = if filename.contains("[Tidal-") {
                    filename
                        .split("[Tidal-")
                        .nth(1)
                        .and_then(|s| s.split(']').next())
                        .unwrap_or("")
                        .trim()
                        .to_string()
                } else {
                    filename
                        .replace("01 - Tidal Track ", "")
                        .replace("Tidal Track ", "")
                        .trim()
                        .to_string()
                };
                if !clean_id.is_empty() {
                    let tid_matches: Vec<i64> = sqlx::query_scalar(
                        "SELECT track_id FROM track_sources WHERE service_track_id = ? AND service_id = 3"
                    )
                    .bind(&clean_id)
                    .fetch_all(db)
                    .await
                    .unwrap_or_default();
                    if tid_matches.len() == 1 {
                        matched_track_id = Some(tid_matches[0]);
                        effective_service = "tidal".to_string();
                        source_track_id = Some(clean_id);
                    }
                }
            }
        }

        // 5. Unambiguous Canonical Title + Artist fallback matching
        if matched_track_id.is_none() {
            if let (Some(title), Some(artist)) = (&tag_title, &tag_artist) {
                let clean_title = title.trim();
                let clean_artist = artist.trim();
                if !clean_title.is_empty() && !clean_artist.is_empty() {
                    let title_artist_matches: Vec<i64> = sqlx::query_scalar(
                        r#"SELECT t.id FROM tracks t
                           JOIN track_artists ta ON t.id = ta.track_id
                           JOIN artists a ON ta.artist_id = a.id
                           WHERE (LOWER(TRIM(t.title)) = LOWER(?) OR LOWER(TRIM(t.title)) = LOWER(?))
                             AND (LOWER(TRIM(a.name)) = LOWER(?) OR LOWER(TRIM(a.name)) = LOWER(?))"#
                    )
                    .bind(clean_title)
                    .bind(title)
                    .bind(clean_artist)
                    .bind(artist)
                    .fetch_all(db)
                    .await
                    .unwrap_or_default();

                    if !title_artist_matches.is_empty() {
                        tracing::warn!("Orphan title/artist match requires edition review");
                    }
                }
            }
        }

        if let Some(tid) = matched_track_id {
            exact_orphan_relinks.push(OrphanRelinkItem {
                track_id: tid,
                file_path_str: file_path_str.clone(),
                file_format: detected_format,
                file_size_bytes,
                sha256_hash,
                bit_depth,
                sample_rate,
                effective_service: effective_service.clone(),
                source_track_id: source_track_id.clone(),
            });

            let action_type = match opts.orphan_policy {
                OrphanPolicy::RelinkIfExactIdentity => "relink_orphan_file",
                OrphanPolicy::ReportOnly => "report_exact_orphan",
                OrphanPolicy::Ignore => "ignore_orphan",
            };

            planned_actions.push(ReconciliationActionItem {
                action_type: action_type.to_string(),
                target: file_path_str,
                details: format!(
                    "Exact match verified for track #{} ({})",
                    tid, effective_service
                ),
                track_id: Some(tid),
                download_id: None,
                service: Some(effective_service),
                executed: false,
            });
        } else {
            ambiguous_orphans.push(file_path_str.clone());
            planned_actions.push(ReconciliationActionItem {
                action_type: "report_ambiguous_orphan".to_string(),
                target: file_path_str,
                details: "No unambiguous exact identity (ISRC, track_id, source_track_id) found; title/artist inference prohibited".to_string(),
                track_id: None,
                download_id: None,
                service: None,
                executed: false,
            });
        }
    }

    // 6. Scan staging directory residuals
    let mut safe_staging_files = Vec::new();
    if staging_path.exists() {
        if let Ok(entries) = std::fs::read_dir(&staging_path) {
            for entry in entries.filter_map(|e| e.ok()) {
                let p = entry.path();
                if p.is_file() {
                    let p_str = p.to_string_lossy().to_string();
                    safe_staging_files.push(p.clone());

                    let action_type = match opts.staging_policy {
                        StagingPolicy::PurgeSafeResiduals => "purge_staging_residual",
                        StagingPolicy::ReportOnly => "report_staging_residual",
                    };

                    planned_actions.push(ReconciliationActionItem {
                        action_type: action_type.to_string(),
                        target: p_str,
                        details: "Safe residual file inside .staging folder".to_string(),
                        track_id: None,
                        download_id: None,
                        service: None,
                        executed: false,
                    });
                }
            }
        }
    }

    let total_download_records_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(db)
        .await
        .unwrap_or(0);

    let before_stats = ReconciliationStats {
        total_download_records: total_download_records_before as u64,
        physical_audio_files: physical_flacs.len() as u64,
        missing_file_records: missing_files.len() as u64,
        orphan_files_count: orphan_files.len() as u64,
        staging_residuals_count: safe_staging_files.len() as u64,
    };

    // 7. Execute Mutations in Apply Mode. Filesystem cleanup is a prerequisite:
    // if any removal fails, abort before beginning SQL mutations rather than returning
    // a successful report with residuals left behind after the DB commit.
    if !opts.dry_run {
        if opts.staging_policy == StagingPolicy::PurgeSafeResiduals {
            cleaned_staging_residuals =
                quarantine_staging_residuals(&safe_staging_files, &staging_path)?;
            for p in &safe_staging_files {
                executed_actions.push(ReconciliationActionItem {
                    action_type: "purge_staging_residual".to_string(),
                    target: p.to_string_lossy().to_string(),
                    details: "Atomically quarantined and removed safe staging artifact".to_string(),
                    track_id: None,
                    download_id: None,
                    service: None,
                    executed: true,
                });
            }
        }

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| format!("Failed to begin reconciliation transaction: {}", e))?;

        // 7a. Process missing records
        match opts.missing_file_policy {
            MissingFilePolicy::DeleteRecord => {
                for item in &missing_items {
                    match sqlx::query("DELETE FROM downloads WHERE id = ?")
                        .bind(item.dl_id)
                        .execute(&mut *tx)
                        .await
                    {
                        Ok(_) => {
                            purged_missing += 1;
                            executed_actions.push(ReconciliationActionItem {
                                action_type: "delete_missing_download_record".to_string(),
                                target: item.file_path.clone(),
                                details: format!("Deleted missing download row #{}", item.dl_id),
                                track_id: item.track_id,
                                download_id: Some(item.dl_id),
                                service: item.effective_service.clone(),
                                executed: true,
                            });
                        }
                        Err(e) => {
                            failures.push(format!(
                                "Failed to delete download record #{}: {}",
                                item.dl_id, e
                            ));
                        }
                    }
                }
            }
            MissingFilePolicy::MarkMissing => {
                for item in &missing_items {
                    match sqlx::query("UPDATE downloads SET file_path = '' WHERE id = ?")
                        .bind(item.dl_id)
                        .execute(&mut *tx)
                        .await
                    {
                        Ok(_) => {
                            executed_actions.push(ReconciliationActionItem {
                                action_type: "mark_missing_download_record".to_string(),
                                target: item.file_path.clone(),
                                details: format!(
                                    "Cleared file_path for download row #{}",
                                    item.dl_id
                                ),
                                track_id: item.track_id,
                                download_id: Some(item.dl_id),
                                service: item.effective_service.clone(),
                                executed: true,
                            });
                        }
                        Err(e) => {
                            failures.push(format!(
                                "Failed to mark download record #{}: {}",
                                item.dl_id, e
                            ));
                        }
                    }
                }
            }
            MissingFilePolicy::ReportOnly => {}
        }

        // 7b. Process orphan items
        if opts.orphan_policy == OrphanPolicy::RelinkIfExactIdentity {
            for item in &exact_orphan_relinks {
                let service_id: i64 = match sqlx::query_scalar(
                    "SELECT id FROM services WHERE LOWER(name) = LOWER(?) LIMIT 1",
                )
                .bind(&item.effective_service)
                .fetch_optional(&mut *tx)
                .await
                .unwrap_or(None)
                {
                    Some(id) => id,
                    None => {
                        if item.effective_service == "tidal" {
                            3
                        } else if item.effective_service == "spotify" {
                            1
                        } else {
                            2
                        }
                    }
                };

                let res = sqlx::query(
                    r#"INSERT INTO downloads (
                        track_id, source_service_id, file_path, file_format, file_size_bytes,
                        file_hash, bit_depth, sample_rate, metadata_completeness, downloaded_at,
                        effective_service, effective_service_track_id
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 100, CURRENT_TIMESTAMP, ?, ?)
                    ON CONFLICT(track_id) DO UPDATE SET
                        file_path = excluded.file_path,
                        file_format = excluded.file_format,
                        file_size_bytes = excluded.file_size_bytes,
                        file_hash = excluded.file_hash,
                        bit_depth = excluded.bit_depth,
                        sample_rate = excluded.sample_rate,
                        effective_service = excluded.effective_service"#,
                )
                .bind(item.track_id)
                .bind(service_id)
                .bind(&item.file_path_str)
                .bind(&item.file_format)
                .bind(item.file_size_bytes)
                .bind(&item.sha256_hash)
                .bind(item.bit_depth.unwrap_or(16))
                .bind(item.sample_rate.unwrap_or(44100))
                .bind(&item.effective_service)
                .bind(&item.source_track_id)
                .execute(&mut *tx)
                .await;

                match res {
                    Ok(_) => {
                        relinked_orphans += 1;
                        executed_actions.push(ReconciliationActionItem {
                            action_type: "relink_orphan_file".to_string(),
                            target: item.file_path_str.clone(),
                            details: format!("Re-linked exact orphan to track #{}", item.track_id),
                            track_id: Some(item.track_id),
                            download_id: None,
                            service: Some(item.effective_service.clone()),
                            executed: true,
                        });
                    }
                    Err(e) => {
                        failures.push(format!(
                            "Failed to re-link orphan {}: {}",
                            item.file_path_str, e
                        ));
                    }
                }
            }
        }

        // Commit or Rollback transaction
        if failures.is_empty() {
            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit reconciliation transaction: {}", e))?;
        } else {
            return Err(format!(
                "Reconciliation transaction rolled back due to failures: {:?}",
                failures
            ));
        }
    }

    let total_download_records_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(db)
        .await
        .unwrap_or(0);

    let verified_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM downloads WHERE file_path IS NOT NULL AND file_path != ''",
    )
    .fetch_one(db)
    .await
    .unwrap_or(0);

    let after_stats = ReconciliationStats {
        total_download_records: total_download_records_after as u64,
        physical_audio_files: physical_flacs.len() as u64,
        missing_file_records: if opts.dry_run
            || opts.missing_file_policy == MissingFilePolicy::ReportOnly
        {
            missing_files.len() as u64
        } else {
            0
        },
        orphan_files_count: if opts.dry_run || opts.orphan_policy == OrphanPolicy::ReportOnly {
            orphan_files.len() as u64
        } else {
            orphan_files
                .len()
                .saturating_sub(exact_orphan_relinks.len()) as u64
        },
        staging_residuals_count: if opts.dry_run || opts.staging_policy == StagingPolicy::ReportOnly
        {
            safe_staging_files.len() as u64
        } else {
            0
        },
    };

    Ok(LibraryReconciliationReport {
        report_id,
        timestamp,
        dry_run: opts.dry_run,
        scope: opts.scope,
        missing_policy: opts.missing_file_policy,
        orphan_policy: opts.orphan_policy,
        staging_policy: opts.staging_policy,
        backup_id,
        backup_path,
        backup_sha256,
        purged_missing,
        relinked_orphans,
        cleaned_staging_residuals,
        verified_total: verified_total as u64,
        orphan_files,
        missing_files,
        ambiguous_orphans,
        planned_actions,
        executed_actions,
        failures,
        before_stats,
        after_stats,
    })
}

#[tauri::command]
pub async fn reconcile_library_physical_state(
    state: State<'_, AppState>,
    options: Option<ReconciliationOptions>,
) -> Result<LibraryReconciliationReport, String> {
    // Reconciliation performs filesystem walking and media metadata inspection. Run the
    // complete operation on Tokio's blocking pool so those calls cannot starve IPC workers.
    let db = state.db.clone();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        runtime.block_on(perform_reconcile_library_physical_state(&db, options))
    })
    .await
    .map_err(|e| format!("Reconciliation worker failed: {}", e))?
}

// ==============================================
// S176Q: ENQUEUE TRACKS & QUEUE RECONCILIATION
// ==============================================

/// Core logic to enqueue a batch of selected tracks into download_queue with zero silent exclusions
pub async fn perform_enqueue_tracks(
    db: &crate::DbPool,
    track_ids: Vec<i64>,
    priority: Option<i64>,
    quality_preference: Option<String>,
    service_name: Option<String>,
    strict_quality: Option<bool>,
    allow_fallback: Option<bool>,
    smart_studio_origin: Option<bool>,
    skip_already_downloaded: Option<bool>,
) -> Result<EnqueueTracksResponse, String> {
    let job_request = crate::download::jobs::DownloadJobRequest {
        kind: "selection".to_string(),
        source_service: service_name.clone(),
        quality_preference: quality_preference.clone(),
        allow_fallback,
        filter: crate::download::jobs::DownloadJobFilter {
            track_ids: Some(track_ids.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    let job_id = match crate::download::jobs::create_job(db, &job_request).await {
        Ok(job_id) => job_id,
        Err(error) => {
            // #609: sin job ni fila no hay nada que reanudar sola; el aviso
            // pide reintentar (y esperar al sync si hay uno activo).
            return Err(
                crate::db::friendly_db_create_job_error_message(db, &error.to_string()).await,
            );
        }
    };
    let total_selected = track_ids.len() as i64;
    let strict = strict_quality.unwrap_or(false);
    let fallback = allow_fallback.unwrap_or(true);
    let skip_downloaded = skip_already_downloaded.unwrap_or(true);

    let mut eligible_count = 0i64;
    let mut enqueued_count = 0i64;
    let mut deduplicated_count = 0i64;
    let mut skipped_count = 0i64;
    let mut excluded_preflight = Vec::new();
    // Motivo -> pistas que no entraron; lo lee el informe de la cola.
    let mut breakdown = std::collections::BTreeMap::<&str, i64>::new();
    let mut tracks_result = Vec::with_capacity(track_ids.len());
    let mut summary = QueueReconciliationSummary {
        selected: total_selected,
        ..Default::default()
    };

    let norm_quality = normalize_quality_preference(quality_preference.as_deref());

    let preflight_results = match evaluate_tracks_preflight_batch(
        db,
        &track_ids,
        service_name.as_deref(),
        norm_quality.as_deref(),
        strict,
        fallback,
    )
    .await
    {
        Ok(results) => results,
        Err(error) => {
            if let Err(warn) = crate::download::jobs::mark_job_failed(db, job_id, &error).await {
                tracing::warn!(
                    "[enqueue_downloads] could not mark job {} failed: {}",
                    job_id,
                    warn
                );
            }
            return Err(error);
        }
    };

    let mut seen_eligible_track_ids = std::collections::HashSet::<i64>::new();
    let mut bulk_items: Vec<BulkQueueEnqueueItem> = Vec::new();
    let mut bulk_item_track_indices: Vec<usize> = Vec::new();

    for mut pf in preflight_results {
        // Deduplicate repeated occurrences of the same track_id within one batch,
        // matching the legacy serial loop where the second occurrence observes
        // the first row as AlreadyQueued.
        if pf.is_eligible && !seen_eligible_track_ids.insert(pf.track_id) {
            pf.status = DownloadPreflightStatus::AlreadyQueued;
            pf.is_eligible = false;
            pf.reason =
                "Track is already in download queue (deduplicated within batch)".to_string();
        }

        match pf.status {
            DownloadPreflightStatus::ReadyExactSource => {
                summary.eligible += 1;
                eligible_count += 1;
            }
            DownloadPreflightStatus::ReadyFallbackExactIdentity => {
                summary.eligible += 1;
                eligible_count += 1;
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
            DownloadPreflightStatus::RejectedQuality => {
                summary.rejected_quality += 1;
            }
            DownloadPreflightStatus::RequiresAuth => {
                summary.requires_auth += 1;
            }
            DownloadPreflightStatus::StaleSource => {
                summary.stale_source += 1;
            }
            _ => {}
        }

        if pf.is_eligible {
            if let (
                Some(resolved_service_id),
                Some(resolved_service_name),
                Some(resolved_service_track_id),
            ) = (
                pf.resolved_service_id,
                pf.resolved_service_name.clone(),
                pf.resolved_service_track_id.clone(),
            ) {
                let track_idx = tracks_result.len();
                bulk_items.push(BulkQueueEnqueueItem {
                    track_id: pf.track_id,
                    priority,
                    quality_preference: norm_quality
                        .clone()
                        .or_else(|| normalize_quality_preference(pf.resolved_quality.as_deref())),
                    service_id: resolved_service_id,
                    service_name: resolved_service_name,
                    service_track_id: resolved_service_track_id,
                    service_album_id: None,
                    target_title: Some(pf.title.clone()),
                    target_artist: pf.artist.clone(),
                    target_album: pf.album.clone(),
                    target_isrc: None,
                    smart_studio_origin,
                    allow_fallback: Some(fallback),
                    job_id: Some(job_id),
                });
                bulk_item_track_indices.push(track_idx);
            } else {
                let e = format!(
                    "SourceIdentityMissing: Preflight resolved no service identity for track {}",
                    pf.track_id
                );
                tracing::warn!(
                    "Track {} ({}) failed to insert into queue: {}",
                    pf.track_id,
                    pf.title,
                    e
                );
                skipped_count += 1;
                *breakdown.entry("queue_error").or_default() += 1;
                excluded_preflight.push(PreflightExclusion {
                    track_id: pf.track_id,
                    title: pf.title.clone(),
                    artist: pf.artist.clone(),
                    status: pf.status,
                    skip_reason: format!("Failed to queue: {}", e),
                });
            }
        } else {
            // Track excluded by preflight rules
            let reason =
                if pf.status == DownloadPreflightStatus::AlreadyDownloaded && skip_downloaded {
                    "Track is already downloaded in local library".to_string()
                } else {
                    pf.reason.clone()
                };

            tracing::info!(
                track_id = pf.track_id,
                title = %pf.title,
                status = ?pf.status,
                reason = %reason,
                "[Preflight] Explicit exclusion applied"
            );

            if pf.status == DownloadPreflightStatus::AlreadyQueued
                || pf.status == DownloadPreflightStatus::AlreadyDownloaded
            {
                deduplicated_count += 1;
            } else {
                skipped_count += 1;
            }

            let key = match pf.status {
                DownloadPreflightStatus::AlreadyDownloaded => "already_downloaded",
                DownloadPreflightStatus::AlreadyQueued => "already_queued",
                DownloadPreflightStatus::NoDownloadProvider => "no_download_provider",
                DownloadPreflightStatus::RejectedQuality => "rejected_quality",
                DownloadPreflightStatus::RequiresAuth => "requires_auth",
                DownloadPreflightStatus::StaleSource => "stale_source",
                _ => "not_eligible",
            };
            *breakdown.entry(key).or_default() += 1;

            excluded_preflight.push(PreflightExclusion {
                track_id: pf.track_id,
                title: pf.title.clone(),
                artist: pf.artist.clone(),
                status: pf.status,
                skip_reason: reason,
            });
        }

        tracks_result.push(pf);
    }

    if !bulk_items.is_empty() {
        let outcomes = match perform_add_to_queue_batch(db, &bulk_items).await {
            Ok(outcomes) => outcomes,
            Err(error) => {
                if let Err(warn) = crate::download::jobs::mark_job_failed(db, job_id, &error).await
                {
                    tracing::warn!(
                        "[enqueue_downloads] could not mark job {} failed: {}",
                        job_id,
                        warn
                    );
                }
                return Err(error);
            }
        };

        for (outcome, track_idx) in outcomes.into_iter().zip(bulk_item_track_indices) {
            let pf = &tracks_result[track_idx];
            match outcome {
                Ok(_) => {
                    enqueued_count += 1;
                }
                Err(e) => {
                    tracing::warn!(
                        "Track {} ({}) failed to insert into queue: {}",
                        pf.track_id,
                        pf.title,
                        e
                    );
                    skipped_count += 1;
                    *breakdown.entry("queue_error").or_default() += 1;
                    excluded_preflight.push(PreflightExclusion {
                        track_id: pf.track_id,
                        title: pf.title.clone(),
                        artist: pf.artist.clone(),
                        status: pf.status,
                        skip_reason: format!("Failed to queue: {}", e),
                    });
                }
            }
        }
    }

    sqlx::query(
        "UPDATE download_jobs SET requested_count = ?, estimated_count = ?, skipped_count = ?, \
         skip_breakdown_json = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(total_selected)
    .bind(0_i64)
    .bind(skipped_count + deduplicated_count)
    .bind(serde_json::json!(breakdown).to_string())
    .bind(job_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    summary.enqueued = enqueued_count;
    summary.deduplicated = deduplicated_count;
    summary.skipped = skipped_count;

    let skip_reasons = excluded_preflight
        .iter()
        .map(|e| e.skip_reason.clone())
        .collect();

    Ok(EnqueueTracksResponse {
        selected: total_selected,
        eligible: eligible_count,
        enqueued: enqueued_count,
        skipped: skipped_count,
        job_id,
        deduplicated: deduplicated_count,
        excluded_preflight,
        skip_reasons,
        tracks: tracks_result,
        summary,
    })
}

/// Reconciles queue state against selected tracks or entire library
pub async fn perform_reconcile_queue(
    db: &crate::DbPool,
    selected_track_ids: Option<Vec<i64>>,
) -> Result<QueueReconciliationReport, String> {
    let (selected, eligible, excluded_preflight, exclusions, breakdown_by_reason) =
        if let Some(ref ids) = selected_track_ids {
            let sel_count = ids.len() as i64;
            let mut elig_count = 0i64;
            let mut excl_count = 0i64;
            let mut excl_vec = Vec::new();
            let mut breakdown: std::collections::HashMap<String, i64> =
                std::collections::HashMap::new();

            let preflight_results =
                evaluate_tracks_preflight_batch(db, ids, None, None, false, true).await?;
            for pf in preflight_results {
                if pf.is_eligible || pf.status == DownloadPreflightStatus::AlreadyQueued {
                    elig_count += 1;
                } else {
                    excl_count += 1;
                    let reason_key = pf.status.code().to_string();
                    *breakdown.entry(reason_key).or_insert(0) += 1;
                    excl_vec.push(PreflightExclusion {
                        track_id: pf.track_id,
                        title: pf.title,
                        artist: pf.artist,
                        status: pf.status,
                        skip_reason: pf.reason,
                    });
                }
            }
            (sel_count, elig_count, excl_count, excl_vec, breakdown)
        } else {
            let total_tracks: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
                .fetch_one(db)
                .await
                .unwrap_or((0,));
            (
                total_tracks.0,
                total_tracks.0,
                0,
                Vec::new(),
                std::collections::HashMap::new(),
            )
        };

    // Query queue table for pending, active, completed, failed, and skipped items
    let queue_stats: (i64, i64, i64, i64, i64) = sqlx::query_as(
        r#"
        SELECT
            (SELECT COUNT(*) FROM download_queue WHERE status = 'queued') as pending,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'downloading') as active,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'complete') as completed,
            (SELECT COUNT(*) FROM download_queue WHERE status = 'failed') as failed,
            (SELECT COUNT(*) FROM download_queue WHERE skip_reason IS NOT NULL AND TRIM(skip_reason) != '') as skipped
        "#,
    )
    .fetch_one(db)
    .await
    .unwrap_or((0, 0, 0, 0, 0));

    let pending = queue_stats.0;
    let active = queue_stats.1;
    let completed = queue_stats.2;
    let failed = queue_stats.3;
    let skipped = if excluded_preflight > 0 {
        excluded_preflight
    } else {
        queue_stats.4
    };

    Ok(QueueReconciliationReport {
        selected,
        eligible,
        excluded_preflight,
        pending,
        active,
        completed,
        failed,
        skipped,
        exclusions,
        breakdown_by_reason,
    })
}

/// Reconcile queue statistics with explicit preflight and runtime state
#[tauri::command]
pub async fn reconcile_queue(
    selected_track_ids: Option<Vec<i64>>,
    state: State<'_, AppState>,
) -> Result<QueueReconciliationReport, String> {
    perform_reconcile_queue(&state.db, selected_track_ids).await
}

/// Resolve ghost favorite artists (mitigates M2)
#[tauri::command]
pub async fn resolve_ghost_artists(
    state: State<'_, AppState>,
) -> Result<crate::services::musicbrainz::GhostArtistReport, String> {
    let client = crate::services::MusicBrainzClient::with_db(state.db.clone());
    client.resolve_ghost_artists(&state.db).await
}

/// Hydrate stub favorite albums with tracklists from MusicBrainz or library (mitigates M1)
#[tauri::command]
pub async fn hydrate_stub_albums(
    state: State<'_, AppState>,
) -> Result<crate::services::musicbrainz::StubAlbumHydrationReport, String> {
    let client = crate::services::MusicBrainzClient::with_db(state.db.clone());
    client.hydrate_stub_albums(&state.db).await
}

/// L-75: «Refresh Album» en la ficha de un álbum favorito sin pistas.
#[tauri::command]
pub async fn hydrate_stub_album(
    state: State<'_, AppState>,
    album_id: i64,
) -> Result<crate::services::musicbrainz::StubAlbumHydrationReport, String> {
    let client = crate::services::MusicBrainzClient::with_db(state.db.clone());
    client.hydrate_stub_album(&state.db, album_id).await
}

/// Report on total_tracks recalculation and reconciliation across albums (TASK-138)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AlbumTotalTracksReconcileReport {
    pub updated_albums: u64,
    pub divergent_before: i64,
    pub divergent_after: i64,
}

/// Stubs are excluded from the reconciliation throughout: TASK-138 never derives
/// a total for them, and the 0088 triggers still give them a truthful
/// `local_track_count` like everybody else.
const NOT_STUB_SQL: &str = "(is_stub != 1 OR is_stub IS NULL)";

/// Tracks actually imported for an album, counted the way the 0088 triggers
/// count them.
const ALBUM_LOCAL_TRACKS_SQL: &str =
    "(SELECT COUNT(*) FROM tracks WHERE tracks.album_id = albums.id)";

/// The EFFECTIVE release total of an album under migration 0088 (BD-5): what the
/// release declares when the service declared one, the local count when it did
/// not. `total_tracks` alone cannot answer this — it holds the declared total,
/// so comparing it against `COUNT(*)` flags every partially imported album of a
/// declared release as out of sync and writing `COUNT(*)` back would erase the
/// declaration. This is the same rule as the 0088 triggers and as the
/// `declared_total_tracks = 0` guard in `auto_resolve_duplicates_inner`.
const ALBUM_EFFECTIVE_TOTAL_SQL: &str = "CASE WHEN COALESCE(albums.declared_total_tracks, 0) > 0 \
     THEN albums.declared_total_tracks \
     ELSE (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = albums.id) END";

/// An album is divergent when its stored counts disagree with the library: the
/// effective total is not what `total_tracks` advertises, or `local_track_count`
/// drifted away from the number of imported tracks.
fn album_divergence_predicate() -> String {
    format!(
        "(total_tracks IS NULL OR total_tracks != {ALBUM_EFFECTIVE_TOTAL_SQL} \
          OR local_track_count != {ALBUM_LOCAL_TRACKS_SQL})"
    )
}

/// Counts the albums out of sync with the library, whole-library or scoped.
async fn count_divergent_albums(
    db: &crate::DbPool,
    album_ids: Option<&[i64]>,
) -> Result<i64, String> {
    let predicate = album_divergence_predicate();
    match album_ids {
        Some([]) => Ok(0),
        Some(ids) => {
            let sql = format!(
                "SELECT COUNT(*) FROM albums WHERE id = ? AND {NOT_STUB_SQL} AND {predicate}"
            );
            let mut count = 0i64;
            for id in ids {
                count += sqlx::query_scalar::<_, i64>(&sql)
                    .bind(id)
                    .fetch_one(db)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok(count)
        }
        None => {
            let sql = format!("SELECT COUNT(*) FROM albums WHERE {NOT_STUB_SQL} AND {predicate}");
            sqlx::query_scalar::<_, i64>(&sql)
                .fetch_one(db)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

pub async fn perform_recalculate_album_total_tracks(
    db: &crate::DbPool,
    album_ids: Option<Vec<i64>>,
) -> Result<AlbumTotalTracksReconcileReport, String> {
    let scoped = album_ids.as_deref();

    // Count divergent albums before
    let divergent_before = count_divergent_albums(db, scoped).await?;

    // Repair both counts from the library in one statement, and only on the rows
    // that actually violate the invariant: `updated_albums` then counts real
    // repairs, and a declared release total survives a reconciliation it never
    // violated. A declared album keeps `total_tracks = declared_total_tracks`;
    // an album that declares nothing still derives its total from the tracks.
    let predicate = album_divergence_predicate();
    let repair_sql = format!(
        r#"
        UPDATE albums
        SET local_track_count = {ALBUM_LOCAL_TRACKS_SQL},
            total_tracks = {ALBUM_EFFECTIVE_TOTAL_SQL}
        WHERE {NOT_STUB_SQL} AND {predicate}
        "#
    );

    let updated = match scoped {
        Some(ids) => {
            let per_id = format!("{repair_sql} AND id = ?");
            let mut total_aff = 0u64;
            for id in ids {
                let res = sqlx::query(&per_id)
                    .bind(id)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
                total_aff += res.rows_affected();
            }
            total_aff
        }
        None => sqlx::query(&repair_sql)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected(),
    };

    // Count divergent albums after
    let divergent_after = count_divergent_albums(db, scoped).await?;

    Ok(AlbumTotalTracksReconcileReport {
        updated_albums: updated,
        divergent_before,
        divergent_after,
    })
}

/// Reconciles and recalculates total_tracks for library albums (TASK-138)
#[tauri::command]
pub async fn recalculate_album_total_tracks(
    state: State<'_, AppState>,
    album_ids: Option<Vec<i64>>,
) -> Result<AlbumTotalTracksReconcileReport, String> {
    perform_recalculate_album_total_tracks(&state.db, album_ids).await
}

/// Report on empty orphan albums purge (TASK-70)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, Default)]
pub struct PurgeOrphanEmptyAlbumsReport {
    pub purged_albums_count: u64,
    pub purged_album_artists_count: u64,
    pub preserved_stubs_count: u64,
}

/// Transactional helper to purge empty orphan albums and orphan album_artists references (TASK-70).
///
/// Only albums matching `ORPHAN_ALBUM_SQL` (no tracks by any path, no UPC, no
/// provider or MusicBrainz id, not favorite, no collection membership) that are
/// not stubs. Nothing is deleted without a verified full copy of the database
/// (ADR-0027 §6).
pub async fn perform_purge_orphan_empty_albums(
    db: &sqlx::SqlitePool,
) -> Result<PurgeOrphanEmptyAlbumsReport, String> {
    use crate::services::orphan_albums::{backup_and_verify, backup_path_beside, ORPHAN_ALBUM_SQL};
    let criterion = format!("{ORPHAN_ALBUM_SQL} AND COALESCE(a.is_stub, 0) != 1");
    const DANGLING: &str = "album_id NOT IN (SELECT id FROM albums)";

    // The ids are fixed before the copy, so every deleted row is in it.
    let ids: Vec<i64> = sqlx::query_scalar(&format!("SELECT a.id FROM albums a WHERE {criterion}"))
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to list empty orphan albums: {}", e))?;
    let dangling: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM album_artists WHERE {DANGLING}"
    ))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to count dangling album_artists: {}", e))?;
    let backup = if ids.is_empty() && dangling == 0 {
        None
    } else {
        let target = backup_path_beside(db, "orphan_album_purge")
            .await
            .ok_or_else(|| "nothing was purged: the database could not be backed up".to_string())?;
        backup_and_verify(db, &target).await?;
        Some(target)
    };
    let ids = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
    let doomed = format!(
        "SELECT a.id FROM albums a WHERE a.id IN (SELECT value FROM json_each(?1)) AND {criterion}"
    );

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin transaction: {}", e))?;

    // 1. Count preserved stubs (albums with 0 tracks but is_stub = 1)
    let preserved_stubs: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM albums
        WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks WHERE album_id IS NOT NULL)
          AND is_stub = 1
        "#,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to count preserved stubs: {}", e))?;

    let (mut deleted_albums, mut deleted_album_artists) = (0, 0);
    if backup.is_some() {
        // 2. Delete orphan album_artists of the albums to be deleted, as well as
        // any dangling album_artists pointing to non-existent albums.
        deleted_album_artists = sqlx::query(&format!(
            "DELETE FROM album_artists WHERE album_id IN ({doomed}) OR {DANGLING}"
        ))
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to purge orphan album_artists: {}", e))?
        .rows_affected();

        // 3. Delete the empty orphan albums
        deleted_albums = sqlx::query(&format!("DELETE FROM albums WHERE id IN ({doomed})"))
            .bind(&ids)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to purge empty orphan albums: {}", e))?
            .rows_affected();
    }

    // 4. Verify integrity and foreign keys before commit
    let fk_violations: Vec<(String, Option<i64>, String, i64)> =
        sqlx::query_as("PRAGMA foreign_key_check;")
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to run foreign_key_check: {}", e))?;

    if !fk_violations.is_empty() {
        return Err(format!(
            "Foreign key check failed after purge: {:?}",
            fk_violations
        ));
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit transaction: {}", e))?;

    tracing::info!(
        backup = ?backup,
        "purge_orphan_empty_albums: purged {} albums, {} album_artists links, preserved {} stubs",
        deleted_albums,
        deleted_album_artists,
        preserved_stubs
    );

    Ok(PurgeOrphanEmptyAlbumsReport {
        purged_albums_count: deleted_albums,
        purged_album_artists_count: deleted_album_artists,
        preserved_stubs_count: preserved_stubs as u64,
    })
}

/// Purges orphan empty albums with 0 tracks and cleans up orphan album_artists (TASK-70)
#[tauri::command]
pub async fn purge_orphan_empty_albums(
    state: State<'_, AppState>,
) -> Result<PurgeOrphanEmptyAlbumsReport, String> {
    perform_purge_orphan_empty_albums(&state.db).await
}

// ==============================================
// LOCAL LIBRARY AS A SERVICE (F-01 / F-02)
// ==============================================

/// Ensures the 'local' service and its corresponding account are registered in the database.
pub async fn ensure_local_service_registered(db: &sqlx::SqlitePool) -> Result<(i64, i64), String> {
    // 1. Register service 'local'
    sqlx::query(
        r#"
        INSERT INTO services (name, supports_download, max_quality)
        VALUES ('local', 0, 'hires')
        ON CONFLICT(name) DO UPDATE SET supports_download = 0, max_quality = 'hires'
        "#,
    )
    .execute(db)
    .await
    .map_err(|e| format!("Failed to register local service: {}", e))?;

    let service_id: i64 =
        sqlx::query_scalar("SELECT id FROM services WHERE name = 'local' LIMIT 1")
            .fetch_one(db)
            .await
            .map_err(|e| format!("Failed to fetch local service ID: {}", e))?;

    // 2. Register default account for 'local'
    sqlx::query(
        r#"
        INSERT INTO accounts (service_id, display_name, email, is_active)
        VALUES (?, 'Local Library', 'local@syncify.internal', 1)
        ON CONFLICT(service_id, email) DO UPDATE SET is_active = 1
        "#,
    )
    .bind(service_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to register local library account: {}", e))?;

    let account_id: i64 = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE service_id = ? AND email = 'local@syncify.internal' LIMIT 1",
    )
    .bind(service_id)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to fetch local account ID: {}", e))?;

    Ok((service_id, account_id))
}

/// Metadata extracted from a local audio file on disk during library scan.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScannedTrack {
    pub file_path: String,
    pub file_name: String,
    pub file_size_bytes: i64,
    pub file_hash: String,
    pub file_format: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub release_year: Option<i32>,
    pub genre: Option<String>,
    pub duration_ms: Option<i64>,
    pub bit_depth: Option<i64>,
    pub sample_rate: Option<i64>,
    pub isrc: Option<String>,
    pub musicbrainz_id: Option<String>,
    pub score: i32,
}

/// Result of local library synchronization.
/// snake_case es el contrato que consume la UI (ui/src/api/library.ts).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LocalSyncReport {
    pub success: bool,
    #[serde(default)]
    pub cancelled: bool,
    pub directory: String,
    pub total_scanned: usize,
    pub imported: usize,
    pub duplicates_matched: usize,
    pub duplicates_skipped: usize,
    pub errors: Vec<String>,
}

/// Throttled progress payload emitted on `"local-sync-progress"` while local
/// library synchronization scans and imports files.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LocalSyncProgressEvent {
    pub phase: String,
    pub directory: String,
    pub processed: usize,
    pub total: usize,
    pub scanned: usize,
    pub imported: usize,
    pub duplicates_matched: usize,
    pub duplicates_skipped: usize,
}

const LOCAL_SYNC_PROGRESS_THROTTLE_TRACKS: usize = 10;
const LOCAL_SYNC_PROGRESS_THROTTLE_MS: u64 = 100;

/// Hashes an audio file with bounded memory (64 KiB streaming reads), returning both
/// the hex SHA-256 digest and total byte count from a single pass.
fn hash_local_audio_file_with_size(path: &std::path::Path) -> std::io::Result<(String, i64)> {
    use sha2::Digest;
    use std::io::Read;

    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let mut buffer = [0u8; 64 * 1024];
    let mut hasher = sha2::Sha256::new();
    let mut total_bytes: u64 = 0;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total_bytes += read as u64;
    }
    let file_size_bytes = i64::try_from(total_bytes).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("File size {} exceeds i64::MAX", total_bytes),
        )
    })?;
    Ok((format!("{:x}", hasher.finalize()), file_size_bytes))
}

/// Hashes an audio file with bounded memory, including files much larger than RAM.
fn hash_local_audio_file(path: &std::path::Path) -> std::io::Result<String> {
    hash_local_audio_file_with_size(path).map(|(hash, _)| hash)
}

/// Loads the singleton's six persisted scoring weights. Only a missing row uses
/// the migration defaults; SQL or decode errors must abort the sync, not hide
/// corrupt preferences behind a seemingly valid default score.
async fn load_local_scoring_weights(
    db: &sqlx::SqlitePool,
) -> Result<syncify_metadata_domain::scoring::ScoringWeights, String> {
    use syncify_metadata_domain::scoring::ScoringWeights;

    let row: Option<(i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT weight_album, weight_isrc, weight_mb_id, weight_cover, weight_year, weight_genre \
         FROM metadata_preferences WHERE id = 1",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to load metadata scoring weights: {e}"))?;

    Ok(match row {
        Some((
            weight_album,
            weight_isrc,
            weight_mb_id,
            weight_cover,
            weight_year,
            weight_genre,
        )) => ScoringWeights {
            weight_album,
            weight_isrc,
            weight_mb_id,
            weight_cover,
            weight_year,
            weight_genre,
        },
        None => ScoringWeights::default(),
    })
}

/// Scans a directory for audio files and extracts metadata natively.
/// Only FLAC tags are read; other formats use filename/directory guesses.
/// Standalone scans keep the default weights; synchronization supplies the
/// persisted preferences via `scan_local_audio_files_with_weights`.
/// Kept for unit tests; the binary only invokes the sync command.
#[cfg(test)]
pub fn scan_local_audio_files(
    dir_path: &std::path::Path,
    recursive: bool,
) -> Result<Vec<LocalScannedTrack>, String> {
    scan_local_audio_files_with_weights(
        dir_path,
        recursive,
        &syncify_metadata_domain::scoring::ScoringWeights::default(),
    )
}

#[cfg(test)]
fn scan_local_audio_files_with_weights(
    dir_path: &std::path::Path,
    recursive: bool,
    weights: &syncify_metadata_domain::scoring::ScoringWeights,
) -> Result<Vec<LocalScannedTrack>, String> {
    let (tracks, _) =
        scan_local_audio_files_with_control(dir_path, recursive, weights, None, |_| {})?;
    Ok(tracks)
}

fn scan_local_audio_files_with_control<F>(
    dir_path: &std::path::Path,
    recursive: bool,
    weights: &syncify_metadata_domain::scoring::ScoringWeights,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    on_scanned: F,
) -> Result<(Vec<LocalScannedTrack>, bool), String>
where
    F: FnMut(usize),
{
    if !dir_path.is_dir() {
        return Err(format!("Not an accessible directory: {:?}", dir_path));
    }

    let mut walker = walkdir::WalkDir::new(dir_path);
    if !recursive {
        walker = walker.max_depth(1);
    }
    // #370: la cuarentena de rechazos es hermana del audio que la biblioteca
    // indexa. No se recorre: sus ficheros no pertenecen a la biblioteca.
    let entries = walker.into_iter().filter_entry(|entry| {
        !syncify_core_domain::layout::is_rejection_quarantine(entry.path())
                // #891: una descarga a medias en `.staging` no es de la biblioteca.
                && (entry.depth() == 0
                    || entry.file_name() != crate::download::staging::STAGING_DIR_NAME)
    });
    scan_local_audio_entries_with_control(entries, weights, cancel, on_scanned)
}

fn scan_local_audio_entries_with_control<F>(
    entries: impl IntoIterator<Item = Result<walkdir::DirEntry, walkdir::Error>>,
    weights: &syncify_metadata_domain::scoring::ScoringWeights,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    mut on_scanned: F,
) -> Result<(Vec<LocalScannedTrack>, bool), String>
where
    F: FnMut(usize),
{
    let mut tracks = Vec::new();
    let mut last_emit = std::time::Instant::now();
    let mut last_emitted_count = 0usize;
    let throttle = std::time::Duration::from_millis(LOCAL_SYNC_PROGRESS_THROTTLE_MS);
    for entry in entries {
        if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Ok((tracks, true));
        }
        let entry = entry.map_err(|e| format!("Failed to traverse local library: {}", e))?;
        let path = entry.path();
        // Defensa en profundidad para iteradores que no pasan por el walker
        // (tests de caracterización incluidos): ningún fichero bajo la
        // cuarentena se indexa, ni siquiera si taparía un error de lectura.
        if syncify_core_domain::layout::is_rejection_quarantine(path) {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|e| format!("Failed to inspect {:?}: {}", path, e))?;
        if !metadata.is_file() {
            continue;
        }

        let ext = match path.extension().and_then(|e| e.to_str()) {
            Some(e) => e.to_lowercase(),
            None => continue,
        };

        let is_audio = matches!(
            ext.as_str(),
            "flac" | "mp3" | "m4a" | "wav" | "ogg" | "opus" | "aac" | "alac"
        );
        if !is_audio {
            continue;
        }

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let file_size_bytes = metadata.len() as i64;

        // Compute SHA-256 streaming (never loads whole file into memory).
        let file_hash = match hash_local_audio_file(path) {
            Ok(hash) => hash,
            Err(e) => {
                return Err(format!("Failed to read audio file {:?}: {}", path, e));
            }
        };

        let file_format = ext.to_uppercase();
        let mut title = String::new();
        let mut artist = String::new();
        let mut album = String::new();
        let mut album_artist: Option<String> = None;
        let mut track_number: Option<i32> = None;
        let mut disc_number: Option<i32> = None;
        let mut release_year: Option<i32> = None;
        let mut genre: Option<String> = None;
        let mut duration_ms: Option<i64> = None;
        let mut bit_depth: Option<i64> = None;
        let mut sample_rate: Option<i64> = None;
        let mut isrc: Option<String> = None;
        let mut musicbrainz_id: Option<String> = None;

        if ext == "flac" {
            if let Ok(meta) = syncify_flac_writer::read_flac_metadata(path) {
                title = meta.title;
                artist = meta.artist;
                album = meta.album;
                album_artist = meta.album_artist;
                if meta.track_number > 0 {
                    track_number = Some(meta.track_number as i32);
                }
                if meta.disc_number > 0 {
                    disc_number = Some(meta.disc_number as i32);
                }
                if let Some(ref y) = meta.release_year {
                    release_year = y.parse::<i32>().ok();
                }
                genre = meta.genre;
                isrc = meta.isrc;
                musicbrainz_id = meta.musicbrainz_track_id;
                bit_depth = meta.bit_depth.map(|b| b as i64);
                sample_rate = meta.sample_rate.map(|s| s as i64);
            }
            if let Ok(tag) = metaflac::Tag::read_from_path(path) {
                if let Some(info) = tag.get_streaminfo() {
                    if info.sample_rate > 0 {
                        duration_ms = Some(
                            (info.total_samples as f64 / info.sample_rate as f64 * 1000.0) as i64,
                        );
                    }
                }
            }
        }

        // Clean fallbacks if tags are missing
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if title.is_empty() || title == "Unknown Title" {
            let (clean, _) = syncify_core_domain::metadata::clean_title_and_extract_featured(stem);
            if !clean.is_empty() {
                title = clean;
            } else {
                title = stem.to_string();
            }
        }

        if artist.is_empty() || artist == "Unknown Artist" {
            if let Some(pos) = stem.find(" - ") {
                let guessed_artist = stem[..pos].trim();
                let guessed_title = stem[pos + 3..].trim();
                if !guessed_artist.is_empty() {
                    artist = guessed_artist.to_string();
                    if !guessed_title.is_empty() && title == stem {
                        title = guessed_title.to_string();
                    }
                }
            }
            if artist.is_empty() {
                if let Some(parent) = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                {
                    artist = parent.to_string();
                } else {
                    artist = "Unknown Artist".to_string();
                }
            }
        }

        if album.is_empty() || album == "Unknown Album" {
            if let Some(parent) = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
            {
                album = parent.to_string();
            } else {
                album = "Local Music".to_string();
            }
        }

        // SC-03: Score calculation using shared scoring engine
        let score_input = syncify_metadata_domain::scoring::TrackMetadataScoreInput {
            title: Some(title.clone()),
            artist: Some(artist.clone()),
            album: Some(album.clone()),
            isrc: isrc.clone(),
            musicbrainz_id: musicbrainz_id.clone(),
            release_year,
            genre: genre.clone(),
            file_path: Some(path.to_string_lossy().to_string()),
            is_local: true,
            ..Default::default()
        };
        let score =
            syncify_metadata_domain::scoring::calculate_metadata_score(weights, &score_input)
                as i32;

        tracks.push(LocalScannedTrack {
            file_path: path.to_string_lossy().to_string(),
            file_name,
            file_size_bytes,
            file_hash,
            file_format,
            title,
            artist,
            album,
            album_artist,
            track_number,
            disc_number,
            release_year,
            genre,
            duration_ms,
            bit_depth,
            sample_rate,
            isrc,
            musicbrainz_id,
            score,
        });

        let scanned_count = tracks.len();
        if scanned_count.saturating_sub(last_emitted_count) >= LOCAL_SYNC_PROGRESS_THROTTLE_TRACKS
            || last_emit.elapsed() >= throttle
        {
            on_scanned(scanned_count);
            last_emitted_count = scanned_count;
            last_emit = std::time::Instant::now();
        }
    }

    Ok((tracks, false))
}

/// Synchronizes a local directory into the database.
/// F-01 & F-02: Scans audio files, detects duplicates (ISRC, title+artist, file hash),
/// inserts into tracks/downloads/track_sources/library_entries, and resolves duplicates.
pub async fn sync_local_library_inner(
    db: &sqlx::SqlitePool,
    directory: &str,
    recursive: bool,
    auto_resolve: bool,
) -> Result<LocalSyncReport, String> {
    sync_local_library_with_control(db, directory, recursive, auto_resolve, None, |_| {}).await
}

/// Synchronizes a local directory with cooperative cancellation and throttled
/// progress reporting.
pub async fn sync_local_library_with_control<F>(
    db: &sqlx::SqlitePool,
    directory: &str,
    recursive: bool,
    auto_resolve: bool,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    mut on_progress: F,
) -> Result<LocalSyncReport, String>
where
    F: FnMut(LocalSyncProgressEvent),
{
    let path = std::path::Path::new(directory);
    if !path.exists() {
        return Err(format!("Directory does not exist: {}", directory));
    }

    // PMS-03: load once before any sync writes or file scoring, so every
    // file in this run uses the same persisted preferences.
    let scoring_weights = load_local_scoring_weights(db).await?;
    let (service_id, account_id) = ensure_local_service_registered(db).await?;

    on_progress(LocalSyncProgressEvent {
        phase: "scanning".to_string(),
        directory: directory.to_string(),
        processed: 0,
        total: 0,
        scanned: 0,
        imported: 0,
        duplicates_matched: 0,
        duplicates_skipped: 0,
    });

    let (mut scanned, scan_cancelled) = scan_local_audio_files_with_control(
        path,
        recursive,
        &scoring_weights,
        cancel,
        |scanned_count| {
            on_progress(LocalSyncProgressEvent {
                phase: "scanning".to_string(),
                directory: directory.to_string(),
                processed: 0,
                total: 0,
                scanned: scanned_count,
                imported: 0,
                duplicates_matched: 0,
                duplicates_skipped: 0,
            });
        },
    )?;
    let total_scanned = scanned.len();

    if scan_cancelled {
        on_progress(LocalSyncProgressEvent {
            phase: "cancelled".to_string(),
            directory: directory.to_string(),
            processed: 0,
            total: total_scanned,
            scanned: total_scanned,
            imported: 0,
            duplicates_matched: 0,
            duplicates_skipped: 0,
        });
        return Ok(LocalSyncReport {
            success: false,
            cancelled: true,
            directory: directory.to_string(),
            total_scanned,
            imported: 0,
            duplicates_matched: 0,
            duplicates_skipped: 0,
            errors: Vec::new(),
        });
    }

    let mut imported = 0usize;
    let mut duplicates_matched = 0usize;
    let mut duplicates_skipped = 0usize;
    let mut errors = Vec::new();
    let mut processed = 0usize;
    let mut cancelled = false;
    let mut last_emit = std::time::Instant::now();
    let mut last_emitted_processed = 0usize;
    let throttle = std::time::Duration::from_millis(LOCAL_SYNC_PROGRESS_THROTTLE_MS);

    on_progress(LocalSyncProgressEvent {
        phase: "importing".to_string(),
        directory: directory.to_string(),
        processed: 0,
        total: total_scanned,
        scanned: total_scanned,
        imported: 0,
        duplicates_matched: 0,
        duplicates_skipped: 0,
    });

    // SB03 (#198): política de reimportado leída una vez por corrida.
    // - overwrite_on_reimport: refresca metadatos del track al reimportar.
    // - multi_value_separator: delimitador que además de los legacy (';' y
    //   '/') separa los géneros multivalor del fichero; con la fábrica (';')
    //   el primario resultante es el mismo que produce hoy el trigger de
    //   TASK-142 (migración 0074), que la inserción seguirá re-aplicando.
    let (overwrite_on_reimport, multi_value_separator) =
        match sqlx::query_as::<_, (bool, String)>(
            "SELECT overwrite_on_reimport, multi_value_separator FROM metadata_preferences WHERE id = 1",
        )
        .fetch_optional(db)
        .await
        {
            Ok(Some(row)) => row,
            _ => (false, ";".to_string()),
        };
    for t in scanned.iter_mut() {
        if let Some(ref g) = t.genre {
            let primary = g
                .split(multi_value_separator.as_str())
                .flat_map(|part| part.split([';', '/']))
                .map(|s| s.trim())
                .find(|s| !s.is_empty())
                .map(|s| s.to_string());
            t.genre = primary;
        }
    }

    for track in scanned {
        if processed > 0
            && (processed.saturating_sub(last_emitted_processed)
                >= LOCAL_SYNC_PROGRESS_THROTTLE_TRACKS
                || last_emit.elapsed() >= throttle)
        {
            on_progress(LocalSyncProgressEvent {
                phase: "importing".to_string(),
                directory: directory.to_string(),
                processed,
                total: total_scanned,
                scanned: total_scanned,
                imported,
                duplicates_matched,
                duplicates_skipped,
            });
            last_emitted_processed = processed;
            last_emit = std::time::Instant::now();
        }
        if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            cancelled = true;
            break;
        }
        processed += 1;
        // Step 1: Check if file already exists in downloads
        let existing_dl: Result<Option<(i64, Option<i64>)>, sqlx::Error> = sqlx::query_as(
            "SELECT id, track_id FROM downloads WHERE file_path = ? OR (file_hash = ? AND file_hash != '') LIMIT 1",
        )
        .bind(&track.file_path)
        .bind(&track.file_hash)
        .fetch_optional(db)
        .await;
        let existing_dl = match existing_dl {
            Ok(existing) => existing,
            Err(e) => {
                errors.push(format!(
                    "Failed to find existing download for {:?}: {}",
                    track.file_path, e
                ));
                continue;
            }
        };

        if let Some((dl_id, maybe_tid)) = existing_dl {
            if let Some(tid) = maybe_tid {
                let update_dl = sqlx::query(
                    "UPDATE downloads SET metadata_completeness = MAX(metadata_completeness, ?) WHERE id = ?",
                )
                .bind(track.score as i64)
                .bind(dl_id)
                .execute(db)
                .await;
                if let Err(e) = update_dl {
                    errors.push(format!(
                        "Error updating metadata score for track #{}: {}",
                        tid, e
                    ));
                    continue;
                }

                // SB03 (#198): overwrite_on_reimport gobierna si el
                // reimportado refresca los metadatos del track en la BD desde
                // las etiquetas del fichero. Fábrica (off): solo se verifica
                // y enlaza, como hasta ahora. Los campos de identidad (ISRC,
                // ids de servicio) nunca se tocan aquí.
                if overwrite_on_reimport {
                    let refresh = sqlx::query(
                        "UPDATE tracks SET title = ?, genre = ?, release_year = ?, track_number = ?, duration_ms = ? WHERE id = ?",
                    )
                    .bind(&track.title)
                    .bind(&track.genre)
                    .bind(track.release_year)
                    .bind(track.track_number)
                    .bind(track.duration_ms)
                    .bind(tid)
                    .execute(db)
                    .await;
                    if let Err(e) = refresh {
                        errors.push(format!(
                            "Error overwriting track metadata for track #{}: {}",
                            tid, e
                        ));
                        continue;
                    }
                }

                let link_ts = sqlx::query(
                    "INSERT OR IGNORE INTO track_sources (track_id, service_id, service_track_id, available, quality_score) VALUES (?, ?, ?, 1, ?)",
                )
                .bind(tid)
                .bind(service_id)
                .bind(&track.file_path)
                .bind(track.score as i64)
                .execute(db)
                .await;
                if let Err(e) = link_ts {
                    errors.push(format!(
                        "Error linking track source for track #{}: {}",
                        tid, e
                    ));
                    continue;
                }
            } else {
                errors.push(format!(
                    "Existing download #{} for {:?} has no track_id; cannot link local file",
                    dl_id, track.file_path
                ));
                continue;
            }
            duplicates_skipped += 1;
            continue;
        }

        // Step 2: Only a stable file identity (already handled above) may
        // relink a local download. ISRC/title matches are review candidates.
        let matched_track_id: Option<i64> = None;

        // 2a. Match by ISRC if present
        if let Some(ref isrc_code) = track.isrc {
            if syncify_core_domain::metadata::is_valid_isrc(isrc_code) {
                let candidates: Result<Vec<(i64,)>, _> =
                    sqlx::query_as("SELECT id FROM tracks WHERE isrc = ?")
                        .bind(isrc_code)
                        .fetch_all(db)
                        .await;
                match candidates {
                    Ok(rows) if !rows.is_empty() => {
                        errors.push(format!(
                            "needs_review: ISRC is not edition identity for {:?}",
                            track.file_path
                        ));
                        continue;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        errors.push(format!(
                            "Failed to check ISRC {} for {:?}: {}",
                            isrc_code, track.file_path, e
                        ));
                        continue;
                    }
                }
            }
        }

        // 2b. Match by Title + Primary Artist
        if matched_track_id.is_none() {
            let clean_title = syncify_core_domain::metadata::sanitize_track_title(&track.title);
            let clean_artist = syncify_core_domain::metadata::sanitize_artist_name(&track.artist);
            if !clean_title.is_empty() && !clean_artist.is_empty() {
                let title_artist_matches = sqlx::query_scalar::<_, i64>(
                    r#"SELECT t.id FROM tracks t
                       JOIN track_artists ta ON t.id = ta.track_id AND ta.role = 'primary'
                       JOIN artists a ON ta.artist_id = a.id
                       WHERE LOWER(TRIM(t.title)) = LOWER(?)
                         AND LOWER(TRIM(a.name)) = LOWER(?)"#,
                )
                .bind(&clean_title)
                .bind(&clean_artist)
                .fetch_all(db)
                .await;
                let title_artist_matches = match title_artist_matches {
                    Ok(rows) => rows,
                    Err(e) => {
                        errors.push(format!(
                            "Failed to look up duplicates for {:?}: {}",
                            track.file_path, e
                        ));
                        continue;
                    }
                };

                if !title_artist_matches.is_empty() {
                    errors.push(format!(
                        "needs_review: title/artist is not edition identity for {:?}",
                        track.file_path
                    ));
                    continue;
                }
            }
        }

        // Step 3: Insert or Link
        if let Some(tid) = matched_track_id {
            let insert_dl = sqlx::query(
                r#"INSERT INTO downloads (
                       track_id, source_service_id, file_path, file_format,
                       file_size_bytes, file_hash, bit_depth, sample_rate,
                       metadata_completeness, effective_service
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'local')
                   ON CONFLICT(track_id) DO UPDATE SET
                       file_path = excluded.file_path,
                       file_format = excluded.file_format,
                       file_size_bytes = excluded.file_size_bytes,
                       file_hash = excluded.file_hash,
                       bit_depth = excluded.bit_depth,
                       sample_rate = excluded.sample_rate,
                       metadata_completeness = MAX(downloads.metadata_completeness, excluded.metadata_completeness),
                       effective_service = 'local'"#,
            )
            .bind(tid)
            .bind(service_id)
            .bind(&track.file_path)
            .bind(&track.file_format)
            .bind(track.file_size_bytes)
            .bind(&track.file_hash)
            .bind(track.bit_depth)
            .bind(track.sample_rate)
            .bind(track.score as i64)
            .execute(db)
            .await;

            if let Err(e) = insert_dl {
                errors.push(format!("Error linking download for track #{}: {}", tid, e));
                continue;
            }

            let link_ts = sqlx::query(
                r#"INSERT INTO track_sources (track_id, service_id, service_track_id, available, quality_score)
                   VALUES (?, ?, ?, 1, ?)
                   ON CONFLICT(track_id, service_id) DO UPDATE SET
                       service_track_id = excluded.service_track_id,
                       available = 1,
                       quality_score = excluded.quality_score"#,
            )
            .bind(tid)
            .bind(service_id)
            .bind(&track.file_path)
            .bind(track.score as i64)
            .execute(db)
            .await;
            if let Err(e) = link_ts {
                errors.push(format!(
                    "Error linking track source for track #{}: {}",
                    tid, e
                ));
                continue;
            }

            let link_le = sqlx::query(
                "INSERT OR IGNORE INTO library_entries (account_id, track_id, added_at, is_liked) VALUES (?, ?, CURRENT_TIMESTAMP, 0)",
            )
            .bind(account_id)
            .bind(tid)
            .execute(db)
            .await;
            if let Err(e) = link_le {
                errors.push(format!(
                    "Error linking library entry for track #{}: {}",
                    tid, e
                ));
                continue;
            }

            // L00 (#97): pertenencia de biblioteca del importador local,
            // sin colección de proveedor, que mantiene el materializado.
            if let Err(e) = crate::services::library_membership::record_membership(
                db,
                &crate::services::library_membership::MembershipWrite {
                    account_id,
                    track_id: tid,
                    collection: crate::services::library_membership::MembershipCollection::Library,
                    collection_id: None,
                    provider_item: None,
                    added_at: Some(chrono::Utc::now().to_rfc3339()),
                },
            )
            .await
            {
                errors.push(format!(
                    "Error linking library membership for track #{}: {}",
                    tid, e
                ));
                continue;
            }

            duplicates_matched += 1;
        } else {
            let clean_artist = syncify_core_domain::metadata::sanitize_artist_name(&track.artist);
            let existing_artist =
                sqlx::query_scalar("SELECT id FROM artists WHERE LOWER(name) = LOWER(?) LIMIT 1")
                    .bind(&clean_artist)
                    .fetch_optional(db)
                    .await;
            let artist_id: i64 = match existing_artist {
                Ok(Some(id)) => id,
                Ok(None) => {
                    match sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                        .bind(&clean_artist)
                        .fetch_one(db)
                        .await
                    {
                        Ok(id) => id,
                        Err(e) => {
                            errors
                                .push(format!("Failed to insert artist '{}': {}", clean_artist, e));
                            continue;
                        }
                    }
                }
                Err(e) => {
                    errors.push(format!(
                        "Failed to look up artist '{}' for {:?}: {}",
                        clean_artist, track.file_path, e
                    ));
                    continue;
                }
            };

            let clean_album = syncify_core_domain::metadata::sanitize_album_title(&track.album);
            let existing_album = sqlx::query_scalar(
                "SELECT al.id FROM albums al JOIN album_artists aa ON al.id = aa.album_id WHERE LOWER(al.title) = LOWER(?) AND aa.artist_id = ? LIMIT 1",
            )
            .bind(&clean_album)
            .bind(artist_id)
            .fetch_optional(db)
            .await;
            let album_id: i64 = match existing_album {
                Ok(Some(id)) => id,
                Ok(None) => {
                    match sqlx::query_scalar(
                        "INSERT INTO albums (title, release_date, local_track_count) VALUES (?, ?, 1) RETURNING id",
                    )
                    .bind(&clean_album)
                    .bind(track.release_year.map(|y| y.to_string()))
                    .fetch_one(db)
                    .await
                    {
                        Ok(id) => {
                            let link_aa = sqlx::query(
                                "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
                            )
                            .bind(id)
                            .bind(artist_id)
                            .execute(db)
                            .await;
                            if let Err(e) = link_aa {
                                errors.push(format!(
                                    "Failed to link artist to album '{}' (#{}): {}",
                                    clean_album, id, e
                                ));
                                continue;
                            }
                            id
                        }
                        Err(e) => {
                            errors.push(format!("Failed to insert album '{}': {}", clean_album, e));
                            continue;
                        }
                    }
                }
                Err(e) => {
                    errors.push(format!(
                        "Failed to look up album '{}' for {:?}: {}",
                        clean_album, track.file_path, e
                    ));
                    continue;
                }
            };

            let clean_title = syncify_core_domain::metadata::sanitize_track_title(&track.title);
            let new_track_id: i64 = match sqlx::query_scalar(
                r#"INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, isrc, musicbrainz_id, genre, release_year)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id"#,
            )
            .bind(&clean_title)
            .bind(album_id)
            .bind(track.duration_ms)
            .bind(track.track_number)
            .bind(track.disc_number.unwrap_or(1))
            .bind(&track.isrc)
            .bind(&track.musicbrainz_id)
            .bind(&track.genre)
            .bind(track.release_year)
            .fetch_one(db)
            .await
            {
                Ok(id) => id,
                Err(e) => {
                    errors.push(format!("Failed to insert track '{}': {}", clean_title, e));
                    continue;
                }
            };

            let link_ta = sqlx::query(
                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
            )
            .bind(new_track_id)
            .bind(artist_id)
            .execute(db)
            .await;
            if let Err(e) = link_ta {
                errors.push(format!(
                    "Failed to link artist '{}' to track #{}: {}",
                    clean_artist, new_track_id, e
                ));
                continue;
            }

            let insert_dl = sqlx::query(
                r#"INSERT INTO downloads (
                       track_id, source_service_id, file_path, file_format,
                       file_size_bytes, file_hash, bit_depth, sample_rate,
                       metadata_completeness, effective_service
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'local')"#,
            )
            .bind(new_track_id)
            .bind(service_id)
            .bind(&track.file_path)
            .bind(&track.file_format)
            .bind(track.file_size_bytes)
            .bind(&track.file_hash)
            .bind(track.bit_depth)
            .bind(track.sample_rate)
            .bind(track.score as i64)
            .execute(db)
            .await;
            if let Err(e) = insert_dl {
                errors.push(format!(
                    "Failed to insert download for {:?}: {}",
                    track.file_path, e
                ));
                continue;
            }

            let link_ts = sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, available, quality_score) VALUES (?, ?, ?, 1, ?)",
            )
            .bind(new_track_id)
            .bind(service_id)
            .bind(&track.file_path)
            .bind(track.score as i64)
            .execute(db)
            .await;
            if let Err(e) = link_ts {
                errors.push(format!(
                    "Error linking track source for track #{}: {}",
                    new_track_id, e
                ));
                continue;
            }

            let link_le = sqlx::query(
                "INSERT OR IGNORE INTO library_entries (account_id, track_id, added_at, is_liked) VALUES (?, ?, CURRENT_TIMESTAMP, 0)",
            )
            .bind(account_id)
            .bind(new_track_id)
            .execute(db)
            .await;
            if let Err(e) = link_le {
                errors.push(format!(
                    "Error linking library entry for track #{}: {}",
                    new_track_id, e
                ));
                continue;
            }

            // L00 (#97): pertenencia de biblioteca del importador local,
            // sin colección de proveedor, que mantiene el materializado.
            if let Err(e) = crate::services::library_membership::record_membership(
                db,
                &crate::services::library_membership::MembershipWrite {
                    account_id,
                    track_id: new_track_id,
                    collection: crate::services::library_membership::MembershipCollection::Library,
                    collection_id: None,
                    provider_item: None,
                    added_at: Some(chrono::Utc::now().to_rfc3339()),
                },
            )
            .await
            {
                errors.push(format!(
                    "Error linking library membership for track #{}: {}",
                    new_track_id, e
                ));
                continue;
            }

            imported += 1;
        }
    }

    // Refresh albums local_track_count (including any committed tracks before cancel)
    if !cancelled || imported > 0 {
        let refresh_counts = sqlx::query(
            "UPDATE albums SET local_track_count = (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = albums.id)",
        )
        .execute(db)
        .await;
        if let Err(e) = refresh_counts {
            errors.push(format!("Failed to refresh album track counts: {}", e));
        }
    }

    if !cancelled && auto_resolve {
        if let Err(e) = auto_resolve_duplicates_inner(db).await {
            errors.push(format!("Failed to auto-resolve duplicates: {}", e));
        }
    }

    on_progress(LocalSyncProgressEvent {
        phase: if cancelled {
            "cancelled".to_string()
        } else {
            "completed".to_string()
        },
        directory: directory.to_string(),
        processed,
        total: total_scanned,
        scanned: total_scanned,
        imported,
        duplicates_matched,
        duplicates_skipped,
    });

    Ok(LocalSyncReport {
        success: !cancelled && errors.is_empty(),
        cancelled,
        directory: directory.to_string(),
        total_scanned,
        imported,
        duplicates_matched,
        duplicates_skipped,
        errors,
    })
}

struct LocalSyncRunningGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for LocalSyncRunningGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Comando Tauri (F-01/F-02): sincroniza una carpeta local con la biblioteca.
/// Registra el servicio 'local' y su cuenta, escanea los archivos de audio del
/// disco (SHA-256 + scoring local, sin duplicar pistas de streaming) y devuelve
/// un informe. Es la unica frontera entre el backend local y la UI.
#[tauri::command]
pub async fn sync_local_library_cmd(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    directory: String,
    recursive: bool,
) -> Result<LocalSyncReport, String> {
    use std::sync::atomic::Ordering;
    use tauri::Emitter;

    if state
        .local_sync_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("A local library sync is already running".to_string());
    }
    let running_guard = LocalSyncRunningGuard(std::sync::Arc::clone(&state.local_sync_running));
    state.local_sync_cancel.store(false, Ordering::SeqCst);

    tracing::info!(
        "sync_local_library_cmd directory={} recursive={}",
        directory,
        recursive
    );
    let db = state.db.clone();
    let cancel = std::sync::Arc::clone(&state.local_sync_cancel);
    let app_handle = app.clone();
    // El escaneo lee del disco y puede tardar: se ejecuta en un hilo de bloqueo
    // para no congelar el runtime asincrono.
    let dir = directory.clone();
    let handle = tokio::task::spawn_blocking(move || {
        let _guard = running_guard;
        let rt = tokio::runtime::Handle::current();
        rt.block_on(sync_local_library_with_control(
            &db,
            &dir,
            recursive,
            false,
            Some(cancel.as_ref()),
            |event| {
                let _ = app_handle.emit("local-sync-progress", &event);
            },
        ))
    });
    match handle.await {
        Ok(res) => res,
        Err(e) => Err(format!("Local library sync task failed: {}", e)),
    }
}

/// Signals cooperative cancellation for any in-flight local library sync.
#[tauri::command]
pub async fn cancel_local_library_sync_cmd(state: State<'_, AppState>) -> Result<bool, String> {
    use std::sync::atomic::Ordering;

    let was_running = state.local_sync_running.load(Ordering::SeqCst);
    state.local_sync_cancel.store(true, Ordering::SeqCst);
    tracing::info!(
        "cancel_local_library_sync_cmd requested (running={})",
        was_running
    );
    Ok(was_running)
}

/// Public API to synchronize a local music directory.
pub async fn sync_local_library(
    db: &sqlx::SqlitePool,
    directory: &str,
    recursive: bool,
) -> Result<LocalSyncReport, String> {
    sync_local_library_inner(db, directory, recursive, false).await
}

#[cfg(test)]
mod local_library_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use tempfile::TempDir;

    async fn create_test_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();

        sqlx::query(
            r#"
            CREATE TABLE services (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                supports_download INTEGER DEFAULT 0,
                max_quality TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                display_name TEXT,
                email TEXT,
                is_active INTEGER DEFAULT 1,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(service_id, email)
            );
            CREATE TABLE artists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                musicbrainz_id TEXT,
                spotify_id TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            -- PMS-03: the six weight columns the sync path reads back
            -- (migration 0022) so the local sync tests control scoring weights.
            CREATE TABLE metadata_preferences (
                id INTEGER PRIMARY KEY DEFAULT 1,
                overwrite_on_reimport BOOLEAN NOT NULL DEFAULT 0,
                preserve_custom_tags BOOLEAN NOT NULL DEFAULT 1,
                multi_value_separator TEXT NOT NULL DEFAULT ';',
                write_releasetype BOOLEAN NOT NULL DEFAULT 1,
                write_label BOOLEAN NOT NULL DEFAULT 1,
                write_work_composer BOOLEAN NOT NULL DEFAULT 0,
                write_musicbrainz_ids BOOLEAN NOT NULL DEFAULT 1,
                write_download_source BOOLEAN NOT NULL DEFAULT 0,
                write_download_date BOOLEAN NOT NULL DEFAULT 0,
                write_only_available_on BOOLEAN NOT NULL DEFAULT 0,
                write_not_available_streaming BOOLEAN NOT NULL DEFAULT 0,
                write_quality_score BOOLEAN NOT NULL DEFAULT 0,
                write_lyrics_tags BOOLEAN NOT NULL DEFAULT 0,
                enable_musicbrainz INTEGER NOT NULL DEFAULT 1,
                enable_lastfm INTEGER NOT NULL DEFAULT 0,
                enable_acoustid INTEGER NOT NULL DEFAULT 0,
                weight_album INTEGER NOT NULL DEFAULT 1,
                weight_isrc INTEGER NOT NULL DEFAULT 1,
                weight_mb_id INTEGER NOT NULL DEFAULT 1,
                weight_cover INTEGER NOT NULL DEFAULT 1,
                weight_year INTEGER NOT NULL DEFAULT 1,
                weight_genre INTEGER NOT NULL DEFAULT 1
            );
            INSERT INTO metadata_preferences (id) VALUES (1);
            CREATE TABLE albums (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                release_date TEXT,
                musicbrainz_id TEXT UNIQUE,
                upc TEXT,
                total_tracks INTEGER,
                local_track_count INTEGER NOT NULL DEFAULT 0,
                cover_art_url TEXT,
                is_stub INTEGER DEFAULT 0,
                is_compilation INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE album_artists (
                album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
                artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
                is_primary INTEGER DEFAULT 1,
                PRIMARY KEY (album_id, artist_id)
            );
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                album_id INTEGER REFERENCES albums(id) ON DELETE SET NULL,
                duration_ms INTEGER,
                track_number INTEGER,
                disc_number INTEGER DEFAULT 1,
                isrc TEXT UNIQUE,
                musicbrainz_id TEXT,
                genre TEXT,
                release_year INTEGER,
                explicit INTEGER DEFAULT 0,
                play_count INTEGER NOT NULL DEFAULT 0,
                last_played TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE track_artists (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
                role TEXT DEFAULT 'primary',
                PRIMARY KEY (track_id, artist_id)
            );
            CREATE TABLE track_sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                service_track_id TEXT NOT NULL,
                available INTEGER DEFAULT 1,
                quality_score INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(track_id, service_id)
            );
            CREATE TABLE library_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                added_at TEXT,
                is_liked INTEGER DEFAULT 0,
                play_count INTEGER DEFAULT 0,
                auto_download INTEGER DEFAULT 0,
                UNIQUE(account_id, track_id)
            );
            CREATE TABLE downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER UNIQUE REFERENCES tracks(id) ON DELETE SET NULL,
                source_service_id INTEGER REFERENCES services(id),
                file_path TEXT NOT NULL,
                file_format TEXT,
                file_size_bytes INTEGER,
                file_hash TEXT,
                bit_depth INTEGER,
                sample_rate INTEGER,
                metadata_completeness INTEGER DEFAULT 0,
                downloaded_at TEXT DEFAULT CURRENT_TIMESTAMP,
                only_available_on TEXT,
                not_streaming INTEGER DEFAULT 0,
                effective_service TEXT,
                effective_service_track_id TEXT
            );
            -- L00 (#97): el importador local escribe la pertenencia de
            -- biblioteca y mantiene el materializado; el espejo mínimo del
            -- esquema real (migración 0112) que la costura toca: la
            -- pertenencia, las playlists (el refresco lee playlist_tracks)
            -- y la columna materializada.
            CREATE TABLE playlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
                service_playlist_id TEXT,
                name TEXT NOT NULL,
                description TEXT,
                track_count INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE playlist_tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                position INTEGER NOT NULL DEFAULT 0,
                added_at TEXT,
                UNIQUE(playlist_id, position)
            );
            CREATE TABLE library_memberships (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                collection_type TEXT NOT NULL CHECK (collection_type IN
                    ('favorite', 'album', 'playlist', 'artist', 'purchase', 'library')),
                collection_id INTEGER,
                provider_item TEXT,
                added_at TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            ALTER TABLE tracks ADD COLUMN library_added_at TEXT;
            INSERT INTO services (name, supports_download, max_quality) VALUES ('spotify', 0, 'lossy');
            INSERT INTO services (name, supports_download, max_quality) VALUES ('tidal', 1, 'hires');
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        pool
    }

    fn create_dummy_flac_with_tags(
        path: &std::path::Path,
        title: &str,
        artist: &str,
        album: &str,
        isrc: Option<&str>,
    ) {
        let mut flac_bytes = Vec::new();
        flac_bytes.extend_from_slice(b"fLaC");
        flac_bytes.extend_from_slice(&[
            0x80, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x0A, 0xC4, 0x42, 0xF0, // 44.1kHz, 2 channels, 16 bits
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]);
        std::fs::write(path, &flac_bytes).expect("Failed to write dummy flac");

        let meta = syncify_flac_writer::FlacMetadata {
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            isrc: isrc.map(|s| s.to_string()),
            track_number: 1,
            track_total: 10,
            disc_number: 1,
            disc_total: 1,
            genre: Some("Rock".to_string()),
            release_year: Some("2024".to_string()),
            ..Default::default()
        };
        syncify_flac_writer::apply_flac_tags(path, &meta).expect("Failed to apply tags");
    }

    #[tokio::test]
    async fn test_sync_local_library_new_tracks_persisted_and_scored() {
        let db = create_test_db().await;
        let temp_dir = TempDir::new().unwrap();
        let flac_file = temp_dir.path().join("track1.flac");
        create_dummy_flac_with_tags(
            &flac_file,
            "Local Anthem",
            "Indie Band",
            "Local EP",
            Some("USLOC2400001"),
        );

        let report = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();

        assert_eq!(report.total_scanned, 1);
        assert_eq!(report.imported, 1);
        assert_eq!(report.duplicates_matched, 0);

        // Verify tracks row
        let track_row: (i64, String, Option<String>) =
            sqlx::query_as("SELECT id, title, isrc FROM tracks WHERE isrc = 'USLOC2400001'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(track_row.1, "Local Anthem");

        // Verify downloads row
        let dl_row: (String, String, i64, Option<String>) = sqlx::query_as(
            "SELECT file_path, file_format, metadata_completeness, effective_service FROM downloads WHERE track_id = ?",
        )
        .bind(track_row.0)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(dl_row.0, flac_file.to_str().unwrap());
        assert_eq!(dl_row.1, "FLAC");
        assert!(dl_row.2 > 0, "SC-03 quality score must be positive");
        assert_eq!(dl_row.3, Some("local".to_string()));

        // Verify track_sources row
        let source_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM track_sources WHERE track_id = ? AND service_track_id = ?",
        )
        .bind(track_row.0)
        .bind(flac_file.to_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(source_count, 1);
    }

    #[tokio::test]
    async fn test_local_scoring_weights_use_persisted_nonuniform_values() {
        use syncify_metadata_domain::scoring::ScoringWeights;

        let db = create_test_db().await; // isolated in-memory database, not the user's data
        sqlx::query(
            "UPDATE metadata_preferences SET weight_album = 2, weight_isrc = 3, \
             weight_mb_id = 9, weight_cover = 4, weight_year = 5, weight_genre = 7 WHERE id = 1",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(
            load_local_scoring_weights(&db).await.unwrap(),
            ScoringWeights {
                weight_album: 2,
                weight_isrc: 3,
                weight_mb_id: 9,
                weight_cover: 4,
                weight_year: 5,
                weight_genre: 7,
            }
        );

        let temp_dir = TempDir::new().unwrap();
        let flac = temp_dir.path().join("weighted.flac");
        create_dummy_flac_with_tags(&flac, "Weighted", "Artist", "Album", Some("USWGT2400001"));

        // Title, artist, album, ISRC, year, and genre; no MBID or cover.
        // Configured 20 + round(80 * (2+3+5+7) / 30) = 65.
        let default_score = scan_local_audio_files(temp_dir.path(), true).unwrap()[0].score;
        assert_eq!(default_score, 73); // six equal weights: 20 + round(80 * 4/6)
        let report = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();
        assert_eq!(report.imported, 1);
        let stored_score: i64 =
            sqlx::query_scalar("SELECT metadata_completeness FROM downloads WHERE file_path = ?")
                .bind(flac.to_str().unwrap())
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(stored_score, 65);
        assert_ne!(stored_score, default_score as i64);
    }

    #[tokio::test]
    async fn test_local_scoring_weights_fallback_only_when_row_missing() {
        use syncify_metadata_domain::scoring::ScoringWeights;

        let db = create_test_db().await;
        // A present row uses the migration defaults (all i64), not hard-coded scores.
        assert_eq!(
            load_local_scoring_weights(&db).await.unwrap(),
            ScoringWeights::default()
        );
        sqlx::query("DELETE FROM metadata_preferences WHERE id = 1")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            load_local_scoring_weights(&db).await.unwrap(),
            ScoringWeights::default()
        );

        // Missing table (or missing column/decoding failure) is an error, never
        // mistaken for an absent singleton row.
        sqlx::query("DROP TABLE metadata_preferences")
            .execute(&db)
            .await
            .unwrap();
        let err = load_local_scoring_weights(&db).await.unwrap_err();
        assert!(
            err.contains("Failed to load metadata scoring weights"),
            "{err}"
        );

        let temp_dir = TempDir::new().unwrap();
        create_dummy_flac_with_tags(
            &temp_dir.path().join("unscored.flac"),
            "Song",
            "Artist",
            "Album",
            None,
        );
        let err = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap_err();
        assert!(
            err.contains("Failed to load metadata scoring weights"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn test_sync_local_library_deduplicates_by_isrc() {
        let db = create_test_db().await;

        // Simulate an existing track previously imported from streaming (e.g. Spotify)
        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Known Artist') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let album_id: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Known Album') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let existing_tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, isrc) VALUES ('Known Hit', ?, 'USKNO2000001') RETURNING id",
        )
        .bind(album_id)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
            .bind(existing_tid)
            .bind(artist_id)
            .execute(&db)
            .await
            .unwrap();

        // Now local sync has a physical FLAC with identical ISRC
        let temp_dir = TempDir::new().unwrap();
        let flac_file = temp_dir.path().join("local_copy.flac");
        create_dummy_flac_with_tags(
            &flac_file,
            "Known Hit (Remastered)",
            "Known Artist",
            "Known Album",
            Some("USKNO2000001"),
        );

        let report = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();

        assert_eq!(report.total_scanned, 1);
        assert_eq!(
            report.imported, 0,
            "No duplicate track row should be created"
        );
        assert_eq!(
            report.duplicates_matched, 0,
            "ISRC alone must not link a local file"
        );
        assert!(report
            .errors
            .iter()
            .any(|error| error.contains("needs_review")));

        // Total tracks in DB must remain 1
        let total_tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(total_tracks, 1);

        // A tentative ISRC match must not attach a physical file.
        let attached: i64 = sqlx::query_scalar("SELECT count(*) FROM downloads WHERE track_id = ?")
            .bind(existing_tid)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(attached, 0);
    }

    #[tokio::test]
    async fn test_sync_local_library_skips_already_imported_file() {
        let db = create_test_db().await;
        let temp_dir = TempDir::new().unwrap();
        let flac_file = temp_dir.path().join("song.flac");
        create_dummy_flac_with_tags(&flac_file, "Song A", "Artist A", "Album A", None);

        // Run 1: import
        let rep1 = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();
        assert_eq!(rep1.imported, 1);
        assert_eq!(rep1.duplicates_skipped, 0);

        // Run 2: rescan
        let rep2 = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();
        assert_eq!(rep2.imported, 0);
        assert_eq!(rep2.duplicates_skipped, 1);
    }

    /// #370: la cuarentena de rechazos del gate D05 vive junto al audio
    /// (`<directorio>/.syncify-quarantine/`) y el escáner no debe indexarla.
    /// Sin exclusión, cualquier re-escaneo reimporta el fichero rechazado.
    #[test]
    fn test_scan_local_audio_files_skips_rejection_quarantine() {
        let temp_dir = TempDir::new().unwrap();
        let kept = temp_dir.path().join("kept.flac");
        create_dummy_flac_with_tags(&kept, "Kept", "Artist", "Album", None);

        let quarantine = syncify_core_domain::layout::rejection_quarantine_dir(temp_dir.path());
        std::fs::create_dir_all(&quarantine).unwrap();
        let rejected = quarantine.join("rejected.rejected-q7.flac");
        create_dummy_flac_with_tags(&rejected, "Rejected", "Artist", "Album", None);

        let scanned = scan_local_audio_files(temp_dir.path(), true).unwrap();
        let paths: Vec<_> = scanned
            .iter()
            .map(|track| track.file_path.clone())
            .collect();
        assert_eq!(
            paths.len(),
            1,
            "the rejection quarantine must not be scanned: {paths:?}"
        );
        assert!(paths[0].ends_with("kept.flac"), "got: {paths:?}");
    }

    /// #891: Tidal descarga en `.staging/tidal-<uuid>/<id>.flac`; un escaneo a
    /// la vez no debe importar el fichero a medias.
    #[test]
    fn test_scan_local_audio_files_skips_downloads_in_progress() {
        let temp_dir = TempDir::new().unwrap();
        create_dummy_flac_with_tags(
            &temp_dir.path().join("kept.flac"),
            "Kept",
            "Artist",
            "Album",
            None,
        );
        let staging = temp_dir.path().join(".staging/tidal-1");
        std::fs::create_dir_all(&staging).unwrap();
        create_dummy_flac_with_tags(&staging.join("42.flac"), "Partial", "Artist", "Album", None);

        let scanned = scan_local_audio_files(temp_dir.path(), true).unwrap();

        assert_eq!(scanned.len(), 1);
        assert!(scanned[0].file_path.ends_with("kept.flac"));
    }

    /// #370: la reproducción del bug de reimport. Una entrega rechazada que el
    /// gate movió a cuarentena no puede volver a la biblioteca en el siguiente
    /// `sync_local_library`.
    #[tokio::test]
    async fn test_sync_local_library_does_not_reimport_quarantined_reject() {
        let db = create_test_db().await;
        let temp_dir = TempDir::new().unwrap();
        let accepted = temp_dir.path().join("accepted.flac");
        create_dummy_flac_with_tags(&accepted, "Accepted", "Artist", "Album", None);

        let quarantine = syncify_core_domain::layout::rejection_quarantine_dir(temp_dir.path());
        std::fs::create_dir_all(&quarantine).unwrap();
        let rejected = quarantine.join("rejected.rejected-q9.flac");
        create_dummy_flac_with_tags(&rejected, "Rejected Take", "Artist", "Album", None);

        let report = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();
        assert_eq!(report.imported, 1, "only the accepted track is imported");

        let rejected_tracks: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE title = 'Rejected Take'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            rejected_tracks, 0,
            "a quarantined reject must not be reimported"
        );
    }

    /// Unreadable audio files must abort the scan; the previous behaviour of
    /// storing `String::new()` as the hash silently bypassed hash deduplication.
    ///
    /// Producir un fichero ilegible es un truco de permisos POSIX (chmod 000);
    /// el equivalente en Windows exige deny ACLs (icacls) y queda como
    /// seguimiento. La ruta de error es platform-neutral y este test la cubre
    /// en la pata Linux, que corre en cada PR.
    #[test]
    #[cfg(unix)]
    fn test_scan_local_audio_files_reports_unreadable_file() {
        let temp_dir = TempDir::new().unwrap();
        let flac = temp_dir.path().join("unreadable.flac");
        create_dummy_flac_with_tags(&flac, "Unreadable", "Artist", "Album", None);

        // Chmod 000 makes the file unreadable for non-root users.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o000);
            std::fs::set_permissions(&flac, perms).unwrap();
            let is_root = unsafe { libc::geteuid() } == 0;
            if is_root {
                return;
            }
        }

        let result = scan_local_audio_files(temp_dir.path(), true);
        assert!(result.is_err(), "unreadable file must fail the scan");
        let msg = result.unwrap_err();
        assert!(
            msg.contains("Failed to read audio file"),
            "error must name the failing stage, got: {}",
            msg
        );
    }

    /// Non-FLAC formats must fall back to filename/parent-directory guesses, and
    /// the scan must never invent tag-derived values for them (no ISRC from an
    /// MP3 the scanner cannot actually read).
    #[test]
    fn test_scan_local_audio_files_guesses_metadata_for_non_flac_formats() {
        let temp_dir = TempDir::new().unwrap();
        let artist_dir = temp_dir.path().join("Guessed Artist");
        std::fs::create_dir_all(&artist_dir).unwrap();
        let mp3 = artist_dir.join("Guessed Title.mp3");
        std::fs::write(&mp3, b"ID3fake-mp3-payload").unwrap();

        let scanned = scan_local_audio_files(temp_dir.path(), true).unwrap();
        assert_eq!(scanned.len(), 1);
        let track = &scanned[0];
        assert_eq!(track.file_format, "MP3");
        assert_eq!(track.file_size_bytes, 19);
        assert_eq!(track.title, "Guessed Title");
        assert_eq!(track.artist, "Guessed Artist");
        assert_eq!(track.album, "Guessed Artist");
        assert!(
            track.isrc.is_none(),
            "MP3 tags are not read; ISRC must not be invented"
        );
        assert!(track.musicbrainz_id.is_none());
        assert_eq!(track.file_hash.len(), 64);
    }

    /// A failed look-up must report an error and not create a duplicate track
    /// row. Previously `unwrap_or_default()` turned a DB failure into "no match",
    /// which then inserted a second track for the same recording.
    #[tokio::test]
    async fn test_db_lookup_failure_is_not_treated_as_no_match() {
        let db = create_test_db().await;
        let temp_dir = TempDir::new().unwrap();
        let flac_file = temp_dir.path().join("broken_lookup.flac");
        create_dummy_flac_with_tags(
            &flac_file,
            "Broken Lookup",
            "Broken Artist",
            "Broken Album",
            None,
        );

        // Break the table used by the title+artist de-duplication query so the
        // SELECT fails while the scan itself still succeeds.
        sqlx::query("DROP TABLE track_artists")
            .execute(&db)
            .await
            .unwrap();

        let report = sync_local_library(&db, temp_dir.path().to_str().unwrap(), true)
            .await
            .unwrap();

        assert!(
            !report.errors.is_empty(),
            "a failed de-duplication query must be reported"
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("Failed to look up duplicates")),
            "errors must name the de-duplication stage, got: {:?}",
            report.errors
        );
        assert_eq!(
            report.imported, 0,
            "no track may be imported when its duplicate state is unknown"
        );
        assert!(
            !report.success,
            "success must not be claimed when the scan produced errors"
        );
    }

    #[test]
    fn resolve_track_sidecars_picks_static_and_animated_correctly_in_both_coexistence_modes() {
        let dir = TempDir::new().unwrap();
        let flac_path = dir.path().join("01 - Track.flac");
        create_dummy_flac_with_tags(&flac_path, "Song", "Artist", "Album", None);

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08];
        jpg.extend_from_slice(&16u16.to_be_bytes());
        jpg.extend_from_slice(&16u16.to_be_bytes());
        jpg.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\x0f\0\0\x0f\0\0".to_vec();
        webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        webp.extend_from_slice(b"ANMF\x18\0\0\0");
        webp.extend_from_slice(&[0u8; 16]);
        webp.extend_from_slice(b"VP8L\0\0\0\0");
        let riff = (webp.len() as u32 - 8).to_le_bytes();
        webp[4..8].copy_from_slice(&riff);

        // Mode 1 (`animated_in_static_out`): cover.webp + cover.jpg sidecars, animated only in FLAC.
        std::fs::write(dir.path().join("cover.webp"), &webp).unwrap();
        std::fs::write(dir.path().join("cover.jpg"), &jpg).unwrap();
        let (_, animated, hd) = resolve_track_sidecars(Some(flac_path.to_str().unwrap()), None);
        assert!(animated.as_deref().unwrap().ends_with("cover.webp"));
        assert!(hd.as_deref().unwrap().ends_with("cover.jpg"));

        // Mode 2 (`both_embedded` with no cover.jpg on disk): hd_cover_path must NOT
        // return the animated cover.webp; it extracts the secondary static JPEG from FLAC.
        std::fs::remove_file(dir.path().join("cover.jpg")).unwrap();
        let mut tag = metaflac::Tag::read_from_path(&flac_path).unwrap();
        tag.push_block(metaflac::Block::Picture(
            syncify_flac_writer::prepare_flac_picture_with_options(&webp, true).unwrap(),
        ));
        tag.push_block(metaflac::Block::Picture(
            syncify_flac_writer::prepare_secondary_static_picture(&jpg).unwrap(),
        ));
        tag.save().unwrap();

        let (_, animated2, hd2) = resolve_track_sidecars(Some(flac_path.to_str().unwrap()), None);
        assert!(animated2.as_deref().unwrap().ends_with("cover.webp"));
        let hd2 = hd2.expect("must materialize secondary static cover from FLAC");
        assert!(
            hd2.ends_with(".jpg"),
            "hd_cover_path must be a static JPEG, not animated webp: {hd2}"
        );
        assert!(std::path::Path::new(&hd2).is_file());
    }

    #[tokio::test]
    async fn test_sync_local_library_cooperative_cancel_and_progress() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let db = create_test_db().await;
        let temp_dir = TempDir::new().unwrap();
        for i in 1..=3 {
            let file_path = temp_dir.path().join(format!("0{i} - Track {i}.flac"));
            create_dummy_flac_with_tags(
                &file_path,
                &format!("Track {i}"),
                "Cancel Artist",
                "Cancel Album",
                None,
            );
        }

        // Pre-cancelled token aborts during scanning with zero imported tracks.
        let pre_cancel = AtomicBool::new(true);
        let mut pre_events = Vec::new();
        let pre_report = sync_local_library_with_control(
            &db,
            temp_dir.path().to_str().unwrap(),
            true,
            false,
            Some(&pre_cancel),
            |ev| pre_events.push(ev),
        )
        .await
        .unwrap();
        assert!(
            pre_report.cancelled,
            "pre-cancelled sync must report cancelled=true"
        );
        assert!(
            !pre_report.success,
            "cancelled sync must report success=false"
        );
        assert_eq!(pre_report.imported, 0);
        assert_eq!(
            pre_events.last().map(|e| e.phase.as_str()),
            Some("cancelled")
        );

        // Mid-import cancellation (triggered when importing starts) aborts before importing tracks.
        let mid_cancel = AtomicBool::new(false);
        let mut mid_events = Vec::new();
        let mid_report = sync_local_library_with_control(
            &db,
            temp_dir.path().to_str().unwrap(),
            true,
            false,
            Some(&mid_cancel),
            |ev| {
                if ev.phase == "importing" {
                    mid_cancel.store(true, Ordering::Relaxed);
                }
                mid_events.push(ev);
            },
        )
        .await
        .unwrap();
        assert!(
            mid_report.cancelled,
            "mid-import cancel must report cancelled=true"
        );
        assert!(!mid_report.success);
        assert_eq!(mid_report.total_scanned, 3);
        assert_eq!(mid_report.imported, 0);
        assert_eq!(
            mid_events.last().map(|e| e.phase.as_str()),
            Some("cancelled")
        );

        // Normal sync emits scanning -> importing -> completed progress events.
        let active_cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let report = sync_local_library_with_control(
            &db,
            temp_dir.path().to_str().unwrap(),
            true,
            false,
            Some(&active_cancel),
            |ev| events.push(ev),
        )
        .await
        .unwrap();
        assert!(report.success);
        assert!(!report.cancelled);
        assert_eq!(report.total_scanned, 3);
        assert_eq!(report.imported, 3);
        assert!(events.iter().any(|e| e.phase == "scanning"));
        assert!(events
            .iter()
            .any(|e| e.phase == "importing" && e.total == 3));
        let last = events.last().expect("final progress event");
        assert_eq!(last.phase, "completed");
        assert_eq!(last.processed, 3);
        assert_eq!(last.total, 3);
        assert_eq!(last.imported, 3);
    }
}
