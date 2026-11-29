//! Issue #78 (ADR-0006, decisiones 25 y 31): granularidad del sync manual.
//!
//! Contra un proveedor Qobuz simulado en `127.0.0.1:0` (costura
//! `SYNCIFY_QOBUZ_API_BASE`, mismo molde que
//! `qobuz_sync_arm_simulated_provider_test`) y BD `:memory:` migrada:
//!
//! - una colección sola no pide al proveedor las demás ni toca su cobertura;
//! - una playlist se refresca sin barrer la cuenta: se lista, pero solo se
//!   expande la pedida;
//! - una petición del mismo servicio espera en cola (fase `queued`) y otra de
//!   servicio distinto no la bloquea.

use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    perform_refresh_playlist, perform_sync_account_scope, upsert_playlist_and_source,
    ManualSyncScope, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::services::concurrency_manager::acquire_service_sync_gate;
use syncify_tauri_lib::sync::source::SyncScope;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Seen = Arc<Mutex<Vec<String>>>;

struct MockServer {
    base: String,
    seen: Seen,
}

impl MockServer {
    /// Rutas pedidas, sin firma: `playlist/get?playlist_id=702`, etc.
    fn paths(&self) -> Vec<String> {
        self.seen.lock().expect("mock recorder").clone()
    }
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
}

fn track(id: i64, title: &str, isrc: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "duration": 200,
        "isrc": isrc,
        "track_number": 1,
        "media_number": 1,
        "performer": {"id": 501, "name": "Simulated Artist"},
        "album": {
            "id": 9001,
            "title": "Simulated Sessions",
            "released_at": 1_600_000_000i64,
            "artist": {"id": 501, "name": "Simulated Artist"},
            "tracks": {"total": 3}
        }
    })
}

/// Favoritos, listado de dos playlists y el detalle de cada una.
fn respond(target: &str) -> (String, u16, String) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let offset: i64 = query_param(query, "offset")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let path = path.trim_start_matches('/');
    match path {
        "favorite/getUserFavorites" => {
            let kind = query_param(query, "type").unwrap_or("");
            let items = if kind == "tracks" && offset == 0 {
                vec![track(42_001, "Favorite One", "QZSIM00000001")]
            } else {
                vec![]
            };
            let body = serde_json::json!({ kind: {"items": items, "total": 1} });
            (format!("{}?type={}", path, kind), 200, body.to_string())
        }
        "playlist/getUserPlaylists" => {
            let items = if offset == 0 {
                serde_json::json!([
                    {"id": 701, "name": "Uno", "tracks_count": 1},
                    {"id": 702, "name": "Dos", "tracks_count": 1}
                ])
            } else {
                serde_json::json!([])
            };
            let body = serde_json::json!({"playlists": {"items": items, "total": 2}});
            (path.to_string(), 200, body.to_string())
        }
        "playlist/get" => {
            let id: i64 = query_param(query, "playlist_id")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let items = if offset == 0 {
                vec![track(
                    id * 10,
                    &format!("Playlist {} track", id),
                    &format!("QZSIM{:08}", id),
                )]
            } else {
                vec![]
            };
            let body = serde_json::json!({
                "id": id,
                "name": format!("Playlist {}", id),
                "tracks": {"items": items, "total": 1}
            });
            (
                format!("{}?playlist_id={}", path, id),
                200,
                body.to_string(),
            )
        }
        other => (
            other.to_string(),
            404,
            "{\"error\":\"unexpected\"}".to_string(),
        ),
    }
}

async fn serve_one(mut socket: TcpStream, seen: Seen) {
    let mut buf = vec![0u8; 32768];
    let n = socket.read(&mut buf).await.unwrap_or(0);
    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
    let target = raw
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let (label, status, body) = respond(&target);
    seen.lock().expect("mock recorder").push(label);
    let resp = format!(
        "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        body.len(),
        body
    );
    let _ = socket.write_all(resp.as_bytes()).await;
    let _ = socket.flush().await;
}

async fn spawn_mock() -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let seen_for_accept = seen.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve_one(socket, seen_for_accept.clone()));
        }
    });
    MockServer {
        base: format!("http://{}", addr),
        seen,
    }
}

/// Las variables de proceso y la puerta de servicio son globales al binario.
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn setup() -> (sqlx::SqlitePool, i64) {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory DB");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");

    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let creds = serde_json::json!({
        "user_auth_token": "simulated_token_0123456789abcdef",
        "user_id": "12345"
    })
    .to_string();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
         VALUES (?, 'Simulated Qobuz', ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(crypto::encrypt(&creds).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();

    // Cobertura certificada de una corrida anterior: un alcance parcial no
    // puede degradarla ni reescribirla.
    for collection in ["albums", "playlists"] {
        sqlx::query(
            "INSERT INTO account_import_counts
                 (account_id, collection, reported_total, imported_total, scanned_at, completeness)
             VALUES (?, ?, 40, 40, '2026-01-01 00:00:00', 'complete')",
        )
        .bind(account_id)
        .bind(collection)
        .execute(&pool)
        .await
        .unwrap();
    }
    (pool, account_id)
}

async fn snapshot(
    pool: &sqlx::SqlitePool,
    account_id: i64,
    collection: &str,
) -> (i64, String, String) {
    sqlx::query_as(
        "SELECT imported_total, completeness, scanned_at FROM account_import_counts
         WHERE account_id = ? AND collection = ?",
    )
    .bind(account_id)
    .bind(collection)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[derive(Clone, Default)]
struct Collector(Arc<Mutex<Vec<SyncProgressEvent>>>);

impl Collector {
    fn phases(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.phase.clone())
            .collect()
    }
}

impl SyncProgressEmitter for Collector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.0.lock().unwrap().push(event.clone());
    }
}

#[tokio::test]
async fn solo_favoritos_no_pide_otras_colecciones_ni_toca_su_cobertura() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );

    let result = perform_sync_account_scope::<Collector>(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Favorites),
        None,
    )
    .await
    .expect("favorites-only sync");

    assert_eq!(result.scope.as_deref(), Some("favorites"));
    assert_eq!(result.favorite_tracks_total, 1);
    assert_eq!(result.playlists_total, 0);
    let paths = mock.paths();
    assert_eq!(
        paths
            .iter()
            .filter(|p| *p == "favorite/getUserFavorites?type=tracks")
            .count(),
        1,
        "se pide una vez la colección de favoritos: {:?}",
        paths
    );
    assert!(
        paths
            .iter()
            .all(|p| p == "user/get" || p.starts_with("favorite/getUserFavorites")),
        "solo favoritos (más user/get de cuenta), sin otras colecciones: {:?}",
        paths
    );

    let (imported, completeness, _) = snapshot(&pool, account_id, "favorites").await;
    assert_eq!((imported, completeness.as_str()), (1, "complete"));
    for collection in ["albums", "playlists"] {
        assert_eq!(
            snapshot(&pool, account_id, collection).await,
            (
                40,
                "complete".to_string(),
                "2026-01-01 00:00:00".to_string()
            ),
            "{} queda como estaba",
            collection
        );
    }

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}

#[tokio::test]
async fn una_playlist_se_refresca_sin_barrer_la_cuenta() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let playlist_id =
        upsert_playlist_and_source(&pool, account_id, "702", "Dos", None, None, 1, 0, None, 1)
            .await
            .unwrap()
            .expect("playlist sembrada");
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );

    let result = perform_refresh_playlist::<Collector>(&pool, playlist_id, None)
        .await
        .expect("playlist refresh");

    assert_eq!(result.scope, "playlist");
    assert_eq!(result.sources.len(), 1);
    let source = &result.sources[0];
    assert_eq!(
        (
            source.account_id,
            source.service.as_str(),
            source.status.as_str()
        ),
        (account_id, "qobuz", "completed"),
        "{:?}",
        source
    );
    assert_eq!(source.playlists_refreshed, 1);

    let paths = mock.paths();
    assert!(
        paths.contains(&"playlist/get?playlist_id=702".to_string()),
        "{:?}",
        paths
    );
    assert!(
        paths.iter().all(|p| p == "user/get"
            || p == "playlist/getUserPlaylists"
            || p == "playlist/get?playlist_id=702"),
        "ni favoritos, ni álbumes ni la otra playlist (user/get de cuenta permitido): {:?}",
        paths
    );

    let members: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(members, 1, "la playlist pedida recibe su pista");
    let other: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM playlist_sources WHERE account_id = ? AND service_playlist_id = '701'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(other, 0, "la otra playlist del listado no se importa");
    assert_eq!(
        snapshot(&pool, account_id, "playlists").await,
        (
            40,
            "complete".to_string(),
            "2026-01-01 00:00:00".to_string()
        ),
        "refrescar una playlist no certifica ni degrada la colección"
    );

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}

#[tokio::test]
async fn una_playlist_local_no_tiene_fuente_que_refrescar() {
    let _env = lock_env();
    let (pool, _account_id) = setup().await;
    let local: i64 =
        sqlx::query_scalar("INSERT INTO playlists (name) VALUES ('Local') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let error = perform_refresh_playlist::<Collector>(&pool, local, None)
        .await
        .unwrap_err();
    assert!(error.starts_with("NotRemote:"), "{}", error);
    let error = perform_refresh_playlist::<Collector>(&pool, 9_999, None)
        .await
        .unwrap_err();
    assert!(error.starts_with("PlaylistNotFound:"), "{}", error);
}

#[tokio::test]
async fn mismo_servicio_se_encola_y_otro_servicio_no_bloquea() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );

    // Otro servicio ocupado no retiene a Qobuz.
    let deezer_busy = acquire_service_sync_gate("deezer").await;
    let collector = Collector::default();
    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Favorites),
        Some(&collector),
    )
    .await
    .expect("qobuz corre en paralelo a deezer");
    assert!(!collector.phases().contains(&"queued".to_string()));
    drop(deezer_busy);

    // Qobuz ocupado: la petición avisa de que espera y no habla con el
    // proveedor hasta su turno.
    let qobuz_busy = acquire_service_sync_gate("qobuz").await;
    let queued = Collector::default();
    let requests_before = mock.paths().len();
    let pool_for_run = pool.clone();
    let queued_for_run = queued.clone();
    let waiting = tokio::spawn(async move {
        perform_sync_account_scope(
            &pool_for_run,
            account_id,
            ManualSyncScope::Collection(SyncScope::Favorites),
            Some(&queued_for_run),
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(queued.phases(), vec!["queued".to_string()]);
    assert!(!waiting.is_finished(), "sigue en cola");
    assert_eq!(
        mock.paths().len(),
        requests_before,
        "sin peticiones mientras espera"
    );

    drop(qobuz_busy);
    let result = waiting
        .await
        .unwrap()
        .expect("corre al liberarse la puerta");
    assert!(result.success, "{}", result.message);
    assert_eq!(queued.phases().first().map(String::as_str), Some("queued"));
    assert_eq!(
        queued.phases().last().map(String::as_str),
        Some("completed")
    );

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}
