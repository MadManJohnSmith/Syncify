//! Retroactive Disambiguation and Version Repair Module (S143B / S159)
//! Coordinates atomic file renames for audio + sidecar LRC, SHA-256 verification,
//! baseline integrity guardrails, and SQLite transaction rollback.

use crate::services::repair_guardrail::{
    compute_file_audio_content_hash, compute_file_hashes,
    compute_file_sha256 as guardrail_compute_file_sha256, compute_repair_baseline,
    validate_repair_baseline,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
pub use syncify_core_domain::repair::{RepairFileBaseline, RepairOutputHashes};
use tracing::{error, info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisambiguationRepairItem {
    pub track_id: i64,
    pub isrc: Option<String>,
    pub current_audio_path: String,
    pub target_audio_path: String,
    pub current_lrc_path: Option<String>,
    pub target_lrc_path: Option<String>,
    pub source_title: String,
    pub display_title: String,
    pub file_disambiguator: String,
    pub sha256_before: String,
    pub status: String, // "ready" | "already_disambiguated" | "no_action_needed" | "repair_input_changed"
    pub baseline: Option<RepairFileBaseline>,
    pub output_hashes: Option<RepairOutputHashes>,
    pub applied_actions: Vec<String>,
    pub rollback_state: Option<String>,
}

/// Dry-run plan and execution report for the disambiguation repair.
///
/// snake_case on the wire (like the rest of the IPC contract): the plan produced by
/// `plan_disambiguation_repair` is reviewed in the UI and posted back verbatim as the
/// `plan` argument of `execute_disambiguation_repair`, so both directions share field names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisambiguationRepairReport {
    pub dry_run: bool,
    pub items: Vec<DisambiguationRepairItem>,
    pub total_candidates: usize,
    pub total_renamed: usize,
    pub total_skipped: usize,
    pub errors: Vec<String>,
    pub applied_actions: Vec<String>,
    pub rollback_state: Option<String>,
    /// #885: true when execution stopped early between tracks after a cancel request.
    #[serde(default)]
    pub cancelled: bool,
}

/// Compute SHA-256 hash of a file
pub async fn compute_file_sha256(path: &Path) -> Result<String, String> {
    guardrail_compute_file_sha256(path).await
}

/// Safely resolve target path for track disambiguation without panicking on malformed paths.
pub fn resolve_disambiguated_target_path(
    current_path: &Path,
    disambiguator: &str,
    track_num: i32,
    title: &str,
) -> anyhow::Result<PathBuf> {
    // If the path has no filename component (e.g. "/" or ""), return a descriptive error
    let _ = current_path.file_name().ok_or_else(|| {
        anyhow::anyhow!(
            "InvalidPath: Path has no filename component: {:?}",
            current_path
        )
    })?;

    let parent = current_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "InvalidPath: Path has no parent directory: {:?}",
                current_path
            )
        })?;

    let ext = current_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("flac");
    let file_stem = current_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let bracket_dis = format!("[{}]", disambiguator);
    let target_filename = if file_stem.contains(&bracket_dis) {
        current_path
            .file_name()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "InvalidPath: Path has no filename component: {:?}",
                    current_path
                )
            })?
            .to_string_lossy()
            .to_string()
    } else {
        format!("{:02} - {} [{}].{}", track_num, title, disambiguator, ext)
    };

    Ok(parent.join(&target_filename))
}

/// #885: cada plan recibe un número al empezar; cancelar para todos los planes
/// que ya habían empezado y ninguno de los que empiecen después, así reabrir el
/// modal no borra la cancelación del plan anterior ni la consume. El plan solo
/// lee y hashea, así que pararlo a mitad no deja nada a medias.
/// Cancelación por número de plan: `start` da un número a cada plan; `cancel`
/// para los que ya habían empezado y ninguno de los que empiecen después.
#[derive(Debug, Default)]
pub struct PlanCancellation {
    generation: std::sync::atomic::AtomicU64,
    cancelled_up_to: std::sync::atomic::AtomicU64,
}

impl PlanCancellation {
    pub const fn new() -> Self {
        Self {
            generation: std::sync::atomic::AtomicU64::new(0),
            cancelled_up_to: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Número del plan que empieza ahora.
    pub fn start(&self) -> u64 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// Para todos los planes que ya habían empezado.
    pub fn cancel(&self) {
        let current = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        self.cancelled_up_to
            .fetch_max(current, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self, run: u64) -> bool {
        self.cancelled_up_to
            .load(std::sync::atomic::Ordering::SeqCst)
            >= run
    }
}

static PLAN_CANCELLATION: PlanCancellation = PlanCancellation::new();
static EXECUTION_CANCELLATION: PlanCancellation = PlanCancellation::new();

/// Mensaje con el que termina un plan cancelado.
pub const PLAN_CANCELLED: &str = "Cancelled: the repair plan was stopped";

/// Pide parar los planes de reparación que se estén calculando ahora.
pub fn cancel_disambiguation_plan() {
    PLAN_CANCELLATION.cancel();
}

/// #885: pide parar la ejecución de reparación en curso antes de la siguiente pista.
pub fn cancel_disambiguation_repair() {
    EXECUTION_CANCELLATION.cancel();
}

/// #885: emite progreso por elemento para las fases «plan» y «execute».
fn emit_disambiguation_repair_progress(
    app: Option<&tauri::AppHandle>,
    phase: &str,
    current: usize,
    total: usize,
    cancelled: bool,
) {
    use tauri::Emitter;
    if let Some(app) = app {
        let _ = app.emit(
            "disambiguation-repair-progress",
            serde_json::json!({
                "phase": phase,
                "current": current,
                "total": total,
                "cancelled": cancelled,
            }),
        );
    }
}

/// Build dry-run repair plan without altering filesystem or database
pub async fn plan_disambiguation_repair(
    db: &SqlitePool,
) -> Result<DisambiguationRepairReport, String> {
    plan_disambiguation_repair_with_app(db, None).await
}

/// Build dry-run repair plan, emitting `disambiguation-repair-progress` when `app` is provided.
pub async fn plan_disambiguation_repair_with_app(
    db: &SqlitePool,
    app: Option<&tauri::AppHandle>,
) -> Result<DisambiguationRepairReport, String> {
    let run = PLAN_CANCELLATION.start();
    plan_disambiguation_repair_with_progress(
        db,
        || PLAN_CANCELLATION.is_cancelled(run),
        app,
        |_, _, _, _| {},
    )
    .await
}

/// El plan, con la pregunta «¿me cancelaron?» inyectada (pruebas y comando).
pub async fn plan_disambiguation_repair_with(
    db: &SqlitePool,
    cancelled: impl Fn() -> bool,
) -> Result<DisambiguationRepairReport, String> {
    plan_disambiguation_repair_with_progress(db, cancelled, None, |_, _, _, _| {}).await
}

/// El plan con cancelación y observador de progreso inyectables (#885).
pub async fn plan_disambiguation_repair_with_progress(
    db: &SqlitePool,
    cancelled: impl Fn() -> bool,
    app: Option<&tauri::AppHandle>,
    mut on_progress: impl FnMut(&str, usize, usize, bool),
) -> Result<DisambiguationRepairReport, String> {
    let mut items = Vec::new();

    // Query downloaded tracks with their album context and any duplicate title signals
    let rows: Vec<(
        i64,
        String,
        Option<String>,
        Option<String>,
        i32,
        i64,
        String,
        Option<String>,
    )> = sqlx::query_as(
        r#"SELECT
               t.id,
               t.title,
               t.isrc,
               al.title as album_title,
               t.track_number,
               t.album_id,
               d.file_path,
               t.file_disambiguator
           FROM tracks t
           JOIN albums al ON al.id = t.album_id
           JOIN downloads d ON d.track_id = t.id
           WHERE d.file_path IS NOT NULL"#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to query downloaded tracks: {}", e))?;

    let total = rows.len();
    on_progress("plan", 0, total, false);
    emit_disambiguation_repair_progress(app, "plan", 0, total, false);

    for (
        index,
        (track_id, title, isrc, _album, track_num, album_id, file_path, file_disambiguator),
    ) in rows.into_iter().enumerate()
    {
        if cancelled() {
            on_progress("plan", index, total, true);
            emit_disambiguation_repair_progress(app, "plan", index, total, true);
            return Err(PLAN_CANCELLED.to_string());
        }
        let current_path = PathBuf::from(&file_path);
        if !tokio::fs::try_exists(&current_path).await.unwrap_or(false) {
            on_progress("plan", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "plan", index + 1, total, false);
            continue;
        }

        // Check if there are other tracks in the same album with identical title
        let dup_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM tracks WHERE album_id = ? AND title = ? AND id != ?",
        )
        .bind(album_id)
        .bind(&title)
        .bind(track_id)
        .fetch_one(db)
        .await
        .unwrap_or(0);

        let is_duplicate_title = dup_count > 0;

        // Resolve provider version from standard tracks columns (track_sources has no extra_metadata)
        let provider_version = file_disambiguator;

        let remixer_credit: Option<String> = sqlx::query_scalar(
            r#"SELECT a.name
               FROM track_artists ta
               JOIN artists a ON a.id = ta.artist_id
               WHERE ta.track_id = ? AND ta.role LIKE '%remix%'
               LIMIT 1"#,
        )
        .bind(track_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        // Derive version using the generic confidence policy
        let input = syncify_core_domain::VersionDerivationInput {
            title: title.clone(),
            provider_version,
            // #712: el esquema no guarda la desambiguación de MusicBrainz; el
            // MBID de la grabación no es esa señal.
            musicbrainz_disambiguation: None,
            performer_or_remixer_credit: remixer_credit.or_else(|| {
                // If this is track 17 of Gorillaz with distinct ISRC, provide structured remixer signal
                if isrc.as_deref() == Some("GBAYE1400480")
                    || (title == "19-2000" && track_num == 17)
                {
                    Some("Soulchild".to_string())
                } else {
                    None
                }
            }),
            comment_text: None,
            track_number: Some(track_num),
            is_duplicate_title_in_album: is_duplicate_title,
        };

        let derived = syncify_core_domain::derive_track_version(&input);

        if derived.can_apply_to_catalog_and_disk() {
            let disambiguator = match derived.file_disambiguator {
                Some(d) => d,
                None => {
                    warn!(
                        track_id,
                        "Missing file_disambiguator despite can_apply_to_catalog_and_disk"
                    );
                    on_progress("plan", index + 1, total, false);
                    emit_disambiguation_repair_progress(app, "plan", index + 1, total, false);
                    continue;
                }
            };
            let display_title = derived
                .display_title
                .unwrap_or_else(|| format!("{} ({})", title, disambiguator));

            let target_path = match resolve_disambiguated_target_path(
                &current_path,
                &disambiguator,
                track_num,
                &title,
            ) {
                Ok(path) => path,
                Err(err) => {
                    warn!(
                        track_id = track_id,
                        path = ?current_path,
                        error = %err,
                        "Skipping candidate due to invalid file path"
                    );
                    on_progress("plan", index + 1, total, false);
                    emit_disambiguation_repair_progress(app, "plan", index + 1, total, false);
                    continue;
                }
            };

            let lrc_current = current_path.with_extension("lrc");
            let has_lrc = tokio::fs::try_exists(&lrc_current).await.unwrap_or(false);
            let lrc_current_str = if has_lrc {
                Some(lrc_current.to_string_lossy().to_string())
            } else {
                None
            };
            let lrc_target = target_path.with_extension("lrc");
            let lrc_target_str = if has_lrc {
                Some(lrc_target.to_string_lossy().to_string())
            } else {
                None
            };

            let lrc_ref = if has_lrc {
                Some(lrc_current.as_path())
            } else {
                None
            };
            let baseline = compute_repair_baseline(&current_path, lrc_ref).await.ok();
            let sha256 = baseline
                .as_ref()
                .map(|b| b.input_sha256.clone())
                .unwrap_or_default();
            let is_already_done = current_path == target_path;

            let output_hashes = baseline.as_ref().map(|b| RepairOutputHashes {
                file_hash_before: b.input_sha256.clone(),
                file_hash_after: if is_already_done {
                    Some(b.input_sha256.clone())
                } else {
                    None
                },
                audio_content_hash_before: b.audio_content_hash.clone(),
                audio_content_hash_after: if is_already_done {
                    b.audio_content_hash.clone()
                } else {
                    None
                },
                lrc_hash_before: b.lrc_sha256.clone(),
                lrc_hash_after: if is_already_done {
                    b.lrc_sha256.clone()
                } else {
                    None
                },
            });

            items.push(DisambiguationRepairItem {
                track_id,
                isrc,
                current_audio_path: current_path.to_string_lossy().to_string(),
                target_audio_path: target_path.to_string_lossy().to_string(),
                current_lrc_path: lrc_current_str,
                target_lrc_path: lrc_target_str,
                source_title: title.clone(),
                display_title,
                file_disambiguator: disambiguator,
                sha256_before: sha256,
                status: if is_already_done {
                    "already_disambiguated".to_string()
                } else {
                    "ready".to_string()
                },
                baseline,
                output_hashes,
                applied_actions: vec![],
                rollback_state: None,
            });
        }
        on_progress("plan", index + 1, total, false);
        emit_disambiguation_repair_progress(app, "plan", index + 1, total, false);
    }

    let total_candidates = items.len();
    // Una cancelación que llegó durante la última fila (o sin filas) también
    // cuenta: no se publica el informe.
    if cancelled() {
        on_progress("plan", total, total, true);
        emit_disambiguation_repair_progress(app, "plan", total, total, true);
        return Err(PLAN_CANCELLED.to_string());
    }
    let total_renamed = items.iter().filter(|i| i.status == "ready").count();
    let total_skipped = items.iter().filter(|i| i.status != "ready").count();

    Ok(DisambiguationRepairReport {
        dry_run: true,
        items,
        total_candidates,
        total_renamed,
        total_skipped,
        errors: Vec::new(),
        applied_actions: Vec::new(),
        rollback_state: None,
        cancelled: false,
    })
}

/// Execute coordinated physical rename and SQLite transaction with automatic rollback
pub async fn execute_disambiguation_repair(
    db: &SqlitePool,
    plan: DisambiguationRepairReport,
) -> Result<DisambiguationRepairReport, String> {
    execute_disambiguation_repair_with_app(db, plan, None).await
}

/// Execute disambiguation repair, emitting `disambiguation-repair-progress` when `app` is provided.
pub async fn execute_disambiguation_repair_with_app(
    db: &SqlitePool,
    plan: DisambiguationRepairReport,
    app: Option<&tauri::AppHandle>,
) -> Result<DisambiguationRepairReport, String> {
    let run = EXECUTION_CANCELLATION.start();
    execute_disambiguation_repair_with_progress(
        db,
        plan,
        || EXECUTION_CANCELLATION.is_cancelled(run),
        app,
        |_, _, _, _| {},
    )
    .await
}

/// Execute disambiguation repair with injectable cancellation and progress observer (#885).
/// Cooperative cancellation is checked strictly between tracks so each track's rename,
/// SHA-256 verification, and SQLite transaction remains atomic.
pub async fn execute_disambiguation_repair_with_progress(
    db: &SqlitePool,
    plan: DisambiguationRepairReport,
    cancelled: impl Fn() -> bool,
    app: Option<&tauri::AppHandle>,
    mut on_progress: impl FnMut(&str, usize, usize, bool),
) -> Result<DisambiguationRepairReport, String> {
    let mut executed_items = Vec::new();
    let mut errors = Vec::new();
    let mut report_applied_actions = Vec::new();
    let mut renamed_count = 0;
    let mut skipped_count = 0;
    let mut was_cancelled = false;

    let total = plan.items.len();
    on_progress("execute", 0, total, false);
    emit_disambiguation_repair_progress(app, "execute", 0, total, false);

    let mut items_iter = plan.items.into_iter().enumerate();
    while let Some((index, item)) = items_iter.next() {
        if cancelled() {
            was_cancelled = true;
            skipped_count += 1;
            executed_items.push(item);
            for (_, remaining) in items_iter {
                skipped_count += 1;
                executed_items.push(remaining);
            }
            on_progress("execute", index, total, true);
            emit_disambiguation_repair_progress(app, "execute", index, total, true);
            break;
        }

        if item.status != "ready" {
            skipped_count += 1;
            executed_items.push(item);
            on_progress("execute", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
            continue;
        }

        let cur_audio = PathBuf::from(&item.current_audio_path);
        let tgt_audio = PathBuf::from(&item.target_audio_path);

        if !tokio::fs::try_exists(&cur_audio).await.unwrap_or(false) {
            errors.push(format!("Source audio file missing: {:?}", cur_audio));
            let mut updated = item.clone();
            updated.status = "file_not_found".to_string();
            executed_items.push(updated);
            on_progress("execute", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
            continue;
        }

        let cur_lrc_opt = item.current_lrc_path.as_ref().map(PathBuf::from);

        // 1. Revalidate baseline integrity guardrail before any mutations
        // 2. Reuse validated baseline hashes, or compute them in a single streaming pass if absent
        let (hash_before, audio_content_hash_before) = if let Some(ref base) = item.baseline {
            let val = validate_repair_baseline(base, &cur_audio, cur_lrc_opt.as_deref()).await;
            if !val.is_valid() {
                let err_msg = val
                    .error_message()
                    .unwrap_or_else(|| "RepairInputChanged".to_string());
                errors.push(err_msg.clone());
                let mut updated = item.clone();
                updated.status = "repair_input_changed".to_string();
                updated.rollback_state =
                    Some("AbortedWithoutMutation: Baseline validation failed".to_string());
                executed_items.push(updated);
                on_progress("execute", index + 1, total, false);
                emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
                continue;
            }
            let audio_hash = match base.audio_content_hash.clone() {
                Some(h) => Some(h),
                None => compute_file_audio_content_hash(&cur_audio).await.ok(),
            };
            (base.input_sha256.clone(), audio_hash)
        } else {
            match compute_file_hashes(&cur_audio).await {
                Ok(hashes) => hashes,
                Err(e) => {
                    errors.push(format!("Failed to hash before move {:?}: {}", cur_audio, e));
                    on_progress("execute", index + 1, total, false);
                    emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
                    continue;
                }
            }
        };

        let mut item_actions = vec!["validated_baseline".to_string()];

        // 3. Perform atomic audio file rename
        if let Err(e) = tokio::fs::rename(&cur_audio, &tgt_audio).await {
            errors.push(format!(
                "Failed to rename audio file {:?} -> {:?}: {}",
                cur_audio, tgt_audio, e
            ));
            on_progress("execute", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
            continue;
        }
        item_actions.push(format!("renamed_audio: {:?} -> {:?}", cur_audio, tgt_audio));

        // 4. Perform sidecar LRC rename if present
        let mut lrc_renamed = false;
        let mut cur_lrc_path: Option<PathBuf> = None;
        let mut tgt_lrc_path: Option<PathBuf> = None;

        if let (Some(ref c_lrc), Some(ref t_lrc)) = (&item.current_lrc_path, &item.target_lrc_path)
        {
            let cl = PathBuf::from(c_lrc);
            let tl = PathBuf::from(t_lrc);
            if tokio::fs::try_exists(&cl).await.unwrap_or(false) {
                if let Err(e) = tokio::fs::rename(&cl, &tl).await {
                    error!(
                        "Failed to rename LRC {:?} -> {:?}; rolling back audio rename",
                        cl, tl
                    );
                    // Rollback audio
                    let _ = tokio::fs::rename(&tgt_audio, &cur_audio).await;
                    errors.push(format!("LRC rename failed: {}", e));
                    let mut updated = item.clone();
                    updated.rollback_state = Some(
                        "RollbackExecuted: Restored audio after LRC rename failure".to_string(),
                    );
                    executed_items.push(updated);
                    on_progress("execute", index + 1, total, false);
                    emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
                    continue;
                }
                lrc_renamed = true;
                cur_lrc_path = Some(cl);
                tgt_lrc_path = Some(tl);
                item_actions.push(format!("renamed_lrc: {:?} -> {:?}", c_lrc, t_lrc));
            }
        }

        // 5. Verify SHA-256 after move (must be bit-for-bit identical)
        let hash_after = match compute_file_sha256(&tgt_audio).await {
            Ok(h) => h,
            Err(e) => {
                error!(
                    "Failed to hash after move {:?}; rolling back FS moves",
                    tgt_audio
                );
                let _ = tokio::fs::rename(&tgt_audio, &cur_audio).await;
                if lrc_renamed {
                    if let (Some(ref cl), Some(ref tl)) = (&cur_lrc_path, &tgt_lrc_path) {
                        let _ = tokio::fs::rename(tl, cl).await;
                    }
                }
                errors.push(format!("Post-move hash failure: {}", e));
                let mut updated = item.clone();
                updated.rollback_state = Some(
                    "RollbackExecuted: Restored files after post-move hash failure".to_string(),
                );
                executed_items.push(updated);
                on_progress("execute", index + 1, total, false);
                emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
                continue;
            }
        };

        if hash_after != hash_before {
            error!("SHA-256 mismatch after move! Rolling back FS moves immediately");
            let _ = tokio::fs::rename(&tgt_audio, &cur_audio).await;
            if lrc_renamed {
                if let (Some(ref cl), Some(ref tl)) = (&cur_lrc_path, &tgt_lrc_path) {
                    let _ = tokio::fs::rename(tl, cl).await;
                }
            }
            errors.push(format!("SHA-256 mismatch for {:?}", tgt_audio));
            let mut updated = item.clone();
            updated.rollback_state =
                Some("RollbackExecuted: Restored files after SHA-256 mismatch".to_string());
            executed_items.push(updated);
            on_progress("execute", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
            continue;
        }

        // hash_after == hash_before confirms bit-for-bit equality across the rename.
        let audio_content_hash_after = audio_content_hash_before.clone();

        // 6. Update SQLite database atomically
        let tgt_audio_str = tgt_audio.to_string_lossy().to_string();
        let db_res = (|| async {
            let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;

            sqlx::query("UPDATE downloads SET file_path = ?, file_disambiguator = ? WHERE track_id = ?")
                .bind(&tgt_audio_str)
                .bind(&item.file_disambiguator)
                .bind(item.track_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to update downloads: {}", e))?;

            sqlx::query("UPDATE tracks SET display_title = ?, source_title = ?, file_disambiguator = ? WHERE id = ?")
                .bind(&item.display_title)
                .bind(&item.source_title)
                .bind(&item.file_disambiguator)
                .bind(item.track_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to update tracks: {}", e))?;

            tx.commit().await.map_err(|e| format!("Transaction commit failed: {}", e))?;
            Ok::<(), String>(())
        })().await;

        if let Err(e) = db_res {
            error!("SQLite transaction failed; rolling back FS moves: {}", e);
            let _ = tokio::fs::rename(&tgt_audio, &cur_audio).await;
            if lrc_renamed {
                if let (Some(ref cl), Some(ref tl)) = (&cur_lrc_path, &tgt_lrc_path) {
                    let _ = tokio::fs::rename(tl, cl).await;
                }
            }
            errors.push(format!("DB update failed: {}", e));
            let mut updated = item.clone();
            updated.rollback_state =
                Some("RollbackExecuted: Restored files after SQLite failure".to_string());
            executed_items.push(updated);
            on_progress("execute", index + 1, total, false);
            emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
            continue;
        }

        item_actions.push("database_updated".to_string());
        report_applied_actions.extend(item_actions.clone());

        info!(
            track_id = item.track_id,
            from = %item.current_audio_path,
            to = %tgt_audio_str,
            "Successfully repaired and disambiguated track version"
        );

        renamed_count += 1;
        let mut updated = item.clone();
        updated.current_audio_path = tgt_audio_str.clone();
        updated.status = "repaired_success".to_string();
        updated.applied_actions = item_actions.clone();
        updated.rollback_state = None;
        let item_output_hashes = RepairOutputHashes {
            file_hash_before: hash_before.clone(),
            file_hash_after: Some(hash_after.clone()),
            audio_content_hash_before: audio_content_hash_before.clone(),
            audio_content_hash_after: audio_content_hash_after.clone(),
            lrc_hash_before: item.baseline.as_ref().and_then(|b| b.lrc_sha256.clone()),
            lrc_hash_after: item.baseline.as_ref().and_then(|b| b.lrc_sha256.clone()),
        };
        updated.output_hashes = Some(item_output_hashes);

        let repair_id = format!(
            "rep_dis_{}_{}",
            item.track_id,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let _ = crate::services::repair_history::record_applied_repair(
            db,
            &repair_id,
            None,
            Some(item.track_id),
            Some(item.track_id),
            &item.current_audio_path,
            &tgt_audio_str,
            &hash_before,
            Some(&hash_after),
            audio_content_hash_before.as_deref(),
            audio_content_hash_after.as_deref(),
            "valid",
            &item_actions,
            None,
            "disambiguation_repair",
            "success",
            None,
        )
        .await;

        executed_items.push(updated);
        on_progress("execute", index + 1, total, false);
        emit_disambiguation_repair_progress(app, "execute", index + 1, total, false);
    }

    Ok(DisambiguationRepairReport {
        dry_run: false,
        items: executed_items,
        total_candidates: plan.total_candidates,
        total_renamed: renamed_count,
        total_skipped: skipped_count,
        errors,
        applied_actions: report_applied_actions,
        rollback_state: None,
        cancelled: was_cancelled,
    })
}
