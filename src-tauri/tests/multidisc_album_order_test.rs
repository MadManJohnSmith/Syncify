//! Synthetic Integration Test Suite for TASK-135:
//! Canonical Multi-Disc and Track Ordering in get_album
//!
//! Validates:
//! 1. Multi-disc albums have all Disc 1 tracks strictly before Disc 2 tracks.
//! 2. Tracks with track_number NULL are ordered at the end of their respective disc, sorted by title.
//! 3. Tracks with disc_number NULL are treated as Disc 1 via COALESCE(disc_number, 1).
//! 4. Interleaved database insertion order does not corrupt the canonical output order.
//! 5. Both `fetch_album` and Tauri command `get_album` return the exact expected order.

use sqlx::SqlitePool;
use std::sync::Arc;
use syncify_tauri_lib::commands::get_album;
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tauri::Manager;

async fn setup_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

fn create_test_app_state(pool: SqlitePool) -> AppState {
    AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    }
}

#[tokio::test]
async fn test_multidisc_album_canonical_order_e2e() {
    let pool = setup_test_db().await;

    // Create artist and album
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Symphony Orchestra') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title, release_date) VALUES ('Double Concertos', '2023-05-12') RETURNING id")
        .fetch_one(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();

    // Insert tracks in intentionally randomized / interleaved order
    // Disc 2 tracks, Disc 1 tracks, and NULL track_numbers
    let tracks_to_insert = vec![
        // (title, disc_number, track_number)
        ("Disc 2 - Track 2 - Allegro", Some(2), Some(2)),
        ("Disc 1 - Track 2 - Adagio", Some(1), Some(2)),
        ("Disc 2 - Track 1 - Moderato", Some(2), Some(1)),
        ("Disc 1 - Track 1 - Prelude", Some(1), Some(1)),
        ("Disc 1 - Bonus Z", Some(1), None),
        ("Disc 1 - Bonus A", Some(1), None),
        ("Disc 2 - Bonus B", Some(2), None),
        ("Disc 2 - Bonus A", Some(2), None),
        ("Disc NULL (treated as Disc 1) - Track 3", None, Some(3)),
        ("Disc NULL (treated as Disc 1) - Bonus Middle", None, None),
    ];

    for (title, disc_num, track_num) in tracks_to_insert {
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, disc_number, track_number, duration_ms) VALUES (?, ?, ?, ?, 180000) RETURNING id"
        )
        .bind(title)
        .bind(album_id)
        .bind(disc_num)
        .bind(track_num)
        .fetch_one(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();
    }

    let app = tauri::test::mock_app();
    let state = create_test_app_state(pool.clone());
    app.manage(state);
    let app_state = app.state::<AppState>();

    // Test Tauri command get_album
    let album_detail = get_album(app_state, album_id)
        .await
        .expect("get_album should succeed");

    assert_eq!(album_detail.title, "Double Concertos");
    assert_eq!(album_detail.track_count, 10);
    assert_eq!(album_detail.tracks.len(), 10);

    let titles: Vec<&str> = album_detail
        .tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();

    // Canonical expected order:
    // Disc 1 (or COALESCE(NULL, 1) = 1):
    // - Track 1: Prelude
    // - Track 2: Adagio
    // - Track 3: Disc NULL - Track 3
    // - Track NULL (999), sorted by title ASC:
    //     - "Disc 1 - Bonus A"
    //     - "Disc 1 - Bonus Z"
    //     - "Disc NULL (treated as Disc 1) - Bonus Middle"
    // Disc 2:
    // - Track 1: Moderato
    // - Track 2: Allegro
    // - Track NULL (999), sorted by title ASC:
    //     - "Disc 2 - Bonus A"
    //     - "Disc 2 - Bonus B"
    let expected_titles = vec![
        "Disc 1 - Track 1 - Prelude",
        "Disc 1 - Track 2 - Adagio",
        "Disc NULL (treated as Disc 1) - Track 3",
        "Disc 1 - Bonus A",
        "Disc 1 - Bonus Z",
        "Disc NULL (treated as Disc 1) - Bonus Middle",
        "Disc 2 - Track 1 - Moderato",
        "Disc 2 - Track 2 - Allegro",
        "Disc 2 - Bonus A",
        "Disc 2 - Bonus B",
    ];

    assert_eq!(
        titles, expected_titles,
        "Pistas must follow canonical disc and track order"
    );

    // Also assert disc_number field populated correctly
    assert_eq!(album_detail.tracks[0].disc_number, Some(1));
    assert_eq!(album_detail.tracks[0].track_number, Some(1));
    assert_eq!(album_detail.tracks[6].disc_number, Some(2));
    assert_eq!(album_detail.tracks[6].track_number, Some(1));
}

/// L-49: `get_album` expone el flag `explicit` de cada pista.
#[tokio::test]
async fn test_get_album_exposes_explicit_flag() {
    let pool = setup_test_db().await;
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, release_date) VALUES ('Explicit LP', '2024-01-01') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tracks (title, album_id, disc_number, track_number, explicit) VALUES \
           ('Explicit Cut', ?, 1, 1, 1), \
           ('Clean Cut', ?, 1, 2, 0)",
    )
    .bind(album_id)
    .bind(album_id)
    .execute(&pool)
    .await
    .unwrap();

    let detail = syncify_tauri_lib::commands::library::fetch_album(&pool, album_id)
        .await
        .expect("fetch_album should succeed");
    assert!(detail.tracks[0].explicit);
    assert!(!detail.tracks[1].explicit);
}
