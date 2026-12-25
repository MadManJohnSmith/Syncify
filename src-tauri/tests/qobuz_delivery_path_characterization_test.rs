//! Caracterización del camino de entrega de `download/qobuz.rs` con
//! proveedores simulados en loopback y BD `:memory:` migrada. No toca red real,
//! cuentas ni datos personales.
//!
//! Fija decisiones observables que hoy no cubre ningún test:
//!
//! 1. **Selección de URL oficial**: cascada de `format_id`, 401/403 como
//!    `RequiresAuth` sin fallback, y un stream lossy servido para un FLAC pedido
//!    como evidencia por cuenta (`QobuzPreviewPayload`) que sigue a la siguiente
//!    calidad.
//! 2. **Transferencia a staging**: un 403 se reintenta sin culpar a la cuenta, 429 respeta `Retry-After`
//!    y reintenta, y la cancelación no abre conexión.
//! 3. **Resolución de token**: sin pool, orden de la cuenta activa (id DESC,
//!    solo Qobuz) y un id explícito que no es Qobuz.
//! 4. **Entrega MP3 (format_id=5)**: promueve el fichero `.mp3` sin etiquetado
//!    FLAC, devuelve los metadatos del catálogo y, si `/track/get` no publica
//!    `isrc`, hereda el de `DownloadRequest` (#664 punto 4).
//!
//! La ruta feliz FLAC ya está anclada en `qobuz_delivery_happy_path_test.rs` y
//! la resolución de token por estados en
//! `worker_qobuz_service_characterization_test.rs`: aquí no se repiten.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::progress::DownloadRequest;
use syncify_tauri_lib::download::qobuz::{QobuzAuthStatus, QobuzDownloader};
use syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV;
use syncify_tauri_lib::worker::classify_session_auth_failure;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

// ============================================================
// Serialización del entorno y del servidor simulado
// ============================================================

/// `SYNCIFY_QOBUZ_API_BASE` es global al proceso: los tests que la fijan se
/// serializan con este candado y restauran el valor previo al salir, incluso si
/// fallan.
fn env_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Guard único del entorno: `Drop` corre antes de soltar el mutex, así que
/// ningún otro test del proceso puede observar la variable restaurada a medias.
struct ApiBaseGuard {
    previous: Option<std::ffi::OsString>,
    // Campo declarado después de `previous`, pero `Drop` se ejecuta antes de
    // que se suelten los campos: la restauración ocurre con el lock tomado.
    _permit: tokio::sync::MutexGuard<'static, ()>,
}

impl Drop for ApiBaseGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(previous) => std::env::set_var(QOBUZ_API_BASE_ENV, previous),
            None => std::env::remove_var(QOBUZ_API_BASE_ENV),
        }
    }
}

async fn lock_api_base(base: &str) -> ApiBaseGuard {
    let permit = env_lock().lock().await;
    let previous = std::env::var_os(QOBUZ_API_BASE_ENV);
    std::env::set_var(QOBUZ_API_BASE_ENV, base);
    ApiBaseGuard {
        previous,
        _permit: permit,
    }
}

// ============================================================
// Servidor HTTP simulado en loopback
// ============================================================

type Responder = Arc<dyn Fn(&str) -> (u16, &'static str, Vec<u8>) + Send + Sync>;

#[derive(Clone)]
struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl MockServer {
    fn targets(&self) -> Vec<String> {
        self.requests.lock().expect("mock requests").clone()
    }
}

const MAX_HEADER_BYTES: usize = 32 * 1024;

/// Lee la cabecera HTTP completa antes de parsear el target: una única lectura
/// TCP puede devolver `GET /tra` y el mock enrutaría un path truncado.
async fn read_request_target(socket: &mut TcpStream) -> Option<String> {
    let mut buffer = Vec::with_capacity(1024);
    loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let raw = String::from_utf8_lossy(&buffer[..end]);
            return raw
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .map(str::to_string);
        }
        if buffer.len() >= MAX_HEADER_BYTES {
            return None;
        }
        let mut chunk = [0u8; 4096];
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    }
}

async fn serve_one(mut socket: TcpStream, responder: Responder, requests: Arc<Mutex<Vec<String>>>) {
    let Some(target) = read_request_target(&mut socket).await else {
        // Cabecera incompleta o fuera de límite: no se enruta ni se registra
        // como petición; el test debe fallar por el 400, no por un target parcial.
        let _ = socket
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return;
    };

    requests.lock().expect("mock requests").push(target.clone());

    let (status, content_type, body) = responder(&target);
    let reason = match status {
        200..=299 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500..=599 => "Server Error",
        _ => "Error",
    };
    let retry_after = if status == 429 {
        "Retry-After: 1\r\n"
    } else {
        ""
    };
    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len(),
        retry_after
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.write_all(&body).await;
    let _ = socket.flush().await;
}

async fn spawn_server(responder: Responder) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let requests_for_accept = requests.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve_one(
                socket,
                responder.clone(),
                requests_for_accept.clone(),
            ));
        }
    });

    MockServer {
        base: format!("http://{address}"),
        requests,
    }
}

fn query_params(target: &str) -> HashMap<String, String> {
    let (_, query) = target.split_once('?').unwrap_or((target, ""));
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn requested_format_ids(targets: &[String]) -> Vec<String> {
    targets
        .iter()
        .filter(|target| target.starts_with("/track/getFileUrl"))
        .filter_map(|target| query_params(target).get("format_id").cloned())
        .collect()
}

fn json_body(value: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&value).expect("json body")
}

// ============================================================
// 1. Selección de URL oficial
// ============================================================

#[tokio::test]
async fn official_stream_401_and_403_are_requires_auth_without_proxy_fallback() {
    for status in [401u16, 403u16] {
        let server =
            spawn_server(Arc::new(move |_| (status, "application/json", Vec::new()))).await;
        let _env = lock_api_base(&server.base).await;

        let downloader = QobuzDownloader::new();
        let token = "qobuz_token_0123456789";

        let direct = downloader
            .get_official_download_url(1, "LOSSLESS", token, false)
            .await
            .expect_err("un 401/403 no resuelve URL");
        assert!(
            direct.to_string().contains("RequiresAuth")
                && direct.to_string().contains(&status.to_string()),
            "HTTP {status}: {direct}"
        );

        // `get_download_url` corta en seco el fallo de credenciales: no prueba
        // el proxy de respaldo (que sí se intentaría para un 5xx).
        let via_dispatch = downloader
            .get_download_url(1, "LOSSLESS", Some(token), false)
            .await
            .expect_err("no debe caer al proxy tras 401/403");
        assert!(via_dispatch.to_string().contains("RequiresAuth"));

        // Un único intento oficial: el servidor no ve más peticiones.
        assert_eq!(
            server.targets().len(),
            2,
            "una petición por cada llamada, sin reintentos"
        );
    }
}

#[tokio::test]
async fn official_stream_lossy_for_requested_flac_advances_the_cascade_then_reports_preview() {
    // Todas las calidades del plan responden con un MP3: el error final
    // conserva el marcador por cuenta y la cascada recorrió TODO el plan.
    let server = spawn_server(Arc::new(|_| {
        (
            200,
            "application/json",
            json_body(serde_json::json!({
                "url": "http://127.0.0.1/9/preview.mp3",
                "mime_type": "audio/mpeg"
            })),
        )
    }))
    .await;
    let _env = lock_api_base(&server.base).await;

    let downloader = QobuzDownloader::new();
    let error = downloader
        .get_official_download_url(1, "HI_RES_LOSSLESS", "qobuz_token_0123456789", false)
        .await
        .expect_err("un lossy para FLAC no es un stream completo");
    assert!(
        error.to_string().starts_with("QobuzPreviewPayload:"),
        "el marcador por cuenta sobrevive al agotar la cascada: {error}"
    );
    assert_eq!(requested_format_ids(&server.targets()), ["27", "7", "6"]);
}

#[tokio::test]
async fn official_stream_accepts_the_first_lossless_format_after_a_lossy_sibling() {
    // La cuenta entrega lossy para 27 pero un FLAC válido para 7: se queda con 7.
    let server = spawn_server(Arc::new(|target| {
        let format_id = query_params(target)
            .get("format_id")
            .cloned()
            .unwrap_or_default();
        if format_id == "27" {
            (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "url": "http://127.0.0.1:9/preview.mp3",
                    "mime_type": "audio/mpeg"
                })),
            )
        } else {
            (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "url": "http://127.0.0.1:9/full.flac",
                    "mime_type": "audio/flac"
                })),
            )
        }
    }))
    .await;
    let _env = lock_api_base(&server.base).await;

    let downloader = QobuzDownloader::new();
    let resolved = downloader
        .get_official_download_url(1, "HI_RES_LOSSLESS", "qobuz_token_0123456789", false)
        .await
        .expect("el segundo tier entrega un FLAC completo");
    assert_eq!(resolved.format_id, "7");
    assert_eq!(resolved.url, "http://127.0.0.1:9/full.flac");
    assert_eq!(requested_format_ids(&server.targets()), ["27", "7"]);
}

#[tokio::test]
async fn official_stream_detects_fmt5_in_the_url_even_without_a_lossy_mime() {
    let server = spawn_server(Arc::new(|_| {
        (
            200,
            "application/json",
            json_body(serde_json::json!({
                "url": "http://127.0.0.1:9/stream?fmt=5",
                "mime_type": "audio/flac"
            })),
        )
    }))
    .await;
    let _env = lock_api_base(&server.base).await;

    let error = QobuzDownloader::new()
        .get_official_download_url(1, "LOSSLESS", "qobuz_token_0123456789", false)
        .await
        .expect_err("fmt=5 en la URL delata el MP3");
    assert!(error.to_string().starts_with("QobuzPreviewPayload:"));
}

#[tokio::test]
async fn official_stream_empty_url_and_http_error_fall_through_to_the_generic_error() {
    // 200 sin url utilizable: no hay evidencia de preview ni de auth, solo un
    // fallo genérico con el último error.
    let empty_url = spawn_server(Arc::new(|_| {
        (
            200,
            "application/json",
            json_body(serde_json::json!({ "url": "   " })),
        )
    }))
    .await;
    {
        let _env = lock_api_base(&empty_url.base).await;
        let error = QobuzDownloader::new()
            .get_official_download_url(1, "LOSSLESS", "qobuz_token_0123456789", false)
            .await
            .expect_err("una url vacía no resuelve");
        assert!(
            error
                .to_string()
                .contains("Qobuz official getFileUrl failed for all allowed formats"),
            "{error}"
        );
        assert!(!error.to_string().starts_with("QobuzPreviewPayload:"));
        // #689 (2): el error final dice por qué; antes `last_error` quedaba
        // vacío y el mensaje terminaba en «formats: ».
        assert!(
            error
                .to_string()
                .contains("HTTP 200 without a usable stream url"),
            "{error}"
        );
    }

    // 500 conserva el status y el cuerpo del proveedor en el error genérico.
    let http_error = spawn_server(Arc::new(|_| (500, "application/json", b"boom".to_vec()))).await;
    {
        let _env = lock_api_base(&http_error.base).await;
        let error = QobuzDownloader::new()
            .get_official_download_url(1, "LOSSLESS", "qobuz_token_0123456789", false)
            .await
            .expect_err("500 no resuelve");
        assert!(
            error.to_string().contains("HTTP 500") && error.to_string().contains("- boom"),
            "{error}"
        );
    }
}

#[tokio::test]
async fn dispatch_without_token_or_fallback_requires_auth_before_any_network() {
    // Sin token y sin fallback se corta antes de tocar la red.
    let error = QobuzDownloader::new()
        .get_download_url(1, "LOSSLESS", None, false)
        .await
        .expect_err("sin token ni fallback no hay URL");
    // El mensaje exacto del corte temprano; el fallback del proxy produce otro
    // distinto tras el mismo prefijo "RequiresAuth: ... desconectada.".
    assert_eq!(
        error.to_string(),
        "RequiresAuth: Your Qobuz account is disconnected. Sign in again in Syncify (Settings > Accounts)."
    );
}

/// #689: un token en blanco es una cuenta desconectada, igual que `None`. Con
/// `allow_fallback=false` debe cortarse con el mismo `RequiresAuth` y sin
/// probar el proxy de terceros. Antes caía a `get_proxy_download_url`: en un
/// entorno sin red el error era «Falló el proxy de respaldo», con red era una
/// salida a un host externo.
#[tokio::test]
async fn dispatch_with_blank_token_and_no_fallback_requires_auth_without_the_proxy() {
    for blank in ["", "   "] {
        let error = QobuzDownloader::new()
            .get_download_url(1, "LOSSLESS", Some(blank), false)
            .await
            .expect_err("un token en blanco sin fallback no da URL");
        assert_eq!(
            error.to_string(),
            "RequiresAuth: Your Qobuz account is disconnected. Sign in again in Syncify (Settings > Accounts).",
            "token {blank:?}"
        );
    }
}

// ============================================================
// 2. Transferencia a staging
// ============================================================

/// El enlace del audio no lleva la sesión: un 403 no puede acabar en «reconecta
/// la cuenta».
#[tokio::test]
async fn staging_403_is_retried_and_never_blames_the_account() {
    // `QobuzDownloader::new()` inicializa el cliente HTTP compartido; el lock
    // evita que esa inicialización lea el entorno mientras otro test lo muta.
    let _permit = env_lock().lock().await;
    let server = spawn_server(Arc::new(|_| (403, "text/plain", Vec::new()))).await;
    let dir = TempDir::new().unwrap();
    let staging = dir.path().join("item.part");

    let error = QobuzDownloader::new()
        .download_to_staging(&format!("{}/stream", server.base), &staging, "item-403")
        .await
        .expect_err("el servidor siempre rechaza el enlace")
        .to_string();
    assert!(error.starts_with("NetworkExhausted:"), "{error}");
    assert!(error.contains("HTTP 403"), "{error}");
    assert!(!classify_session_auth_failure(&error), "{error}");
    assert_eq!(server.targets().len(), 3);
    assert!(!staging.exists());
}

/// Si al pedir otro enlace Qobuz rechaza la sesión, ahí sí hay que reconectar.
#[tokio::test]
async fn staging_403_with_a_dead_session_asks_to_reconnect() {
    let server = spawn_server(Arc::new(|_| (403, "text/plain", Vec::new()))).await;
    let _base = lock_api_base(&server.base).await;
    let dir = TempDir::new().unwrap();
    let staging = dir.path().join("item.part");
    let downloader = QobuzDownloader::new();

    let error = downloader
        .download_to_staging_internal(
            &format!("{}/stream", server.base),
            &staging,
            "item-dead-session",
            Some((&downloader, 1, "LOSSLESS", Some("dead-token"), false)),
            None,
        )
        .await
        .expect_err("la sesión también está rechazada")
        .to_string();
    assert!(error.starts_with("RequiresAuth:"), "{error}");
    assert_eq!(server.targets().len(), 2, "el audio y el enlace nuevo");
    assert!(!staging.exists());
}

#[tokio::test]
async fn staging_429_honors_retry_after_and_recovers() {
    // Mismo motivo que el 403: serializar la inicialización del cliente con
    // los tests que mutan `SYNCIFY_QOBUZ_API_BASE`.
    let _permit = env_lock().lock().await;
    let attempts = Arc::new(Mutex::new(0u32));
    let attempts_for_responder = attempts.clone();
    let arrivals = Arc::new(Mutex::new(Vec::<Instant>::new()));
    let arrivals_for_responder = arrivals.clone();
    let server = spawn_server(Arc::new(move |_| {
        arrivals_for_responder.lock().unwrap().push(Instant::now());
        let mut attempts = attempts_for_responder.lock().unwrap();
        *attempts += 1;
        if *attempts == 1 {
            (429, "text/plain", Vec::new())
        } else {
            (200, "audio/flac", b"PAYLOAD".to_vec())
        }
    }))
    .await;
    let dir = TempDir::new().unwrap();
    let staging = dir.path().join("item.part");

    let bytes = QobuzDownloader::new()
        .download_to_staging(&format!("{}/stream", server.base), &staging, "item-429")
        .await
        .expect("tras el 429 llega el 200");
    assert_eq!(bytes, 7);
    assert_eq!(std::fs::read(&staging).unwrap(), b"PAYLOAD");
    assert_eq!(server.targets().len(), 2, "429 + reintento");

    // Se mide entre la llegada del 429 y la del reintento, no alrededor de
    // `new()` ni de la escritura de staging.
    let arrivals = arrivals.lock().unwrap().clone();
    assert_eq!(arrivals.len(), 2, "dos peticiones observadas");
    let elapsed = arrivals[1].duration_since(arrivals[0]);
    // El header manda sobre el backoff: sin él la taxonomía dormiría 30 s y
    // fallaría la cota superior; sin dormir nada, la inferior.
    assert!(
        elapsed >= Duration::from_millis(900),
        "Retry-After: 1 debe esperar ~1 s, no {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "Retry-After: 1 no debe caer al default de 30 s; tardó {elapsed:?}"
    );
}

#[tokio::test]
async fn staging_cancellation_does_not_open_a_connection() {
    let _permit = env_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    let dir = TempDir::new().unwrap();
    let staging = dir.path().join("item.part");
    let token = CancellationToken::new();
    token.cancel();

    let error = QobuzDownloader::new()
        .download_to_staging_internal(
            &format!("http://{address}/stream"),
            &staging,
            "item-cancel",
            None,
            Some(&token),
        )
        .await
        .expect_err("cancelado antes del primer intento");
    assert!(error.to_string().contains("Download cancelled by user"));
    assert!(!staging.exists());

    // Sin tarea de accept: una conexión abierta queda en la cola del listener,
    // aunque ninguna petición llegue a parsearse. Un timeout significa que no
    // se abrió ninguna.
    assert!(
        tokio::time::timeout(Duration::from_millis(200), listener.accept())
            .await
            .is_err(),
        "la cancelación no debe abrir conexión"
    );
}

// ============================================================
// 3. Resolución de token
// ============================================================

async fn migrated_pool() -> SqlitePool {
    syncify_tauri_lib::db::test_migrated_memory_pool().await
}

async fn qobuz_service_id(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("qobuz service seeded by migrations")
}

async fn insert_account(pool: &SqlitePool, service_id: i64, token: &str, active: bool) -> i64 {
    let credentials = serde_json::json!({ "user_auth_token": token }).to_string();
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(service_id)
    .bind(format!("account {token}"))
    .bind(crypto::encrypt(&credentials).expect("encrypt credentials"))
    .bind(if active { 1i64 } else { 0i64 })
    .fetch_one(pool)
    .await
    .expect("account fixture")
}

fn requires_auth(result: Result<String, QobuzAuthStatus>) -> String {
    match result {
        Ok(token) => panic!("se esperaba RequiresAuth, llegó {token:?}"),
        Err(QobuzAuthStatus::RequiresAuth(message)) => message,
    }
}

#[tokio::test]
async fn resolve_token_without_pool_requires_auth() {
    let message = requires_auth(QobuzDownloader::new().resolve_token(None).await);
    assert!(message.contains("No database pool provided"), "{message}");
}

#[tokio::test]
async fn active_account_selection_is_latest_qobuz_account_by_id() {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = migrated_pool().await;
    let qobuz = qobuz_service_id(&pool).await;

    insert_account(&pool, qobuz, "qobuz_older_active_0001", true).await;
    let newer_qobuz = insert_account(&pool, qobuz, "qobuz_newer_active_0002", true).await;

    // Una cuenta activa con id mayor pero de otro servicio no puede ganar:
    // la selección filtra por servicio Qobuz antes de ordenar.
    let spotify = sqlx::query_scalar::<_, i64>("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_optional(&pool)
        .await
        .expect("services query")
        .unwrap_or_else(|| panic!("spotify service must be seeded by migrations"));
    insert_account(&pool, spotify, "spotify_token_ignored_0003", true).await;

    let token = QobuzDownloader::new()
        .resolve_token(Some(&pool))
        .await
        .expect("la cuenta Qobuz activa más reciente resuelve");
    assert_eq!(token, "qobuz_newer_active_0002");

    // El id explícito sí puede ser una cuenta inactiva (la ruta por defecto es
    // la única que filtra `is_active`), pero nunca de otro servicio.
    let inactive_qobuz = insert_account(&pool, qobuz, "qobuz_inactive_token_0004", false).await;
    assert_eq!(
        QobuzDownloader::new()
            .resolve_token_for_account(&pool, Some(inactive_qobuz))
            .await
            .expect("id explícito ignora is_active"),
        "qobuz_inactive_token_0004"
    );
    assert_eq!(
        QobuzDownloader::new()
            .resolve_token(Some(&pool))
            .await
            .expect("la inactiva no altera la selección por defecto"),
        "qobuz_newer_active_0002"
    );
    assert!(
        inactive_qobuz > newer_qobuz,
        "la cuenta inactiva tiene id mayor y aun así no se elige"
    );
}

#[tokio::test]
async fn explicit_account_id_must_belong_to_qobuz_and_exist() {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = migrated_pool().await;
    let spotify = sqlx::query_scalar::<_, i64>("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&pool)
        .await
        .expect("spotify service seeded by migrations");
    let spotify_account = insert_account(&pool, spotify, "spotify_token_0001", true).await;

    let foreign = requires_auth(
        QobuzDownloader::new()
            .resolve_token_for_account(&pool, Some(spotify_account))
            .await,
    );
    assert!(foreign.contains("disconnected"), "{foreign}");

    let missing = requires_auth(
        QobuzDownloader::new()
            .resolve_token_for_account(&pool, Some(999_999))
            .await,
    );
    assert!(missing.contains("disconnected"), "{missing}");
}

// ============================================================
// 4. Entrega MP3 (format_id=5)
// ============================================================

const TRACK_ID: i64 = 54_321;
const ISRC: &str = "USAAA3000002";
const TOKEN: &str = "qobuz_mp3_token_0123456789";
const TITLE: &str = "MP3 Path Track";
const ARTIST: &str = "MP3 Path Artist";
const ALBUM: &str = "MP3 Path Album";
// La petición pide otra cosa: así devolver sus valores en vez de los del
// catálogo hace fallar el test.
const REQUEST_TITLE: &str = "Requested MP3 Title";
const REQUEST_ARTIST: &str = "Requested MP3 Artist";
const REQUEST_ALBUM: &str = "Requested MP3 Album";
const REQUEST_ISRC: &str = "USAAA3000009";

/// MP3 sintético que pasa el validador: primer frame MPEG-1 Layer III a 320
/// kbps y bytes suficientes para cubrir 1 s al suelo de 320 kbps.
fn synthetic_mp3() -> Vec<u8> {
    let mut payload = vec![0xFF, 0xFB, 0xE0, 0x00];
    payload.resize(40_000, 0);
    payload
}

async fn seed_mp3_queue(pool: &SqlitePool) -> (i64, i64) {
    let service_id = qobuz_service_id(pool).await;
    let account_id = insert_account(pool, service_id, TOKEN, true).await;

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc, track_number, disc_number) \
         VALUES (?, 1000, ?, 1, 1) RETURNING id",
    )
    .bind(TITLE)
    .bind(ISRC)
    .fetch_one(pool)
    .await
    .expect("track fixture");

    let queue_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue \
         (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
          position, requested_quality, resolved_account_id) \
         VALUES (?, ?, 'qobuz', ?, 'downloading', 0, 1, 'HIGH', ?) RETURNING id",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(TRACK_ID.to_string())
    .bind(account_id)
    .fetch_one(pool)
    .await
    .expect("queue fixture");

    (account_id, queue_id)
}

#[tokio::test]
async fn mp3_delivery_promotes_without_flac_tagging_and_reports_catalog_metadata() {
    let _ = crypto::init_crypto([42u8; 32]);
    let mp3 = synthetic_mp3();
    let served = Arc::new(mp3.clone());
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_responder = base_holder.clone();
    let served_for_responder = served.clone();

    let server = spawn_server(Arc::new(move |target| {
        let path = target.split('?').next().unwrap_or(target);
        match path {
            "/track/get" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "id": TRACK_ID,
                    "title": TITLE,
                    "duration": 1,
                    "isrc": ISRC,
                    "track_number": 1,
                    "media_number": 1,
                    "performer": { "name": ARTIST },
                    "album": {
                        "title": ALBUM,
                        "artist": { "name": ARTIST },
                        "release_date_original": "2020-01-02",
                        "tracks_count": 1,
                        "media_count": 1,
                    },
                })),
            ),
            "/track/getFileUrl" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "url": format!("{}/stream/track.mp3", base_for_responder.lock().unwrap()),
                    "mime_type": "audio/mpeg"
                })),
            ),
            "/stream/track.mp3" => (200, "audio/mpeg", served_for_responder.to_vec()),
            other => (
                404,
                "application/json",
                json_body(serde_json::json!({ "error": format!("unexpected {other}") })),
            ),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = server.base.clone();
    let _env = lock_api_base(&server.base).await;

    let pool = migrated_pool().await;
    let (_account_id, queue_id) = seed_mp3_queue(&pool).await;
    let output_dir = TempDir::new().expect("output dir");

    let request = DownloadRequest {
        item_id: queue_id.to_string(),
        queue_id: Some(queue_id),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some(TRACK_ID.to_string()),
        track_name: REQUEST_TITLE.to_string(),
        artist_name: REQUEST_ARTIST.to_string(),
        album_name: REQUEST_ALBUM.to_string(),
        duration_ms: 1000,
        track_number: 1,
        disc_number: 1,
        total_tracks: 1,
        output_dir: output_dir.path().to_string_lossy().to_string(),
        quality: "HIGH".to_string(),
        allow_fallback: false,
        isrc: Some(REQUEST_ISRC.to_string()),
        ..Default::default()
    };

    let result = QobuzDownloader::new()
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la entrega MP3 completa contra el proveedor simulado");

    // El fichero final es el payload MP3 tal cual: la ruta no-FLAC no etiqueta.
    let final_path = std::path::PathBuf::from(&result.file_path);
    assert_eq!(final_path.extension().and_then(|e| e.to_str()), Some("mp3"));
    assert_eq!(std::fs::read(&final_path).unwrap(), mp3);

    // Metadatos del resultado: los del catálogo (la petición trae REQUEST_*),
    // con el servicio y el ISRC del catálogo.
    assert_eq!(result.title, TITLE);
    assert_eq!(result.artist, ARTIST);
    assert_eq!(result.album, ALBUM);
    assert_eq!(result.isrc.as_deref(), Some(ISRC));
    assert_eq!(result.service, "qobuz");

    // Sin `.part` huérfano en staging. El directorio debe existir: un
    // `read_dir` fallido no puede pasar por "sin huérfanos".
    let staging = output_dir.path().join(".staging");
    assert!(
        staging.is_dir(),
        "el camino de descarga debe crear .staging: {}",
        staging.display()
    );
    let mut orphans = Vec::new();
    for entry in std::fs::read_dir(&staging).expect("leer .staging") {
        let entry = entry.expect("entrada de .staging");
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".part") {
            orphans.push(name);
        }
    }
    assert!(orphans.is_empty(), "sin .part huérfano: {orphans:?}");

    // El proveedor vio la calidad MP3 pedida y una sola llamada a getFileUrl:
    // contar antes de extraer format_ids evita que una llamada extra sin
    // `format_id` pase desapercibida.
    let targets = server.targets();
    let get_file_url_calls = targets
        .iter()
        .filter(|target| target.starts_with("/track/getFileUrl"))
        .count();
    assert_eq!(
        get_file_url_calls, 1,
        "getFileUrl una sola vez: {targets:?}"
    );
    assert_eq!(requested_format_ids(&targets), ["5"]);
}

/// #664 punto 4: `/track/get` puede no publicar `isrc`; la entrega hereda
/// entonces el de `DownloadRequest`. Es el comportamiento actual (una
/// tautología potencial al verificar identidad) y se fija aquí tal cual para
/// que un cambio futuro lo altere a propósito, no por accidente.
#[tokio::test]
async fn delivery_falls_back_to_request_isrc_when_track_has_none() {
    let _ = crypto::init_crypto([42u8; 32]);
    let mp3 = synthetic_mp3();
    let served = Arc::new(mp3.clone());
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_responder = base_holder.clone();
    let served_for_responder = served.clone();

    let server = spawn_server(Arc::new(move |target| {
        let path = target.split('?').next().unwrap_or(target);
        match path {
            // Sin `isrc`: el payload del proveedor no lo publica.
            "/track/get" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "id": TRACK_ID,
                    "title": TITLE,
                    "duration": 1,
                    "track_number": 1,
                    "media_number": 1,
                    "performer": { "name": ARTIST },
                })),
            ),
            "/track/getFileUrl" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "url": format!("{}/stream/track.mp3", base_for_responder.lock().unwrap()),
                    "mime_type": "audio/mpeg"
                })),
            ),
            "/stream/track.mp3" => (200, "audio/mpeg", served_for_responder.to_vec()),
            other => (
                404,
                "application/json",
                json_body(serde_json::json!({ "error": format!("unexpected {other}") })),
            ),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = server.base.clone();
    let _env = lock_api_base(&server.base).await;

    let pool = migrated_pool().await;
    let (_account_id, queue_id) = seed_mp3_queue(&pool).await;
    let output_dir = TempDir::new().expect("output dir");

    let request = DownloadRequest {
        item_id: queue_id.to_string(),
        queue_id: Some(queue_id),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some(TRACK_ID.to_string()),
        track_name: TITLE.to_string(),
        artist_name: ARTIST.to_string(),
        album_name: ALBUM.to_string(),
        duration_ms: 1000,
        track_number: 1,
        disc_number: 1,
        total_tracks: 1,
        output_dir: output_dir.path().to_string_lossy().to_string(),
        quality: "HIGH".to_string(),
        allow_fallback: false,
        isrc: Some(REQUEST_ISRC.to_string()),
        ..Default::default()
    };

    let result = QobuzDownloader::new()
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la entrega MP3 completa contra el proveedor simulado");

    assert_eq!(
        result.isrc.as_deref(),
        Some(REQUEST_ISRC),
        "sin isrc en /track/get, el resultado usa el de la petición"
    );
    assert_ne!(
        result.isrc.as_deref(),
        Some(ISRC),
        "el ISRC del fixture de BD no se cuela en el resultado"
    );
}

/// #676: con los ajustes de carpeta por defecto (fila de la migración 0010:
/// `{AlbumArtist}/{Album}`, `base_folder` vacío) Tidal entrega en
/// `{AlbumArtist}/[{Year}] {Album}` (`tidal_pipeline::resolve_folder_template_config`
/// trata esa plantilla como el default heredado). Qobuz leía la fila literal y
/// entregaba en `{AlbumArtist}/{Album}`: una re-descarga partía el álbum en
/// dos carpetas. Los dos proveedores deben resolver la misma carpeta.
#[tokio::test]
async fn mp3_delivery_with_default_folder_settings_lands_where_tidal_does() {
    let _ = crypto::init_crypto([42u8; 32]);
    let mp3 = synthetic_mp3();
    let served = Arc::new(mp3);
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_responder = base_holder.clone();

    let server = spawn_server(Arc::new(move |target| {
        let path = target.split('?').next().unwrap_or(target);
        match path {
            "/track/get" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "id": TRACK_ID,
                    "title": TITLE,
                    "duration": 1,
                    "isrc": ISRC,
                    "track_number": 1,
                    "media_number": 1,
                    "performer": { "name": ARTIST },
                    "album": {
                        "title": ALBUM,
                        "artist": { "name": ARTIST },
                        "release_date_original": "2020-01-02",
                        "tracks_count": 1,
                        "media_count": 1,
                    },
                })),
            ),
            "/track/getFileUrl" => (
                200,
                "application/json",
                json_body(serde_json::json!({
                    "url": format!("{}/stream/track.mp3", base_for_responder.lock().unwrap()),
                    "mime_type": "audio/mpeg"
                })),
            ),
            "/stream/track.mp3" => (200, "audio/mpeg", served.to_vec()),
            other => (
                404,
                "application/json",
                json_body(serde_json::json!({ "error": format!("unexpected {other}") })),
            ),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = server.base.clone();
    let _env = lock_api_base(&server.base).await;

    let pool = migrated_pool().await;
    let stored: String =
        sqlx::query_scalar("SELECT folder_template FROM folder_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("fila de ajustes de carpeta de la migración");
    assert_eq!(
        stored, "{AlbumArtist}/{Album}",
        "precondición: el default guardado"
    );
    let (_account_id, queue_id) = seed_mp3_queue(&pool).await;
    let output_dir = TempDir::new().expect("output dir");

    let request = DownloadRequest {
        item_id: queue_id.to_string(),
        queue_id: Some(queue_id),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some(TRACK_ID.to_string()),
        track_name: REQUEST_TITLE.to_string(),
        artist_name: REQUEST_ARTIST.to_string(),
        album_name: REQUEST_ALBUM.to_string(),
        duration_ms: 1000,
        track_number: 1,
        disc_number: 1,
        total_tracks: 1,
        output_dir: output_dir.path().to_string_lossy().to_string(),
        quality: "HIGH".to_string(),
        allow_fallback: false,
        isrc: Some(REQUEST_ISRC.to_string()),
        ..Default::default()
    };

    let result = QobuzDownloader::new()
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la entrega MP3 completa contra el proveedor simulado");

    let tidal_template =
        syncify_tauri_lib::services::tidal_pipeline::resolve_folder_template_config(&pool)
            .await
            .folder_template;
    assert_eq!(tidal_template, "{AlbumArtist}/[{Year}] {Album}");

    let album_dir = std::path::PathBuf::from(&result.file_path)
        .parent()
        .expect("el fichero entregado tiene carpeta")
        .to_path_buf();
    assert_eq!(
        album_dir,
        output_dir
            .path()
            .join(ARTIST)
            .join(format!("[2020] {ALBUM}")),
        "Qobuz entrega en la carpeta que usaría Tidal con los mismos ajustes"
    );
}
