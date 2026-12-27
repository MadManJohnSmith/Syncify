//! IPC de la limpieza de álbumes y artistas repetidos (#815, #816).
//!
//! La detección y la fusión viven en `services::library_dedup`; aquí solo se
//! exponen dos comandos finos. La vista previa (`preview_library_dedup`) no
//! escribe nunca; `apply_library_dedup` vuelve a detectar dentro de la
//! transacción y rechaza lo que ya no es lo que el usuario revisó.
//!
//! La UI entra por `ui/src/api/libraryDedup.ts`; las pistas repetidas siguen
//! en `commands::track_duplicates`.

use crate::services::empty_upc_albums::{
    self, AlbumReviewDecision, EmptyUpcAlbumDecision, EmptyUpcAlbumList,
};
use crate::services::library_data_repair::{self, LibraryRepairApplied, LibraryRepairReport};
use crate::services::library_dedup::{
    self, DedupGroupIds, LibraryDedupApplied, LibraryDedupPreview,
};
use crate::services::orphan_albums::{backup_and_verify, backup_path_beside, prune_backups};

/// Qué álbumes y artistas se fusionarían. Solo lee.
#[tauri::command]
pub async fn preview_library_dedup(
    state: tauri::State<'_, crate::AppState>,
) -> Result<LibraryDedupPreview, String> {
    library_dedup::preview(&state.db).await
}

/// Aplica los grupos confirmados, todos o ninguno, y devuelve cuántas filas
/// se plegaron.
#[tauri::command]
pub async fn apply_library_dedup(
    state: tauri::State<'_, crate::AppState>,
    albums: Vec<DedupGroupIds>,
    artists: Vec<DedupGroupIds>,
) -> Result<LibraryDedupApplied, String> {
    // Fusionar retira filas y no se puede deshacer: antes, copia de la base.
    let backup = backup_path_beside(&state.db, "library_merge")
        .await
        .ok_or_else(|| "nothing was merged: the database could not be backed up".to_string())?;
    backup_and_verify(&state.db, &backup).await?;
    library_dedup::apply(&state.db, &albums, &artists)
        .await
        .map_err(|error| error.to_string())
}

/// Qué datos guardados se arreglarían (ISRC, fechas, fuentes de Apple Music).
/// Solo lee.
#[tauri::command]
pub async fn preview_library_repair(
    state: tauri::State<'_, crate::AppState>,
) -> Result<LibraryRepairReport, String> {
    library_data_repair::preview(&state.db).await
}

/// Copia la base y aplica los arreglos. No borra filas.
#[tauri::command]
pub async fn apply_library_repair(
    state: tauri::State<'_, crate::AppState>,
) -> Result<LibraryRepairApplied, String> {
    let backup = backup_path_beside(&state.db, "data_repair")
        .await
        .ok_or_else(|| "nothing was changed: the database could not be backed up".to_string())?;
    library_data_repair::apply(&state.db, &backup).await
}

/// Álbumes vacíos con UPC por decidir (ADR-0027 §6). Solo lee.
#[tauri::command]
pub async fn list_empty_upc_albums(
    state: tauri::State<'_, crate::AppState>,
    include_decided: bool,
    limit: Option<usize>,
) -> Result<EmptyUpcAlbumList, String> {
    empty_upc_albums::list(&state.db, include_decided, limit).await
}

/// Conserva o descarta un álbum vacío: sale de la cola y no se borra nada.
#[tauri::command]
pub async fn decide_empty_upc_album(
    state: tauri::State<'_, crate::AppState>,
    album_id: i64,
    decision: AlbumReviewDecision,
) -> Result<EmptyUpcAlbumDecision, String> {
    empty_upc_albums::decide(&state.db, album_id, decision).await
}

/// Deshace una decisión: el álbum vuelve a la cola.
#[tauri::command]
pub async fn undo_empty_upc_album_decision(
    state: tauri::State<'_, crate::AppState>,
    decision_id: i64,
) -> Result<(), String> {
    empty_upc_albums::undo(&state.db, decision_id).await
}

/// Liga un álbum vacío a su único gemelo seguro, con copia previa de la base.
#[tauri::command]
pub async fn link_empty_upc_album(
    state: tauri::State<'_, crate::AppState>,
    album_id: i64,
    twin_id: i64,
) -> Result<(), String> {
    let backup = backup_path_beside(&state.db, "empty_album_link")
        .await
        .ok_or_else(|| "nothing was linked: the database could not be backed up".to_string())?;
    backup_and_verify(&state.db, &backup).await?;
    library_dedup::link_empty_upc_album(&state.db, album_id, twin_id)
        .await
        .map_err(|error| error.to_string())?;
    // Solo tras ligar: cinco intentos fallidos no deben llevarse las buenas.
    prune_backups(&backup, "empty_album_link", 5);
    Ok(())
}
