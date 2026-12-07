//! Comandos IPC del scheduler de sincronización (issue #464).
//!
//! Expone el estado observable de #455 —próximo turno por cuenta y pausa con
//! su causa— y permite pausar o reanudar el auto-sync desde la UI. Toda la
//! lógica de disparo sigue en [`crate::sync_scheduler`]; este módulo solo
//! proyecta su instantánea al contrato que consume `ui/src/api/syncScheduler.ts`.

use crate::commands::AppState;
use crate::sync_scheduler::{self, PauseCause, SchedulerSnapshot};
use serde::Serialize;
use std::collections::HashMap;
use std::time::SystemTime;
use tauri::State;

/// Una cuenta participante con su próximo turno y su estado de pausa.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncSchedulerAccount {
    pub account_id: i64,
    pub service: String,
    /// Nombre visible de la cuenta; `None` si la BD no lo trae.
    pub display_name: Option<String>,
    /// Próximo turno en RFC 3339 UTC (`last_synced + intervalo`, o el
    /// deadline del backoff tras un fallo).
    pub next_run: Option<String>,
    pub paused: bool,
    /// `user_paused` | `auto_sync_disabled` | `offline` | `environment_paused`.
    pub pause_cause: Option<String>,
    /// Fallos consecutivos: > 0 significa que `next_run` es un backoff.
    pub consecutive_failures: u32,
}

/// Estado observable del scheduler tal como lo consume la UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncSchedulerState {
    pub auto_sync_enabled: bool,
    pub paused: bool,
    pub pause_cause: Option<String>,
    pub accounts: Vec<SyncSchedulerAccount>,
}

impl SyncSchedulerState {
    /// Proyecta la instantánea del scheduler al contrato IPC. Los nombres de
    /// cuenta son opcionales; un id sin nombre conserva el estado igual.
    pub fn from_snapshot(
        snapshot: SchedulerSnapshot,
        display_names: &HashMap<i64, String>,
    ) -> Self {
        Self {
            auto_sync_enabled: snapshot.auto_sync_enabled,
            paused: snapshot.paused,
            pause_cause: snapshot
                .pause_cause
                .map(PauseCause::as_str)
                .map(str::to_string),
            accounts: snapshot
                .accounts
                .into_iter()
                .map(|account| SyncSchedulerAccount {
                    account_id: account.account_id,
                    service: account.service,
                    display_name: display_names.get(&account.account_id).cloned(),
                    next_run: system_time_to_rfc3339(account.next_run),
                    paused: account.paused,
                    pause_cause: account
                        .pause_cause
                        .map(PauseCause::as_str)
                        .map(str::to_string),
                    consecutive_failures: account.consecutive_failures,
                })
                .collect(),
        }
    }
}

fn system_time_to_rfc3339(time: Option<SystemTime>) -> Option<String> {
    time.map(|time| {
        chrono::DateTime::<chrono::Utc>::from(time)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    })
}

/// Lee el estado y le añade los nombres visibles de las cuentas. Un fallo al
/// leerlos no invalida el estado del scheduler: se devuelve sin nombres.
async fn state_with_display_names(db: &crate::DbPool) -> SyncSchedulerState {
    let display_names =
        match sqlx::query_as::<_, (i64, Option<String>)>("SELECT id, display_name FROM accounts")
            .fetch_all(db)
            .await
        {
            Ok(rows) => rows
                .into_iter()
                .filter_map(|(account_id, name)| name.map(|name| (account_id, name)))
                .collect(),
            Err(error) => {
                tracing::warn!(
                    "No se pudieron leer los nombres de cuenta para el scheduler: {}",
                    error
                );
                HashMap::new()
            }
        };

    SyncSchedulerState::from_snapshot(sync_scheduler::scheduler_snapshot(), &display_names)
}

/// Estado del scheduler: próximo turno por cuenta, pausa efectiva y su causa.
#[tauri::command]
pub async fn get_sync_scheduler_state(
    state: State<'_, AppState>,
) -> Result<SyncSchedulerState, String> {
    Ok(state_with_display_names(&state.db).await)
}

/// Pausa manual del auto-sync y devuelve el estado ya actualizado. La pausa
/// solo gobierna los disparos automáticos; un sync manual sigue disponible.
#[tauri::command]
pub async fn pause_auto_sync(state: State<'_, AppState>) -> Result<SyncSchedulerState, String> {
    sync_scheduler::pause_auto_sync();
    Ok(state_with_display_names(&state.db).await)
}

/// Reanuda el auto-sync y devuelve el estado ya actualizado. Una cuenta cuyo
/// intervalo venció durante la pausa se dispara en el siguiente tick.
#[tauri::command]
pub async fn resume_auto_sync(state: State<'_, AppState>) -> Result<SyncSchedulerState, String> {
    sync_scheduler::resume_auto_sync();
    Ok(state_with_display_names(&state.db).await)
}
