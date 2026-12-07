//! Integration test for TASK-82: `push_favorite_to_service` (via `perform_push_favorite_sync`)
//! updates canonical `tracks.is_favorite`, `library_entries.is_liked` and the unified `favorites`
//! table atomically.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::perform_push_favorite_sync;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    // Baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Accounts
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_push_favorite_canonical_flags_and_library_entries() {
    let db = create_test_db().await;

    let account_id = 3i64; // Tidal account
    let service_id = 3i64;
    let service_track_id = "80654035";

    // 1. Create a track initially not favorited
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Starman', 'GBAYE7200021', 0, NULL) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(service_track_id)
    .execute(&db)
    .await
    .unwrap();

    // 2. Perform atomic push favorite sync (add favorite)
    perform_push_favorite_sync(
        &db,
        account_id,
        service_id,
        "tidal",
        "track",
        service_track_id,
        true,
    )
    .await
    .expect("Push favorite sync add must succeed");

    // Check favorites table
    let fav_count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM favorites WHERE account_id = ? AND item_type = 'track' AND service_item_id = ?"
    )
    .bind(account_id).bind(service_track_id).fetch_one(&db).await.unwrap();
    assert_eq!(
        fav_count.0, 1,
        "Favorites row created in unified favorites table"
    );

    // Check canonical track flag
    let track_fav: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(track_fav.0, 1, "Canonical track is_favorite must be 1");
    assert!(track_fav.1.is_some(), "favorite_at timestamp must be set");

    // Check library_entries
    let entry: (i32,) = sqlx::query_as(
        "SELECT is_liked FROM library_entries WHERE account_id = ? AND track_id = ?",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(entry.0, 1, "library_entries.is_liked must be 1");

    // 3. Perform atomic push favorite sync (remove favorite)
    perform_push_favorite_sync(
        &db,
        account_id,
        service_id,
        "tidal",
        "track",
        service_track_id,
        false,
    )
    .await
    .expect("Push favorite sync remove must succeed");

    // Check favorites table deleted
    let fav_count_after: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM favorites WHERE account_id = ? AND item_type = 'track' AND service_item_id = ?"
    )
    .bind(account_id).bind(service_track_id).fetch_one(&db).await.unwrap();
    assert_eq!(fav_count_after.0, 0, "Favorites row removed");

    // Check library_entries is_liked = 0
    let entry_after: (i32,) = sqlx::query_as(
        "SELECT is_liked FROM library_entries WHERE account_id = ? AND track_id = ?",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(entry_after.0, 0, "library_entries.is_liked must be 0");

    // Check canonical track is_favorite = 0
    let track_fav_after: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        track_fav_after.0, 0,
        "Canonical track is_favorite must be reset to 0"
    );
    assert!(
        track_fav_after.1.is_none(),
        "favorite_at must be cleared to NULL"
    );
}
