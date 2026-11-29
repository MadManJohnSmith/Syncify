//! P06b (#414): persistencia y validación del ajuste de crossfade.
//!
//! El motor de #407 solo entiende la duración de la mezcla (0 = gapless). Este
//! test fija el contrato de la capa de preferencias: apagado por defecto,
//! roundtrip en SQLite, límites inclusivos 0/12 s, rechazo de valores fuera de
//! rango por IPC y degradación segura de una fila KV corrupta.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_tauri_lib::commands::settings::{
    perform_get_crossfade_settings, perform_set_crossfade_settings, validate_crossfade_seconds,
    CrossfadeSettings, CROSSFADE_SECONDS_KEY, MAX_CROSSFADE_SECONDS,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;

async fn setup_app_state() -> (AppState, SqlitePool) {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(3),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    };

    (state, pool)
}

async fn stored_value(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(CROSSFADE_SECONDS_KEY)
        .fetch_optional(pool)
        .await
        .expect("read settings KV")
}

async fn write_stored_value(pool: &SqlitePool, value: &str) {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(CROSSFADE_SECONDS_KEY)
    .bind(value)
    .execute(pool)
    .await
    .expect("seed settings KV");
}

#[tokio::test]
async fn crossfade_defaults_to_off_and_persists_across_reads() {
    let (state, pool) = setup_app_state().await;

    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap(),
        CrossfadeSettings::default(),
        "an untouched database must read as gapless"
    );
    assert!(
        stored_value(&pool).await.is_none(),
        "reading must not write a default row"
    );

    let saved = perform_set_crossfade_settings(&pool, 7.5).await.unwrap();
    assert_eq!(saved.seconds, 7.5);
    assert_eq!(stored_value(&pool).await.as_deref(), Some("7.5"));

    // Una lectura nueva (equivalente a reiniciar la app) ve el valor guardado.
    assert_eq!(
        perform_get_crossfade_settings(&state.db)
            .await
            .unwrap()
            .seconds,
        7.5
    );

    perform_set_crossfade_settings(&pool, 0.0).await.unwrap();
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        0.0
    );
}

#[tokio::test]
async fn crossfade_accepts_both_inclusive_bounds() {
    let (_state, pool) = setup_app_state().await;

    assert_eq!(
        perform_set_crossfade_settings(&pool, 0.0)
            .await
            .unwrap()
            .seconds,
        0.0
    );
    assert_eq!(
        perform_set_crossfade_settings(&pool, MAX_CROSSFADE_SECONDS)
            .await
            .unwrap()
            .seconds,
        MAX_CROSSFADE_SECONDS
    );
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        MAX_CROSSFADE_SECONDS
    );
}

#[tokio::test]
async fn crossfade_rejects_values_outside_the_range_without_writing() {
    let (_state, pool) = setup_app_state().await;
    perform_set_crossfade_settings(&pool, 6.0).await.unwrap();

    for invalid in [
        -0.1,
        MAX_CROSSFADE_SECONDS + 0.1,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let error = perform_set_crossfade_settings(&pool, invalid)
            .await
            .expect_err("out-of-range crossfade must be rejected");
        assert!(
            error.contains("must be between 0 and 12"),
            "unexpected rejection message: {error}"
        );
        assert_eq!(
            stored_value(&pool).await.as_deref(),
            Some("6"),
            "a rejected write must leave the previous value untouched"
        );
    }

    assert!(validate_crossfade_seconds(12.0).is_ok());
    assert!(validate_crossfade_seconds(12.000_001).is_err());
}

#[tokio::test]
async fn crossfade_saturates_corrupt_stored_values_on_read() {
    let (_state, pool) = setup_app_state().await;

    write_stored_value(&pool, "99").await;
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        12.0,
        "a stored value above the max is clamped, like the engine does"
    );

    write_stored_value(&pool, "-4").await;
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        0.0
    );

    write_stored_value(&pool, "not-a-number").await;
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        0.0,
        "an unparseable row degrades to gapless instead of failing"
    );

    write_stored_value(&pool, "  ").await;
    assert_eq!(
        perform_get_crossfade_settings(&pool).await.unwrap().seconds,
        0.0
    );
}

#[test]
fn crossfade_max_matches_engine() {
    assert_eq!(
        MAX_CROSSFADE_SECONDS,
        syncify_player::crossfade::MAX_CROSSFADE_DURATION.as_secs_f64(),
        "the preference ceiling and the engine ceiling must stay identical"
    );
}
