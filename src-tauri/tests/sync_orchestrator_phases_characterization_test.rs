//! Caracterización del orquestador de sincronización (`commands/service.rs`,
//! `perform_sync_service_with_emitter_inner`) sobre un proveedor Qobuz falso
//! (loopback) y una BD `:memory:` migrada.
//!
//! Fija el comportamiento ACTUAL de:
//!
//! - paginación y cobertura: una página corta no cierra el recorrido si el
//!   total reportado dice que queda más, y un recorrido que acaba antes del
//!   total deja el snapshot `partial` (#654, #688);
//! - idempotencia: reimportar la misma colección no duplica catálogo y la
//!   segunda corrida cuenta lo ya presente como omitido;
//! - errores: una página de error sin nada importado es un fallo duro
//!   (`failed`), mientras que un 401 aborta la cuenta, la marca y deja el
//!   snapshot en `error`;
//! - alcance: una corrida de una sola colección no toca los snapshots de las
//!   demás;
//! - puertas de entrada: cuenta desactivada explícita y servicio sin brazo.
//!
//! No usa red externa (solo loopback), ni datos personales. El motor ya tiene
//! otras suites de caracterización (`worker_qobuz_service_characterization_test`,
//! `sync_service_entry_characterization_test`); esta cubre los bordes del
//! orquestador, no los repite.

use std::sync::Arc;

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::{
    perform_sync_service_with_emitter, ImportPreferences, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::{crypto, db};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// ── utilidades ──────────────────────────────────────────────────────────────

fn init_crypto() {
    // Clave falsa del binario de pruebas: cifrar y descifrar usan la MISMA
    // clave global, sea quien sea quien la inicialice primero.
    let _ = crypto::init_crypto([42u8; 32]);
}

/// `SYNCIFY_QOBUZ_API_BASE` es global al proceso; serializa los tests del
/// binario que redirigen el cliente Qobuz.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn migrated_pool() -> SqlitePool {
    init_crypto();
    db::test_migrated_memory_pool().await
}

async fn qobuz_account(pool: &SqlitePool, creds: &serde_json::Value) -> i64 {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("servicio qobuz sembrado");
    let encrypted = crypto::encrypt(&creds.to_string()).expect("cifrar credenciales");
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
         VALUES (?, 'Caracterización', 1, ?) RETURNING id",
    )
    .bind(service_id)
    .bind(encrypted)
    .fetch_one(pool)
    .await
    .expect("cuenta qobuz")
}

fn prefs_solo_favoritos() -> ImportPreferences {
    ImportPreferences {
        service_name: "qobuz".to_string(),
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: false,
        purchases: false,
        library_history: false,
        include_appearances: false,
        force_retry_unavailable: false,
        only_playlist_ids: None,
        reopen_deleted_mixes: false,
    }
}

fn favorite_track(id: i64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": format!("Orchestrator Track {id}"),
        "duration": 200,
        "isrc": format!("QZORCH{:07}", id),
        "track_number": 1,
        "media_number": 1,
        "performer": {"id": 601, "name": "Orchestrator Artist"},
        "album": {
            "id": 8100 + id,
            "title": format!("Orchestrator Album {id}"),
            "released_at": 1_600_000_000i64,
            "artist": {"id": 601, "name": "Orchestrator Artist"},
            "tracks": {"total": 1}
        }
    })
}

type Responder = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// Servidor HTTP mínimo de una sola respuesta por conexión. Devuelve la base y
/// el registro de targets pedidos (para fijar cuántas páginas se pidieron).
async fn spawn_mock(responder: Responder) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("dirección del mock");
    let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let responder = responder.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 65536];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buffer[..read]).to_string();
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
                let reason = if (200..300).contains(&status) {
                    "OK"
                } else {
                    "Error"
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    (format!("http://{address}"), requests)
}

fn favorites_requests(requests: &Arc<std::sync::Mutex<Vec<String>>>) -> Vec<String> {
    requests
        .lock()
        .unwrap()
        .iter()
        .filter(|target| target.contains("favorite/getUserFavorites"))
        .cloned()
        .collect()
}

#[derive(Clone, Default)]
struct Collector {
    events: Arc<std::sync::Mutex<Vec<SyncProgressEvent>>>,
}

impl Collector {
    fn events(&self) -> Vec<SyncProgressEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl SyncProgressEmitter for Collector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

async fn snapshot(
    pool: &SqlitePool,
    account_id: i64,
    collection: &str,
) -> Option<(Option<i64>, i64, String)> {
    sqlx::query_as(
        "SELECT reported_total, imported_total, completeness
         FROM account_import_counts WHERE account_id = ? AND collection = ?",
    )
    .bind(account_id)
    .bind(collection)
    .fetch_optional(pool)
    .await
    .expect("lectura de snapshot")
}

async fn run_favorites(pool: &SqlitePool, account_id: i64) -> Collector {
    let collector = Collector::default();
    perform_sync_service_with_emitter(
        pool,
        "qobuz",
        Some(account_id),
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await
    .expect("un cierre con huecos no es Err");
    collector
}

// ── 1. paginación y cobertura ───────────────────────────────────────────────

/// Una página corta no es el fin del recorrido mientras el total reportado
/// diga que queda más: se pide la siguiente en la longitud real. Si el
/// proveedor acaba (página vacía) con 2 de 100, la cobertura queda `partial`,
/// no `complete` (#688).
#[tokio::test]
async fn pagina_corta_sigue_y_un_recorrido_incompleto_queda_partial() {
    let _env = ENV_LOCK.lock().await;
    let (base, requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            let items = if target.contains("offset=0") {
                vec![favorite_track(1), favorite_track(2)]
            } else {
                Vec::new()
            };
            (
                200,
                serde_json::json!({"tracks": {"items": items, "total": 100}}).to_string(),
            )
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;

    let collector = run_favorites(&pool, account).await;
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    let result: Vec<String> = collector
        .events()
        .iter()
        .filter(|event| event.terminal)
        .map(|event| event.status.clone())
        .collect();
    assert_eq!(result, vec!["completed".to_string()]);

    let favorites = favorites_requests(&requests);
    assert_eq!(favorites.len(), 2, "se pide offset=2: {favorites:?}");
    assert!(favorites[1].contains("offset=2"), "{favorites:?}");

    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        Some((Some(100), 2, "partial".to_string())),
        "2 importados de 100 reportados no certifican la colección"
    );
}

// ── 2. idempotencia ────────────────────────────────────────────────────────

/// Reimportar la misma colección no duplica catálogo: la segunda corrida no
/// importa nada, cuenta las 2 pistas como ya presentes y omitidas.
#[tokio::test]
async fn reimportar_es_idempotente_y_cuenta_lo_ya_presente() {
    let _env = ENV_LOCK.lock().await;
    let (base, _requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            (
                200,
                serde_json::json!({
                    "tracks": {"items": [favorite_track(10), favorite_track(11)], "total": 2}
                })
                .to_string(),
            )
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;

    let first = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        None::<&Collector>,
    )
    .await
    .expect("primera corrida");
    let catalog_after_first: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&pool)
        .await
        .unwrap();

    let second = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        None::<&Collector>,
    )
    .await
    .expect("segunda corrida");
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    assert_eq!(first.imported_tracks_total, 2);
    assert_eq!(first.favorite_tracks_total, 2);

    assert_eq!(second.imported_tracks_total, 0, "nada nuevo que importar");
    assert_eq!(second.favorite_tracks_total, 2, "se vuelven a recorrer");
    assert_eq!(second.tracks_already_present, 2);
    assert_eq!(second.skipped_tracks_total, 2);

    let catalog_after_second: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        catalog_after_second, catalog_after_first,
        "reimportar no añade filas al catálogo"
    );
}

// ── 3. errores: 401 aborta la cuenta ────────────────────────────────────────

/// Un 401 en la primera página de favoritos no es un hueco parcial: se marca la
/// cuenta, se emite `requires_auth` y el sync devuelve `Err`.
#[tokio::test]
async fn primer_401_marca_la_cuenta_y_aborta_con_requires_auth() {
    let _env = ENV_LOCK.lock().await;
    let (base, requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            (
                401,
                serde_json::json!({"message": "unauthorized"}).to_string(),
            )
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;

    let collector = Collector::default();
    let error = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await
    .expect_err("401 aborta la cuenta");
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    assert!(error.starts_with("RequiresAuth:"), "llegó: {error}");
    let events = collector.events();
    let last = events.last().expect("hay eventos");
    assert!(last.terminal, "el último evento es terminal: {last:?}");
    assert_eq!(last.status, "requires_auth");

    let invalid: i64 =
        sqlx::query_scalar("SELECT COALESCE(credentials_invalid, 0) FROM accounts WHERE id = ?")
            .bind(account)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(invalid, 1, "la cuenta queda marcada para reautenticar");
    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        Some((None, 0, "error".to_string())),
        "una corrida abortada deja el snapshot en error"
    );
    assert_eq!(
        favorites_requests(&requests).len(),
        1,
        "sin reintento en 401"
    );
}

// ── 4. errores: 500 reintenta y termina en fallo duro ──────────────────────

/// Una página 500 se pide 3 veces (tres intentos totales) y, como no se
/// importó nada, el veredicto es `failed`: `success=false`, evento terminal
/// `failed` y snapshot en `error`.
#[tokio::test]
async fn pagina_500_tras_tres_intentos_termina_en_fallo_duro() {
    let _env = ENV_LOCK.lock().await;
    let (base, requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            (500, serde_json::json!({"error": "boom"}).to_string())
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;

    let collector = Collector::default();
    let result = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await
    .expect("un fallo de brazo con huecos cierra con Ok");
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    assert!(!result.success, "sin nada importado el sync falla");
    assert_eq!(result.sync_outcome.as_deref(), Some("failed"));
    assert_eq!(result.favorite_tracks_total, 0);
    assert_eq!(result.errors.len(), 1);
    assert!(
        result.errors[0].starts_with("Qobuz favorites error:"),
        "hueco registrado: {:?}",
        result.errors
    );

    let events = collector.events();
    let last = events.last().expect("hay eventos");
    assert!(last.terminal);
    assert_eq!(last.status, "failed");
    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        Some((None, 0, "error".to_string()))
    );

    assert_eq!(
        favorites_requests(&requests).len(),
        3,
        "retry_source_page hace tres intentos con el 500"
    );
}

/// #654: una corrida fallida (nada importado) no escribe `last_synced`: la
/// cuenta no consta como sincronizada y el scheduler no pospone el reintento.
#[tokio::test]
async fn corrida_fallida_no_escribe_last_synced() {
    let _env = ENV_LOCK.lock().await;
    let (base, _requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            (500, serde_json::json!({"error": "boom"}).to_string())
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;

    let result = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        None::<&Collector>,
    )
    .await
    .expect("un fallo de brazo con huecos cierra con Ok");
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    assert_eq!(result.sync_outcome.as_deref(), Some("failed"));
    let account_synced: Option<String> =
        sqlx::query_scalar("SELECT last_synced FROM accounts WHERE id = ?")
            .bind(account)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(account_synced, None, "una corrida fallida no es un sync");
    let service_synced: Option<String> = sqlx::query_scalar(
        "SELECT last_synced FROM service_sync_settings WHERE service_name = 'qobuz'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap()
    .flatten();
    assert_eq!(service_synced, None);
}

// ── 5. alcance de la corrida ───────────────────────────────────────────────

/// Una corrida de solo favoritos no barre álbumes ni playlists: sus snapshots
/// quedan intactos (ni se degradan al empezar ni se certifican al cerrar).
#[tokio::test]
async fn corrida_de_una_coleccion_no_toca_los_demas_snapshots() {
    let _env = ENV_LOCK.lock().await;
    let (base, _requests) = spawn_mock(Arc::new(|target: &str| {
        if target.contains("favorite/getUserFavorites") {
            (
                200,
                serde_json::json!({
                    "tracks": {"items": [favorite_track(20)], "total": 1}
                })
                .to_string(),
            )
        } else {
            (200, serde_json::json!({"id": 12345}).to_string())
        }
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;
    for (collection, total, imported) in [("albums", 9i64, 7i64), ("playlists", 4, 4)] {
        sqlx::query(
            "INSERT INTO account_import_counts
             (account_id, collection, reported_total, imported_total, scanned_at, completeness)
             VALUES (?, ?, ?, ?, '2020-01-01 00:00:00', 'complete')",
        )
        .bind(account)
        .bind(collection)
        .bind(total)
        .bind(imported)
        .execute(&pool)
        .await
        .unwrap();
    }

    run_favorites(&pool, account).await;
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    for (collection, total, imported) in [("albums", 9i64, 7i64), ("playlists", 4, 4)] {
        let row: (i64, i64, String, String) = sqlx::query_as(
            "SELECT reported_total, imported_total, completeness, scanned_at
             FROM account_import_counts WHERE account_id = ? AND collection = ?",
        )
        .bind(account)
        .bind(collection)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.0, total, "{collection} conserva reported_total");
        assert_eq!(row.1, imported, "{collection} conserva imported_total");
        assert_eq!(row.2, "complete", "{collection} no se degrada");
        assert_eq!(
            row.3, "2020-01-01 00:00:00",
            "{collection} no se re-escanea"
        );
    }
    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        Some((Some(1), 1, "complete".to_string()))
    );
}

// ── 6. puertas de entrada ─────────────────────────────────────────────────

/// Una cuenta desactivada pedida por id se rechaza antes de emitir cualquier
/// evento de progreso (la puerta devuelve `AccountDisabled` por `?`).
#[tokio::test]
async fn cuenta_desactivada_explicita_se_rechaza_sin_eventos() {
    let _env = ENV_LOCK.lock().await;
    let (base, requests) = spawn_mock(Arc::new(|_target: &str| {
        (200, serde_json::json!({"id": 12345}).to_string())
    }))
    .await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );
    let pool = migrated_pool().await;
    let account = qobuz_account(
        &pool,
        &serde_json::json!({"user_auth_token": "qobuz_user_token_0123456789", "user_id": "12345"}),
    )
    .await;
    sqlx::query("UPDATE accounts SET state = 'disabled' WHERE id = ?")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();

    let collector = Collector::default();
    let error = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account),
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await
    .expect_err("cuenta desactivada");
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    assert!(error.starts_with("AccountDisabled:"), "llegó: {error}");
    assert!(
        collector.events().is_empty(),
        "la puerta falla antes del evento started: {:?}",
        collector.events()
    );
    assert!(
        requests.lock().unwrap().is_empty(),
        "no se llama al proveedor"
    );
}

/// Un servicio sin brazo en el `match` deja el snapshot barrido degradado a
/// `partial` (se marcó al empezar) y falla con un evento terminal `failed`,
/// sin certificarlo nunca.
#[tokio::test]
async fn servicio_sin_brazo_deja_el_snapshot_en_partial() {
    let _env = ENV_LOCK.lock().await;
    let pool = migrated_pool().await;
    sqlx::query("INSERT INTO services (name, supports_download, max_quality) VALUES ('bandcamp', 0, 'lossy')")
        .execute(&pool)
        .await
        .unwrap();
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'bandcamp'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let encrypted = crypto::encrypt(&serde_json::json!({"token": "x"}).to_string()).unwrap();
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
         VALUES (?, 'Bandcamp', 1, ?) RETURNING id",
    )
    .bind(service_id)
    .bind(encrypted)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO account_import_counts
         (account_id, collection, reported_total, imported_total, completeness)
         VALUES (?, 'favorites', 5, 5, 'complete')",
    )
    .bind(account)
    .execute(&pool)
    .await
    .unwrap();

    let collector = Collector::default();
    let error = perform_sync_service_with_emitter(
        &pool,
        "bandcamp",
        None,
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await
    .expect_err("sin brazo de sincronización");
    assert!(
        error.contains("Unsupported service for sync"),
        "llegó: {error}"
    );

    let events = collector.events();
    let last = events.last().expect("hay eventos");
    assert!(last.terminal);
    assert_eq!(last.status, "failed");

    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        Some((Some(5), 5, "partial".to_string())),
        "el barrido se marcó partial y el aborto no lo certifica"
    );
}
