//! Regression suite for the tray startup preferences (audit item 31).
//!
//! `get_tray_settings` answered with `TraySettings::default()` for every field
//! except `close_to_tray`, so the frontend read back `start_on_boot: false` /
//! `start_minimized: false` and sent those defaults back on every save — which
//! also wiped the autostart entry the user had just enabled.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::tray::load_tray_settings;

async fn setup_test_db() -> sqlx::SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

async fn save(pool: &sqlx::SqlitePool, key: &str, value: &str) {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await
    .expect("Failed to persist the setting");
}

#[tokio::test]
async fn tray_settings_persist_explicit_values_and_fall_back_on_garbage() {
    // (caso, close_to_tray guardado, start_on_boot guardado, close esperado, start esperado)
    let cases: [(&str, Option<&str>, Option<&str>, bool, Option<bool>); 3] = [
        ("clave ausente", None, None, true, None),
        (
            "false explícito",
            Some("false"),
            Some("false"),
            false,
            Some(false),
        ),
        ("valor basura", Some("maybe"), None, true, None),
    ];

    for (label, close_to_tray, start_on_boot, expected_close, expected_start) in cases {
        let pool = setup_test_db().await;
        if let Some(value) = close_to_tray {
            save(&pool, "close_to_tray", value).await;
        }
        if let Some(value) = start_on_boot {
            save(&pool, "start_on_boot", value).await;
        }

        let settings = load_tray_settings(&pool).await;

        assert_eq!(
            settings.close_to_tray, expected_close,
            "caso {label}: close_to_tray"
        );
        if let Some(expected) = expected_start {
            assert_eq!(
                settings.start_on_boot, expected,
                "caso {label}: start_on_boot"
            );
        }
    }
}
