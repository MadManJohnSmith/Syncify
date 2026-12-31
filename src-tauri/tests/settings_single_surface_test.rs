//! SB01 (#199): cada dato en una sola superficie.
//!
//! El límite concurrente vive en `sync_settings.max_concurrent_downloads` y
//! la ruta de descarga en `folder_settings.base_folder`. Ningún guardado
//! deja copias en `advanced_settings` ni en la KV `settings`; las lecturas
//! toleran restos legacy de versiones anteriores.

use sqlx::sqlite::SqlitePool;
use std::sync::Arc;

use syncify_tauri_lib::commands::settings::{
    perform_update_sync_settings, resolve_effective_download_paths,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::models::SyncSettings;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tempfile::TempDir;

async fn setup_app_state(initial_concurrency: usize) -> (AppState, SqlitePool, TempDir) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO service_preferences (service_name, priority, auto_import_enabled) VALUES ('spotify', 1, 1)")
        .execute(&pool).await.unwrap();

    let temp_dir = TempDir::new().expect("tempdir");
    let base_path = temp_dir.path().to_string_lossy().to_string();
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(&base_path)
        .execute(&pool)
        .await
        .unwrap();

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(initial_concurrency),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    (state, pool, temp_dir)
}

async fn kv_value(db: &SqlitePool, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .unwrap()
}

async fn sync_concurrency(db: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1")
        .fetch_one(db)
        .await
        .unwrap()
}

async fn advanced_concurrency(db: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT max_concurrent_downloads FROM advanced_settings WHERE id = 1")
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn concurrency_saves_leave_a_single_trace() {
    let (state, pool, _dir) = setup_app_state(2).await;

    // Vía 1: perform_set_max_concurrent_downloads.
    syncify_tauri_lib::commands::perform_set_max_concurrent_downloads(&state, 7)
        .await
        .expect("set_max_concurrent_downloads must succeed");
    assert_eq!(sync_concurrency(&pool).await, 7);
    assert_eq!(
        state.worker_state.max_concurrent(),
        7,
        "worker knob follows live"
    );
    assert_eq!(
        advanced_concurrency(&pool).await,
        3,
        "advanced_settings must not receive a copy (seed default untouched)"
    );
    assert!(kv_value(&pool, "dl_concurrent_downloads").await.is_none());

    // Vía 2: perform_update_sync_settings.
    let mut settings = SyncSettings::default();
    settings.max_concurrent_downloads = 5;
    perform_update_sync_settings(&state, settings)
        .await
        .expect("update_sync_settings must succeed");
    assert_eq!(sync_concurrency(&pool).await, 5);
    assert_eq!(state.worker_state.max_concurrent(), 5);
    assert_eq!(advanced_concurrency(&pool).await, 3, "no copy");
    assert!(kv_value(&pool, "dl_concurrent_downloads").await.is_none());
}

#[tokio::test]
async fn legacy_kv_values_are_still_resolved_when_canonical_is_empty() {
    // BD "antigua": canonical vacío, valores solo en la KV legacy.
    let (state, pool, temp_dir) = setup_app_state(2).await;
    let legacy_path = temp_dir.path().join("legacy-ruta");
    std::fs::create_dir_all(&legacy_path).unwrap();
    let legacy_path_str = legacy_path.to_string_lossy().to_string();

    sqlx::query("UPDATE folder_settings SET base_folder = '' WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_download_path', ?)")
        .bind(&legacy_path_str)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE sync_settings SET max_concurrent_downloads = 9 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    // Lectura tolerante de la ruta.
    let effective = resolve_effective_download_paths(&state.db).await.unwrap();
    assert_eq!(
        effective.library_root, legacy_path_str,
        "legacy KV path must be resolved when the canonical surface is empty"
    );

    // Lectura tolerante del límite: la consulta de arranque del worker
    // (COALESCE sync_settings → KV legacy) devuelve el valor del usuario.
    let restored: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(
            (SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1),
            (SELECT CAST(value AS INTEGER) FROM settings
             WHERE key = 'dl_concurrent_downloads' AND value IS NOT NULL AND TRIM(value) != '')
        )",
    )
    .fetch_optional(&state.db)
    .await
    .unwrap();
    assert_eq!(restored, Some(9));
}
