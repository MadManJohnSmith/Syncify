//! Issue #78 (ADR-0006, decisiones 25 y 31): granularidad del sync manual.
//!
//! Contra un proveedor Qobuz simulado en `127.0.0.1:0` (costura
//! `SYNCIFY_QOBUZ_API_BASE`, mismo molde que
//! `qobuz_sync_arm_simulated_provider_test`) y BD `:memory:` migrada:
//!
//! - una colección sola no pide al proveedor las demás ni toca su cobertura;
//! - una playlist se refresca sin barrer la cuenta: se lista, pero solo se
//!   expande la pedida.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    delete_playlist_core, perform_auto_import_after_login, perform_import_playlist_url,
    perform_refresh_playlist, perform_sync_account_scope, perform_update_advanced_settings,
    perform_update_service_preference, upsert_playlist_and_source, ManualSyncScope,
    SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::models::AdvancedSettings;
use syncify_tauri_lib::sync::source::SyncScope;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Seen = Arc<Mutex<Vec<String>>>;

/// Fallos que un test enciende en el proveedor simulado; `setup` los apaga.
static FAIL_LISTING: AtomicBool = AtomicBool::new(false);
static FAIL_EXPANSION: AtomicBool = AtomicBool::new(false);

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
        "playlist/getUserPlaylists" if FAIL_LISTING.load(Ordering::SeqCst) => (
            path.to_string(),
            400,
            "{\"error\":\"listing down\"}".to_string(),
        ),
        "playlist/get" if FAIL_EXPANSION.load(Ordering::SeqCst) => (
            path.to_string(),
            400,
            "{\"error\":\"expansion down\"}".to_string(),
        ),
        // Deezer: `init` (gw-light), listado y pistas públicas.
        "" if query.contains("method=deezer.getUserData") => (
            "deezer.getUserData".to_string(),
            200,
            serde_json::json!({"results": {"checkForm": "t", "USER": {"USER_ID": 4242, "BLOG_NAME": "f"}}})
                .to_string(),
        ),
        "user/4242/playlists" => (
            path.to_string(),
            200,
            serde_json::json!({"data": [{"id": 55, "title": "Deez", "nb_tracks": 1}], "total": 1})
                .to_string(),
        ),
        "playlist/55/tracks" => (
            path.to_string(),
            200,
            serde_json::json!({"data": [{
                "id": 5501, "title": "Deezer Song", "duration": 200, "isrc": "QZSIM00005501",
                "artist": {"name": "Simulated Artist"}, "album": {"title": "Simulated Sessions"}
            }], "total": 1})
            .to_string(),
        ),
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
    FAIL_LISTING.store(false, Ordering::SeqCst);
    FAIL_EXPANSION.store(false, Ordering::SeqCst);
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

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

impl SyncProgressEmitter for Collector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.0.lock().unwrap().push(event.clone());
    }
}

/// Los dos alcances parciales comparten pool y mock para no pagar dos veces el
/// setup; cada escenario limpia el registro del mock antes de mirarlo.
#[tokio::test]
async fn alcance_parcial_comparte_setup_sin_barrer_la_cuenta() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );

    // Escenario 1: solo favoritos no pide otras colecciones ni toca su cobertura.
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

    // El registro del mock es del escenario anterior: se limpia para que el
    // segundo mire solo sus propias peticiones.
    mock.seen.lock().unwrap().clear();

    // Escenario 2: una playlist se refresca sin barrer la cuenta.
    let playlist_id =
        upsert_playlist_and_source(&pool, account_id, "702", "Dos", None, None, 1, 0, None, 1)
            .await
            .unwrap()
            .expect("playlist sembrada");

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

/// #782 — «Auto-import library»: conectar una cuenta importa las colecciones
/// activas del servicio, playlists incluidas, salvo que el servicio o todas sus
/// colecciones estén apagadas.
#[tokio::test]
async fn auto_import_importa_las_colecciones_activas_al_conectar_la_cuenta() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );

    perform_update_service_preference(&pool, "qobuz", false)
        .await
        .expect("turn auto-import off");
    let skipped = perform_auto_import_after_login::<Collector>(&pool, account_id, None)
        .await
        .expect("auto-import disabled");
    assert!(skipped.is_none());

    perform_update_service_preference(&pool, "qobuz", true)
        .await
        .expect("turn auto-import on");
    sqlx::query(
        "INSERT INTO service_sync_settings \
             (service_name, sync_favorites, sync_albums, sync_favorite_artists, sync_playlists) \
         VALUES ('qobuz', 0, 0, 0, 0) \
         ON CONFLICT(service_name) DO UPDATE SET \
             sync_favorites = 0, sync_albums = 0, sync_favorite_artists = 0, sync_playlists = 0",
    )
    .execute(&pool)
    .await
    .expect("turn every collection off");
    let skipped = perform_auto_import_after_login::<Collector>(&pool, account_id, None)
        .await
        .expect("nothing left to import");
    assert!(skipped.is_none());
    assert!(mock.paths().is_empty(), "{:?}", mock.paths());

    sqlx::query(
        "UPDATE service_sync_settings SET sync_favorites = 1, sync_playlists = 1 \
         WHERE service_name = 'qobuz'",
    )
    .execute(&pool)
    .await
    .expect("turn favorites and playlists on");
    let imported = perform_auto_import_after_login::<Collector>(&pool, account_id, None)
        .await
        .expect("auto-import")
        .expect("the import runs");
    assert_eq!(imported.favorite_tracks_total, 1);
    assert_eq!(imported.playlists_total, 2);
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM playlists WHERE deleted_at IS NULL ORDER BY name")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(names, ["Dos", "Uno"]);

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}

/// #782 — «Retries» y «Delay» de Ajustes avanzados gobiernan las peticiones
/// al proveedor.
#[tokio::test]
async fn reintentos_y_pausa_guardados_gobiernan_la_sincronizacion() {
    let _env = lock_env();

    // Un proveedor que siempre responde 503 y cuenta las peticiones.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let seen_for_accept = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 32768];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            seen_for_accept
                .lock()
                .expect("mock recorder")
                .push(request.lines().next().unwrap_or("").to_string());
            let _ = socket
                .write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\
                      Connection: close\r\n\r\n",
                )
                .await;
        }
    });
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );

    let mut requests = Vec::new();
    let mut elapsed = Vec::new();
    for (max_retries, delay_secs) in [(0, 0), (1, 1)] {
        let (pool, account_id) = setup().await;
        let mut settings: AdvancedSettings =
            sqlx::query_as("SELECT * FROM advanced_settings WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("advanced settings");
        settings.max_retries = max_retries;
        settings.retry_delay_seconds = delay_secs;
        perform_update_advanced_settings(&pool, &settings)
            .await
            .expect("save advanced settings");

        seen.lock().expect("mock recorder").clear();
        let began = std::time::Instant::now();
        let _ = perform_sync_account_scope::<Collector>(
            &pool,
            account_id,
            ManualSyncScope::Collection(SyncScope::Favorites),
            None,
        )
        .await;
        elapsed.push(began.elapsed());
        requests.push(
            seen.lock()
                .expect("mock recorder")
                .iter()
                .filter(|line| line.contains("favorite/getUserFavorites"))
                .count(),
        );
    }

    assert!(requests[0] > 0, "the provider is asked at least once");
    assert_eq!(
        requests[1],
        requests[0] * 2,
        "one retry doubles every request: {requests:?}"
    );
    assert!(
        elapsed[1] >= std::time::Duration::from_secs(1),
        "the saved pause is honoured: {elapsed:?}"
    );

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}

/// P-05: importar por URL trae solo esa playlist, de la cuenta que la lista, y
/// pedir otra vez la URL de una borrada la recupera.
#[tokio::test]
async fn importar_por_url_trae_solo_esa_playlist() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &mock.base,
    );
    let url = "https://play.qobuz.com/playlist/702";

    let first = perform_import_playlist_url::<Collector>(&pool, url, None, None)
        .await
        .expect("import by URL");
    assert_eq!(
        (first.name.as_str(), first.account_id, first.track_count),
        ("Dos", account_id, 1)
    );
    assert_eq!(first.account_name, "Simulated Qobuz");
    assert!(!first.already_imported);
    let paths = mock.paths();
    assert!(
        paths.iter().all(|p| p == "user/get"
            || p == "playlist/getUserPlaylists"
            || p == "playlist/get?playlist_id=702"),
        "only the pasted playlist is expanded: {:?}",
        paths
    );
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM playlists")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(names, vec!["Dos".to_string()]);

    delete_playlist_core(&pool, first.playlist_id)
        .await
        .expect("delete");
    let again = perform_import_playlist_url::<Collector>(&pool, url, Some(account_id), None)
        .await
        .expect("re-import restores it");
    assert_eq!(
        (again.playlist_id, again.track_count),
        (first.playlist_id, 1)
    );

    let missing = perform_import_playlist_url::<Collector>(
        &pool,
        "https://play.qobuz.com/playlist/999",
        None,
        None,
    )
    .await
    .expect_err("not listed by the account");
    assert!(missing.starts_with("No connected Qobuz account lists this playlist."));

    // Borrada y con el listado caído: manda el error real y sigue borrada.
    delete_playlist_core(&pool, first.playlist_id)
        .await
        .expect("delete again");
    FAIL_LISTING.store(true, Ordering::SeqCst);
    let down = perform_import_playlist_url::<Collector>(&pool, url, None, None)
        .await
        .expect_err("listing fails");
    assert!(down.starts_with("Qobuz import failed."), "{down}");
    let still_deleted: bool =
        sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM playlists WHERE id = ?")
            .bind(first.playlist_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(still_deleted);

    // Listada pero sin poder leer sus pistas: se recupera y se dice que falta.
    FAIL_LISTING.store(false, Ordering::SeqCst);
    FAIL_EXPANSION.store(true, Ordering::SeqCst);
    let partial = perform_import_playlist_url::<Collector>(&pool, url, None, None)
        .await
        .expect("restored but incomplete");
    assert!(
        partial
            .problems
            .iter()
            .any(|problem| problem.contains("Qobuz playlist 'Dos' is incomplete")),
        "{:?}",
        partial.problems
    );
}

/// Deezer solo cuenta una playlist tras guardarla: la borrada también vuelve.
#[tokio::test]
async fn importar_por_url_recupera_una_playlist_de_deezer_borrada() {
    let _env = lock_env();
    let (pool, _) = setup().await;
    let mock = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::deezer::DEEZER_API_BASE_ENV,
        &mock.base,
    );
    std::env::set_var(
        syncify_tauri_lib::services::deezer::DEEZER_PUBLIC_API_BASE_ENV,
        &mock.base,
    );
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
         VALUES ((SELECT id FROM services WHERE name = 'deezer'), 'Simulated Deezer', ?, 1)",
    )
    .bind(crypto::encrypt(r#"{"arl":"simulated-arl"}"#).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let url = "https://www.deezer.com/en/playlist/55";

    let first = perform_import_playlist_url::<Collector>(&pool, url, None, None)
        .await
        .expect("import by URL");
    delete_playlist_core(&pool, first.playlist_id)
        .await
        .expect("delete");
    let again = perform_import_playlist_url::<Collector>(&pool, url, None, None)
        .await
        .expect("re-import restores it");

    assert_eq!(
        (again.playlist_id, again.track_count),
        (first.playlist_id, 1)
    );
}
