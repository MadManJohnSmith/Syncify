//! #54: cableado de la política antes de crear WebKit.

use std::path::PathBuf;

use tempfile::TempDir;

use super::policy::{CompositionMode, ProbeOutcome, RenderingRoute};
use super::startup::{
    load_ledger, read_persisted_mode, StartupInputs, StartupRendering, APP_IDENTIFIER,
    COMPATIBLE_ENV, LEDGER_FILE,
};

fn inputs(
    preference: Option<CompositionMode>,
    probe: ProbeOutcome,
    ledger_path: Option<PathBuf>,
) -> StartupInputs {
    StartupInputs {
        override_mode: None,
        preference,
        probe,
        fingerprint_complete: true,
        fingerprint: "fp-iris".into(),
        ledger_path,
    }
}

#[test]
fn without_a_stored_preference_the_start_stays_compatible() {
    let dir = TempDir::new().unwrap();
    let rendering = StartupRendering::resolve(inputs(
        None,
        ProbeOutcome::Supported,
        Some(dir.path().join(LEDGER_FILE)),
    ));
    assert_eq!(rendering.decision.route, RenderingRoute::Compatible);
    assert_eq!(rendering.environment(), &COMPATIBLE_ENV);
    assert!(!dir.path().join(LEDGER_FILE).exists());
}

#[test]
fn auto_with_a_positive_probe_accelerates_and_leaves_the_attempt_marker() {
    let dir = TempDir::new().unwrap();
    let ledger = dir.path().join(LEDGER_FILE);
    let rendering = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        Some(ledger.clone()),
    ));
    assert_eq!(rendering.decision.route, RenderingRoute::Accelerated);
    assert!(rendering.environment().is_empty());
    assert!(load_ledger(&ledger).blocks_auto_acceleration("fp-iris"));
}

#[test]
fn an_accelerated_start_that_never_reached_the_ui_is_not_retried() {
    let dir = TempDir::new().unwrap();
    let ledger = dir.path().join(LEDGER_FILE);
    // Primer arranque: acelera y WebKit aborta antes de cargar la página.
    let first = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        Some(ledger.clone()),
    ));
    assert_eq!(first.decision.route, RenderingRoute::Accelerated);
    drop(first);

    let second = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        Some(ledger),
    ));
    assert_eq!(second.decision.route, RenderingRoute::Compatible);
    assert_eq!(second.decision.reason, "previous-failure-fingerprint");
}

#[test]
fn reaching_the_ui_clears_the_marker_so_the_next_start_accelerates_again() {
    let dir = TempDir::new().unwrap();
    let ledger = dir.path().join(LEDGER_FILE);
    let first = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        Some(ledger.clone()),
    ));
    first.mark_ui_reached();
    first.mark_ui_reached();
    assert!(!ledger.exists());

    let second = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        Some(ledger),
    ));
    assert_eq!(second.decision.route, RenderingRoute::Accelerated);
}

#[test]
fn auto_does_not_accelerate_when_the_marker_cannot_be_written() {
    let rendering = StartupRendering::resolve(inputs(
        Some(CompositionMode::Auto),
        ProbeOutcome::Supported,
        None,
    ));
    assert_eq!(rendering.decision.route, RenderingRoute::Compatible);
    assert_eq!(rendering.decision.reason, "attempt-marker-unavailable");
}

#[test]
fn an_explicit_accelerated_choice_does_not_need_the_marker() {
    let rendering = StartupRendering::resolve(inputs(
        Some(CompositionMode::Accelerated),
        ProbeOutcome::Unsupported,
        None,
    ));
    assert_eq!(rendering.decision.route, RenderingRoute::Accelerated);
}

#[test]
fn the_recovery_override_wins_over_a_stored_accelerated_preference() {
    let dir = TempDir::new().unwrap();
    let mut input = inputs(
        Some(CompositionMode::Accelerated),
        ProbeOutcome::Supported,
        Some(dir.path().join(LEDGER_FILE)),
    );
    input.override_mode = Some(CompositionMode::Compatible);
    let rendering = StartupRendering::resolve(input);
    assert_eq!(rendering.decision.route, RenderingRoute::Compatible);
    assert_eq!(rendering.decision.reason, "override-compatible");
}

#[tokio::test]
async fn the_stored_preference_is_read_without_migrating_the_database() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("syncify.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(read_persisted_mode(&db_path).await, None);
    sqlx::query("INSERT INTO settings (key, value) VALUES ('composition_mode', 'auto')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    assert_eq!(
        read_persisted_mode(&db_path).await,
        Some(CompositionMode::Auto)
    );
    assert_eq!(
        read_persisted_mode(&dir.path().join("missing.db")).await,
        None
    );
}

#[test]
fn the_data_dir_identifier_matches_tauri_conf() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(conf["identifier"].as_str(), Some(APP_IDENTIFIER));
}
