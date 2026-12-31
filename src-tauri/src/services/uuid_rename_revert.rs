//! Restaura los ficheros que el fallo de #712 renombró a `NN - Título [<uuid>].ext` (#716, punto 2).
//!
//! La reparación de desambiguación pasaba el MBID de la grabación como si fuera la
//! desambiguación de MusicBrainz. Quien la ejecutó con ese fallo tiene en disco audio y
//! `.lrc` con `[<uuid>]` en el nombre, `downloads.file_path` apuntando a ellos y el UUID
//! como `file_disambiguator` (en `tracks` y en `downloads`).
//!
//! Dos pasos, igual que la reparación original:
//!
//! 1. [`plan_uuid_rename_revert`] no toca nada: lista lo demostrable.
//! 2. [`execute_uuid_rename_revert`] aplica solo lo que la persona confirmó. Re-deriva
//!    los destinos desde la BD (el plan que llega del cliente no manda rutas), valida el
//!    baseline SHA-256, renombra audio y `.lrc` y confirma la BD en una transacción. Si
//!    cualquier paso falla a mitad, los renombrados vuelven atrás y la BD no cambia.
//!
//! «Demostrable» significa dos cosas a la vez: el nombre acaba en ` [<uuid>]` y hay
//! evidencia de que ese UUID lo puso el fallo (el MBID vigente de la pista, el
//! `file_disambiguator`, o una fila de `repair_history` de la reparación).

use crate::services::repair_guardrail::{
    compute_file_audio_content_hash, compute_file_hashes, compute_file_sha256,
    compute_repair_baseline, validate_repair_baseline,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use syncify_core_domain::repair::RepairFileBaseline;
use tracing::{error, info, warn};

pub const STATUS_READY: &str = "ready";
pub const STATUS_DB_ONLY: &str = "db_only";
pub const STATUS_CONFLICT: &str = "conflict_target_exists";
pub const STATUS_FILE_NOT_FOUND: &str = "file_not_found";
pub const STATUS_INPUT_CHANGED: &str = "repair_input_changed";
pub const STATUS_RESTORED: &str = "restored";
pub const STATUS_FAILED: &str = "failed";

const PROVENANCE: &str = "uuid_rename_revert";

/// Un fichero (o solo una fila de BD) que el fallo de #712 dejó con el UUID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UuidRenameItem {
    pub track_id: i64,
    pub download_id: i64,
    pub track_title: String,
    pub uuid: String,
    pub current_audio_path: String,
    /// Igual que `current_audio_path` cuando solo hay que limpiar la BD (`db_only`).
    pub target_audio_path: String,
    pub current_lrc_path: Option<String>,
    pub target_lrc_path: Option<String>,
    /// De dónde sale la prueba: `musicbrainz_id`, `file_disambiguator`, `repair_history`.
    pub evidence: Vec<String>,
    pub status: String,
    pub baseline: Option<RepairFileBaseline>,
    pub applied_actions: Vec<String>,
    pub rollback_state: Option<String>,
}

/// snake_case en el cable: el plan que la UI revisa vuelve tal cual al ejecutar.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UuidRenameRevertReport {
    pub dry_run: bool,
    pub items: Vec<UuidRenameItem>,
    pub total_candidates: usize,
    pub total_ready: usize,
    pub total_restored: usize,
    pub total_skipped: usize,
    pub errors: Vec<String>,
}

impl UuidRenameRevertReport {
    fn from_items(dry_run: bool, items: Vec<UuidRenameItem>, errors: Vec<String>) -> Self {
        let total_ready = items
            .iter()
            .filter(|i| i.status == STATUS_READY || i.status == STATUS_DB_ONLY)
            .count();
        let total_restored = items.iter().filter(|i| i.status == STATUS_RESTORED).count();
        let total_candidates = items.len();
        let total_skipped = if dry_run {
            total_candidates - total_ready
        } else {
            total_candidates - total_restored
        };
        Self {
            dry_run,
            items,
            total_candidates,
            total_ready,
            total_restored,
            total_skipped,
            errors,
        }
    }
}

/// `true` si `s` es un UUID canónico (8-4-4-4-12 hexadecimal).
pub fn is_canonical_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => *b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

/// Parte `NN - Título [<uuid>]` en (`NN - Título`, `<uuid>`). `None` si el nombre no
/// acaba en un sufijo con UUID canónico.
pub fn split_uuid_suffix(stem: &str) -> Option<(&str, &str)> {
    let inner = stem.strip_suffix(']')?;
    let open = inner.rfind(" [")?;
    let uuid = &inner[open + 2..];
    if !is_canonical_uuid(uuid) {
        return None;
    }
    let base = inner[..open].trim_end();
    if base.is_empty() {
        return None;
    }
    Some((base, uuid))
}

/// Ruta sin el sufijo `[<uuid>]`, con el mismo directorio y extensión.
pub fn strip_uuid_from_path(path: &Path) -> Option<(PathBuf, String)> {
    let stem = path.file_stem()?.to_str()?;
    let (base, uuid) = split_uuid_suffix(stem)?;
    let parent = path.parent()?;
    let file_name = match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{base}.{ext}"),
        None => base.to_string(),
    };
    Some((parent.join(file_name), uuid.to_string()))
}

struct Candidate {
    download_id: i64,
    track_id: i64,
    file_path: String,
    dl_disambiguator: Option<String>,
    track_disambiguator: Option<String>,
    musicbrainz_id: Option<String>,
    title: String,
}

async fn load_candidates(db: &SqlitePool) -> Result<Vec<Candidate>, String> {
    let rows: Vec<(
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
    )> = sqlx::query_as(
        "SELECT d.id, d.track_id, d.file_path, d.file_disambiguator,
                t.file_disambiguator, t.musicbrainz_id, t.title
         FROM downloads d
         JOIN tracks t ON t.id = d.track_id
         WHERE d.file_path IS NOT NULL AND TRIM(d.file_path) != ''",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to query downloads: {e}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(
                download_id,
                track_id,
                file_path,
                dl_disambiguator,
                track_disambiguator,
                musicbrainz_id,
                title,
            )| Candidate {
                download_id,
                track_id,
                file_path,
                dl_disambiguator,
                track_disambiguator,
                musicbrainz_id,
                title,
            },
        )
        .collect())
}

fn eq_ci(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| a.trim().eq_ignore_ascii_case(b))
}

async fn recorded_by_repair_history(db: &SqlitePool, file_path: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM repair_history
         WHERE new_path = ? AND provenance = 'disambiguation_repair' AND result = 'success'",
    )
    .bind(file_path)
    .fetch_one(db)
    .await
    .map(|n| n > 0)
    // Sin la tabla (BD antigua) no hay esa evidencia; las otras siguen valiendo.
    .unwrap_or(false)
}

async fn evidence_for(db: &SqlitePool, c: &Candidate, uuid: &str) -> Vec<String> {
    let mut evidence = Vec::new();
    if eq_ci(c.musicbrainz_id.as_deref(), uuid) {
        evidence.push("musicbrainz_id".to_string());
    }
    if eq_ci(c.dl_disambiguator.as_deref(), uuid) || eq_ci(c.track_disambiguator.as_deref(), uuid) {
        evidence.push("file_disambiguator".to_string());
    }
    if recorded_by_repair_history(db, &c.file_path).await {
        evidence.push("repair_history".to_string());
    }
    evidence
}

/// ¿Ocupa otra fila del ledger esta ruta?
async fn claimed_by_other(db: &SqlitePool, path: &Path, download_id: i64) -> Result<bool, String> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE file_path = ? AND id != ?")
            .bind(path.to_string_lossy().as_ref())
            .bind(download_id)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Failed to check target ownership: {e}"))?;
    Ok(n > 0)
}

/// `true` si el destino ya existe o es de otra fila: no se pisa nada.
async fn target_conflict(
    db: &SqlitePool,
    download_id: i64,
    target_audio: &Path,
    target_lrc: Option<&Path>,
) -> Result<bool, String> {
    if tokio::fs::try_exists(target_audio).await.unwrap_or(false)
        || claimed_by_other(db, target_audio, download_id).await?
    {
        return Ok(true);
    }
    if let Some(lrc) = target_lrc {
        if tokio::fs::try_exists(lrc).await.unwrap_or(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Lista, sin tocar nada, los ficheros renombrados por el fallo de #712.
pub async fn plan_uuid_rename_revert(db: &SqlitePool) -> Result<UuidRenameRevertReport, String> {
    let mut items = Vec::new();
    for c in load_candidates(db).await? {
        let current = PathBuf::from(&c.file_path);

        if let Some((target, uuid)) = strip_uuid_from_path(&current) {
            let evidence = evidence_for(db, &c, &uuid).await;
            if evidence.is_empty() {
                // Un UUID entre corchetes sin ninguna señal propia: no es demostrable.
                continue;
            }
            let current_lrc = current.with_extension("lrc");
            let has_lrc = tokio::fs::try_exists(&current_lrc).await.unwrap_or(false);
            let target_lrc = target.with_extension("lrc");

            let (status, baseline) = if !tokio::fs::try_exists(&current).await.unwrap_or(false) {
                (STATUS_FILE_NOT_FOUND, None)
            } else if target_conflict(db, c.download_id, &target, has_lrc.then_some(&*target_lrc))
                .await?
            {
                (STATUS_CONFLICT, None)
            } else {
                let baseline = compute_repair_baseline(&current, has_lrc.then_some(&*current_lrc))
                    .await
                    .ok();
                (STATUS_READY, baseline)
            };

            items.push(UuidRenameItem {
                track_id: c.track_id,
                download_id: c.download_id,
                track_title: c.title.clone(),
                uuid,
                current_audio_path: c.file_path.clone(),
                target_audio_path: target.to_string_lossy().to_string(),
                current_lrc_path: has_lrc.then(|| current_lrc.to_string_lossy().to_string()),
                target_lrc_path: has_lrc.then(|| target_lrc.to_string_lossy().to_string()),
                evidence,
                status: status.to_string(),
                baseline,
                applied_actions: Vec::new(),
                rollback_state: None,
            });
            continue;
        }

        // El fichero ya tiene su nombre, pero la BD conserva el UUID como edición: un
        // `file_disambiguator` UUID nunca es una versión real y elegiría rutas futuras.
        let stale = [&c.dl_disambiguator, &c.track_disambiguator]
            .into_iter()
            .flatten()
            .map(|d| d.trim())
            .find(|d| is_canonical_uuid(d))
            .map(str::to_string);
        if let Some(uuid) = stale {
            items.push(UuidRenameItem {
                track_id: c.track_id,
                download_id: c.download_id,
                track_title: c.title.clone(),
                uuid,
                current_audio_path: c.file_path.clone(),
                target_audio_path: c.file_path.clone(),
                current_lrc_path: None,
                target_lrc_path: None,
                evidence: vec!["file_disambiguator".to_string()],
                status: STATUS_DB_ONLY.to_string(),
                baseline: None,
                applied_actions: Vec::new(),
                rollback_state: None,
            });
        }
    }
    Ok(UuidRenameRevertReport::from_items(true, items, Vec::new()))
}

/// Deshace los renombrados confirmados. Cada elemento es independiente: uno que falla
/// queda como estaba (disco y BD) y no detiene a los demás.
pub async fn execute_uuid_rename_revert(
    db: &SqlitePool,
    plan: UuidRenameRevertReport,
) -> Result<UuidRenameRevertReport, String> {
    let mut out = Vec::with_capacity(plan.items.len());
    let mut errors = Vec::new();
    for item in plan.items {
        if item.status != STATUS_READY && item.status != STATUS_DB_ONLY {
            out.push(item);
            continue;
        }
        let mut done = revert_one(db, item.clone(), &mut errors).await;
        if done.status != STATUS_RESTORED && done.rollback_state.is_none() {
            done.rollback_state = Some("AbortedWithoutMutation".to_string());
        }
        out.push(done);
    }
    Ok(UuidRenameRevertReport::from_items(false, out, errors))
}

async fn revert_one(
    db: &SqlitePool,
    mut item: UuidRenameItem,
    errors: &mut Vec<String>,
) -> UuidRenameItem {
    // 1. La BD manda: la fila debe seguir apuntando a lo que la persona revisó.
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT track_id, file_path FROM downloads WHERE id = ?")
            .bind(item.download_id)
            .fetch_optional(db)
            .await
            .unwrap_or(None);
    let current = match row {
        Some((track_id, path)) if track_id == item.track_id && path == item.current_audio_path => {
            PathBuf::from(path)
        }
        _ => {
            errors.push(format!(
                "Download #{} changed since the plan was reviewed",
                item.download_id
            ));
            item.status = STATUS_INPUT_CHANGED.to_string();
            return item;
        }
    };

    if item.status == STATUS_DB_ONLY {
        return clear_db_only(db, item, errors).await;
    }

    // 2. Los destinos se re-derivan; lo que traiga el plan no decide rutas.
    let Some((target, uuid)) = strip_uuid_from_path(&current) else {
        item.status = STATUS_INPUT_CHANGED.to_string();
        errors.push(format!("{current:?} no longer carries a UUID suffix"));
        return item;
    };
    if !uuid.eq_ignore_ascii_case(&item.uuid) {
        item.status = STATUS_INPUT_CHANGED.to_string();
        errors.push(format!(
            "{current:?}: the UUID differs from the reviewed plan"
        ));
        return item;
    }
    if !tokio::fs::try_exists(&current).await.unwrap_or(false) {
        item.status = STATUS_FILE_NOT_FOUND.to_string();
        errors.push(format!("Source audio file missing: {current:?}"));
        return item;
    }
    let cur_lrc = current.with_extension("lrc");
    let tgt_lrc = target.with_extension("lrc");
    let has_lrc = tokio::fs::try_exists(&cur_lrc).await.unwrap_or(false);

    match target_conflict(db, item.download_id, &target, has_lrc.then_some(&*tgt_lrc)).await {
        Ok(false) => {}
        Ok(true) => {
            item.status = STATUS_CONFLICT.to_string();
            errors.push(format!(
                "Target already exists, not overwriting: {target:?}"
            ));
            return item;
        }
        Err(e) => {
            item.status = STATUS_FAILED.to_string();
            errors.push(e);
            return item;
        }
    }

    // 3. Baseline: ni el audio ni el .lrc cambiaron desde la revisión.
    let (hash_before, audio_hash_before) = if let Some(base) = item.baseline.as_ref() {
        let val = validate_repair_baseline(base, &current, has_lrc.then_some(&*cur_lrc)).await;
        if !val.is_valid() {
            errors.push(
                val.error_message()
                    .unwrap_or_else(|| "RepairInputChanged".to_string()),
            );
            item.status = STATUS_INPUT_CHANGED.to_string();
            item.rollback_state = Some("AbortedWithoutMutation: Baseline validation failed".into());
            return item;
        }
        let audio_hash = match base.audio_content_hash.clone() {
            Some(h) => Some(h),
            None => compute_file_audio_content_hash(&current).await.ok(),
        };
        (base.input_sha256.clone(), audio_hash)
    } else {
        match compute_file_hashes(&current).await {
            Ok(hashes) => hashes,
            Err(e) => {
                errors.push(e);
                item.status = STATUS_FAILED.to_string();
                return item;
            }
        }
    };

    let mut actions = vec!["validated_baseline".to_string()];

    // 4. Renombrados del disco, con vuelta atrás completa ante cualquier fallo.
    if let Err(e) = tokio::fs::rename(&current, &target).await {
        errors.push(format!("Failed to rename {current:?} -> {target:?}: {e}"));
        item.status = STATUS_FAILED.to_string();
        return item;
    }
    actions.push(format!("renamed_audio: {current:?} -> {target:?}"));

    let mut lrc_moved = false;
    if has_lrc {
        if let Err(e) = tokio::fs::rename(&cur_lrc, &tgt_lrc).await {
            errors.push(format!("LRC rename failed: {e}"));
            item.rollback_state = Some(
                undo_fs(
                    &current,
                    &target,
                    None,
                    "Restored audio after LRC rename failure",
                )
                .await,
            );
            item.status = STATUS_FAILED.to_string();
            return item;
        }
        lrc_moved = true;
        actions.push(format!("renamed_lrc: {cur_lrc:?} -> {tgt_lrc:?}"));
    }
    let lrc_pair = lrc_moved.then_some((&*cur_lrc, &*tgt_lrc));

    // 5. Un renombrado no cambia ni un bit.
    match compute_file_sha256(&target).await {
        Ok(after) if after == hash_before => {}
        other => {
            let why = match other {
                Ok(_) => format!("SHA-256 mismatch for {target:?}"),
                Err(e) => format!("Post-move hash failure: {e}"),
            };
            errors.push(why);
            item.rollback_state = Some(
                undo_fs(
                    &current,
                    &target,
                    lrc_pair,
                    "Restored files after verification failure",
                )
                .await,
            );
            item.status = STATUS_FAILED.to_string();
            return item;
        }
    }

    // 6. BD en una sola transacción; si falla, el disco vuelve a como estaba.
    let target_str = target.to_string_lossy().to_string();
    if let Err(e) = commit_restore(db, &item, &target_str).await {
        error!("SQLite transaction failed; rolling back FS moves: {e}");
        errors.push(format!("DB update failed: {e}"));
        item.rollback_state = Some(
            undo_fs(
                &current,
                &target,
                lrc_pair,
                "Restored files after SQLite failure",
            )
            .await,
        );
        item.status = STATUS_FAILED.to_string();
        return item;
    }
    actions.push("database_updated".to_string());

    let repair_id = format!(
        "rep_uuid_{}_{}",
        item.download_id,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    if let Err(e) = crate::services::repair_history::record_applied_repair(
        db,
        &repair_id,
        Some(item.download_id),
        Some(item.track_id),
        Some(item.track_id),
        &item.current_audio_path,
        &target_str,
        &hash_before,
        Some(&hash_before),
        audio_hash_before.as_deref(),
        audio_hash_before.as_deref(),
        "valid",
        &actions,
        None,
        PROVENANCE,
        "success",
        None,
    )
    .await
    {
        warn!(download_id = item.download_id, error = %e, "uuid revert applied but the audit row failed");
    }
    info!(
        track_id = item.track_id,
        from = %item.current_audio_path,
        to = %target_str,
        "Restored a file renamed with a MusicBrainz ID"
    );

    item.current_audio_path = target_str;
    item.applied_actions = actions;
    item.status = STATUS_RESTORED.to_string();
    item.rollback_state = None;
    item
}

async fn clear_db_only(
    db: &SqlitePool,
    mut item: UuidRenameItem,
    errors: &mut Vec<String>,
) -> UuidRenameItem {
    let path = item.current_audio_path.clone();
    match commit_restore(db, &item, &path).await {
        Ok(()) => {
            item.applied_actions = vec!["database_updated".to_string()];
            item.status = STATUS_RESTORED.to_string();
        }
        Err(e) => {
            errors.push(format!("DB update failed: {e}"));
            item.status = STATUS_FAILED.to_string();
        }
    }
    item
}

/// `downloads.file_path` + `file_disambiguator` de `downloads` y `tracks`, atómicos.
/// Solo se borra un `file_disambiguator` que es exactamente el UUID del plan.
async fn commit_restore(
    db: &SqlitePool,
    item: &UuidRenameItem,
    new_path: &str,
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE downloads SET file_path = ?,
             file_disambiguator = CASE WHEN LOWER(TRIM(file_disambiguator)) = LOWER(?)
                                       THEN NULL ELSE file_disambiguator END
         WHERE id = ?",
    )
    .bind(new_path)
    .bind(&item.uuid)
    .bind(item.download_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update downloads: {e}"))?;
    sqlx::query(
        "UPDATE tracks SET file_disambiguator = NULL
         WHERE id = ? AND LOWER(TRIM(file_disambiguator)) = LOWER(?)",
    )
    .bind(item.track_id)
    .bind(&item.uuid)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update tracks: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("Transaction commit failed: {e}"))
}

/// Devuelve audio y `.lrc` a su sitio y describe el resultado para el informe.
async fn undo_fs(
    original_audio: &Path,
    moved_audio: &Path,
    lrc: Option<(&Path, &Path)>,
    ok_message: &str,
) -> String {
    let mut failures = Vec::new();
    if let Some((orig, moved)) = lrc {
        if let Err(e) = tokio::fs::rename(moved, orig).await {
            failures.push(format!("{moved:?} -> {orig:?}: {e}"));
        }
    }
    if let Err(e) = tokio::fs::rename(moved_audio, original_audio).await {
        failures.push(format!("{moved_audio:?} -> {original_audio:?}: {e}"));
    }
    if failures.is_empty() {
        format!("RollbackExecuted: {ok_message}")
    } else {
        format!("RollbackFailed: {}", failures.join("; "))
    }
}
