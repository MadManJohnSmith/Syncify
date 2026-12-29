//! Integration tests for Last.fm and ListenBrainz scrobbling, SQLite retry queue,
//! encrypted credential storage, exponential backoff, batch caps, and auth pause/resume.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::settings::{
    is_sensitive_setting_key, mask_sensitive_setting_value, perform_clear_scrobble_queue,
    perform_complete_lastfm_auth, perform_disconnect_lastfm, perform_disconnect_listenbrainz,
    perform_get_scrobble_status, perform_retry_scrobble_queue,
    perform_save_encrypted_scrobble_setting, perform_save_setting, perform_set_scrobble_enabled,
    perform_start_lastfm_auth, perform_validate_and_save_listenbrainz_token,
};
use syncify_tauri_lib::services::lastfm::compute_api_sig;
use syncify_tauri_lib::services::listenbrainz::{
    build_import_payload, build_playing_now_payload, build_single_payload, ListenBrainzListen,
    ListenBrainzTrackMetadata,
};
use syncify_tauri_lib::services::playback_promotion::PromotionOutcome;
use syncify_tauri_lib::services::scrobbler::{
    compute_backoff_secs, enqueue_scrobble_for_track, flush_scrobble_queue_with_endpoints,
    handle_listen_credit_outcome, send_now_playing_for_target_with_endpoints,
    SETTING_LASTFM_API_KEY, SETTING_LASTFM_API_SECRET, SETTING_LASTFM_SESSION_KEY,
    SETTING_LISTENBRAINZ_USER_TOKEN, SETTING_SCROBBLE_LASTFM_ENABLED,
    SETTING_SCROBBLE_LISTENBRAINZ_ENABLED,
};
use syncify_tauri_lib::services::streaming::{ProviderStreamItem, StreamTarget};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn setup_db() -> sqlx::SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([0x5Au8; 32]);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

async fn seed_library_track(
    pool: &sqlx::SqlitePool,
    artist: &str,
    album: &str,
    title: &str,
    duration_ms: i64,
    isrc: &str,
) -> i64 {
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(artist)
        .fetch_one(pool)
        .await
        .expect("insert artist");

    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(album)
        .fetch_one(pool)
        .await
        .expect("insert album");

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, track_number, isrc) \
         VALUES (?, ?, ?, 3, ?) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(duration_ms)
    .bind(isrc)
    .fetch_one(pool)
    .await
    .expect("insert track");

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("insert track_artist");

    track_id
}

async fn configure_lastfm(pool: &sqlx::SqlitePool) {
    perform_save_setting(
        pool,
        SETTING_LASTFM_API_KEY.to_string(),
        "lfm_key_123456".to_string(),
    )
    .await
    .expect("api key");
    perform_save_encrypted_scrobble_setting(pool, SETTING_LASTFM_API_SECRET, "lfm_secret_9999")
        .await
        .expect("api secret");
    perform_save_encrypted_scrobble_setting(pool, SETTING_LASTFM_SESSION_KEY, "lfm_sk_8888")
        .await
        .expect("session key");
    perform_save_setting(
        pool,
        SETTING_SCROBBLE_LASTFM_ENABLED.to_string(),
        "true".to_string(),
    )
    .await
    .expect("enable lastfm");
}

async fn configure_listenbrainz(pool: &sqlx::SqlitePool) {
    perform_save_encrypted_scrobble_setting(
        pool,
        SETTING_LISTENBRAINZ_USER_TOKEN,
        "lb_token_secret_7777",
    )
    .await
    .expect("lb token");
    perform_save_setting(
        pool,
        SETTING_SCROBBLE_LISTENBRAINZ_ENABLED.to_string(),
        "true".to_string(),
    )
    .await
    .expect("enable lb");
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    hit_count: Arc<AtomicUsize>,
    _handle: tokio::task::JoinHandle<()>,
}

async fn spawn_scripted_http_server(responses: Vec<(String, String)>) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let hit_count = Arc::new(AtomicUsize::new(0));
    let reqs_clone = Arc::clone(&requests);
    let hits_clone = Arc::clone(&hit_count);

    let handle = tokio::spawn(async move {
        for (status_line, body) in responses {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut content_length: Option<usize> = None;
            let mut header_end: Option<usize> = None;
            loop {
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&raw[..pos]);
                        for line in headers.lines() {
                            if let Some(rest) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                content_length = rest.trim().parse::<usize>().ok();
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    let expected = content_length.unwrap_or(0);
                    if raw.len() >= end + expected {
                        break;
                    }
                }
            }
            reqs_clone
                .lock()
                .expect("lock")
                .push(String::from_utf8_lossy(&raw).to_string());
            hits_clone.fetch_add(1, Ordering::SeqCst);
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status_line,
                body.len(),
                body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        }
    });

    MockServer {
        base_url: format!("http://{}", addr),
        requests,
        hit_count,
        _handle: handle,
    }
}

#[test]
fn lastfm_api_sig_and_listenbrainz_payload_contracts() {
    let sig = compute_api_sig(
        &[
            ("sk", "session123"),
            ("method", "track.scrobble"),
            ("format", "json"),
            ("api_key", "key123"),
            ("artist[0]", "Boards of Canada"),
            ("track[0]", "Roygbiv"),
            ("timestamp[0]", "1700000000"),
        ],
        "topsecret",
    );
    let expected = format!(
        "{:x}",
        md5::compute(
            "api_keykey123artist[0]Boards of Canadamethodtrack.scrobblesksession123timestamp[0]1700000000track[0]Roygbivtopsecret"
        )
    );
    assert_eq!(sig, expected);

    let meta = ListenBrainzTrackMetadata {
        artist_name: "Boards of Canada".to_string(),
        track_name: "Roygbiv".to_string(),
        release_name: Some("Music Has the Right to Children".to_string()),
        duration_ms: Some(151_000),
        tracknumber: Some(6),
        isrc: Some("GBBPW9800006".to_string()),
        recording_mbid: None,
    };
    let np = build_playing_now_payload(&meta);
    assert_eq!(np["listen_type"], "playing_now");
    assert_eq!(
        np["payload"][0]["track_metadata"]["artist_name"],
        "Boards of Canada"
    );

    let single = build_single_payload(&ListenBrainzListen {
        listened_at: 1_700_000_000,
        track_metadata: meta.clone(),
    });
    assert_eq!(single["listen_type"], "single");
    assert_eq!(single["payload"][0]["listened_at"], 1_700_000_000);

    let import = build_import_payload(&[
        ListenBrainzListen {
            listened_at: 1_700_000_000,
            track_metadata: meta.clone(),
        },
        ListenBrainzListen {
            listened_at: 1_700_000_200,
            track_metadata: meta,
        },
    ]);
    assert_eq!(import["listen_type"], "import");
    assert_eq!(import["payload"].as_array().expect("array").len(), 2);
}

#[tokio::test]
async fn credentials_are_encrypted_at_rest_and_masked_on_read() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;
    configure_listenbrainz(&pool).await;

    for (key, raw) in [
        (SETTING_LASTFM_API_SECRET, "lfm_secret_9999"),
        (SETTING_LASTFM_SESSION_KEY, "lfm_sk_8888"),
        (SETTING_LISTENBRAINZ_USER_TOKEN, "lb_token_secret_7777"),
    ] {
        assert!(is_sensitive_setting_key(key));
        let stored: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_one(&pool)
            .await
            .expect("stored value");
        assert_ne!(
            stored, raw,
            "secret '{}' must not be stored in plaintext",
            key
        );
        assert!(!stored.contains(raw));
        let masked = mask_sensitive_setting_value(key, &stored);
        assert!(masked.starts_with("••••"));
        assert!(!masked.contains(raw));
    }

    let status = perform_get_scrobble_status(&pool).await.expect("status");
    assert!(status.lastfm.enabled);
    assert!(status.lastfm.api_key_configured);
    assert!(status.lastfm.api_secret_configured);
    assert!(status.lastfm.session_configured);
    assert_eq!(status.lastfm.api_secret_masked.as_deref(), Some("••••9999"));
    assert!(status.listenbrainz.enabled);
    assert!(status.listenbrainz.token_configured);
    assert_eq!(
        status.listenbrainz.token_masked.as_deref(),
        Some("••••7777")
    );

    // Toggling off and disconnecting clears session/token while preserving lastfm_api_key.
    let status = perform_set_scrobble_enabled(&pool, "lastfm", false)
        .await
        .expect("disable");
    assert!(!status.lastfm.enabled);

    let status = perform_disconnect_lastfm(&pool)
        .await
        .expect("disconnect lastfm");
    assert!(!status.lastfm.session_configured);
    assert!(status.lastfm.api_key_configured);

    let status = perform_disconnect_listenbrainz(&pool)
        .await
        .expect("disconnect lb");
    assert!(!status.listenbrainz.token_configured);
}

#[tokio::test]
async fn listen_session_id_deduplicates_and_skips_ephemeral_or_uncounted() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;
    configure_listenbrainz(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Massive Attack",
        "Mezzanine",
        "Teardrop",
        330_000,
        "GBAAA9800123",
    )
    .await;

    // Duplicate enqueue for the same listen_session_id only inserts once per provider.
    let first = enqueue_scrobble_for_track(&pool, track_id, "sess-dup-1", 1_700_000_000)
        .await
        .expect("enqueue 1");
    assert_eq!(first, 2);

    let second = enqueue_scrobble_for_track(&pool, track_id, "sess-dup-1", 1_700_000_005)
        .await
        .expect("enqueue 2");
    assert_eq!(second, 0);

    // StillEphemeral and counted == false are skipped without inserting.
    handle_listen_credit_outcome(
        &pool,
        &PromotionOutcome::StillEphemeral {
            reason: "no metadata".to_string(),
        },
        "sess-ephemeral",
    )
    .await;
    handle_listen_credit_outcome(
        &pool,
        &PromotionOutcome::AlreadyLibrary {
            track_id,
            counted: false,
        },
        "sess-uncounted",
    )
    .await;

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scrobble_queue")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(total, 2);
}

#[tokio::test]
async fn offline_backoff_retries_and_flushes_when_recovered() {
    let pool = setup_db().await;
    configure_listenbrainz(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Aphex Twin",
        "Selected Ambient Works 85-92",
        "Xtal",
        294_000,
        "GBBPW9200001",
    )
    .await;

    let t0 = 1_700_001_000i64;
    enqueue_scrobble_for_track(&pool, track_id, "sess-offline-1", t0)
        .await
        .expect("enqueue");

    // 1st attempt: server returns 503 -> deferred with attempts=1 and backoff=30s.
    let server = spawn_scripted_http_server(vec![
        (
            "503 Service Unavailable".to_string(),
            r#"{"code":503,"error":"temporarily unavailable"}"#.to_string(),
        ),
        ("200 OK".to_string(), r#"{"status":"ok"}"#.to_string()),
    ])
    .await;

    let report1 = flush_scrobble_queue_with_endpoints(&pool, t0, None, Some(&server.base_url))
        .await
        .expect("flush 1");
    assert_eq!(report1.listenbrainz_sent, 0);
    assert_eq!(report1.listenbrainz_deferred, 1);

    let (attempts, next_retry_at): (i64, i64) = sqlx::query_as(
        "SELECT attempts, next_retry_at FROM scrobble_queue WHERE listen_session_id = 'sess-offline-1'",
    )
    .fetch_one(&pool)
    .await
    .expect("row");
    assert_eq!(attempts, 1);
    assert_eq!(next_retry_at, t0 + compute_backoff_secs(1));

    // Flushing before next_retry_at does not hit the server.
    let report_early =
        flush_scrobble_queue_with_endpoints(&pool, t0 + 10, None, Some(&server.base_url))
            .await
            .expect("early flush");
    assert_eq!(report_early.listenbrainz_sent, 0);
    assert_eq!(server.hit_count.load(Ordering::SeqCst), 1);

    // Flushing at next_retry_at succeeds and deletes the queued row.
    let report2 =
        flush_scrobble_queue_with_endpoints(&pool, next_retry_at, None, Some(&server.base_url))
            .await
            .expect("flush 2");
    assert_eq!(report2.listenbrainz_sent, 1);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scrobble_queue")
        .fetch_one(&pool)
        .await
        .expect("remaining");
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn lastfm_batch_size_is_capped_at_50_per_request() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Daft Punk",
        "Discovery",
        "Digital Love",
        301_000,
        "GBDUW0000059",
    )
    .await;

    let t0 = 1_700_010_000i64;
    for i in 0..55i64 {
        enqueue_scrobble_for_track(&pool, track_id, &format!("sess-batch-{}", i), t0 + i * 10)
            .await
            .expect("enqueue");
    }

    let server = spawn_scripted_http_server(vec![
        (
            "200 OK".to_string(),
            r#"{"scrobbles":{"@attr":{"accepted":50,"ignored":0}}}"#.to_string(),
        ),
        (
            "200 OK".to_string(),
            r#"{"scrobbles":{"@attr":{"accepted":5,"ignored":0}}}"#.to_string(),
        ),
    ])
    .await;

    let report =
        flush_scrobble_queue_with_endpoints(&pool, t0 + 1000, Some(&server.base_url), None)
            .await
            .expect("flush");
    assert_eq!(report.lastfm_sent, 55);
    assert_eq!(server.hit_count.load(Ordering::SeqCst), 2);

    let reqs = server.requests.lock().expect("reqs");
    assert!(reqs[0].contains("artist%5B49%5D=") || reqs[0].contains("artist[49]="));
    assert!(!reqs[0].contains("artist%5B50%5D=") && !reqs[0].contains("artist[50]="));
    assert!(reqs[1].contains("artist%5B4%5D=") || reqs[1].contains("artist[4]="));
    assert!(!reqs[1].contains("artist%5B5%5D=") && !reqs[1].contains("artist[5]="));
}

#[tokio::test]
async fn invalid_session_and_401_pause_retries_until_reauthentication() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;
    configure_listenbrainz(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Burial",
        "Untrue",
        "Archangel",
        238_000,
        "GBWUL0700002",
    )
    .await;
    let t0 = 1_700_020_000i64;
    enqueue_scrobble_for_track(&pool, track_id, "sess-auth-1", t0)
        .await
        .expect("enqueue");

    // Last.fm returns error code 9; ListenBrainz returns HTTP 401.
    let lfm_server = spawn_scripted_http_server(vec![
        (
            "200 OK".to_string(),
            r#"{"error":9,"message":"Invalid session key - Please re-authenticate"}"#.to_string(),
        ),
        (
            "200 OK".to_string(),
            r#"{"token":"tok_reauth"}"#.to_string(),
        ),
        (
            "200 OK".to_string(),
            r#"{"session":{"name":"reauthed_user","key":"new_sk_1234"}}"#.to_string(),
        ),
        (
            "200 OK".to_string(),
            r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#.to_string(),
        ),
    ])
    .await;

    let lb_server = spawn_scripted_http_server(vec![
        (
            "401 Unauthorized".to_string(),
            r#"{"code":401,"error":"Invalid token"}"#.to_string(),
        ),
        (
            "200 OK".to_string(),
            r#"{"code":200,"valid":true,"user_name":"lb_reauthed"}"#.to_string(),
        ),
        ("200 OK".to_string(), r#"{"status":"ok"}"#.to_string()),
    ])
    .await;

    let report1 = flush_scrobble_queue_with_endpoints(
        &pool,
        t0 + 10,
        Some(&lfm_server.base_url),
        Some(&lb_server.base_url),
    )
    .await
    .expect("flush 1");
    assert!(report1.lastfm_auth_paused);
    assert!(report1.listenbrainz_auth_paused);

    let status_paused = perform_get_scrobble_status(&pool).await.expect("status");
    assert!(status_paused.lastfm.auth_paused);
    assert!(status_paused.listenbrainz.auth_paused);
    assert_eq!(status_paused.lastfm.pending_count, 1);
    assert_eq!(status_paused.listenbrainz.pending_count, 1);

    // Subsequent flushes do NOT hit either server while auth is paused.
    let report_paused = flush_scrobble_queue_with_endpoints(
        &pool,
        t0 + 500,
        Some(&lfm_server.base_url),
        Some(&lb_server.base_url),
    )
    .await
    .expect("flush paused");
    assert_eq!(report_paused.total_sent(), 0);
    assert_eq!(lfm_server.hit_count.load(Ordering::SeqCst), 1);
    assert_eq!(lb_server.hit_count.load(Ordering::SeqCst), 1);

    // Re-authenticate both providers: auth_paused clears and queued rows resume flushing.
    let started = perform_start_lastfm_auth(&pool, Some(&lfm_server.base_url))
        .await
        .expect("start lastfm auth");
    assert_eq!(started.token, "tok_reauth");
    let status_lfm =
        perform_complete_lastfm_auth(&pool, &started.token, Some(&lfm_server.base_url))
            .await
            .expect("complete lastfm auth");
    assert!(!status_lfm.lastfm.auth_paused);
    assert_eq!(status_lfm.lastfm.username.as_deref(), Some("reauthed_user"));

    let status_lb = perform_validate_and_save_listenbrainz_token(
        &pool,
        "lb_new_valid_token_9999",
        Some(&lb_server.base_url),
    )
    .await
    .expect("validate lb token");
    assert!(!status_lb.listenbrainz.auth_paused);
    assert_eq!(
        status_lb.listenbrainz.username.as_deref(),
        Some("lb_reauthed")
    );

    let now_after_reauth = syncify_tauri_lib::services::scrobbler::now_unix_secs() + 10;
    let report_resumed = flush_scrobble_queue_with_endpoints(
        &pool,
        now_after_reauth,
        Some(&lfm_server.base_url),
        Some(&lb_server.base_url),
    )
    .await
    .expect("flush resumed");
    assert_eq!(report_resumed.lastfm_sent, 1);
    assert_eq!(report_resumed.listenbrainz_sent, 1);
}

#[tokio::test]
async fn now_playing_is_best_effort_and_never_enqueues_on_failure() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;
    configure_listenbrainz(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Four Tet",
        "There Is Love in You",
        "Love Cry",
        553_000,
        "GBDUW0900111",
    )
    .await;

    // Both servers fail with 500 — now-playing must not insert anything into scrobble_queue.
    let lfm_server = spawn_scripted_http_server(vec![(
        "500 Internal Server Error".to_string(),
        r#"{"error":16,"message":"Temporary failure"}"#.to_string(),
    )])
    .await;
    let lb_server = spawn_scripted_http_server(vec![(
        "500 Internal Server Error".to_string(),
        r#"{"code":500,"error":"boom"}"#.to_string(),
    )])
    .await;

    send_now_playing_for_target_with_endpoints(
        &pool,
        &StreamTarget::Library(track_id),
        Some(&lfm_server.base_url),
        Some(&lb_server.base_url),
    )
    .await;

    // Unresolved ephemeral provider item is skipped without hitting servers.
    send_now_playing_for_target_with_endpoints(
        &pool,
        &StreamTarget::Provider(ProviderStreamItem {
            entry_id: "nonexistent-ephemeral".to_string(),
            service_id: 1,
            service_track_id: "99999".to_string(),
        }),
        Some(&lfm_server.base_url),
        Some(&lb_server.base_url),
    )
    .await;

    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scrobble_queue")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(queued, 0);
    assert_eq!(lfm_server.hit_count.load(Ordering::SeqCst), 1);
    assert_eq!(lb_server.hit_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn manual_retry_rearms_backoff_and_clear_is_provider_scoped() {
    let pool = setup_db().await;
    configure_lastfm(&pool).await;
    configure_listenbrainz(&pool).await;

    let track_id = seed_library_track(
        &pool,
        "Burial",
        "Untrue",
        "Archangel",
        238_000,
        "GBKPL0700001",
    )
    .await;

    let now = syncify_tauri_lib::services::scrobbler::now_unix_secs();
    enqueue_scrobble_for_track(&pool, track_id, "sess-manual-1", now)
        .await
        .expect("enqueue");

    // Push both rows into future backoff so a normal flush would skip them.
    sqlx::query("UPDATE scrobble_queue SET attempts = 2, next_retry_at = ?")
        .bind(now + 3600)
        .execute(&pool)
        .await
        .expect("defer rows");

    let lfm_server = spawn_scripted_http_server(vec![(
        "200 OK".to_string(),
        r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#.to_string(),
    )])
    .await;

    // Retrying Last.fm re-arms & flushes Last.fm only; ListenBrainz remains queued.
    let after_retry = perform_retry_scrobble_queue(&pool, "lastfm", Some(&lfm_server.base_url))
        .await
        .expect("retry lastfm");
    assert_eq!(after_retry.lastfm.pending_count, 0);
    assert_eq!(after_retry.listenbrainz.pending_count, 1);
    assert_eq!(lfm_server.hit_count.load(Ordering::SeqCst), 1);

    // Clearing ListenBrainz removes its queued row and drops pending_count to 0.
    let after_clear = perform_clear_scrobble_queue(&pool, "listenbrainz")
        .await
        .expect("clear listenbrainz");
    assert_eq!(after_clear.listenbrainz.pending_count, 0);
    assert_eq!(after_clear.lastfm.pending_count, 0);

    // Unknown provider is rejected cleanly.
    assert!(perform_retry_scrobble_queue(&pool, "unknown", None)
        .await
        .is_err());
    assert!(perform_clear_scrobble_queue(&pool, "unknown")
        .await
        .is_err());
}
