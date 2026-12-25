//! #674: las descargas cuyo fichero ya no está en disco. El arranque las marca
//! (`downloads.missing_since`) y el usuario decide: descargarlas otra vez,
//! quitarlas del registro o dejarlas como están. Nada se borra solo.

use super::*;
use crate::services::operation_recovery::sweep_missing_download_files;

/// Cuántas se listan; el resto solo se cuenta.
const LISTED: i64 = 200;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct MissingDownload {
    pub track_id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub file_path: String,
}

#[derive(Debug, Serialize)]
pub struct MissingDownloads {
    /// Todas las pistas afectadas, para volver a descargarlas.
    pub track_ids: Vec<i64>,
    pub listed: Vec<MissingDownload>,
    /// La marca más reciente: un aviso ya descartado vuelve solo si hay nuevas.
    pub latest: Option<String>,
}

/// Las que esperan una decisión. Si la pista ya está otra vez en la cola se está
/// resolviendo; si esa descarga falla o se cancela, vuelve a contar.
const PENDING: &str = "d.missing_since IS NOT NULL AND d.track_id IS NOT NULL AND NOT EXISTS (\
     SELECT 1 FROM download_queue q WHERE q.track_id = d.track_id \
     AND q.status IN ('queued', 'downloading'))";

/// Las marcadas como ausentes. Con `recheck` mira antes el disco: un fichero que
/// volvió deja de contar.
pub async fn perform_get_missing_downloads(
    db: &crate::DbPool,
    recheck: bool,
) -> Result<MissingDownloads, String> {
    if recheck {
        sweep_missing_download_files(db)
            .await
            .map_err(|e| format!("Could not check the downloaded files: {e}"))?;
    }
    let failed = |e: sqlx::Error| format!("Could not read the missing downloads: {e}");
    let track_ids = sqlx::query_scalar(&format!(
        "SELECT d.track_id FROM downloads d WHERE {PENDING} ORDER BY d.file_path"
    ))
    .fetch_all(db)
    .await
    .map_err(failed)?;
    let listed = sqlx::query_as(&format!(
        "SELECT t.id AS track_id, t.title, \
                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                 JOIN artists a ON a.id = ta.artist_id \
                 WHERE ta.track_id = t.id AND ta.role = 'primary') AS artist, \
                d.file_path \
         FROM downloads d JOIN tracks t ON t.id = d.track_id \
         WHERE {PENDING} ORDER BY d.file_path LIMIT ?"
    ))
    .bind(LISTED)
    .fetch_all(db)
    .await
    .map_err(failed)?;
    let latest = sqlx::query_scalar(&format!(
        "SELECT MAX(d.missing_since) FROM downloads d WHERE {PENDING}"
    ))
    .fetch_one(db)
    .await
    .map_err(failed)?;
    Ok(MissingDownloads {
        track_ids,
        listed,
        latest,
    })
}

/// Quita del registro las descargas sin fichero de `track_ids`, las que el
/// usuario confirmó, y devuelve cuántas. Vuelve a mirar el disco antes y solo
/// quita lo que esa pasada demuestra ausente: lo que ha vuelto, o está en un
/// disco que ahora no se puede leer, se queda. Las pistas siguen en la
/// biblioteca, sin descargar.
pub async fn perform_forget_missing_downloads(
    db: &crate::DbPool,
    track_ids: &[i64],
) -> Result<u64, String> {
    let confirmed = serde_json::to_string(track_ids).map_err(|e| e.to_string())?;
    let sweep = sweep_missing_download_files(db)
        .await
        .map_err(|e| format!("Could not check the downloaded files: {e}"))?;
    let failed = |e: sqlx::Error| format!("Could not remove the missing downloads: {e}");
    let mut tx = db.begin().await.map_err(failed)?;
    let confirmed: std::collections::HashSet<i64> = sqlx::query_scalar(
        "SELECT id FROM downloads WHERE track_id IN (SELECT value FROM json_each(?))",
    )
    .bind(confirmed)
    .fetch_all(&mut *tx)
    .await
    .map_err(failed)?
    .into_iter()
    .collect();
    let mut removed = 0;
    for (id, file_path) in sweep.proven_missing {
        if confirmed.contains(&id) {
            removed += sqlx::query("DELETE FROM downloads WHERE id = ? AND file_path = ?")
                .bind(id)
                .bind(file_path)
                .execute(&mut *tx)
                .await
                .map_err(failed)?
                .rows_affected();
        }
    }
    tx.commit().await.map_err(failed)?;
    Ok(removed)
}

#[tauri::command]
pub async fn get_missing_downloads(
    recheck: bool,
    state: State<'_, AppState>,
) -> Result<MissingDownloads, String> {
    perform_get_missing_downloads(&state.db, recheck).await
}

#[tauri::command]
pub async fn forget_missing_downloads(
    track_ids: Vec<i64>,
    state: State<'_, AppState>,
) -> Result<u64, String> {
    perform_forget_missing_downloads(&state.db, &track_ids).await
}

/// Avisa de las que faltan desde este arranque. Quien no lo vea tiene el mismo
/// aviso fijo en Downloads.
pub(crate) fn notify_new_missing_downloads(count: u64) {
    let Some(app) = super::get_global_app_handle() else {
        return;
    };
    let notification = AppNotification::new(
        NotificationKind::Warning,
        "Downloaded files missing",
        format!(
            "{count} downloaded {} no longer on disk. Nothing was removed from Syncify.",
            if count == 1 { "file is" } else { "files are" }
        ),
        NotificationCategory::Download,
        Some(serde_json::json!({ "missing_downloads": count })),
    );
    if let Err(error) = emit_app_notification(&app, &notification) {
        tracing::warn!(%error, "The missing downloads notice could not be shown");
    }
}
