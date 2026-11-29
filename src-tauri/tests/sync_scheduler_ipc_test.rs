//! Issue #464 — contrato IPC del scheduler de sincronización.
//!
//! Fija los nombres y tipos que consume `ui/src/api/syncScheduler.ts`: próximo
//! turno por cuenta en RFC 3339, pausa con su causa y la pausa manual visible
//! de inmediato en el estado que devuelven `pause_auto_sync`/`resume_auto_sync`.

use std::collections::HashMap;
use std::time::{Duration, UNIX_EPOCH};

use syncify_tauri_lib::commands::sync_scheduler::{SyncSchedulerAccount, SyncSchedulerState};
use syncify_tauri_lib::sync_scheduler::{
    self, AccountScheduleState, PauseCause, SchedulerSnapshot,
};

fn timestamp(secs: u64) -> std::time::SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(secs))
        .expect("timestamp")
}

fn account(
    account_id: i64,
    service: &str,
    next_run: Option<std::time::SystemTime>,
) -> AccountScheduleState {
    AccountScheduleState {
        account_id,
        service: service.to_string(),
        next_run,
        paused: false,
        pause_cause: None,
        consecutive_failures: 0,
        last_failure: None,
    }
}

#[test]
fn scheduler_state_serializes_the_contract_the_ui_reads() {
    let snapshot = SchedulerSnapshot {
        auto_sync_enabled: true,
        paused: false,
        pause_cause: None,
        accounts: vec![
            AccountScheduleState {
                consecutive_failures: 2,
                ..account(7, "qobuz", Some(timestamp(1_700_000_000)))
            },
            account(8, "tidal", None),
        ],
    };
    let names = HashMap::from([(7, "Cuenta Qobuz".to_string())]);

    let state = SyncSchedulerState::from_snapshot(snapshot, &names);
    let json = serde_json::to_value(&state).expect("el estado debe serializar");

    assert_eq!(json["auto_sync_enabled"], true);
    assert_eq!(json["paused"], false);
    assert_eq!(json["pause_cause"], serde_json::Value::Null);
    assert_eq!(json["accounts"][0]["account_id"], 7);
    assert_eq!(json["accounts"][0]["service"], "qobuz");
    assert_eq!(json["accounts"][0]["display_name"], "Cuenta Qobuz");
    assert_eq!(
        json["accounts"][0]["next_run"], "2023-11-14T22:13:20Z",
        "next_run es RFC 3339 UTC, el formato que la vista pasa a `new Date()`"
    );
    assert_eq!(json["accounts"][0]["consecutive_failures"], 2);
    assert_eq!(json["accounts"][1]["display_name"], serde_json::Value::Null);
    assert_eq!(json["accounts"][1]["next_run"], serde_json::Value::Null);
}

#[test]
fn paused_state_exposes_the_stable_cause_literals() {
    let snapshot = SchedulerSnapshot {
        auto_sync_enabled: true,
        paused: true,
        pause_cause: Some(PauseCause::Offline),
        accounts: vec![AccountScheduleState {
            paused: true,
            pause_cause: Some(PauseCause::Offline),
            ..account(7, "qobuz", Some(timestamp(1_700_000_000)))
        }],
    };

    let state = SyncSchedulerState::from_snapshot(snapshot, &HashMap::new());

    assert!(state.paused);
    assert_eq!(state.pause_cause.as_deref(), Some("offline"));
    assert!(state.accounts[0].paused);
    assert_eq!(state.accounts[0].pause_cause.as_deref(), Some("offline"));
    assert_eq!(
        PauseCause::User.as_str(),
        "user_paused",
        "la pausa manual conserva su literal estable"
    );
}

#[test]
fn manual_pause_is_immediate_in_the_ipc_state_and_resume_clears_it() {
    sync_scheduler::resume_auto_sync();

    sync_scheduler::pause_auto_sync();
    let paused =
        SyncSchedulerState::from_snapshot(sync_scheduler::scheduler_snapshot(), &HashMap::new());
    assert!(paused.paused, "pausar desde IPC debe verse al instante");
    assert_eq!(paused.pause_cause.as_deref(), Some("user_paused"));

    sync_scheduler::resume_auto_sync();
    let resumed =
        SyncSchedulerState::from_snapshot(sync_scheduler::scheduler_snapshot(), &HashMap::new());
    assert!(!resumed.paused, "reanudar limpia la pausa manual");
    assert_eq!(resumed.pause_cause, None);
}

#[test]
fn the_state_projection_keeps_account_order() {
    let snapshot = SchedulerSnapshot {
        auto_sync_enabled: false,
        paused: true,
        pause_cause: Some(PauseCause::AutoSyncDisabled),
        accounts: vec![
            account(1, "qobuz", Some(timestamp(1_700_000_000))),
            account(2, "tidal", Some(timestamp(1_700_000_100))),
        ],
    };

    let state = SyncSchedulerState::from_snapshot(snapshot, &HashMap::new());
    let ids: Vec<i64> = state
        .accounts
        .iter()
        .map(|account: &SyncSchedulerAccount| account.account_id)
        .collect();

    assert_eq!(ids, vec![1, 2]);
    assert_eq!(state.pause_cause.as_deref(), Some("auto_sync_disabled"));
}
