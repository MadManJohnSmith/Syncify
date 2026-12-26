//! #739 — una pista sin fuente descargable se busca en el catálogo de los
//! servicios descargables (ISRC y después metadatos, por la puerta de
//! identidad) antes de declararse no descargable.
//!
//! Síntoma del dueño: un álbum que solo figuraba con Spotify (sin ISRC en la
//! biblioteca) acababa en «0 de 5 elegibles, 5 no downloadable source» aunque
//! Tidal lo tenía. Los servicios son servidores HTTP locales: sin red.

use sqlx::sqlite::SqlitePool;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    evaluate_track_preflight, perform_enqueue_tracks, DownloadPreflightStatus,
};
use syncify_tauri_lib::download::{
    resolve_download_plan, resolve_locked_track_source_id, DownloadIntent, ResolutionExclusions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Responder = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

async fn spawn_mock(responder: Responder) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let responder = responder.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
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
                log.lock().unwrap().push(target.clone());
                let (status, body) = responder(&target);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    (format!("http://{addr}"), requests)
}

/// Hit de Tidal con el esquema real de `/search/tracks`.
fn tidal_body(id: i64, title: &str, artist: &str, duration_s: i64, isrc: &str) -> String {
    serde_json::json!({
        "totalNumberOfItems": 1,
        "items": [{
            "id": id,
            "title": title,
            "duration": duration_s,
            "isrc": isrc,
            "audioQuality": "HI_RES_LOSSLESS",
            "mediaMetadata": {"tags": ["HIRES_LOSSLESS"]},
            "artist": {"id": 9, "name": artist},
            "album": {"id": 3, "title": "Some Album", "releaseDate": "2020-01-01",
                      "numberOfTracks": 5, "cover": null},
            "trackNumber": 1,
            "volumeNumber": 1
        }]
    })
    .to_string()
}

fn tidal_body_with_version(id: i64, title: &str, version: &str, artist: &str, secs: i64) -> String {
    let mut value: serde_json::Value =
        serde_json::from_str(&tidal_body(id, title, artist, secs, "X")).unwrap();
    value["items"][0]["version"] = serde_json::json!(version);
    value.to_string()
}

/// Hit de Qobuz con el esquema real de `/track/search`.
fn qobuz_body(id: i64, title: &str, artist: &str, duration_s: i64) -> String {
    serde_json::json!({
        "tracks": {"items": [{
            "id": id,
            "title": title,
            "duration": duration_s,
            "isrc": "QZ0000000001",
            "maximum_bit_depth": 24,
            "maximum_sampling_rate": 96.0,
            "performer": {"name": artist},
            "album": {"id": "alb-1", "title": "Some Album"}
        }]}
    })
    .to_string()
}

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
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

async fn fresh_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    for (id, name, download, quality) in [
        (1, "spotify", 0, "lossy"),
        (2, "qobuz", 1, "hires"),
        (3, "tidal", 1, "hires"),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(download)
        .bind(quality)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool
}

async fn add_account(db: &SqlitePool, service_id: i64, credentials: serde_json::Value) {
    let encrypted = syncify_tauri_lib::crypto::encrypt(&credentials.to_string()).unwrap();
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_invalid, credentials_json) \
         VALUES (?, 'test account', 'test@example.invalid', 1, 0, ?)",
    )
    .bind(service_id)
    .bind(encrypted)
    .execute(db)
    .await
    .unwrap();
}

async fn add_tidal_account(db: &SqlitePool) {
    add_account(
        db,
        3,
        serde_json::json!({"access_token": "t", "user_id": "7", "country_code": "US"}),
    )
    .await;
}

async fn add_qobuz_account(db: &SqlitePool) {
    add_account(
        db,
        2,
        serde_json::json!({"user_auth_token": "qobuz-test-token-0123456789"}),
    )
    .await;
}

async fn set_priority(db: &SqlitePool, service: &str, priority: i64) {
    sqlx::query(
        "INSERT INTO service_preferences (service_name, priority) VALUES (?, ?) \
         ON CONFLICT(service_name) DO UPDATE SET priority = excluded.priority",
    )
    .bind(service)
    .bind(priority)
    .execute(db)
    .await
    .unwrap();
}

/// Pista que solo conoce Spotify y no tiene ISRC: el caso del álbum del dueño.
async fn spotify_only_track(db: &SqlitePool, title: &str, artist: &str, duration_ms: i64) -> i64 {
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM artists WHERE name = ?")
        .bind(artist)
        .fetch_optional(db)
        .await
        .unwrap();
    let artist_id: i64 = match existing {
        Some(id) => id,
        None => sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
            .bind(artist)
            .fetch_one(db)
            .await
            .unwrap(),
    };
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Some Album') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(duration_ms)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 1, ?, 1)",
    )
    .bind(track_id)
    .bind(format!("sp_{track_id}"))
    .execute(db)
    .await
    .unwrap();
    track_id
}

async fn source_of(db: &SqlitePool, track_id: i64, service: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND s.name = ?",
    )
    .bind(track_id)
    .bind(service)
    .fetch_optional(db)
    .await
    .unwrap()
}

fn init_crypto() {
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
}

/// Sin ISRC, el catálogo de Tidal se busca por metadatos y la fuente se guarda.
#[tokio::test]
async fn a_track_without_isrc_is_found_by_metadata() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();
    let (base, requests) = spawn_mock(Arc::new(|target: &str| {
        assert!(
            target.starts_with("/search/tracks"),
            "text search, got {target}"
        );
        // 3 s más larga que la pista de la biblioteca: la misma toma.
        (
            200,
            tidal_body(777, "Ego Death", "Hayley Williams", 134, "US0000000001"),
        )
    }))
    .await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let track = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;

    let result = evaluate_track_preflight(&db, track, None, None, false, true)
        .await
        .unwrap();

    assert!(result.is_eligible, "{:?}: {}", result.status, result.reason);
    assert_eq!(result.resolved_service_name.as_deref(), Some("tidal"));
    assert_eq!(result.resolved_service_track_id.as_deref(), Some("777"));
    assert_eq!(source_of(&db, track, "tidal").await.as_deref(), Some("777"));
    assert_eq!(requests.lock().unwrap().len(), 1);
}

/// El catálogo no es la verdad: otra toma (duración distinta) o una versión
/// «Live» no pasan la puerta de identidad y la pista sigue sin fuente.
#[tokio::test]
async fn a_metadata_hit_that_is_another_recording_is_not_locked() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();

    for body in [
        tidal_body(778, "Ego Death", "Hayley Williams", 160, "US0000000002"),
        tidal_body_with_version(779, "Ego Death", "Live", "Hayley Williams", 131),
        tidal_body(780, "Ego Death", "Somebody Else", 131, "US0000000003"),
    ] {
        let (base, _requests) = spawn_mock(Arc::new(move |_| (200, body.clone()))).await;
        let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

        let db = fresh_db().await;
        add_tidal_account(&db).await;
        let track = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;

        let result = evaluate_track_preflight(&db, track, None, None, false, true)
            .await
            .unwrap();

        assert!(
            !result.is_eligible,
            "{:?}: {}",
            result.status, result.reason
        );
        assert_eq!(result.status, DownloadPreflightStatus::NoDownloadProvider);
        assert_eq!(source_of(&db, track, "tidal").await, None);
    }
}

/// Se respeta el orden de prioridad de descarga configurado.
#[tokio::test]
async fn the_configured_download_priority_decides_which_catalogue_answers() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();

    let (tidal, tidal_requests) = spawn_mock(Arc::new(|_| {
        (
            200,
            tidal_body(777, "Ego Death", "Hayley Williams", 131, "US0000000001"),
        )
    }))
    .await;
    let (qobuz, qobuz_requests) = spawn_mock(Arc::new(|_| {
        (200, qobuz_body(555, "Ego Death", "Hayley Williams", 131))
    }))
    .await;
    let _tidal = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &tidal);
    let _qobuz = EnvGuard::set(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &qobuz,
    );

    for (first, expected_service, expected_id) in
        [("qobuz", "qobuz", "555"), ("tidal", "tidal", "777")]
    {
        let db = fresh_db().await;
        add_tidal_account(&db).await;
        add_qobuz_account(&db).await;
        set_priority(&db, first, 1).await;
        set_priority(&db, if first == "qobuz" { "tidal" } else { "qobuz" }, 2).await;
        let track = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;
        tidal_requests.lock().unwrap().clear();
        qobuz_requests.lock().unwrap().clear();

        let result = evaluate_track_preflight(&db, track, None, None, false, true)
            .await
            .unwrap();

        assert_eq!(
            result.resolved_service_name.as_deref(),
            Some(expected_service)
        );
        assert_eq!(
            result.resolved_service_track_id.as_deref(),
            Some(expected_id)
        );
        let (asked_second, name) = if first == "qobuz" {
            (tidal_requests.lock().unwrap().len(), "tidal")
        } else {
            (qobuz_requests.lock().unwrap().len(), "qobuz")
        };
        assert_eq!(
            asked_second, 0,
            "{name} no debía consultarse tras un acierto"
        );
    }
}

/// `track_sources` guarda un solo track por elemento del proveedor. Si la
/// misma grabación ya es la fuente de otra fila de la biblioteca (edición
/// duplicada), la pista la toma prestada y no se la quita a su dueña.
#[tokio::test]
async fn a_source_owned_by_the_same_recording_is_borrowed_not_stolen() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();
    let (base, _requests) = spawn_mock(Arc::new(|_| {
        (
            200,
            tidal_body(777, "Ego Death", "Hayley Williams", 131, "US0000000001"),
        )
    }))
    .await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let owner = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 3, '777', 1)",
    )
    .bind(owner)
    .execute(&db)
    .await
    .unwrap();
    let duplicate = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_500).await;

    let result = evaluate_track_preflight(&db, duplicate, None, None, false, true)
        .await
        .unwrap();

    assert!(result.is_eligible, "{:?}: {}", result.status, result.reason);
    assert_eq!(result.resolved_service_track_id.as_deref(), Some("777"));
    assert_eq!(source_of(&db, owner, "tidal").await.as_deref(), Some("777"));
    assert_eq!(source_of(&db, duplicate, "tidal").await, None);
}

/// Una fuente que otra pista tiene y que NO es la misma grabación no se presta.
#[tokio::test]
async fn a_source_owned_by_a_different_recording_is_never_borrowed() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();
    let (base, _requests) = spawn_mock(Arc::new(|_| {
        (
            200,
            tidal_body(777, "Ego Death", "Hayley Williams", 131, "US0000000001"),
        )
    }))
    .await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let owner = spotify_only_track(&db, "Ego Death (Live)", "Hayley Williams", 190_000).await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 3, '777', 1)",
    )
    .bind(owner)
    .execute(&db)
    .await
    .unwrap();
    let other = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;

    let result = evaluate_track_preflight(&db, other, None, None, false, true)
        .await
        .unwrap();

    assert!(
        !result.is_eligible,
        "{:?}: {}",
        result.status, result.reason
    );
    assert_eq!(source_of(&db, owner, "tidal").await.as_deref(), Some("777"));
    assert_eq!(source_of(&db, other, "tidal").await, None);
}

/// El caso real: el álbum existe dos veces en la biblioteca (una fila solo de
/// Spotify, sin ISRC, y otra con fuente de Qobuz). La fila sin fuente se
/// encola con la edición prestada y el resolver la sabe descargar.
#[tokio::test]
async fn a_borrowed_source_is_queued_and_resolves_to_a_download_plan() {
    let _env = ENV_LOCK.lock().await;
    init_crypto();
    let (base, _requests) = spawn_mock(Arc::new(|_| {
        (
            200,
            tidal_body(777, "Ego Death", "Hayley Williams", 131, "US0000000001"),
        )
    }))
    .await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let owner = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_000).await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) VALUES (?, 3, '777', 'FLAC', 1)",
    )
    .bind(owner)
    .execute(&db)
    .await
    .unwrap();
    let duplicate = spotify_only_track(&db, "Ego Death", "Hayley Williams", 131_500).await;

    let response = perform_enqueue_tracks(
        &db,
        vec![duplicate],
        None,
        None,
        None,
        None,
        Some(true),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(response.enqueued, 1, "{:?}", response.skip_reasons);

    let (service, service_track_id): (String, String) = sqlx::query_as(
        "SELECT service_name, service_track_id FROM download_queue WHERE track_id = ?",
    )
    .bind(duplicate)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        (service.as_str(), service_track_id.as_str()),
        ("tidal", "777")
    );

    let locked =
        resolve_locked_track_source_id(&db, duplicate, Some(&service), Some(&service_track_id))
            .await;
    assert!(locked.is_some(), "la edición prestada debe poder fijarse");
    let plan = resolve_download_plan(
        &db,
        &DownloadIntent {
            canonical_track_id: duplicate,
            locked_track_source_id: locked,
            ..Default::default()
        },
        &ResolutionExclusions::default(),
    )
    .await
    .expect("plan");
    assert_eq!(plan.canonical_track_id, duplicate);
    assert_eq!(
        plan.primary().map(|c| c.service_track_id.as_str()),
        Some("777")
    );
}

/// S-04: con Qobuz apagado, la búsqueda en vivo no se queda en su acierto:
/// pregunta a Tidal y el preflight propone Tidal.
#[tokio::test]
async fn a_switched_off_service_does_not_shadow_an_enabled_one() {
    let _lock = ENV_LOCK.lock().await;
    init_crypto();
    let db = fresh_db().await;
    add_qobuz_account(&db).await;
    add_tidal_account(&db).await;
    set_priority(&db, "qobuz", 1).await;
    set_priority(&db, "tidal", 2).await;
    let track = spotify_only_track(&db, "Midnight Drive", "The Ciphers", 200_000).await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_disabled_services', 'qobuz')")
        .execute(&db)
        .await
        .unwrap();

    let (qobuz_url, qobuz_requests) = spawn_mock(Arc::new(|_: &str| {
        (200, qobuz_body(501, "Midnight Drive", "The Ciphers", 200))
    }))
    .await;
    let (tidal_url, _) = spawn_mock(Arc::new(|_: &str| {
        (
            200,
            tidal_body(601, "Midnight Drive", "The Ciphers", 200, "QZ0000000002"),
        )
    }))
    .await;
    let _qobuz = EnvGuard::set(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &qobuz_url,
    );
    let _tidal = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &tidal_url);

    let preflight = evaluate_track_preflight(&db, track, None, None, false, true)
        .await
        .unwrap();

    assert!(preflight.is_eligible, "{}", preflight.reason);
    assert_eq!(preflight.resolved_service_name.as_deref(), Some("tidal"));
    assert!(qobuz_requests.lock().unwrap().is_empty());
}

/// S-04: una fuente local de un servicio apagado no está «lista».
#[tokio::test]
async fn preflight_does_not_report_a_switched_off_source_as_ready() {
    let _lock = ENV_LOCK.lock().await;
    init_crypto();
    let db = fresh_db().await;
    add_qobuz_account(&db).await;
    let track = spotify_only_track(&db, "Midnight Drive", "The Ciphers", 200_000).await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
         VALUES (?, 2, '501', 'FLAC', 1)",
    )
    .bind(track)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_disabled_services', 'qobuz')")
        .execute(&db)
        .await
        .unwrap();

    let preflight = evaluate_track_preflight(&db, track, None, None, false, true)
        .await
        .unwrap();

    assert_eq!(
        preflight.status,
        DownloadPreflightStatus::NoDownloadProvider
    );
    assert!(
        preflight.reason.contains("turned off"),
        "{}",
        preflight.reason
    );
}
