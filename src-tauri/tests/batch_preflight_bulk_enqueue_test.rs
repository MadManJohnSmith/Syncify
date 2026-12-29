//! Integration, parity, regression, and benchmark tests for batch preflight
//! evaluation (`evaluate_tracks_preflight_batch`, `perform_preflight_download_batch`,
//! `perform_reconcile_queue`) and transactional bulk enqueue (`perform_enqueue_tracks`,
//! `perform_add_to_queue_batch`).

use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::ConnectOptions;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use syncify_tauri_lib::commands::{
    evaluate_track_preflight, evaluate_tracks_preflight_batch, perform_add_to_queue,
    perform_add_to_queue_batch, perform_enqueue_tracks, perform_preflight_download_batch,
    perform_reconcile_queue, BulkQueueEnqueueItem, DownloadPreflightStatus,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Default, Debug, Clone)]
struct QueryStats {
    total: usize,
    service_preferences: usize,
    max_position_select: usize,
    insert_download_queue: usize,
    downloads_select: usize,
}

struct SqlxLogCounter {
    stats: Mutex<QueryStats>,
}

static SQLX_COUNTER: OnceLock<&'static SqlxLogCounter> = OnceLock::new();

fn sqlx_counter() -> &'static SqlxLogCounter {
    SQLX_COUNTER.get_or_init(|| {
        let counter: &'static SqlxLogCounter = Box::leak(Box::new(SqlxLogCounter {
            stats: Mutex::new(QueryStats::default()),
        }));
        let _ = tracing::log::set_logger(counter);
        tracing::log::set_max_level(tracing::log::LevelFilter::Trace);
        counter
    })
}

impl SqlxLogCounter {
    fn snapshot(&self) -> QueryStats {
        self.stats.lock().unwrap().clone()
    }

    fn reset(&self) {
        *self.stats.lock().unwrap() = QueryStats::default();
    }
}

impl tracing::log::Log for SqlxLogCounter {
    fn enabled(&self, metadata: &tracing::log::Metadata<'_>) -> bool {
        metadata.target() == "sqlx::query" && metadata.level() == tracing::log::Level::Trace
    }

    fn log(&self, record: &tracing::log::Record<'_>) {
        if record.target() != "sqlx::query" || record.level() != tracing::log::Level::Trace {
            return;
        }
        let msg = format!("{}", record.args());
        let upper = msg.to_ascii_uppercase();
        let mut stats = self.stats.lock().unwrap();
        stats.total += 1;
        if upper.contains("SERVICE_PREFERENCES") {
            stats.service_preferences += 1;
        }
        if upper.contains("MAX(POSITION)") {
            stats.max_position_select += 1;
        }
        if upper.contains("INSERT INTO DOWNLOAD_QUEUE") {
            stats.insert_download_queue += 1;
        }
        if upper.contains("FROM DOWNLOADS") {
            stats.downloads_select += 1;
        }
    }

    fn flush(&self) {}
}

async fn seed_baseline_services_and_accounts(pool: &SqlitePool) {
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(pool).await.unwrap();

    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'u@sp.test', 1)")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'u@qb.test', 1)")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'u@td.test', 1)")
        .execute(pool).await.unwrap();

    sqlx::query(
        "INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('qobuz', 1)",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('tidal', 2)",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    seed_baseline_services_and_accounts(&pool).await;
    pool
}

#[tokio::test]
async fn batch_preflight_matches_legacy_per_track_across_all_statuses() {
    let db = create_test_db().await;
    let temp_dir = tempfile::tempdir().unwrap();

    // Artist & album for metadata parity checks
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Parity Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Parity Album') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    // 1. ReadyExactSource (dual provider -> Qobuz wins via service_preferences)
    let t_exact: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc, duration_ms) VALUES ('Exact Track', ?, 'USPAR0000001', 210000) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t_exact)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'td_exact', 'FLAC', 16, 44100, 100, 1)")
        .bind(t_exact).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qb_exact', 'FLAC', 24, 96000, 150, 1)")
        .bind(t_exact).execute(&db).await.unwrap();

    // 2. ReadyFallbackExactIdentity via ISRC (stale Qobuz source + valid Tidal source when Qobuz requested)
    let t_isrc_fallback: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('ISRC Fallback Track', 'USPAR0000002') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available, availability_status) VALUES (?, 2, 'qb_stale_2', 'FLAC', 24, 96000, 150, 1, 'stale_404')")
        .bind(t_isrc_fallback).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'td_isrc_2', 'FLAC', 16, 44100, 100, 1)")
        .bind(t_isrc_fallback).execute(&db).await.unwrap();

    // 3. ReadyFallbackExactIdentity via MusicBrainz Recording ID
    let t_mb_src: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, musicbrainz_id) VALUES ('MB Provider Copy', 'mbid-parity-003') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qb_mb_3', 'FLAC', 24, 96000, 150, 1)")
        .bind(t_mb_src).execute(&db).await.unwrap();
    let t_mb_fallback: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, musicbrainz_id) VALUES ('MB Spotify Copy', 'mbid-parity-003') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    // 4. AlreadyDownloaded (file on disk matches lossless)
    let t_downloaded: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Downloaded Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qb_dl_4', 'FLAC', 24, 96000, 150, 1)")
        .bind(t_downloaded).execute(&db).await.unwrap();
    let dl_path = temp_dir.path().join("downloaded.flac");
    std::fs::write(&dl_path, b"flac-data").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (?, ?, 'FLAC', 24, 96000)")
        .bind(t_downloaded)
        .bind(dl_path.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

    // 5. Upgrade allowed over lossy file on disk -> ReadyExactSource
    let t_upgrade: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Upgradeable Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qb_upg_5', 'FLAC', 24, 96000, 150, 1)")
        .bind(t_upgrade).execute(&db).await.unwrap();
    let mp3_path = temp_dir.path().join("old.mp3");
    std::fs::write(&mp3_path, b"mp3-data").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'MP3')")
        .bind(t_upgrade)
        .bind(mp3_path.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

    // 6. AlreadyQueued
    let t_queued: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('Already Queued Track') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO download_queue (track_id, status, service_id, service_name, service_track_id, quality_preference, position) VALUES (?, 'queued', 2, 'qobuz', 'qb_q_6', 'lossless', 1)")
        .bind(t_queued)
        .execute(&db)
        .await
        .unwrap();

    // 7. RejectedQuality (AAC with strict lossless)
    let t_rejected: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Rejected AAC Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'td_aac_7', 'AAC', 16, 44100, 40, 1)")
        .bind(t_rejected).execute(&db).await.unwrap();

    // 8. AmbiguousSource (loose title match ignoring case & surrounding whitespace)
    let t_loose_src: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('loose match song') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'td_loose_8', 'FLAC', 16, 44100, 100, 1)")
        .bind(t_loose_src).execute(&db).await.unwrap();
    let t_ambiguous: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('  Loose Match Song  ') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    // 9. StaleSource (failed queue row with 404)
    let t_stale: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Stale Failed Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO download_queue (track_id, status, error_message) VALUES (?, 'failed', '404 NotFound from provider')")
        .bind(t_stale).execute(&db).await.unwrap();

    // 10. NetworkRetryable (failed queue row with 429 timeout)
    let t_network: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('Network Retry Track') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO download_queue (track_id, status, error_message) VALUES (?, 'failed', '429 rate limit timeout')")
        .bind(t_network).execute(&db).await.unwrap();

    // 11. NoDownloadProvider (Spotify-only) + 12. Missing track ID
    let t_spotify_only: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Spotify Only Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let t_missing = 999_999_i64;

    // Non-sorted order with a duplicate entry to verify order + multiplicity preservation.
    let input_ids = vec![
        t_network,
        t_exact,
        t_missing,
        t_ambiguous,
        t_isrc_fallback,
        t_downloaded,
        t_exact,
        t_upgrade,
        t_queued,
        t_rejected,
        t_mb_fallback,
        t_stale,
        t_spotify_only,
    ];

    let batch_results =
        evaluate_tracks_preflight_batch(&db, &input_ids, None, Some("lossless"), true, true)
            .await
            .expect("batch preflight must succeed");

    assert_eq!(batch_results.len(), input_ids.len());

    for (idx, &tid) in input_ids.iter().enumerate() {
        let legacy = evaluate_track_preflight(&db, tid, None, Some("lossless"), true, true)
            .await
            .expect("legacy preflight must succeed");
        let batch = &batch_results[idx];
        assert_eq!(batch.track_id, legacy.track_id, "idx {idx}");
        assert_eq!(batch.title, legacy.title, "track {tid}");
        assert_eq!(batch.artist, legacy.artist, "track {tid}");
        assert_eq!(batch.album, legacy.album, "track {tid}");
        assert_eq!(batch.status, legacy.status, "track {tid}");
        assert_eq!(batch.is_eligible, legacy.is_eligible, "track {tid}");
        assert_eq!(
            batch.resolved_service_id, legacy.resolved_service_id,
            "track {tid}"
        );
        assert_eq!(
            batch.resolved_service_name, legacy.resolved_service_name,
            "track {tid}"
        );
        assert_eq!(
            batch.resolved_service_track_id, legacy.resolved_service_track_id,
            "track {tid}"
        );
        assert_eq!(
            batch.resolved_quality, legacy.resolved_quality,
            "track {tid}"
        );
        assert_eq!(batch.reason, legacy.reason, "track {tid}");
        assert_eq!(batch.match_method, legacy.match_method, "track {tid}");
    }

    // Also verify exact ISRC fallback parity when requesting Qobuz specifically
    // (stale Qobuz source falls back via exact ISRC to Tidal).
    let isrc_batch = evaluate_tracks_preflight_batch(
        &db,
        &[t_isrc_fallback],
        Some("qobuz"),
        Some("lossless"),
        false,
        true,
    )
    .await
    .unwrap();
    let isrc_legacy = evaluate_track_preflight(
        &db,
        t_isrc_fallback,
        Some("qobuz"),
        Some("lossless"),
        false,
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        isrc_batch[0].status,
        DownloadPreflightStatus::ReadyFallbackExactIdentity
    );
    assert_eq!(isrc_batch[0].status, isrc_legacy.status);
    assert_eq!(isrc_batch[0].match_method, isrc_legacy.match_method);
    assert_eq!(
        isrc_batch[0].resolved_service_name,
        isrc_legacy.resolved_service_name
    );
    assert_eq!(
        isrc_batch[0].resolved_service_track_id,
        isrc_legacy.resolved_service_track_id
    );

    // Verify perform_preflight_download_batch summary matches.
    let batch_resp = perform_preflight_download_batch(
        &db,
        input_ids.clone(),
        None,
        Some("lossless".to_string()),
        Some(true),
        Some(true),
    )
    .await
    .expect("perform_preflight_download_batch must succeed");
    assert_eq!(batch_resp.summary.requested_total, input_ids.len() as i64);
    assert_eq!(batch_resp.summary.ready_exact, 4); // t_exact (x2) + t_upgrade + t_isrc_fallback (direct tidal when service=None)
    assert_eq!(batch_resp.summary.ready_fallback, 1); // t_mb_fallback
    assert_eq!(batch_resp.summary.eligible_total, 5);
    assert_eq!(batch_resp.summary.already_downloaded, 1);
    assert_eq!(batch_resp.summary.already_queued, 1);
    assert_eq!(batch_resp.summary.rejected_quality, 1);
    assert_eq!(batch_resp.summary.ambiguous_source, 1);
    assert_eq!(batch_resp.summary.stale_source, 1);
    assert_eq!(batch_resp.summary.network_retryable, 1);
    assert_eq!(batch_resp.summary.no_download_provider, 2); // t_spotify_only + t_missing
}

#[tokio::test]
async fn loose_title_fallback_explain_query_plan_uses_expression_index() {
    let db = create_test_db().await;

    // Seed enough rows so SQLite's query planner exercises index selection realistically.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for i in 0..1_000 {
        sqlx::query("INSERT INTO tracks (title) VALUES (?)")
            .bind(format!("Catalog Track Title {:05}", i))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();

    // 1. Single-track loose-title fallback query
    let single_plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        r#"
        EXPLAIN QUERY PLAN
        SELECT ts.service_id, s.name as service_name, ts.service_track_id
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
        JOIN tracks t2 ON t2.id = ts.track_id
        WHERE LOWER(TRIM(t2.title)) = LOWER(TRIM(?))
          AND ts.available = 1
          AND ts.service_track_id IS NOT NULL
          AND TRIM(ts.service_track_id) != ''
        "#,
    )
    .bind("  catalog track title 00500  ")
    .fetch_all(&db)
    .await
    .unwrap();

    let single_plan_text = single_plan
        .iter()
        .map(|(_, _, _, detail)| detail.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        single_plan_text.contains("idx_tracks_lower_trim_title"),
        "Single-track loose-title query must use idx_tracks_lower_trim_title, got: {single_plan_text}"
    );
    assert!(
        !single_plan_text.contains("SCAN tracks") && !single_plan_text.contains("SCAN t2"),
        "Single-track loose-title query must not full-scan tracks, got: {single_plan_text}"
    );

    // 2. Batch loose-title fallback query (`IN (...)`)
    let batch_plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        r#"
        EXPLAIN QUERY PLAN
        SELECT DISTINCT LOWER(TRIM(t2.title)) as norm_title, s.name as service_name
        FROM tracks t2
        JOIN track_sources ts ON ts.track_id = t2.id
        JOIN services s ON s.id = ts.service_id AND s.supports_download = 1
        WHERE LOWER(TRIM(t2.title)) IN (?, ?, ?)
          AND ts.available = 1
          AND ts.service_track_id IS NOT NULL
          AND TRIM(ts.service_track_id) != ''
        "#,
    )
    .bind("catalog track title 00100")
    .bind("catalog track title 00200")
    .bind("catalog track title 00300")
    .fetch_all(&db)
    .await
    .unwrap();

    let batch_plan_text = batch_plan
        .iter()
        .map(|(_, _, _, detail)| detail.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        batch_plan_text.contains("idx_tracks_lower_trim_title"),
        "Batch loose-title query must use idx_tracks_lower_trim_title, got: {batch_plan_text}"
    );
    assert!(
        !batch_plan_text.contains("SCAN tracks") && !batch_plan_text.contains("SCAN t2"),
        "Batch loose-title query must not full-scan tracks, got: {batch_plan_text}"
    );
}

#[tokio::test]
async fn perform_enqueue_tracks_uses_single_transaction_and_deduplicates_in_batch() {
    let db = create_test_db().await;

    let mut tids = Vec::new();
    for i in 1..=3 {
        let tid: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                .bind(format!("Batch Track {}", i))
                .bind(format!("USBAT000000{}", i))
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
             VALUES (?, 2, ?, 'FLAC', 24, 96000, 150, 1)",
        )
        .bind(tid)
        .bind(format!("qb_bat_{}", i))
        .execute(&db)
        .await
        .unwrap();
        tids.push(tid);
    }

    // Pass duplicate tids[0] inside the same perform_enqueue_tracks batch.
    let selection = vec![tids[0], tids[1], tids[0], tids[2]];
    let resp = perform_enqueue_tracks(
        &db,
        selection,
        Some(50),
        Some("lossless".to_string()),
        None,
        Some(false),
        Some(true),
        Some(false),
        Some(true),
    )
    .await
    .expect("perform_enqueue_tracks must succeed");

    assert_eq!(resp.selected, 4);
    assert_eq!(resp.eligible, 3);
    assert_eq!(resp.enqueued, 3);
    assert_eq!(resp.deduplicated, 1);
    assert_eq!(resp.skipped, 0);
    assert_eq!(
        resp.tracks[2].status,
        DownloadPreflightStatus::AlreadyQueued
    );

    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT track_id, position FROM download_queue WHERE status = 'queued' ORDER BY position ASC",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(rows, vec![(tids[0], 1), (tids[1], 2), (tids[2], 3)]);

    // Also verify perform_add_to_queue_batch in-memory ISRC deduplication.
    let t4: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('ISRC Dup A') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let t5: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('ISRC Dup B') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let outcomes = perform_add_to_queue_batch(
        &db,
        &[
            BulkQueueEnqueueItem {
                track_id: t4,
                priority: Some(50),
                quality_preference: Some("lossless".to_string()),
                service_id: 2,
                service_name: "qobuz".to_string(),
                service_track_id: "qb_4".to_string(),
                service_album_id: None,
                target_title: Some("ISRC Dup A".to_string()),
                target_artist: None,
                target_album: None,
                target_isrc: Some("US-DUP-12-34567".to_string()),
                smart_studio_origin: Some(false),
                allow_fallback: Some(true),
                job_id: None,
            },
            BulkQueueEnqueueItem {
                track_id: t5,
                priority: Some(50),
                quality_preference: Some("lossless".to_string()),
                service_id: 2,
                service_name: "qobuz".to_string(),
                service_track_id: "qb_5".to_string(),
                service_album_id: None,
                target_title: Some("ISRC Dup B".to_string()),
                target_artist: None,
                target_album: None,
                target_isrc: Some("usdup1234567".to_string()),
                smart_studio_origin: Some(false),
                allow_fallback: Some(true),
                job_id: None,
            },
        ],
    )
    .await
    .expect("perform_add_to_queue_batch must succeed");

    assert_eq!(outcomes.len(), 2);
    let first = outcomes[0].as_ref().unwrap();
    let second = outcomes[1].as_ref().unwrap();
    // Two editions may share an ISRC: only the concrete track deduplicates.
    assert!(!first.already_queued);
    assert!(!second.already_queued);
    assert_ne!(first.queue_id, second.queue_id);
}

#[tokio::test]
async fn overlapping_batches_reuse_the_active_row_and_keep_the_catalog_isrc() {
    let db = create_test_db().await;
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('Sin artista', 'USABC1234567') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let item = BulkQueueEnqueueItem {
        track_id,
        priority: None,
        quality_preference: None,
        service_id: 2,
        service_name: "qobuz".to_string(),
        service_track_id: "qb_overlap".to_string(),
        service_album_id: None,
        target_title: Some("Sin artista".to_string()),
        target_artist: None,
        target_album: None,
        target_isrc: None,
        smart_studio_origin: None,
        allow_fallback: None,
        job_id: None,
    };

    // Both requests passed their preflight before either one inserted.
    let first = perform_add_to_queue_batch(&db, std::slice::from_ref(&item)).await;
    let second = perform_add_to_queue_batch(&db, &[item]).await;
    let first = first.unwrap()[0].clone().unwrap();
    let second = second.unwrap()[0].clone().unwrap();

    assert!(!first.already_queued);
    assert!(second.already_queued);
    assert_eq!(first.queue_id, second.queue_id);
    let rows: Vec<Option<String>> =
        sqlx::query_scalar("SELECT target_isrc FROM download_queue WHERE track_id = ?")
            .bind(track_id)
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(rows, vec![Some("USABC1234567".to_string())]);
}

#[tokio::test]
async fn loose_title_match_treats_accented_capitals_like_the_single_track_preflight() {
    let db = create_test_db().await;
    let wanted: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES (' ÉXITO ') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let other: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Éxito') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) \
         VALUES (?, 2, 'qb_exito', 1)",
    )
    .bind(other)
    .execute(&db)
    .await
    .unwrap();

    let single = evaluate_track_preflight(&db, wanted, None, None, false, true)
        .await
        .unwrap();
    let batch = evaluate_tracks_preflight_batch(&db, &[wanted], None, None, false, true)
        .await
        .unwrap();

    assert_eq!(single.status, DownloadPreflightStatus::AmbiguousSource);
    assert_eq!(batch[0].status, single.status);
    assert_eq!(batch[0].reason, single.reason);
}

#[tokio::test]
async fn batch_live_catalog_resolution_bounds_concurrency_and_preserves_order() {
    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _env_guard = ENV_LOCK.lock().await;

    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let in_flight_srv = in_flight.clone();
    let max_in_flight_srv = max_in_flight.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let in_flight = in_flight_srv.clone();
            let max_in_flight = max_in_flight_srv.clone();
            tokio::spawn(async move {
                let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(current, Ordering::SeqCst);

                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let target = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();

                // Extract ISRC suffix (01..=12) from query string `query=USCONC0000XX`
                let idx_num: i64 = target
                    .split("USCONC0000")
                    .nth(1)
                    .and_then(|rest| rest.get(0..2))
                    .and_then(|digits| digits.parse().ok())
                    .unwrap_or(99);

                // Artificial latency so concurrent requests overlap measurably.
                tokio::time::sleep(std::time::Duration::from_millis(35)).await;

                let body = serde_json::json!({
                    "totalNumberOfItems": 1,
                    "items": [{
                        "id": 7000 + idx_num,
                        "title": format!("Concurrent Track {:02}", idx_num),
                        "duration": 180,
                        "isrc": format!("USCONC0000{:02}", idx_num),
                        "audioQuality": "HI_RES_LOSSLESS",
                        "mediaMetadata": {"tags": ["HIRES_LOSSLESS"]},
                        "artist": {"id": 1, "name": "Live Artist"},
                        "album": {"id": 10, "title": "Live Album", "releaseDate": "2022-01-01", "numberOfTracks": 12, "cover": null},
                        "trackNumber": idx_num,
                        "volumeNumber": 1
                    }]
                })
                .to_string();

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
                in_flight.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });

    let prev = std::env::var_os("SYNCIFY_S197_TIDAL_BASE_URL");
    std::env::set_var("SYNCIFY_S197_TIDAL_BASE_URL", format!("http://{addr}"));

    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&db).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&db).await.unwrap();
    let encrypted = syncify_tauri_lib::crypto::encrypt(
        &serde_json::json!({"access_token": "tok", "user_id": "7", "country_code": "US"})
            .to_string(),
    )
    .unwrap();
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_invalid, credentials_json) \
         VALUES (3, 'Tidal Live', 'live@tidal.test', 1, 0, ?)",
    )
    .bind(encrypted)
    .execute(&db)
    .await
    .unwrap();

    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Live Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    let mut track_ids = Vec::new();
    for i in 1..=12 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, duration_ms) VALUES (?, ?, 180000) RETURNING id",
        )
        .bind(format!("Concurrent Track {:02}", i))
        .bind(format!("USCONC0000{:02}", i))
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
        track_ids.push(tid);
    }

    // Reverse order to prove input order is preserved despite buffer_unordered completion order.
    let reversed_ids: Vec<i64> = track_ids.into_iter().rev().collect();
    let results = evaluate_tracks_preflight_batch(&db, &reversed_ids, None, None, false, true)
        .await
        .expect("batch preflight with live resolution must succeed");

    match prev {
        Some(v) => std::env::set_var("SYNCIFY_S197_TIDAL_BASE_URL", v),
        None => std::env::remove_var("SYNCIFY_S197_TIDAL_BASE_URL"),
    }

    assert_eq!(results.len(), 12);
    for (res, &expected_tid) in results.iter().zip(reversed_ids.iter()) {
        assert_eq!(
            res.track_id, expected_tid,
            "must preserve exact input track_ids order"
        );
        assert_eq!(res.status, DownloadPreflightStatus::ReadyExactSource);
        assert!(res.is_eligible);
    }

    let observed_max = max_in_flight.load(Ordering::SeqCst);
    assert!(
        observed_max >= 2,
        "Expected concurrent live catalog lookups, observed max_in_flight={observed_max}"
    );
    assert!(
        observed_max <= 5,
        "Expected bounded concurrency <= 5, observed max_in_flight={observed_max}"
    );
}

async fn seed_30k_library_and_500_selection(db: &SqlitePool) -> Vec<i64> {
    seed_baseline_services_and_accounts(db).await;

    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();

    // Seed 30,000 tracks in a single transaction so setup is fast (~0.3s).
    let mut selected = Vec::with_capacity(500);
    for i in 1..=30_000_i64 {
        let isrc = if i <= 29_950 {
            Some(format!("USLIB{:07}", i))
        } else {
            None
        };
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, duration_ms) VALUES (?, ?, 200000) RETURNING id",
        )
        .bind(format!("Library Track {:05}", i))
        .bind(isrc)
        .fetch_one(&mut *tx)
        .await
        .unwrap();

        if i <= 350 {
            // Direct Qobuz exact source
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
                 VALUES (?, 2, ?, 'FLAC', 24, 96000, 150, 1)",
            )
            .bind(tid)
            .bind(format!("qb_30k_{}", i))
            .execute(&mut *tx)
            .await
            .unwrap();
            selected.push(tid);
        } else if i <= 450 {
            // Dual provider (Qobuz + Tidal)
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
                 VALUES (?, 2, ?, 'FLAC', 24, 96000, 150, 1)",
            )
            .bind(tid)
            .bind(format!("qb_dual_{}", i))
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
                 VALUES (?, 3, ?, 'FLAC', 16, 44100, 100, 1)",
            )
            .bind(tid)
            .bind(format!("td_dual_{}", i))
            .execute(&mut *tx)
            .await
            .unwrap();
            selected.push(tid);
        } else if i <= 475 {
            // Already queued
            sqlx::query(
                "INSERT INTO download_queue (track_id, status, service_id, service_name, service_track_id, quality_preference, position) \
                 VALUES (?, 'queued', 2, 'qobuz', ?, 'lossless', ?)",
            )
            .bind(tid)
            .bind(format!("qb_queued_{}", i))
            .bind(i - 450)
            .execute(&mut *tx)
            .await
            .unwrap();
            selected.push(tid);
        } else if i > 29_975 {
            // 25 tracks with no source and no ISRC -> exercises loose-title fallback index against 30k rows
            selected.push(tid);
        }
    }

    tx.commit().await.unwrap();
    assert_eq!(selected.len(), 500);
    selected
}

#[tokio::test]
async fn benchmark_500_tracks_on_30k_library_and_query_count_regression() {
    let tmp = tempfile::tempdir().unwrap();
    let baseline_path = tmp.path().join("baseline_30k.sqlite");
    let batch_path = tmp.path().join("batch_30k.sqlite");

    syncify_tauri_lib::db::populate_migrated_file_db(&baseline_path)
        .await
        .unwrap();

    async fn open_wal_pool(path: &std::path::Path) -> SqlitePool {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .log_statements(tracing::log::LevelFilter::Trace);
        SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .unwrap()
    }

    let baseline_db = open_wal_pool(&baseline_path).await;
    let selected_ids = seed_30k_library_and_500_selection(&baseline_db).await;
    baseline_db.close().await;

    // Clone the exact 30k seeded DB file so baseline and batch run on identical state.
    std::fs::copy(&baseline_path, &batch_path).unwrap();
    let baseline_db = open_wal_pool(&baseline_path).await;
    let batch_db = open_wal_pool(&batch_path).await;

    let counter = sqlx_counter();

    // 1. Baseline: legacy serial preflight + legacy serial perform_add_to_queue
    counter.reset();
    let t0 = Instant::now();
    let mut legacy_preflight = Vec::with_capacity(selected_ids.len());
    for &tid in &selected_ids {
        legacy_preflight.push(
            evaluate_track_preflight(&baseline_db, tid, None, Some("lossless"), false, true)
                .await
                .unwrap(),
        );
    }
    let baseline_preflight_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let baseline_preflight_stats = counter.snapshot();

    counter.reset();
    let t1 = Instant::now();
    let mut legacy_enqueued = 0usize;
    for pf in &legacy_preflight {
        if pf.is_eligible {
            perform_add_to_queue(
                &baseline_db,
                pf.track_id,
                Some(50),
                Some("lossless".to_string()),
                None,
                pf.resolved_service_id,
                pf.resolved_service_name.clone(),
                None,
                pf.resolved_service_track_id.clone(),
                None,
                Some(pf.title.clone()),
                pf.artist.clone(),
                pf.album.clone(),
                None,
                Some(false),
                Some(true),
                None,
                None,
            )
            .await
            .unwrap();
            legacy_enqueued += 1;
        }
    }
    let baseline_enqueue_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let baseline_enqueue_stats = counter.snapshot();

    // 2. Post-fix: batch preflight (`perform_preflight_download_batch`)
    counter.reset();
    let t2 = Instant::now();
    let batch_preflight_resp = perform_preflight_download_batch(
        &batch_db,
        selected_ids.clone(),
        None,
        Some("lossless".to_string()),
        Some(false),
        Some(true),
    )
    .await
    .unwrap();
    let batch_preflight_ms = t2.elapsed().as_secs_f64() * 1000.0;
    let batch_preflight_stats = counter.snapshot();

    // Verify 100% status parity between legacy and batch across all 500 tracks.
    assert_eq!(batch_preflight_resp.tracks.len(), legacy_preflight.len());
    for (b, l) in batch_preflight_resp
        .tracks
        .iter()
        .zip(legacy_preflight.iter())
    {
        assert_eq!(b.track_id, l.track_id);
        assert_eq!(b.status, l.status);
        assert_eq!(b.is_eligible, l.is_eligible);
        assert_eq!(b.resolved_service_name, l.resolved_service_name);
        assert_eq!(b.resolved_service_track_id, l.resolved_service_track_id);
    }

    // 3. Post-fix: `perform_reconcile_queue`
    counter.reset();
    let t3 = Instant::now();
    let recon_report = perform_reconcile_queue(&batch_db, Some(selected_ids.clone()))
        .await
        .unwrap();
    let batch_reconcile_ms = t3.elapsed().as_secs_f64() * 1000.0;
    let batch_reconcile_stats = counter.snapshot();
    assert_eq!(recon_report.selected, 500);
    assert_eq!(recon_report.eligible, 475);
    assert_eq!(recon_report.excluded_preflight, 25);

    // 4. Post-fix: `perform_enqueue_tracks` (batch preflight + single BEGIN IMMEDIATE transaction)
    counter.reset();
    let t4 = Instant::now();
    let enqueue_resp = perform_enqueue_tracks(
        &batch_db,
        selected_ids.clone(),
        Some(50),
        Some("lossless".to_string()),
        None,
        Some(false),
        Some(true),
        Some(false),
        Some(true),
    )
    .await
    .unwrap();
    let batch_enqueue_total_ms = t4.elapsed().as_secs_f64() * 1000.0;
    let batch_enqueue_stats = counter.snapshot();

    assert_eq!(enqueue_resp.enqueued as usize, legacy_enqueued);
    assert_eq!(enqueue_resp.eligible, 450);
    assert_eq!(enqueue_resp.enqueued, 450);
    assert_eq!(enqueue_resp.deduplicated, 25);
    assert_eq!(enqueue_resp.skipped, 25);

    println!(
        "\n=== 500-track / 30,000-track DB Benchmark ===\n\
         Baseline serial preflight:     {:>7.1} ms | total SQL: {:>5} | service_preferences: {:>4}\n\
         Baseline serial enqueue only:  {:>7.1} ms | total SQL: {:>5} | downloads_select: {:>4} | MAX(pos): {:>4}\n\
         Baseline combined (pf+enq):    {:>7.1} ms | total SQL: {:>5}\n\
         Post-fix batch preflight:      {:>7.1} ms | total SQL: {:>5} | service_preferences: {:>4}\n\
         Post-fix reconcile_queue:      {:>7.1} ms | total SQL: {:>5} | service_preferences: {:>4}\n\
         Post-fix perform_enqueue:      {:>7.1} ms | total SQL: {:>5} | service_preferences: {:>4} | MAX(pos): {:>4}\n\
         =============================================",
        baseline_preflight_ms,
        baseline_preflight_stats.total,
        baseline_preflight_stats.service_preferences,
        baseline_enqueue_ms,
        baseline_enqueue_stats.total,
        baseline_enqueue_stats.downloads_select,
        baseline_enqueue_stats.max_position_select,
        baseline_preflight_ms + baseline_enqueue_ms,
        baseline_preflight_stats.total + baseline_enqueue_stats.total,
        batch_preflight_ms,
        batch_preflight_stats.total,
        batch_preflight_stats.service_preferences,
        batch_reconcile_ms,
        batch_reconcile_stats.total,
        batch_reconcile_stats.service_preferences,
        batch_enqueue_total_ms,
        batch_enqueue_stats.total,
        batch_enqueue_stats.service_preferences,
        batch_enqueue_stats.max_position_select,
    );

    // Regression assertions:
    // 1. service_preferences queried at most once per batch call (vs >= 450 in baseline).
    assert!(
        baseline_preflight_stats.service_preferences >= 450,
        "Expected baseline to query service_preferences per track, got {}",
        baseline_preflight_stats.service_preferences
    );
    assert!(
        batch_preflight_stats.service_preferences <= 1,
        "Batch preflight must query service_preferences at most once, got {}",
        batch_preflight_stats.service_preferences
    );
    assert!(
        batch_reconcile_stats.service_preferences <= 1,
        "Reconcile queue must query service_preferences at most once, got {}",
        batch_reconcile_stats.service_preferences
    );
    assert!(
        batch_enqueue_stats.service_preferences <= 1,
        "Enqueue tracks must query service_preferences at most once, got {}",
        batch_enqueue_stats.service_preferences
    );

    // 2. Total SQL query count for 500-track batch preflight & reconcile stays O(1) chunks.
    assert!(
        batch_preflight_stats.total <= 30,
        "Expected O(1) chunked SQL queries for 500-track batch preflight, got {}",
        batch_preflight_stats.total
    );
    assert!(
        batch_reconcile_stats.total <= 35,
        "Expected O(1) chunked SQL queries for 500-track reconcile_queue, got {}",
        batch_reconcile_stats.total
    );

    // 3. perform_enqueue_tracks reads MAX(position) ONCE inside its single BEGIN IMMEDIATE
    //    transaction and does NOT repeat per-track guardrail SELECTs on `downloads`.
    assert_eq!(
        batch_enqueue_stats.max_position_select, 1,
        "perform_enqueue_tracks must read MAX(position) once per batch transaction"
    );
    assert!(
        batch_enqueue_stats.downloads_select <= 2,
        "perform_enqueue_tracks must not repeat per-track downloads guardrail queries, got {}",
        batch_enqueue_stats.downloads_select
    );
    assert_eq!(batch_enqueue_stats.insert_download_queue, 450);
    assert!(
        batch_enqueue_stats.total <= 475,
        "perform_enqueue_tracks must not execute per-track SELECTs during bulk enqueue, got {}",
        batch_enqueue_stats.total
    );

    baseline_db.close().await;
    batch_db.close().await;
}

/// Una lectura que falla no es «no hay filas»: la pista ya descargada no puede
/// salir como nueva ni volver a la cola, y una con fuente no es «sin proveedor».
#[tokio::test]
async fn an_unreadable_table_stops_the_preflight_instead_of_looking_empty() {
    for broken in [
        "ALTER TABLE downloads RENAME COLUMN file_path TO unreadable",
        "UPDATE track_sources SET quality_score = 'unreadable'",
        "ALTER TABLE download_queue RENAME COLUMN error_message TO unreadable",
        "ALTER TABLE service_preferences RENAME COLUMN priority TO unreadable",
    ] {
        let db = create_test_db().await;
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms) VALUES ('Ready', 200000) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, available) \
             VALUES (?, 2, 'qb-ready', 1)",
        )
        .bind(track_id)
        .execute(&db)
        .await
        .unwrap();
        let ids = [track_id];
        let batch = || evaluate_tracks_preflight_batch(&db, &ids, None, None, false, false);
        let single = || evaluate_track_preflight(&db, track_id, None, None, false, false);
        assert!(batch().await.unwrap()[0].is_eligible);
        assert!(single().await.unwrap().is_eligible);

        sqlx::query(broken).execute(&db).await.unwrap();

        for error in [batch().await.err(), single().await.err()] {
            let error = error.unwrap_or_else(|| panic!("hidden read failure: {broken}"));
            assert!(error.contains("Could not read the library"), "{error}");
        }
    }
}

#[tokio::test]
async fn a_track_is_not_queued_when_its_download_cannot_be_checked() {
    let db = create_test_db().await;
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Unknown') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 2, 'qb-1')",
    )
    .bind(track_id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE downloads RENAME COLUMN file_path TO unreadable")
        .execute(&db)
        .await
        .unwrap();

    let error = perform_add_to_queue(
        &db, track_id, None, None, None, None, None, None, None, None, None, None, None, None,
        None, None, None, None,
    )
    .await
    .expect_err("an unreadable downloads table must not enqueue");
    assert!(error.contains("Could not read the library"), "{error}");
    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_queue")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(queued, 0);
}
