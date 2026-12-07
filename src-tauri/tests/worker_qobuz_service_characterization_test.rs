//! #450 (split de #127): caracterización externa de `worker` y
//! `commands/service` antes de tocarlos.
//!
//! La suite fija dos bordes que el split pide expresamente:
//!
//! 1. **Cancelación en vuelo**: el worker no pisa una fila cancelada en la
//!    ventana claim → register.
//! 2. **`commands/service` desde fuera**: `commands/service` conserva lo
//!    importado cuando una página falla, cerrando como `partial_failure` con
//!    snapshot `partial`.
//!
//! Sin editar `commands/service.rs`, sin red externa (solo loopback simulado),
//! con migraciones reales sobre `sqlite::memory:` y sin datos personales.

mod scale_enqueue_fixture;

use scale_enqueue_fixture as fixture;

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    perform_sync_service_with_emitter, ImportPreferences, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Serializa las mutaciones de entorno dentro del binario: las variables de
/// proceso son globales y estos tests corren en paralelo.
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn queue_status(pool: &SqlitePool, queue_id: i64) -> String {
    sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(pool)
        .await
        .expect("queue row exists")
}

async fn insert_queue_row(pool: &SqlitePool, track_id: i64, status: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO download_queue \
         (track_id, service_id, service_name, service_track_id, status, allow_fallback, position) \
         VALUES (?, (SELECT id FROM services WHERE name = 'qobuz'), 'qobuz', ?, ?, 1, 1) \
         RETURNING id",
    )
    .bind(track_id)
    .bind(track_id.to_string())
    .bind(status)
    .fetch_one(pool)
    .await
    .expect("queue row fixture")
}

// ── 2. Worker: cancelación en vuelo ─────────────────────────────────────────

#[tokio::test]
async fn worker_cancelacion_en_vuelo_no_reclama_ni_pisa_la_fila() {
    let pool = fixture::migrated_pool().await;
    let ids = fixture::seed_qobuz_catalog(&pool, 1).await;
    let queue_id = insert_queue_row(&pool, ids[0], "downloading").await;

    let state = DownloadWorkerState::new(1);
    let token = state.cancellations().register(queue_id);
    assert!(
        state.cancellations().cancel(queue_id),
        "hay una transferencia que abortar"
    );
    assert!(token.is_cancelled());

    // El comando de cancelación cierra la fila; el worker no debe reabrirla al
    // procesar la reclamación (ventana claim → register).
    sqlx::query(
        "UPDATE download_queue SET status = 'cancelled', error_message = 'cancelled by user' \
         WHERE id = ?",
    )
    .bind(queue_id)
    .execute(&pool)
    .await
    .expect("cancel row");
    let worker = DownloadWorker::new(pool.clone(), state.clone());
    worker
        .process_download_claimed(queue_id, ids[0], "Scale 1", "Fixture")
        .await;

    assert_eq!(queue_status(&pool, queue_id).await, "cancelled");
    let downloads: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&pool)
        .await
        .expect("downloads count");
    assert_eq!(downloads, 0, "una cancelación no escribe ledger");
    assert!(
        !state.cancellations().cancel(queue_id),
        "el guard del claim liberó el token al salir"
    );
}

// ── 4. `commands/service`: cierre parcial conservando lo importado ──────────

#[derive(Clone, Default)]
struct Collector {
    events: Arc<Mutex<Vec<SyncProgressEvent>>>,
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
    }
}

fn favorite_track(id: i64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": format!("Partial Track {id}"),
        "duration": 200,
        "isrc": format!("QZPART{:07}", id),
        "track_number": 1,
        "media_number": 1,
        "performer": {"id": 501, "name": "Partial Artist"},
        "album": {
            "id": 9100 + id,
            "title": format!("Partial Album {id}"),
            "released_at": 1_600_000_000i64,
            "artist": {"id": 501, "name": "Partial Artist"},
            "tracks": {"total": 1}
        }
    })
}

fn query_offset(target: &str) -> i64 {
    target
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("")
        .split('&')
        .find_map(|pair| pair.strip_prefix("offset="))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn respond(target: &str) -> (u16, String) {
    let path = target
        .split_once('?')
        .map(|(path, _)| path)
        .unwrap_or(target);
    match path.trim_start_matches('/') {
        "favorite/getUserFavorites" if query_offset(target) == 0 => {
            let items: Vec<_> = (1..=50).map(favorite_track).collect();
            (
                200,
                serde_json::json!({"tracks": {"items": items, "total": 100}}).to_string(),
            )
        }
        "favorite/getUserFavorites" => (
            500,
            serde_json::json!({"error": "simulated provider failure"}).to_string(),
        ),
        "user/get" => (200, serde_json::json!({"id": 12345}).to_string()),
        _ => (404, "{\"error\":\"unexpected request\"}".to_string()),
    }
}

async fn serve_one(mut socket: TcpStream) {
    let mut buffer = vec![0u8; 32768];
    let read = socket.read(&mut buffer).await.unwrap_or(0);
    let request = String::from_utf8_lossy(&buffer[..read]).to_string();
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let (status, body) = respond(&target);
    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        if (200..300).contains(&status) { "OK" } else { "Error" },
        body.len(),
        body
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.flush().await;
}

async fn spawn_mock() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve_one(socket));
        }
    });
    format!("http://{address}")
}

#[tokio::test]
async fn service_parcial_conserva_lo_importado_y_cierra_partial_failure() {
    let _env = lock_env();
    let _ = crypto::init_crypto([42u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");

    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .expect("qobuz service seeded");
    let credentials = serde_json::json!({
        "user_auth_token": "partial_token_0123456789",
        "user_id": "12345"
    })
    .to_string();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active) \
         VALUES (?, 'Partial Qobuz', ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(crypto::encrypt(&credentials).expect("encrypt credentials"))
    .fetch_one(&pool)
    .await
    .expect("account fixture");

    let base = spawn_mock().await;
    std::env::set_var(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );

    let collector = Collector::default();
    let result = perform_sync_service_with_emitter(
        &pool,
        "qobuz",
        Some(account_id),
        Some(prefs_solo_favoritos()),
        Some(&collector),
    )
    .await;
    std::env::remove_var(syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV);

    let result = result.expect("un cierre parcial no es Err");
    assert!(
        result.success,
        "parcial conserva lo importado: {}",
        result.message
    );
    assert_eq!(result.sync_outcome.as_deref(), Some("partial_failure"));
    assert_eq!(result.favorite_tracks_total, 50);
    assert_eq!(result.imported_tracks_total, 50);
    assert_eq!(
        result.errors.len(),
        1,
        "un hueco registrado: {:?}",
        result.errors
    );
    assert!(
        result.errors[0].contains("Qobuz favorites error"),
        "hueco de la página: {:?}",
        result.errors
    );
    assert!(
        result
            .message
            .contains("with 1 skipped item(s) (0 expansion failures)"),
        "mensaje parcial: {}",
        result.message
    );

    // Lo importado sobrevive y el snapshot de colección no certifica completitud.
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&pool)
        .await
        .expect("tracks count");
    assert_eq!(tracks, 50, "la página completa se conserva");
    let entries: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_entries")
        .fetch_one(&pool)
        .await
        .expect("library entries");
    assert_eq!(entries, 50);
    let snapshot: (Option<i64>, i64, String) = sqlx::query_as(
        "SELECT reported_total, imported_total, completeness FROM account_import_counts \
         WHERE account_id = ? AND collection = 'favorites'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .expect("import count snapshot");
    assert_eq!(snapshot.0, Some(100), "el proveedor declaró 100");
    assert_eq!(snapshot.1, 50, "se importaron 50");
    assert_eq!(
        snapshot.2, "partial",
        "el snapshot no certifica completitud"
    );

    let events = collector.events();
    assert_eq!(
        events.first().map(|event| event.phase.as_str()),
        Some("authenticating")
    );
    let terminal = events.last().expect("evento terminal");
    assert!(terminal.terminal);
    assert_eq!(terminal.status, "completed");
    assert_eq!(terminal.favorite_tracks_total, 50);
}
