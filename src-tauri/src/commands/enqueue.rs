//! #741: the single way into the download queue.
//!
//! Library, Favorites, album, artist and playlist views, the context menu, the
//! shortcuts, the command palette, catalogue search and URL import all send
//! [`EnqueueDownloadsRequest`] to [`enqueue_downloads`]. The target says what
//! to enqueue; each target runs on the engine that already knew how.

use serde::Deserialize;
use tauri::{AppHandle, State};

use super::*;
use crate::download::job_events;
use crate::download::jobs::{self, DownloadJobRequest};

#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "target",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum EnqueueDownloadsRequest {
    /// Library tracks by id: preflight, catalogue search when a track has no
    /// downloadable source, and one queue row each.
    Tracks {
        track_ids: Vec<i64>,
        priority: Option<i64>,
        quality_preference: Option<String>,
        service_name: Option<String>,
        allow_fallback: Option<bool>,
        smart_studio_origin: Option<bool>,
        job_kind: Option<String>,
        /// #874: playlist de origen; al cerrar el job se escribe su .m3u8.
        playlist_id: Option<i64>,
        /// C-47: nombre del job en Downloads (el álbum o el artista).
        #[serde(default)]
        job_label: Option<String>,
    },
    /// Downloaded tracks again; the previous file stays until the new one lands.
    Redownload {
        track_ids: Vec<i64>,
        priority: Option<i64>,
        quality_preference: Option<String>,
    },
    /// A Library selection, by ids or "everything matching the filter".
    Selection {
        selection: LibrarySelection,
        action: LibraryBatchAction,
        previewed_total: Option<i64>,
        previewed_eligible: Option<i64>,
    },
    /// A background job over a whole collection (favorites, an album…).
    Job { request: DownloadJobRequest },
    /// Provider catalogue items that are not in the library.
    Catalog {
        request: CreateCatalogDownloadJobRequest,
    },
    /// A pasted streaming URL.
    Url { url: String },
}

/// The response shape follows the target; `ui/src/api/downloadEnqueue.ts`
/// types it.
#[tauri::command]
pub async fn enqueue_downloads(
    app: AppHandle,
    state: State<'_, AppState>,
    request: EnqueueDownloadsRequest,
) -> Result<serde_json::Value, String> {
    let response = match request {
        EnqueueDownloadsRequest::Tracks {
            track_ids,
            priority,
            quality_preference,
            service_name,
            allow_fallback,
            smart_studio_origin,
            job_kind,
            playlist_id,
            job_label,
        } => {
            let result = perform_enqueue_library_tracks(
                &state.db,
                track_ids,
                priority,
                quality_preference,
                service_name,
                allow_fallback,
                smart_studio_origin,
                job_kind,
                playlist_id,
            )
            .await?;
            if let Some(label) = job_label
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty())
            {
                sqlx::query("UPDATE download_jobs SET label = ? WHERE id = ? AND label IS NULL")
                    .bind(label)
                    .bind(result.job_id)
                    .execute(&state.db)
                    .await
                    .map_err(|e| format!("Failed to name download job {}: {e}", result.job_id))?;
            }
            // Sin watcher, un job con filas no pasaba nunca a terminal (#660 F15).
            job_events::spawn_job_watch(app, state.db.clone(), result.job_id);
            if result.enqueued > 0 {
                state.worker_state.notify_available();
            }
            serde_json::to_value(result)
        }
        EnqueueDownloadsRequest::Redownload {
            track_ids,
            priority,
            quality_preference,
        } => {
            let job_id =
                perform_force_redownload_tracks(&state, track_ids, priority, quality_preference)
                    .await?;
            Ok(serde_json::json!({ "jobId": job_id }))
        }
        EnqueueDownloadsRequest::Selection {
            selection,
            action,
            previewed_total,
            previewed_eligible,
        } => {
            if !matches!(action, LibraryBatchAction::QueueDownload { .. }) {
                return Err("enqueue_downloads only runs the queue_download action".to_string());
            }
            let summary = run_library_action_inner(
                &state.db,
                selection,
                action,
                previewed_total,
                previewed_eligible,
                &app,
            )
            .await?;
            if summary.succeeded > 0 {
                state.worker_state.notify_available();
            }
            serde_json::to_value(summary)
        }
        EnqueueDownloadsRequest::Job { request } => {
            serde_json::to_value(create_download_job(app, state, request).await?)
        }
        EnqueueDownloadsRequest::Catalog { request } => {
            serde_json::to_value(create_catalog_download_job(app, state, request).await?)
        }
        EnqueueDownloadsRequest::Url { url } => {
            serde_json::to_value(import_from_url(url, state).await?)
        }
    };
    response.map_err(|e| format!("enqueue_downloads: {e}"))
}

/// Testable core of the `tracks` target: one job, preflight per track, and a
/// reason for every track that does not enter the queue.
#[allow(clippy::too_many_arguments)]
pub async fn perform_enqueue_library_tracks(
    db: &crate::DbPool,
    track_ids: Vec<i64>,
    priority: Option<i64>,
    quality_preference: Option<String>,
    service_name: Option<String>,
    allow_fallback: Option<bool>,
    smart_studio_origin: Option<bool>,
    job_kind: Option<String>,
    playlist_id: Option<i64>,
) -> Result<EnqueueTracksResponse, String> {
    let kind = job_kind
        .map(|kind| kind.to_lowercase())
        .filter(|kind| {
            matches!(
                kind.as_str(),
                "album" | "artist" | "playlist" | "selection" | "single"
            )
        })
        .unwrap_or_else(|| {
            if track_ids.len() == 1 {
                "single".to_string()
            } else {
                "selection".to_string()
            }
        });

    let result = perform_enqueue_tracks(
        db,
        track_ids,
        priority,
        quality_preference,
        service_name,
        None,
        allow_fallback,
        smart_studio_origin,
        None,
    )
    .await?;

    // #874: el job recuerda su playlist para escribir el .m3u8 al cerrarse.
    // Se hace antes del refresh: un job que ya nace terminal también lo tiene.
    let filter_json = match playlist_id {
        Some(playlist_id) => {
            let current: Option<Option<String>> =
                sqlx::query_scalar("SELECT filter_json FROM download_jobs WHERE id = ?")
                    .bind(result.job_id)
                    .fetch_optional(db)
                    .await
                    .map_err(|e| format!("Failed to read download job {}: {e}", result.job_id))?;
            let mut filter: jobs::DownloadJobFilter = current
                .flatten()
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            filter.playlist_id = Some(playlist_id);
            Some(serde_json::to_string(&filter).map_err(|e| e.to_string())?)
        }
        None => None,
    };

    sqlx::query(
        "UPDATE download_jobs SET kind = ?, filter_json = COALESCE(?, filter_json) WHERE id = ?",
    )
    .bind(kind)
    .bind(filter_json)
    .bind(result.job_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to label download job {}: {e}", result.job_id))?;
    // Encolado terminado: un job vacío o todo saltado pasa ya a terminal.
    jobs::refresh_job_status(db, result.job_id, Some(true))
        .await
        .map_err(|e| e.to_string())?;

    Ok(result)
}
