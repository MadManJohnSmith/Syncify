//! Comandos de las ediciones mezcladas y de la exportación de un álbum (0167).
//! La lógica vive en `services::album_editions` y `services::album_export`.

use std::path::PathBuf;

use super::*;
use crate::commands::full_album::{export_reference_list, ReferenceList, ALBUM_CACHE, BASE_CACHE};
use crate::services::album_editions::{self, EditionAlbum, EditionPreference};
use crate::services::album_export::{self, ExportOperation, ExportPlan, ExportResult};
use crate::services::catalog_search::CatalogSearchGateway;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumEditionSettings {
    pub album_id: i64,
    pub mode: String,
    pub base_album_id: Option<i64>,
    pub export_layout: String,
    pub editions: Vec<EditionAlbum>,
    pub last_export: Option<ExportOperation>,
}

#[tauri::command]
pub async fn get_album_edition_settings(
    state: State<'_, AppState>,
    album_id: i64,
) -> Result<AlbumEditionSettings, String> {
    let context = album_editions::load_context(&state.db, album_id).await?;
    let last_export = album_export::last_operation(&state.db, album_id).await?;
    Ok(AlbumEditionSettings {
        album_id,
        base_album_id: context.base_album_id(),
        mode: context.preference.mode,
        export_layout: context.preference.export_layout,
        editions: context.editions,
        last_export,
    })
}

/// La lista cacheada es de una edición concreta: al cambiar la elección se
/// vuelve a pedir.
async fn forget_tracklists(db: &DbPool, album_id: i64) -> Result<(), String> {
    for edition in album_editions::load_context(db, album_id).await?.editions {
        ALBUM_CACHE.remove(edition.album_id);
        BASE_CACHE.remove(edition.album_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn set_album_edition_settings(
    state: State<'_, AppState>,
    album_id: i64,
    mode: String,
    base_album_id: Option<i64>,
    export_layout: String,
) -> Result<(), String> {
    let preference = EditionPreference {
        mode,
        base_album_id,
        export_layout,
    };
    album_editions::save_preference(&state.db, album_id, &preference).await?;
    forget_tracklists(&state.db, album_id).await
}

/// Cambia la copia que ocupa un hueco; `trackId: null` vuelve a la automática.
#[tauri::command]
pub async fn set_album_track_version(
    state: State<'_, AppState>,
    album_id: i64,
    slot_key: String,
    track_id: Option<i64>,
) -> Result<(), String> {
    album_editions::save_track_version(&state.db, album_id, &slot_key, track_id).await
}

/// Raíz de la biblioteca y, si se puede traer, la lista que numera.
async fn export_inputs(
    state: &State<'_, AppState>,
    album_id: i64,
) -> Result<(PathBuf, ReferenceList), String> {
    let paths = super::settings::resolve_effective_download_paths(&state.db).await?;
    let gateway = CatalogSearchGateway::new(state.db.clone());
    let list =
        export_reference_list(&state.db, &gateway, &ALBUM_CACHE, &BASE_CACHE, album_id).await?;
    Ok((PathBuf::from(paths.library_root), list))
}

#[tauri::command]
pub async fn preview_album_export(
    state: State<'_, AppState>,
    album_id: i64,
    layout: String,
) -> Result<ExportPlan, String> {
    let (root, list) = export_inputs(&state, album_id).await?;
    let remote = list.tracks.as_deref();
    let mut plan = album_export::plan_export(&state.db, album_id, &layout, &root, remote).await?;
    // Los avisos no entran en la firma del plan.
    if layout == "unified" {
        plan.warnings.extend(list.warning);
    }
    Ok(plan)
}

#[tauri::command]
pub async fn apply_album_export(
    state: State<'_, AppState>,
    album_id: i64,
    layout: String,
    token: String,
) -> Result<ExportResult, String> {
    let (root, list) = export_inputs(&state, album_id).await?;
    let remote = list.tracks.as_deref();
    let result =
        album_export::apply_export(&state.db, album_id, &layout, &root, remote, &token).await;
    state.storage_stats_cache.invalidate_all();
    result
}

#[tauri::command]
pub async fn undo_album_export(
    state: State<'_, AppState>,
    operation_id: i64,
) -> Result<ExportResult, String> {
    let result = album_export::undo_export(&state.db, operation_id).await;
    state.storage_stats_cache.invalidate_all();
    result
}
