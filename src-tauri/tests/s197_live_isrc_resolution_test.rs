//! S197 regression tests — live ISRC resolution as last resort in
//! `evaluate_track_preflight` (integration level).
//!
//! Owner symptom: Spotify-origin tracks with an ISRC but no local Qobuz/Tidal
//! mapping were classified `NoDownloadProvider` even though a connected Tidal
//! account could have resolved them live. S197 wires a final-resolution round:
//! before the default verdict, the pipeline queries connected providers by ISRC
//! (Tidal first, then Qobuz), persists the best identity-agreeing hit into
//! `track_sources` (same INSERT shape as the import paths) and re-runs the
//! untouched preflight. When the catalogue serves several hits under one ISRC,
//! a hit contradicted by BOTH title and duration is never locked (bug #607).
//!
//! Coverage here follows the S187 mock-HTTP pattern (`TcpListener` + injectable
//! base URL). The injection seam is the `SYNCIFY_S197_TIDAL_BASE_URL` env var
//! read only by the S197 helper in `commands/queue.rs`. QobuzClient exposes no
//! base-url override, so per spec the automated HTTP path covers the Tidal leg;
//! the pure decision helpers used on both legs are unit-tested directly.

use sqlx::sqlite::SqlitePool;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    evaluate_track_preflight, s197_pick_identity_hit, DownloadPreflightStatus,
};
use syncify_tauri_lib::download::identity::IdentityCandidate;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Responder = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// Spawn a local mock Tidal server; returns (base_url, request log).
/// Copied from tidal_s187_import_pagination_test.rs.
async fn spawn_mock_tidal(responder: Responder) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let reqs = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let responder = responder.clone();
            let reqs = reqs.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let request_line = raw.lines().next().unwrap_or("");
                let target = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                reqs.lock().unwrap().push(target.clone());
                let (status, body) = responder(&target);
                let reason = match status {
                    200 => "OK",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    reason,
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    (format!("http://{}", addr), requests)
}

fn split_target(target: &str) -> (&str, &str) {
    match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k == key {
            Some(v.to_string())
        } else {
            None
        }
    })
}

/// `/v1/tracks?isrc=` response whose single hit carries `queried_isrc` as its
/// own ISRC. Real shape: `items` at the root, not under `tracks` (#543).
fn s197_hit_body(queried_isrc: &str) -> String {
    serde_json::json!({
            "totalNumberOfItems": 1,
            "items": [{
                "id": 4242,
                "title": "S197 Live Hit",
                "duration": 210,
                "isrc": queried_isrc,
                "audioQuality": "LOSSLESS",
                "artist": {"id": 9, "name": "S197 Artist"},
                "album": {
                    "id": 3,
                    "title": "S197 Album",
                    "releaseDate": "2021-01-01",
                    "numberOfTracks": 10,
                    "cover": null
                },
                "trackNumber": 1,
                "volumeNumber": 1
            }]
    })
    .to_string()
}

/// Search response with TWO hits sharing the queried ISRC — the observed
/// catalogue duplication (one ISRC labelled on two different recordings, queue
/// bug #607: Mozez "Run River" 463 s and Mang Dynasty "After Dark" 367 s).
/// The contradicted hit is catalogue-first on purpose: the legacy code locked
/// the first hit unconditionally before any identity check existed.
fn s197_duplicate_isrc_body(queried_isrc: &str, contradicted_only: bool) -> String {
    let mut items = vec![serde_json::json!({
        "id": 49272100,
        "title": "Run River",
        "duration": 463,
        "isrc": queried_isrc,
        "audioQuality": "LOSSLESS",
        "artist": {"id": 9, "name": "Mozez"},
        "album": {
            "id": 3,
            "title": "Run River",
            "releaseDate": "2012-05-01",
            "numberOfTracks": 10,
            "cover": null
        },
        "trackNumber": 1,
        "volumeNumber": 1
    })];
    if !contradicted_only {
        items.push(serde_json::json!({
            "id": 362915406,
            "title": "After Dark",
            "duration": 367,
            "isrc": queried_isrc,
            "audioQuality": "LOSSLESS",
            "artist": {"id": 10, "name": "Mang Dynasty"},
            "album": {
                "id": 4,
                "title": "After Dark",
                "releaseDate": "2015-01-01",
                "numberOfTracks": 12,
                "cover": null
            },
            "trackNumber": 2,
            "volumeNumber": 1
        }));
    }
    serde_json::json!({
        "totalNumberOfItems": items.len(),
        "items": items
    })
    .to_string()
}

async fn fresh_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Idempotent service seed (mirrors ambiguous_source_dedupe_test.rs).
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    pool
}

/// A Spotify-origin track carrying an ISRC and no downloadable source yet —
/// exactly the owner scenario this sprint fixes.
async fn insert_spotify_origin_track(db: &SqlitePool, isrc: &str) -> i64 {
    let _artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('S197 Artist') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('S197 Album') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('S197 Track', ?, ?) RETURNING id",
    )
    .bind(album_id)
    .bind(isrc)
    .fetch_one(db)
    .await
    .unwrap();

    sqlx::query("INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 1, ?, 1)")
        .bind(track_id)
        .bind(format!("sp_{}", track_id))
        .execute(db)
        .await
        .unwrap();

    track_id
}

/// Spotify-origin track whose canonical identity (title + duration) can
/// disambiguate duplicate-ISRC provider hits (bug #607 scenario).
async fn insert_spotify_origin_track_with_identity(
    db: &SqlitePool,
    isrc: &str,
    title: &str,
    duration_ms: i64,
) -> i64 {
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title) VALUES ('S197 Duplicate Album') RETURNING id",
    )
    .fetch_one(db)
    .await
    .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc, duration_ms) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(isrc)
    .bind(duration_ms)
    .fetch_one(db)
    .await
    .unwrap();

    sqlx::query("INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 1, ?, 1)")
        .bind(track_id)
        .bind(format!("sp_{}", track_id))
        .execute(db)
        .await
        .unwrap();

    track_id
}

/// Active Tidal account whose encrypted credentials decrypt via the test crypto
/// key — required so `load_service_credentials` yields a usable client.
async fn insert_active_tidal_account(db: &SqlitePool) {
    let creds = serde_json::json!({
        "access_token": "s197-test-token",
        "user_id": "7",
        "country_code": "US"
    });
    let encrypted = syncify_tauri_lib::crypto::encrypt(&creds.to_string()).unwrap();
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_invalid, credentials_json) VALUES (3, 'S197 Tidal User', 's197@tidal.com', 1, 0, ?)",
    )
    .bind(encrypted)
    .execute(db)
    .await
    .unwrap();
}

async fn tidal_row_for_track(db: &SqlitePool, track_id: i64) -> Option<(String, Option<i64>, i64)> {
    sqlx::query_as(
        "SELECT ts.service_track_id, ts.bit_depth, ts.available FROM track_sources ts \
         JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND LOWER(s.name) = 'tidal'",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .unwrap()
}

async fn tidal_row_count(db: &SqlitePool, track_id: i64) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_sources ts JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND LOWER(s.name) = 'tidal'",
    )
    .bind(track_id)
    .fetch_one(db)
    .await
    .unwrap()
}

/// La base-url de S197 es una variable de entorno de proceso: un Mutex de
/// proceso serializa a los tests y un guard la restaura al terminar.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }

    fn remove(key: &'static str) -> Self {
        let previous = std::env::var_os(key);
        std::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

/// (i) ISRC hit → row persisted in track_sources + preflight eligible.
#[tokio::test]
async fn s197_hit_persists_tidal_source_and_upgrades_preflight() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";

    let hit_responder: Responder = Arc::new(|target: &str| {
        assert!(
            split_target(target).0.ends_with("/tracks")
                && !split_target(target).0.ends_with("/search/tracks"),
            "the ISRC lookup must use the catalogue filter, got {}",
            target
        );
        // Echo the looked-up ISRC as the hit's own ISRC (exact identity match).
        let queried = query_param(split_target(target).1, "isrc").unwrap_or_default();
        (200, s197_hit_body(&queried))
    });
    let (base_hit, requests_hit) = spawn_mock_tidal(hit_responder).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base_hit);

    let db_hit = fresh_db().await;
    insert_active_tidal_account(&db_hit).await;
    let tid_hit = insert_spotify_origin_track(&db_hit, ISRC).await;

    let pf_hit = evaluate_track_preflight(&db_hit, tid_hit, None, None, false, true)
        .await
        .expect("preflight must not error");

    assert_eq!(
        pf_hit.status,
        DownloadPreflightStatus::ReadyExactSource,
        "live hit must upgrade the verdict to eligible (got {:?}: {})",
        pf_hit.status,
        pf_hit.reason
    );
    assert!(pf_hit.is_eligible);
    assert_eq!(pf_hit.resolved_service_name.as_deref(), Some("tidal"));
    assert_eq!(pf_hit.resolved_service_track_id.as_deref(), Some("4242"));

    let (stid, bit_depth, available) = tidal_row_for_track(&db_hit, tid_hit)
        .await
        .expect("hit must be persisted");
    assert_eq!(stid, "4242");
    // LOSSLESS maps to 16/44.1 exactly like the Tidal import paths.
    assert_eq!(bit_depth, Some(16));
    assert_eq!(available, 1);
    assert!(
        !requests_hit.lock().unwrap().is_empty(),
        "provider was consulted"
    );
    drop(db_hit);
}

/// (i-bis) duplicate ISRC: nunca se bloquea el hit contradictorio (#607).
#[tokio::test]
async fn s197_duplicate_isrc_locks_only_the_agreeing_hit() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";

    let dup_responder: Responder = Arc::new(|target: &str| {
        let queried = query_param(split_target(target).1, "isrc").unwrap_or_default();
        (200, s197_duplicate_isrc_body(&queried, false))
    });
    let (base_dup, requests_dup) = spawn_mock_tidal(dup_responder).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base_dup);

    let db_dup = fresh_db().await;
    insert_active_tidal_account(&db_dup).await;
    let tid_dup =
        insert_spotify_origin_track_with_identity(&db_dup, ISRC, "After Dark - Dub Mix", 367_827)
            .await;

    let pf_dup = evaluate_track_preflight(&db_dup, tid_dup, None, None, false, true)
        .await
        .expect("preflight must not error on duplicate-ISRC hits");

    assert_eq!(
        pf_dup.status,
        DownloadPreflightStatus::ReadyExactSource,
        "the agreeing hit must be locked and upgrade the verdict (got {:?}: {})",
        pf_dup.status,
        pf_dup.reason
    );
    assert_eq!(
        pf_dup.resolved_service_track_id.as_deref(),
        Some("362915406"),
        "only the catalogue hit agreeing with the canonical identity may be locked"
    );
    let (stid_dup, _, available_dup) = tidal_row_for_track(&db_dup, tid_dup)
        .await
        .expect("verified hit must be persisted");
    assert_eq!(stid_dup, "362915406");
    assert_eq!(available_dup, 1);
    assert!(!requests_dup.lock().unwrap().is_empty());
    drop(db_dup);
}

/// #578: un ISRC puede estar en más copias del catálogo de las que caben en una
/// página. Antes se leía solo la primera (300) y la copia que concuerda, en la
/// segunda página, no llegaba al selector. Una página corta termina.
#[tokio::test]
async fn s197_isrc_copies_beyond_the_first_page_reach_the_selector() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";
    const FIRST_PAGE: i64 = 300;

    let paged_responder: Responder = Arc::new(|target: &str| {
        let query = split_target(target).1;
        let queried = query_param(query, "isrc").unwrap_or_default();
        let offset: i64 = query_param(query, "offset")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let contradicted = |id: i64| {
            serde_json::json!({
                "id": 49_000_000 + id,
                "title": "Run River",
                "duration": 463,
                "isrc": queried,
                "audioQuality": "LOSSLESS",
                "artist": {"id": 9, "name": "Mozez"},
                "album": {"id": 1000 + id, "title": format!("Compilation {id}"),
                          "releaseDate": "2012-05-01", "numberOfTracks": 10, "cover": null},
                "trackNumber": 1,
                "volumeNumber": 1
            })
        };
        let items: Vec<serde_json::Value> = if offset == 0 {
            (0..FIRST_PAGE).map(contradicted).collect()
        } else if offset == FIRST_PAGE {
            vec![serde_json::json!({
                "id": 362915406,
                "title": "After Dark",
                "duration": 367,
                "isrc": queried,
                "audioQuality": "LOSSLESS",
                "artist": {"id": 10, "name": "Mang Dynasty"},
                "album": {"id": 4, "title": "After Dark", "releaseDate": "2015-01-01",
                          "numberOfTracks": 12, "cover": null},
                "trackNumber": 2,
                "volumeNumber": 1
            })]
        } else {
            Vec::new()
        };
        let body = serde_json::json!({
            "limit": FIRST_PAGE,
            "offset": offset,
            "totalNumberOfItems": FIRST_PAGE + 1,
            "items": items
        });
        (200, body.to_string())
    });
    let (base, requests) = spawn_mock_tidal(paged_responder).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    insert_active_tidal_account(&db).await;
    let tid =
        insert_spotify_origin_track_with_identity(&db, ISRC, "After Dark - Dub Mix", 367_827).await;

    let pf = evaluate_track_preflight(&db, tid, None, None, false, true)
        .await
        .expect("preflight must not error on a paged ISRC lookup");

    assert_eq!(
        pf.resolved_service_track_id.as_deref(),
        Some("362915406"),
        "the agreeing copy on the second page must be locked (got {:?}: {})",
        pf.status,
        pf.reason
    );
    let offsets: Vec<i64> = requests
        .lock()
        .unwrap()
        .iter()
        .filter(|t| split_target(t).0.ends_with("/tracks"))
        .map(|t| {
            query_param(split_target(t).1, "offset")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        })
        .collect();
    assert_eq!(
        offsets,
        vec![0, FIRST_PAGE],
        "a full page asks for the next one; the short page ends the walk"
    );
    drop(db);
}

/// (i-ter) todos los hits del mismo ISRC contradicen: no se bloquea ninguno.
#[tokio::test]
async fn s197_every_contradicted_hit_locks_nothing() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";

    let allwrong_responder: Responder = Arc::new(|target: &str| {
        let queried = query_param(split_target(target).1, "isrc").unwrap_or_default();
        (200, s197_duplicate_isrc_body(&queried, true))
    });
    let (base_allwrong, requests_allwrong) = spawn_mock_tidal(allwrong_responder).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base_allwrong);

    let db_allwrong = fresh_db().await;
    insert_active_tidal_account(&db_allwrong).await;
    let tid_allwrong = insert_spotify_origin_track_with_identity(
        &db_allwrong,
        ISRC,
        "After Dark - Dub Mix",
        367_827,
    )
    .await;

    let pf_allwrong = evaluate_track_preflight(&db_allwrong, tid_allwrong, None, None, false, true)
        .await
        .expect("preflight must not error when every hit contradicts");

    assert_eq!(
        pf_allwrong.status,
        DownloadPreflightStatus::NoDownloadProvider,
        "no source is preferable to a provably wrong one (got {:?}: {})",
        pf_allwrong.status,
        pf_allwrong.reason
    );
    assert!(!pf_allwrong.is_eligible);
    assert_eq!(
        tidal_row_count(&db_allwrong, tid_allwrong).await,
        0,
        "a contradicted hit must never be persisted"
    );
    assert_eq!(
        requests_allwrong.lock().unwrap().len(),
        1,
        "exactly one Tidal search attempt (Qobuz skipped: no session)"
    );
    drop(db_allwrong);
}

/// (ii) miss en Tidal (y Qobuz ausente): veredicto por defecto y cero filas.
#[tokio::test]
async fn s197_double_miss_keeps_the_default_verdict() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";

    let miss_responder: Responder = Arc::new(|_target: &str| {
        (
            200,
            serde_json::json!({"totalNumberOfItems": 0, "items": []}).to_string(),
        )
    });
    let (base_miss, requests_miss) = spawn_mock_tidal(miss_responder).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base_miss);

    let db_miss = fresh_db().await;
    insert_active_tidal_account(&db_miss).await;
    let tid_miss = insert_spotify_origin_track(&db_miss, ISRC).await;

    let pf_miss = evaluate_track_preflight(&db_miss, tid_miss, None, None, false, true)
        .await
        .expect("preflight must not error on a miss");

    assert_eq!(
        pf_miss.status,
        DownloadPreflightStatus::NoDownloadProvider,
        "double miss keeps the historical default (got {:?})",
        pf_miss.status
    );
    assert!(!pf_miss.is_eligible);
    assert_eq!(
        tidal_row_count(&db_miss, tid_miss).await,
        0,
        "no rows may be inserted on a miss"
    );
    assert_eq!(
        requests_miss.lock().unwrap().len(),
        1,
        "exactly one Tidal search attempt (Qobuz skipped: no session)"
    );
    drop(db_miss);
}

/// (iii) sin sesión activa: se salta en silencio, cero llamadas al proveedor.
#[tokio::test]
async fn s197_no_active_session_skips_silently() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    const ISRC: &str = "US1977700001";

    let _base = EnvGuard::remove("SYNCIFY_S197_TIDAL_BASE_URL");
    let (base_idle, requests_idle) = spawn_mock_tidal(Arc::new(|_| (200, "{}".to_string()))).await;
    let _ = base_idle; // env var intentionally NOT pointed at it

    let db_nosess = fresh_db().await;
    let tid_nosess = insert_spotify_origin_track(&db_nosess, ISRC).await;

    let pf_nosess = evaluate_track_preflight(&db_nosess, tid_nosess, None, None, false, true)
        .await
        .expect("missing sessions must skip silently, never error");

    assert_eq!(
        pf_nosess.status,
        DownloadPreflightStatus::NoDownloadProvider,
        "no session ⇒ historical behavior fully intact"
    );
    assert!(!pf_nosess.is_eligible);
    assert_eq!(tidal_row_count(&db_nosess, tid_nosess).await, 0);
    assert_eq!(
        requests_idle.lock().unwrap().len(),
        0,
        "no HTTP call may happen without an active account"
    );
}

/// Pure selector over same-ISRC catalogue hits, shared by both S197 legs: a hit
/// the provider metadata contradicts on BOTH title and duration is never
/// pickable; with no contradiction the best evidence wins and ties keep
/// catalogue order (back-compat for duration-less tracks).
#[test]
fn s197_identity_pick_never_locks_a_contradicted_hit() {
    let expected = IdentityCandidate::new("After Dark - Dub Mix", "Mang Dynasty", 367_827);

    // #607: the wrong recording is catalogue-first (Mozez "Run River", 463 s);
    // the agreeing hit must win regardless of order.
    let wrong = IdentityCandidate::new("Run River", "Mozez", 463_000);
    let right = IdentityCandidate::new("After Dark", "Mang Dynasty", 367_000);
    assert_eq!(
        s197_pick_identity_hit(&expected, &[wrong.clone(), right.clone()]),
        Some(1)
    );
    assert_eq!(
        s197_pick_identity_hit(&expected, &[right, wrong.clone()]),
        Some(0)
    );

    // Every candidate contradicted → None (no source over a wrong source).
    assert_eq!(s197_pick_identity_hit(&expected, &[wrong]), None);

    // #256: re-release under a different title with the same duration is NOT a
    // contradiction and must stay lockable.
    let rereleased = IdentityCandidate::new("FUNK BAD DO BAD", "DJ VTTT77", 105_417);
    let original = IdentityCandidate::new("41421421412", "MiracVR", 105_460);
    assert_eq!(s197_pick_identity_hit(&original, &[rereleased]), Some(0));

    // Unknown canonical duration ⇒ no second axis ⇒ legacy first-hit order.
    let unknown = IdentityCandidate::new("Whatever", "Someone", 0);
    assert_eq!(
        s197_pick_identity_hit(
            &unknown,
            &[
                IdentityCandidate::new("First", "A", 210_000),
                IdentityCandidate::new("Second", "B", 100_000),
            ]
        ),
        Some(0)
    );
}
