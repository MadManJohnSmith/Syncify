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
/// Id de Qobuz que resuelve a una grabación que no es ninguna de la biblioteca.
const OTHER_RECORDING: i64 = 99;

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
    /// 401 en todo y `user/get` caído.
    CheckDown,
    /// 401 en todo menos en `user/get`.
    UseUnauthorized,
    /// 401 al pedir el enlace; la ficha y `user/get` responden.
    StreamUnauthorized,
    /// 403 sin código en todo.
    Forbidden,
    /// 500 en todo.
    ServerError,
    /// La conexión se corta sin respuesta.
    Dropped,
    /// `USER_BLOCKED` con un estado que no es 401 ni 403.
    BlockedAs400,
    /// Lo mismo, solo al pedir el enlace.
    BlockedStream,
    /// La ficha no existe (404); `user/get` responde.
    Missing,
    /// La búsqueda dice que la cuenta está bloqueada; lo demás responde.
    BlockedSearch,
    /// 403 `USER_BLOCKED` cuyo cuerpo se corta a medias.
    CutBlocked,
    /// 403 `USER_BLOCKED` detrás de un mensaje muy largo.
    LongBlocked,
    /// 401 en todo, y `user/get` tarda en contestarlo.
    SlowExpired,
    /// La búsqueda encuentra la pista 1 y pedir su ficha dice que la cuenta
    /// está bloqueada.
    BlockedCandidate,
}

#[derive(Default)]
struct Catalog {
    sessions: BTreeMap<String, Session>,
    /// (ruta, token) de cada petición a Qobuz.
    requests: Vec<(String, String)>,
    /// Pistas cuyo `track/get` responde 401 aunque la sesión esté bien.
    stray_tracks: Vec<i64>,
    /// Tidal contesta 401 a todo.
    tidal_dead: bool,
    tidal_requests: Vec<String>,
    /// Peticiones que se atienden bien antes de empezar a rechazar.
    healthy_budget: Option<usize>,
    /// Tidal entrega la ficha y rechaza el stream.
    tidal_stream_dead: bool,
    /// Tidal acepta la conexión y no contesta nunca.
    tidal_hangs: bool,
    /// Cuánto tarda la búsqueda de Qobuz.
    search_delay: Option<Duration>,
    /// Con `Some`, Qobuz recuerda la playlist creada y sus pistas.
    playlist: Option<PlaylistState>,
    /// La lista de playlists del usuario contesta 500.
    directory_down: bool,
}

#[derive(Default)]
struct PlaylistState {
    created: bool,
    /// Llamadas a crear.
    creations: usize,
    /// El nombre en la cuenta; vacío, «Cut».
    name: String,
    tracks: Vec<i64>,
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
        if status == 0 {
            return;
        }
        let (hangs, delay) = {
            let catalog = self.catalog.lock().expect("catalog");
            (
                catalog.tidal_hangs && path.starts_with("/tidal/"),
                catalog
                    .search_delay
                    .filter(|_| path == "/qobuz/track/search"),
            )
        };
        if hangs {
            std::future::pending::<()>().await;
        }
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        if path == "/qobuz/user/get" && self.session_of(token) == Session::SlowExpired {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        // Con latencia, las peticiones en paralelo están de verdad en vuelo.
        if status == 401 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // Un cuerpo cortado anuncia más de lo que manda.
        let missing = if self.session_of(token) == Session::CutBlocked {
            100
        } else {
            0
        };
        let head = format!(
            "HTTP/1.1 {status} Mock\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len() + missing
        );
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body).await;
    }

    fn session_of(&self, token: &str) -> Session {
        let catalog = self.catalog.lock().expect("catalog");
        *catalog.sessions.get(token).unwrap_or(&Session::Healthy)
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
            _ if path.starts_with("/tidal/") => {
                let mut catalog = self.catalog.lock().expect("catalog");
                catalog.tidal_requests.push(path.to_string());
                let spent = catalog
                    .healthy_budget
                    .is_some_and(|budget| catalog.tidal_requests.len() > budget);
                let ficha = path
                    .strip_prefix("/tidal/tracks/")
                    .and_then(|id| id.parse::<i64>().ok());
                return match path {
                    _ if catalog.tidal_dead || spent => {
                        json(401, serde_json::json!({"status": 401}))
                    }
                    "/tidal/sessions" => json(200, serde_json::json!({"sessionId": "synthetic"})),
                    _ if catalog.tidal_stream_dead && path.starts_with("/tidal/tracks/") => {
                        match ficha {
                            Some(id) => json(200, tidal_track(id - TIDAL_ID)),
                            None => {
                                json(401, serde_json::json!({"status": 401, "subStatus": 11003}))
                            }
                        }
                    }
                    "/tidal/users/77/playlists" => {
                        json(201, serde_json::json!({"uuid": "synthetic-list"}))
                    }
                    "/tidal/playlists/synthetic-list" => json(
                        200,
                        serde_json::json!({"uuid": "synthetic-list", "title": "Sweep"}),
                    ),
                    _ if path.starts_with("/tidal/users/77/favorites/")
                        || path == "/tidal/playlists/synthetic-list/items" =>
                    {
                        json(
                            200,
                            serde_json::json!({"items": [], "totalNumberOfItems": 0}),
                        )
                    }
                    _ => json(404, serde_json::json!({})),
                };
            }
            _ => {}
        }
        let session = {
            let mut catalog = self.catalog.lock().expect("catalog");
            catalog.requests.push((path.to_string(), token.to_string()));
            if catalog
                .healthy_budget
                .is_some_and(|budget| catalog.requests.len() > budget)
            {
                Session::Expired
            } else {
                *catalog.sessions.get(token).unwrap_or(&Session::Healthy)
            }
        };
        let unauthorized = serde_json::json!({
            "status": "error", "code": 401, "message": "User authentication is required."
        });
        let stray = self
            .catalog
            .lock()
            .expect("catalog")
            .stray_tracks
            .iter()
            .any(|track| query.contains(&format!("track_id={}", QOBUZ_ID + track)));
        if stray && path == "/qobuz/track/get" {
            return json(401, unauthorized);
        }
        match session {
            Session::CheckDown if path == "/qobuz/user/get" => {
                return json(503, serde_json::json!({}))
            }
            Session::CheckDown => return json(401, unauthorized),
            Session::Expired | Session::SlowExpired => return json(401, unauthorized),
            Session::CutBlocked => return json(403, serde_json::json!({"code": "USER_BLOCKED"})),
            Session::LongBlocked => {
                return json(
                    403,
                    serde_json::json!({
                        "message": "x".repeat(900),
                        "status": "USER_BLOCKED",
                    }),
                )
            }
            Session::BlockedCandidate if path == "/qobuz/track/search" => {
                return json(
                    200,
                    serde_json::json!({"tracks": {"items": [self.qobuz_track(1)]}}),
                )
            }
            Session::BlockedCandidate
                if path == "/qobuz/track/get"
                    && query.contains(&format!("track_id={}", QOBUZ_ID + 1)) =>
            {
                return json(403, serde_json::json!({"error_code": "USER_BLOCKED"}))
            }
            Session::UseUnauthorized if path != "/qobuz/user/get" => {
                return json(401, unauthorized)
            }
            Session::StreamUnauthorized if path == "/qobuz/track/getFileUrl" => {
                return json(401, unauthorized)
            }
            Session::Forbidden => return json(403, serde_json::json!({"status": "error"})),
            Session::BlockedSearch if path == "/qobuz/track/search" => {
                return json(400, serde_json::json!({"error_code": "USER_BLOCKED"}))
            }
            Session::Missing if path == "/qobuz/track/get" => {
                return json(404, serde_json::json!({"status": "error"}))
            }
            Session::ServerError => return json(500, serde_json::json!({})),
            Session::Dropped => return (0, "", Vec::new()),
            Session::BlockedAs400 => {
                return json(400, serde_json::json!({"error_code": "USER_BLOCKED"}))
            }
            Session::BlockedStream if path == "/qobuz/track/getFileUrl" => {
                return json(400, serde_json::json!({"error_code": "USER_BLOCKED"}))
            }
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
        if let Some(answer) = self.playlist_route(path, query) {
            return json(answer.0, answer.1);
        }
        let id = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("track_id="))
            .and_then(|id| id.parse::<i64>().ok());
        match path {
            "/qobuz/user/get" => json(200, serde_json::json!({"id": 1, "email": EMAIL})),
            "/qobuz/track/get" if id == Some(QOBUZ_ID + OTHER_RECORDING) => {
                let mut other = self.qobuz_track(OTHER_RECORDING);
                other["title"] = "Completely Different Tune".into();
                other["duration"] = 200.into();
                json(200, other)
            }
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
            "/qobuz/favorite/getUserFavorites" => json(
                200,
                serde_json::json!({"tracks": {"items": [], "total": 0}}),
            ),
            "/qobuz/playlist/create" => json(200, serde_json::json!({"id": 555})),
            "/qobuz/playlist/getUserPlaylists" => json(
                200,
                serde_json::json!({"playlists": {"items": [], "total": 0}}),
            ),
            "/qobuz/playlist/addTracks" | "/qobuz/favorite/delete" | "/qobuz/favorite/create" => {
                json(200, serde_json::json!({"status": "success"}))
            }
            _ => json(404, serde_json::json!({})),
        }
    }

    fn playlist_route(&self, path: &str, query: &str) -> Option<(u16, serde_json::Value)> {
        let mut catalog = self.catalog.lock().expect("catalog");
        if catalog.directory_down && path == "/qobuz/playlist/getUserPlaylists" {
            return Some((500, serde_json::json!({})));
        }
        let playlist = catalog.playlist.as_mut()?;
        let parameter = |name: &str| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name))
                .unwrap_or_default()
                .replace("%2C", ",")
        };
        let body = match path {
            "/qobuz/playlist/create" => {
                playlist.created = true;
                playlist.creations += 1;
                serde_json::json!({"id": 555})
            }
            "/qobuz/playlist/addTracks" => {
                let added = parameter("track_ids=");
                playlist
                    .tracks
                    .extend(added.split(',').filter_map(|id| id.parse::<i64>().ok()));
                serde_json::json!({"status": "success"})
            }
            "/qobuz/playlist/getUserPlaylists" => {
                let first = parameter("offset=") == "0";
                let name = match playlist.name.as_str() {
                    "" => "Cut",
                    name => name,
                };
                let items = if playlist.created && first {
                    vec![serde_json::json!({"id": 555, "name": name})]
                } else {
                    Vec::new()
                };
                serde_json::json!({"playlists": {"items": items, "total": items.len()}})
            }
            "/qobuz/playlist/get" => {
                let items: Vec<_> = playlist
                    .tracks
                    .iter()
                    .map(|id| self.qobuz_track(id - QOBUZ_ID))
                    .collect();
                serde_json::json!({
                    "id": 555, "name": "Cut",
                    "tracks": {"items": items, "total": items.len()},
                })
            }
            _ => return None,
        };
        Some((200, body))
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

fn tidal_track(track: i64) -> serde_json::Value {
    serde_json::json!({
        "id": TIDAL_ID + track,
        "title": title(track),
        "duration": SECONDS,
        "isrc": isrc(track),
        "trackNumber": 1,
        "volumeNumber": 1,
        "audioQuality": "LOSSLESS",
        "artist": {"id": 1, "name": ARTIST},
        "album": {"title": ALBUM, "releaseDate": "2020-01-01"},
    })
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
            "SYNCIFY_TIDAL_API_BASE",
            format!("{}/tidal", providers.base),
        );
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

    async fn mark_valid(&self, account: i64) {
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL WHERE id = ?",
        )
        .bind(account)
        .execute(&self.db)
        .await
        .expect("valid again");
        session_verdict::forget_refusal(&self.db, "qobuz", account).await;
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
    assert_eq!(
        listed
            .iter()
            .filter(|item| queue.contains(&item.id))
            .count(),
        queue.len()
    );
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
    assert!(listed.iter().any(|item| item.id == waiting));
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
    async fn reserve_account_ids(&self, from: i64) {
        sqlx::query(
            "INSERT INTO accounts (id, service_id, email, credentials_json, is_active, state) \
             SELECT ?, id, 'reserved', 'x', 0, 'disabled' FROM services WHERE name = 'spotify'",
        )
        .bind(from)
        .execute(&self.db)
        .await
        .expect("reserve ids");
    }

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

// ── Todos los puntos de entrada que usan una cuenta ──────────────────────────

const ENTRY_POINTS: [&str; 15] = [
    "cola",
    "preflight de una pista",
    "preflight en lote",
    "búsqueda global",
    "álbum completo",
    "artista completo",
    "streaming y precarga",
    "sync de biblioteca",
    "plantilla de migración",
    "deshacer migración",
    "búsqueda manual de destino",
    "favoritos",
    "envío de playlist (vista previa)",
    "envío de playlist (real)",
    "deshacer a medias",
];

/// Tope de peticiones por proveedor cuando el rechazo se descubre en marcha:
/// lo que iba en paralelo (como mucho cinco) y la comprobación.
const DISCOVERY_BOUND: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Variant {
    Unauthorized,
    Blocked,
    AlreadyMarked,
    AlreadyBlocked,
}

struct Seeded {
    qobuz: i64,
    tidal: i64,
}

/// Biblioteca con algo que hacer en cada punto de entrada.
async fn seed_everything(app: &App, tag: &str) -> Seeded {
    let qobuz = app
        .add_account("qobuz", EMAIL, &format!("sweep_qobuz_{tag}"), false)
        .await;
    let tidal = app
        .add_account("tidal", EMAIL, &format!("sweep_tidal_{tag}"), false)
        .await;
    let tidal_credentials = serde_json::json!({
        "access_token": format!("sweep_tidal_{tag}"),
        "expires_at": 4_102_444_800.0f64,
        "user_id": "77",
        "country_code": "US",
        "session_id": "synthetic-session",
    });
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(crypto::encrypt(&tidal_credentials.to_string()).expect("encrypt"))
        .bind(tidal)
        .execute(&app.db)
        .await
        .expect("tidal credentials");
    for track in 1..=2 {
        app.add_source("qobuz", track).await;
        app.add_source("tidal", track).await;
    }
    sqlx::raw_sql(&format!(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
             SELECT 3, id, 'spotify-3', 'OGG', 1 FROM services WHERE name = 'spotify'; \
         INSERT INTO playlists (id, name) VALUES (1, 'Sweep'); \
         INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 3, 0), (1, 4, 1); \
         INSERT INTO migration_jobs (id, source_service, destination_service, destination_account_id, \
             options, status) VALUES ('undo-job', 'spotify', 'qobuz', {qobuz}, '{{}}', 'completed'); \
         INSERT INTO migration_journal (job_id, destination_service, destination_account_id, \
             collection, destination_id, preexisting) VALUES ('undo-job', 'qobuz', {qobuz}, \
             'tracks', '123', 0), ('undo-job', 'qobuz', {qobuz}, 'tracks', '124', 0); \
         INSERT INTO migration_jobs (id, source_service, destination_service, destination_account_id, \
             options, status) VALUES ('undo-tidal', 'spotify', 'tidal', {tidal}, '{{}}', 'completed'); \
         INSERT INTO migration_journal (job_id, destination_service, destination_account_id, \
             collection, destination_id, preexisting) VALUES ('undo-tidal', 'tidal', {tidal}, \
             'tracks', '123', 0), ('undo-tidal', 'tidal', {tidal}, 'tracks', '124', 0); \
         INSERT INTO playlists (id, name) VALUES (2, 'Send'); \
         INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (2, 1, 0), (2, 2, 1);"
    ))
    .execute(&app.db)
    .await
    .expect("sweep library");
    Seeded { qobuz, tidal }
}

async fn run_entry_point(app: &App, seeded: &Seeded, entry: &str) {
    use syncify_tauri_lib::commands as cmd;
    use syncify_tauri_lib::services::catalog_search::{CatalogPageRequest, CatalogSearchGateway};

    let db = &app.db;
    let gateway = || CatalogSearchGateway::new(db.clone());
    let http = reqwest::Client::new();
    // Cada punto de entrada informa a su manera; aquí solo importa lo que sale
    // a la red.
    match entry {
        "cola" => {
            let rows = [
                app.enqueue_existing("qobuz", 1).await,
                app.enqueue_existing("tidal", 2).await,
            ];
            app.start_worker();
            settle().await;
            settle().await;
            let _ = rows;
            app.worker.stop();
        }
        "preflight de una pista" => {
            let _ = cmd::queue::evaluate_track_preflight(db, 3, None, None, false, true).await;
        }
        "preflight en lote" => {
            let _ = perform_preflight_download_batch(db, vec![3, 4], None, None, None, Some(true))
                .await;
        }
        "búsqueda global" => {
            let page = CatalogPageRequest::new(0, 10);
            let _ = cmd::catalog_search_commands::perform_catalog_search(
                db,
                &gateway(),
                "Session Song",
                page,
            )
            .await;
        }
        "álbum completo" => {
            let _ = cmd::full_album::build_full_album_tracklist(
                db,
                &gateway(),
                &Default::default(),
                1,
                true,
            )
            .await;
            for provider in ["qobuz", "tidal"] {
                let _ = cmd::catalog_search_commands::perform_catalog_album_tracks(
                    &gateway(),
                    provider,
                    ALBUM,
                    Some(ARTIST),
                )
                .await;
            }
        }
        "artista completo" => {
            let _ = cmd::full_artist::build_artist_discography(
                db,
                &gateway(),
                &Default::default(),
                1,
                true,
            )
            .await;
            for provider in ["qobuz", "tidal"] {
                let _ = cmd::catalog_search_commands::perform_catalog_artist_albums(
                    &gateway(),
                    provider,
                    ARTIST,
                )
                .await;
            }
        }
        "streaming y precarga" => {
            for track in [1, 2, 1] {
                let _ = syncify_tauri_lib::services::streaming::resolve_stream_for_track(
                    db, &http, track,
                )
                .await;
            }
        }
        "sync de biblioteca" => {
            for service in ["qobuz", "tidal"] {
                let _ = cmd::service::perform_sync_service(db, service, None, None).await;
            }
        }
        "plantilla de migración" => {
            sqlx::query(
                "INSERT INTO accounts (service_id, email, credentials_json, is_active, state) \
                 SELECT id, 'source@example.invalid', 'x', 1, 'enabled' FROM services \
                 WHERE name = 'spotify'",
            )
            .execute(db)
            .await
            .expect("source account");
            let tauri_app = tauri::test::mock_app();
            for destination in ["qobuz", "tidal"] {
                let template: i64 = sqlx::query_scalar(
                    "INSERT INTO migration_templates (name, source_service, destination_service, \
                     options) VALUES ('sweep ' || ?1, 'spotify', ?1, '{\"match_threshold\":0.85,\
                     \"skip_unmatched\":true,\"create_playlists\":true,\
                     \"merge_existing\":false,\"download_matched\":false}') RETURNING id",
                )
                .bind(destination)
                .fetch_one(db)
                .await
                .expect("template");
                let _ = cmd::migration::run_migration_template_on_demand(
                    tauri_app.handle(),
                    db,
                    template,
                )
                .await;
            }
        }
        "deshacer migración" | "deshacer a medias" => {
            for job in ["undo-job", "undo-tidal"] {
                let _ = cmd::migration::run_migration_undo(db, job).await;
            }
        }
        "búsqueda manual de destino" => {
            for service in ["qobuz", "tidal"] {
                let _ = cmd::migration::perform_search_destination_track(
                    db,
                    service.to_string(),
                    "Session Song".to_string(),
                    None,
                )
                .await;
            }
        }
        "favoritos" => {
            for service in ["qobuz", "tidal"] {
                let _ = cmd::favorites::perform_push_favorite_to_service(
                    db, service, "track", "123", true,
                )
                .await;
                let _ =
                    cmd::favorites::perform_sync_favorites(db, service, Some("tracks"), None).await;
            }
        }
        "envío de playlist (vista previa)" => {
            for account in [seeded.qobuz, seeded.tidal] {
                let _ = cmd::playlist_send::preview_playlist_send_core(db, 1, account).await;
            }
        }
        "envío de playlist (real)" => {
            for account in [seeded.qobuz, seeded.tidal] {
                let _ = cmd::playlist_send::send_playlist_core(db, 2, account).await;
            }
        }
        other => panic!("punto de entrada desconocido: {other}"),
    }
}

impl App {
    /// Encola una pista que ya tiene fuentes.
    async fn enqueue_existing(&self, service: &str, track: i64) -> i64 {
        let base = if service == "tidal" {
            TIDAL_ID
        } else {
            QOBUZ_ID
        };
        sqlx::query_scalar(
            "INSERT INTO download_queue \
             (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
              position, requested_quality, quality_preference) \
             SELECT ?, id, name, ?, 'queued', 1, 1, 'lossless', 'lossless' \
             FROM services WHERE name = ? RETURNING id",
        )
        .bind(track)
        .bind((base + track).to_string())
        .bind(service)
        .fetch_one(&self.db)
        .await
        .expect("queue row")
    }
}

/// (peticiones a Qobuz, peticiones a Tidal) de un punto de entrada.
async fn measure(index: usize, entry: &str, variant: Variant) -> (usize, usize) {
    let app = App::new().await;
    let tag = format!("{variant:?}_{index:02}");
    let seeded = seed_everything(&app, &tag).await;
    for service in ["qobuz", "tidal"] {
        session_verdict::reset_breaker(service);
    }
    // «A medias»: la primera escritura de cada proveedor sale bien.
    if entry == "deshacer a medias" && variant == Variant::Unauthorized {
        app.providers
            .catalog
            .lock()
            .expect("catalog")
            .healthy_budget = Some(1);
    } else {
        let qobuz_session = if variant == Variant::Blocked {
            Session::Blocked
        } else {
            Session::Expired
        };
        app.providers
            .set_session(&format!("sweep_qobuz_{tag}"), qobuz_session);
        app.providers.catalog.lock().expect("catalog").tidal_dead = true;
    }
    if matches!(variant, Variant::AlreadyMarked | Variant::AlreadyBlocked) {
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'token_expired'",
        )
        .execute(&app.db)
        .await
        .expect("mark");
        if variant == Variant::AlreadyBlocked {
            sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
                .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
                .bind(seeded.qobuz)
                .execute(&app.db)
                .await
                .expect("block");
        }
        // Como en un arranque con la cuenta ya marcada.
        session_verdict::install(&app.db).await;
    }

    run_entry_point(&app, &seeded, entry).await;
    settle().await;

    let catalog = app.providers.catalog.lock().expect("catalog");
    (catalog.requests.len(), catalog.tidal_requests.len())
}

#[tokio::test(flavor = "multi_thread")]
async fn no_entry_point_keeps_asking_a_rejected_account() {
    let _process_state = PROCESS_STATE.lock().await;
    let mut table = String::from(
        "punto de entrada | 401 (Qobuz/Tidal) | USER_BLOCKED | ya caducada | ya bloqueada\n",
    );
    let mut broken = Vec::new();
    for (index, entry) in ENTRY_POINTS.into_iter().enumerate() {
        let mut cells = Vec::new();
        for variant in [
            Variant::Unauthorized,
            Variant::Blocked,
            Variant::AlreadyMarked,
            Variant::AlreadyBlocked,
        ] {
            let (qobuz, tidal) = measure(index, entry, variant).await;
            cells.push(format!("{qobuz}/{tidal}"));
            // Cada entrada usa los dos proveedores: con la cuenta sana de
            // partida, los dos caminos tienen que llegar a la red. Así un 0
            // con la cuenta marcada significa algo.
            // La búsqueda manual de destino solo consulta un catálogo remoto en
            // Qobuz; en Tidal mira la biblioteca local.
            let uses_tidal = entry != "búsqueda manual de destino";
            let within = match variant {
                Variant::Unauthorized | Variant::Blocked => {
                    (1..=DISCOVERY_BOUND).contains(&qobuz)
                        && if uses_tidal {
                            (1..=DISCOVERY_BOUND).contains(&tidal)
                        } else {
                            tidal == 0
                        }
                }
                Variant::AlreadyMarked | Variant::AlreadyBlocked => qobuz + tidal == 0,
            };
            if !within {
                broken.push(format!("{entry} {variant:?}: {qobuz}/{tidal}"));
            }
        }
        table.push_str(&format!("{entry} | {}\n", cells.join(" | ")));
    }
    eprintln!("{table}");
    assert!(broken.is_empty(), "{broken:#?}\n{table}");
}

// ── Nadie escribe la cabecera de la cuenta fuera del punto único ─────────────

/// Menciones de `Bearer`/`Authorization` que no son de una cuenta de Tidal
/// (Spotify, Apple Music, ListenBrainz, SoundCloud y redacción de logs). Subir
/// un número exige comprobar que no es Qobuz ni Tidal.
const OTHER_PROVIDERS: &[(&str, usize)] = &[
    ("crates/syncify-flac-writer/src/lib.rs", 1),
    ("crates/syncify-lyrics-engine/src/sources/apple_music.rs", 4),
    ("crates/syncify-lyrics-engine/src/sources/spotify.rs", 4),
    ("src-tauri/src/commands/auth.rs", 2),
    ("src-tauri/src/download/soundcloud.rs", 1),
    ("src-tauri/src/logs_history.rs", 1),
    ("src-tauri/src/services/animated_cover.rs", 2),
    ("src-tauri/src/services/apple_music.rs", 2),
    ("src-tauri/src/services/catalog_search.rs", 5),
    ("src-tauri/src/services/listenbrainz.rs", 2),
    ("src-tauri/src/services/logging.rs", 3),
    ("src-tauri/src/services/soundcloud.rs", 3),
    ("src-tauri/src/services/spotify.rs", 19),
    ("src-tauri/src/services/streaming.rs", 1),
];
const SINGLE_POINT: &str = "crates/syncify-core-domain/src/account_http.rs";

fn rust_sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name != "target" && name != "tests")
            {
                rust_sources(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn only_the_single_point_writes_an_account_credential_header() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root");
    let mut sources = Vec::new();
    rust_sources(&root.join("src-tauri/src"), &mut sources);
    rust_sources(&root.join("crates"), &mut sources);
    let mut broken = Vec::new();
    for path in sources {
        let name = path
            .strip_prefix(root)
            .expect("inside the repo")
            .to_string_lossy()
            .replace('\\', "/");
        if name == SINGLE_POINT {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("source");
        if text.to_ascii_lowercase().contains("\"x-user-auth-token\"") {
            broken.push(format!("{name}: escribe X-User-Auth-Token"));
        }
        let bearer: usize = [
            "bearer_auth(",
            "\"Bearer ",
            "header::AUTHORIZATION",
            "\"Authorization\"",
        ]
        .iter()
        .map(|pattern| text.matches(pattern).count())
        .sum();
        let allowed = OTHER_PROVIDERS
            .iter()
            .find(|(file, _)| *file == name)
            .map_or(0, |(_, count)| *count);
        if bearer > allowed {
            broken.push(format!(
                "{name}: {bearer} cabeceras de autorización, {allowed} esperadas"
            ));
        }
    }
    assert!(
        broken.is_empty(),
        "Las peticiones de una cuenta de Qobuz o Tidal salen por account_http::send: {broken:#?}"
    );
}

// ── Cortacircuitos, comprobación no concluyente y espera ─────────────────────

async fn queued_rows(app: &App, tracks: i64) -> Vec<i64> {
    let mut rows = Vec::new();
    for track in 1..=tracks {
        rows.push(app.enqueue(track, false).await);
    }
    rows
}

fn reset_pauses() {
    session_verdict::reset_breaker("qobuz");
    session_verdict::reset_breaker("tidal");
}

#[tokio::test(flavor = "multi_thread")]
async fn three_rejections_in_a_row_pause_the_service_even_if_the_user_endpoint_answers() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "breaker_token_01", false)
        .await;
    app.providers
        .set_session("breaker_token_01", Session::StrayUnauthorized);
    let rows = queued_rows(&app, 4).await;
    app.concurrency(1).await;
    app.start_worker();
    app.waiting(rows[2]).await;
    settle().await;
    app.worker.stop();

    assert!(session_verdict::is_paused("qobuz"));
    assert_eq!(app.providers.count("/qobuz/track/get"), 3);
    assert_eq!(app.row(rows[3]).await.status, "queued");
    assert_eq!(app.providers.count("/qobuz/user/get"), 1);
    assert_eq!(app.mark(account).await.0, 0, "la sesión responde");
    for id in &rows[..2] {
        let row = app.row(*id).await;
        let next: Option<String> =
            sqlx::query_scalar("SELECT next_attempt_at FROM download_queue WHERE id = ?")
                .bind(id)
                .fetch_one(&app.db)
                .await
                .expect("row");
        assert!(next.is_some(), "reintentable, no perdida: {row:?}");
    }
    reset_pauses();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_401_followed_by_downloads_does_not_pause() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "isolated_token_01", false)
        .await;
    app.providers.catalog.lock().expect("catalog").stray_tracks = vec![1, 3];
    let rows = queued_rows(&app, 4).await;
    app.concurrency(1).await;
    app.start_worker();
    app.until(rows[1], |row| row.status == "complete").await;
    app.until(rows[3], |row| row.status == "complete").await;
    app.worker.stop();
    assert!(!session_verdict::is_paused("qobuz"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_cannot_be_made_pauses_and_resumes_on_its_own() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_secs(3));
    let account = app
        .add_account("qobuz", EMAIL, "check_down_qobuz_token_01", false)
        .await;
    app.providers
        .set_session("check_down_qobuz_token_01", Session::CheckDown);
    let rows = queued_rows(&app, 4).await;
    app.concurrency(1).await;
    app.start_worker();
    app.waiting(rows[0]).await;
    settle().await;

    // Con el servicio en pausa las demás ni se reclaman.
    for id in &rows[1..] {
        assert_eq!(app.row(*id).await.status, "queued");
    }
    assert_eq!(app.providers.requests().len(), 2, "no dos por fila");
    assert_eq!(app.mark(account).await.0, 0);
    app.providers
        .set_session("check_down_qobuz_token_01", Session::Healthy);
    for id in &rows {
        app.until(*id, |row| row.status == "complete").await;
    }
    app.worker.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_that_cannot_be_checked_keeps_waiting_until_it_can() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(500));
    let account = app
        .add_account("qobuz", EMAIL, "pending_dead_token_01", true)
        .await;
    app.providers
        .set_session("pending_fresh_token_01", Session::CheckDown);
    let waiting = app.enqueue(1, true).await;
    let legacy = app.legacy_failed_row(2).await;
    app.start_worker();
    app.waiting(waiting).await;

    let login = app.reconnect("pending_fresh_token_01").await;
    assert!(login.success, "{:?}", login.error);
    assert_eq!(
        app.mark(account).await,
        (1, Some(session_verdict::ACCOUNT_PENDING_REASON.to_string()))
    );
    settle().await;
    assert_eq!(app.row(legacy).await.status, "failed", "no se re-encola");
    assert_eq!(app.row(waiting).await.status, "queued");
    assert_eq!(app.providers.count("/qobuz/track/get"), 0);

    app.providers
        .set_session("pending_fresh_token_01", Session::Healthy);
    for id in [waiting, legacy] {
        app.until(id, |row| row.status == "complete").await;
    }
    app.worker.stop();
    assert_eq!(app.mark(account).await, (0, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_claimed_during_a_check_and_either_service_releases_a_waiting_row() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "claim_dead_token_01", true)
        .await;
    app.add_account("tidal", EMAIL, "claim_tidal_token_01", false)
        .await;
    let row = app.enqueue(1, true).await;
    sqlx::query(
        "UPDATE download_queue SET failure_class = 'waiting_reconnect:qobuz,tidal' WHERE id = ?",
    )
    .bind(row)
    .execute(&app.db)
    .await
    .expect("marker");
    let worker = DownloadWorker::new(app.db.clone(), app.worker.clone());

    let checking = session_verdict::hold("tidal");
    assert!(worker.claim_next_item().await.is_none());
    drop(checking);
    assert_eq!(worker.claim_next_item().await.map(|item| item.0), Some(row));
}

/// Un lote que descubre el rechazo a mitad deja lo pendiente como pendiente.
#[tokio::test(flavor = "multi_thread")]
async fn a_migration_stops_at_the_rejection_and_leaves_the_rest_pending() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let seeded = seed_everything(&app, "batch_01").await;
    for track in [1, 2, 4] {
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
             SELECT ?, id, 'spotify-' || ?, 'OGG', 1 FROM services WHERE name = 'spotify'",
        )
        .bind(track)
        .bind(track)
        .execute(&app.db)
        .await
        .expect("spotify source");
    }
    app.providers
        .set_session("sweep_qobuz_batch_01", Session::Expired);

    run_entry_point(&app, &seeded, "plantilla de migración").await;

    let statuses: Vec<(String, i64)> = sqlx::query_as(
        "SELECT i.status, COUNT(*) FROM migration_items i JOIN migration_jobs j ON j.id = i.job_id \
         WHERE j.destination_service = 'qobuz' AND j.id <> 'undo-job' GROUP BY i.status",
    )
    .fetch_all(&app.db)
    .await
    .expect("items");
    assert!(!statuses.is_empty());
    assert!(
        // `matched` es pendiente de escribir: el reintento lo retoma.
        statuses
            .iter()
            .all(|(status, _)| status == "pending" || status == "matched"),
        "{statuses:?}"
    );
    let job: String = sqlx::query_scalar(
        "SELECT status FROM migration_jobs WHERE destination_service = 'qobuz' \
             AND id <> 'undo-job'",
    )
    .fetch_one(&app.db)
    .await
    .expect("job");
    assert_eq!(job, "failed");
}

// ── Lotes a medias ───────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_undo_that_is_rejected_halfway_leaves_the_rest_to_be_undone() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    seed_everything(&app, "undo_half_01").await;
    app.providers
        .catalog
        .lock()
        .expect("catalog")
        .healthy_budget = Some(1);

    let error = syncify_tauri_lib::commands::migration::run_migration_undo(&app.db, "undo-job")
        .await
        .expect_err("the second removal is rejected");

    assert!(error.contains("Undo stopped after 1"), "{error}");
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT state FROM migration_journal WHERE job_id = 'undo-job' ORDER BY id",
    )
    .fetch_all(&app.db)
    .await
    .expect("journal");
    assert_eq!(states, ["undone", "active"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_send_rejected_halfway_stops_there() {
    let _process_state = PROCESS_STATE.lock().await;
    for service in ["qobuz", "tidal"] {
        let app = App::new().await;
        reset_pauses();
        let seeded = seed_everything(&app, &format!("send_half_{service}")).await;
        let account = if service == "qobuz" {
            seeded.qobuz
        } else {
            seeded.tidal
        };
        // Crear la playlist sale bien; lo siguiente se rechaza.
        app.providers
            .catalog
            .lock()
            .expect("catalog")
            .healthy_budget = Some(1);

        let result =
            syncify_tauri_lib::commands::playlist_send::send_playlist_core(&app.db, 2, account)
                .await
                .expect("the send reports how far it got");

        assert!(result.created, "{service}: {result:?}");
        assert_eq!(result.added, 0, "{service}: {result:?}");
        let error = result.error.expect("why it stopped");
        assert!(error.contains("session expired"), "{error}");
        let catalog = app.providers.catalog.lock().expect("catalog");
        let asked = catalog.requests.len() + catalog.tidal_requests.len();
        assert!(asked <= 3, "{service}: {asked}");
    }
}

// ── A. El cortacircuitos cuenta por endpoint ─────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_healthy_lookup_does_not_hide_a_rejected_stream() {
    let _process_state = PROCESS_STATE.lock().await;
    for service in ["qobuz", "tidal"] {
        let app = App::new().await;
        reset_pauses();
        let token = format!("stream_dead_{service}_token_01");
        app.add_account(service, EMAIL, &token, false).await;
        app.providers
            .set_session(&token, Session::StreamUnauthorized);
        app.providers
            .catalog
            .lock()
            .expect("catalog")
            .tidal_stream_dead = true;
        app.grow_library().await;
        for track in 1..=LARGE {
            app.add_source(service, track).await;
            app.enqueue_existing(service, track).await;
        }
        sqlx::query("UPDATE download_queue SET allow_fallback = 0")
            .execute(&app.db)
            .await
            .expect("no fallback");
        app.concurrency(PARALLEL).await;
        app.start_worker();
        for _ in 0..200 {
            if session_verdict::is_paused(service) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        settle().await;
        app.worker.stop();

        assert!(session_verdict::is_paused(service), "{service}");
        let asked = {
            let catalog = app.providers.catalog.lock().expect("catalog");
            catalog.requests.len() + catalog.tidal_requests.len()
        };
        eprintln!("cortacircuitos {service}: {asked} peticiones");
        // Lo que iba en paralelo, con su ficha, y la comprobación.
        assert!(asked <= PARALLEL * 5, "{service}: {asked}");
        reset_pauses();
    }
}

// ── B, E, F. Arranque ────────────────────────────────────────────────────────

async fn pending(app: &App, token: &str) -> i64 {
    let account = app.add_account("qobuz", EMAIL, token, true).await;
    sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
        .bind(session_verdict::ACCOUNT_PENDING_REASON)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("pending");
    account
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_check_outlives_the_runtime_that_installed_the_gate() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(300));
    let account = pending(&app, "outlives_setup_token_01").await;
    let db = app.db.clone();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("setup runtime");
        runtime.block_on(session_verdict::install(&db));
    })
    .join()
    .expect("setup thread");

    for _ in 0..100 {
        if app.mark(account).await == (0, None) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "la comprobación nunca corrió: {:?}",
        app.mark(account).await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_check_never_asks_beside_a_blocked_account() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(100));
    let blocked = app
        .add_account(
            "qobuz",
            "blocked@example.invalid",
            "beside_blocked_token_01",
            true,
        )
        .await;
    sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
        .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
        .bind(blocked)
        .execute(&app.db)
        .await
        .expect("block");
    pending(&app, "beside_pending_token_01").await;
    session_verdict::install(&app.db).await;
    settle().await;
    assert!(app.providers.requests().is_empty());
}

#[test]
fn the_gate_is_installed_before_anything_is_spawned() {
    let main = include_str!("../src/main.rs");
    let installed = main.find("session_verdict::install(").expect("install");
    let spawned = main.find("async_runtime::spawn(").expect("spawn");
    assert!(installed < spawned);
}

// ── C. El bloqueo se lee en cualquier error ──────────────────────────────────

fn qobuz_client(token: &str) -> syncify_tauri_lib::services::qobuz::QobuzClient {
    use syncify_tauri_lib::services::qobuz::{QobuzClient, QOBUZ_APP_ID, QOBUZ_APP_SECRET};
    QobuzClient::new_with_token(
        QOBUZ_APP_ID.to_string(),
        QOBUZ_APP_SECRET.to_string(),
        token.to_string(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_is_recognised_whatever_the_status_and_stops_the_formats() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "blocked_400_token_01", false)
        .await;
    app.providers
        .set_session("blocked_400_token_01", Session::BlockedStream);
    let row = app.enqueue(1, false).await;
    app.start_worker();
    app.waiting(row).await;
    app.worker.stop();

    assert_eq!(app.providers.count("/qobuz/track/getFileUrl"), 1);
    assert_eq!(
        app.mark(account).await,
        (1, Some(session_verdict::ACCOUNT_BLOCKED_REASON.to_string()))
    );
}

// ── D. Fallo cerrado ─────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_when_the_account_cannot_be_read_or_there_is_no_gate() {
    use syncify_core_domain::account_http;
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let healthy = app
        .add_account("qobuz", EMAIL, "closed_ok_token_01", false)
        .await;
    app.add_account("qobuz", "x@example.invalid", "closed_marked_token_01", true)
        .await;
    // Como la deja un rechazo del proveedor: con su motivo.
    sqlx::query(
        "UPDATE accounts SET invalid_reason = 'token_expired' WHERE credentials_invalid = 1",
    )
    .execute(&app.db)
    .await
    .expect("reason");
    session_verdict::install(&app.db).await;
    sqlx::query("ALTER TABLE accounts RENAME TO accounts_gone")
        .execute(&app.db)
        .await
        .expect("unreadable");

    let unreadable = qobuz_client("closed_ok_token_01")
        .search_track("x", 1)
        .await
        .expect_err("closed");
    assert!(
        unreadable.contains("could not read the account"),
        "{unreadable}"
    );
    // Lo ya rechazado se precargó: se niega como lo que es.
    let marked = qobuz_client("closed_marked_token_01")
        .search_track("x", 1)
        .await
        .expect_err("refused");
    assert!(
        session_verdict::expired_service(&marked).is_some(),
        "{marked}"
    );

    sqlx::query("ALTER TABLE accounts_gone RENAME TO accounts")
        .execute(&app.db)
        .await
        .expect("restore");
    assert_eq!(app.mark(healthy).await, (0, None), "no es una cuenta mala");

    account_http::uninstall_for_test();
    account_http::require_gate_for_test(true);
    let ungated = qobuz_client("closed_ok_token_01")
        .search_track("x", 1)
        .await;
    account_http::require_gate_for_test(false);
    assert!(ungated.is_err());
    assert!(app.providers.requests().is_empty());
}

// ── G. La renovación de Tidal respeta pausa y bloqueo ────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tidal_refresh_respects_pause_and_block() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_secs(30));
    let account = app
        .add_account("tidal", EMAIL, "refresh_tidal_token_01", false)
        .await;
    let creds: syncify_tidal_downloader::TidalGuiCredentials =
        serde_json::from_value(serde_json::json!({"access_token": "a", "refresh_token": "r"}))
            .expect("credentials");
    let refresh = || async {
        syncify_tidal_downloader::refresh_gui_token(&reqwest::Client::new(), &creds)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    };

    session_verdict::pause("tidal");
    let paused = refresh().await.expect_err("paused");
    assert!(paused.contains("is not accepting requests"), "{paused}");

    reset_pauses();
    sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
        .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("block");
    let blocked = refresh().await.expect_err("blocked");
    assert!(blocked.contains("blocked this account"), "{blocked}");
}

// ── H. Lo que ve la persona ──────────────────────────────────────────────────

#[test]
fn account_errors_are_plain_sentences_the_code_can_still_recognise() {
    for service in ["qobuz", "tidal"] {
        for message in [
            session_verdict::expired_error(service),
            session_verdict::blocked_error(service),
            session_verdict::paused_error(service),
        ] {
            assert!(!message.contains('['), "{message}");
            assert_eq!(session_verdict::stopped_service(&message), Some(service));
            assert_eq!(
                session_verdict::stopped_service(&format!("Search failed: {message}")),
                Some(service)
            );
        }
    }
}

// ── La máquina de estados de una cuenta ──────────────────────────────────────
// La tabla está en `services/session_verdict.rs`; aquí va una fila por
// transición.

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Healthy,
    Expired,
    Blocked,
    Pending,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Event {
    Success,
    Unauthorized,
    Forbidden,
    UserBlocked,
    ServerError,
    Network,
    Restart,
    Reconnect,
}

/// (estado, evento, estado final, ¿sale alguna petición con la cuenta?)
const TRANSITIONS: &[(State, Event, State, bool)] = {
    use Event::*;
    use State::*;
    &[
        (Healthy, Success, Healthy, true),
        (Healthy, Unauthorized, Expired, true),
        (Healthy, Forbidden, Healthy, true),
        (Healthy, UserBlocked, Blocked, true),
        (Healthy, ServerError, Healthy, true),
        (Healthy, Network, Healthy, true),
        (Healthy, Restart, Healthy, true),
        (Healthy, Reconnect, Healthy, true),
        (Expired, Success, Expired, false),
        (Expired, Unauthorized, Expired, false),
        (Expired, Forbidden, Expired, false),
        (Expired, UserBlocked, Expired, false),
        (Expired, ServerError, Expired, false),
        (Expired, Network, Expired, false),
        (Expired, Restart, Expired, false),
        (Expired, Reconnect, Healthy, true),
        (Blocked, Success, Blocked, false),
        (Blocked, Unauthorized, Blocked, false),
        (Blocked, Forbidden, Blocked, false),
        (Blocked, UserBlocked, Blocked, false),
        (Blocked, ServerError, Blocked, false),
        (Blocked, Network, Blocked, false),
        (Blocked, Restart, Blocked, false),
        (Blocked, Reconnect, Healthy, true),
        // Pendiente: el evento es lo que recibe su comprobación.
        (Pending, Success, Healthy, true),
        (Pending, Unauthorized, Expired, true),
        (Pending, Forbidden, Pending, true),
        (Pending, UserBlocked, Blocked, true),
        (Pending, ServerError, Pending, true),
        (Pending, Network, Pending, true),
        (Pending, Restart, Healthy, true),
        (Pending, Reconnect, Healthy, true),
        // Pausada: el evento es la primera petición al vencer la pausa.
        (Paused, Success, Healthy, true),
        (Paused, Unauthorized, Paused, true),
        (Paused, Forbidden, Healthy, true),
        (Paused, UserBlocked, Blocked, true),
        (Paused, ServerError, Healthy, true),
        (Paused, Network, Healthy, true),
        (Paused, Restart, Healthy, true),
        (Paused, Reconnect, Healthy, true),
    ]
};

/// Lo que contesta el proveedor a una reconexión que no sale bien.
const RECONNECT_OUTCOMES: &[(Event, State)] = &[
    (Event::Unauthorized, State::Expired),
    (Event::Forbidden, State::Pending),
    (Event::UserBlocked, State::Blocked),
    (Event::ServerError, State::Pending),
    (Event::Network, State::Pending),
];

fn answer_for(state: State, event: Event) -> Session {
    match event {
        // Con la pausa lo que se prueba es un 401 que `user/get` no confirma.
        Event::Unauthorized if state == State::Paused => Session::UseUnauthorized,
        Event::Unauthorized => Session::Expired,
        Event::Forbidden => Session::Forbidden,
        Event::UserBlocked => Session::Blocked,
        Event::ServerError => Session::ServerError,
        Event::Network => Session::Dropped,
        Event::Success | Event::Restart | Event::Reconnect => Session::Healthy,
    }
}

async fn state_of(app: &App, account: i64) -> State {
    match app.mark(account).await {
        (0, _) if session_verdict::is_paused("qobuz") => State::Paused,
        (0, _) => State::Healthy,
        (_, Some(reason)) if reason == session_verdict::ACCOUNT_BLOCKED_REASON => State::Blocked,
        (_, Some(reason)) if reason == session_verdict::ACCOUNT_PENDING_REASON => State::Pending,
        _ => State::Expired,
    }
}

async fn put_in(app: &App, state: State, token: &str) -> i64 {
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(400));
    let marked = matches!(state, State::Expired | State::Blocked | State::Pending);
    let account = app.add_account("qobuz", EMAIL, token, marked).await;
    let reason = match state {
        State::Expired => Some("token_expired"),
        State::Blocked => Some(session_verdict::ACCOUNT_BLOCKED_REASON),
        State::Pending => Some(session_verdict::ACCOUNT_PENDING_REASON),
        State::Healthy | State::Paused => None,
    };
    sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
        .bind(reason)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("state");
    if state == State::Paused {
        app.providers.set_session(token, Session::UseUnauthorized);
        for _ in 0..3 {
            let _ = qobuz_client(token).search_track("x", 1).await;
        }
        assert!(session_verdict::is_paused("qobuz"));
        // Durante la pausa no sale nada.
        let asked = app.providers.requests().len();
        let _ = qobuz_client(token).search_track("x", 1).await;
        assert_eq!(app.providers.requests().len(), asked);
    }
    account
}

async fn transition(index: usize, state: State, event: Event, expected: State, sends: bool) {
    let app = App::new().await;
    // Cada caso es una base nueva: con el mismo id, la comprobación pendiente
    // de un caso anterior ocuparía la de este.
    app.reserve_account_ids(100 + index as i64 * 10).await;
    let token = format!("machine_token_{index:04}");
    let account = put_in(&app, state, &token).await;
    let before = app.providers.requests().len();
    let fresh = format!("machine_fresh_{index:04}");
    app.providers.set_session(&token, answer_for(state, event));

    match (state, event) {
        (_, Event::Reconnect) => {
            app.reconnect(&fresh).await;
        }
        (State::Pending, _) => {
            // El arranque retoma la comprobación.
            session_verdict::install(&app.db).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
        }
        (_, event) => {
            if event == Event::Restart {
                reset_pauses();
                session_verdict::install(&app.db).await;
            }
            if state == State::Paused && event != Event::Restart {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let _ = qobuz_client(&token).search_track("x", 1).await;
        }
    }

    let case = format!("{state:?} + {event:?}");
    assert_eq!(state_of(&app, account).await, expected, "{case}");
    assert_eq!(
        app.providers.requests().len() > before,
        sends,
        "{case}: {:?}",
        &app.providers.requests()[before..]
    );
    reset_pauses();
}

#[tokio::test(flavor = "multi_thread")]
async fn every_transition_of_the_account_state_machine() {
    let _process_state = PROCESS_STATE.lock().await;
    assert_eq!(TRANSITIONS.len(), 5 * 8);
    for (index, (state, event, expected, sends)) in TRANSITIONS.iter().enumerate() {
        transition(index, *state, *event, *expected, *sends).await;
    }
    // Reconexión que no sale bien, desde caducada.
    for (index, (answer, expected)) in RECONNECT_OUTCOMES.iter().enumerate() {
        let app = App::new().await;
        let token = format!("machine_old_{index:04}");
        let account = put_in(&app, State::Expired, &token).await;
        let fresh = format!("machine_new_{index:04}");
        app.providers
            .set_session(&fresh, answer_for(State::Expired, *answer));
        app.reconnect(&fresh).await;
        assert_eq!(state_of(&app, account).await, *expected, "{answer:?}");
    }
    for (index, (answer, _)) in RECONNECT_OUTCOMES.iter().enumerate() {
        let app = App::new().await;
        let token = format!("machine_blocked_old_{index:04}");
        let account = put_in(&app, State::Blocked, &token).await;
        let fresh = format!("machine_blocked_new_{index:04}");
        app.providers
            .set_session(&fresh, answer_for(State::Blocked, *answer));
        app.reconnect(&fresh).await;
        assert_eq!(
            state_of(&app, account).await,
            State::Blocked,
            "bloqueada + {answer:?}"
        );
    }
}

// ── C. El buscador también lee el bloqueo ────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_global_search_reads_a_block_sent_with_any_status() {
    use syncify_tauri_lib::services::catalog_search::{CatalogPageRequest, CatalogSearchGateway};
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "search_400_token_01", false)
        .await;
    app.providers
        .set_session("search_400_token_01", Session::BlockedAs400);
    let _ = syncify_tauri_lib::commands::catalog_search_commands::perform_catalog_search(
        &app.db,
        &CatalogSearchGateway::new(app.db.clone()),
        "Session Song",
        CatalogPageRequest::new(0, 10),
    )
    .await;
    assert_eq!(
        app.mark(account).await,
        (1, Some(session_verdict::ACCOUNT_BLOCKED_REASON.to_string()))
    );
}

// ── J. Hermanas agotadas ─────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn after_the_siblings_only_an_expired_session_may_use_the_other_service() {
    let _process_state = PROCESS_STATE.lock().await;
    for (tag, sibling, crosses) in [
        ("missing", Session::Missing, true),
        ("blocked", Session::Blocked, false),
    ] {
        let app = App::new().await;
        reset_pauses();
        let spare = format!("sibling_{tag}_token_01");
        let dead = format!("primary_{tag}_token_01");
        app.add_account("qobuz", "spare@example.invalid", &spare, false)
            .await;
        // La de id más alto es la primera del plan.
        app.add_account("qobuz", EMAIL, &dead, false).await;
        app.add_account("tidal", EMAIL, &format!("sibling_tidal_{tag}_01"), false)
            .await;
        app.providers.set_session(&dead, Session::Expired);
        app.providers.set_session(&spare, sibling);
        app.add_source("qobuz", 1).await;
        app.add_source("tidal", 1).await;
        let request = app.planned_request(1).await;
        let tidal = Arc::new(RecordingTidal::default());

        let outcome = app
            .orchestrator(&tidal)
            .download_track_cancellable(&request, None)
            .await;

        assert!(
            app.providers
                .requests()
                .iter()
                .any(|(_, token)| *token == spare),
            "la hermana se probó"
        );
        if crosses {
            let delivered = outcome.unwrap_or_else(|error| panic!("{tag}: {error}"));
            assert_eq!(delivered.effective_service.as_deref(), Some("tidal"));
        } else {
            let error = outcome.expect_err("blocked").to_string();
            assert!(
                session_verdict::blocked_service(&error).is_some(),
                "{error}"
            );
            assert!(tidal.requested().is_empty());
        }
    }
}

// ── K. Una renovación colgada ────────────────────────────────────────────────

/// Renovación que nunca contesta, o que entrega un token nuevo.
struct Renewal(Option<&'static str>);

impl syncify_tauri_lib::commands::account_refresh::CredentialRefreshTransport for Renewal {
    fn refresh<'a>(
        &'a self,
        _db: &'a SqlitePool,
        _service: &'a str,
        _account_id: i64,
        _creds: &'a serde_json::Value,
    ) -> Pin<
        Box<
            dyn Future<
                    Output = Result<
                        serde_json::Value,
                        syncify_tauri_lib::commands::account_refresh::RefreshError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            match self.0 {
                Some(token) => Ok(serde_json::json!({
                    "access_token": token,
                    "refresh_token": "r",
                    "expires_at": 4_102_444_800.0f64,
                })),
                None => std::future::pending().await,
            }
        })
    }
}

async fn expired_tidal(app: &App) -> i64 {
    let account = app
        .add_account("tidal", EMAIL, "old_tidal_access_01", false)
        .await;
    let credentials = serde_json::json!({
        "access_token": "old_tidal_access_01",
        "refresh_token": "r",
        "expires_at": 1_000.0,
    });
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt"))
        .bind(account)
        .execute(&app.db)
        .await
        .expect("expired token");
    account
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hung_refresh_does_not_hold_the_other_checks() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(2));
    let tidal = expired_tidal(&app).await;
    let qobuz = app
        .add_account("qobuz", EMAIL, "beside_hung_token_01", false)
        .await;
    let db = app.db.clone();
    let hung = tokio::spawn(async move {
        session_verdict::verify(&db, "tidal", Some(tidal), &Renewal(None)).await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;

    let other = tokio::time::timeout(
        Duration::from_secs(1),
        session_verdict::verify(&app.db, "qobuz", Some(qobuz), &Renewal(None)),
    )
    .await
    .expect("no espera a la colgada");
    assert_eq!(other, session_verdict::Verdict::Valid);
    assert_eq!(
        hung.await.expect("task"),
        session_verdict::Verdict::Unreachable
    );
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(30));
}

// ── L. Una cuenta pendiente de Tidal se renueva antes de preguntar ───────────

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_tidal_account_refreshes_before_it_is_checked() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = expired_tidal(&app).await;
    sqlx::query("UPDATE accounts SET credentials_invalid = 1, invalid_reason = ? WHERE id = ?")
        .bind(session_verdict::ACCOUNT_PENDING_REASON)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("pending");
    session_verdict::install(&app.db).await;

    let done = session_verdict::check_pending_for_test(
        &app.db,
        "tidal",
        account,
        &Renewal(Some("new_tidal_access_01")),
    )
    .await;

    assert!(done);
    assert_eq!(app.mark(account).await, (0, None));
}

// ── M. El rechazo de cuenta es terminal para quien llama ─────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tidal_account_refusal_is_not_retried_as_a_passing_failure() {
    use syncify_tauri_lib::services::tidal::TidalAlbumExpansionStatus;
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("tidal", EMAIL, "refused_tidal_token_01", true)
        .await;

    assert!(
        !syncify_tauri_lib::services::http_retry::is_transient_error_message(
            &session_verdict::expired_error("tidal")
        )
    );
    let expansion =
        syncify_tauri_lib::services::TidalClient::new("refused_tidal_token_01".to_string())
            .get_album_tracks_expanded(1, 0, 10)
            .await
            .expect("classified");
    assert_eq!(expansion.status, TidalAlbumExpansionStatus::AuthFailed);
    assert!(app
        .providers
        .catalog
        .lock()
        .expect("catalog")
        .tidal_requests
        .is_empty());
}

// ── N. Playlists cortadas a mitad de una migración ───────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn playlists_cut_by_a_rejection_are_finished_by_retrying_the_job() {
    use syncify_tauri_lib::commands::migration::{
        execute_migration_job, retry_migration_core, MigrationJobRequest,
    };
    use syncify_tauri_lib::models::MigrationOptions;
    let _process_state = PROCESS_STATE.lock().await;
    // La forma nueva (`collections`) y la antigua (solo `create_playlists`).
    for (tag, collections) in [
        ("collections", Some(vec!["playlists".to_string()])),
        ("legacy", None),
    ] {
        let app = App::new().await;
        reset_pauses();
        let token = format!("playlist_job_{tag}_01");
        let account = app.add_account("qobuz", EMAIL, &token, false).await;
        app.add_source("qobuz", 1).await;
        app.add_source("qobuz", 2).await;
        sqlx::raw_sql(
            "INSERT INTO accounts (id, service_id, email, credentials_json, is_active, state) \
                 SELECT 900, id, 's@example.invalid', 'x', 1, 'enabled' FROM services \
                 WHERE name = 'spotify'; \
             INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
                 SELECT t.id, s.id, 'sp-' || t.id, 'OGG', 1 FROM tracks t, services s \
                 WHERE s.name = 'spotify' AND t.id IN (1, 2); \
             INSERT INTO playlists (id, account_id, name, external_id, source_service) \
                 VALUES (10, 900, 'Cut', 'sp-list', 'spotify'); \
             INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (10, 1, 0), (10, 2, 1);",
        )
        .execute(&app.db)
        .await
        .expect("source playlist");
        // Los favoritos o la creación salen; lo que venga después se rechaza.
        let budget = if collections.is_some() { 1 } else { 4 };
        app.providers
            .catalog
            .lock()
            .expect("catalog")
            .healthy_budget = Some(budget);
        let tauri_app = tauri::test::mock_app();
        let options = MigrationOptions {
            create_playlists: true,
            skip_unmatched: true,
            merge_existing: false,
            download_matched: false,
            match_threshold: 0.85,
        };
        let outcome = execute_migration_job(
            tauri_app.handle(),
            &app.db,
            MigrationJobRequest {
                source_service: "spotify".to_string(),
                destination_service: "qobuz".to_string(),
                playlist_ids: None,
                options,
                source_account_id: None,
                destination_account_id: Some(account),
                collections: collections.clone(),
                incremental_add_only: false,
            },
        )
        .await;
        let (job, status): (String, String) =
            sqlx::query_as("SELECT id, status FROM migration_jobs")
                .fetch_one(&app.db)
                .await
                .unwrap_or_else(|error| panic!("{tag}: {error} {outcome:?}"));
        assert_eq!(status, "failed", "{tag}: {outcome:?}");

        // La persona reconecta: la cuenta vuelve a servir.
        app.providers
            .catalog
            .lock()
            .expect("catalog")
            .healthy_budget = None;
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL WHERE id = ?",
        )
        .bind(account)
        .execute(&app.db)
        .await
        .expect("valid again");
        session_verdict::forget_refusal(&app.db, "qobuz", account).await;

        retry_migration_core(tauri_app.handle(), &app.db, job.clone())
            .await
            .unwrap_or_else(|error| panic!("{tag}: {error}"));

        let status: String = sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = ?")
            .bind(&job)
            .fetch_one(&app.db)
            .await
            .expect("job");
        let playlists: Vec<String> = sqlx::query_scalar(
            "SELECT status FROM migration_items WHERE job_id = ? AND kind = 'playlist'",
        )
        .bind(&job)
        .fetch_all(&app.db)
        .await
        .expect("items");
        assert_eq!(status, "completed", "{tag}: {playlists:?}");
        assert_eq!(playlists, ["transferred"], "{tag}");
    }
}

// ── Un bloqueo solo lo levanta una comprobación con éxito ────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_that_cannot_be_checked_keeps_the_account_blocked() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(100));
    app.add_account(
        "qobuz",
        "spare@example.invalid",
        "still_spare_token_01",
        false,
    )
    .await;
    let account = app
        .add_account("qobuz", EMAIL, "still_old_token_01", true)
        .await;
    sqlx::query("UPDATE accounts SET invalid_reason = ? WHERE id = ?")
        .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("block");
    let row = app.enqueue(1, true).await;
    let blocked = (1, Some(session_verdict::ACCOUNT_BLOCKED_REASON.to_string()));

    for (index, answer) in [
        Session::CheckDown,
        Session::Forbidden,
        Session::Dropped,
        Session::Expired,
    ]
    .into_iter()
    .enumerate()
    {
        let token = format!("still_new_token_{index:02}");
        app.providers.set_session(&token, answer);
        let login = app.reconnect(&token).await;
        assert!(!login.success, "{answer:?}");
        assert!(
            login
                .error
                .as_deref()
                .is_some_and(|e| e.contains("try again")),
            "{answer:?}: {:?}",
            login.error
        );
        assert_eq!(app.mark(account).await, blocked, "{answer:?}");
        let asked = app.providers.requests().len();
        session_verdict::install(&app.db).await;
        app.start_worker();
        settle().await;
        app.worker.stop();
        assert_eq!(app.providers.requests().len(), asked, "nada automático");
    }
    assert!(app
        .providers
        .requests()
        .iter()
        .all(|(_, token)| token != "still_spare_token_01"));
    assert_eq!(app.row(row).await.status, "queued");

    let login = app.reconnect("still_healthy_token_01").await;
    assert!(login.success, "{:?}", login.error);
    assert_eq!(app.mark(account).await, (0, None));
}

// ── Una negativa del portero que no es de sesión no la condena ───────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tidal_probe_the_gate_refuses_for_other_reasons_is_unreachable() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("tidal", EMAIL, "unreadable_tidal_token_01", false)
        .await;
    sqlx::query("ALTER TABLE accounts RENAME TO accounts_gone")
        .execute(&app.db)
        .await
        .expect("unreadable");
    let credentials = serde_json::json!({"access_token": "unreadable_tidal_token_01"});

    assert_eq!(
        session_verdict::probe_tidal_for_test(&credentials).await,
        session_verdict::Verdict::Unreachable
    );
}

// ── Una pausa no es «no disponible» ──────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tidal_lookup_the_gate_refuses_says_why_instead_of_finding_nothing() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_secs(30));
    app.add_account("tidal", EMAIL, "paused_tidal_token_01", false)
        .await;
    let downloader = syncify_tidal_downloader::TidalDownloader::new();
    downloader.set_user_token(Some("paused_tidal_token_01".to_string()));
    session_verdict::pause("tidal");

    for error in [
        downloader
            .get_track_with_country(TIDAL_ID + 1, "US")
            .await
            .map(|_| ())
            .expect_err("track"),
        downloader
            .get_album_with_country(1, "US")
            .await
            .map(|_| ())
            .expect_err("album"),
        downloader
            .search_candidates("Session Song")
            .await
            .map(|_| ())
            .expect_err("search"),
    ] {
        assert_eq!(
            session_verdict::paused_service(&error.to_string()),
            Some("tidal"),
            "{error}"
        );
    }
    reset_pauses();
}

// ── Guardar el estado de la cuenta ───────────────────────────────────────────

async fn fail_updates(app: &App, name: &str, condition: &str) {
    sqlx::raw_sql(&format!(
        "CREATE TRIGGER {name} BEFORE UPDATE ON accounts WHEN {condition} \
         BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;"
    ))
    .execute(&app.db)
    .await
    .expect("trigger");
}

async fn try_reconnect(app: &App, token: &str) -> Result<bool, String> {
    save_auth_result_with(
        "qobuz",
        serde_json::json!({"user_auth_token": token, "username": EMAIL}),
        &app.db,
        &ProductionSubscriptionReader,
    )
    .await
    .map(|result| result.success)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_state_write_neither_blesses_the_account_nor_keeps_the_hold() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(200));
    let account = app
        .add_account("qobuz", EMAIL, "write_old_token_01", true)
        .await;

    // No se puede guardar «pendiente»: no se guarda nada.
    fail_updates(&app, "no_pending", "NEW.invalid_reason = 'check_pending'").await;
    assert!(try_reconnect(&app, "write_new_token_01").await.is_err());
    assert_eq!(app.mark(account).await.0, 1);
    assert_eq!(app.providers.count("/qobuz/track/get"), 0);
    assert!(session_verdict::held_services().is_empty(), "sin retención");
    sqlx::raw_sql("DROP TRIGGER no_pending")
        .execute(&app.db)
        .await
        .expect("drop");

    // La comprobación sale bien pero no se puede anotar: queda pendiente, y
    // tras reiniciar se vuelve a comprobar antes de darla por sana.
    fail_updates(&app, "no_release", "NEW.invalid_reason IS NULL AND OLD.invalid_reason = 'check_pending' AND NEW.credentials_invalid = 0").await;
    assert!(try_reconnect(&app, "write_new_token_02").await.is_err());
    assert_eq!(
        app.mark(account).await,
        (1, Some(session_verdict::ACCOUNT_PENDING_REASON.to_string()))
    );
    sqlx::raw_sql("DROP TRIGGER no_release")
        .execute(&app.db)
        .await
        .expect("drop");
    let asked = app.providers.requests().len();
    session_verdict::install(&app.db).await;
    for _ in 0..100 {
        if app.mark(account).await == (0, None) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(app.mark(account).await, (0, None));
    assert!(app.providers.requests().len() > asked, "se comprobó");

    // La reconexión buena funciona.
    assert_eq!(try_reconnect(&app, "write_new_token_03").await, Ok(true));
}

// ── Las frases que el código reconoce ────────────────────────────────────────

#[test]
fn the_three_sentences_the_code_recognises_are_fixed() {
    assert_eq!(
        session_verdict::expired_error("qobuz"),
        "Qobuz session expired. Reconnect the account in Accounts."
    );
    assert_eq!(
        session_verdict::blocked_error("qobuz"),
        "Qobuz blocked this account. Contact Qobuz support; reconnecting will not fix it."
    );
    assert_eq!(
        session_verdict::paused_error("tidal"),
        "Tidal is not accepting requests. Syncify retries on its own."
    );
}

// ── Menores de la revisión ───────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_block_verdict_never_marks_another_service_and_reports_the_change() {
    use syncify_tauri_lib::commands::accounts::mark_account_credentials_invalid;
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let qobuz = app
        .add_account("qobuz", EMAIL, "verdict_qobuz_token_01", false)
        .await;
    let tidal = app
        .add_account("tidal", EMAIL, "verdict_tidal_token_01", false)
        .await;
    let mark = |service: &'static str, account| {
        mark_account_credentials_invalid(&app.db, service, "USER_BLOCKED", Some(account))
    };

    assert_eq!(mark("qobuz", tidal).await, Ok(0));
    assert_eq!(app.mark(tidal).await, (0, None));
    assert_eq!(mark("qobuz", qobuz).await, Ok(1));
    assert_eq!(mark("qobuz", qobuz).await, Ok(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_waiting_on_another_service_does_not_claim_its_own_sign_in_expired() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "other_qobuz_token_01", false)
        .await;
    app.add_account("tidal", EMAIL, "other_tidal_token_01", true)
        .await;
    let row = app.enqueue(1, true).await;
    sqlx::query("UPDATE download_queue SET failure_class = 'waiting_reconnect:tidal' WHERE id = ?")
        .bind(row)
        .execute(&app.db)
        .await
        .expect("marker");

    let listed = app.listed().await;
    let item = listed.iter().find(|item| item.id == row).expect("row");
    assert_eq!(item.blocked_reason, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_is_not_left_downloading_when_the_wait_cannot_be_written() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "unwritten_token_01", true)
        .await;
    let row = app.enqueue(1, true).await;
    sqlx::raw_sql(
        "CREATE TRIGGER no_wait BEFORE UPDATE ON download_queue \
         WHEN NEW.failure_class LIKE 'waiting%' \
         BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;",
    )
    .execute(&app.db)
    .await
    .expect("trigger");
    app.start_worker();
    for _ in 0..200 {
        let current = app.row(row).await;
        if current.status == "queued" && current.error_message.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.worker.stop();
    settle().await;
    assert_eq!(app.row(row).await.status, "queued");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_met_while_recovering_an_edition_waits_instead_of_failing() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "recovery_token_01", false)
        .await;
    app.providers
        .set_session("recovery_token_01", Session::BlockedSearch);
    // La fuente guardada para la pista 1 resuelve a otra canción.
    let row = app.enqueue(1, false).await;
    for table in ["track_sources", "download_queue"] {
        sqlx::query(&format!("UPDATE {table} SET service_track_id = ?"))
            .bind((QOBUZ_ID + OTHER_RECORDING).to_string())
            .execute(&app.db)
            .await
            .expect("wrong edition");
    }
    app.start_worker();
    let waiting = app.waiting(row).await;
    app.worker.stop();
    assert_eq!(waiting.retry_count, 0);
}

// ── Cuarta revisión: límites, rechazo tipado, memoria y migración ────────────

use syncify_core_domain::account_http::{self, Provider, SendError};
use syncify_tauri_lib::commands::account_refresh::{
    CredentialRefreshTransport, ProductionRefreshTransport, RefreshError,
};

/// Pide la ficha de la pista 1 con `token` por el punto único de salida.
async fn ask(app: &App, token: &str) -> Result<u16, SendError> {
    let request = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!(
            "{}/qobuz/track/get?track_id={}",
            app.providers.base,
            QOBUZ_ID + 1
        ));
    account_http::send(Provider::Qobuz, token, request)
        .await
        .map(|response| response.status().as_u16())
}

fn refused(outcome: Result<u16, SendError>) -> String {
    match outcome {
        Err(SendError::Refused(reason)) => reason,
        other => panic!("se esperaba un rechazo: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_body_cut_short_is_still_judged() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "cut_body_token_01", false)
        .await;
    app.providers
        .set_session("cut_body_token_01", Session::CutBlocked);

    let reason = refused(ask(&app, "cut_body_token_01").await);

    assert!(
        session_verdict::blocked_service(&reason).is_some(),
        "{reason}"
    );
    assert_eq!(
        app.mark(account).await.1.as_deref(),
        Some("account_blocked")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_far_down_the_error_body_is_still_read() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "long_body_token_01", false)
        .await;
    app.providers
        .set_session("long_body_token_01", Session::LongBlocked);

    let reason = refused(ask(&app, "long_body_token_01").await);

    assert!(
        session_verdict::blocked_service(&reason).is_some(),
        "{reason}"
    );
    assert_eq!(
        app.mark(account).await.1.as_deref(),
        Some("account_blocked")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_tidal_does_not_keep_the_service_held_after_a_login() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.providers.catalog.lock().expect("catalog").tidal_hangs = true;
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(1));

    let saved = tokio::time::timeout(
        Duration::from_secs(12),
        save_auth_result_with(
            "tidal",
            serde_json::json!({
                "access_token": "hanging_tidal_token_01", "user_id": "77",
                "refresh_token": "hanging_tidal_refresh_01", "email": EMAIL,
                "expires_at": 4_102_444_800.0f64,
            }),
            &app.db,
            &ProductionSubscriptionReader,
        ),
    )
    .await;
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(30));

    assert!(saved.is_ok(), "el guardado no termina");
    assert!(session_verdict::held_services().is_empty());
}

/// Un refresco que no contesta.
struct SilentRefresh;

impl CredentialRefreshTransport for SilentRefresh {
    fn refresh<'a>(
        &'a self,
        _db: &'a SqlitePool,
        _service: &'a str,
        _account_id: i64,
        _creds: &'a serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, RefreshError>> + Send + 'a>> {
        Box::pin(std::future::pending())
    }
}

async fn pending_account(app: &App, service: &str, credentials: serde_json::Value) -> i64 {
    let account = app
        .add_account(service, EMAIL, "pending_holder_01", true)
        .await;
    sqlx::query("UPDATE accounts SET credentials_json = ?, invalid_reason = ? WHERE id = ?")
        .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt"))
        .bind(session_verdict::ACCOUNT_PENDING_REASON)
        .bind(account)
        .execute(&app.db)
        .await
        .expect("pending");
    account
}

fn expired_tidal_credentials() -> serde_json::Value {
    serde_json::json!({
        "access_token": "silent_access_token_01", "refresh_token": "silent_refresh_token_01",
        "expires_at": 1.0, "client_id": "synthetic-client", "client_secret": "synthetic",
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_check_does_not_wait_forever_for_the_refresh() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = pending_account(&app, "tidal", expired_tidal_credentials()).await;
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(1));

    let checked = tokio::time::timeout(
        Duration::from_secs(10),
        session_verdict::check_pending_for_test(&app.db, "tidal", account, &SilentRefresh),
    )
    .await;
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(30));

    assert_eq!(checked, Ok(false));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_production_refresh_transport_has_its_own_deadline() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    // Un proxy que acepta y calla: la renovación no recibe nada.
    let silent = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let proxy = format!("http://{}", silent.local_addr().expect("address"));
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            open.push(socket);
        }
    });
    let transport = ProductionRefreshTransport {
        http: reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(proxy).expect("proxy"))
            .build()
            .expect("client"),
    };
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(1));

    let credentials = expired_tidal_credentials();
    let refreshed = tokio::time::timeout(
        Duration::from_secs(10),
        transport.refresh(&app.db, "tidal", 1, &credentials),
    )
    .await;
    session_verdict::set_verify_timeout_for_test(Duration::from_secs(30));

    assert!(
        matches!(refreshed, Ok(Err(RefreshError::Transient(_)))),
        "{refreshed:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_account_is_not_an_authentication_failure_for_tidal() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    sqlx::query("ALTER TABLE accounts RENAME TO accounts_away")
        .execute(&app.db)
        .await
        .expect("unreadable");

    let expansion = syncify_tauri_lib::services::TidalClient::new("unread_tidal_token_01".into())
        .get_album_tracks_expanded(1, 0, 10)
        .await
        .expect("expansion");

    assert_eq!(
        format!("{:?}", expansion.status),
        "TemporarilyFailed",
        "{expansion:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_on_a_recovery_candidate_waits_instead_of_failing() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "candidate_token_01", false)
        .await;
    app.providers
        .set_session("candidate_token_01", Session::BlockedCandidate);
    let row = app.enqueue(1, false).await;
    for table in ["track_sources", "download_queue"] {
        sqlx::query(&format!("UPDATE {table} SET service_track_id = ?"))
            .bind((QOBUZ_ID + OTHER_RECORDING).to_string())
            .execute(&app.db)
            .await
            .expect("wrong edition");
    }
    sqlx::query("UPDATE tracks SET isrc = NULL")
        .execute(&app.db)
        .await
        .expect("no isrc");
    app.start_worker();
    let waiting = app.waiting(row).await;
    app.worker.stop();
    assert_eq!(waiting.retry_count, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_local_key_is_not_remembered_as_an_expired_session() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "damaged_key_token_01", true)
        .await;
    session_verdict::install(&app.db).await;

    sqlx::query("UPDATE accounts SET credentials_invalid = 0 WHERE id = ?")
        .bind(account)
        .execute(&app.db)
        .await
        .expect("key works again");

    assert_eq!(ask(&app, "damaged_key_token_01").await.ok(), Some(200));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_that_cannot_be_saved_still_stops_every_account() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_millis(100));
    let account = app
        .add_account("qobuz", EMAIL, "unsaved_block_token_01", false)
        .await;
    app.add_account(
        "qobuz",
        "spare@example.invalid",
        "unsaved_spare_token_01",
        false,
    )
    .await;
    app.providers
        .set_session("unsaved_block_token_01", Session::Blocked);
    sqlx::query(
        "CREATE TRIGGER refuse_block BEFORE UPDATE OF invalid_reason ON accounts \
         BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .execute(&app.db)
    .await
    .expect("trigger");

    refused(ask(&app, "unsaved_block_token_01").await);
    let spare = refused(ask(&app, "unsaved_spare_token_01").await);
    assert!(
        session_verdict::blocked_service(&spare).is_some(),
        "{spare}"
    );
    assert_eq!(session_verdict::stopped_services(&app.db).await, ["qobuz"]);
    assert_eq!(app.mark(account).await.1, None);

    sqlx::query("DROP TRIGGER refuse_block")
        .execute(&app.db)
        .await
        .expect("disk back");
    for _ in 0..100 {
        if app.mark(account).await.1.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        app.mark(account).await.1.as_deref(),
        Some("account_blocked")
    );
    session_verdict::set_backoff_base_for_test(Duration::from_secs(30));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passed_check_forgets_the_refusal_even_if_the_accounts_cannot_be_reread() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    session_verdict::set_backoff_base_for_test(Duration::from_secs(600));
    let token = "forgotten_refusal_token_01";
    let account = pending_account(
        &app,
        "qobuz",
        serde_json::json!({"user_auth_token": token, "username": EMAIL}),
    )
    .await;
    session_verdict::install(&app.db).await;
    refused(ask(&app, token).await);
    // Al limpiar la marca, la fila deja de poder leerse.
    sqlx::query(
        "CREATE TRIGGER unreadable AFTER UPDATE OF invalid_reason ON accounts \
         BEGIN UPDATE accounts SET credentials_invalid = 'unreadable' WHERE id = NEW.id; END",
    )
    .execute(&app.db)
    .await
    .expect("trigger");

    session_verdict::check_pending_for_test(&app.db, "qobuz", account, &SilentRefresh).await;
    sqlx::raw_sql("DROP TRIGGER unreadable; UPDATE accounts SET credentials_invalid = 0;")
        .execute(&app.db)
        .await
        .expect("readable again");
    session_verdict::set_backoff_base_for_test(Duration::from_secs(30));

    assert_eq!(ask(&app, token).await.ok(), Some(200));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_rejection_does_not_mark_the_credential_saved_meanwhile() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    let account = app
        .add_account("qobuz", EMAIL, "late_old_token_01", false)
        .await;
    app.providers
        .set_session("late_old_token_01", Session::SlowExpired);
    let db = app.db.clone();
    let verifying = tokio::spawn(async move {
        session_verdict::verify(
            &db,
            "qobuz",
            Some(account),
            &ProductionRefreshTransport::default(),
        )
        .await
    });
    for _ in 0..200 {
        if app.providers.count("/qobuz/user/get") > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let renewed = serde_json::json!({"user_auth_token": "late_new_token_01", "username": EMAIL});
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(crypto::encrypt(&renewed.to_string()).expect("encrypt"))
        .bind(account)
        .execute(&app.db)
        .await
        .expect("reconnected");

    assert_eq!(
        verifying.await.expect("verify"),
        session_verdict::Verdict::Valid
    );
    assert_eq!(app.mark(account).await, (0, None));
    assert_eq!(ask(&app, "late_new_token_01").await.ok(), Some(200));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_recovering_mid_resolution_gets_its_row_asked_again() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "recovering_qobuz_token_01", false)
        .await;
    app.add_account("tidal", EMAIL, "recovering_tidal_token_01", false)
        .await;
    app.providers.catalog.lock().expect("catalog").search_delay = Some(Duration::from_secs(1));
    session_verdict::set_backoff_base_for_test(Duration::from_millis(600));
    session_verdict::pause("tidal");
    let row: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, service_id, service_name, status, allow_fallback, \
         position, requested_quality, quality_preference) \
         SELECT 1, id, name, 'queued', 1, 1, 'lossless', 'lossless' \
         FROM services WHERE name = 'qobuz' RETURNING id",
    )
    .fetch_one(&app.db)
    .await
    .expect("row without source");
    app.start_worker();
    // Una resolución hace dos búsquedas. La primera corrió sin Tidal, que se
    // recuperó mientras tanto: la fila tiene que resolverse otra vez.
    let searches = || app.providers.count("/qobuz/track/search");
    for _ in 0..200 {
        if searches() > 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.worker.stop();
    session_verdict::set_backoff_base_for_test(Duration::from_secs(30));
    assert!(searches() > 2, "{:?}", app.row(row).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_fallback_a_row_does_not_wait_for_a_service_its_job_cannot_use() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    reset_pauses();
    app.add_account("qobuz", EMAIL, "unusable_qobuz_token_01", true)
        .await;
    app.add_account("tidal", EMAIL, "usable_tidal_token_01", false)
        .await;
    let row = app.enqueue(1, false).await;
    sqlx::raw_sql(
        "INSERT INTO download_jobs (id, kind, destination_service) VALUES (41, 'single', 'tidal'); \
         UPDATE download_queue SET job_id = 41;",
    )
    .execute(&app.db)
    .await
    .expect("job");
    app.start_worker();
    let settled = app
        .until(row, |row| {
            row.failure_class.is_some() || row.error_message.is_some()
        })
        .await;
    app.worker.stop();
    assert!(
        !settled
            .failure_class
            .as_deref()
            .is_some_and(|class| class.contains("qobuz")),
        "{settled:?}"
    );
}

// Migración de playlists.

use syncify_tauri_lib::commands::migration::{
    execute_migration_job, retry_migration_core, MigrationJobRequest,
};

/// Dos pistas en una playlist de origen «Cut» y un Qobuz que recuerda la suya.
async fn playlist_fixture(token: &str) -> (App, i64) {
    let app = App::new().await;
    reset_pauses();
    let account = app.add_account("qobuz", EMAIL, token, false).await;
    app.add_source("qobuz", 1).await;
    app.add_source("qobuz", 2).await;
    app.providers.catalog.lock().expect("catalog").playlist = Some(PlaylistState::default());
    sqlx::raw_sql(
        "INSERT INTO accounts (id, service_id, email, credentials_json, is_active, state) \
             SELECT 900, id, 's@example.invalid', 'x', 1, 'enabled' FROM services \
             WHERE name = 'spotify'; \
         INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
             SELECT t.id, s.id, 'sp-' || t.id, 'OGG', 1 FROM tracks t, services s \
             WHERE s.name = 'spotify' AND t.id IN (1, 2); \
         INSERT INTO playlists (id, account_id, name, external_id, source_service) \
             VALUES (10, 900, 'Cut', 'sp-list', 'spotify'); \
         INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (10, 1, 0), (10, 2, 1);",
    )
    .execute(&app.db)
    .await
    .expect("source playlist");
    (app, account)
}

async fn run_playlist_job<R: tauri::Runtime>(
    app: &App,
    handle: &tauri::AppHandle<R>,
    account: i64,
) -> String {
    let outcome = execute_migration_job(
        handle,
        &app.db,
        MigrationJobRequest {
            source_service: "spotify".to_string(),
            destination_service: "qobuz".to_string(),
            playlist_ids: None,
            options: syncify_tauri_lib::models::MigrationOptions {
                create_playlists: true,
                skip_unmatched: true,
                merge_existing: false,
                download_matched: false,
                match_threshold: 0.85,
            },
            source_account_id: None,
            destination_account_id: Some(account),
            collections: None,
            incremental_add_only: false,
        },
    )
    .await;
    sqlx::query_scalar("SELECT id FROM migration_jobs")
        .fetch_one(&app.db)
        .await
        .unwrap_or_else(|error| panic!("{error} {outcome:?}"))
}

/// Deja un job terminado como lo dejaría un corte tras crear la playlist con
/// solo su primera pista.
async fn cut_after_one_track(app: &App, job: &str) {
    sqlx::query(
        "UPDATE migration_items SET status = 'pending', match_confidence = 1 \
         WHERE job_id = ? AND kind = 'playlist'",
    )
    .bind(job)
    .execute(&app.db)
    .await
    .expect("pending playlist");
    sqlx::query("UPDATE migration_jobs SET status = 'failed' WHERE id = ?")
        .bind(job)
        .execute(&app.db)
        .await
        .expect("stopped job");
    let mut catalog = app.providers.catalog.lock().expect("catalog");
    catalog.playlist.as_mut().expect("playlist").tracks = vec![QOBUZ_ID + 1];
}

fn destination_tracks(app: &App) -> Vec<i64> {
    let catalog = app.providers.catalog.lock().expect("catalog");
    let mut tracks = catalog.playlist.as_ref().expect("playlist").tracks.clone();
    tracks.sort_unstable();
    tracks
}

async fn playlist_statuses(app: &App, job: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT status FROM migration_items WHERE job_id = ? AND kind = 'playlist'")
        .bind(job)
        .fetch_all(&app.db)
        .await
        .expect("playlist items")
}

async fn job_status(app: &App, job: &str) -> String {
    sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = ?")
        .bind(job)
        .fetch_one(&app.db)
        .await
        .expect("job")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_rejected_before_any_track_still_creates_its_playlists_on_retry() {
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("nothing_done_token_01").await;
    app.providers
        .catalog
        .lock()
        .expect("catalog")
        .healthy_budget = Some(0);
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;

    app.providers
        .catalog
        .lock()
        .expect("catalog")
        .healthy_budget = None;
    app.mark_valid(account).await;
    retry_migration_core(tauri_app.handle(), &app.db, job.clone())
        .await
        .expect("retry");

    assert_eq!(job_status(&app, &job).await, "completed");
    assert_eq!(destination_tracks(&app), [QOBUZ_ID + 1, QOBUZ_ID + 2]);
}

/// Una pausa puede dejar pistas sin hacer y acabar antes de las playlists. El
/// disparador deja la segunda pista como la dejaría ese corte, con la cuenta ya
/// en servicio.
#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_is_not_done_while_its_tracks_are_pending() {
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("cut_tracks_token_01").await;
    sqlx::query(
        "CREATE TRIGGER cut AFTER UPDATE OF status ON migration_items \
         WHEN NEW.status = 'transferred' AND NEW.kind = 'track' \
              AND NEW.id = (SELECT MAX(id) FROM migration_items WHERE kind = 'track') \
         BEGIN UPDATE migration_items SET status = 'pending' WHERE id = NEW.id; END",
    )
    .execute(&app.db)
    .await
    .expect("cut");
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;

    assert_eq!(playlist_statuses(&app, &job).await, ["pending"]);
    assert_ne!(job_status(&app, &job).await, "completed");
    assert!(destination_tracks(&app).is_empty());

    sqlx::query("DROP TRIGGER cut")
        .execute(&app.db)
        .await
        .expect("uncut");
    retry_migration_core(tauri_app.handle(), &app.db, job.clone())
        .await
        .expect("retry");

    assert_eq!(job_status(&app, &job).await, "completed");
    assert_eq!(playlist_statuses(&app, &job).await, ["transferred"]);
    assert_eq!(destination_tracks(&app), [QOBUZ_ID + 1, QOBUZ_ID + 2]);
}

/// La regla de fusión no distingue mayúsculas, tampoco con tilde: al reanudar no
/// se crea otra playlist junto a la que la cuenta ya tenía.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_merges_into_the_accented_playlist_the_account_already_has() {
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("accented_name_token_01").await;
    sqlx::query("UPDATE playlists SET name = 'Corazón' WHERE id = 10")
        .execute(&app.db)
        .await
        .expect("source name");
    {
        let mut catalog = app.providers.catalog.lock().expect("catalog");
        catalog.healthy_budget = Some(0);
        let playlist = catalog.playlist.as_mut().expect("playlist");
        playlist.created = true;
        playlist.name = "CORAZÓN".to_string();
    }
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;
    sqlx::query(
        "UPDATE migration_jobs SET options = json_set(options, '$.merge_existing', json('true')) \
         WHERE id = ?",
    )
    .bind(&job)
    .execute(&app.db)
    .await
    .expect("merge option");

    app.providers
        .catalog
        .lock()
        .expect("catalog")
        .healthy_budget = None;
    app.mark_valid(account).await;
    retry_migration_core(tauri_app.handle(), &app.db, job.clone())
        .await
        .expect("retry");

    assert_eq!(job_status(&app, &job).await, "completed");
    assert_eq!(destination_tracks(&app), [QOBUZ_ID + 1, QOBUZ_ID + 2]);
    let catalog = app.providers.catalog.lock().expect("catalog");
    assert_eq!(catalog.playlist.as_ref().expect("playlist").creations, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_playlist_survives_a_retry_that_cannot_read_the_destination() {
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("directory_down_token_01").await;
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;
    cut_after_one_track(&app, &job).await;
    sqlx::query(
        "UPDATE migration_jobs SET options = json_set(options, '$.merge_existing', json('true'))",
    )
    .execute(&app.db)
    .await
    .expect("merge");
    app.providers
        .catalog
        .lock()
        .expect("catalog")
        .directory_down = true;

    let retried = retry_migration_core(tauri_app.handle(), &app.db, job.clone()).await;

    assert!(retried.is_err(), "{retried:?}");
    assert_eq!(playlist_statuses(&app, &job).await, ["pending"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_adds_what_the_destination_really_lacks_and_reports_the_end() {
    use tauri::Listener;
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("real_contents_token_01").await;
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;
    cut_after_one_track(&app, &job).await;
    // La persona reordena la playlist de origen antes de reintentar.
    sqlx::query("UPDATE playlist_tracks SET position = 5 WHERE track_id = 1")
        .execute(&app.db)
        .await
        .expect("reorder");
    let statuses: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = statuses.clone();
    tauri_app.listen("migration-progress", move |event| {
        let payload: serde_json::Value = serde_json::from_str(event.payload()).expect("payload");
        seen.lock()
            .expect("statuses")
            .push(payload["status"].as_str().unwrap_or_default().to_string());
    });

    retry_migration_core(tauri_app.handle(), &app.db, job.clone())
        .await
        .expect("retry");

    assert_eq!(destination_tracks(&app), [QOBUZ_ID + 1, QOBUZ_ID + 2]);
    assert_eq!(playlist_statuses(&app, &job).await, ["transferred"]);
    assert_eq!(
        statuses
            .lock()
            .expect("statuses")
            .last()
            .map(String::as_str),
        Some("completed")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_retry_finishes_both_the_tracks_and_the_pending_playlist() {
    let _process_state = PROCESS_STATE.lock().await;
    let (app, account) = playlist_fixture("one_retry_token_01").await;
    let tauri_app = tauri::test::mock_app();
    let job = run_playlist_job(&app, tauri_app.handle(), account).await;
    cut_after_one_track(&app, &job).await;
    sqlx::query(
        "UPDATE migration_items SET status = 'pending' WHERE job_id = ? AND kind = 'track' \
         AND source_track_id = 'sp-2'",
    )
    .bind(&job)
    .execute(&app.db)
    .await
    .expect("pending track");

    retry_migration_core(tauri_app.handle(), &app.db, job.clone())
        .await
        .expect("one retry is enough");

    assert_eq!(job_status(&app, &job).await, "completed");
    assert_eq!(playlist_statuses(&app, &job).await, ["transferred"]);
}
