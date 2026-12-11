//! #664 / ED-03 (ADR-0003): qué edición se fija cuando una fuente se descubre
//! en el catálogo de un proveedor. Los servicios son servidores HTTP locales.

use sqlx::sqlite::SqlitePool;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::evaluate_track_preflight;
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

/// Una copia de «Number 1» en un release concreto del catálogo de Tidal.
fn copy(id: i64, album: &str, album_artist: &str, album_type: Option<&str>) -> serde_json::Value {
    let mut value = serde_json::json!({
        "id": id,
        "title": "Number 1",
        "duration": 203,
        "isrc": "GBAAA0500001",
        "audioQuality": "LOSSLESS",
        "artist": {"id": 9, "name": "Goldfrapp"},
        "album": {"id": id + 1000, "title": album,
                  "artist": {"id": 9, "name": album_artist}},
        "trackNumber": 1,
        "volumeNumber": 1
    });
    if let Some(kind) = album_type {
        value["album"]["type"] = serde_json::json!(kind);
    }
    value
}

fn page(items: Vec<serde_json::Value>) -> String {
    serde_json::json!({"totalNumberOfItems": items.len(), "items": items}).to_string()
}

/// Pista de Spotify con ISRC cuyo álbum de biblioteca es `Supernature`.
async fn library_track(db: &SqlitePool) -> i64 {
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Goldfrapp') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Supernature') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc) \
         VALUES ('Number 1', ?, 203000, 'GBAAA0500001') RETURNING id",
    )
    .bind(album_id)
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
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) \
         VALUES (?, 1, ?, 1)",
    )
    .bind(track_id)
    .bind(format!("sp_{track_id}"))
    .execute(db)
    .await
    .unwrap();
    track_id
}

/// Resuelve la pista contra un Tidal que ofrece `copies` y devuelve el ítem fijado.
async fn locked_item(copies: Vec<serde_json::Value>) -> Option<String> {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    let body = page(copies);
    let (base, _requests) = spawn_mock(Arc::new(move |_: &str| (200, body.clone()))).await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let track = library_track(&db).await;
    evaluate_track_preflight(&db, track, None, None, false, true)
        .await
        .unwrap()
        .resolved_service_track_id
}

#[tokio::test]
async fn the_copy_on_the_library_album_wins_over_a_compilation_listed_first() {
    let locked = locked_item(vec![
        copy(1, "Now 62", "Various Artists", Some("COMPILATION")),
        copy(2, "Supernature", "Goldfrapp", Some("ALBUM")),
    ])
    .await;
    assert_eq!(locked.as_deref(), Some("2"));
}

/// La única copia está en una recopilación ajena al álbum de la biblioteca: no
/// se descarga sola (la caracterización previa la fijaba).
#[tokio::test]
async fn a_lone_compilation_of_another_release_is_not_locked() {
    let locked = locked_item(vec![copy(
        1,
        "Now 62",
        "Various Artists",
        Some("COMPILATION"),
    )])
    .await;
    assert_eq!(locked, None);
}

/// Sin el álbum de la biblioteca, un single se prefiere a la recopilación
/// aunque el catálogo la liste antes.
#[tokio::test]
async fn without_the_library_album_a_single_beats_a_compilation() {
    let locked = locked_item(vec![
        copy(1, "Now 62", "Various Artists", Some("COMPILATION")),
        copy(2, "Number 1", "Goldfrapp", Some("SINGLE")),
    ])
    .await;
    assert_eq!(locked.as_deref(), Some("2"));
}

/// La búsqueda de pistas de Tidal no dice qué release es: se consulta el álbum.
#[tokio::test]
async fn an_unlabelled_compilation_is_identified_by_looking_up_its_album() {
    let _env = ENV_LOCK.lock().await;
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    let mut listing = copy(1, "Now 62", "Various Artists", None);
    listing["album"] = serde_json::json!({"id": 1001, "title": "Now 62"});
    let body = page(vec![listing]);
    let (base, requests) = spawn_mock(Arc::new(move |target: &str| {
        if target.starts_with("/albums/1001") {
            let album = serde_json::json!({"id": 1001, "title": "Now 62", "type": "ALBUM",
                "artist": {"id": 2935, "name": "Various Artists"}});
            (200, album.to_string())
        } else {
            (200, body.clone())
        }
    }))
    .await;
    let _base = EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base);

    let db = fresh_db().await;
    add_tidal_account(&db).await;
    let track = library_track(&db).await;
    let result = evaluate_track_preflight(&db, track, None, None, false, true)
        .await
        .unwrap();

    assert_eq!(result.resolved_service_track_id, None);
    assert!(requests
        .lock()
        .unwrap()
        .iter()
        .any(|t| t.starts_with("/albums/1001")));
}
