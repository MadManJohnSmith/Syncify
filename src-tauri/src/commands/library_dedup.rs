//! IPC de la limpieza de álbumes y artistas repetidos (#815, #816).
//!
//! La detección y la fusión viven en `services::library_dedup`; aquí solo se
//! exponen dos comandos finos. La vista previa (`preview_library_dedup`) no
//! escribe nunca; `apply_library_dedup` vuelve a detectar dentro de la
//! transacción y rechaza lo que ya no es lo que el usuario revisó.
//!
//! La UI entra por `ui/src/api/libraryDedup.ts`; las pistas repetidas siguen
//! en `commands::track_duplicates`.

use crate::services::library_dedup::{
    self, DedupGroupIds, LibraryDedupApplied, LibraryDedupPreview,
};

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
    library_dedup::apply(&state.db, &albums, &artists)
        .await
        .map_err(|error| error.to_string())
}
