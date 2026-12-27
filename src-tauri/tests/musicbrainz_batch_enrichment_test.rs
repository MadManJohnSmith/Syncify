//! Offline regression tests for MusicBrainz batch enrichment, L1/L2/L3 caching,
//! recording detail caching, and `idx_tracks_isrc_unique` index usage.
//!
//! All tests run against a local loopback (`127.0.0.1:0`) mock HTTP server or
//! an in-memory migrated SQLite database with zero external network traffic.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use syncify_tauri_lib::commands::library::enrich_metadata_musicbrainz_with_client;
use syncify_tauri_lib::db::test_migrated_memory_pool;
use syncify_tauri_lib::events::MusicBrainzStatus;
use syncify_tauri_lib::services::musicbrainz::MusicBrainzClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serialize tests in this module that exercise the process-wide `MbGate`
/// so `cargo test` (single-process) and `cargo nextest` both pass deterministically.
static MB_HTTP_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone)]
struct RecordedRequest {
    path: String,
    user_agent: Option<String>,
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    request_count: Arc<AtomicUsize>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn start_mock_server<F>(handler: F) -> MockServer
where
    F: Fn(&str, usize) -> (u16, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let request_count = Arc::new(AtomicUsize::new(0));
    let requests_clone = Arc::clone(&requests);
    let count_clone = Arc::clone(&request_count);
    let handler = Arc::new(handler);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let requests = Arc::clone(&requests_clone);
            let count = Arc::clone(&count_clone);
            let handler = Arc::clone(&handler);

            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = match socket.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let user_agent = raw.lines().find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.eq_ignore_ascii_case("user-agent") {
                        Some(v.trim().to_string())
                    } else {
                        None
                    }
                });

                let seq = count.fetch_add(1, Ordering::SeqCst);
                requests.lock().unwrap().push(RecordedRequest {
                    path: path.clone(),
                    user_agent,
                });

                let (status, body) = handler(&path, seq);
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    429 => "Too Many Requests",
                    503 => "Service Unavailable",
                    _ => "Error",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    MockServer {
        base_url: format!("http://{addr}/ws/2"),
        requests,
        request_count,
        handle,
    }
}

async fn seed_track(
    db: &sqlx::SqlitePool,
    title: &str,
    isrc: &str,
    artist_name: &str,
    genre: Option<&str>,
) -> i64 {
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title, isrc, genre) VALUES (?, ?, ?) RETURNING id")
            .bind(title)
            .bind(isrc)
            .bind(genre)
            .fetch_one(db)
            .await
            .expect("insert track");

    let artist_id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name) VALUES (?) \
         ON CONFLICT(name) DO UPDATE SET name = excluded.name RETURNING id",
    )
    .bind(artist_name)
    .fetch_one(db)
    .await
    .expect("insert artist");

    sqlx::query(
        "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
    )
    .bind(track_id)
    .bind(artist_id)
    .execute(db)
    .await
    .expect("link track artist");

    track_id
}

#[tokio::test]
async fn batch_lookup_maps_by_normalized_isrc_populates_caches_and_caches_negatives() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;
    seed_track(&db, "Song 1", "USMBBAT00001", "Artist One", Some("Rock")).await;
    seed_track(&db, "Song 2", "USMBBAT00002", "Artist Two", Some("Jazz")).await;
    seed_track(&db, "Song 3", "USMBBAT00003", "Artist Three", Some("Pop")).await;

    let server = start_mock_server(|_path, _seq| {
        let body = serde_json::json!({
            "recordings": [
                {
                    "id": "11111111-1111-1111-1111-000000000001",
                    "title": "Song 1",
                    "isrcs": ["us-mb-bat00001"],
                    "artist-credit": [{"name": "Artist One", "artist": {"id": "a1", "name": "Artist One"}}]
                },
                {
                    "id": "11111111-1111-1111-1111-000000000002",
                    "title": "Song 2",
                    "isrcs": ["USMBBAT00002"],
                    "artist-credit": [{"name": "Artist Two", "artist": {"id": "a2", "name": "Artist Two"}}]
                }
            ]
        })
        .to_string();
        (200, body)
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);
    let input = vec![
        "us-mb-bat00001".to_string(),
        "USMBBAT00002".to_string(),
        "USMBBAT00003".to_string(),
    ];

    let outcome = client
        .batch_lookup_by_isrc_with_status(&input)
        .await
        .expect("batch lookup");

    assert!(!outcome.truncated);
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(outcome.recordings.len(), 2);
    assert_eq!(
        outcome.recordings.get("USMBBAT00001").unwrap().id,
        "11111111-1111-1111-1111-000000000001"
    );
    assert_eq!(
        outcome.recordings.get("USMBBAT00002").unwrap().id,
        "11111111-1111-1111-1111-000000000002"
    );
    assert!(!outcome.recordings.contains_key("USMBBAT00003"));

    // Verify User-Agent header and batch query URL were sent
    {
        let reqs = server.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(
            reqs[0].path.contains("/ws/2/recording?query=isrc:")
                && reqs[0].path.contains("limit=100"),
            "unexpected batch request path: {}",
            reqs[0].path
        );
        assert!(
            reqs[0]
                .user_agent
                .as_deref()
                .is_some_and(|ua| ua.starts_with("Syncify/")),
            "batch_lookup_by_isrc must send Syncify User-Agent header"
        );
    }

    // Verify L2 positive + negative rows
    let l2_rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT cache_key, payload FROM mb_query_cache WHERE kind = 'isrc' ORDER BY cache_key",
    )
    .fetch_all(&db)
    .await
    .expect("read L2");
    assert_eq!(l2_rows.len(), 3);
    assert_eq!(l2_rows[0].0, "isrc:USMBBAT00001");
    assert!(l2_rows[0].1.is_some());
    assert_eq!(l2_rows[1].0, "isrc:USMBBAT00002");
    assert!(l2_rows[1].1.is_some());
    assert_eq!(l2_rows[2].0, "isrc:USMBBAT00003");
    assert!(
        l2_rows[2].1.is_none(),
        "missing ISRC in non-truncated batch must be negatively cached in L2"
    );

    // Verify L3 library index populated for matched tracks only
    let l3_isrcs: Vec<String> =
        sqlx::query_scalar("SELECT isrc FROM mb_library_index ORDER BY isrc")
            .fetch_all(&db)
            .await
            .expect("read L3");
    assert_eq!(l3_isrcs, vec!["USMBBAT00001", "USMBBAT00002"]);

    // Second call must hit cache with 0 additional HTTP requests
    let cached_outcome = client
        .batch_lookup_by_isrc_with_status(&input)
        .await
        .expect("cached batch lookup");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(cached_outcome.recordings.len(), 2);
}

#[tokio::test]
async fn batch_lookup_truncated_100_results_falls_back_without_negative_caching() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;
    let t1 = seed_track(&db, "Trunc 1", "USMBTRN00001", "Band A", Some("Rock")).await;
    let t2 = seed_track(&db, "Trunc 2", "USMBTRN00002", "Band B", Some("Rock")).await;

    let server = start_mock_server(|path, _seq| {
        if path.contains("limit=100") {
            let mut recordings = Vec::with_capacity(100);
            recordings.push(serde_json::json!({
                "id": "22222222-2222-2222-2222-000000000001",
                "title": "Trunc 1",
                "isrcs": ["USMBTRN00001"],
                "artist-credit": [{"name": "Band A", "artist": {"id": "a1", "name": "Band A"}}]
            }));
            for i in 1..100 {
                recordings.push(serde_json::json!({
                    "id": format!("22222222-2222-2222-2222-{i:012}"),
                    "title": format!("Filler {i}"),
                    "isrcs": [format!("USFILLER{i:04}")]
                }));
            }
            (
                200,
                serde_json::json!({ "recordings": recordings }).to_string(),
            )
        } else if path.contains("USMBTRN00002") {
            (
                200,
                serde_json::json!({
                    "recordings": [{
                        "id": "22222222-2222-2222-2222-000000000002",
                        "title": "Trunc 2",
                        "isrcs": ["USMBTRN00002"],
                        "artist-credit": [{"name": "Band B", "artist": {"id": "a2", "name": "Band B"}}]
                    }]
                })
                .to_string(),
            )
        } else {
            (200, r#"{"recordings":[]}"#.to_string())
        }
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);
    let res = enrich_metadata_musicbrainz_with_client(&db, &client, None, |_| {})
        .await
        .expect("enrichment");

    assert_eq!(res.total, 2);
    assert_eq!(res.enriched, 2);
    assert_eq!(res.failed, 0);
    // 1 batch request (100 results -> truncated) + 1 fallback lookup_by_isrc for USMBTRN00002
    assert_eq!(server.request_count.load(Ordering::SeqCst), 2);

    let mbid1: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
            .bind(t1)
            .fetch_one(&db)
            .await
            .unwrap();
    let mbid2: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
            .bind(t2)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        mbid1.as_deref(),
        Some("22222222-2222-2222-2222-000000000001")
    );
    assert_eq!(
        mbid2.as_deref(),
        Some("22222222-2222-2222-2222-000000000002")
    );
}

#[tokio::test]
async fn batch_lookup_503_does_not_cache_negative_and_triggers_cooldown() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;
    seed_track(&db, "Busy Track", "USMB50300001", "Artist Busy", None).await;

    let server = start_mock_server(|_path, seq| {
        if seq == 0 {
            (503, r#"{"error":"server is currently busy"}"#.to_string())
        } else {
            (
                200,
                serde_json::json!({
                    "recordings": [{
                        "id": "33333333-3333-3333-3333-000000000001",
                        "title": "Busy Track",
                        "isrcs": ["USMB50300001"]
                    }]
                })
                .to_string(),
            )
        }
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);
    let input = vec!["USMB50300001".to_string()];

    // 1. First call gets 503 -> returns Err and MUST NOT cache negative
    let err1 = client
        .batch_lookup_by_isrc(&input)
        .await
        .expect_err("503 must return Err");
    assert!(err1.contains("503"), "unexpected error: {err1}");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);

    let cached_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mb_query_cache WHERE cache_key = ?")
            .bind(MusicBrainzClient::isrc_cache_key("USMB50300001"))
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        cached_count, 0,
        "503 error must never be cached as negative"
    );

    // 2. Immediate follow-up must be rejected by MbGate cooldown without touching HTTP
    let err2 = client
        .batch_lookup_by_isrc(&input)
        .await
        .expect_err("cooldown must reject immediate retry");
    assert!(
        err2.contains("MusicBrainz busy"),
        "expected MbGate cooldown error, got: {err2}"
    );
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);

    // 3. Wait for base 5s cooldown to expire and verify recovery (also leaves MbGate clean)
    tokio::time::sleep(Duration::from_millis(5100)).await;
    let recovered = client
        .batch_lookup_by_isrc(&input)
        .await
        .expect("should succeed after cooldown");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 2);
    assert_eq!(
        recovered.get("USMB50300001").unwrap().id,
        "33333333-3333-3333-3333-000000000001"
    );
}

#[tokio::test]
async fn get_recording_details_caches_in_l1_and_l2_with_user_agent() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;

    let server = start_mock_server(|_path, _seq| {
        let body = serde_json::json!({
            "id": "44444444-4444-4444-4444-000000000001",
            "title": "Detailed Song",
            "length": 215000,
            "genres": [{"name": "Electronic", "count": 5}],
            "isrcs": ["USMBDET00001"]
        })
        .to_string();
        (200, body)
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);
    let mbid1 = "44444444-4444-4444-4444-000000000001";

    // First call hits HTTP, sends User-Agent, populates L1 and L2
    let detail1 = client
        .get_recording_details(mbid1)
        .await
        .expect("first detail lookup");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(detail1.genres.as_ref().unwrap()[0].name, "Electronic");
    {
        let reqs = server.requests.lock().unwrap();
        assert!(
            reqs[0]
                .user_agent
                .as_deref()
                .is_some_and(|ua| ua.starts_with("Syncify/")),
            "get_recording_details must send Syncify User-Agent header"
        );
    }

    let l2_kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM mb_query_cache WHERE cache_key = ?")
            .bind(MusicBrainzClient::recording_detail_cache_key(mbid1))
            .fetch_optional(&db)
            .await
            .unwrap();
    assert_eq!(l2_kind.as_deref(), Some("recording_detail"));

    // Second call hits L1 immediately (0 extra HTTP requests)
    let start = Instant::now();
    let detail2 = client
        .get_recording_details(mbid1)
        .await
        .expect("L1 detail hit");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(detail2.title, "Detailed Song");
    assert!(start.elapsed() < Duration::from_millis(200));

    // Seed a distinct MBID directly in L2 to verify L2 read + L1 promotion with 0 HTTP calls
    let mbid2 = "44444444-4444-4444-4444-000000000002";
    let key2 = MusicBrainzClient::recording_detail_cache_key(mbid2);
    let payload2 = r#"{"id":"44444444-4444-4444-4444-000000000002","title":"From L2","length":180000,"genres":[{"name":"Ambient","count":3}],"isrcs":[]}"#;
    sqlx::query(
        "INSERT INTO mb_query_cache (cache_key, kind, payload) VALUES (?, 'recording_detail', ?)",
    )
    .bind(&key2)
    .bind(payload2)
    .execute(&db)
    .await
    .unwrap();

    let from_l2 = client
        .get_recording_details(mbid2)
        .await
        .expect("L2 detail hit");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(from_l2.title, "From L2");

    // Delete from L2 and verify L1 promotion still answers with 0 HTTP calls
    sqlx::query("DELETE FROM mb_query_cache WHERE cache_key = ?")
        .bind(&key2)
        .execute(&db)
        .await
        .unwrap();
    let from_l1_promoted = client
        .get_recording_details(mbid2)
        .await
        .expect("promoted L1 hit");
    assert_eq!(server.request_count.load(Ordering::SeqCst), 1);
    assert_eq!(from_l1_promoted.title, "From L2");
}

#[tokio::test]
async fn library_index_exists_queries_use_idx_tracks_isrc_unique() {
    let db = test_migrated_memory_pool().await;

    let read_plan_rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        r#"
        EXPLAIN QUERY PLAN
        SELECT i.mbid, i.payload
        FROM mb_library_index i
        WHERE i.isrc = 'USMBIDX00001'
          AND i.updated_at >= datetime('now', '-30 days')
          AND i.updated_at <= datetime('now')
          AND EXISTS (
              SELECT 1 FROM tracks t
              WHERE t.isrc IS NOT NULL AND t.isrc = i.isrc COLLATE NOCASE
          )
        "#,
    )
    .fetch_all(&db)
    .await
    .expect("explain read_library_index");

    let read_plan: String = read_plan_rows
        .iter()
        .map(|(_, _, _, detail)| detail.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        read_plan.contains("idx_tracks_isrc_unique"),
        "read_library_index must use idx_tracks_isrc_unique, got:\n{read_plan}"
    );
    assert!(
        !read_plan.contains("SCAN t"),
        "read_library_index must not full-scan tracks, got:\n{read_plan}"
    );

    let write_plan_rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        r#"
        EXPLAIN QUERY PLAN
        SELECT 'USMBIDX00001', 'mbid-1', '{}'
        WHERE EXISTS (
            SELECT 1 FROM tracks t
            WHERE t.isrc IS NOT NULL AND t.isrc = 'USMBIDX00001' COLLATE NOCASE
        )
        "#,
    )
    .fetch_all(&db)
    .await
    .expect("explain index_library_recording");

    let write_plan: String = write_plan_rows
        .iter()
        .map(|(_, _, _, detail)| detail.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        write_plan.contains("idx_tracks_isrc_unique"),
        "index_library_recording must use idx_tracks_isrc_unique, got:\n{write_plan}"
    );
    assert!(
        !write_plan.contains("SCAN t"),
        "index_library_recording must not full-scan tracks, got:\n{write_plan}"
    );
}

#[tokio::test]
async fn enrich_100_tracks_uncached_and_cache_warm_request_counts_and_latency() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;

    let mut isrc_to_idx: HashMap<String, usize> = HashMap::new();
    for i in 1..=100usize {
        let isrc = format!("USMB100T{i:04}");
        let existing_genre = if i <= 50 { Some("Indie") } else { None };
        seed_track(
            &db,
            &format!("Track {i}"),
            &isrc,
            &format!("Artist {i}"),
            existing_genre,
        )
        .await;
        isrc_to_idx.insert(isrc, i);
    }

    let lookup_map = Arc::new(isrc_to_idx);
    let server = start_mock_server(move |path, _seq| {
        let decoded = urlencoding::decode(path).unwrap_or_default().into_owned();
        let mut recordings = Vec::new();
        for (isrc, &idx) in lookup_map.iter() {
            if decoded.contains(isrc) {
                let mut rec = serde_json::json!({
                    "id": format!("55555555-5555-5555-5555-{idx:012}"),
                    "title": format!("Track {idx}"),
                    "isrcs": [isrc],
                    "artist-credit": [{
                        "name": format!("Artist {idx}"),
                        "artist": {"id": format!("artist-{idx}"), "name": format!("Artist {idx}")}
                    }]
                });
                if idx > 50 && idx <= 75 {
                    rec["genres"] = serde_json::json!([{"name": "Synthpop", "count": 4}]);
                } else if idx > 75 {
                    rec["tags"] = serde_json::json!([{"name": "Electronic", "count": 2}]);
                }
                recordings.push(rec);
            }
        }
        (
            200,
            serde_json::json!({ "recordings": recordings }).to_string(),
        )
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);

    // 1. Uncached run: 100 tracks = 5 batches of 20 -> 5 HTTP requests, ~4.4s via MbGate
    let mut progress_events = Vec::new();
    let uncached_start = Instant::now();
    let res_uncached =
        enrich_metadata_musicbrainz_with_client(&db, &client, None, |p| progress_events.push(p))
            .await
            .expect("uncached 100-track enrichment");
    let uncached_elapsed = uncached_start.elapsed();

    assert_eq!(res_uncached.total, 100);
    assert_eq!(res_uncached.enriched, 100);
    assert_eq!(res_uncached.failed, 0);
    assert_eq!(
        server.request_count.load(Ordering::SeqCst),
        5,
        "100 uncached matched tracks with genre/tags must take exactly 5 batch HTTP requests"
    );
    assert!(
        uncached_elapsed >= Duration::from_secs(4),
        "MbGate must enforce 1100ms spacing across 5 batches (~4.4s), took {:?}",
        uncached_elapsed
    );
    assert!(
        uncached_elapsed < Duration::from_secs(12),
        "redundant sleeps must be gone (expected ~4.4s, not 231s), took {:?}",
        uncached_elapsed
    );
    assert!(matches!(
        progress_events.first().map(|p| &p.status),
        Some(MusicBrainzStatus::Started)
    ));
    assert!(matches!(
        progress_events.last().map(|p| &p.status),
        Some(MusicBrainzStatus::Completed)
    ));

    // Verify genres persisted from existing/batch genres/batch tags
    let genres_populated: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE genre IS NOT NULL AND genre != ''")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(genres_populated, 100);

    // 2. Cache-warm run: reset musicbrainz_id to NULL and re-run -> 0 HTTP requests, < 1s
    sqlx::query("UPDATE tracks SET musicbrainz_id = NULL")
        .execute(&db)
        .await
        .unwrap();
    server.request_count.store(0, Ordering::SeqCst);

    let warm_start = Instant::now();
    let res_warm = enrich_metadata_musicbrainz_with_client(&db, &client, None, |_| {})
        .await
        .expect("cache-warm 100-track enrichment");
    let warm_elapsed = warm_start.elapsed();

    assert_eq!(res_warm.total, 100);
    assert_eq!(res_warm.enriched, 100);
    assert_eq!(res_warm.failed, 0);
    assert_eq!(
        server.request_count.load(Ordering::SeqCst),
        0,
        "cache-warm run must send 0 HTTP requests"
    );
    assert!(
        warm_elapsed < Duration::from_secs(1),
        "cache-warm 100-track run must finish in under 1s, took {:?}",
        warm_elapsed
    );
}

#[tokio::test]
async fn enrich_preserves_artist_mismatch_not_found_and_detail_genre_fallback() {
    let _guard = MB_HTTP_TEST_LOCK.lock().await;
    let db = test_migrated_memory_pool().await;

    let t_detail1 = seed_track(&db, "Need Genre 1", "USMBEDG00001", "Daft Punk", None).await;
    let t_mismatch = seed_track(&db, "Wrong Artist", "USMBEDG00002", "Tori Amos", None).await;
    let t_missing = seed_track(&db, "Missing Track", "USMBEDG00003", "Nobody", None).await;
    let t_detail2 = seed_track(&db, "Need Genre 2", "USMBEDG00004", "Daft Punk", None).await;

    let server = start_mock_server(|path, _seq| {
        if path.contains("query=isrc:") {
            let body = serde_json::json!({
                "recordings": [
                    {
                        "id": "66666666-6666-6666-6666-000000000001",
                        "title": "Need Genre 1",
                        "isrcs": ["USMBEDG00001", "USMBEDG00004"],
                        "artist-credit": [{"name": "Daft Punk", "artist": {"id": "dp", "name": "Daft Punk"}}]
                    },
                    {
                        "id": "66666666-6666-6666-6666-000000000002",
                        "title": "Wrong Artist",
                        "isrcs": ["USMBEDG00002"],
                        "artist-credit": [{"name": "Sam Cooke", "artist": {"id": "sc", "name": "Sam Cooke"}}]
                    }
                ]
            })
            .to_string();
            (200, body)
        } else if path.contains("66666666-6666-6666-6666-000000000001") {
            let body = serde_json::json!({
                "id": "66666666-6666-6666-6666-000000000001",
                "title": "Need Genre 1",
                "genres": [{"name": "French House", "count": 9}],
                "isrcs": ["USMBEDG00001", "USMBEDG00004"]
            })
            .to_string();
            (200, body)
        } else {
            (404, r#"{"error":"not found"}"#.to_string())
        }
    })
    .await;

    let client = MusicBrainzClient::with_db_and_base_url(db.clone(), &server.base_url);
    let res = enrich_metadata_musicbrainz_with_client(&db, &client, None, |_| {})
        .await
        .expect("enrichment");

    assert_eq!(res.total, 4);
    assert_eq!(res.enriched, 2);
    assert_eq!(res.failed, 1);
    // 1 batch lookup + 1 detail lookup (shared/cached for t_detail1 & t_detail2) = 2 HTTP requests
    assert_eq!(server.request_count.load(Ordering::SeqCst), 2);

    let row_detail1: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT musicbrainz_id, genre FROM tracks WHERE id = ?")
            .bind(t_detail1)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        row_detail1,
        (
            Some("66666666-6666-6666-6666-000000000001".to_string()),
            Some("French House".to_string())
        )
    );

    let row_detail2: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT musicbrainz_id, genre FROM tracks WHERE id = ?")
            .bind(t_detail2)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        row_detail2,
        (
            Some("66666666-6666-6666-6666-000000000001".to_string()),
            Some("French House".to_string())
        )
    );

    let mbid_mismatch: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
            .bind(t_mismatch)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(mbid_mismatch.as_deref(), Some("MISMATCH"));

    let mbid_missing: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
            .bind(t_missing)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(mbid_missing.as_deref(), Some("NOT_FOUND"));
}
