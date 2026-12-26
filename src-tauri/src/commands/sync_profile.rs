//! Comandos IPC del perfil de sincronización (issue #69, ADR-0006 decisiones
//! 3-5, 7 y 30): `get_sync_profile` devuelve el perfil ya resuelto —default del
//! servicio más override de la cuenta— y `update_sync_profile` persiste el
//! override. La UI nunca mezcla las dos fuentes por su cuenta.

use crate::commands::AppState;
use crate::sync::profile::{self as sync_profile, SyncProfile, SyncProfileUpdate};
use tauri::State;

/// Perfil efectivo de una cuenta: modo, intervalo, colecciones y participación.
#[tauri::command]
pub async fn get_sync_profile(
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<SyncProfile, String> {
    sync_profile::load_sync_profile(&state.db, account_id).await
}

/// Guarda el override de la cuenta y devuelve el perfil resuelto resultante.
///
/// Un campo `null` hereda del servicio. `mirror_quarantine` ya tiene motor
/// (T07/#413); el espejo estricto y el bidireccional se rechazan con su motivo.
#[tauri::command]
pub async fn update_sync_profile(
    state: State<'_, AppState>,
    account_id: i64,
    profile: SyncProfileUpdate,
) -> Result<SyncProfile, String> {
    sync_profile::save_account_profile(&state.db, account_id, &profile).await
}

/// S-28: «Sync all» de Cuentas es el mismo recorrido que el de la bandeja:
/// todas las cuentas activas que participan, respetando la pausa de cada una.
/// Devuelve cuántas terminaron sin error y el motivo de cada fallo.
#[tauri::command]
pub async fn sync_all_participating_accounts(
    app: tauri::AppHandle,
) -> Result<crate::tray::SyncAllOutcome, String> {
    crate::tray::sync_all_services(&app).await
}
