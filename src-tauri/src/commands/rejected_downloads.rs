//! Ajustes → Folder Structure → «Rejected downloads» (#891, #675): lo que hay en la
//! cuarentena, los límites que el usuario elige y el borrado a mano. La UI pide
//! confirmación con las cifras de [`get_rejected_downloads_status`] antes de
//! guardar un límite que borre algo.

use super::*;
use crate::download::rejection_retention::{
    self as retention, RejectedFilesRemoval, RejectedFilesStatus, RetentionPolicy,
};

#[derive(Debug, Serialize)]
pub struct RejectedDownloadsReport {
    #[serde(flatten)]
    pub status: RejectedFilesStatus,
    /// Los límites con los que se calculó `expired_*`.
    pub policy: RetentionPolicy,
    pub folder: String,
}

/// Lo que hay en cuarentena. Con límites, `expired_*` dice cuánto borrarían
/// (vista previa, no se guardan); sin ellos usa los guardados.
#[tauri::command]
pub async fn get_rejected_downloads_status(
    max_age_days: Option<u32>,
    max_size_gb: Option<u32>,
    state: State<'_, AppState>,
) -> Result<RejectedDownloadsReport, String> {
    let saved = retention::load_policy(&state.db).await?;
    let policy = RetentionPolicy {
        max_age_days: max_age_days.unwrap_or(saved.max_age_days),
        max_size_gb: max_size_gb.unwrap_or(saved.max_size_gb),
    };
    let root = retention::library_root(&state.db).await?;
    let folder = syncify_core_domain::layout::rejection_quarantine_dir(&root)
        .to_string_lossy()
        .into_owned();
    Ok(RejectedDownloadsReport {
        status: retention::blocking(move || retention::status(&root, policy)).await?,
        policy,
        folder,
    })
}

/// Guarda los límites y los aplica ya. `0` es sin límite.
#[tauri::command]
pub async fn save_rejected_downloads_limits(
    max_age_days: u32,
    max_size_gb: u32,
    state: State<'_, AppState>,
) -> Result<RejectedFilesRemoval, String> {
    let policy = RetentionPolicy {
        max_age_days,
        max_size_gb,
    };
    retention::save_policy(&state.db, policy).await?;
    let removal = retention::enforce(&state.db).await;
    state.storage_stats_cache.invalidate_all();
    removal
}

/// Borra todo lo rechazado que hay ahora en la cuarentena.
#[tauri::command]
pub async fn delete_rejected_downloads(
    state: State<'_, AppState>,
) -> Result<RejectedFilesRemoval, String> {
    let root = retention::library_root(&state.db).await?;
    let removal = retention::blocking(move || retention::remove(&root, None)).await;
    state.storage_stats_cache.invalidate_all();
    removal
}
