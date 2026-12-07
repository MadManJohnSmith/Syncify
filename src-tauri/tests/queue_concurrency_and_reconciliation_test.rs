//! Integration tests for Sprint S129B: Effective Concurrency and Atomic Claiming
//!
//! Validates:
//! 1. Worker concurrency: Configured max_concurrent state controls and active download tracking
//! 2. Atomic item claiming preventing race conditions using production DownloadWorker

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_tauri_lib::{
    commands::queue::{perform_add_to_queue, perform_audit_download_queue},
    worker::{DownloadWorker, DownloadWorkerState},
};

async fn create_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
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

    // Baseline accounts
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_worker_concurrency_execution_and_atomic_claim() {
    let db = create_test_db().await;

    // Create Artist and Album
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Concurrency Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Concurrency Album', '129000000002') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

    // Insert 6 Tracks and enqueue using production perform_add_to_queue
    for i in 1..=6 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, isrc) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(format!("Concurrent Track {}", i))
        .bind(album_id)
        .bind(format!("USRC129C{:04}", i))
        .fetch_one(&db)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(tid)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

        sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, available, format, bit_depth) VALUES (?, 2, ?, 1, 'FLAC', 24)")
            .bind(tid)
            .bind(format!("qobuz_c_{}", i))
            .execute(&db)
            .await
            .unwrap();

        let qid = perform_add_to_queue(
            &db,
            tid,
            Some(50),
            Some("lossless".to_string()),
            None,
            Some(2),
            Some("qobuz".to_string()),
            None,
            Some(format!("qobuz_c_{}", i)),
            None,
            Some(format!("Concurrent Track {}", i)),
            Some("Concurrency Artist".to_string()),
            Some("Concurrency Album".to_string()),
            Some(format!("USRC129C{:04}", i)),
            Some(false),
            Some(true),
            None,
            None,
        )
        .await
        .unwrap();

        assert!(qid > 0);
    }

    // 1. Verify production DownloadWorkerState concurrency controls
    let worker_state = DownloadWorkerState::new(3);
    assert_eq!(worker_state.max_concurrent(), 3);
    assert_eq!(worker_state.active_downloads(), 0);

    worker_state.set_max_concurrent(5);
    assert_eq!(worker_state.max_concurrent(), 5);
    worker_state.set_max_concurrent(3);

    // 2. Test production DownloadWorker atomic claiming across concurrent tasks
    let worker = Arc::new(DownloadWorker::new(db.clone(), worker_state.clone()));

    let mut handles = Vec::new();
    for _ in 0..3 {
        let w = worker.clone();
        handles.push(tokio::spawn(async move {
            loop {
                if let Some(item) = w.claim_next_item().await {
                    return item;
                }
                tokio::task::yield_now().await;
            }
        }));
    }

    let mut claimed_queue_ids = Vec::new();
    for h in handles {
        let (qid, _tid, title, _artist) = h.await.unwrap();
        assert!(title.starts_with("Concurrent Track"));
        claimed_queue_ids.push(qid);
    }

    // Assert all claimed queue IDs are mutually exclusive (atomic claiming contract)
    claimed_queue_ids.sort();
    let original_len = claimed_queue_ids.len();
    claimed_queue_ids.dedup();
    assert_eq!(
        claimed_queue_ids.len(),
        original_len,
        "All claimed queue IDs must be unique (no double claiming)"
    );

    // 3. Verify queue audit state: exactly 3 downloading, 3 remaining queued
    let audit = perform_audit_download_queue(&db)
        .await
        .expect("audit must succeed");
    assert_eq!(audit.total_items, 6);
    assert_eq!(
        audit.downloading_count, 3,
        "Exactly 3 items atomically claimed into downloading state"
    );
    assert_eq!(
        audit.ready_count, 3,
        "Exactly 3 items remain in queued/ready state"
    );

    // 4. Verify ActiveDownloadGuard / increment_active tracking
    worker_state.increment_active();
    worker_state.increment_active();
    assert_eq!(worker_state.active_downloads(), 2);
    worker_state.decrement_active();
    assert_eq!(worker_state.active_downloads(), 1);
    worker_state.decrement_active();
    assert_eq!(worker_state.active_downloads(), 0);
}
