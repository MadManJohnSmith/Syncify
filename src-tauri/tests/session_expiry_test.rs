//! Qué pasa cuando la sesión de la única cuenta caduca o el proveedor la
//! bloquea, contra un Qobuz y un Tidal simulados en loopback.
//!
//! La secuencia real: 401 en todo → reconexión → `USER_BLOCKED` en `user/get`
//! y 403 en `track/get`. La cola no se quema, el proveedor deja de recibir
//! peticiones y nada se re-encola sin haber comprobado la cuenta.

mod synthetic_media;

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::account_subscription_refresh::ProductionSubscriptionReader;
use syncify_tauri_lib::commands::auth::save_auth_result_with;
use syncify_tauri_lib::commands::queue::{
    annotate_blocked_rows, perform_get_queue, perform_preflight_download_batch, QueueItem,
};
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
use syncify_tauri_lib::services::session_verdict;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use synthetic_media::{build_flac, build_jpeg, SAMPLE_RATE};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const ARTIST: &str = "Session Artist";
const ALBUM: &str = "Session Album";
const SECONDS: i64 = 8;
const EMAIL: &str = "listener@example.invalid";
const QOBUZ_ID: i64 = 9_100_000;
const TIDAL_ID: i64 = 8_200_000;
const TRACKS: i64 = 4;

/// El entorno es del proceso: las pruebas van de una en una.
static PROCESS_STATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn title(track: i64) -> String {
    format!("Session Song {track}")
}

fn isrc(track: i64) -> String {
    format!("USSES26{track:05}")
}

/// Qué contesta Qobuz a una sesión.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Session {
    Healthy,
    /// 401 en todo.
    Expired,
    /// 403 `USER_BLOCKED` en todo.
    Blocked,
    /// 401 solo en `track/get`; `user/get` responde bien.
    StrayUnauthorized,
    /// 403 sin explicación al pedir el enlace.
    ForbiddenStream,
}

#[derive(Default)]
struct Catalog {
    sessions: BTreeMap<String, Session>,
    /// (ruta, token) de cada petición a Qobuz.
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

    fn set_session(&self, token: &str, session: Session) {
        let mut catalog = self.catalog.lock().expect("catalog");
        catalog.sessions.insert(token.to_string(), session);
    }

    fn requests(&self) -> Vec<(String, String)> {
        self.catalog.lock().expect("catalog").requests.clone()
    }

    fn count(&self, path: &str) -> usize {
        self.requests()
            .iter()
            .filter(|(requested, _)| requested == path)
            .count()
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
        let token = request
            .lines()
            .filter_map(|line| line.split_once(": "))
            .find(|(name, _)| name.eq_ignore_ascii_case("x-user-auth-token"))
            .map_or("", |(_, token)| token.trim());
        let (status, kind, body) = self.route(path, query, token);
        // Con latencia, las peticiones en paralelo están de verdad en vuelo.
        if status == 401 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let head = format!(
            "HTTP/1.1 {status} Mock\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body).await;
    }

    fn route(&self, path: &str, query: &str, token: &str) -> (u16, &'static str, Vec<u8>) {
        let json = |status, body: serde_json::Value| {
            (status, "application/json", body.to_string().into_bytes())
        };
        match path {
            "/cover.jpg" => return (200, "image/jpeg", build_jpeg()),
            "/audio" => {
                return (
                    200,
                    "audio/flac",
                    build_flac(SECONDS as u64 * SAMPLE_RATE as u64),
                )
            }
            "/tidal/sessions" => return json(200, serde_json::json!({"sessionId": "synthetic"})),
            _ if path.starts_with("/tidal/") => return json(404, serde_json::json!({})),
            _ => {}
        }
        let session = {
            let mut catalog = self.catalog.lock().expect("catalog");
            catalog.requests.push((path.to_string(), token.to_string()));
            *catalog.sessions.get(token).unwrap_or(&Session::Healthy)
        };
        let unauthorized = serde_json::json!({
            "status": "error", "code": 401, "message": "User authentication is required."
        });
        match session {
            Session::Expired => return json(401, unauthorized),
            Session::Blocked => {
                return json(
                    403,
                    serde_json::json!({
                        "status": "error",
                        "code": 403,
                        "message": "Account is blocked",
                        "error_code": "USER_BLOCKED",
                    }),
                )
            }
            Session::StrayUnauthorized if path == "/qobuz/track/get" => {
                return json(401, unauthorized)
            }
            Session::ForbiddenStream if path == "/qobuz/track/getFileUrl" => {
                return json(403, serde_json::json!({"status": "error"}))
            }
            _ => {}
        }
        let id = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("track_id="))
            .and_then(|id| id.parse::<i64>().ok());
        match path {
            "/qobuz/user/get" => json(200, serde_json::json!({"id": 1, "email": EMAIL})),
            "/qobuz/track/get" => match id {
                Some(id) => json(200, self.qobuz_track(id - QOBUZ_ID)),
                None => json(404, serde_json::json!({})),
            },
            "/qobuz/track/search" => json(200, serde_json::json!({"tracks": {"items": []}})),
            "/qobuz/track/getFileUrl" => json(
                200,
                serde_json::json!({
                    "url": format!("{}/audio", self.base),
                    "mime_type": "audio/flac",
                }),
            ),
            "/qobuz/album/get" => json(200, serde_json::json!({"id": "9001", "title": ALBUM})),
            _ => json(404, serde_json::json!({})),
        }
    }

    fn qobuz_track(&self, track: i64) -> serde_json::Value {
        let cover = format!("{}/cover.jpg", self.base);
        serde_json::json!({
            "id": QOBUZ_ID + track,
            "title": title(track),
            "duration": SECONDS,
            "isrc": isrc(track),
            "track_number": track,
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
                "tracks_count": TRACKS,
                "media_count": 1,
                "genre": {"name": "Electronic"},
            },
        })
    }
}

/// Tidal que anota qué ítem se le pide y lo entrega.
#[derive(Default)]
struct RecordingTidal {
    requested: Mutex<Vec<Option<String>>>,
}

impl RecordingTidal {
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

#[derive(Debug, sqlx::FromRow)]
struct QueueRow {
    status: String,
    failure_class: Option<String>,
    retry_count: i64,
    error_message: Option<String>,
}

struct App {
    folder: TempDir,
    db: SqlitePool,
    providers: Providers,
    worker: DownloadWorkerState,
    _loopback_covers: syncify_tauri_lib::download::cover_art::LoopbackCoverGuard,
}

impl App {
    async fn new() -> Self {
        let _ = crypto::init_crypto([42u8; 32]);
        for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
            std::env::remove_var(var);
        }
        // Lo que no vaya al simulador no sale a la red.
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        let providers = Providers::start().await;
        std::env::set_var(QOBUZ_API_BASE_ENV, format!("{}/qobuz", providers.base));
        std::env::set_var("TIDAL_API_BASE_URL", format!("{}/tidal", providers.base));
        std::env::set_var(
            "SYNCIFY_S197_TIDAL_BASE_URL",
            format!("{}/tidal", providers.base),
        );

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
        session_verdict::install(&db).await;
        App {
            folder,
            db,
            providers,
            worker: DownloadWorkerState::new(1),
            _loopback_covers:
                syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test(),
        }
    }

    /// Cada prueba usa sus tokens: el registro de tokens bloqueados es del
    /// proceso.
    async fn add_account(&self, service: &str, email: &str, token: &str, rejected: bool) -> i64 {
        let credentials = if service == "tidal" {
            serde_json::json!({
                "access_token": token,
                "expires_at": 4_102_444_800.0f64,
                "country_code": "US",
                "session_id": "synthetic-session",
            })
        } else {
            serde_json::json!({"user_auth_token": token, "username": email})
        };
        sqlx::query_scalar(
            "INSERT INTO accounts \
             (service_id, email, credentials_json, is_active, state, credentials_invalid) \
             SELECT id, ?, ?, 1, 'enabled', ? FROM services WHERE name = ? RETURNING id",
        )
        .bind(email)
        .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt credentials"))
        .bind(rejected)
        .bind(service)
        .fetch_one(&self.db)
        .await
        .expect("account")
    }

    async fn add_source(&self, service: &str, track: i64) {
        let base = if service == "tidal" {
            TIDAL_ID
        } else {
            QOBUZ_ID
        };
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, \
             bit_depth, sample_rate, quality_score, available, availability_status) \
             SELECT ?, id, ?, 'FLAC', 16, 44100, 1000, 1, 'available' FROM services WHERE name = ?",
        )
        .bind(track)
        .bind((base + track).to_string())
        .bind(service)
        .execute(&self.db)
        .await
        .expect("track source");
    }

    async fn enqueue(&self, track: i64, allow_fallback: bool) -> i64 {
        self.add_source("qobuz", track).await;
        sqlx::query_scalar(
            "INSERT INTO download_queue \
             (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
              position, requested_quality, quality_preference) \
             SELECT ?, id, name, ?, 'queued', ?, ?, 'lossless', 'lossless' \
             FROM services WHERE name = 'qobuz' RETURNING id",
        )
        .bind(track)
        .bind((QOBUZ_ID + track).to_string())
        .bind(allow_fallback)
        .bind(track)
        .fetch_one(&self.db)
        .await
        .expect("queue row")
    }

    /// La cola como la enseña la pantalla de descargas.
    async fn listed(&self) -> Vec<QueueItem> {
        let mut items = perform_get_queue(&self.db, None, None, None, None)
            .await
            .expect("queue");
        annotate_blocked_rows(&self.db, &mut items, &[])
            .await
            .expect("blocked rows");
        items
    }

    /// Cuántas descargas en paralelo, sin pausa entre una y la siguiente.
    async fn concurrency(&self, parallel: usize) {
        sqlx::query(
            "UPDATE sync_settings SET max_concurrent_downloads = ?, rate_limit_delay_ms = 0 \
             WHERE id = 1",
        )
        .bind(parallel as i64)
        .execute(&self.db)
        .await
        .expect("concurrency");
    }

    fn start_worker(&self) {
        let worker = DownloadWorker::new(self.db.clone(), self.worker.clone());
        tokio::spawn(async move { worker.run().await });
    }

    async fn row(&self, queue_id: i64) -> QueueRow {
        sqlx::query_as(
            "SELECT status, failure_class, retry_count, error_message \
             FROM download_queue WHERE id = ?",
        )
        .bind(queue_id)
        .fetch_one(&self.db)
        .await
        .expect("queue row")
    }

    async fn until(&self, queue_id: i64, done: impl Fn(&QueueRow) -> bool) -> QueueRow {
        for _ in 0..600 {
            let row = self.row(queue_id).await;
            if done(&row) {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "la fila {queue_id} no llegó al estado esperado: {:?}",
            self.row(queue_id).await
        );
    }

    async fn waiting(&self, queue_id: i64) -> QueueRow {
        self.until(queue_id, |row| {
            row.status == "queued"
                && row
                    .failure_class
                    .as_deref()
                    .is_some_and(|class| class.starts_with("waiting_reconnect:"))
        })
        .await
    }

    /// (credentials_invalid, invalid_reason)
    async fn mark(&self, account: i64) -> (i64, Option<String>) {
        sqlx::query_as(
            "SELECT IFNULL(credentials_invalid, 0), invalid_reason FROM accounts WHERE id = ?",
        )
        .bind(account)
        .fetch_one(&self.db)
        .await
        .expect("account")
    }

    /// El login que la persona repite desde Cuentas.
    async fn reconnect(&self, token: &str) -> syncify_tauri_lib::commands::auth::AuthResult {
        save_auth_result_with(
            "qobuz",
            serde_json::json!({"user_auth_token": token, "username": EMAIL}),
            &self.db,
            &ProductionSubscriptionReader,
        )
        .await
        .expect("login")
    }

    /// Una fila que una versión anterior dejó fallida por la sesión caducada.
    async fn legacy_failed_row(&self, track: i64) -> i64 {
        let id = self.enqueue(track, true).await;
        sqlx::query(
            "UPDATE download_queue SET status = 'failed', \
             failure_class = 'unavailable_from_provider', \
             error_message = 'ProviderEntityFailure: Qobuz entity lookup was rejected' \
             WHERE id = ?",
        )
        .bind(id)
        .execute(&self.db)
        .await
        .expect("legacy row");
        id
    }

    async fn planned_request(&self, track: i64) -> DownloadRequest {
        let plan = resolve_download_plan(
            &self.db,
            &DownloadIntent {
                canonical_track_id: track,
                requested_service: Some("qobuz".to_string()),
                requested_quality: Some("lossless".to_string()),
                allow_fallback: true,
                ..Default::default()
            },
            &ResolutionExclusions::default(),
        )
        .await
        .expect("plan");
        DownloadRequest {
            item_id: format!("session-{track}"),
            canonical_track_id: Some(track),
            isrc: Some(isrc(track)),
            service_name: Some("qobuz".to_string()),
            service_track_id: Some((QOBUZ_ID + track).to_string()),
            track_name: title(track),
            artist_name: ARTIST.to_string(),
            album_name: ALBUM.to_string(),
            duration_ms: SECONDS * 1000,
            track_number: track as i32,
            disc_number: 1,
            total_tracks: TRACKS as i32,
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
}

/// Unas pistas y nada que salga a la red: letras y sidecars apagados,
/// MusicBrainz y portada animada desde caché.
async fn seed_library(db: &SqlitePool, music: &Path) {
    sqlx::raw_sql(&format!(
        "INSERT INTO albums (id, title) VALUES (1, '{ALBUM}'); \
         INSERT INTO artists (id, name) VALUES (1, '{ARTIST}'); \
         UPDATE lyrics_provider_settings SET enabled = 0; \
         INSERT OR REPLACE INTO settings (key, value) VALUES \
             ('dl_generate_lyrics_lrc', 'false'), ('dl_generate_animated_cover', 'false'), \
             ('dl_generate_booklet', 'false'), ('dl_generate_artist_sidecars', 'false');",
    ))
    .execute(db)
    .await
    .expect("library");
    for track in 1..=TRACKS {
        sqlx::raw_sql(&format!(
            "INSERT INTO tracks (id, title, duration_ms, isrc, track_number, disc_number, album_id) \
             VALUES ({track}, '{}', {}, '{}', {track}, 1, 1); \
             INSERT INTO track_artists (track_id, artist_id, role) VALUES ({track}, 1, 'primary');",
            title(track),
            SECONDS * 1000,
            isrc(track),
        ))
        .execute(db)
        .await
        .expect("track");
        set_cached_musicbrainz_recording(&MusicBrainzClient::isrc_cache_key(&isrc(track)), None);
    }
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(music.to_string_lossy().into_owned())
        .execute(db)
        .await
        .expect("download folder");
    set_cached_animated_cover_bytes(ARTIST, ALBUM, b"offline".to_vec());
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

// ── Sesión caducada ──────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_session_keeps_the_queue_and_resumes_after_reconnecting() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let account = app
        .add_account("qobuz", EMAIL, "expired_dead_token_01", false)
        .await;
    app.providers
        .set_session("expired_dead_token_01", Session::Expired);
    let queue = [
        app.enqueue(1, true).await,
        app.enqueue(2, false).await,
        app.enqueue(3, true).await,
    ];
    let legacy = app.legacy_failed_row(4).await;
    app.concurrency(1).await;
    app.start_worker();

    app.waiting(queue[0]).await;
    app.waiting(queue[2]).await;
    settle().await;

    for id in queue {
        let row = app.row(id).await;
        assert_eq!(
            (row.status.as_str(), row.retry_count),
            ("queued", 0),
            "{row:?}"
        );
    }
    let (invalid, reason) = app.mark(account).await;
    assert_eq!(invalid, 1);
    assert_ne!(
        reason.as_deref(),
        Some(session_verdict::ACCOUNT_BLOCKED_REASON)
    );
    assert_eq!(
        app.providers.count("/qobuz/user/get"),
        1,
        "una comprobación"
    );
    assert_eq!(
        app.providers.requests().len(),
        2,
        "una canción y la comprobación: {:?}",
        app.providers.requests()
    );
    let listed = app.listed().await;
    assert!(
        listed
            .iter()
            .filter(|item| queue.contains(&item.id))
            .all(|item| item.blocked_reason.as_deref() == Some("auth")),
        "{:?}",
        listed
            .iter()
            .map(|item| &item.blocked_reason)
            .collect::<Vec<_>>()
    );

    let login = app.reconnect("expired_fresh_token_01").await;
    assert!(login.success, "{:?}", login.error);
    for id in queue.into_iter().chain([legacy]) {
        app.until(id, |row| row.status == "complete").await;
    }
    app.worker.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_found_on_reconnect_requeues_nothing_and_sends_nothing_more() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let account = app
        .add_account("qobuz", EMAIL, "reblock_dead_token_01", false)
        .await;
    app.providers
        .set_session("reblock_dead_token_01", Session::Expired);
    app.providers
        .set_session("reblock_fresh_token_01", Session::Blocked);
    let waiting = app.enqueue(1, true).await;
    let legacy = app.legacy_failed_row(2).await;
    app.start_worker();
    app.waiting(waiting).await;

    let login = app.reconnect("reblock_fresh_token_01").await;

    assert!(!login.success);
    assert!(
        login
            .error
            .as_deref()
            .is_some_and(|e| e.contains("blocked")),
        "{:?}",
        login.error
    );
    assert_eq!(
        app.mark(account).await,
        (1, Some(session_verdict::ACCOUNT_BLOCKED_REASON.to_string()))
    );
    let after_check = app.providers.requests().len();
    settle().await;
    assert_eq!(app.providers.requests().len(), after_check);
    assert_eq!(app.row(legacy).await.status, "failed", "no se re-encola");
    assert_eq!(app.row(waiting).await.status, "queued");
    let listed = app.listed().await;
    assert!(listed
        .iter()
        .filter(|item| item.id == waiting)
        .all(|item| item.blocked_reason.as_deref() == Some("account_blocked")));
    app.worker.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_on_track_get_stops_the_queue_without_rotating_or_moving_it() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_account(
        "qobuz",
        "spare@example.invalid",
        "rotate_spare_token_01",
        false,
    )
    .await;
    // La de id más alto es la primera del plan.
    let blocked = app
        .add_account("qobuz", EMAIL, "rotate_blocked_token_01", false)
        .await;
    app.add_account("tidal", EMAIL, "rotate_tidal_token_01", false)
        .await;
    app.providers
        .set_session("rotate_blocked_token_01", Session::Blocked);
    app.add_source("tidal", 1).await;
    let first = app.enqueue(1, true).await;
    let second = app.enqueue(2, true).await;
    app.start_worker();

    let row = app.waiting(first).await;
    settle().await;
    app.worker.stop();

    assert!(
        row.error_message
            .as_deref()
            .is_some_and(|e| e.contains("blocked")),
        "{row:?}"
    );
    assert_eq!(
        app.mark(blocked).await,
        (1, Some(session_verdict::ACCOUNT_BLOCKED_REASON.to_string()))
    );
    assert_eq!(
        app.providers.requests(),
        [(
            "/qobuz/track/get".to_string(),
            "rotate_blocked_token_01".to_string()
        )]
    );
    let untouched = app.row(second).await;
    assert_eq!(
        (untouched.status.as_str(), untouched.failure_class),
        ("queued", None)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_every_account_invalid_nothing_is_asked() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_account("qobuz", EMAIL, "allbad_first_token_01", true)
        .await;
    app.add_account(
        "qobuz",
        "other@example.invalid",
        "allbad_second_token_01",
        true,
    )
    .await;
    let free = app.enqueue(1, true).await;
    // Fila de un trabajo: no nombra proveedor.
    let unnamed = app.enqueue(2, true).await;
    sqlx::query("UPDATE download_queue SET service_name = NULL, service_id = NULL WHERE id = ?")
        .bind(unnamed)
        .execute(&app.db)
        .await
        .expect("unnamed row");
    app.start_worker();

    for id in [free, unnamed] {
        let row = app.waiting(id).await;
        assert_eq!(row.retry_count, 0, "{row:?}");
    }
    app.worker.stop();
    assert!(app.providers.requests().is_empty());
}

/// Quitar de en medio la cuenta que no sirve suelta las filas que esperaban.
#[tokio::test(flavor = "multi_thread")]
async fn disabling_the_blocked_account_releases_the_waiting_rows() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let account = app
        .add_account("qobuz", EMAIL, "disable_blocked_token_01", false)
        .await;
    app.providers
        .set_session("disable_blocked_token_01", Session::Blocked);
    let row = app.enqueue(1, true).await;
    app.start_worker();
    app.waiting(row).await;
    let asked = app.providers.requests().len();

    sqlx::query("UPDATE accounts SET state = 'disabled', is_active = 0 WHERE id = ?")
        .bind(account)
        .execute(&app.db)
        .await
        .expect("disable");

    // Sin otra fuente, ahora dice que no hay cuenta, sin preguntar a Qobuz.
    app.until(row, |row| row.status == "failed").await;
    app.worker.stop();
    assert_eq!(app.providers.requests().len(), asked);
}

// ── Otro servicio ────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_session_uses_the_other_service_and_is_not_asked_again() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let account = app
        .add_account("qobuz", EMAIL, "cross_dead_token_01", false)
        .await;
    app.add_account("tidal", EMAIL, "cross_tidal_token_01", false)
        .await;
    app.providers
        .set_session("cross_dead_token_01", Session::Expired);
    app.add_source("qobuz", 1).await;
    app.add_source("tidal", 1).await;
    let request = app.planned_request(1).await;
    let tidal = Arc::new(RecordingTidal::default());

    let delivered = app
        .orchestrator(&tidal)
        .download_track_cancellable(&request, None)
        .await
        .expect("Tidal serves the track");
    assert_eq!(delivered.effective_service.as_deref(), Some("tidal"));
    assert_eq!(app.mark(account).await.0, 1);

    let asked = app.providers.requests().len();
    app.orchestrator(&tidal)
        .download_track_cancellable(&request, None)
        .await
        .expect("Tidal again");
    assert_eq!(app.providers.requests().len(), asked);
    assert_eq!(tidal.requested().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stray_401_or_a_403_does_not_condemn_the_account_nor_the_other_route() {
    let _process_state = PROCESS_STATE.lock().await;
    for (session, token) in [
        (Session::StrayUnauthorized, "stray_qobuz_token_01"),
        (Session::ForbiddenStream, "forbidden_qobuz_token_01"),
    ] {
        let app = App::new().await;
        let account = app.add_account("qobuz", EMAIL, token, false).await;
        app.add_account("tidal", EMAIL, "stray_tidal_token_01", false)
            .await;
        app.providers.set_session(token, session);
        app.add_source("qobuz", 1).await;
        app.add_source("tidal", 1).await;
        let request = app.planned_request(1).await;
        let tidal = Arc::new(RecordingTidal::default());

        let delivered = app
            .orchestrator(&tidal)
            .download_track_cancellable(&request, None)
            .await
            .unwrap_or_else(|error| panic!("{session:?}: {error}"));

        assert_eq!(delivered.effective_service.as_deref(), Some("tidal"));
        assert_eq!(app.mark(account).await.0, 0, "{session:?}");
    }
}

// ── Una cola grande ──────────────────────────────────────────────────────────

const LARGE: i64 = 1000;
const PARALLEL: usize = 10;

impl App {
    /// Pistas `TRACKS + 1 ..= LARGE`, sin fuente.
    async fn grow_library(&self) {
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT ? UNION ALL SELECT i + 1 FROM n WHERE i < ?) \
             INSERT INTO tracks (id, title, duration_ms, isrc, track_number, disc_number, album_id) \
             SELECT i, 'Session Song ' || i, ?, printf('USSES26%05d', i), 1, 1, 1 FROM n",
        )
        .bind(TRACKS + 1)
        .bind(LARGE)
        .bind(SECONDS * 1000)
        .execute(&self.db)
        .await
        .expect("tracks");
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) \
             SELECT id, 1, 'primary' FROM tracks WHERE id > ?",
        )
        .bind(TRACKS)
        .execute(&self.db)
        .await
        .expect("artists");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thousand_queued_songs_send_only_what_was_in_flight_and_one_check() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_account("qobuz", EMAIL, "large_dead_token_01", false)
        .await;
    app.providers
        .set_session("large_dead_token_01", Session::Expired);
    app.grow_library().await;
    for track in 1..=LARGE {
        app.enqueue(track, true).await;
    }
    app.concurrency(PARALLEL).await;
    app.start_worker();

    let mut left = LARGE;
    for _ in 0..1200 {
        left = sqlx::query_scalar(
            "SELECT COUNT(*) FROM download_queue \
             WHERE COALESCE(failure_class, '') NOT LIKE 'waiting_reconnect:%'",
        )
        .fetch_one(&app.db)
        .await
        .expect("count");
        if left == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    app.worker.stop();

    assert_eq!(left, 0, "todas quedan esperando");
    assert_eq!(app.providers.count("/qobuz/user/get"), 1);
    assert!(
        app.providers.requests().len() <= PARALLEL + 1,
        "{} peticiones",
        app.providers.requests().len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn catalogue_searches_stop_at_the_first_confirmed_rejection() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.add_account("qobuz", EMAIL, "search_dead_token_01", false)
        .await;
    app.providers
        .set_session("search_dead_token_01", Session::Expired);
    app.grow_library().await;

    perform_preflight_download_batch(&app.db, (1..=LARGE).collect(), None, None, None, Some(true))
        .await
        .expect("preflight");

    assert_eq!(app.providers.count("/qobuz/user/get"), 1);
    // El preflight busca de cinco en cinco.
    assert!(
        app.providers.requests().len() <= 5 + 1,
        "{} peticiones",
        app.providers.requests().len()
    );
}
