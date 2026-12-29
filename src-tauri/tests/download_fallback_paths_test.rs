//! Una descarga que falla prueba las otras vías antes de rendirse.
//!
//! Tres secuencias vistas en uso real, contra un Qobuz y un Tidal simulados en
//! loopback:
//!
//! 1. Qobuz retiró el id guardado: la cuenta sana recibe 404 y la cuenta con las
//!    credenciales rechazadas, 403. Manda el 404.
//! 2. Tidal responde 401 con `subStatus` 4005: la pista no se puede reproducir,
//!    la sesión está bien.
//! 3. El servidor de audio de Qobuz no responde en ningún reintento.
//!
//! Los fallos que acaban en la cola corren por el worker de producción. Donde
//! basta saber a qué servicio se acude, Tidal es un proveedor grabador.

mod synthetic_media;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_tauri_lib::commands::queue::perform_retry_all_failed;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::orchestrator::DownloadOrchestrator;
use syncify_tauri_lib::download::progress::{DownloadRequest, DownloadResult};
use syncify_tauri_lib::download::provider_gateway::{
    DownloadProvider, ProviderCapabilities, ProviderDelivery, ProviderError, ProviderRequest,
};
use syncify_tauri_lib::download::{resolve_download_plan, DownloadIntent, ResolutionExclusions};
use syncify_tauri_lib::services::animated_cover::set_cached_animated_cover_bytes;
use syncify_tauri_lib::services::musicbrainz::{
    set_cached_musicbrainz_recording, MusicBrainzClient,
};
use syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use synthetic_media::{build_flac, build_jpeg, SAMPLE_RATE};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const TITLE: &str = "Fallback Song";
const ARTIST: &str = "Fallback Artist";
const ALBUM: &str = "Fallback Album";
const ISRC: &str = "USFBK2600001";
const SECONDS: i64 = 8;
const TRACK: i64 = 1;

/// Id retirado. Lleva «403» dentro a propósito: no es un status HTTP.
const RETIRED_ID: i64 = 40_312_345;
const REISSUED_ID: i64 = 55_512_345;
const TIDAL_ID: i64 = 77_712_345;

const HEALTHY: &str = "qobuz_healthy_token_0123456789";
const REJECTED: &str = "qobuz_rejected_token_0123456789";
const TIDAL_EMAIL: &str = "listener@example.invalid";

/// El entorno es del proceso: las pruebas van de una en una.
static PROCESS_STATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// ── Proveedores simulados ────────────────────────────────────────────────────

#[derive(Default)]
struct Catalog {
    /// Qobuz volvió a publicar la edición con otro id.
    reissued: bool,
    /// El id guardado sigue vivo.
    stored_id_alive: bool,
    /// El servidor de audio no acepta conexiones.
    audio_down: bool,
    /// (ruta, sesión de Qobuz) de cada petición.
    requests: Vec<(String, String)>,
}

#[derive(Clone)]
struct Providers {
    base: String,
    catalog: Arc<Mutex<Catalog>>,
}

impl Providers {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let providers = Providers {
            base: format!("http://{}", listener.local_addr().expect("mock address")),
            catalog: Arc::default(),
        };
        let serving = providers.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serving.clone().answer(socket));
            }
        });
        providers
    }

    fn set(&self, change: impl FnOnce(&mut Catalog)) {
        change(&mut self.catalog.lock().expect("catalog"));
    }

    /// Sesiones con las que se pidió una ruta de Qobuz.
    fn sessions(&self, path: &str) -> Vec<String> {
        let catalog = self.catalog.lock().expect("catalog");
        catalog
            .requests
            .iter()
            .filter(|(requested, _)| requested == path)
            .map(|(_, session)| session.clone())
            .collect()
    }

    async fn answer(self, mut socket: TcpStream) {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        while !buffer.windows(4).any(|w| w == b"\r\n\r\n") {
            match socket.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        }
        let request = String::from_utf8_lossy(&buffer).into_owned();
        let target = request.split_whitespace().nth(1).unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let session = request
            .lines()
            .filter_map(|line| line.split_once(": "))
            .find(|(name, _)| name.eq_ignore_ascii_case("x-user-auth-token"))
            .map_or("", |(_, token)| token.trim());
        self.set(|catalog| {
            catalog
                .requests
                .push((path.to_string(), session.to_string()))
        });

        let (status, kind, body) = self.route(path, query, session);
        let head = format!(
            "HTTP/1.1 {status} Mock\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body).await;
    }

    fn route(&self, path: &str, query: &str, session: &str) -> (u16, &'static str, Vec<u8>) {
        let json = |status, body: serde_json::Value| {
            (status, "application/json", body.to_string().into_bytes())
        };
        let catalog = self.catalog.lock().expect("catalog");
        let id = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("track_id="))
            .and_then(|id| id.parse::<i64>().ok());
        let live = |id: i64| {
            (id == REISSUED_ID && catalog.reissued) || (id == RETIRED_ID && catalog.stored_id_alive)
        };
        match path {
            "/cover.jpg" => (200, "image/jpeg", build_jpeg()),
            "/audio" => (
                200,
                "audio/flac",
                build_flac(SECONDS as u64 * SAMPLE_RATE as u64),
            ),
            _ if path.starts_with("/qobuz/") && session != HEALTHY => {
                json(403, serde_json::json!({"status": "error"}))
            }
            "/qobuz/track/get" => match id.filter(|id| live(*id)) {
                Some(id) => json(200, self.qobuz_track(id)),
                None => json(404, serde_json::json!({"status": "error"})),
            },
            "/qobuz/track/search" => {
                let items: Vec<_> = catalog
                    .reissued
                    .then(|| self.qobuz_track(REISSUED_ID))
                    .into_iter()
                    .collect();
                json(200, serde_json::json!({"tracks": {"items": items}}))
            }
            "/qobuz/track/getFileUrl" => {
                // El puerto 9 de loopback rechaza la conexión.
                let url = if catalog.audio_down {
                    "http://127.0.0.1:9/audio".to_string()
                } else {
                    format!("{}/audio", self.base)
                };
                json(
                    200,
                    serde_json::json!({"url": url, "mime_type": "audio/flac"}),
                )
            }
            "/qobuz/album/get" => json(200, serde_json::json!({"id": "9001", "title": ALBUM})),
            _ if path.starts_with("/tidal/search") => json(200, serde_json::json!({"items": []})),
            _ if path == format!("/tidal/tracks/{TIDAL_ID}") => json(
                200,
                serde_json::json!({
                    "id": TIDAL_ID,
                    "title": TITLE,
                    "duration": SECONDS,
                    "isrc": ISRC,
                    "trackNumber": 1,
                    "volumeNumber": 1,
                    "audioQuality": "LOSSLESS",
                    "artist": {"id": 1, "name": ARTIST},
                    "album": {"title": ALBUM, "releaseDate": "2020-01-01"},
                }),
            ),
            _ if path.starts_with(&format!("/tidal/tracks/{TIDAL_ID}/")) => json(
                401,
                serde_json::json!({
                    "status": 401,
                    "subStatus": 4005,
                    "userMessage": "Asset is not ready for playback",
                }),
            ),
            _ => json(404, serde_json::json!({})),
        }
    }

    fn qobuz_track(&self, id: i64) -> serde_json::Value {
        let cover = format!("{}/cover.jpg", self.base);
        serde_json::json!({
            "id": id,
            "title": TITLE,
            "duration": SECONDS,
            "isrc": ISRC,
            "track_number": 1,
            "media_number": 1,
            "maximum_bit_depth": 16,
            "maximum_sampling_rate": 44.1,
            "streamable": true,
            "performer": {"name": ARTIST},
            "album": {
                "id": "9001",
                "title": ALBUM,
                "release_type": "album",
                "release_date_original": "2020-01-01",
                "released_at": 1_600_000_000i64,
                "artist": {"name": ARTIST},
                "image": {"small": cover, "large": cover},
                "tracks_count": 1,
                "media_count": 1,
                "genre": {"name": "Electronic"},
            },
        })
    }
}

/// Tidal que anota qué ítem se le pide y lo entrega o falla con un texto fijo.
struct RecordingTidal {
    failure: Option<&'static str>,
    requested: Mutex<Vec<Option<String>>>,
}

impl RecordingTidal {
    fn new(failure: Option<&'static str>) -> Arc<Self> {
        Arc::new(Self {
            failure,
            requested: Mutex::default(),
        })
    }

    fn requested(&self) -> Vec<Option<String>> {
        self.requested.lock().expect("requested").clone()
    }
}

impl DownloadProvider for RecordingTidal {
    fn service_name(&self) -> &'static str {
        "tidal"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_lossless: true,
        }
    }

    fn download<'a>(
        &'a self,
        request: &'a ProviderRequest,
        _cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<ProviderDelivery, ProviderError>> + Send + 'a>> {
        Box::pin(async move {
            let asked = &request.request;
            self.requested
                .lock()
                .expect("requested")
                .push(asked.service_track_id.clone());
            if let Some(failure) = self.failure {
                return Err(ProviderError::classify("tidal", failure));
            }
            let path = Path::new(&asked.output_dir).join("tidal.flac");
            std::fs::write(&path, build_flac(SAMPLE_RATE as u64)).expect("synthetic file");
            let result = DownloadResult {
                file_path: path.to_string_lossy().into_owned(),
                service: "tidal".to_string(),
                bit_depth: 16,
                sample_rate: 44_100,
                title: asked.track_name.clone(),
                artist: asked.artist_name.clone(),
                album: asked.album_name.clone(),
                ..Default::default()
            };
            Ok(ProviderDelivery::from_result(result, request.account_id).await)
        })
    }
}

// ── Biblioteca ───────────────────────────────────────────────────────────────

struct App {
    folder: TempDir,
    db: SqlitePool,
    providers: Providers,
    worker: DownloadWorkerState,
    _loopback_covers: syncify_tauri_lib::download::cover_art::LoopbackCoverGuard,
}

#[derive(Debug, sqlx::FromRow)]
struct QueueRow {
    status: String,
    failure_class: Option<String>,
    next_attempt_at: Option<String>,
    error_message: Option<String>,
}

impl App {
    async fn new() -> Self {
        let _ = crypto::init_crypto([42u8; 32]);
        for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
            std::env::remove_var(var);
        }
        // Lo que no vaya al simulador (login de Tidal, proxies) no sale a la red.
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        let providers = Providers::start().await;
        std::env::set_var(QOBUZ_API_BASE_ENV, format!("{}/qobuz", providers.base));
        std::env::set_var("TIDAL_API_BASE_URL", format!("{}/tidal", providers.base));

        let folder = TempDir::new().expect("app folder");
        let db_path = folder.path().join("syncify.db");
        syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
            .await
            .expect("populate migrated template");
        let db = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(
                syncify_tauri_lib::db::test_fast_file_connect_options(&db_path)
                    .busy_timeout(Duration::from_secs(10)),
            )
            .await
            .expect("open database");
        seed_library(&db, &folder.path().join("Music")).await;
        App {
            folder,
            db,
            providers,
            worker: DownloadWorkerState::new(1),
            _loopback_covers:
                syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test(),
        }
    }

    async fn add_account(&self, service: &str, name: &str, token: &str, rejected: bool) -> i64 {
        let credentials = if service == "tidal" {
            serde_json::json!({
                "access_token": token,
                "expires_at": 4_102_444_800.0f64,
                "country_code": "US",
                "session_id": "synthetic-session",
            })
        } else {
            serde_json::json!({"user_auth_token": token, "user_id": "1"})
        };
        sqlx::query_scalar(
            "INSERT INTO accounts \
             (service_id, email, credentials_json, is_active, state, credentials_invalid) \
             SELECT id, ?, ?, ?, 'enabled', ? FROM services WHERE name = ? RETURNING id",
        )
        .bind(name)
        .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt credentials"))
        .bind(!rejected)
        .bind(rejected)
        .bind(service)
        .fetch_one(&self.db)
        .await
        .expect("account")
    }

    /// La cuenta que funciona y, detrás, la que tiene las credenciales
    /// rechazadas.
    async fn add_qobuz_accounts(&self) {
        self.add_account("qobuz", "healthy", HEALTHY, false).await;
        self.add_account("qobuz", "rejected", REJECTED, true).await;
    }

    async fn add_source(&self, service: &str, service_track_id: i64) {
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, \
             bit_depth, sample_rate, quality_score, available, availability_status) \
             SELECT ?, id, ?, 'FLAC', 16, 44100, 1000, 1, 'available' FROM services WHERE name = ?",
        )
        .bind(TRACK)
        .bind(service_track_id.to_string())
        .bind(service)
        .execute(&self.db)
        .await
        .expect("track source");
    }

    async fn enqueue(&self, service: &str, service_track_id: i64, allow_fallback: bool) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO download_queue \
             (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
              position, requested_quality, quality_preference) \
             SELECT ?, id, name, ?, 'queued', ?, 1, 'lossless', 'lossless' \
             FROM services WHERE name = ? RETURNING id",
        )
        .bind(TRACK)
        .bind(service_track_id.to_string())
        .bind(allow_fallback)
        .bind(service)
        .fetch_one(&self.db)
        .await
        .expect("queue row")
    }

    fn start_worker(&self) {
        let worker = DownloadWorker::new(self.db.clone(), self.worker.clone());
        tokio::spawn(async move { worker.run().await });
    }

    /// Espera a que la fila deje de estar en cola o descargándose.
    async fn settled(&self, queue_id: i64) -> QueueRow {
        for _ in 0..800 {
            let row: QueueRow = sqlx::query_as(
                "SELECT status, failure_class, next_attempt_at, error_message \
                 FROM download_queue WHERE id = ?",
            )
            .bind(queue_id)
            .fetch_one(&self.db)
            .await
            .expect("queue row");
            if !matches!(row.status.as_str(), "queued" | "downloading") {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("la fila {queue_id} no terminó");
    }

    /// La petición que haría el worker: el plan lo decide el resolutor.
    async fn planned_request(&self, service: &str, service_track_id: i64) -> DownloadRequest {
        let plan = resolve_download_plan(
            &self.db,
            &DownloadIntent {
                canonical_track_id: TRACK,
                requested_service: Some(service.to_string()),
                requested_quality: Some("lossless".to_string()),
                allow_fallback: true,
                ..Default::default()
            },
            &ResolutionExclusions::default(),
        )
        .await
        .expect("plan");
        DownloadRequest {
            item_id: format!("fallback-{service}"),
            canonical_track_id: Some(TRACK),
            isrc: Some(ISRC.to_string()),
            service_name: Some(service.to_string()),
            service_track_id: Some(service_track_id.to_string()),
            track_name: TITLE.to_string(),
            artist_name: ARTIST.to_string(),
            album_name: ALBUM.to_string(),
            duration_ms: SECONDS * 1000,
            track_number: 1,
            disc_number: 1,
            total_tracks: 1,
            output_dir: self.folder.path().to_string_lossy().into_owned(),
            quality: plan.quality.effective.clone(),
            allow_fallback: true,
            resolution_plan: Some(plan),
            ..Default::default()
        }
    }

    fn orchestrator(&self, tidal: &Arc<RecordingTidal>) -> DownloadOrchestrator {
        DownloadOrchestrator::new()
            .with_db(self.db.clone())
            .with_provider_override("tidal", tidal.clone())
    }

    async fn last_auth_error(&self, account_id: i64) -> Option<String> {
        sqlx::query_scalar("SELECT last_auth_error FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(&self.db)
            .await
            .expect("account")
    }
}

/// Una pista y nada que salga a la red: letras y sidecars apagados,
/// MusicBrainz y portada animada desde caché.
async fn seed_library(db: &SqlitePool, music: &Path) {
    sqlx::raw_sql(&format!(
        "INSERT INTO albums (id, title) VALUES (1, '{ALBUM}'); \
         INSERT INTO artists (id, name) VALUES (1, '{ARTIST}'); \
         INSERT INTO tracks (id, title, duration_ms, isrc, track_number, disc_number, album_id) \
         VALUES ({TRACK}, '{TITLE}', {duration}, '{ISRC}', 1, 1, 1); \
         INSERT INTO track_artists (track_id, artist_id, role) VALUES ({TRACK}, 1, 'primary'); \
         UPDATE lyrics_provider_settings SET enabled = 0; \
         INSERT OR REPLACE INTO settings (key, value) VALUES \
             ('dl_generate_lyrics_lrc', 'false'), ('dl_generate_animated_cover', 'false'), \
             ('dl_generate_booklet', 'false'), ('dl_generate_artist_sidecars', 'false');",
        duration = SECONDS * 1000
    ))
    .execute(db)
    .await
    .expect("library");
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(music.to_string_lossy().into_owned())
        .execute(db)
        .await
        .expect("download folder");
    set_cached_musicbrainz_recording(&MusicBrainzClient::isrc_cache_key(ISRC), None);
    set_cached_animated_cover_bytes(ARTIST, ALBUM, b"offline".to_vec());
}

// ── 1. Id retirado de Qobuz ──────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_retired_qobuz_id_is_refreshed_by_isrc_and_the_rejected_account_stays_out() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_qobuz_accounts().await;
    app.add_source("qobuz", RETIRED_ID).await;
    app.providers.set(|catalog| catalog.reissued = true);

    let queue_id = app.enqueue("qobuz", RETIRED_ID, true).await;
    app.start_worker();
    let row = app.settled(queue_id).await;
    app.worker.stop();

    assert_eq!(row.status, "complete", "{row:?}");
    let sessions = app.providers.sessions("/qobuz/track/get");
    assert!(
        !sessions.is_empty() && sessions.iter().all(|session| session == HEALTHY),
        "la cuenta rechazada no participa: {sessions:?}"
    );
    let stored: String =
        sqlx::query_scalar("SELECT service_track_id FROM track_sources WHERE track_id = ?")
            .bind(TRACK)
            .fetch_one(&app.db)
            .await
            .expect("source");
    assert_eq!(stored, REISSUED_ID.to_string());
}

/// La marca de la cuenta puede llegar tarde: aunque la hermana parezca sana, su
/// 403 no tapa el 404.
#[tokio::test(flavor = "multi_thread")]
async fn a_later_403_does_not_hide_the_404_and_tidal_is_tried() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    // El orden de cuentas es el id más alto primero.
    app.add_account("qobuz", "not flagged yet", REJECTED, false)
        .await;
    app.add_account("qobuz", "healthy", HEALTHY, false).await;
    app.add_account("tidal", "tidal", "tidal_token", false)
        .await;
    app.add_source("qobuz", RETIRED_ID).await;
    app.add_source("tidal", TIDAL_ID).await;
    let request = app.planned_request("qobuz", RETIRED_ID).await;

    let tidal = RecordingTidal::new(None);
    let delivered = app
        .orchestrator(&tidal)
        .download_track_cancellable(&request, None)
        .await
        .expect("Tidal serves the track");

    assert_eq!(
        app.providers.sessions("/qobuz/track/get")[..2],
        [HEALTHY, REJECTED],
        "la secuencia real: 404 de la sana y 403 de la otra"
    );
    assert_eq!(delivered.effective_service.as_deref(), Some("tidal"));
    assert_eq!(tidal.requested(), [Some(TIDAL_ID.to_string())]);

    // Sin permiso para cambiar de servicio, Tidal no se toca.
    let tidal = RecordingTidal::new(None);
    let mut locked = request.clone();
    locked.allow_fallback = false;
    let error = app
        .orchestrator(&tidal)
        .download_track_cancellable(&locked, None)
        .await
        .expect_err("nothing left to try")
        .to_string();
    assert!(error.starts_with("StaleSource"), "{error}");
    assert!(tidal.requested().is_empty());
}

/// Las filas que ya fallaron con la clase antigua se recuperan con «Retry
/// failed»; si nada sirve, la fila dice que la pista no está disponible.
#[tokio::test(flavor = "multi_thread")]
async fn a_row_that_already_failed_is_retried_through_the_new_path() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_qobuz_accounts().await;
    app.add_source("qobuz", RETIRED_ID).await;
    let queue_id = app.enqueue("qobuz", RETIRED_ID, true).await;
    sqlx::query(
        "UPDATE download_queue SET status = 'failed', retry_count = 9, \
         failure_class = 'malformed_provider_payload', \
         error_message = 'ProviderEntityFailure: Qobuz entity lookup was rejected' WHERE id = ?",
    )
    .bind(queue_id)
    .execute(&app.db)
    .await
    .expect("old failure");

    assert_eq!(perform_retry_all_failed(&app.db).await, Ok(1));
    app.start_worker();
    let row = app.settled(queue_id).await;
    assert_eq!(row.status, "failed");
    assert_eq!(
        row.failure_class.as_deref(),
        Some("unavailable_from_provider"),
        "{row:?}"
    );
    assert_eq!(row.next_attempt_at, None, "no se reintenta sola");

    app.providers.set(|catalog| catalog.reissued = true);
    assert_eq!(perform_retry_all_failed(&app.db).await, Ok(1));
    app.worker.notify_available();
    let row = app.settled(queue_id).await;
    app.worker.stop();
    assert_eq!(row.status, "complete", "{row:?}");
}

// ── 2. Tidal: 401 con subStatus 4005 ─────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tidal_asset_that_is_not_ready_falls_back_without_blaming_the_account() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let tidal = app
        .add_account("tidal", TIDAL_EMAIL, "tidal_token", false)
        .await;
    app.add_source("tidal", TIDAL_ID).await;

    // Sin permiso para cambiar de servicio: no disponible, y la cuenta intacta.
    let queue_id = app.enqueue("tidal", TIDAL_ID, false).await;
    app.start_worker();
    let row = app.settled(queue_id).await;
    assert_eq!(
        row.failure_class.as_deref(),
        Some("unavailable_from_provider"),
        "{row:?}"
    );
    let error = row.error_message.unwrap_or_default();
    assert!(error.contains("not available for playback"), "{error}");
    assert!(!error.contains(TIDAL_EMAIL), "{error}");
    assert_eq!(app.last_auth_error(tidal).await, None);

    // Con permiso, la descarga termina en Qobuz.
    app.add_qobuz_accounts().await;
    app.providers.set(|catalog| catalog.reissued = true);
    sqlx::query("UPDATE download_queue SET allow_fallback = 1 WHERE id = ?")
        .bind(queue_id)
        .execute(&app.db)
        .await
        .expect("allow fallback");
    assert_eq!(perform_retry_all_failed(&app.db).await, Ok(1));
    app.worker.notify_available();
    let row = app.settled(queue_id).await;
    app.worker.stop();
    assert_eq!(row.status, "complete", "{row:?}");
    assert_eq!(app.last_auth_error(tidal).await, None);
}

// ── 3. Red agotada en el servidor de audio de Qobuz ──────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_qobuz_audio_server_falls_back_to_tidal() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_qobuz_accounts().await;
    app.add_source("qobuz", RETIRED_ID).await;
    app.add_source("tidal", TIDAL_ID).await;
    app.providers.set(|catalog| {
        catalog.stored_id_alive = true;
        catalog.audio_down = true;
    });
    let request = app.planned_request("qobuz", RETIRED_ID).await;
    let run = |request: DownloadRequest, failure| {
        let tidal = RecordingTidal::new(failure);
        let orchestrator = app.orchestrator(&tidal);
        async move {
            let result = orchestrator
                .download_track_cancellable(&request, None)
                .await
                .map_err(|e| e.to_string());
            (result, tidal.requested())
        }
    };
    let mut locked = request.clone();
    locked.allow_fallback = false;
    let mut hires = request.clone();
    hires.quality = "hires".to_string();
    hires.resolution_plan = None;

    // Cada caso gasta sus reintentos en línea: van a la vez.
    let (delivered, failed, locked, hires) = tokio::join!(
        run(request.clone(), None),
        run(
            request.clone(),
            Some("PlaybackUnauthorized: HTTP 401 on streamUrl")
        ),
        run(locked, None),
        run(hires, None),
    );

    let result = delivered.0.expect("Tidal serves the track");
    assert_eq!(result.effective_service.as_deref(), Some("tidal"));
    assert_eq!(delivered.1, [Some(TIDAL_ID.to_string())]);

    // Un fallo de Tidal no convierte el corte de red en un problema de cuenta:
    // la fila sigue siendo reintentable.
    let error = failed.0.expect_err("both services failed");
    assert_eq!(failed.1.len(), 1);
    assert_transient(&error);

    // Sin permiso, o si Tidal solo tiene menos calidad, Tidal no se descarga.
    for (result, requested) in [locked, hires] {
        assert_transient(&result.expect_err("Qobuz is unreachable"));
        assert!(requested.is_empty(), "{requested:?}");
    }
}

fn assert_transient(error: &str) {
    use syncify_tauri_lib::services::operation_recovery::classify_operation_error;
    use syncify_tauri_lib::worker::{classify_session_auth_failure, download_operation_type};

    assert!(error.starts_with("NetworkExhausted"), "{error}");
    let class = classify_operation_error(download_operation_type(Some("qobuz")), "qobuz", error);
    assert!(
        matches!(class, ErrorTaxonomy::TemporaryNetworkFailure { .. }),
        "{class:?}"
    );
    assert!(!classify_session_auth_failure(error), "{error}");
    // Marcadores con los que el worker cerraría la fila como definitiva.
    for marker in [
        "PlaybackUnauthorized",
        "SourceIdentityMissing",
        "AmbiguousSource",
        "IdentityConflict",
    ] {
        assert!(!error.contains(marker), "{marker}: {error}");
    }
}
