//! #450 (split de #127): caracterización externa de `worker`, `qobuz` y
//! `commands/service` antes de tocarlos.
//!
//! La suite fija tres bordes que el split pide expresamente:
//!
//! 1. **Fixture 30k**: el catálogo Qobuz se encola en lotes de
//!    `ENQUEUE_BATCH_SIZE` con un presupuesto declarado
//!    ([`fixture::TOTAL_ENQUEUE_BUDGET`]); no repite la carga de #82 (motor de
//!    sincronización), sino la entrada de descargas.
//! 2. **Estados parciales y cancelación**: el job de 30k deriva `partial`
//!    cuando conviven completas, fallidas y canceladas; el worker atiende la
//!    pausa/stop y no pisa una fila cancelada en la ventana claim → register.
//! 3. **Qobuz y service desde fuera**: la resolución de token recorre los
//!    estados parciales de credenciales sin red, y `commands/service` conserva
//!    lo importado cuando una página falla, cerrando como `partial_failure`
//!    con snapshot `partial`.
//!
//! Sin editar `commands/service.rs`, sin red externa (solo loopback simulado),
//! con migraciones reales sobre `sqlite::memory:` y sin datos personales.

mod scale_enqueue_fixture;

use scale_enqueue_fixture as fixture;

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use syncify_tauri_lib::commands::{
    perform_sync_service_with_emitter, ImportPreferences, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::jobs;
use syncify_tauri_lib::download::qobuz::{QobuzAuthStatus, QobuzDownloader};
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

// ── 1. Fixture 30k: encolado por lotes con presupuesto declarado ─────────────

#[tokio::test]
async fn fixture_30k_encola_por_lotes_dentro_del_presupuesto() {
    let pool = fixture::migrated_pool().await;
    let ids = fixture::seed_qobuz_catalog(&pool, fixture::TRACKS).await;
    let job_id = fixture::create_selection_job(&pool, &ids, "Fixture 30k").await;

    let report = fixture::enqueue_in_batches(&pool, job_id, &ids).await;
    fixture::finish_job_enqueue(&pool, job_id, report.enqueued).await;
    fixture::assert_within_budget(&report);

    assert_eq!(
        report.enqueued,
        fixture::TRACKS,
        "el fixture encola exactamente las 30.000 pistas"
    );
    assert_eq!(
        report.batches.len(),
        fixture::TRACKS as usize / fixture::ENQUEUE_BATCH_SIZE,
        "30.000 / {} = 60 lotes explícitos",
        fixture::ENQUEUE_BATCH_SIZE
    );
    assert!(
        report
            .batches
            .iter()
            .all(|batch| batch.rows == fixture::ENQUEUE_BATCH_SIZE),
        "todos los lotes tienen el tamaño declarado: {:?}",
        report
            .batches
            .iter()
            .map(|batch| batch.rows)
            .collect::<Vec<_>>()
    );
    assert!(
        report
            .batches
            .iter()
            .all(|batch| batch.enqueued == batch.rows as i64),
        "ningún lote se queda corto: {:?}",
        report
            .batches
            .iter()
            .map(|batch| (batch.rows, batch.enqueued))
            .collect::<Vec<_>>()
    );

    let (rows, distinct_positions, first_position, last_position): (i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COUNT(*), COUNT(DISTINCT position), MIN(position), MAX(position) \
             FROM download_queue WHERE job_id = ? AND status = 'queued'",
        )
        .bind(job_id)
        .fetch_one(&pool)
        .await
        .expect("queue counters");
    assert_eq!(rows, fixture::TRACKS, "filas encoladas");
    assert_eq!(
        distinct_positions,
        fixture::TRACKS,
        "una posición única por pista"
    );
    assert_eq!(first_position, 1);
    assert_eq!(last_position, fixture::TRACKS);
}

// ── 2. Worker: parcial y cancelación sobre la cola de 30k ───────────────────

#[tokio::test]
async fn worker_deriva_parcial_y_cancela_la_cola_de_30k() {
    let pool = fixture::migrated_pool().await;
    let ids = fixture::seed_qobuz_catalog(&pool, fixture::TRACKS).await;
    let job_id = fixture::create_selection_job(&pool, &ids, "Parcial 30k").await;
    let report = fixture::enqueue_in_batches(&pool, job_id, &ids).await;
    fixture::finish_job_enqueue(&pool, job_id, report.enqueued).await;
    assert_eq!(report.enqueued, fixture::TRACKS);

    // 10.000 completas + 10.000 fallidas + 5.000 canceladas + 5.000 pendientes:
    // el estado parcial se deriva de la cola, no de un contador de la corrida.
    for (status, from, to) in [
        ("complete", 1_i64, 10_000_i64),
        ("failed", 10_001, 20_000),
        ("cancelled", 20_001, 25_000),
    ] {
        sqlx::query(
            "UPDATE download_queue SET status = ? WHERE job_id = ? AND position BETWEEN ? AND ?",
        )
        .bind(status)
        .bind(job_id)
        .bind(from)
        .bind(to)
        .execute(&pool)
        .await
        .expect("queue status fixture");
    }

    let running_job = jobs::refresh_job_status(&pool, job_id, Some(true))
        .await
        .expect("refresh job")
        .expect("job exists");
    assert_eq!(
        running_job.status, "running",
        "con 5.000 pendientes el job no es terminal"
    );
    assert_eq!(running_job.completed_count, 10_000);
    assert_eq!(running_job.failed_count, 10_000);

    let snapshot = jobs::progress_snapshot(&pool, job_id)
        .await
        .expect("progress snapshot")
        .expect("job exists");
    assert_eq!(snapshot.total, fixture::TRACKS);
    assert_eq!(snapshot.completed, 10_000);
    assert_eq!(snapshot.failed, 10_000);
    assert_eq!(snapshot.cancelled, 5_000);
    assert_eq!(snapshot.queued, 5_000);
    assert!(!snapshot.terminal, "el job sigue en curso");
    assert!(
        (snapshot.percent - (25_000.0 / fixture::TRACKS as f64 * 100.0)).abs() < 1e-9,
        "cobertura parcial: {}",
        snapshot.percent
    );

    // Cancelar el job solo toca las pendientes; las 25.000 terminales quedan
    // intactas y el cierre derivado es parcial.
    let outcome = jobs::cancel_job(&pool, job_id)
        .await
        .expect("cancel job")
        .expect("job exists");
    assert_eq!(outcome.cancelled_rows, 5_000, "solo las pendientes");
    assert_eq!(outcome.job.status, "partial");
    assert_eq!(outcome.job.completed_count, 10_000);
    assert_eq!(outcome.job.failed_count, 10_000);

    let final_snapshot = jobs::progress_snapshot(&pool, job_id)
        .await
        .expect("final snapshot")
        .expect("job exists");
    assert_eq!(final_snapshot.queued, 0);
    assert_eq!(final_snapshot.cancelled, 10_000);
    assert!(final_snapshot.terminal, "sin trabajo pendiente cierra");
    assert!(
        (final_snapshot.percent - 100.0).abs() < 1e-9,
        "cobertura final: {}",
        final_snapshot.percent
    );
}

#[tokio::test]
async fn worker_en_pausa_no_reclama_y_stop_cierra_el_loop() {
    let pool = fixture::migrated_pool().await;
    let ids = fixture::seed_qobuz_catalog(&pool, 1).await;
    let queue_id = insert_queue_row(&pool, ids[0], "queued").await;

    let state = DownloadWorkerState::new(2);
    state.pause();
    assert!(state.is_paused());
    let paused_status = state.status();
    assert!(paused_status.running);
    assert!(paused_status.paused);
    assert_eq!(paused_status.active_downloads, 0);
    assert_eq!(paused_status.max_concurrent, 2);

    let worker = DownloadWorker::new(pool.clone(), state.clone());
    let handle = tokio::spawn({
        let worker = worker.clone();
        async move { worker.run().await }
    });

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        queue_status(&pool, queue_id).await,
        "queued",
        "en pausa el loop no reclama"
    );
    assert_eq!(state.active_downloads(), 0);

    state.stop();
    tokio::time::timeout(Duration::from_secs(30), handle)
        .await
        .expect("stop cierra el loop")
        .expect("worker run joins");
    assert!(state.is_stopped());
    assert!(!state.status().running);
    assert_eq!(
        queue_status(&pool, queue_id).await,
        "queued",
        "stop no toca la cola"
    );

    // `wait_if_paused` despierta al parar en vez de quedarse colgado.
    let waiting = DownloadWorkerState::new(1);
    waiting.pause();
    let waiter_state = waiting.clone();
    let waiter = tokio::spawn(async move { waiter_state.wait_if_paused().await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiter.is_finished(), "sigue esperando la pausa");
    waiting.stop();
    tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("stop despierta wait_if_paused")
        .expect("waiter joins");
}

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

// ── 3. Qobuz: resolución de token y sus estados parciales, sin red ──────────

async fn set_credentials(pool: &SqlitePool, account_id: i64, credentials: &str) {
    let encrypted = crypto::encrypt(credentials).expect("encrypt credentials");
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(encrypted)
        .bind(account_id)
        .execute(pool)
        .await
        .expect("account credentials fixture");
}

async fn set_raw_credentials(pool: &SqlitePool, account_id: i64, raw: &str) {
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(raw)
        .bind(account_id)
        .execute(pool)
        .await
        .expect("raw credentials fixture");
}

fn requires_auth_message(result: Result<String, QobuzAuthStatus>) -> String {
    match result {
        Ok(token) => panic!("se esperaba RequiresAuth, llegó el token {token:?}"),
        Err(QobuzAuthStatus::RequiresAuth(message)) => message,
    }
}

#[tokio::test]
async fn qobuz_token_recorre_los_estados_parciales_de_credenciales() {
    let _env = lock_env();
    std::env::remove_var("QOBUZ_USER_TOKEN");
    let _ = crypto::init_crypto([42u8; 32]);

    let pool = fixture::migrated_pool().await;
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .expect("qobuz service seeded");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active) \
         VALUES (?, 'Token characterization', '', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(&pool)
    .await
    .expect("account fixture");

    let downloader = QobuzDownloader::new();

    // Las tres claves que el árbol acepta, en el orden del contrato.
    for (credentials, expected) in [
        (
            r#"{"user_auth_token":"qobuz_user_token_0123456789"}"#,
            "qobuz_user_token_0123456789",
        ),
        (
            r#"{"auth_token":"qobuz_auth_token_0123456789"}"#,
            "qobuz_auth_token_0123456789",
        ),
        (
            r#"{"access_token":"qobuz_access_token_0123456789"}"#,
            "qobuz_access_token_0123456789",
        ),
        (
            r#"{"user_auth_token":"  qobuz_trimmed_token_0123456789  "}"#,
            "qobuz_trimmed_token_0123456789",
        ),
    ] {
        set_credentials(&pool, account_id, credentials).await;
        let token = downloader
            .resolve_token_for_account(&pool, Some(account_id))
            .await
            .expect("token viable");
        assert_eq!(token, expected, "credenciales {credentials}");
    }

    // Valores no viables: artefactos de cookie, cortos, JWT y con espacios.
    for credentials in [
        r#"{"user_auth_token":"browser_cookies"}"#,
        r#"{"user_auth_token":"short"}"#,
        r#"{"user_auth_token":"eyJhbGciOiJIUzI1NiJ9.payload.signature"}"#,
        r#"{"user_auth_token":"token con espacios internos"}"#,
        r#"{"user_auth_token":""}"#,
        "{}",
    ] {
        set_credentials(&pool, account_id, credentials).await;
        let message = requires_auth_message(
            downloader
                .resolve_token_for_account(&pool, Some(account_id))
                .await,
        );
        assert!(
            message.contains("No valid Qobuz auth token"),
            "credenciales {credentials}: {message}"
        );
    }

    // El fallback de entorno solo entra cuando el token guardado no es viable.
    set_credentials(
        &pool,
        account_id,
        r#"{"user_auth_token":"browser_cookies"}"#,
    )
    .await;
    std::env::set_var("QOBUZ_USER_TOKEN", "qobuz_env_token_0123456789");
    let env_token = downloader
        .resolve_token_for_account(&pool, Some(account_id))
        .await
        .expect("token de entorno viable");
    assert_eq!(env_token, "qobuz_env_token_0123456789");
    std::env::remove_var("QOBUZ_USER_TOKEN");

    // Credenciales ilegibles: base64 inválido e JSON inválido comparten la
    // misma salida accionable, sin intentar login de red.
    set_raw_credentials(&pool, account_id, "no-es-base64").await;
    let message = requires_auth_message(
        downloader
            .resolve_token_for_account(&pool, Some(account_id))
            .await,
    );
    assert!(
        message.contains("Failed to decrypt Qobuz credentials"),
        "descifrado: {message}"
    );

    set_credentials(&pool, account_id, "esto no es json").await;
    let message = requires_auth_message(
        downloader
            .resolve_token_for_account(&pool, Some(account_id))
            .await,
    );
    assert!(
        message.contains("Invalid Qobuz credentials JSON"),
        "json: {message}"
    );

    // Sin cuenta activa: el mensaje de desconexión es el contrato de la UI.
    set_credentials(
        &pool,
        account_id,
        r#"{"user_auth_token":"qobuz_user_token_0123456789"}"#,
    )
    .await;
    sqlx::query("UPDATE accounts SET is_active = 0 WHERE id = ?")
        .bind(account_id)
        .execute(&pool)
        .await
        .expect("deactivate account");
    let message = requires_auth_message(downloader.resolve_token(Some(&pool)).await);
    assert!(
        message.contains("desconectada"),
        "cuenta inactiva: {message}"
    );

    // Un id explícito sigue resolviendo aunque la cuenta no sea la activa: la
    // selección explícita ignora `is_active`, solo la ruta por defecto filtra.
    let explicit_token = downloader
        .resolve_token_for_account(&pool, Some(account_id))
        .await
        .expect("el id explícito no filtra is_active");
    assert_eq!(explicit_token, "qobuz_user_token_0123456789");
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
