//! WK03b (#434): preferencia de composición expuesta por IPC.
//!
//! La política de los tres modos vive en [`crate::webkit_probe::policy`] (#433);
//! este módulo solo guarda la preferencia en la KV `settings` para que el
//! arranque la consuma antes de crear WebKit. Es aditivo (`ipc:additive`): no
//! cambia comandos existentes ni requiere una migración nueva.
//!
//! Sin fila, la lectura devuelve el default de la política (`Automático` en
//! Linux). La lectura tolera filas corruptas y cae a `Compatible`, el lado
//! política, sin reescribirlas. La escritura valida el valor y guarda siempre la
//! forma canónica, de modo que un cliente no pueda persistir un modo que el
//! arranque no sepa interpretar.

use tauri::State;

use crate::webkit_probe::policy::CompositionMode;
use crate::{AppState, DbPool};

/// Clave KV de la preferencia persistida de composición.
pub const COMPOSITION_MODE_SETTING_KEY: &str = "composition_mode";

/// Modo persistido. Fila ausente: default de la política. Fila desconocida:
/// `Compatible`, porque un valor ilegible no autoriza acelerar.
pub async fn perform_get_composition_mode(db: &DbPool) -> Result<CompositionMode, String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ? LIMIT 1")
        .bind(COMPOSITION_MODE_SETTING_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| {
            format!(
                "Database error reading {}: {}",
                COMPOSITION_MODE_SETTING_KEY, e
            )
        })?;

    let Some((raw,)) = row else {
        return Ok(CompositionMode::default());
    };

    match CompositionMode::parse(&raw) {
        Some(mode) => Ok(mode),
        None => {
            tracing::warn!(
                key = COMPOSITION_MODE_SETTING_KEY,
                raw_value = %raw,
                "Unknown composition mode stored; falling back to compatible"
            );
            Ok(CompositionMode::Compatible)
        }
    }
}

/// Guarda el modo canónico; un valor fuera de contrato no escribe nada.
pub async fn perform_set_composition_mode(
    db: &DbPool,
    requested: &str,
) -> Result<CompositionMode, String> {
    let mode = CompositionMode::parse(requested).ok_or_else(|| {
        format!(
            "Invalid composition mode {:?}: expected compatible, auto or accelerated",
            requested
        )
    })?;

    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(COMPOSITION_MODE_SETTING_KEY)
    .bind(mode.as_str())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to save composition mode: {}", e))?;

    Ok(mode)
}

/// IPC: modo persistido que aplicará el próximo arranque.
#[tauri::command]
pub async fn get_composition_mode(state: State<'_, AppState>) -> Result<CompositionMode, String> {
    perform_get_composition_mode(&state.db).await
}

/// IPC: fija el modo persistido; el cambio se aplica al reiniciar.
#[tauri::command]
pub async fn set_composition_mode(
    state: State<'_, AppState>,
    mode: String,
) -> Result<CompositionMode, String> {
    perform_set_composition_mode(&state.db, &mode).await
}
