#[allow(unused_imports)]
use super::*;

// Download Commands - submodule of crate::commands
//
// Download queue management

/// Queue tracks for download as a single selection job
#[tauri::command]
pub async fn queue_downloads(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> Result<i64, String> {
    let job_id = perform_queue_downloads(&state.db, &track_ids).await?;
    // Sin watcher, un job con filas no pasaba nunca a terminal (#660 F15):
    // el mismo ciclo que `create_download_job`.
    crate::download::job_events::spawn_job_watch(app, state.db.clone(), job_id);
    Ok(job_id)
}

/// Cuerpo testable de [`queue_downloads`]: crea el job de selección y encola
/// cada pista contra él.
pub async fn perform_queue_downloads(db: &crate::DbPool, track_ids: &[i64]) -> Result<i64, String> {
    tracing::info!("queue_downloads called with {} tracks", track_ids.len());

    let job_request = crate::download::jobs::DownloadJobRequest {
        kind: "selection".to_string(),
        filter: crate::download::jobs::DownloadJobFilter {
            track_ids: Some(track_ids.to_vec()),
            ..Default::default()
        },
        ..Default::default()
    };
    let job_id = crate::download::jobs::create_job(db, &job_request)
        .await
        .map_err(|e| e.to_string())?;

    let mut queued: i64 = 0;
    for track_id in track_ids {
        let res = perform_add_to_queue(
            db,
            *track_id,
            Some(50),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(true),
            Some(false),
            None,
            Some(job_id),
        )
        .await;

        match res {
            Ok(_) => queued += 1,
            Err(error) => tracing::warn!(
                job_id,
                track_id = *track_id,
                %error,
                "[queue_downloads] track not enqueued"
            ),
        }
    }

    let requested = track_ids.len() as i64;
    sqlx::query(
        "UPDATE download_jobs SET requested_count = ?, estimated_count = ?, skipped_count = ?, \
         updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(requested)
    .bind(0_i64)
    .bind(requested - queued)
    .bind(job_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    // Encolado terminado: un job vacío o todo saltado pasa ya a terminal.
    crate::download::jobs::refresh_job_status(db, job_id, Some(true))
        .await
        .map_err(|e| e.to_string())?;

    tracing::info!(
        "queue_downloads created job {} (queued {}/{})",
        job_id,
        queued,
        requested
    );
    Ok(job_id)
}

/// Get current download queue
#[tauri::command]
pub async fn get_download_queue(state: State<'_, AppState>) -> Result<Vec<DownloadItem>, String> {
    tracing::info!("get_download_queue called");

    let downloads = sqlx::query_as::<_, DownloadItem>(
        r#"
        SELECT
            dq.id,
            t.title,
            COALESCE(a.name, 'Unknown') as artist_name,
            dq.status,
            dq.progress_percent
        FROM download_queue dq
        JOIN tracks t ON t.id = dq.track_id
        LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
        LEFT JOIN artists a ON a.id = ta.artist_id
        WHERE dq.status IN ('queued', 'downloading')
        ORDER BY dq.priority DESC, dq.created_at ASC
        LIMIT 50
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    Ok(downloads)
}

// ==============================================
// SERVICE COMMANDS
// ==============================================

/// Get failed downloads
#[tauri::command]
pub async fn get_failed_downloads(state: State<'_, AppState>) -> Result<Vec<DownloadItem>, String> {
    tracing::info!("get_failed_downloads called");

    let downloads = sqlx::query_as::<_, DownloadItem>(
        r#"
        SELECT
            dq.id,
            t.title,
            COALESCE(a.name, 'Unknown') as artist_name,
            dq.status,
            dq.progress_percent
        FROM download_queue dq
        JOIN tracks t ON t.id = dq.track_id
        LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
        LEFT JOIN artists a ON a.id = ta.artist_id
        WHERE dq.status = 'failed'
        ORDER BY dq.created_at DESC
        LIMIT 100
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    Ok(downloads)
}

/// Reintenta manualmente todas las descargas en `failed`.
///
/// Delega en [`super::queue::perform_retry_all_failed`], la transición
/// ManualRetry de ADR-0022: reencola todas las filas fallidas, incluidas las
/// clases terminales, porque el usuario pudo arreglar la cuenta o la conexión.
/// No hay tope de intentos; el contador vuelve a cero.
///
/// Existe para que la UI no tenga que conocer dos comandos que hacen lo mismo:
/// `queue::retry_failed` acepta `queue_id: None` y llama al mismo sitio.
#[tauri::command]
pub async fn retry_failed_downloads(state: State<'_, AppState>) -> Result<String, String> {
    tracing::info!("retry_failed_downloads called");

    let count = super::queue::perform_retry_all_failed(&state.db)
        .await
        .map_err(|e| format!("Database error: {e}"))?;

    tracing::info!(
        requeued = count,
        "Requeued failed downloads for manual retry"
    );

    Ok(format!("Requeued {count} failed downloads"))
}

/// Clear failed downloads
#[tauri::command]
pub async fn clear_failed_downloads(state: State<'_, AppState>) -> Result<String, String> {
    tracing::info!("clear_failed_downloads called");

    let result = sqlx::query("DELETE FROM download_queue WHERE status = 'failed'")
        .execute(&state.db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

    Ok(format!(
        "Cleared {} failed downloads",
        result.rows_affected()
    ))
}

// ==============================================
// DOWNLOAD SERVICE COMMANDS (Rust-native)
// ==============================================

use crate::services::tidal_pipeline::{
    execute_tidal_single_track_download, TidalSingleTrackRequest, TidalSingleTrackResponse,
};

/// Download a single track directly from Tidal with full pipeline (resolution, validation, Vorbis tagging, staging, SQLite persistence)
#[tauri::command]
pub async fn download_tidal_single_track(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
    track_id_or_query: String,
    quality: Option<String>,
    output_dir: Option<String>,
    allow_fallback: Option<bool>,
) -> Result<TidalSingleTrackResponse, String> {
    tracing::info!(
        "download_tidal_single_track called for target '{}'",
        track_id_or_query
    );

    let req = TidalSingleTrackRequest {
        track_id_or_query,
        requested_quality: quality,
        output_dir,
        allow_lossy_fallback: allow_fallback,
        ..Default::default()
    };

    let app_clone = app_handle.clone();
    let on_progress = move |event: syncify_core_domain::events::PipelineProgressEvent| {
        // Single canonical progress channel (IN-4): the UI listens on 'syncify:progress'.
        let _ = app_clone.emit("syncify:progress", &event);
    };

    execute_tidal_single_track_download(&state.db, req, on_progress).await
}

// End of file
