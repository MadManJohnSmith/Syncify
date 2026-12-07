//! Issue #464 — la pausa manual se ve al instante en el estado IPC que devuelven
//! `pause_auto_sync`/`resume_auto_sync`.

use std::collections::HashMap;

use syncify_tauri_lib::commands::sync_scheduler::SyncSchedulerState;
use syncify_tauri_lib::sync_scheduler;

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
