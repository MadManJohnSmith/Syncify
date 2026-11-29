//! Issue #82 — caracterización de la fase de playlists del brazo Qobuz antes
//! de pasarla a lotes (AGENTS.md: tests de caracterización delante de
//! `commands/service.rs`).
//!
//! Contra un proveedor Qobuz simulado en `127.0.0.1:0` (costura
//! `SYNCIFY_QOBUZ_API_BASE`, mismo molde que `manual_sync_granularity_test`)
//! y BD `:memory:` migrada, fija lo que la fase escribe cuando una pista se
//! repite dentro de una playlist y entre playlists:
//!
//! - contadores del resultado (nuevas globales, fuentes, entradas, ya
//!   presentes, importadas y saltadas);
//! - filas de `playlist_tracks` en orden, pertenencias de playlist de
//!   `library_memberships` con su ítem del proveedor y apariciones;
//! - la segunda corrida es idempotente: no duplica filas y todo cuenta como
//!   ya presente.
//!
//! El cambio a lotes del #82 (memo por corrida + pertenencias por lote) debe
//! dejar estas aserciones intactas.

use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    perform_sync_account_scope, ManualSyncScope, ServiceSyncResult, SyncProgressEmitter,
    SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::sync::source::SyncScope;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
}

fn track(id: i64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": format!("Track {id}"),
        "duration": 200,
        "isrc": format!("QZCHR{:07}", id),
        "track_number": 1,
        "media_number": 1,
        "performer": {"id": 501, "name": "Characterized Artist"},
        "album": {
            "id": 9100 + id,
            "title": format!("Album {id}"),
            "released_at": 1_600_000_000i64,
            "artist": {"id": 501, "name": "Characterized Artist"},
            "tracks": {"total": 1}
        }
    })
}

/// Playlist 801 repite la pista 2 dentro de sí; 802 comparte 1 y 3 con 801.
fn playlist_items(id: i64) -> Vec<i64> {
    match id {
        801 => vec![1, 2, 3, 2],
        802 => vec![3, 4, 1],
        _ => vec![],
    }
}

fn respond(target: &str) -> (u16, String) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let offset: i64 = query_param(query, "offset")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    match path.trim_start_matches('/') {
        "playlist/getUserPlaylists" => {
            let items = if offset == 0 {
                serde_json::json!([
                    {"id": 801, "name": "Rock", "tracks_count": 4},
                    {"id": 802, "name": "Jazz", "tracks_count": 3}
                ])
            } else {
                serde_json::json!([])
            };
            (
                200,
                serde_json::json!({"playlists": {"items": items, "total": 2}}).to_string(),
            )
        }
        "playlist/get" => {
            let id: i64 = query_param(query, "playlist_id")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let ids = playlist_items(id);
            let items: Vec<_> = if offset == 0 {
                ids.iter().map(|t| track(*t)).collect()
            } else {
                vec![]
            };
            let body = serde_json::json!({
                "id": id,
                "name": format!("Playlist {id}"),
                "tracks": {"items": items, "total": ids.len()}
            });
            (200, body.to_string())
        }
        "user/get" => (200, serde_json::json!({"id": 12345}).to_string()),
        _ => (404, "{\"error\":\"unexpected\"}".to_string()),
    }
}

async fn serve_one(mut socket: TcpStream) {
    let mut buf = vec![0u8; 32768];
    let n = socket.read(&mut buf).await.unwrap_or(0);
    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
    let target = raw
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let (status, body) = respond(&target);
    let resp = format!(
        "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        body.len(),
        body
    );
    let _ = socket.write_all(resp.as_bytes()).await;
    let _ = socket.flush().await;
}

async fn spawn_mock() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve_one(socket));
        }
    });
    format!("http://{}", addr)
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
         VALUES (?, 'Characterized Qobuz', ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(crypto::encrypt(&creds).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    (pool, account_id)
}

#[derive(Clone, Default)]
struct Collector(Arc<Mutex<Vec<SyncProgressEvent>>>);

impl SyncProgressEmitter for Collector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.0.lock().unwrap().push(event.clone());
    }
}

/// Contadores que la fase decide, en un orden fijo para comparar de una vez.
fn counters(result: &ServiceSyncResult) -> [u64; 8] {
    [
        result.playlists_total,
        result.tracks_new_global,
        result.sources_new_for_service,
        result.library_entries_new_for_account,
        result.tracks_already_present,
        result.imported_tracks_total,
        result.skipped_tracks_total,
        result.availability_checked,
    ]
}

/// `(playlist remota, qobuz id de la pista, posición)` en orden de posición.
async fn playlist_rows(pool: &sqlx::SqlitePool) -> Vec<(String, String, i64)> {
    sqlx::query_as(
        "SELECT ps.service_playlist_id, ts.service_track_id, pt.position
         FROM playlist_tracks pt
         JOIN playlist_sources ps ON ps.playlist_id = pt.playlist_id
         JOIN track_sources ts ON ts.track_id = pt.track_id
         ORDER BY ps.service_playlist_id, pt.position",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// `(playlist remota, qobuz id de la pista, ítem del proveedor)`.
async fn playlist_memberships(pool: &sqlx::SqlitePool) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT ps.service_playlist_id, ts.service_track_id, lm.provider_item
         FROM library_memberships lm
         JOIN playlist_sources ps ON ps.playlist_id = lm.collection_id
         JOIN track_sources ts ON ts.track_id = lm.track_id
         WHERE lm.collection_type = 'playlist'
         ORDER BY ps.service_playlist_id, ts.service_track_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// `(playlist remota, qobuz id de la pista, posición de la aparición)`.
async fn appearances(pool: &sqlx::SqlitePool) -> Vec<(String, String, i64)> {
    sqlx::query_as(
        "SELECT ps.service_playlist_id, ts.service_track_id, ta.position
         FROM track_appearances ta
         JOIN playlist_sources ps ON ps.id = ta.playlist_source_id
         JOIN track_sources ts ON ts.track_id = ta.track_id
         ORDER BY ps.service_playlist_id, ta.position",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn scalar(pool: &sqlx::SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn rows(spec: &[(&str, &str, i64)]) -> Vec<(String, String, i64)> {
    spec.iter()
        .map(|(p, t, n)| (p.to_string(), t.to_string(), *n))
        .collect()
}

#[tokio::test]
async fn fase_de_playlists_qobuz_con_pistas_repetidas_queda_caracterizada() {
    let (pool, account_id) = setup().await;
    let base = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );

    let first = perform_sync_account_scope::<Collector>(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        None,
    )
    .await
    .expect("primera corrida de playlists");

    // 7 ocurrencias, 4 pistas distintas: la primera vez de cada una es
    // nueva; las tres repeticiones cuentan como ya presentes y saltadas.
    assert_eq!(
        counters(&first),
        [2, 4, 4, 4, 3, 4, 3, 7],
        "contadores de la primera corrida"
    );
    assert!(first.errors.is_empty(), "sin huecos: {:?}", first.errors);

    let expected_rows = rows(&[
        ("801", "1", 0),
        ("801", "2", 1),
        ("801", "3", 2),
        ("801", "2", 3),
        ("802", "3", 0),
        ("802", "4", 1),
        ("802", "1", 2),
    ]);
    assert_eq!(playlist_rows(&pool).await, expected_rows);

    let expected_memberships: Vec<(String, String, Option<String>)> = [
        ("801", "1"),
        ("801", "2"),
        ("801", "3"),
        ("802", "1"),
        ("802", "3"),
        ("802", "4"),
    ]
    .iter()
    .map(|(p, t)| (p.to_string(), t.to_string(), Some(t.to_string())))
    .collect();
    assert_eq!(playlist_memberships(&pool).await, expected_memberships);

    let expected_appearances = rows(&[
        ("801", "1", 1),
        ("801", "2", 2),
        ("801", "3", 3),
        ("802", "3", 1),
        ("802", "4", 2),
        ("802", "1", 3),
    ]);
    assert_eq!(appearances(&pool).await, expected_appearances);

    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM tracks").await, 4);
    assert_eq!(
        scalar(
            &pool,
            "SELECT COUNT(*) FROM tracks WHERE library_added_at IS NULL"
        )
        .await,
        0,
        "el materializado de biblioteca queda escrito para toda pista tocada"
    );
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM library_entries").await,
        4
    );

    // Segunda corrida: idempotente, todo ya presente.
    let second = perform_sync_account_scope::<Collector>(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        None,
    )
    .await
    .expect("segunda corrida de playlists");
    assert_eq!(
        counters(&second),
        [2, 0, 0, 0, 7, 0, 7, 7],
        "contadores de la segunda corrida"
    );
    assert_eq!(playlist_rows(&pool).await, expected_rows);
    assert_eq!(playlist_memberships(&pool).await, expected_memberships);
    assert_eq!(appearances(&pool).await, expected_appearances);

    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);
}
