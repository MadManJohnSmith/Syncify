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
use syncify_core_domain::account_failure::AccountDisposition;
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

/// Una plantilla de migración programada con su próximo turno, pausa y fallo.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncSchedulerTemplate {
    pub template_id: i64,
    pub name: String,
    pub source_service: String,
    pub destination_service: String,
    pub next_run: Option<String>,
    pub paused: bool,
    pub pause_cause: Option<String>,
    pub consecutive_failures: u32,
    pub last_failure: Option<String>,
    pub needs_reauth: bool,
    pub schedule_enabled: bool,
}

/// Estado observable del scheduler tal como lo consume la UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncSchedulerState {
    pub auto_sync_enabled: bool,
    pub paused: bool,
    pub pause_cause: Option<String>,
    pub accounts: Vec<SyncSchedulerAccount>,
    pub templates: Vec<SyncSchedulerTemplate>,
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
            templates: snapshot
                .templates
                .into_iter()
                .map(|template| {
                    let needs_reauth = template.last_failure.is_some_and(|failure| {
                        matches!(
                            failure.disposition(template.consecutive_failures),
                            AccountDisposition::PauseForReauth
                        )
                    });
                    SyncSchedulerTemplate {
                        template_id: template.template_id,
                        name: template.name,
                        source_service: template.source_service,
                        destination_service: template.destination_service,
                        next_run: system_time_to_rfc3339(template.next_run),
                        paused: template.paused,
                        pause_cause: template
                            .pause_cause
                            .map(PauseCause::as_str)
                            .map(str::to_string),
                        consecutive_failures: template.consecutive_failures,
                        last_failure: template
                            .last_failure
                            .map(|failure| failure.as_str().to_string()),
                        needs_reauth,
                        schedule_enabled: true,
                    }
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

/// Lee el estado y le añade los nombres visibles de las cuentas y las plantillas
/// programadas persistidas (incluyendo pausadas) para reflejar cambios al instante
/// sin esperar el siguiente tick de 30 s del scheduler.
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

    let mut state =
        SyncSchedulerState::from_snapshot(sync_scheduler::scheduler_snapshot(), &display_names);

    if let Ok(persisted) = sqlx::query_as::<_, crate::models::MigrationTemplate>(
        "SELECT * FROM migration_templates WHERE schedule_enabled = 1 OR schedule_interval_hours IS NOT NULL ORDER BY id",
    )
    .fetch_all(db)
    .await
    {
        let mut by_id: HashMap<i64, SyncSchedulerTemplate> = state
            .templates
            .into_iter()
            .map(|template| (template.template_id, template))
            .collect();

        let mut merged = Vec::with_capacity(persisted.len());
        for row in persisted {
            if let Some(mut existing) = by_id.remove(&row.id) {
                existing.name = row.name;
                existing.source_service = row.source_service;
                existing.destination_service = row.destination_service;
                existing.schedule_enabled = row.schedule_enabled;
                if !row.schedule_enabled {
                    existing.paused = true;
                    existing.next_run = None;
                }
                merged.push(existing);
            } else {
                merged.push(SyncSchedulerTemplate {
                    template_id: row.id,
                    name: row.name,
                    source_service: row.source_service,
                    destination_service: row.destination_service,
                    next_run: None,
                    paused: !row.schedule_enabled || state.paused,
                    pause_cause: if row.schedule_enabled {
                        state.pause_cause.clone()
                    } else {
                        None
                    },
                    consecutive_failures: 0,
                    last_failure: None,
                    needs_reauth: false,
                    schedule_enabled: row.schedule_enabled,
                });
            }
        }
        state.templates = merged;
    }

    state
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_scheduler::{AccountScheduleState, SchedulerSnapshot};
    use std::time::{Duration, UNIX_EPOCH};

    fn timestamp(secs: u64) -> SystemTime {
        UNIX_EPOCH
            .checked_add(Duration::from_secs(secs))
            .expect("timestamp")
    }

    fn account(account_id: i64, service: &str, next_run: SystemTime) -> AccountScheduleState {
        AccountScheduleState {
            account_id,
            service: service.to_string(),
            next_run: Some(next_run),
            paused: false,
            pause_cause: None,
            consecutive_failures: 0,
            last_failure: None,
        }
    }

    #[test]
    fn projects_the_snapshot_to_the_ipc_contract() {
        let snapshot = SchedulerSnapshot {
            auto_sync_enabled: true,
            paused: true,
            pause_cause: Some(PauseCause::Offline),
            accounts: vec![account(7, "qobuz", timestamp(1_700_000_000))],
            templates: vec![crate::sync_scheduler::TemplateScheduleState {
                template_id: 42,
                name: "Daily Spotify to Qobuz".to_string(),
                source_service: "spotify".to_string(),
                destination_service: "qobuz".to_string(),
                next_run: Some(timestamp(1_700_003_600)),
                paused: true,
                pause_cause: Some(PauseCause::Offline),
                consecutive_failures: 1,
                last_failure: Some(
                    syncify_core_domain::account_failure::AccountFailure::AuthExpired,
                ),
            }],
        };
        let names = HashMap::from([(7, "Cuenta Qobuz".to_string())]);

        let state = SyncSchedulerState::from_snapshot(snapshot, &names);

        assert!(state.paused);
        assert_eq!(state.pause_cause.as_deref(), Some("offline"));
        assert_eq!(state.accounts.len(), 1);
        let projected = &state.accounts[0];
        assert_eq!(projected.display_name.as_deref(), Some("Cuenta Qobuz"));
        assert_eq!(projected.service, "qobuz");
        assert_eq!(
            projected.next_run.as_deref(),
            Some("2023-11-14T22:13:20Z"),
            "el próximo turno viaja en RFC 3339 UTC"
        );

        assert_eq!(state.templates.len(), 1);
        let projected_template = &state.templates[0];
        assert_eq!(projected_template.template_id, 42);
        assert_eq!(projected_template.name, "Daily Spotify to Qobuz");
        assert_eq!(projected_template.source_service, "spotify");
        assert_eq!(projected_template.destination_service, "qobuz");
        assert_eq!(
            projected_template.next_run.as_deref(),
            Some("2023-11-14T23:13:20Z")
        );
        assert!(projected_template.paused);
        assert_eq!(projected_template.pause_cause.as_deref(), Some("offline"));
        assert_eq!(projected_template.consecutive_failures, 1);
        assert_eq!(
            projected_template.last_failure.as_deref(),
            Some("auth_expired")
        );
        assert!(projected_template.needs_reauth);
    }
}
