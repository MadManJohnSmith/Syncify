//! Reviews → Downloads (#939, puntos 3 y 4): entregas que el gate de entrega no
//! pudo confirmar y que esperan Keep anyway / Reject. La lógica vive en
//! [`crate::download::delivery_review`].

use super::*;
use crate::download::delivery_review::{self, DownloadReview};

/// Revisiones de descarga abiertas cuya fila sigue fallida.
#[tauri::command]
pub async fn list_download_reviews(
    state: State<'_, AppState>,
) -> Result<Vec<DownloadReview>, String> {
    delivery_review::list_pending(&state.db).await
}

/// `action`: `keep` devuelve el fichero a su destino y completa la descarga;
/// `reject` lo borra de la cuarentena.
#[tauri::command]
pub async fn resolve_download_review(
    review_id: i64,
    action: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let result = match action.as_str() {
        "keep" => delivery_review::keep(&state.db, &state.worker_state, review_id).await,
        "reject" => delivery_review::reject(&state.db, review_id).await,
        other => Err(format!("Unknown review action '{other}'")),
    };
    // También tras un fallo: el fichero pudo moverse antes de él.
    state.storage_stats_cache.invalidate_all();
    result
}
