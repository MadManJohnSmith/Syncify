//! Tests for System Tray and Desktop Notification Contract (TASK-120)

use std::sync::Arc;
use syncify_tauri_lib::tray::{build_tray_menu, handle_menu_click};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

// ─────────────────────────────────────────────────────────────────────────────
// IN-4 regression: tray menu actions must execute real behavior in Rust.
// The former 'tray-action' events had no UI listener, leaving
// pause/resume/sync inoperative and 'Check for Updates' dangling.
// ─────────────────────────────────────────────────────────────────────────────

fn menu_item_ids<R: tauri::Runtime>(menu: &tauri::menu::Menu<R>) -> Vec<String> {
    menu.items()
        .expect("read tray menu items")
        .iter()
        .map(|item| item.id().as_ref().to_string())
        .collect()
}

#[test]
fn tray_menu_no_longer_contains_check_updates_item() {
    let app = tauri::test::mock_app();
    let handle = app.handle();

    // Visible window → the toggle item is "Hide Syncify" (id "hide");
    // idle → the action item is "Resume Downloads" (id "resume_downloads").
    let menu = build_tray_menu(&handle, true, false, 0, None).expect("Build tray menu");
    let ids = menu_item_ids(&menu);

    assert!(
        !ids.iter().any(|id| id == "check_updates"),
        "'Check for Updates' must be removed (no updater command exists in Rust); got {ids:?}"
    );
    for expected in [
        "open",
        "hide",
        "resume_downloads",
        "sync_all",
        "settings",
        "quit",
    ] {
        assert!(
            ids.iter().any(|id| id == expected),
            "tray menu must keep the '{expected}' item; got {ids:?}"
        );
    }

    // Hidden window → the toggle item is "Show Syncify" (id "show");
    // downloading → the action item is "Pause All Downloads" (id "pause_downloads").
    let menu_downloading = build_tray_menu(&handle, false, true, 5, None).expect("Build tray menu");
    let ids_downloading = menu_item_ids(&menu_downloading);
    assert!(
        !ids_downloading.iter().any(|id| id == "check_updates"),
        "'Check for Updates' must be removed (no updater command exists in Rust); got {ids_downloading:?}"
    );
    for expected in [
        "open",
        "show",
        "pause_downloads",
        "sync_all",
        "settings",
        "quit",
    ] {
        assert!(
            ids_downloading.iter().any(|id| id == expected),
            "tray menu must keep the '{expected}' item while downloading; got {ids_downloading:?}"
        );
    }
}

async fn tray_test_app() -> (
    tauri::App<tauri::test::MockRuntime>,
    syncify_tauri_lib::db::DbPool,
) {
    // Single connection: `sqlite::memory:` databases are per-connection.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("create in-memory pool");
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    (app, pool)
}

#[tokio::test]
async fn tray_menu_click_pause_and_resume_downloads_control_worker_state() {
    let (app, _db) = tray_test_app().await;
    let handle = app.handle();

    assert!(!handle.state::<AppState>().worker_state.is_paused());

    handle_menu_click(handle, "pause_downloads");
    assert!(
        handle.state::<AppState>().worker_state.is_paused(),
        "tray 'Pause All Downloads' must pause the download worker"
    );

    handle_menu_click(handle, "resume_downloads");
    assert!(
        !handle.state::<AppState>().worker_state.is_paused(),
        "tray 'Resume Downloads' must resume the download worker"
    );
}
