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
    /// A cancelled queue row again, with everything it was asked with.
    Requeue { queue_id: i64 },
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
        EnqueueDownloadsRequest::Requeue { queue_id } => {
            let job_id = perform_requeue_cancelled(&state.db, queue_id).await?;
            job_events::spawn_job_watch(app, state.db.clone(), job_id);
            state.worker_state.notify_available();
            Ok(serde_json::json!({ "jobId": job_id }))
        }
    };
    response.map_err(|e| format!("enqueue_downloads: {e}"))
}

/// Testable core of the `requeue` target. ADR-0022 keeps a cancelled row
/// terminal, so this inserts a new row and job copying the edition, quality,
/// fallback, priority and playlist of the cancelled one. Returns the job id.
pub async fn perform_requeue_cancelled(db: &crate::DbPool, queue_id: i64) -> Result<i64, String> {
    let error = |e: sqlx::Error| format!("Failed to queue the track again: {e}");
    let mut tx = db.begin().await.map_err(error)?;

    // La primera sentencia escribe: toma el turno antes de comprobar la cola,
    // así un doble clic no crea dos filas.
    let job_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_jobs (kind, label, status, source_service, destination_service, \
             preferred_account_id, quality_preference, allow_fallback, filter_json, \
             requested_count, estimated_count, created_at, updated_at) \
         SELECT COALESCE(j.kind, 'single'), j.label, 'running', j.source_service, \
             j.destination_service, j.preferred_account_id, dq.quality_preference, \
             dq.allow_fallback, COALESCE(j.filter_json, '{}'), 1, 1, \
             CURRENT_TIMESTAMP, CURRENT_TIMESTAMP \
         FROM download_queue dq LEFT JOIN download_jobs j ON j.id = dq.job_id \
         WHERE dq.id = ? AND dq.status = 'cancelled' \
         RETURNING id",
    )
    .bind(queue_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(error)?
    .ok_or_else(|| "Only a cancelled download can be queued again".to_string())?;

    let (live, downloaded_since): (bool, bool) = sqlx::query_as(
        "SELECT \
           EXISTS(SELECT 1 FROM download_queue q WHERE q.track_id = dq.track_id \
                  AND q.status IN ('queued', 'downloading')), \
           EXISTS(SELECT 1 FROM downloads d WHERE d.track_id = dq.track_id \
                  AND d.missing_since IS NULL AND d.downloaded_at > dq.created_at) \
         FROM download_queue dq WHERE dq.id = ?",
    )
    .bind(queue_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(error)?;
    // Un fichero anterior a la fila es el que una re-descarga forzada iba a
    // reemplazar; uno posterior ya entregó lo que la fila pedía.
    if live {
        return Err("AlreadyQueued: this track is already in the queue".to_string());
    }
    if downloaded_since {
        return Err(
            "AlreadyDownloaded: this track was downloaded after it was cancelled".to_string(),
        );
    }

    sqlx::query(
        "INSERT INTO download_queue (track_id, priority, quality_preference, requested_quality, \
             status, progress_percent, retry_count, position, resumable, service_id, service_name, \
             service_track_id, service_album_id, target_title, target_artist, target_album, \
             target_isrc, smart_studio_origin, allow_fallback, origin_service, \
             origin_service_track_id, job_id, created_at) \
         SELECT track_id, priority, quality_preference, requested_quality, 'queued', 0.0, 0, \
             (SELECT COALESCE(MAX(position), 0) + 1 FROM download_queue), resumable, service_id, \
             service_name, service_track_id, service_album_id, target_title, target_artist, \
             target_album, target_isrc, smart_studio_origin, allow_fallback, origin_service, \
             origin_service_track_id, ?, CURRENT_TIMESTAMP \
         FROM download_queue WHERE id = ?",
    )
    .bind(job_id)
    .bind(queue_id)
    .execute(&mut *tx)
    .await
    .map_err(error)?;

    tx.commit().await.map_err(error)?;
    Ok(job_id)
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
