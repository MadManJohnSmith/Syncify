use super::DownloadItem;
use crate::AppState;
use tauri::State;
// Download Commands - submodule of crate::commands
//
// Download queue management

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
/// No hay tope de intentos; el contador vuelve a cero. Devuelve cuántas filas
/// volvieron: una por pista, y ninguna si la pista ya está en curso (#891).
///
/// Existe para que la UI no tenga que conocer dos comandos que hacen lo mismo:
/// `queue::retry_failed` acepta `queue_id: None` y llama al mismo sitio.
#[tauri::command]
pub async fn retry_failed_downloads(state: State<'_, AppState>) -> Result<i64, String> {
    tracing::info!("retry_failed_downloads called");

    let count = super::queue::perform_retry_all_failed(&state.db)
        .await
        .map_err(|e| format!("Database error: {e}"))?;

    tracing::info!(
        requeued = count,
        "Requeued failed downloads for manual retry"
    );

    Ok(count)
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

// End of file
