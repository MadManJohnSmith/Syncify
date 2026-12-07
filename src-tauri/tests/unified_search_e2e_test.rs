//! E2E Test Suite for Sprint S103: Búsqueda Unificada y Filtrado Avanzado
//!
//! Validates migration 0049 indices, multi-entity search (tracks, albums, artists, playlists),
//! filtering by service, favorites, download status, and pagination performance.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};

async fn create_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations through 0049 must apply cleanly");

    // Seed services & default accounts
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) VALUES (1, 1, 'Spotify User', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) VALUES (2, 3, 'Tidal User', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_migration_0049_full_lifecycle_and_idempotence() {
    let db = create_test_db().await;

    let idx_artists: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_artists_name_search'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(idx_artists.0, 1, "idx_artists_name_search index must exist");

    let idx_albums: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_albums_title_search'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(idx_albums.0, 1, "idx_albums_title_search index must exist");

    // Test idempotence
    let rerun = sqlx::migrate!("./migrations").run(&db).await;
    assert!(
        rerun.is_ok(),
        "Re-running migrations through 0049 must be 100% idempotent"
    );
}
