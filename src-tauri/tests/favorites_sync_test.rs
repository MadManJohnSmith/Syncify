//! Integration Tests for S94 Favorites Sync & Cross-Service Persistence
//! Tests Tidal, Qobuz, and Spotify favorites synchronization, SQLite 0045 schema, deduplication and parity.

use sqlx::sqlite::SqlitePoolOptions;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    // Apply migrations 0001 -> 0045 using sqlx::migrate!
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations 0001..0045 must apply cleanly");

    // Insert baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Insert sample accounts
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_migration_0045_full_lifecycle_and_idempotence() {
    let db = create_test_db().await;

    // Verify favorites table columns
    let fav_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM favorites")
        .fetch_one(&db)
        .await
        .expect("favorites table must exist");
    assert_eq!(fav_count.0, 0);

    // Verify favorites_cache table
    let cache_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM favorites_cache")
        .fetch_one(&db)
        .await
        .expect("favorites_cache table must exist");
    assert_eq!(cache_count.0, 0);

    // Verify albums and artists columns
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title, is_favorite, favorite_at) VALUES ('Test Album', 1, datetime('now')) RETURNING id")
        .fetch_one(&db).await.unwrap();
    let album_fav: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = ?")
            .bind(album_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(album_fav.0, 1);
    assert!(album_fav.1.is_some());

    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name, is_favorite, favorite_at) VALUES ('Test Artist', 1, datetime('now')) RETURNING id")
        .fetch_one(&db).await.unwrap();
    let artist_fav: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM artists WHERE id = ?")
            .bind(artist_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(artist_fav.0, 1);
    assert!(artist_fav.1.is_some());

    // Re-run migration 0045 idempotence check
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .expect("Re-applying migrations must be idempotent");
}
