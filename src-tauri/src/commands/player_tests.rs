//! Caracterización offline del camino de audio (P6 Fase A, delante del
//! refactor de ADR-0024).
//!
//! Congela, sin red y sin dispositivo de audio, lo que la Fase B va a mover:
//!
//! 1. La orquestación de `player_load_track`: rama local, cancelación por
//!    generación, error agregado del resolver y semántica del marcador de
//!    caché (`.done`).
//! 2. La frontera de streaming y los seeks pendientes (`player_seek` +
//!    `guard_stream_frontier`) con sus márgenes exactos.
//! 3. La descarga progresiva contra un servidor HTTP falso en 127.0.0.1
//!    (`spawn_stream_download`): objetivo de prime (piso 256 KiB, techo 8 MiB,
//!    fallback 4 MiB sin Content-Length), escritura de chunks, marcador al
//!    terminar, cancelación a mitad y error de red sin re-resolución.
//!
//! El motor se inyecta con el backend simulado de `syncify_player::sim`
//! (reloj virtual: ninguna prueba espera audio real); los ficheros son WAV
//! PCM sintéticos que symphonia decodifica de verdad.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use syncify_player::sim::{SimulatedBackend, VirtualClock};
use syncify_player::{EngineState, PlayerEngine};
use tauri::test::MockRuntime;
use tauri::Manager;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{player_load_queue_entry, player_load_track, player_pause, player_resume, player_seek};
use crate::services::playback_session::{
    guard_stream_frontier, load_path_into_core, load_stream_into_engine, lock_core,
    spawn_stall_refill, spawn_stream_download, FrontierOutcome, PlayerCore, PlayerLoadResult,
    PlayerState, StreamDownloadMode, StreamFillError, STREAM_PENDING_SEEK_TIMEOUT,
};
use crate::services::stream_cache::{self, StreamCacheState, StreamSession};
use crate::services::streaming::{
    DashManifest, ProviderStreamItem, ResolvedStream, StreamSourceInfo, StreamTarget,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const WAV_SAMPLE_RATE: u32 = 8000;

fn sim_engine(clock: &VirtualClock) -> PlayerEngine {
    PlayerEngine::with_backend(Box::new(SimulatedBackend::new(clock.clone())))
}

/// Escribe un WAV PCM mono de 16 bits y devuelve la duración declarada.
fn write_wav_file(path: &Path, sample_rate: u32, seconds: f64) -> f64 {
    let frames = (sample_rate as f64 * seconds).round() as u32;
    let data_len = (frames as usize) * 2;
    let mut bytes = Vec::with_capacity(44 + data_len);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for i in 0..frames {
        let value = (2.0 * std::f64::consts::PI * 440.0 * i as f64 / sample_rate as f64).sin();
        bytes.extend_from_slice(&((value * 0.3 * i16::MAX as f64) as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write wav");
    frames as f64 / sample_rate as f64
}

/// Prefijo de un WAV cuya cabecera declara `declared_len` bytes de datos pero
/// cuyo cuerpo mide `actual_len` (el parcial que el servidor falso envía).
fn wav_prefix(sample_rate: u32, declared_len: u64, actual_len: u64) -> Vec<u8> {
    let data_len = declared_len - 44;
    let mut bytes = Vec::with_capacity(actual_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.resize(actual_len as usize, 0);
    bytes
}

fn marker_path_of(cache_path: &Path) -> std::path::PathBuf {
    cache_path.with_file_name(format!(
        "{}.done",
        cache_path.file_name().unwrap().to_string_lossy()
    ))
}

fn sample_info() -> StreamSourceInfo {
    StreamSourceInfo {
        service_name: "qobuz".to_string(),
        service_track_id: "1".to_string(),
        format: "FLAC".to_string(),
        codec: Some("flac".to_string()),
        container: Some("FLAC".to_string()),
        extension: "flac".to_string(),
        bit_depth: Some(24),
        sample_rate: Some(192000),
        quality_label: "FLAC 24 bits / 192 kHz".to_string(),
        quality_tier: "hires".to_string(),
        source_name: "Qobuz API oficial".to_string(),
        match_method: "direct".to_string(),
    }
}

async fn test_db() -> sqlx::SqlitePool {
    let pool = crate::db::test_migrated_memory_pool().await;
    pool
}

async fn insert_track(db: &sqlx::SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn insert_download(db: &sqlx::SqlitePool, track_id: i64, file_path: &Path) {
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'WAV')")
        .bind(track_id)
        .bind(file_path.to_string_lossy().to_string())
        .execute(db)
        .await
        .unwrap();
}

async fn insert_qobuz_source(db: &sqlx::SqlitePool, track_id: i64) {
    sqlx::query(
        "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) \
         VALUES (2, 'qobuz', 1, 'hires')",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) \
         VALUES (?, 2, '123', 1)",
    )
    .bind(track_id)
    .execute(db)
    .await
    .unwrap();
}

/// App de prueba con `PlayerState` (motor simulado ya inyectado),
/// `StreamCacheState` y `AppState` (BD migrada en memoria).
fn mock_player_app(db: sqlx::SqlitePool, clock: &VirtualClock) -> tauri::App<MockRuntime> {
    mock_player_app_with_resolver(db, clock, None)
}

/// Con `resolver` se instala un doble de resolución de streaming (Fase C:
/// relleno y re-resolución sin red, contra servidores locales).
fn mock_player_app_with_resolver(
    db: sqlx::SqlitePool,
    clock: &VirtualClock,
    resolver: Option<crate::services::playback_session::StreamResolver>,
) -> tauri::App<MockRuntime> {
    let app = tauri::test::mock_app();
    let state = match resolver {
        Some(resolver) => PlayerState::with_resolver(resolver),
        None => PlayerState::default(),
    };
    {
        let mut core = lock_core(&state).expect("player core");
        core.engine = Some(sim_engine(clock));
    }
    app.manage(state);
    app.manage(StreamCacheState::default());
    app.manage(crate::AppState {
        db,
        worker_state: crate::worker::DownloadWorkerState::new(2),
        enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

/// Resolver falso que siempre devuelve la misma URL (con contador de llamadas).
fn fake_resolver(
    url: String,
) -> (
    crate::services::playback_session::StreamResolver,
    Arc<AtomicUsize>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let resolver: crate::services::playback_session::StreamResolver =
        Arc::new(move |_db, _http, _track_id| {
            counted.fetch_add(1, Ordering::SeqCst);
            let url = url.clone();
            Box::pin(async move {
                Ok(crate::services::streaming::ResolvedStream {
                    url,
                    dash: None,
                    info: sample_info(),
                })
            })
        });
    (resolver, calls)
}

fn core_mut<R>(app: &tauri::App<MockRuntime>, f: impl FnOnce(&mut PlayerCore) -> R) -> R {
    let state = app.state::<PlayerState>();
    let mut core = lock_core(&state).expect("player core");
    f(&mut core)
}

async fn load_track(
    app: &tauri::App<MockRuntime>,
    track_id: i64,
    autoplay: bool,
    volume: f64,
) -> Result<PlayerLoadResult, String> {
    player_load_track(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        app.state::<crate::AppState>(),
        track_id,
        autoplay,
        volume,
    )
    .await
}

fn engine_position(app: &tauri::App<MockRuntime>) -> Duration {
    core_mut(app, |core| core.engine.as_ref().expect("engine").position())
}

fn engine_state(app: &tauri::App<MockRuntime>) -> EngineState {
    core_mut(app, |core| core.engine.as_ref().expect("engine").state())
}

fn engine_loaded_path(app: &tauri::App<MockRuntime>) -> Option<std::path::PathBuf> {
    core_mut(app, |core| {
        core.engine
            .as_ref()
            .expect("engine")
            .loaded()
            .map(|l| l.path.clone())
    })
}

/// Repite una comprobación hasta 3 s antes de rendirse.
async fn wait_until(mut condition: impl FnMut() -> bool, what: &str) {
    for _ in 0..150 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condición no alcanzada a tiempo: {what}");
}

// ---------------------------------------------------------------------------
// Servidor HTTP falso local (patrón de tests/songlink_native_engines_test.rs)
// ---------------------------------------------------------------------------

enum ServerStep {
    /// Enviar los siguientes N bytes del cuerpo.
    Send(usize),
    /// Barrera: esperar a que el test libere el paso.
    Wait(tokio::sync::oneshot::Receiver<()>),
    /// Terminar el cuerpo (chunk terminal si es chunked) y cerrar.
    Finish,
    /// Responder un cuerpo completo con 200 y cerrar (una petición por
    /// conexión: init y segmentos de un manifiesto DASH falso).
    Respond(Vec<u8>),
    /// Responder un estado HTTP y cerrar, sin cuerpo de audio.
    Reject(u16),
}

/// Servidor HTTP falso: cada conexión consume la siguiente entrada del
/// guion; sin más guion, la conexión queda abierta sin enviar nada
/// (descarga estancada), como un servidor que deja de responder.
///
/// Todas las respuestas llevan `Connection: close`: el server cierra de
/// verdad tras cada petición y así lo declara, para que hyper no agrupe una
/// conexión muerta y el siguiente reintento falle en el cliente sin llegar
/// a hacerse aceptar (el contador de peticiones sería indeterminista: el
/// flake 8≠9 del issue #274).
struct FakeStreamServer {
    url: String,
    requests: Arc<AtomicUsize>,
    /// Cabeceras crudas de cada petición recibida (para asertar Range).
    headers: Arc<std::sync::Mutex<Vec<String>>>,
}

impl FakeStreamServer {
    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn headers_of(&self, index: usize) -> String {
        self.headers.lock().unwrap()[index].clone()
    }
}

async fn spawn_fake_stream_server(
    content_length: Option<u64>,
    body: Vec<u8>,
    script: Vec<Vec<ServerStep>>,
) -> FakeStreamServer {
    spawn_fake_stream_server_inner(content_length, body, script, true).await
}

async fn spawn_fake_stream_server_inner(
    content_length: Option<u64>,
    body: Vec<u8>,
    script: Vec<Vec<ServerStep>>,
    serve_range: bool,
) -> FakeStreamServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = requests.clone();
    let headers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let headers_sink = headers.clone();
    let body = Arc::new(body);
    // Cada conexión se atiende en su propia tarea: una conexión estancada
    // (Wait sin soltar) no puede impedir atender la siguiente (el relevo por
    // Range llega mientras la primera sigue abierta).
    tokio::spawn(async move {
        let mut script = script.into_iter();
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            counted.fetch_add(1, Ordering::SeqCst);
            let steps = script.next().unwrap_or_default();
            let body = body.clone();
            let headers = headers_sink.clone();
            tokio::spawn(async move {
                let mut stream = stream;
                serve_one(
                    &mut stream,
                    content_length,
                    &body,
                    steps,
                    serve_range,
                    &headers,
                )
                .await;
            });
        }
    });
    FakeStreamServer {
        url: format!("http://{addr}/stream"),
        requests,
        headers,
    }
}

async fn serve_one(
    stream: &mut tokio::net::TcpStream,
    content_length: Option<u64>,
    body: &[u8],
    steps: Vec<ServerStep>,
    serve_range: bool,
    headers_log: &std::sync::Mutex<Vec<String>>,
) {
    // Leer la petición hasta el final de las cabeceras.
    let mut buf = [0u8; 4096];
    let mut seen = 0usize;
    loop {
        let n = stream.read(&mut buf[seen..]).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        seen += n;
        if buf[..seen].windows(4).any(|w| w == b"\r\n\r\n") || seen == buf.len() {
            break;
        }
    }
    let request_head = String::from_utf8_lossy(&buf[..seen]).to_string();
    headers_log.lock().unwrap().push(request_head.clone());

    // Reanudación por Range (Fase C): `Range: bytes=N-` sobre el mismo cuerpo.
    let range_from: Option<u64> = if serve_range {
        request_head
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("range:"))
            .and_then(|line| line.split("bytes=").nth(1))
            .and_then(|spec| spec.trim_end_matches('-').trim().parse().ok())
    } else {
        None
    };
    if let Some(from) = range_from {
        let from = (from as usize).min(body.len());
        let head = format!(
            "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\
             Content-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\n\r\n",
            from,
            body.len() - 1,
            body.len(),
            body.len() - from
        );
        if stream.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        if steps.is_empty() {
            // Sin guion: servir el resto completo y cerrar (reanudación feliz).
            let _ = stream.write_all(&body[from..]).await;
            return;
        }
        // Con guion: los pasos operan desde el offset pedido, para poder
        // estancar la reanudación a mitad del relleno.
        let mut offset = from;
        for step in steps {
            match step {
                ServerStep::Send(n) => {
                    let end = (offset + n).min(body.len());
                    if stream.write_all(&body[offset..end]).await.is_err() {
                        return;
                    }
                    offset = end;
                }
                ServerStep::Wait(rx) => {
                    let _ = rx.await;
                }
                // Respuestas autónomas no se guionizan tras una 206.
                ServerStep::Respond(_) | ServerStep::Reject(_) => return,
                ServerStep::Finish => return,
            }
        }
        std::future::pending::<()>().await;
        return;
    }

    serve_plain(stream, content_length, body, steps).await;
}

/// Flujo no-Range: cabecera 200/chunked según `content_length` y pasos. Las
/// respuestas autónomas (Respond/Reject) sustituyen a la cabecera por
/// defecto: se atienden ANTES de escribirla.
async fn serve_plain(
    stream: &mut tokio::net::TcpStream,
    content_length: Option<u64>,
    body: &[u8],
    steps: Vec<ServerStep>,
) {
    match steps.first() {
        Some(ServerStep::Respond(payload)) => {
            let payload = payload.clone();
            let head = format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\
                 Content-Length: {}\r\n\r\n",
                payload.len()
            );
            if stream.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            let _ = stream.write_all(&payload).await;
            return;
        }
        Some(ServerStep::Reject(status)) => {
            let status = *status;
            let head = format!(
                "HTTP/1.1 {status} Denied\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes()).await;
            return;
        }
        _ => {}
    }
    let mut head = String::from(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n",
    );
    match content_length {
        Some(len) => head.push_str(&format!("Content-Length: {len}\r\n")),
        None => head.push_str("Transfer-Encoding: chunked\r\n"),
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }

    let mut offset = 0usize;
    for step in steps {
        match step {
            ServerStep::Send(n) => {
                let end = (offset + n).min(body.len());
                if stream.write_all(&body[offset..end]).await.is_err() {
                    return;
                }
                offset = end;
            }
            ServerStep::Wait(rx) => {
                let _ = rx.await;
            }
            ServerStep::Finish => {
                if content_length.is_none() {
                    let _ = stream.write_all(b"0\r\n\r\n").await;
                }
                return;
            }
            // Respuestas autónomas: sustituyeron a la cabecera por defecto y
            // nunca llegan aquí.
            ServerStep::Respond(_) | ServerStep::Reject(_) => return,
        }
    }
    // Sin más pasos: mantener la conexión abierta (descarga estancada), como
    // un servidor que deja de enviar sin cerrar.
    std::future::pending::<()>().await;
}

struct RunningDownload {
    session: Arc<StreamSession>,
    ready: tokio::sync::oneshot::Receiver<Result<Option<f64>, String>>,
    server: FakeStreamServer,
    cache_path: std::path::PathBuf,
    /// Mantiene vivo el directorio temporal hasta el final del test.
    _dir: tempfile::TempDir,
}

/// Instala la sesión (seq 1 = generación vigente) y lanza
/// `spawn_stream_download` contra el servidor falso, como hace el comando:
/// el canal `ready` y la tarea viven en la sesión.
async fn spawn_download(
    app: &tauri::App<MockRuntime>,
    content_length: Option<u64>,
    body: Vec<u8>,
    script: Vec<Vec<ServerStep>>,
) -> RunningDownload {
    let server = spawn_fake_stream_server(content_length, body, script).await;
    spawn_download_on(app, server).await
}

/// Igual que `spawn_download`, pero sobre un servidor ya construido (los
/// tests de re-resolución necesitan la URL ANTES de montar la app con su
/// resolver falso).
async fn spawn_download_on(
    app: &tauri::App<MockRuntime>,
    server: FakeStreamServer,
) -> RunningDownload {
    core_mut(app, |core| core.seq = 1);
    let dir = tempfile::tempdir().unwrap();
    let cache_path = dir.path().join("track-1-qobuz-24bit-192000hz.flac");
    let session = StreamSession::new(1, 1, sample_info(), cache_path.clone());
    session.set_transport_intent(false, 1.0);
    app.state::<StreamCacheState>().install(session.clone());
    let (ready_tx, ready) = tokio::sync::oneshot::channel();
    session.install_ready(ready_tx);
    let http = reqwest::Client::new();
    let response = http
        .get(&server.url)
        .send()
        .await
        .expect("GET al servidor falso");
    let handle = spawn_stream_download(
        app.handle().clone(),
        session.clone(),
        response,
        false,
        1.0,
        StreamDownloadMode::Fresh,
    );
    session.set_task(handle);
    RunningDownload {
        session,
        ready,
        server,
        cache_path,
        _dir: dir,
    }
}

// ---------------------------------------------------------------------------
// 1. Orquestación offline de player_load_track
// ---------------------------------------------------------------------------

#[tokio::test]
async fn local_downloaded_file_loads_offline_without_stream_and_bumps_seq() {
    let clock = VirtualClock::new();
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("pista.wav");
    let duration = write_wav_file(&wav, WAV_SAMPLE_RATE, 20.0);
    let db = test_db().await;
    let track_id = insert_track(&db, "Pista local").await;
    insert_download(&db, track_id, &wav).await;
    let app = mock_player_app(db, &clock);

    let result = load_track(&app, track_id, false, 0.8)
        .await
        .expect("carga local");

    assert_eq!(result.seq, 1, "primera generación tras la carga");
    assert!(result.stream.is_none(), "carga local sin info de streaming");
    let loaded_duration = result.duration_sec.expect("duración del WAV");
    assert!((loaded_duration - duration).abs() < 1e-6);

    // El motor quedó cargado con el fichero local, pausado (autoplay = false)
    // y con el volumen pedido.
    assert_eq!(engine_state(&app), EngineState::Paused);
    assert_eq!(engine_loaded_path(&app), Some(wav));
    assert_eq!(engine_position(&app), Duration::ZERO);
    let volume = core_mut(&app, |core| core.engine.as_ref().unwrap().volume());
    assert_eq!(volume, 0.8);
    // Sin sesión de streaming activa.
    assert!(app.state::<StreamCacheState>().current().is_none());
}

#[tokio::test]
async fn provider_queue_entry_streams_without_creating_a_track() {
    let clock = VirtualClock::new();
    let db = test_db().await;
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .expect("Qobuz sembrado");
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, is_active, state, streaming_entitled) \
         VALUES (?, 'Cuenta de prueba', 1, 'enabled', 1)",
    )
    .bind(service_id)
    .execute(&db)
    .await
    .expect("cuenta habilitada");
    let entry_id = crate::commands::playback_queue::perform_enqueue_provider_item(
        &db,
        service_id,
        "qobuz-preview-1",
        false,
    )
    .await
    .expect("encolar efímera");

    let total = 1024 * 1024;
    let body = wav_prefix(WAV_SAMPLE_RATE, total, total);
    let server = spawn_fake_stream_server(
        Some(total),
        body,
        vec![vec![ServerStep::Send(total as usize), ServerStep::Finish]],
    )
    .await;
    let (resolver, resolve_calls) = fake_resolver(server.url.clone());
    let app = mock_player_app_with_resolver(db.clone(), &clock, Some(resolver));
    let cache_dir = tempfile::tempdir().unwrap();
    app.state::<StreamCacheState>()
        .set_cache_dir_override(cache_dir.path().to_path_buf());

    let loaded: PlayerLoadResult = player_load_queue_entry(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        app.state::<crate::AppState>(),
        entry_id.clone(),
        false,
        1.0,
    )
    .await
    .expect("stream de proveedor");

    assert_eq!(loaded.seq, 1);
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    let session = app
        .state::<StreamCacheState>()
        .current()
        .expect("sesión de streaming");
    assert_eq!(session.track_id, 0);
    assert_eq!(
        session.target,
        StreamTarget::Provider(ProviderStreamItem {
            entry_id: entry_id.clone(),
            service_id,
            service_track_id: "qobuz-preview-1".into(),
        })
    );
    assert!(session.started.load(Ordering::SeqCst));
    let stream_state = crate::services::stream_cache::state_payload(&session, None);
    assert_eq!(stream_state.track_id, 0);
    assert_eq!(stream_state.entry_id.as_deref(), Some(entry_id.as_str()));
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&db)
        .await
        .expect("tracks");
    assert_eq!(tracks, 0, "reproducir una efímera no crea Track");
}

#[tokio::test]
async fn provider_queue_entry_revalida_la_cuenta_antes_de_resolver() {
    let clock = VirtualClock::new();
    let db = test_db().await;
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .expect("Qobuz sembrado");
    sqlx::query(
        "INSERT INTO accounts \
         (service_id, display_name, is_active, state, streaming_entitled, invalid_reason) \
         VALUES (?, 'Cuenta desconectada', 1, 'disabled', 1, 'logged_out')",
    )
    .bind(service_id)
    .execute(&db)
    .await
    .expect("cuenta desconectada");
    let entry_id = crate::commands::playback_queue::perform_enqueue_provider_item(
        &db,
        service_id,
        "qobuz-disabled",
        false,
    )
    .await
    .expect("encolar efímera");
    let (resolver, resolve_calls) = fake_resolver("http://127.0.0.1:1".into());
    let app = mock_player_app_with_resolver(db.clone(), &clock, Some(resolver));

    let error = player_load_queue_entry(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        app.state::<crate::AppState>(),
        entry_id.clone(),
        true,
        1.0,
    )
    .await
    .expect_err("preflight de cuenta");

    assert!(error.starts_with("reconnect:"));
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 0);
    let entry = crate::commands::playback_queue::perform_get_queue_entry(&db, &entry_id)
        .await
        .expect("entrada");
    assert!(entry
        .promotion_error
        .as_deref()
        .is_some_and(|reason| reason.starts_with("reconnect:")));
}

#[tokio::test]
async fn deleted_local_file_is_not_taken_as_local_and_falls_to_resolver() {
    let clock = VirtualClock::new();
    let db = test_db().await;
    let track_id = insert_track(&db, "Pista borrada").await;
    insert_download(&db, track_id, Path::new("/no/existe/pista.flac")).await;
    let app = mock_player_app(db, &clock);

    let err = load_track(&app, track_id, true, 1.0)
        .await
        .expect_err("sin fichero local y sin fuentes");

    // Sin candidatas la cascada ISRC sigue evaluándose y su fallo entra en el
    // agregado (mensaje real congelado).
    assert!(
        err.starts_with("NoPlayableSource:"),
        "agregado del resolver sin candidatas: {err}"
    );
    assert!(err.contains("cascada:"), "motivo de la cascada: {err}");
    // Nada se cargó ni se publicó generación nueva.
    assert_eq!(core_mut(&app, |core| core.seq), 0);
    assert_eq!(engine_loaded_path(&app), None);
    assert!(app.state::<StreamCacheState>().current().is_none());
}

#[tokio::test]
async fn resolver_error_is_aggregated_without_network_when_a_qobuz_source_has_no_account() {
    let clock = VirtualClock::new();
    let db = test_db().await;
    let track_id = insert_track(&db, "Pista sin cuenta").await;
    insert_qobuz_source(&db, track_id).await;
    let app = mock_player_app(db, &clock);

    let err = load_track(&app, track_id, true, 1.0)
        .await
        .expect_err("cuenta Qobuz inexistente: el resolver falla sin red");

    // Error agregado: la candidata qobuz falló (sin cuentas) y la cascada ISRC
    // no puede adivinar sin ISRC ni Spotify.
    assert!(
        err.starts_with("NoPlayableSource:"),
        "agregado del resolver: {err}"
    );
    assert!(err.contains("qobuz:"), "motivo por candidata: {err}");
    assert_eq!(core_mut(&app, |core| core.seq), 0);
    assert!(engine_loaded_path(&app).is_none());
    assert!(app.state::<StreamCacheState>().current().is_none());
}

#[tokio::test]
async fn engine_is_only_overwritten_by_the_current_generation() {
    let clock = VirtualClock::new();
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("primera.wav");
    let second = dir.path().join("segunda.wav");
    write_wav_file(&first, WAV_SAMPLE_RATE, 20.0);
    let second_duration = write_wav_file(&second, WAV_SAMPLE_RATE, 30.0);
    let db = test_db().await;
    let app = mock_player_app(db, &clock);

    // Generación vigente: 2, con la primera pista cargada.
    core_mut(&app, |core| {
        core.seq = 2;
        load_path_into_core(core, &first, false, 1.0, Default::default())
            .expect("carga de la pista vigente");
    });
    assert_eq!(engine_loaded_path(&app), Some(first.clone()));

    // Una sesión de una generación superada no puede tocar el motor.
    let stale = StreamSession::new(1, 7, sample_info(), second.clone());
    let err =
        load_stream_into_engine(app.handle(), &stale, true, 1.0).expect_err("generación superada");
    assert_eq!(err, "carga reemplazada por otra pista");
    assert!(!stale.started.load(Ordering::SeqCst));
    assert_eq!(engine_loaded_path(&app), Some(first.clone()));

    // La generación vigente sí.
    let current = StreamSession::new(2, 7, sample_info(), second.clone());
    let loaded = load_stream_into_engine(app.handle(), &current, true, 1.0)
        .expect("carga de la generación vigente");
    assert_eq!(loaded, Some(second_duration));
    assert!(current.started.load(Ordering::SeqCst));
    assert_eq!(engine_loaded_path(&app), Some(second));
}

#[tokio::test]
async fn complete_cache_marker_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track-1-qobuz-24bit-192000hz.flac");
    std::fs::write(&path, vec![0u8; 1024]).unwrap();
    let session = StreamSession::new(1, 1, sample_info(), path.clone());
    session.downloaded_bytes.store(1024, Ordering::SeqCst);

    stream_cache::write_done_marker(&session).expect("marcador");

    // Tamaño exacto + marcador: caché completa reutilizable.
    let info = stream_cache::read_complete_cache(&path).expect("caché completa");
    assert_eq!(
        serde_json::to_value(&info).unwrap(),
        serde_json::to_value(sample_info()).unwrap()
    );

    // Un parcial (tamaño distinto del marcador) NUNCA se reutiliza.
    let mut partial = std::fs::read(&path).unwrap();
    partial.push(0);
    std::fs::write(&path, partial).unwrap();
    assert!(stream_cache::read_complete_cache(&path).is_none());

    // Sin marcador no hay caché completa, aunque el tamaño coincida.
    let other = dir.path().join("sin-marcador.flac");
    std::fs::write(&other, vec![0u8; 1024]).unwrap();
    assert!(stream_cache::read_complete_cache(&other).is_none());
}

#[tokio::test]
async fn done_marker_is_published_atomically_for_readers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track-2-qobuz-24bit-192000hz.flac");
    std::fs::write(&path, vec![0u8; 1024]).unwrap();
    let session = StreamSession::new(1, 2, sample_info(), path.clone());
    session.downloaded_bytes.store(1024, Ordering::SeqCst);

    // La ventana exists()/lectura del test de descarga no puede observar un
    // marcador truncado: cada publicación se lee entera justo después.
    for _ in 0..100 {
        stream_cache::write_done_marker(&session).expect("marcador");
        assert!(stream_cache::read_complete_cache(&path).is_some());
    }

    let leftovers = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".done.tmp-"))
        .count();
    assert_eq!(leftovers, 0, "no deben quedar temporales del marcador");
}

// ---------------------------------------------------------------------------
// 2. Frontera de streaming y seeks pendientes
// ---------------------------------------------------------------------------

/// Escenario frontera: pista de 20 s en el motor, sesión con frontera por
/// bytes a 12.0 s (600 de 1000 bytes) de la generación vigente.
struct FrontierBench {
    app: tauri::App<MockRuntime>,
    session: Arc<StreamSession>,
    clock: VirtualClock,
    _dir: tempfile::TempDir,
}

async fn frontier_bench(autoplay: bool) -> FrontierBench {
    let clock = VirtualClock::new();
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("pista.wav");
    write_wav_file(&wav, WAV_SAMPLE_RATE, 20.0);
    let db = test_db().await;
    let track_id = insert_track(&db, "Pista streaming").await;
    let app = mock_player_app(db, &clock);
    core_mut(&app, |core| {
        load_path_into_core(core, &wav, autoplay, 1.0, Default::default()).expect("motor cargado");
    });
    let session = StreamSession::new(0, track_id, sample_info(), dir.path().join("cache.flac"));
    session.total_bytes.store(1000, Ordering::SeqCst);
    session.downloaded_bytes.store(600, Ordering::SeqCst);
    app.state::<StreamCacheState>().install(session.clone());
    FrontierBench {
        app,
        session,
        clock,
        _dir: dir,
    }
}

impl FrontierBench {
    /// Un paso del ticker sobre la sesión de la generación vigente.
    fn guard(&self) {
        let session = self
            .app
            .state::<StreamCacheState>()
            .for_seq(0)
            .expect("sesión vigente");
        let mut dirty = false;
        let state = self.app.state::<PlayerState>();
        let mut core = lock_core(&state).unwrap();
        let engine = core.engine.as_mut().unwrap();
        guard_stream_frontier(engine, &session, &mut dirty);
    }

    fn set_frontier(&self, downloaded: u64) {
        self.session
            .downloaded_bytes
            .store(downloaded, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn seek_within_frontier_goes_straight_to_engine() {
    // (destino del seek, ¿queda aparcado tras la frontera?)
    for (target, parked) in [(11.0_f64, false), (3.0, false), (11.5, true)] {
        let bench = frontier_bench(true).await;
        let app = &bench.app;

        player_seek(
            app.handle().clone(),
            app.state::<PlayerState>(),
            app.state::<StreamCacheState>(),
            target,
        )
        .expect(if parked {
            "seek aparcado"
        } else {
            "seek directo"
        });

        if !parked {
            // Frontera 12.0: el gate es `sec > frontier - 1.0`, así que un
            // destino por debajo va directo al motor.
            assert_eq!(engine_position(app), Duration::from_secs_f64(target));
            assert_eq!(engine_state(app), EngineState::Playing);
            assert_eq!(bench.session.take_pending_seek(), None);
            assert!(!bench.session.paused_for_buffer.load(Ordering::SeqCst));
        } else {
            // Frontera 12.0 < 11.5 + 3.0: sigue aparcado y pausado por buffer.
            bench.guard();
            assert_eq!(engine_state(app), EngineState::Paused);
            assert_eq!(engine_position(app), Duration::ZERO);
            assert!(bench.session.paused_for_buffer.load(Ordering::SeqCst));

            // Margen congelado: destino + 3.0 = 14.5; la frontera lo alcanza y
            // el seek se aplica, con reanudación (el usuario buscaba sonando).
            bench.set_frontier(725);
            bench.guard();
            assert_eq!(engine_position(app), Duration::from_secs_f64(target));
            assert_eq!(engine_state(app), EngineState::Playing);
            assert_eq!(bench.session.take_pending_seek(), None);
            assert!(!bench.session.paused_for_buffer.load(Ordering::SeqCst));
        }
    }
}

#[tokio::test]
async fn pending_seek_does_not_resume_if_user_sought_while_paused() {
    let bench = frontier_bench(false).await; // restauración: estaba pausada
    let app = &bench.app;
    player_seek(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        11.5,
    )
    .expect("seek aparcado");
    assert!(
        !bench.session.take_resume_after_seek(),
        "buscaba en pausa: no hay reanudación pendiente"
    );

    bench.set_frontier(900);
    bench.guard();
    assert_eq!(engine_position(app), Duration::from_secs_f64(11.5));
    assert_eq!(engine_state(app), EngineState::Paused, "no se reanuda sola");
}

#[tokio::test]
async fn guard_pauses_five_seconds_before_frontier_and_resumes_ten_after() {
    let bench = frontier_bench(true).await;
    let app = &bench.app;

    // (avance del reloj en s, frontera a fijar, estado esperado,
    //  paused_for_buffer esperado si el caso lo afirma)
    let cases: [(f64, Option<u64>, EngineState, Option<bool>); 4] = [
        // Posición 6.9: aún fuera del margen (frontera 12.0 - 5.0 = 7.0).
        (6.9, None, EngineState::Playing, Some(false)),
        // Posición 7.0: pausa por buffer exactamente en el margen de 5 s.
        (0.1, None, EngineState::Paused, Some(true)),
        // Reanudar exige frontera >= posición + 10.0 (17.0); con 16.9 no.
        (0.0, Some(845), EngineState::Paused, None),
        (0.0, Some(850), EngineState::Playing, Some(false)),
    ];

    for (advance, frontier, expected_state, expected_buffer) in cases {
        if advance > 0.0 {
            bench.clock.advance(Duration::from_secs_f64(advance));
        }
        if let Some(bytes) = frontier {
            bench.set_frontier(bytes);
        }
        bench.guard();
        assert_eq!(engine_state(app), expected_state);
        if let Some(expected) = expected_buffer {
            assert_eq!(
                bench.session.paused_for_buffer.load(Ordering::SeqCst),
                expected
            );
        }
    }
}

/// #644: una pausa manual durante el buffering es del usuario; la guarda de
/// frontera no puede reanudar cuando la descarga avanza.
#[tokio::test]
async fn manual_pause_while_buffering_survives_the_frontier_resume() {
    let bench = frontier_bench(true).await;
    let app = &bench.app;

    bench.clock.advance(Duration::from_secs_f64(7.0));
    bench.guard();
    assert_eq!(engine_state(app), EngineState::Paused);
    assert!(bench.session.paused_for_buffer.load(Ordering::SeqCst));

    player_pause(app.state::<PlayerState>(), app.state::<StreamCacheState>())
        .expect("pausa manual");

    bench.set_frontier(900);
    bench.guard();
    assert_eq!(engine_state(app), EngineState::Paused, "sigue pausado");
    assert!(!bench.session.paused_for_buffer.load(Ordering::SeqCst));
}

/// #644: pausar con un seek aparcado no debe reanudar al servirlo.
#[tokio::test]
async fn manual_pause_with_parked_seek_does_not_resume_when_served() {
    let bench = frontier_bench(true).await;
    let app = &bench.app;
    player_seek(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        11.5,
    )
    .expect("seek aparcado");

    player_pause(app.state::<PlayerState>(), app.state::<StreamCacheState>())
        .expect("pausa manual");

    bench.set_frontier(900);
    bench.guard();
    assert_eq!(engine_position(app), Duration::from_secs_f64(11.5));
    assert_eq!(engine_state(app), EngineState::Paused, "no se reanuda sola");
}

// ---------------------------------------------------------------------------
// 2b. Espera acotada del seek pendiente y relleno (Fase C, Q4)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 2b. Espera acotada del seek pendiente y relleno (Fase C, Q4)
// ---------------------------------------------------------------------------

/// Un paso del guard sobre la sesión de la generación vigente, devolviendo lo
/// que pide al ticker (estado de stream o lanzamiento del relleno).
fn frontier_step(app: &tauri::App<MockRuntime>) -> FrontierOutcome {
    let seq = core_mut(app, |core| core.seq);
    let session = app
        .state::<StreamCacheState>()
        .for_seq(seq)
        .expect("sesión vigente");
    let mut dirty = false;
    let state = app.state::<PlayerState>();
    let mut core = lock_core(&state).unwrap();
    let engine = core.engine.as_mut().unwrap();
    guard_stream_frontier(engine, &session, &mut dirty)
}

/// Descarga con el prime ya respondido: motor cargado con la caché parcial.
/// El guion (conexión 1 incluida) vive en el servidor que se pasa aquí.
async fn primed_download_on(
    app: &tauri::App<MockRuntime>,
    server: FakeStreamServer,
) -> RunningDownload {
    let mut download = spawn_download_on(app, server).await;
    let duration = tokio::time::timeout(Duration::from_secs(5), &mut download.ready)
        .await
        .expect("prime en 5 s")
        .expect("oneshot vivo")
        .expect("carga ok");
    assert!(duration.is_some());
    assert!(download.session.started.load(Ordering::SeqCst));
    download
}

#[tokio::test]
async fn stalled_pending_seek_refill_ends_in_completion_or_typed_error() {
    // (nombre, ¿el relleno completa la caché?)
    for completes in [true, false] {
        let clock = VirtualClock::new();
        let db = test_db().await;
        let total = 1024 * 1024;
        let body = wav_prefix(WAV_SAMPLE_RATE, total, total);
        let (_gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
        let (_gate2_tx, gate2_rx) = tokio::sync::oneshot::channel::<()>();
        let refill_steps = if completes {
            // Conexión 2: la petición Range del relevo sirve el resto entero.
            vec![]
        } else {
            // El relleno por Range entrega 4 KiB y vuelve a estancarse.
            vec![ServerStep::Send(4 * 1024), ServerStep::Wait(gate2_rx)]
        };
        let server = spawn_fake_stream_server(
            Some(total),
            body.clone(),
            vec![
                // Conexión 1: 320 KiB (prime en el piso de 256 KiB) y estancamiento.
                vec![ServerStep::Send(320 * 1024), ServerStep::Wait(gate_rx)],
                refill_steps,
            ],
        )
        .await;
        let (resolver, resolve_calls) = fake_resolver(server.url.clone());
        let app = mock_player_app_with_resolver(db, &clock, Some(resolver));

        let download = primed_download_on(&app, server).await;
        let session = download.session.clone();
        // El prime llega a los 256 KiB; el servidor entrega 320 antes de estancarse.
        // Sin esperarlos, el relevo parte de donde vaya el lector en ese instante.
        wait_until(
            || session.downloaded_bytes.load(Ordering::SeqCst) == 320 * 1024,
            "la conexión 1 entregó sus 320 KiB",
        )
        .await;
        // El usuario buscaba sonando: el seek se aparca tras la frontera.
        player_resume(app.state::<PlayerState>()).expect("resume");
        player_seek(
            app.handle().clone(),
            app.state::<PlayerState>(),
            app.state::<StreamCacheState>(),
            40.0,
        )
        .expect("seek aparcado");
        if completes {
            assert!(session.paused_for_buffer.load(Ordering::SeqCst));
            assert!(session.take_resume_after_seek(), "buscaba sonando");
            session.set_resume_after_seek(true);
        }

        // Ventana completa sin progreso: el guard pide el relleno.
        session.age_stall_watch(STREAM_PENDING_SEEK_TIMEOUT + Duration::from_millis(100));
        assert!(matches!(frontier_step(&app), FrontierOutcome::StallRefill));
        assert!(session.refill_attempted_for_test());

        spawn_stall_refill(app.handle().clone(), session.clone())
            .await
            .expect("relleno termina");

        if completes {
            // El relleno devuelto es el spawn del relevo: esperar a que complete.
            wait_until(
                || marker_path_of(&download.cache_path).exists(),
                "caché completada por el relevo",
            )
            .await;

            assert_eq!(download.server.request_count(), 2, "GET inicial + Range");
            assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
            let range_header = download.server.headers_of(1);
            assert!(
                range_header
                    .to_ascii_lowercase()
                    .contains("range: bytes=327680-"),
                "el relevo parte del byte escrito: {range_header}"
            );
            assert_eq!(
                std::fs::read(&download.cache_path).expect("caché final"),
                body,
                "sin duplicación de bytes: el fichero final es exactamente el cuerpo"
            );
            assert!(stream_cache::read_complete_cache(&download.cache_path).is_some());

            // Con la caché completa, el seek aparcado se sirve y se reanuda.
            assert!(matches!(frontier_step(&app), FrontierOutcome::State(_)));
            assert_eq!(engine_position(&app), Duration::from_secs_f64(40.0));
            assert_eq!(engine_state(&app), EngineState::Playing);
            assert!(!session.paused_for_buffer.load(Ordering::SeqCst));
        } else {
            wait_until(
                || session.downloaded_bytes.load(Ordering::SeqCst) == 320 * 1024 + 4 * 1024,
                "el relleno entregó sus 4 KiB",
            )
            .await;

            // El guard observa ese progreso y reinicia la ventana acotada.
            assert!(matches!(frontier_step(&app), FrontierOutcome::Quiet));

            // Segunda ventana sin progreso: error tipado y estado de error.
            session.age_stall_watch(STREAM_PENDING_SEEK_TIMEOUT + Duration::from_millis(100));
            let outcome = frontier_step(&app);
            match outcome {
                FrontierOutcome::State(payload) => {
                    assert_eq!(payload.error, Some(StreamFillError::StillStalled.message()));
                    assert_eq!(payload.pending_seek_sec, None);
                    assert!(!payload.buffering);
                }
                other => panic!("se esperaba el estado de error tipado, fue {other:?}"),
            }
            assert!(session.is_canceled());
            assert!(session.take_pending_seek().is_none());
            assert_eq!(download.server.request_count(), 2);
            assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn download_progress_resets_the_pending_seek_window() {
    let clock = VirtualClock::new();
    let db = test_db().await;
    let total = 1024 * 1024;
    let body = wav_prefix(WAV_SAMPLE_RATE, total, total);
    let (_gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
    let server = spawn_fake_stream_server(
        Some(total),
        body,
        vec![vec![
            ServerStep::Send(320 * 1024),
            ServerStep::Wait(gate_rx),
            ServerStep::Send(64 * 1024),
        ]],
    )
    .await;
    let (resolver, _resolve_calls) = fake_resolver(server.url.clone());
    let app = mock_player_app_with_resolver(db, &clock, Some(resolver));

    let download = primed_download_on(&app, server).await;
    let session = download.session.clone();
    player_seek(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        40.0,
    )
    .expect("seek aparcado");

    // La ventana envejece pero la descarga avanza: no hay estancamiento.
    session.age_stall_watch(STREAM_PENDING_SEEK_TIMEOUT + Duration::from_millis(100));
    drop(_gate_tx);
    wait_until(
        || session.downloaded_bytes.load(Ordering::SeqCst) == 384 * 1024,
        "la descarga avanzó dentro de la ventana",
    )
    .await;
    assert!(matches!(frontier_step(&app), FrontierOutcome::Quiet));
    assert!(
        !session.refill_attempted_for_test(),
        "con progreso no se consume la re-resolución"
    );
    assert_eq!(session.take_pending_seek(), Some(40.0));
}

#[tokio::test]
async fn stall_refill_before_prime_restarts_download_and_answers_ready() {
    let clock = VirtualClock::new();
    let dir = tempfile::tempdir().unwrap();
    let previous = dir.path().join("anterior.wav");
    write_wav_file(&previous, WAV_SAMPLE_RATE, 20.0);
    let total = 2 * 1024 * 1024;
    let body = wav_prefix(WAV_SAMPLE_RATE, total, total);
    let (_gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
    let (_gate2_tx, gate2_rx) = tokio::sync::oneshot::channel::<()>();
    let server = spawn_fake_stream_server(
        Some(total),
        body,
        vec![
            // Conexión 1: 128 KiB, por debajo del piso de prime (256 KiB).
            vec![ServerStep::Send(128 * 1024), ServerStep::Wait(gate_rx)],
            // Conexión 2 (reinicio): supera el piso y el prime responde.
            vec![ServerStep::Send(512 * 1024), ServerStep::Wait(gate2_rx)],
        ],
    )
    .await;
    let (resolver, resolve_calls) = fake_resolver(server.url.clone());
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));

    // El motor carga la pista ANTERIOR: la sesión aún no ha primado.
    core_mut(&app, |core| {
        load_path_into_core(core, &previous, false, 1.0, Default::default()).expect("carga previa");
    });

    // Sesión instalada con su canal ready, como la deja `open`.
    core_mut(&app, |core| core.seq = 1);
    let cache_dir2 = tempfile::tempdir().unwrap();
    let cache_path = cache_dir2.path().join("track-1-qobuz-24bit-192000hz.flac");
    let session = StreamSession::new(1, 1, sample_info(), cache_path.clone());
    session.set_transport_intent(false, 0.5);
    app.state::<StreamCacheState>().install(session.clone());
    let (ready_tx, mut ready) = tokio::sync::oneshot::channel();
    session.install_ready(ready_tx);
    let http = reqwest::Client::new();
    let response = http.get(&server.url).send().await.unwrap();
    let handle = spawn_stream_download(
        app.handle().clone(),
        session.clone(),
        response,
        false,
        1.0,
        StreamDownloadMode::Fresh,
    );
    session.set_task(handle);
    wait_until(
        || session.downloaded_bytes.load(Ordering::SeqCst) == 128 * 1024,
        "descarga inicial estancada bajo el piso",
    )
    .await;

    // Seek aparcado: la frontera sale de la duración de la pista anterior.
    player_seek(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        40.0,
    )
    .expect("seek aparcado");
    session.age_stall_watch(STREAM_PENDING_SEEK_TIMEOUT + Duration::from_millis(100));
    assert!(matches!(frontier_step(&app), FrontierOutcome::StallRefill));

    // El relleno reinicia la descarga desde cero y el prime responde por el
    // ready que la sesión lleva: la carga que espera no se entera del relevo.
    spawn_stall_refill(app.handle().clone(), session.clone())
        .await
        .expect("relleno termina");
    let outcome = tokio::time::timeout(Duration::from_secs(5), &mut ready)
        .await
        .expect("ready del prime del relleno")
        .expect("oneshot vivo");
    let duration = outcome.expect("el prime del relleno responde Ok");
    let expected = (2.0 * 1024.0 * 1024.0 - 44.0) / 2.0 / WAV_SAMPLE_RATE as f64;
    assert!((duration.expect("duración") - expected).abs() < 1e-6);

    assert_eq!(engine_loaded_path(&app), Some(cache_path.clone()));
    let volume = core_mut(&app, |core| core.engine.as_ref().unwrap().volume());
    assert_eq!(volume, 0.5, "el prime reutiliza la intención de transporte");
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.request_count(), 2, "GET inicial + reinicio");
    assert!(
        !server.headers_of(1).to_ascii_lowercase().contains("range:"),
        "el reinicio no usa Range: {}",
        server.headers_of(1)
    );
}

// ---------------------------------------------------------------------------
// 2c. Re-resolución única ante fallo de catálogo (Fase C, 401/403/410)
// ---------------------------------------------------------------------------

fn set_cache_override(app: &tauri::App<MockRuntime>, dir: &Path) {
    app.state::<StreamCacheState>()
        .set_cache_dir_override(dir.to_path_buf());
}

/// Info honesta de un DASH falso (el fixture es FLAC 16 bits / 44.1 kHz).
fn dash_info() -> StreamSourceInfo {
    StreamSourceInfo {
        service_name: "tidal".to_string(),
        service_track_id: "1".to_string(),
        format: "FLAC".to_string(),
        codec: Some("flac".to_string()),
        container: Some("ISOBMFF".to_string()),
        extension: "flac".to_string(),
        bit_depth: Some(16),
        sample_rate: Some(44_100),
        quality_label: "FLAC 16 bits / 44.1 kHz".to_string(),
        quality_tier: "lossless".to_string(),
        source_name: "Tidal API".to_string(),
        match_method: "direct".to_string(),
    }
}

/// Resolver falso que siempre devuelve el mismo manifiesto DASH falso (con
/// contador de llamadas), servido por el servidor de guion.
fn fake_dash_resolver(
    base_url: String,
    total_segments: u32,
) -> (
    crate::services::playback_session::StreamResolver,
    Arc<AtomicUsize>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let resolver: crate::services::playback_session::StreamResolver =
        Arc::new(move |_db, _http, _track_id| {
            counted.fetch_add(1, Ordering::SeqCst);
            let init_url = format!("{base_url}/init");
            let media_template = format!("{base_url}/seg_$Number$");
            Box::pin(async move {
                Ok(ResolvedStream {
                    url: init_url.clone(),
                    dash: Some(DashManifest {
                        init_url,
                        media_template,
                        total_segments,
                    }),
                    info: dash_info(),
                })
            })
        });
    (resolver, calls)
}

/// Divide el fixture fMP4 en (init, segmentos moof+mdat), como hace el test
/// del propio conversor.
fn fmp4_fixture() -> (Vec<u8>, Vec<Vec<u8>>) {
    fn split(data: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let mut init: Vec<u8> = Vec::new();
        let mut segments: Vec<Vec<u8>> = Vec::new();
        let mut current: Option<Vec<u8>> = None;
        let mut pos = 0usize;
        while pos + 8 <= data.len() {
            let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            if size < 8 || pos + size > data.len() {
                break;
            }
            let typ = &data[pos + 4..pos + 8];
            let end = pos + size;
            match typ {
                b"moof" => current = Some(data[pos..end].to_vec()),
                b"mdat" => {
                    if let Some(mut seg) = current.take() {
                        seg.extend_from_slice(&data[pos..end]);
                        segments.push(seg);
                    }
                }
                _ => {
                    if segments.is_empty() && current.is_none() {
                        init.extend_from_slice(&data[pos..end]);
                    }
                }
            }
            pos = end;
        }
        (init, segments)
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/syncify-fmp4-flac/tests/fixtures/tiny-fmp4-flac.m4a");
    let data = std::fs::read(&path).expect("fixture fmp4");
    split(&data)
}

#[tokio::test]
async fn catalog_401_at_open_re_resolves_once_and_only_the_first_recovers() {
    let total = 1024 * 1024;
    let body = wav_prefix(WAV_SAMPLE_RATE, total, total);

    for succeeds in [true, false] {
        let clock = VirtualClock::new();
        let steps = if succeeds {
            vec![
                vec![ServerStep::Reject(401)],
                vec![ServerStep::Send(total as usize), ServerStep::Finish],
            ]
        } else {
            vec![vec![ServerStep::Reject(401)], vec![ServerStep::Reject(401)]]
        };
        let server = spawn_fake_stream_server(Some(total), body.clone(), steps).await;
        let (resolver, resolve_calls) = fake_resolver(server.url.clone());
        let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
        let cache_root = tempfile::tempdir().unwrap();
        set_cache_override(&app, cache_root.path());

        if succeeds {
            let result = load_track(&app, 1, true, 0.9)
                .await
                .expect("carga con re-resolución");
            assert_eq!(result.seq, 1);
            assert!(result.stream.is_some());
        } else {
            let err = load_track(&app, 1, true, 1.0)
                .await
                .expect_err("dos 401: error como hoy");
            assert!(
                err.starts_with("El proveedor rechazó el stream (HTTP 401"),
                "mensaje congelado del fallo final: {err}"
            );
        }
        assert_eq!(
            resolve_calls.load(Ordering::SeqCst),
            2,
            "una re-resolución tras el 401"
        );
        assert_eq!(server.request_count(), 2, "GET 401 + GET correcto");

        if succeeds {
            let cache_path = cache_root.path().join("track-1-qobuz-24bit-192000hz.flac");
            wait_until(
                || marker_path_of(&cache_path).exists(),
                "caché completada tras el reintento",
            )
            .await;
            assert_eq!(engine_loaded_path(&app), Some(cache_path));
            assert_eq!(engine_state(&app), EngineState::Playing);
        } else {
            assert_eq!(
                core_mut(&app, |core| core.seq),
                0,
                "el fallo del GET no publica generación"
            );
            assert!(app.state::<StreamCacheState>().current().is_none());
        }
    }
}

#[tokio::test]
async fn non_catalog_error_at_open_does_not_re_resolve() {
    let clock = VirtualClock::new();
    let server = spawn_fake_stream_server(
        Some(1024),
        vec![0u8; 1024],
        vec![vec![ServerStep::Reject(500)]],
    )
    .await;
    let (resolver, resolve_calls) = fake_resolver(server.url.clone());
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));

    let err = load_track(&app, 1, true, 1.0)
        .await
        .expect_err("500 no re-resuelve");
    assert!(err.contains("HTTP 500"), "fallo final: {err}");
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn dash_catalog_401_mid_download_re_resolves_once_and_continues() {
    let clock = VirtualClock::new();
    let (init, segments) = fmp4_fixture();
    assert_eq!(segments.len(), 4, "el fixture trae 4 segmentos");
    let server = spawn_fake_stream_server(
        None,
        Vec::new(),
        vec![
            vec![ServerStep::Respond(init.clone())],
            vec![ServerStep::Respond(segments[0].clone())],
            // El segmento 2 falla tres veces (reintentos por petición)...
            vec![ServerStep::Reject(401)],
            vec![ServerStep::Reject(401)],
            vec![ServerStep::Reject(401)],
            // ...y tras la re-resolución continúa desde el segmento 2.
            vec![ServerStep::Respond(init.clone())],
            vec![ServerStep::Respond(segments[1].clone())],
            vec![ServerStep::Respond(segments[2].clone())],
            vec![ServerStep::Respond(segments[3].clone())],
        ],
    )
    .await;
    let (resolver, resolve_calls) = fake_dash_resolver(server.url.clone(), 4);
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
    let cache_root = tempfile::tempdir().unwrap();
    set_cache_override(&app, cache_root.path());

    let result = load_track(&app, 1, false, 1.0)
        .await
        .expect("carga DASH con re-resolución");
    assert!(result.stream.is_some());
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 2);
    assert_eq!(server.request_count(), 9, "init+seg1+3 fallos+init+seg2-4");

    let cache_path = cache_root.path().join("track-1-tidal-16bit-44100hz.flac");
    wait_until(
        || marker_path_of(&cache_path).exists(),
        "DASH completado tras el reintento",
    )
    .await;
    let session = app.state::<StreamCacheState>().current().expect("sesión");
    assert!(session.complete.load(Ordering::SeqCst));
    assert_eq!(session.segments_done(), 4);

    // El FLAC recompuesto (cabecera + frames de los 4 segmentos) es byte a
    // byte el fichero de caché: la reanudación no duplicó ni perdió frames.
    let info = syncify_fmp4_flac::read_init(&init).expect("init FLAC");
    let mut expected: Vec<u8> = Vec::new();
    syncify_fmp4_flac::write_flac_header(&mut expected, &info).expect("cabecera");
    for segment in &segments {
        syncify_fmp4_flac::demux_segment(&init, segment, &mut |frame| {
            expected.extend_from_slice(frame);
            Ok(())
        })
        .expect("demux");
    }
    assert_eq!(
        std::fs::read(&cache_path).expect("caché final"),
        expected,
        "el FLAC recompuesto es idéntico al esperado"
    );
}

// ---------------------------------------------------------------------------
// 2d. Parciales reanudables (Fase C): validación de cabecera y reanudación
// ---------------------------------------------------------------------------

fn partial_marker_path_of(cache_path: &Path) -> std::path::PathBuf {
    cache_path.with_file_name(format!(
        "{}.partial",
        cache_path.file_name().unwrap().to_string_lossy()
    ))
}

/// FLAC nativo completo reconstruido del fixture fMP4 (cabecera + frames), y
/// el mismo cuerpo truncado a la frontera de los primeros `n` segmentos.
/// Devuelve (completo, prefijo, milisegundos de audio del prefijo).
fn flac_body_and_prefix(n: usize) -> (Vec<u8>, Vec<u8>, u64) {
    let (init, segments) = fmp4_fixture();
    let info = syncify_fmp4_flac::read_init(&init).expect("init FLAC");
    let demux_into = |out: &mut Vec<u8>, segment: &[u8]| -> u64 {
        syncify_fmp4_flac::demux_segment(&init, segment, &mut |frame| {
            out.extend_from_slice(frame);
            Ok(())
        })
        .expect("demux")
    };
    let mut body = Vec::new();
    syncify_fmp4_flac::write_flac_header(&mut body, &info).expect("cabecera");
    for segment in &segments {
        demux_into(&mut body, segment);
    }
    let mut prefix = Vec::new();
    syncify_fmp4_flac::write_flac_header(&mut prefix, &info).expect("cabecera");
    let mut samples = 0u64;
    for segment in segments.iter().take(n) {
        samples += demux_into(&mut prefix, segment);
    }
    let audio_millis = samples * 1000 / info.sample_rate as u64;
    (body, prefix, audio_millis)
}

#[tokio::test]
async fn progressive_partial_resumes_only_with_a_valid_header() {
    let (flac_body, flac_prefix, _audio_millis) = flac_body_and_prefix(2);
    let wav_body = wav_prefix(WAV_SAMPLE_RATE, 1024 * 1024, 1024 * 1024);

    // (nombre, cuerpo servido, parcial previo, ¿se reanuda por Range?)
    let cases = vec![
        ("parcial válido", flac_body, flac_prefix, true),
        (
            "cabecera inválida",
            wav_body,
            // Un parcial que no es audio (una página de error guardada, por ejemplo).
            b"<html>503 Service Unavailable</html>".to_vec(),
            false,
        ),
    ];

    for (name, body, partial, resumes) in cases {
        let clock = VirtualClock::new();
        let total = body.len() as u64;
        let steps = if resumes {
            vec![vec![]]
        } else {
            vec![vec![ServerStep::Send(total as usize), ServerStep::Finish]]
        };
        let server = spawn_fake_stream_server(Some(total), body.clone(), steps).await;
        let (resolver, resolve_calls) = fake_resolver(server.url.clone());
        let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
        let cache_root = tempfile::tempdir().unwrap();
        set_cache_override(&app, cache_root.path());
        let cache_path = cache_root.path().join("track-1-qobuz-24bit-192000hz.flac");
        std::fs::write(&cache_path, &partial).expect("parcial previo al crash");

        let result = load_track(&app, 1, false, 1.0)
            .await
            .expect("carga con el parcial previo");
        assert!(result.stream.is_some(), "{name}");
        assert_eq!(resolve_calls.load(Ordering::SeqCst), 1, "{name}");
        assert_eq!(server.request_count(), 1, "{name}");

        let headers = server.headers_of(0).to_ascii_lowercase();
        if resumes {
            assert!(
                headers.contains(&format!("range: bytes={}-", partial.len())),
                "{name}: el GET parte del byte recibido: {headers}"
            );
        } else {
            assert!(
                !headers.contains("range:"),
                "{name}: el parcial inválido no se reanuda: {headers}"
            );
        }

        wait_until(
            || marker_path_of(&cache_path).exists(),
            "caché completada tras el parcial",
        )
        .await;
        assert_eq!(
            std::fs::read(&cache_path).expect("caché final"),
            body,
            "{name}: sin duplicación ni herencia de bytes del parcial"
        );
        assert!(
            stream_cache::read_complete_cache(&cache_path).is_some(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn server_without_range_support_discards_the_partial_and_redownloads() {
    let clock = VirtualClock::new();
    let (body, prefix, _audio_millis) = flac_body_and_prefix(2);
    let total = body.len() as u64;
    // Conexión 1: 200 sin soporte de Range ante el GET con Range. Conexión 2:
    // el re-GET sin Range descarga el cuerpo completo desde cero.
    let server = spawn_fake_stream_server_inner(
        Some(total),
        body.clone(),
        vec![
            vec![],
            vec![ServerStep::Send(total as usize), ServerStep::Finish],
        ],
        false,
    )
    .await;
    let (resolver, resolve_calls) = fake_resolver(server.url.clone());
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
    let cache_root = tempfile::tempdir().unwrap();
    set_cache_override(&app, cache_root.path());
    let cache_path = cache_root.path().join("track-1-qobuz-24bit-192000hz.flac");
    std::fs::write(&cache_path, &prefix).expect("parcial previo al crash");

    let result = load_track(&app, 1, false, 1.0)
        .await
        .expect("carga con el parcial descartado por falta de Range");
    assert!(result.stream.is_some());
    assert_eq!(
        resolve_calls.load(Ordering::SeqCst),
        1,
        "un 200 no es fallo de catálogo: sin re-resolución"
    );
    assert_eq!(
        server.request_count(),
        2,
        "GET con Range + re-GET sin Range"
    );
    assert!(
        server.headers_of(0).to_ascii_lowercase().contains("range:"),
        "el primer intento parte del byte recibido: {}",
        server.headers_of(0)
    );
    assert!(
        !server.headers_of(1).to_ascii_lowercase().contains("range:"),
        "tras el 200 el parcial se descarta y el re-GET no lleva Range: {}",
        server.headers_of(1)
    );
    // El marcador de done aparece un instante antes de que el estado se
    // asiente (cache registrada como completa): el polling espera el estado
    // final, que es justo lo que afirman las aserciones de abajo.
    wait_until(
        || stream_cache::read_complete_cache(&cache_path).is_some(),
        "caché completada tras el descarte del parcial",
    )
    .await;
    assert_eq!(
        std::fs::read(&cache_path).expect("caché final"),
        body,
        "el reemplazo desde cero no hereda ni duplica bytes del parcial"
    );
    assert!(stream_cache::read_complete_cache(&cache_path).is_some());
}

#[tokio::test]
async fn dash_partial_resumes_from_the_next_complete_segment() {
    let clock = VirtualClock::new();
    let (init, segments) = fmp4_fixture();
    let (body, prefix, audio_millis) = flac_body_and_prefix(2);
    let server = spawn_fake_stream_server(
        None,
        Vec::new(),
        vec![
            vec![ServerStep::Respond(init.clone())],
            // La reanudación continúa en el segmento 3: init + seg3 + seg4.
            vec![ServerStep::Respond(segments[2].clone())],
            vec![ServerStep::Respond(segments[3].clone())],
        ],
    )
    .await;
    let (resolver, resolve_calls) = fake_dash_resolver(server.url.clone(), 4);
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
    let cache_root = tempfile::tempdir().unwrap();
    set_cache_override(&app, cache_root.path());
    let cache_path = cache_root.path().join("track-1-tidal-16bit-44100hz.flac");
    std::fs::write(&cache_path, &prefix).expect("parcial DASH previo al crash");
    let marker = serde_json::json!({
        "bytes": prefix.len(),
        "segments_done": 2,
        "audio_millis": audio_millis,
    });
    std::fs::write(partial_marker_path_of(&cache_path), marker.to_string())
        .expect("marcador de parcial");

    let result = load_track(&app, 1, false, 1.0)
        .await
        .expect("carga DASH reanudando el parcial");
    assert!(result.stream.is_some());
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        server.request_count(),
        3,
        "init + seg3 + seg4: nada re-descargado"
    );

    // El marcador de done aparece un instante antes de que el estado se
    // asiente (sesión completa, marcador parcial borrado, cache registrada):
    // el polling espera el estado final, que es justo lo que afirman las
    // aserciones de abajo.
    wait_until(
        || {
            app.state::<StreamCacheState>()
                .current()
                .map(|session| {
                    session.complete.load(Ordering::SeqCst) && session.segments_done() == 4
                })
                .unwrap_or(false)
                && !partial_marker_path_of(&cache_path).exists()
                && stream_cache::read_complete_cache(&cache_path).is_some()
        },
        "DASH completado tras la reanudación",
    )
    .await;
    let session = app.state::<StreamCacheState>().current().expect("sesión");
    assert!(session.complete.load(Ordering::SeqCst));
    assert_eq!(session.segments_done(), 4);
    assert_eq!(
        std::fs::read(&cache_path).expect("caché final"),
        body,
        "el FLAC reanudado por segmentos es idéntico al completo"
    );
    assert!(
        !partial_marker_path_of(&cache_path).exists(),
        "el marcador de parcial desaparece al completar"
    );
    assert!(stream_cache::read_complete_cache(&cache_path).is_some());
}

#[tokio::test]
async fn dash_partial_without_a_valid_marker_is_discarded_and_redownloaded() {
    let clock = VirtualClock::new();
    let (init, segments) = fmp4_fixture();
    let (_body, prefix, _audio_millis) = flac_body_and_prefix(2);
    let server = spawn_fake_stream_server(
        None,
        Vec::new(),
        vec![
            vec![ServerStep::Respond(init.clone())],
            vec![ServerStep::Respond(segments[0].clone())],
            vec![ServerStep::Respond(segments[1].clone())],
            vec![ServerStep::Respond(segments[2].clone())],
            vec![ServerStep::Respond(segments[3].clone())],
        ],
    )
    .await;
    let (resolver, resolve_calls) = fake_dash_resolver(server.url.clone(), 4);
    let app = mock_player_app_with_resolver(test_db().await, &clock, Some(resolver));
    let cache_root = tempfile::tempdir().unwrap();
    set_cache_override(&app, cache_root.path());
    let cache_path = cache_root.path().join("track-1-tidal-16bit-44100hz.flac");
    // Cabecera FLAC válida pero sin marcador de frontera: sin él no hay
    // reanudación fiable (no se sabe qué segmentos están completos).
    std::fs::write(&cache_path, &prefix).expect("parcial sin marcador");

    load_track(&app, 1, false, 1.0)
        .await
        .expect("carga descartando el parcial sin marcador");
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        server.request_count(),
        5,
        "descarga desde cero: init + 4 segmentos"
    );
    wait_until(
        || marker_path_of(&cache_path).exists(),
        "DASH completado desde cero",
    )
    .await;
    let session = app.state::<StreamCacheState>().current().expect("sesión");
    assert_eq!(session.segments_done(), 4);
    assert!(stream_cache::read_complete_cache(&cache_path).is_some());
}

// ---------------------------------------------------------------------------
// 2e. Invalidación de caché al descargar (Fase C): la descarga registrada
//     en `downloads` borra las entradas de streaming de la pista
// ---------------------------------------------------------------------------

#[tokio::test]
async fn invalidate_track_removes_only_that_tracks_cache_entries() {
    let clock = VirtualClock::new();
    let app = mock_player_app(test_db().await, &clock);
    let cache_root = tempfile::tempdir().unwrap();
    set_cache_override(&app, cache_root.path());
    // Dos calidades cacheadas de la pista 1 con sus marcadores, la vecina
    // pista 11 (colisión de prefijo) y una pista ajena.
    let own_entries = [
        "track-1-qobuz-24bit-192000hz.flac",
        "track-1-qobuz-24bit-192000hz.flac.done",
        "track-1-qobuz-24bit-192000hz.flac.partial",
        "track-1-tidal-16bit-44100hz.flac",
        "track-1-tidal-16bit-44100hz.flac.done",
    ];
    let untouched_entries = [
        // El `-` del prefijo evita que `track-1` case con `track-11`.
        "track-11-qobuz-16bit-44100hz.flac",
        "track-11-qobuz-16bit-44100hz.flac.done",
        "track-2-deezer-0bit-320000hz.mp3",
    ];
    for name in own_entries.iter().chain(untouched_entries.iter()) {
        std::fs::write(cache_root.path().join(name), b"audio").unwrap();
    }

    stream_cache::invalidate_track(app.handle(), 1);

    for name in own_entries {
        assert!(
            !cache_root.path().join(name).exists(),
            "{name} debe desaparecer con la descarga de la pista 1"
        );
    }
    for name in untouched_entries {
        assert!(
            cache_root.path().join(name).exists(),
            "{name} no es de la pista 1: no se toca"
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Descarga progresiva contra servidor falso local
// ---------------------------------------------------------------------------

#[tokio::test]
async fn prime_caps_at_8mib_for_large_files() {
    let app = mock_player_app(test_db().await, &VirtualClock::new());
    let (_gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
    // Total 100 MiB: total/10 = 10 MiB > techo, manda el techo de 8 MiB.
    let body = wav_prefix(
        WAV_SAMPLE_RATE,
        100 * 1024 * 1024,
        8 * 1024 * 1024 + 64 * 1024,
    );
    let mut download = spawn_download(
        &app,
        Some(100 * 1024 * 1024),
        body,
        vec![vec![
            ServerStep::Send(8 * 1024 * 1024 - 1),
            ServerStep::Wait(gate_rx),
            ServerStep::Send(64 * 1024),
        ]],
    )
    .await;

    // A 8 MiB - 1 todavía no: el techo es exactamente 8 MiB.
    let not_yet = tokio::time::timeout(Duration::from_millis(300), &mut download.ready).await;
    assert!(not_yet.is_err(), "el techo de 8 MiB debe respetarse");

    drop(_gate_tx);
    let duration = tokio::time::timeout(Duration::from_secs(5), download.ready)
        .await
        .expect("prime en 5 s")
        .expect("oneshot vivo")
        .expect("carga en el motor ok");
    assert!(duration.is_some());
    assert_eq!(engine_loaded_path(&app), Some(download.cache_path.clone()));
}

#[tokio::test]
async fn completed_download_primes_at_eof_and_writes_reusable_marker() {
    let app = mock_player_app(test_db().await, &VirtualClock::new());
    // Fichero pequeño: llega completo antes del objetivo de prime.
    let body = wav_prefix(WAV_SAMPLE_RATE, 100 * 1024, 100 * 1024);
    let download = spawn_download(
        &app,
        Some(100 * 1024),
        body,
        vec![vec![ServerStep::Send(100 * 1024), ServerStep::Finish]],
    )
    .await;

    let duration = tokio::time::timeout(Duration::from_secs(5), download.ready)
        .await
        .expect("prime en 5 s")
        .expect("oneshot vivo")
        .expect("carga en el motor ok");
    let expected = (100.0 * 1024.0 - 44.0) / 2.0 / WAV_SAMPLE_RATE as f64;
    assert!((duration.expect("duración") - expected).abs() < 1e-6);
    wait_until(
        || marker_path_of(&download.cache_path).exists(),
        "marcador .done escrito",
    )
    .await;
    assert!(download.session.complete.load(Ordering::SeqCst));
    assert_eq!(
        download.session.downloaded_bytes.load(Ordering::SeqCst),
        100 * 1024
    );
    assert!(
        stream_cache::read_complete_cache(&download.cache_path).is_some(),
        "el marcador deja la caché reutilizable"
    );
    assert_eq!(engine_loaded_path(&app), Some(download.cache_path.clone()));
}

/// La siguiente pista en streaming se baja mientras suena la actual: al pasar
/// a ella suena sin resolver fuente ni pedir nada a la red.
#[tokio::test]
async fn la_siguiente_pista_adelantada_se_abre_sin_red() {
    let body = wav_prefix(WAV_SAMPLE_RATE, 100 * 1024, 100 * 1024);
    let server = spawn_fake_stream_server(
        Some(100 * 1024),
        body,
        vec![vec![ServerStep::Send(100 * 1024), ServerStep::Finish]],
    )
    .await;
    let (resolver, calls) = fake_resolver(server.url.clone());
    let db = test_db().await;
    let app = mock_player_app_with_resolver(db.clone(), &VirtualClock::new(), Some(resolver));
    let dir = tempfile::tempdir().expect("tmp");
    set_cache_override(&app, dir.path());
    let current = insert_track(&db, "Actual").await;
    let wav = dir.path().join("actual.wav");
    write_wav_file(&wav, WAV_SAMPLE_RATE, 5.0);
    insert_download(&db, current, &wav).await;
    let next = insert_track(&db, "Siguiente").await;
    let seq = load_track(&app, current, true, 1.0).await.unwrap().seq;

    let warmed = app
        .state::<PlayerState>()
        .warm_stream_cache(
            app.handle(),
            &db,
            crate::services::streaming::StreamTarget::Library(next),
            seq,
        )
        .await
        .expect("la siguiente se adelanta");
    assert!(warmed);
    assert_eq!(engine_loaded_path(&app), Some(wav), "sigue la pista actual");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.request_count(), 1);

    let loaded = load_track(&app, next, true, 1.0).await.expect("suena");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no vuelve a resolver");
    assert_eq!(server.request_count(), 1, "no vuelve a pedir el stream");
    assert_eq!(
        loaded.stream.expect("fuente publicada").quality_label,
        sample_info().quality_label
    );
}

#[tokio::test]
async fn pasar_a_otra_pista_cancela_la_descarga_adelantada_sin_dejar_restos() {
    let (release, barrier) = tokio::sync::oneshot::channel();
    let body = wav_prefix(WAV_SAMPLE_RATE, 100 * 1024, 100 * 1024);
    let server = spawn_fake_stream_server(
        Some(100 * 1024),
        body,
        vec![vec![
            ServerStep::Send(10 * 1024),
            ServerStep::Wait(barrier),
            ServerStep::Send(90 * 1024),
            ServerStep::Finish,
        ]],
    )
    .await;
    let (resolver, _calls) = fake_resolver(server.url.clone());
    let db = test_db().await;
    let app = mock_player_app_with_resolver(db.clone(), &VirtualClock::new(), Some(resolver));
    let dir = tempfile::tempdir().expect("tmp");
    let cache_dir = dir.path().join("cache");
    set_cache_override(&app, &cache_dir);
    let current = insert_track(&db, "Actual").await;
    let wav = dir.path().join("actual.wav");
    write_wav_file(&wav, WAV_SAMPLE_RATE, 5.0);
    insert_download(&db, current, &wav).await;
    let next = insert_track(&db, "Siguiente").await;
    let seq = load_track(&app, current, true, 1.0).await.unwrap().seq;

    let handle = app.handle().clone();
    let warm_db = db.clone();
    let warm = tokio::spawn(async move {
        handle
            .state::<PlayerState>()
            .warm_stream_cache(
                &handle,
                &warm_db,
                crate::services::streaming::StreamTarget::Library(next),
                seq,
            )
            .await
    });
    wait_until(|| server.request_count() == 1, "la descarga empezó").await;
    load_track(&app, current, true, 1.0).await.unwrap();
    release.send(()).expect("servidor vivo");

    assert_eq!(warm.await.unwrap(), Ok(false));
    let leftovers: Vec<_> = std::fs::read_dir(&cache_dir)
        .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "restos en la caché: {leftovers:?}");
}

#[tokio::test]
async fn cancel_after_prime_deletes_partial_and_marks_session() {
    let app = mock_player_app(test_db().await, &VirtualClock::new());
    let (_gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
    let body = wav_prefix(WAV_SAMPLE_RATE, 2 * 1024 * 1024, 384 * 1024);
    let mut download = spawn_download(
        &app,
        Some(2 * 1024 * 1024),
        body,
        vec![vec![
            ServerStep::Send(320 * 1024),
            ServerStep::Wait(gate_rx),
            ServerStep::Send(64 * 1024),
        ]],
    )
    .await;
    tokio::time::timeout(Duration::from_secs(5), &mut download.ready)
        .await
        .expect("prime en 5 s")
        .expect("oneshot vivo")
        .expect("carga ok");

    // Reemplazo a mitad de descarga: la sesión se cancela y el parcial muere.
    app.state::<StreamCacheState>().cancel_current();
    drop(_gate_tx);
    wait_until(
        || !download.cache_path.exists(),
        "parcial borrado tras cancelar",
    )
    .await;
    assert!(download.session.is_canceled());
    assert!(!download.session.complete.load(Ordering::SeqCst));
}

#[tokio::test]
async fn output_device_kv_round_trip_and_reset_to_default() {
    let db = test_db().await;
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device(&db)
            .await
            .unwrap(),
        None
    );

    let saved =
        crate::commands::settings::perform_set_player_output_device(&db, Some("  alsa:usb-dac  "))
            .await
            .unwrap();
    assert_eq!(saved.as_deref(), Some("alsa:usb-dac"));
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device(&db)
            .await
            .unwrap()
            .as_deref(),
        Some("alsa:usb-dac")
    );

    let reset = crate::commands::settings::perform_set_player_output_device(&db, None)
        .await
        .unwrap();
    assert_eq!(reset, None);
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device(&db)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn output_device_selection_persists_name_and_preserves_legacy_db_compat() {
    let db = test_db().await;
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device_selection(&db)
            .await
            .unwrap(),
        (None, None)
    );

    // Legacy DB: only `player_output_device` is stored, no name key.
    crate::commands::settings::perform_set_player_output_device(&db, Some("alsa:legacy-dac"))
        .await
        .unwrap();
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device_selection(&db)
            .await
            .unwrap(),
        (Some("alsa:legacy-dac".to_string()), None)
    );

    // Saving both ID and human-readable name persists both keys.
    let saved = crate::commands::settings::perform_set_player_output_device_with_name(
        &db,
        Some("  alsa:usb-dac  "),
        Some("  Schiit Modi USB DAC  "),
    )
    .await
    .unwrap();
    assert_eq!(
        saved,
        (
            Some("alsa:usb-dac".to_string()),
            Some("Schiit Modi USB DAC".to_string())
        )
    );
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device_selection(&db)
            .await
            .unwrap(),
        (
            Some("alsa:usb-dac".to_string()),
            Some("Schiit Modi USB DAC".to_string())
        )
    );

    // Resetting to System Default clears both keys.
    let reset = crate::commands::settings::perform_set_player_output_device_with_name(
        &db,
        None,
        Some("Ignored Name"),
    )
    .await
    .unwrap();
    assert_eq!(reset, (None, None));
    assert_eq!(
        crate::commands::settings::perform_get_player_output_device_selection(&db)
            .await
            .unwrap(),
        (None, None)
    );
}

#[tokio::test]
async fn apply_output_device_hot_switches_and_clears_gapless_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let track_path = dir.path().join("track.wav");
    write_wav_file(&track_path, WAV_SAMPLE_RATE, 10.0);

    let clock1 = VirtualClock::new();
    let state = PlayerState::default();
    {
        let mut core = lock_core(&state).unwrap();
        core.engine = Some(sim_engine(&clock1));
        core.seq = 7;
        load_path_into_core(
            &mut core,
            &track_path,
            true,
            0.8,
            syncify_player::gain::ReplayGain::default(),
        )
        .unwrap();
        core.gapless_next = Some(crate::services::playback_session::PendingGapless {
            entry_id: "next-entry".to_string(),
            path: track_path.clone(),
            target: StreamTarget::Library(99),
            announce_early: true,
        });
    }

    clock1.advance(Duration::from_secs(3));
    let pos_before = state.position().unwrap();
    assert!((pos_before.as_secs_f64() - 3.0).abs() < 0.05);

    let clock2 = VirtualClock::new();
    let dac_status = syncify_player::OutputDeviceStatus {
        requested_id: Some("alsa:usb-dac".to_string()),
        active_id: Some("alsa:usb-dac".to_string()),
        active_name: Some("USB DAC".to_string()),
        using_default: false,
        fallback_reason: None,
    };

    let (status, prefetch_seq) = state
        .apply_output_device(
            Some("alsa:usb-dac".to_string()),
            Some((Box::new(SimulatedBackend::new(clock2)), dac_status.clone())),
            dac_status.clone(),
        )
        .unwrap();

    assert_eq!(status, dac_status);
    assert_eq!(prefetch_seq, Some(7));

    let (running, runtime_status) = state.output_device_runtime_state().unwrap();
    assert!(running);
    assert_eq!(runtime_status, dac_status);

    let pos_after = state.position().unwrap();
    assert!((pos_after.as_secs_f64() - 3.0).abs() < 0.05);

    let core = lock_core(&state).unwrap();
    assert!(core.gapless_next.is_none());
    assert_eq!(core.engine.as_ref().unwrap().state(), EngineState::Playing);
}

#[tokio::test]
async fn controls_do_not_block_during_slow_device_open_in_open_target_once() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("slow-open.wav");
    write_wav_file(&wav, WAV_SAMPLE_RATE, 1.0);

    let db = test_db().await;
    let track_id = insert_track(&db, "Slow Device Open").await;
    insert_download(&db, track_id, &wav).await;

    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let entered_tx = std::sync::Mutex::new(Some(entered_tx));
    let release_rx = std::sync::Mutex::new(Some(release_rx));
    let clock = VirtualClock::new();
    let clock_for_opener = clock.clone();

    let opener: crate::services::playback_session::BackendOpener = Arc::new(move |_device_id| {
        if let Some(tx) = entered_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        if let Some(rx) = release_rx.lock().unwrap().take() {
            let _ = rx.recv();
        }
        Ok((
            Box::new(SimulatedBackend::new(clock_for_opener.clone())),
            syncify_player::OutputDeviceStatus::system_default(),
        ))
    });

    let app = tauri::test::mock_app();
    // Motor aún no iniciado (`engine: None`): `open` deberá abrir el backend.
    app.manage(PlayerState::default().with_backend_opener(opener));
    app.manage(StreamCacheState::default());
    app.manage(crate::AppState {
        db: db.clone(),
        worker_state: crate::worker::DownloadWorkerState::new(2),
        enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });

    let handle = app.handle().clone();
    let db_for_open = db.clone();
    let open_task = tokio::spawn(async move {
        let state = handle.state::<PlayerState>();
        let cache = handle.state::<StreamCacheState>();
        state
            .open(&handle, &cache, &db_for_open, track_id, true, 0.8)
            .await
    });

    // Esperar a que `open_target_once` entre en la apertura lenta del dispositivo.
    tokio::task::spawn_blocking(move || {
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("slow backend opener must be entered");
    })
    .await
    .unwrap();

    // Mientras el dispositivo de audio sigue bloqueado abriéndose, los controles
    // deben adquirir `PlayerCore` y responder de inmediato sin esperar.
    let started = std::time::Instant::now();
    {
        let state = app.state::<PlayerState>();
        let cache = app.state::<StreamCacheState>();
        state.set_volume(0.45).expect("set_volume during slow open");
        state.pause(&cache).expect("pause during slow open");
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(100),
        "controls blocked for {elapsed:?} while audio device was opening"
    );

    // Soltar la apertura y comprobar que la carga termina limpiamente.
    release_tx.send(()).unwrap();
    let result = open_task.await.unwrap().expect("open should succeed");
    assert_eq!(result.seq, 1);
    let state = app.state::<PlayerState>();
    let core = lock_core(&state).unwrap();
    assert_eq!(
        core.engine
            .as_ref()
            .and_then(|e| e.loaded())
            .map(|t| t.path.clone()),
        Some(wav)
    );
    // La pausa y el volumen pulsados durante la carga valen para la pista nueva.
    let engine = core.engine.as_ref().unwrap();
    assert_eq!(engine.state(), EngineState::Paused);
    assert!((engine.volume() - 0.45).abs() < 1e-6);
}

#[tokio::test]
async fn stop_during_track_preparation_leaves_the_player_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("stopped.wav");
    write_wav_file(&wav, WAV_SAMPLE_RATE, 1.0);
    let db = test_db().await;
    let track_id = insert_track(&db, "Stopped While Loading").await;
    insert_download(&db, track_id, &wav).await;

    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let entered_tx = std::sync::Mutex::new(Some(entered_tx));
    let release_rx = std::sync::Mutex::new(release_rx);
    let hook: crate::services::playback_session::PrepareHook = Arc::new(move |_| {
        if let Some(tx) = entered_tx.lock().unwrap().take() {
            let _ = tx.send(());
            let _ = release_rx.lock().unwrap().recv();
        }
    });
    let clock = VirtualClock::new();
    let state = PlayerState::default().with_prepare_hook(hook);
    lock_core(&state).unwrap().engine = Some(sim_engine(&clock));
    let app = tauri::test::mock_app();
    app.manage(state);
    app.manage(StreamCacheState::default());

    let handle = app.handle().clone();
    let open_task = tokio::spawn(async move {
        let state = handle.state::<PlayerState>();
        let cache = handle.state::<StreamCacheState>();
        state.open(&handle, &cache, &db, track_id, true, 0.8).await
    });
    entered_rx.await.unwrap();
    let state = app.state::<PlayerState>();
    state.stop(&app.state::<StreamCacheState>()).unwrap();
    release_tx.send(()).unwrap();
    open_task.await.unwrap().unwrap();

    let core = lock_core(&state).unwrap();
    assert!(core.engine.as_ref().unwrap().loaded().is_none());
    assert_eq!(core.listen_target, None);
}

#[tokio::test]
async fn superseded_open_target_discards_prepared_source_without_mutating_active_track() {
    let dir = tempfile::tempdir().unwrap();
    let wav_a = dir.path().join("track-a.wav");
    let wav_b = dir.path().join("track-b.wav");
    write_wav_file(&wav_a, WAV_SAMPLE_RATE, 1.0);
    write_wav_file(&wav_b, WAV_SAMPLE_RATE, 2.0);

    let db = test_db().await;
    let track_a = insert_track(&db, "Track A").await;
    let track_b = insert_track(&db, "Track B").await;
    insert_download(&db, track_a, &wav_a).await;
    insert_download(&db, track_b, &wav_b).await;

    let (a_entered_tx, a_entered_rx) = std::sync::mpsc::channel::<()>();
    let (a_release_tx, a_release_rx) = std::sync::mpsc::channel::<()>();
    let a_entered_tx = std::sync::Mutex::new(Some(a_entered_tx));
    let a_release_rx = std::sync::Mutex::new(Some(a_release_rx));
    let wav_a_match = wav_a.clone();

    let hook: crate::services::playback_session::PrepareHook = Arc::new(move |path| {
        if path == wav_a_match {
            if let Some(tx) = a_entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = a_release_rx.lock().unwrap().take() {
                let _ = rx.recv();
            }
        }
    });

    let clock = VirtualClock::new();
    let app = tauri::test::mock_app();
    let state = PlayerState::default().with_prepare_hook(hook);
    {
        let mut core = lock_core(&state).unwrap();
        core.engine = Some(sim_engine(&clock));
    }
    app.manage(state);
    app.manage(StreamCacheState::default());
    app.manage(crate::AppState {
        db: db.clone(),
        worker_state: crate::worker::DownloadWorkerState::new(2),
        enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });

    let handle_a = app.handle().clone();
    let db_a = db.clone();
    let task_a = tokio::spawn(async move {
        let state = handle_a.state::<PlayerState>();
        let cache = handle_a.state::<StreamCacheState>();
        state
            .open(&handle_a, &cache, &db_a, track_a, true, 0.8)
            .await
    });

    tokio::task::spawn_blocking(move || {
        a_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("track A must enter spawn_blocking prep");
    })
    .await
    .unwrap();

    // Mientras track A prepara fuera del lock, track B toma el relevo y se instala.
    let res_b = {
        let state = app.state::<PlayerState>();
        let cache = app.state::<StreamCacheState>();
        state
            .open(app.handle(), &cache, &db, track_b, true, 0.9)
            .await
            .expect("track B should load")
    };
    assert_eq!(res_b.seq, 1);

    // Soltar track A: debe ver que fue superada, descartar su fuente y devolver REPLACED_LOAD_ERROR.
    a_release_tx.send(()).unwrap();
    let err_a = task_a
        .await
        .unwrap()
        .expect_err("superseded track A must not overwrite track B");
    assert_eq!(
        err_a,
        crate::services::playback_session::REPLACED_LOAD_ERROR
    );

    let state = app.state::<PlayerState>();
    let core = lock_core(&state).unwrap();
    assert_eq!(core.seq, 1, "superseded load must not bump seq");
    assert_eq!(
        core.engine
            .as_ref()
            .and_then(|e| e.loaded())
            .map(|t| t.path.clone()),
        Some(wav_b),
        "active track must remain track B"
    );
    assert_eq!(core.listen_target, Some(StreamTarget::Library(track_b)));
}

#[test]
fn single_thread_tokio_heartbeat_not_stalled_during_track_load_and_500_file_cache_cleanup() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("single-thread tokio runtime");

    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("stream-cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        // Poblar 500 archivos en la caché de streaming.
        for i in 0..500 {
            let dummy = cache_dir.join(format!("track-{}-qobuz-16bit-44100hz.flac", 10_000 + i));
            std::fs::write(&dummy, b"dummy-cache-entry").unwrap();
        }

        // Pista 42 con caché completa válida al final del escaneo.
        let target_info = sample_info();
        let cached_wav = cache_dir.join("track-42-qobuz-24bit-192000hz.flac");
        write_wav_file(&cached_wav, WAV_SAMPLE_RATE, 1.0);
        let cached_len = std::fs::metadata(&cached_wav).unwrap().len();
        let session = StreamSession::new(1, 42, target_info, cached_wav.clone());
        session.downloaded_bytes.store(cached_len, Ordering::SeqCst);
        stream_cache::write_done_marker(&session).unwrap();

        let db = test_db().await;
        let track_id = insert_track(&db, "Cached Track").await;
        assert_eq!(track_id, 1);
        // Crear entrada de caché también para track_id = 1.
        let cached_track1 = cache_dir.join("track-1-qobuz-24bit-192000hz.flac");
        std::fs::copy(&cached_wav, &cached_track1).unwrap();
        let s1 = StreamSession::new(1, 1, sample_info(), cached_track1.clone());
        s1.downloaded_bytes.store(cached_len, Ordering::SeqCst);
        stream_cache::write_done_marker(&s1).unwrap();

        // Simular una decodificación lenta (150 ms) dentro de `spawn_blocking`.
        let hook: crate::services::playback_session::PrepareHook = Arc::new(|_| {
            std::thread::sleep(Duration::from_millis(150));
        });

        let clock = VirtualClock::new();
        let app = tauri::test::mock_app();
        let state = PlayerState::default().with_prepare_hook(hook);
        {
            let mut core = lock_core(&state).unwrap();
            core.engine = Some(sim_engine(&clock));
        }
        let cache_state = StreamCacheState::default();
        cache_state.set_cache_dir_override(cache_dir.clone());
        app.manage(state);
        app.manage(cache_state);
        app.manage(crate::AppState {
            db: db.clone(),
            worker_state: crate::worker::DownloadWorkerState::new(2),
            enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
            concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
            identity_duplicates_cache: Default::default(),
            storage_stats_cache: Default::default(),
            local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });

        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_hb = Arc::clone(&stop);
        let heartbeat = tokio::spawn(async move {
            let mut max_gap = Duration::ZERO;
            let mut ticks = 0usize;
            let mut last = std::time::Instant::now();
            while !stop_hb.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(10)).await;
                let now = std::time::Instant::now();
                let gap = now.saturating_duration_since(last);
                if gap > max_gap {
                    max_gap = gap;
                }
                last = now;
                ticks += 1;
            }
            (ticks, max_gap)
        });

        // Lanzar limpieza de los 500 archivos + apertura desde caché completa.
        stream_cache::spawn_cleanup_cache(app.handle(), Some(cached_track1.clone()));
        let loaded = {
            let state = app.state::<PlayerState>();
            let cache = app.state::<StreamCacheState>();
            state
                .open(app.handle(), &cache, &db, track_id, true, 0.8)
                .await
                .expect("cached open should succeed")
        };
        assert_eq!(loaded.seq, 1);

        stop.store(true, Ordering::Relaxed);
        let (ticks, max_gap) = heartbeat.await.unwrap();
        assert!(
            ticks >= 8,
            "heartbeat should keep ticking during 150ms offloaded load, got only {ticks} ticks"
        );
        assert!(
            max_gap < Duration::from_millis(90),
            "single-thread Tokio worker stalled for {max_gap:?} (expected < 90ms during 150ms prep + 500-file cache scan/cleanup)"
        );
    });
}

#[test]
fn benchmark_500_file_stream_cache_tokio_stall_before_vs_after() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("single-thread tokio runtime");

    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("bench-cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        for i in 0..500 {
            let dummy = cache_dir.join(format!("track-{}-qobuz-16bit-44100hz.flac", 20_000 + i));
            std::fs::write(&dummy, vec![0u8; 512]).unwrap();
        }
        let cached_track = cache_dir.join("track-1-qobuz-24bit-192000hz.flac");
        write_wav_file(&cached_track, WAV_SAMPLE_RATE, 1.0);
        let cached_len = std::fs::metadata(&cached_track).unwrap().len();
        let s1 = StreamSession::new(1, 1, sample_info(), cached_track.clone());
        s1.downloaded_bytes.store(cached_len, Ordering::SeqCst);
        stream_cache::write_done_marker(&s1).unwrap();

        // 1) Baseline ("before"): sync cleanup_cache_in_dir + sync read_dir on Tokio worker thread.
        let stop_before = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_b = Arc::clone(&stop_before);
        let hb_before = tokio::spawn(async move {
            let mut max_gap = Duration::ZERO;
            let mut last = std::time::Instant::now();
            while !stop_b.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(2)).await;
                let now = std::time::Instant::now();
                let gap = now.saturating_duration_since(last);
                if gap > max_gap {
                    max_gap = gap;
                }
                last = now;
            }
            max_gap
        });
        tokio::time::sleep(Duration::from_millis(6)).await;
        let t0 = std::time::Instant::now();
        for _ in 0..5 {
            stream_cache::cleanup_cache_in_dir(&cache_dir, Some(&cached_track));
        }
        let before_latency = t0.elapsed();
        tokio::time::sleep(Duration::from_millis(6)).await;
        stop_before.store(true, Ordering::Relaxed);
        let before_max_stall = hb_before.await.unwrap();

        // 2) Offloaded ("after"): async open_target_once + fire-and-forget spawn_cleanup_cache.
        let db = test_db().await;
        let track_id = insert_track(&db, "Bench Track").await;
        let clock = VirtualClock::new();
        let app = mock_player_app(db.clone(), &clock);
        app.state::<StreamCacheState>()
            .set_cache_dir_override(cache_dir.clone());

        let stop_after = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_a = Arc::clone(&stop_after);
        let hb_after = tokio::spawn(async move {
            let mut max_gap = Duration::ZERO;
            let mut last = std::time::Instant::now();
            while !stop_a.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(2)).await;
                let now = std::time::Instant::now();
                let gap = now.saturating_duration_since(last);
                if gap > max_gap {
                    max_gap = gap;
                }
                last = now;
            }
            max_gap
        });
        tokio::time::sleep(Duration::from_millis(6)).await;
        let t1 = std::time::Instant::now();
        stream_cache::spawn_cleanup_cache(app.handle(), Some(cached_track.clone()));
        let loaded = {
            let state = app.state::<PlayerState>();
            let cache = app.state::<StreamCacheState>();
            state
                .open(app.handle(), &cache, &db, track_id, true, 0.8)
                .await
                .expect("offloaded cached open")
        };
        let after_latency = t1.elapsed();
        assert_eq!(loaded.seq, 1);
        tokio::time::sleep(Duration::from_millis(6)).await;
        stop_after.store(true, Ordering::Relaxed);
        let after_max_stall = hb_after.await.unwrap();

        eprintln!(
            "[500-file stream cache bench] before(sync 5x cleanup): latency={before_latency:?}, max_tokio_stall={before_max_stall:?} | after(offloaded open + spawn_cleanup): latency={after_latency:?}, max_tokio_stall={after_max_stall:?}"
        );
        assert!(
            after_max_stall < Duration::from_millis(50),
            "offloaded open_target_once stalled Tokio worker for {after_max_stall:?}"
        );
    });
}
