//! IPC de las señales de biblioteca (`services/library_signals.rs`).

use crate::services::library_signals::{self, LibrarySignals};
use crate::AppState;
use tauri::State;

#[tauri::command]
pub async fn delete_decision_history(state: State<'_, AppState>) -> Result<u64, String> {
    crate::services::decision_log::clear(&state.db)
        .await
        .map_err(|e| format!("Database error: {e}"))
}

#[tauri::command]
pub async fn list_library_signals(
    state: State<'_, AppState>,
    track_id: Option<i64>,
) -> Result<LibrarySignals, String> {
    library_signals::list_signals(&state.db, track_id).await
}

#[tauri::command]
pub async fn resolve_library_signal(
    state: State<'_, AppState>,
    track_id: i64,
    code: String,
    evidence: String,
    accept: bool,
) -> Result<(), String> {
    library_signals::resolve_signal(&state.db, track_id, &code, &evidence, accept).await
}
