//! Integration tests and 500-track timing comparison for
//! `batch_update_track_metadata`.

use std::sync::Arc;
use std::time::Instant;

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    batch_update_track_metadata, update_track_metadata, BatchTrackMetadataUpdate,
    UpdateTrackMetadata,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tauri::Manager;

fn empty_metadata() -> UpdateTrackMetadata {
    UpdateTrackMetadata {
        title: None,
        album_name: None,
        artist_name: None,
        track_number: None,
        disc_number: None,
        isrc: None,
        explicit: None,
        genre: None,
        year: None,
        bpm: None,
        musical_key: None,
        mb_track_id: None,
        _mb_release_id: None,
        _upc: None,
        _copyright: None,
        _composer: None,
        label: None,
        subgenre: None,
        cover_art_url: None,
        clear: Vec::new(),
    }
}

fn mock_app_with_pool(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

async fn seed_tracks(pool: &SqlitePool, count: i64) {
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Seed Artist')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'Seed Album')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1, 1, 1)")
        .execute(pool)
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    for i in 1..=count {
        sqlx::query(
            "INSERT INTO tracks (id, title, display_title, album_id, genre, release_year, track_number, disc_number) \
             VALUES (?, ?, ?, 1, 'Rock', 2020, ?, 1)",
        )
        .bind(i)
        .bind(format!("Track {i} (Official Audio)"))
        .bind(format!("Track {i} (Official Audio)"))
        .bind(i as i32)
        .execute(&mut *tx)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
        )
        .bind(i)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn batch_update_commits_valid_tracks_records_decision_log_and_clears_negative_cache() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    seed_tracks(&pool, 4).await;

    // Seed lyrics negative cache rows for all 4 tracks.
    for track_id in 1..=4 {
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures \
                 (track_id, provider_id, reason, detail, expires_at) \
             VALUES (?, 'lrclib_synced', 'not_found', 'stale', datetime('now', '+1 day'))",
        )
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    }

    // Track 3 has a disambiguated display_title (PL-49 check).
    sqlx::query("UPDATE tracks SET display_title = 'Custom Display' WHERE id = 3")
        .execute(&pool)
        .await
        .unwrap();

    // Track 1 has a featured guest artist that PL-01 must preserve when primary changes.
    sqlx::query("INSERT INTO artists (id, name) VALUES (2, 'Guest Artist')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 2, 'featured')")
        .execute(&pool)
        .await
        .unwrap();

    let app = mock_app_with_pool(pool.clone());
    let state = app.state::<AppState>();

    let items = vec![
        BatchTrackMetadataUpdate {
            track_id: 1,
            metadata: UpdateTrackMetadata {
                title: Some("Clean Track 1".to_string()),
                artist_name: Some("New Primary".to_string()),
                album_name: Some("New Album".to_string()),
                year: Some(2024),
                genre: Some("Jazz".to_string()),
                ..empty_metadata()
            },
        },
        // Track 2 is a no-op (empty fields) and must be skipped.
        BatchTrackMetadataUpdate {
            track_id: 2,
            metadata: empty_metadata(),
        },
        // Track 3 updates title (display_title should stay disambiguated) and clears genre.
        BatchTrackMetadataUpdate {
            track_id: 3,
            metadata: UpdateTrackMetadata {
                title: Some("Clean Track 3".to_string()),
                clear: vec!["genre".to_string()],
                ..empty_metadata()
            },
        },
    ];

    let result = batch_update_track_metadata(state, items)
        .await
        .expect("batch update should succeed");

    assert_eq!(result.updated, 2);
    assert_eq!(result.failed, 0);
    assert!(result.errors.is_empty());

    // Track 1: title & display_title updated (PL-49), genre & year updated, album created for New Primary (PL-02).
    let (t1_title, t1_display, t1_genre, t1_year): (String, String, Option<String>, Option<i32>) =
        sqlx::query_as("SELECT title, display_title, genre, release_year FROM tracks WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(t1_title, "Clean Track 1");
    assert_eq!(t1_display, "Clean Track 1");
    assert_eq!(t1_genre.as_deref(), Some("Jazz"));
    assert_eq!(t1_year, Some(2024));

    // PL-01: Track 1 still has its featured artist alongside the new primary artist.
    let t1_artists: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.name, ta.role FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = 1 ORDER BY ta.role",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        t1_artists,
        vec![
            ("Guest Artist".to_string(), "featured".to_string()),
            ("New Primary".to_string(), "primary".to_string()),
        ]
    );

    // Track 3: title updated, disambiguated display_title preserved, genre cleared.
    let (t3_title, t3_display, t3_genre): (String, String, Option<String>) =
        sqlx::query_as("SELECT title, display_title, genre FROM tracks WHERE id = 3")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(t3_title, "Clean Track 3");
    assert_eq!(t3_display, "Custom Display");
    assert_eq!(t3_genre, None);

    // decision_log has entries only for tracks 1 and 3 (not no-op track 2 or untouched track 4).
    let logged_tracks: Vec<i64> = sqlx::query_scalar(
        "SELECT subject_id FROM decision_log WHERE family = 'manual_edit' ORDER BY subject_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(logged_tracks, vec![1, 3]);

    // lyrics_negative_cache cleared only for tracks 1 and 3; tracks 2 (no-op) and 4 (untouched) remain.
    let cached_tracks: Vec<i64> =
        sqlx::query_scalar("SELECT track_id FROM lyrics_resolution_failures ORDER BY track_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(cached_tracks, vec![2, 4]);
}

#[tokio::test]
async fn batch_update_isolates_failing_tracks_with_savepoint_and_commits_valid_ones() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    seed_tracks(&pool, 3).await;

    for track_id in 1..=3 {
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures \
                 (track_id, provider_id, reason, detail, expires_at) \
             VALUES (?, 'lrclib_synced', 'not_found', 'stale', datetime('now', '+1 day'))",
        )
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    }

    let app = mock_app_with_pool(pool.clone());
    let state = app.state::<AppState>();

    let items = vec![
        // Valid track 1
        BatchTrackMetadataUpdate {
            track_id: 1,
            metadata: UpdateTrackMetadata {
                genre: Some("Electronic".to_string()),
                ..empty_metadata()
            },
        },
        // Track 2 has a valid title edit AND a forbidden artist name ("Unknown Artist"):
        // the savepoint must roll back the title edit as well.
        BatchTrackMetadataUpdate {
            track_id: 2,
            metadata: UpdateTrackMetadata {
                title: Some("Should Roll Back".to_string()),
                artist_name: Some("Unknown Artist".to_string()),
                ..empty_metadata()
            },
        },
        // Track 3 has a valid genre edit AND an invalid cover URL:
        // the savepoint must roll back the genre edit as well.
        BatchTrackMetadataUpdate {
            track_id: 3,
            metadata: UpdateTrackMetadata {
                genre: Some("Should Roll Back".to_string()),
                cover_art_url: Some("ftp://invalid.example/cover.jpg".to_string()),
                ..empty_metadata()
            },
        },
    ];

    let result = batch_update_track_metadata(state, items)
        .await
        .expect("batch command should return partial summary, not abort");

    assert_eq!(result.updated, 1);
    assert_eq!(result.failed, 2);
    assert_eq!(result.errors.len(), 2);
    assert_eq!(result.errors[0].track_id, 2);
    assert!(result.errors[0].error.contains("Unknown"));
    assert_eq!(result.errors[1].track_id, 3);
    assert!(result.errors[1].error.contains("http://"));

    // Track 1 persisted.
    let t1_genre: Option<String> = sqlx::query_scalar("SELECT genre FROM tracks WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(t1_genre.as_deref(), Some("Electronic"));

    // Track 2 rolled back completely (title untouched).
    let t2_title: String = sqlx::query_scalar("SELECT title FROM tracks WHERE id = 2")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(t2_title, "Track 2 (Official Audio)");

    // Track 3 rolled back completely (genre untouched).
    let t3_genre: Option<String> = sqlx::query_scalar("SELECT genre FROM tracks WHERE id = 3")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(t3_genre.as_deref(), Some("Rock"));

    // decision_log only contains track 1.
    let logged_tracks: Vec<i64> = sqlx::query_scalar(
        "SELECT subject_id FROM decision_log WHERE family = 'manual_edit' ORDER BY subject_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(logged_tracks, vec![1]);

    // lyrics_negative_cache only cleared track 1; failed tracks 2 & 3 keep their cache rows.
    let cached_tracks: Vec<i64> =
        sqlx::query_scalar("SELECT track_id FROM lyrics_resolution_failures ORDER BY track_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(cached_tracks, vec![2, 3]);
}

#[tokio::test]
async fn batch_update_prevents_sql_injection() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    seed_tracks(&pool, 2).await;

    let app = mock_app_with_pool(pool.clone());
    let state = app.state::<AppState>();

    let items = vec![
        BatchTrackMetadataUpdate {
            track_id: 1,
            metadata: UpdateTrackMetadata {
                title: Some("Title'; DROP TABLE tracks; --".to_string()),
                album_name: Some("Album'; DROP TABLE albums; --".to_string()),
                artist_name: Some("Artist'; DROP TABLE artists; --".to_string()),
                isrc: Some("US123'; DELETE FROM tracks; --".to_string()),
                ..empty_metadata()
            },
        },
        BatchTrackMetadataUpdate {
            track_id: 2,
            metadata: UpdateTrackMetadata {
                clear: vec!["genre; DROP TABLE tracks; --".to_string()],
                ..empty_metadata()
            },
        },
    ];

    let result = batch_update_track_metadata(state, items)
        .await
        .expect("batch update should handle SQLi payloads safely");
    assert_eq!(result.updated, 1);
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].track_id, 2);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);

    let title: String = sqlx::query_scalar("SELECT title FROM tracks WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(title, "Title'; DROP TABLE tracks; --");
}

#[tokio::test]
async fn benchmark_500_tracks_batch_vs_sequential_update_track_metadata() {
    const TRACK_COUNT: i64 = 500;

    // Seed two identical on-disk SQLite WAL databases so fsync/commit overhead
    // reflects real desktop storage rather than pure in-memory commits.
    let tmp = tempfile::tempdir().expect("tempdir");
    let seq_path = tmp.path().join("sequential.db");
    let batch_path = tmp.path().join("batched.db");

    syncify_tauri_lib::db::populate_migrated_file_db(&seq_path)
        .await
        .expect("populate sequential db");
    syncify_tauri_lib::db::populate_migrated_file_db(&batch_path)
        .await
        .expect("populate batch db");

    let seq_url = format!("sqlite:{}?mode=rwc", seq_path.display());
    let batch_url = format!("sqlite:{}?mode=rwc", batch_path.display());

    let seq_pool = syncify_tauri_lib::db::connect_pool(&seq_url)
        .await
        .expect("connect sequential db");
    let batch_pool = syncify_tauri_lib::db::connect_pool(&batch_url)
        .await
        .expect("connect batch db");

    seed_tracks(&seq_pool, TRACK_COUNT).await;
    seed_tracks(&batch_pool, TRACK_COUNT).await;

    let seq_app = mock_app_with_pool(seq_pool.clone());
    let seq_state = seq_app.state::<AppState>();

    let seq_start = Instant::now();
    for id in 1..=TRACK_COUNT {
        let _ = update_track_metadata(
            seq_state.clone(),
            id,
            UpdateTrackMetadata {
                title: Some(format!("Track {id}")),
                genre: Some("Indie".to_string()),
                year: Some(2025),
                ..empty_metadata()
            },
        )
        .await
        .expect("sequential update should succeed");
    }
    let seq_elapsed = seq_start.elapsed();

    let batch_app = mock_app_with_pool(batch_pool.clone());
    let batch_state = batch_app.state::<AppState>();

    let batch_items: Vec<BatchTrackMetadataUpdate> = (1..=TRACK_COUNT)
        .map(|id| BatchTrackMetadataUpdate {
            track_id: id,
            metadata: UpdateTrackMetadata {
                title: Some(format!("Track {id}")),
                genre: Some("Indie".to_string()),
                year: Some(2025),
                ..empty_metadata()
            },
        })
        .collect();

    let batch_start = Instant::now();
    let batch_result = batch_update_track_metadata(batch_state, batch_items)
        .await
        .expect("batch update should succeed");
    let batch_elapsed = batch_start.elapsed();

    assert_eq!(batch_result.updated, TRACK_COUNT as usize);
    assert_eq!(batch_result.failed, 0);

    let seq_ms = seq_elapsed.as_secs_f64() * 1000.0;
    let batch_ms = batch_elapsed.as_secs_f64() * 1000.0;
    let speedup = seq_ms / batch_ms.max(0.001);
    eprintln!(
        "[benchmark_500_tracks] sequential={seq_ms:.2}ms, batch={batch_ms:.2}ms, speedup={speedup:.2}x"
    );

    assert!(
        batch_elapsed < seq_elapsed,
        "expected batch update ({batch_ms:.2}ms) to be faster than 500 sequential updates ({seq_ms:.2}ms)"
    );
}
