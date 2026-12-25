//! IPC de la limpieza de álbumes y artistas repetidos (#815, #816).
//!
//! La detección y la fusión viven en `services::library_dedup`; aquí solo se
//! exponen dos comandos finos. La vista previa (`preview_library_dedup`) no
//! escribe nunca; `apply_library_dedup` vuelve a detectar dentro de la
//! transacción y rechaza lo que ya no es lo que el usuario revisó.
//!
//! La UI entra por `ui/src/api/libraryDedup.ts`; las pistas repetidas siguen
//! en `commands::track_duplicates`.

use crate::services::library_data_repair::{self, LibraryRepairApplied, LibraryRepairReport};
use crate::services::library_dedup::{
    self, DedupGroupIds, LibraryDedupApplied, LibraryDedupPreview,
};
use crate::services::orphan_albums::{backup_and_verify, backup_path_beside};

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
