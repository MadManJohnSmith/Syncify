#![cfg(target_os = "linux")]
//! WK03b (#434): contrato IPC de la preferencia de composición.
//!
//! La política de los tres modos (#433) es pura; este test protege el cableado
//! aditivo: default `Compatible`, persistencia canónica en la KV `settings`,
//! rechazo de valores fuera de contrato y supervivencia a un pool nuevo (el
//! próximo arranque lee la misma fila).
//!
//! También congela el contrato de superficie: los dos comandos están en
//! `generate_handler!`, el wrapper de `ui/src/api/` es la única puerta y la
//! vista de ajustes no invoca Rust directamente.

use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::{
    perform_get_composition_mode, perform_set_composition_mode, COMPOSITION_MODE_SETTING_KEY,
};
use syncify_tauri_lib::webkit_probe::policy::CompositionMode;
use tempfile::TempDir;

async fn setup_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    pool
}

async fn file_pool(path: &std::path::Path) -> SqlitePool {
    let url = format!(
        "sqlite://{}?mode=rwc",
        path.to_string_lossy().replace('\\', "/")
    );
    let options = SqliteConnectOptions::from_str(&url)
        .expect("valid sqlite url")
        .create_if_missing(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("Failed to connect to file DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    pool
}

async fn raw_value(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(COMPOSITION_MODE_SETTING_KEY)
        .fetch_optional(pool)
        .await
        .expect("read raw composition mode")
}

#[tokio::test]
async fn composition_defaults_to_the_platform_default_and_round_trips_canonically() {
    let pool = setup_pool().await;

    let expected_default = if cfg!(target_os = "linux") {
        CompositionMode::Auto
    } else {
        CompositionMode::Compatible
    };
    assert_eq!(
        perform_get_composition_mode(&pool).await.unwrap(),
        expected_default,
        "an absent preference resolves the policy default (Auto on Linux)"
    );
    assert_eq!(raw_value(&pool).await, None, "reading must not write");

    assert_eq!(
        perform_set_composition_mode(&pool, "Auto").await.unwrap(),
        CompositionMode::Auto
    );
    assert_eq!(raw_value(&pool).await.as_deref(), Some("auto"));
    assert_eq!(
        perform_get_composition_mode(&pool).await.unwrap(),
        CompositionMode::Auto
    );

    assert_eq!(
        perform_set_composition_mode(&pool, "  accelerated  ")
            .await
            .unwrap(),
        CompositionMode::Accelerated
    );
    assert_eq!(raw_value(&pool).await.as_deref(), Some("accelerated"));

    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = ?")
        .bind(COMPOSITION_MODE_SETTING_KEY)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1, "the preference is one KV row, not a history");
}

#[tokio::test]
async fn composition_rejects_unknown_values_without_overwriting() {
    let pool = setup_pool().await;
    perform_set_composition_mode(&pool, "accelerated")
        .await
        .unwrap();

    let error = perform_set_composition_mode(&pool, "acelerado")
        .await
        .expect_err("a spelling outside the contract must be rejected");
    assert!(
        error.contains("Invalid composition mode"),
        "error must name the invalid value: {error}"
    );

    assert_eq!(
        perform_get_composition_mode(&pool).await.unwrap(),
        CompositionMode::Accelerated,
        "a rejected write must not disturb the stored preference"
    );
    assert_eq!(raw_value(&pool).await.as_deref(), Some("accelerated"));
}

#[tokio::test]
async fn composition_corrupt_row_falls_back_without_rewriting() {
    let pool = setup_pool().await;
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'bogus')")
        .bind(COMPOSITION_MODE_SETTING_KEY)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        perform_get_composition_mode(&pool).await.unwrap(),
        CompositionMode::Compatible,
        "an unknown stored value never authorizes acceleration"
    );
    assert_eq!(
        raw_value(&pool).await.as_deref(),
        Some("bogus"),
        "reading must not silently rewrite the row"
    );
}

#[tokio::test]
async fn composition_preference_survives_a_new_pool() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("composition-preference.db");

    {
        let pool = file_pool(&path).await;
        perform_set_composition_mode(&pool, "auto").await.unwrap();
        pool.close().await;
    }

    let reopened = file_pool(&path).await;
    assert_eq!(
        perform_get_composition_mode(&reopened).await.unwrap(),
        CompositionMode::Auto,
        "the next startup must read the saved preference from the same DB"
    );
}

#[test]
fn composition_modes_serialize_with_the_documented_wire_names() {
    for (mode, wire) in [
        (CompositionMode::Compatible, "compatible"),
        (CompositionMode::Auto, "auto"),
        (CompositionMode::Accelerated, "accelerated"),
    ] {
        assert_eq!(
            serde_json::to_value(mode).unwrap(),
            serde_json::json!(wire),
            "IPC wire name for {mode:?}"
        );
    }
}

#[test]
fn composition_ipc_is_registered_and_wrapped_by_the_api_layer() {
    let main_rs = include_str!("../src/main.rs");
    let handler_start = main_rs
        .find("tauri::generate_handler![")
        .expect("generate_handler! must exist");
    let handler_end = main_rs[handler_start..]
        .find("])")
        .expect("closing delimiter for generate_handler!");
    let handler_block = &main_rs[handler_start..handler_start + handler_end];

    for command in ["get_composition_mode", "set_composition_mode"] {
        assert!(
            handler_block.contains(&format!("::{}", command)),
            "{command} must be registered in generate_handler!"
        );
    }

    let wrapper = include_str!("../../ui/src/api/composition.ts");
    for command in ["get_composition_mode", "set_composition_mode"] {
        assert!(
            wrapper.contains(&format!("invokeCommand<unknown>('{command}'")),
            "the UI wrapper must be the single door for {command}"
        );
    }

    let view = include_str!("../../ui/src/views/settings/SettingsComposition.vue");
    assert!(
        view.contains("@/api/composition"),
        "the settings view must consume the API wrapper"
    );
    assert!(
        !view.contains("invokeCommand") && !view.contains("@tauri-apps/api/core"),
        "the settings view must not invoke Rust directly"
    );
}
