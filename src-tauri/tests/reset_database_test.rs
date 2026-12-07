//! #490: el reset de biblioteca vacía todas las tablas de dominio y conserva
//! cuentas y ajustes. Cada tabla nueva tiene que clasificarse en
//! `RESET_CLEARED_TABLES` o `RESET_PRESERVED_TABLES`: sin esa decisión, una
//! migración deja datos huérfanos tras el reset (pasó con `download_jobs`,
//! `sync_runs` y las tablas de ediciones).

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{perform_reset_database, RESET_CLEARED_TABLES};

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory db");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("fk on");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

#[tokio::test]
async fn reset_clears_jobs_sync_runs_and_identity_data() {
    let pool = migrated_pool().await;

    sqlx::query("INSERT INTO tracks (id, title, duration_ms) VALUES (1, 'T', 1000)")
        .execute(&pool)
        .await
        .expect("track");
    sqlx::query(
        "INSERT INTO download_jobs (kind, status, requested_count, estimated_count)
         VALUES ('selection', 'completed', 1, 1)",
    )
    .execute(&pool)
    .await
    .expect("download job");
    sqlx::query(
        "INSERT INTO library_items (service, item_type, external_id, title, artist)
         VALUES ('spotify', 'track', 'x1', 'T', 'A')",
    )
    .execute(&pool)
    .await
    .expect("library item");
    sqlx::query(
        "INSERT INTO playlist_canonicals (normalized_name, content_hash, track_count)
         VALUES ('p', ?, 1)",
    )
    .bind("a".repeat(64))
    .execute(&pool)
    .await
    .expect("canonical playlist");

    perform_reset_database(&pool).await.expect("reset");

    for table in RESET_CLEARED_TABLES {
        let rows: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .expect("count");
        assert_eq!(rows, 0, "{table} debe quedar vacía tras el reset");
    }
    let services: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM services")
        .fetch_one(&pool)
        .await
        .expect("services");
    assert!(services > 0, "el catálogo de servicios se conserva");
}
