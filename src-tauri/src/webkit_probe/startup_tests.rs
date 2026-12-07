//! #54: cableado de la política antes de crear WebKit.

use std::path::PathBuf;

use tempfile::TempDir;

use super::policy::{CompositionMode, ProbeOutcome, RenderingRoute};
use super::startup::{
    cached_probe_outcome, read_persisted_mode, store_probe_outcome, StartupInputs,
    StartupRendering, APP_IDENTIFIER, LEDGER_FILE, PROBE_CACHE_FILE, UNSUPPORTED_CACHE_TTL_SECS,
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
fn a_verdict_is_reused_only_for_the_same_environment_and_expires_when_negative() {
    // (resultado guardado, fingerprint guardado, fingerprint consultado, edad, esperado)
    let cases = [
        (
            ProbeOutcome::Supported,
            "fp-a",
            "fp-a",
            UNSUPPORTED_CACHE_TTL_SECS * 10,
            Some(ProbeOutcome::Supported),
        ),
        (ProbeOutcome::Supported, "fp-a", "fp-b", 0, None),
        (
            ProbeOutcome::Unsupported,
            "fp-a",
            "fp-a",
            1,
            Some(ProbeOutcome::Unsupported),
        ),
        (
            ProbeOutcome::Unsupported,
            "fp-a",
            "fp-a",
            UNSUPPORTED_CACHE_TTL_SECS,
            None,
        ),
    ];

    for (stored, stored_fp, queried_fp, age, expected) in cases {
        let dir = TempDir::new().unwrap();
        let cache = dir.path().join(PROBE_CACHE_FILE);
        store_probe_outcome(&cache, stored_fp, stored, 1_000).unwrap();
        assert_eq!(
            cached_probe_outcome(&cache, queried_fp, 1_000 + age),
            expected,
            "{stored:?} {stored_fp}->{queried_fp} edad {age}"
        );
    }
}

#[test]
fn inconclusive_verdicts_and_garbage_are_never_reused() {
    let dir = TempDir::new().unwrap();
    let cache = dir.path().join(PROBE_CACHE_FILE);
    store_probe_outcome(&cache, "fp-a", ProbeOutcome::Inconclusive, 1_000).unwrap();
    assert!(!cache.exists());
    std::fs::write(&cache, b"{not json").unwrap();
    assert_eq!(cached_probe_outcome(&cache, "fp-a", 1_000), None);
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

/// La recuperación `--syncify-compatible` impone sus variables aunque el
/// entorno traiga otro valor; la preferencia compatible de Settings respeta un
/// override explícito del operador.
#[test]
fn only_the_recovery_override_forces_the_compatible_environment() {
    let dir = TempDir::new().unwrap();
    let mut recovery = inputs(
        Some(CompositionMode::Accelerated),
        ProbeOutcome::Supported,
        Some(dir.path().join(LEDGER_FILE)),
    );
    recovery.override_mode = Some(CompositionMode::Compatible);
    let rendering = StartupRendering::resolve(recovery);
    assert_eq!(rendering.decision.route, RenderingRoute::Compatible);
    assert!(rendering.forces_environment());

    let preference = StartupRendering::resolve(inputs(
        Some(CompositionMode::Compatible),
        ProbeOutcome::Supported,
        Some(dir.path().join(LEDGER_FILE)),
    ));
    assert_eq!(preference.decision.route, RenderingRoute::Compatible);
    assert!(!preference.forces_environment());
}
