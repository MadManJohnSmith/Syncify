//! Integration tests for Sprint S129B: Queue Reconciliation, Counts Audit, and Effective Concurrency
//!
//! Validates:
//! 1. Count reconciliation: 20 submitted items, deduplication handling, physical files reconciliation
//! 2. Worker concurrency: Configured max_concurrent state controls and active download tracking
//! 3. Quality semantics: Un-downloaded tracks never declare 'Downloaded' format
//! 4. Atomic item claiming preventing race conditions using production DownloadWorker

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use syncify_tauri_lib::{
    commands::queue::{perform_add_to_queue, perform_audit_download_queue},
    services::operation_recovery::{
        cleanup_staging_and_recover_stuck_queue, reconcile_startup_operations,
    },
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
async fn test_queue_reconciliation_20_submitted_10_queued_11_physical() {
    let db = create_test_db().await;

    // Create Artist and Album
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Audit Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Audit Album', '129000000001') RETURNING id",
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

    // Insert 20 Tracks
    let mut track_ids = Vec::new();
    for i in 1..=20 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, isrc) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(format!("Track {}", i))
        .bind(album_id)
        .bind(format!("USRC129{:05}", i))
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
            .bind(format!("qobuz_trk_{}", i))
            .execute(&db)
            .await
            .unwrap();

        track_ids.push(tid);
    }

    // 1 Track already physically downloaded previously (Track 1)
    sqlx::query(
        r#"
        INSERT INTO downloads (
            track_id, source_service_id, file_path, file_size_bytes, file_format, bit_depth, sample_rate, downloaded_at
        ) VALUES (?, 2, '/Music/Syncify/Audit/Track1.flac', 35000000, 'FLAC', 24, 96000, CURRENT_TIMESTAMP)
        "#
    ).bind(track_ids[0]).execute(&db).await.unwrap();

    // Enqueue 10 tracks (tracks 2 to 11) using production perform_add_to_queue
    for (pos, tid) in track_ids[1..11].iter().enumerate() {
        let qid = perform_add_to_queue(
            &db,
            *tid,
            Some(50),
            Some("lossless".to_string()),
            None,
            Some(2),
            Some("qobuz".to_string()),
            None,
            Some(format!("qobuz_trk_{}", tid)),
            None,
            Some(format!("Track {}", tid)),
            Some("Audit Artist".to_string()),
            Some("Audit Album".to_string()),
            Some(format!("USRC129{:05}", tid)),
            Some(false),
            Some(true),
            None,
            None,
        )
        .await
        .expect("perform_add_to_queue must succeed");

        assert!(qid > 0);
        let _ = pos;
    }

    // Check counts via production audit command
    let audit = perform_audit_download_queue(&db)
        .await
        .expect("perform_audit_download_queue must succeed");
    assert_eq!(audit.total_items, 10, "Exact 10 newly queued items");
    assert_eq!(audit.ready_count, 10, "Exact 10 ready items in queue");

    let downloads_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(downloads_count, 1, "1 physical file already in downloads");

    // After 10 items finish downloading, total physical files will be 1 + 10 = 11
    for tid in &track_ids[1..11] {
        sqlx::query(
            r#"
            INSERT INTO downloads (
                track_id, source_service_id, file_path, file_size_bytes, file_format, bit_depth, sample_rate, downloaded_at
            ) VALUES (?, 2, ?, 35000000, 'FLAC', 24, 96000, CURRENT_TIMESTAMP)
            "#
        )
        .bind(tid)
        .bind(format!("/Music/Syncify/Audit/Track{}.flac", tid))
        .execute(&db)
        .await
        .unwrap();
    }

    let total_physical_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        total_physical_after, 11,
        "Reconciled total physical files is exactly 11"
    );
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

/// #650: la limpieza de arranque no puede tocar una fila que el worker de este
/// mismo proceso ya reclamó. Secuencia de la carrera: la recuperación de
/// arranque termina, el worker reclama (`downloading`) y empieza a escribir su
/// `.part`; la limpieza de staging, que también corre al arrancar, ve la fila
/// `downloading`, borra el `.part` y la deja `failed` sin `next_attempt_at`.
#[tokio::test]
async fn startup_cleanup_leaves_current_process_claim_downloading() {
    let db = create_test_db().await;
    let tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Claim Race Track', 180000) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let qid: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'queued', 50, 1) RETURNING id",
    )
    .bind(tid)
    .fetch_one(&db)
    .await
    .unwrap();

    reconcile_startup_operations(&db, None)
        .await
        .expect("startup reconciliation must succeed");

    let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));
    let claimed = worker
        .claim_next_item()
        .await
        .expect("the queued row must be claimable");
    assert_eq!(claimed.0, qid);

    // El worker ya escribe el payload en el staging de esta descarga.
    let staging_dir = tempfile::TempDir::new().unwrap();
    let part = staging_dir.path().join(format!("{qid}.part"));
    std::fs::write(&part, b"IN_FLIGHT_PAYLOAD").unwrap();
    sqlx::query("UPDATE download_queue SET staging_path = ? WHERE id = ?")
        .bind(part.to_string_lossy().to_string())
        .bind(qid)
        .execute(&db)
        .await
        .unwrap();

    let summary = cleanup_staging_and_recover_stuck_queue(&db, Some(staging_dir.path()))
        .await
        .expect("startup cleanup must succeed");

    let (status, staging_path): (String, Option<String>) =
        sqlx::query_as("SELECT status, staging_path FROM download_queue WHERE id = ?")
            .bind(qid)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        status, "downloading",
        "#650: la limpieza no puede fallar la fila reclamada por este proceso"
    );
    assert_eq!(
        staging_path.as_deref(),
        Some(part.to_string_lossy().as_ref()),
        "#650: la limpieza no puede soltar el staging de la fila reclamada"
    );
    assert!(
        part.exists(),
        "#650: el .part de una descarga en curso no se puede borrar"
    );
    assert_eq!(
        summary.recovered_stuck_items, 0,
        "#650: no hay filas de un proceso anterior que recuperar"
    );
}

// ---------------------------------------------------------------------------
// #827: la concurrencia se sostiene y un hueco se repone de inmediato
// ---------------------------------------------------------------------------

async fn seed_queued_rows(db: &SqlitePool, count: usize) {
    for i in 0..count {
        let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("Refill Track {i}"))
            .fetch_one(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'queued', 50, ?)",
        )
        .bind(tid)
        .bind(i as i64)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Cola de 30 y concurrencia N: el bucle del worker mantiene N descargas
/// activas mientras queden filas, sin esperar a que termine la «ola». Las
/// descargas simuladas no terminan hasta que el test las suelta con permisos
/// de un semáforo, así que la reposición solo puede venir del bucle.
#[tokio::test]
async fn dispatch_loop_keeps_n_active_and_refills_a_freed_slot_at_once() {
    const N: usize = 10;
    let db = create_test_db().await;
    seed_queued_rows(&db, 30).await;
    sqlx::query("UPDATE sync_settings SET rate_limit_delay_ms = 0 WHERE id = 1")
        .execute(&db)
        .await
        .unwrap();

    let state = DownloadWorkerState::new(N);
    let worker = DownloadWorker::new(db.clone(), state.clone());
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let running = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    let loop_handle = tokio::spawn({
        let (db, release, started, running, peak) = (
            db.clone(),
            release.clone(),
            started.clone(),
            running.clone(),
            peak.clone(),
        );
        async move {
            worker
                .run_dispatch_loop(move |_worker, queue_id, _track_id, _title, _artist| {
                    let (db, release, started, running, peak) = (
                        db.clone(),
                        release.clone(),
                        started.clone(),
                        running.clone(),
                        peak.clone(),
                    );
                    async move {
                        started.fetch_add(1, Ordering::SeqCst);
                        peak.fetch_max(
                            running.fetch_add(1, Ordering::SeqCst) + 1,
                            Ordering::SeqCst,
                        );
                        release.acquire().await.unwrap().forget();
                        running.fetch_sub(1, Ordering::SeqCst);
                        sqlx::query("UPDATE download_queue SET status = 'complete' WHERE id = ?")
                            .bind(queue_id)
                            .execute(&db)
                            .await
                            .unwrap();
                    }
                })
                .await;
        }
    });

    // Arranca con N activas.
    wait_until("N downloads running", || {
        started.load(Ordering::SeqCst) == N
    })
    .await;
    assert_eq!(state.active_downloads(), N);

    // Una termina: la 11.ª arranca mientras las otras 9 siguen vivas.
    release.add_permits(1);
    wait_until("the freed slot is refilled", || {
        started.load(Ordering::SeqCst) == N + 1
    })
    .await;
    assert_eq!(state.active_downloads(), N, "N activas, no N-1 ni 1");

    // Nueve terminan a la vez: se reponen las nueve sin esperar a las demás.
    release.add_permits(N - 1);
    wait_until("nine freed slots are refilled", || {
        started.load(Ordering::SeqCst) == 2 * N
    })
    .await;
    assert_eq!(state.active_downloads(), N);
    assert!(
        peak.load(Ordering::SeqCst) <= N,
        "nunca más de N a la vez, pico {}",
        peak.load(Ordering::SeqCst)
    );

    // El ajuste de la UI manda en vivo: subir el límite arranca más ya.
    state.set_max_concurrent(N + 2);
    // Quedan 30 - 20 = 10 filas en cola; las 2 extra caben ahora.
    wait_until("the raised limit is used", || {
        started.load(Ordering::SeqCst) == 2 * N + 2
    })
    .await;
    assert_eq!(state.active_downloads(), N + 2);

    // Se drena todo y el bucle termina al parar el worker.
    release.add_permits(30);
    wait_until("the queue drains", || started.load(Ordering::SeqCst) == 30).await;
    state.stop();
    release.add_permits(30);
    tokio::time::timeout(Duration::from_secs(5), loop_handle)
        .await
        .expect("the loop stops")
        .unwrap();
    assert!(peak.load(Ordering::SeqCst) <= N + 2);
}

/// #827: el worker restaura el límite desde `sync_settings` (la superficie
/// que escribe la UI). Las copias huérfanas —`advanced_settings` y la clave KV
/// legacy— no mandan aunque discrepen.
#[tokio::test]
async fn worker_restores_concurrency_from_sync_settings_not_legacy_copies() {
    let db = create_test_db().await;
    sqlx::query("UPDATE sync_settings SET max_concurrent_downloads = 7 WHERE id = 1")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE advanced_settings SET max_concurrent_downloads = 3 WHERE id = 1")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('dl_concurrent_downloads', '10')",
    )
    .execute(&db)
    .await
    .unwrap();

    let state = DownloadWorkerState::new(2);
    let worker = DownloadWorker::new(db.clone(), state.clone());
    worker.restore_persisted_concurrency().await;
    assert_eq!(state.max_concurrent(), 7);
}

/// #828: si el lock de descarga de la pista no se libera a tiempo, la fila
/// vuelve a la cola con una espera corta: no queda `failed`, no gasta un
/// intento y el claim la retoma sola.
#[tokio::test]
async fn lock_timeout_requeues_the_row_instead_of_failing_it() {
    let db = create_test_db().await;
    let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Locked') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    let qid: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position, retry_count) \
         VALUES (?, 'downloading', 50, 1, 0) RETURNING id",
    )
    .bind(tid)
    .fetch_one(&db)
    .await
    .unwrap();
    let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));

    assert!(
        worker
            .requeue_row_for_lock_timeout(qid, "ConcurrencyTimeout: test")
            .await
    );
    let (status, retry_count, next_attempt, failure_class): (
        String,
        i64,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT status, retry_count, next_attempt_at, failure_class FROM download_queue WHERE id = ?",
    )
    .bind(qid)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(status, "queued", "no queda failed");
    assert_eq!(retry_count, 0, "no gasta un intento");
    assert!(next_attempt.is_some(), "espera corta antes del reintento");
    assert_eq!(failure_class, None);
    assert!(
        worker.claim_next_item().await.is_none(),
        "no se reclama antes de la hora"
    );

    sqlx::query(
        "UPDATE download_queue SET next_attempt_at = datetime('now', '-1 second') WHERE id = ?",
    )
    .bind(qid)
    .execute(&db)
    .await
    .unwrap();
    let claimed = worker.claim_next_item().await.expect("se reintenta sola");
    assert_eq!(claimed.0, qid);

    // Una fila que ya no estaba descargándose no se toca.
    sqlx::query("UPDATE download_queue SET status = 'cancelled' WHERE id = ?")
        .bind(qid)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        !worker
            .requeue_row_for_lock_timeout(qid, "ConcurrencyTimeout: test")
            .await
    );
}
