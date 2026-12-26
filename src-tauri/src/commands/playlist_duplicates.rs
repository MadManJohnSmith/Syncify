//! IPC de casi duplicados de playlist (#75, ADR-0006 decisión 34).
//!
//! La detección y la fusión viven en `services::playlist_duplicates`. Aquí la
//! ficha lee los pares con su diff y aplica la decisión explícita del usuario:
//! `merge` agrupa el par en una canónica y `dismiss` lo descarta (o separa uno
//! ya fusionado). Nada se fusiona sin esta acción.

use crate::services::playlist_duplicates::{
    decide_playlist_duplicate, list_pending_playlist_duplicates, list_playlist_duplicates,
    PendingPlaylistDuplicate, PlaylistDuplicateCandidate, PlaylistDuplicateDecision,
};

/// Pares de casi duplicados sin decidir, de todas las playlists.
#[tauri::command]
pub async fn get_pending_playlist_duplicates(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<PendingPlaylistDuplicate>, String> {
    list_pending_playlist_duplicates(&state.db).await
}

/// Casi duplicados vigentes de una playlist con el diff de pistas.
#[tauri::command]
pub async fn get_playlist_duplicates(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
) -> Result<Vec<PlaylistDuplicateCandidate>, String> {
    list_playlist_duplicates(&state.db, playlist_id).await
}

/// Decide un par de casi duplicados (`merge` o `dismiss`) y devuelve los pares
/// resultantes de la playlist.
#[tauri::command]
pub async fn resolve_playlist_duplicate(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
    other_playlist_id: i64,
    decision: String,
) -> Result<Vec<PlaylistDuplicateCandidate>, String> {
    let decision = PlaylistDuplicateDecision::parse(&decision)?;
    decide_playlist_duplicate(&state.db, playlist_id, other_playlist_id, decision).await
}
