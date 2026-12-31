//! #939 (punto 1): un rechazo del gate de entrega prueba el siguiente
//! candidato antes de fallar la fila.
//!
//! Contrato que ancla (comportamiento observable): cuando el gate rechaza el
//! fichero de un ítem del proveedor (otra grabación: ISRC y álbum distintos),
//! el worker excluye ese ítem, busca otro candidato y, si lo hay, la fila acaba
//! `complete` con el fichero bueno en el ledger. Sin otro candidato la fila
//! falla con el veredicto del gate, no con «sin fuente». El fichero rechazado
//! nunca queda en la biblioteca.
//!
//! Todo ocurre en loopback contra un Qobuz simulado (mismo arnés que
//! `qobuz_delivery_happy_path_test.rs`): la evidencia es la fila de cola, el
//! ledger `downloads` y las peticiones que vio el proveedor.

mod synthetic_media;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::resolve_download_review;
use syncify_tauri_lib::commands::storage::StorageStatsCache;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::delivery_review;
use syncify_tauri_lib::services::animated_cover::set_cached_animated_cover_bytes;
use syncify_tauri_lib::services::musicbrainz::{
    set_cached_musicbrainz_recording, MusicBrainzClient, MusicBrainzRecording,
};
use syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use synthetic_media::{build_flac, build_flac_with_silent_tail, build_jpeg, SAMPLE_RATE};
use tauri::Manager;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Ítem que el plan elige primero: otra grabación en otro recopilatorio.
const BAD_ID: i64 = 12_345;
const BAD_ISRC: &str = "USBBB2000009";
const BAD_ALBUM: &str = "Some Other Compilation";
/// Ítem bueno: el ISRC y el álbum de la biblioteca.
const GOOD_ID: i64 = 67_890;
const ISRC: &str = "USAAA2000001";
const TOKEN: &str = "qobuz_next_candidate_token_0123456789";
const TITLE: &str = "Next Candidate Track";
const ARTIST: &str = "Next Candidate Artist";
const ALBUM: &str = "Next Candidate Album";
const DURATION_SECS: u32 = 1;

// ============================================================
// Proveedor simulado en loopback
// ============================================================

type Recorded = Arc<Mutex<Vec<(String, String)>>>;

type Responder =
    Arc<dyn Fn(&str, &str, &HashMap<String, String>) -> (u16, &'static str, Vec<u8>) + Send + Sync>;

struct MockServer {
    base: String,
    requests: Recorded,
}

impl MockServer {
    fn request_targets(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("mock requests")
            .iter()
            .map(|(_, target)| target.clone())
            .collect()
    }
}

async fn serve_one(mut socket: TcpStream, responder: Responder, requests: Recorded) {
    let mut buffer = vec![0u8; 32 * 1024];
    let read = socket.read(&mut buffer).await.unwrap_or(0);
    let raw = String::from_utf8_lossy(&buffer[..read]).to_string();
    let mut lines = raw.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    requests
        .lock()
        .expect("mock requests")
        .push((method.clone(), target.clone()));

    let (status, content_type, body) = responder(&method, &target, &headers);
    let reason = if (200..300).contains(&status) {
        "OK"
    } else {
        "Error"
    };
    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.write_all(&body).await;
    let _ = socket.flush().await;
}

fn query_params(target: &str) -> HashMap<String, String> {
    let (_, query) = target.split_once('?').unwrap_or((target, ""));
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// #939 (punto 3): el ítem malo sale en el mismo álbum que el catálogo (otra
/// edición de la misma pista) en vez de en una recopilación.
static BAD_ON_CATALOG_ALBUM: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// El ítem malo es la grabación pedida (mismo ISRC) dentro de una recopilación:
/// el gate no la acepta ni la rechaza, pide revisión.
static BAD_IS_A_COMPILATION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// El ítem bueno sale en la búsqueda, pero Qobuz no deja bajarlo.
static GOOD_CANNOT_BE_STREAMED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Duración que Qobuz declara para sus dos ítems.
static DECLARED_SECS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(DURATION_SECS);

fn track_json(base: &str, id: i64) -> serde_json::Value {
    let bad_is_a_compilation = BAD_IS_A_COMPILATION.load(std::sync::atomic::Ordering::SeqCst);
    let bad_album = if BAD_ON_CATALOG_ALBUM.load(std::sync::atomic::Ordering::SeqCst) {
        ALBUM
    } else {
        BAD_ALBUM
    };
    let (isrc, album, album_id) = if id == GOOD_ID {
        (ISRC, ALBUM, "9001")
    } else if bad_is_a_compilation {
        (ISRC, BAD_ALBUM, "9002")
    } else {
        (BAD_ISRC, bad_album, "9002")
    };
    let release_type = if bad_is_a_compilation && id != GOOD_ID {
        "compilation"
    } else {
        "album"
    };
    serde_json::json!({
        "id": id,
        "title": TITLE,
        "duration": DECLARED_SECS.load(std::sync::atomic::Ordering::SeqCst),
        "isrc": isrc,
        "track_number": 1,
        "media_number": 1,
        "maximum_bit_depth": 16,
        "maximum_sampling_rate": 44.1,
        "performer": {"name": ARTIST},
        "album": {
            "id": album_id,
            "title": album,
            "release_type": release_type,
            "release_date_original": "2020-01-01",
            "released_at": 1_600_000_000i64,
            "artist": {"name": ARTIST},
            "image": {
                "small": format!("{base}/cover.jpg"),
                "large": format!("{base}/cover.jpg")
            },
            "tracks_count": 1,
            "media_count": 1,
            "genre": {"name": "Electronic"}
        }
    })
}

/// Qobuz simulado con dos ítems. `search_has_good` decide si la búsqueda en
/// catálogo (por ISRC y por texto) encuentra el ítem bueno.
async fn spawn_mock(flac: Vec<u8>, jpeg: Vec<u8>, search_has_good: bool) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    let base = format!("http://{}", address);
    let requests: Recorded = Arc::new(Mutex::new(Vec::new()));

    let base_for_responder = base.clone();
    let flac = Arc::new(flac);
    let jpeg = Arc::new(jpeg);
    let responder: Responder = Arc::new(move |method, target, _headers| {
        assert_eq!(method, "GET", "la API de Qobuz solo usa GET");
        let (path, _) = target.split_once('?').unwrap_or((target, ""));
        let params = query_params(target);
        let id_param = |key: &str| {
            params
                .get(key)
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(BAD_ID)
        };
        match path {
            "/track/get" => (
                200,
                "application/json",
                serde_json::to_vec(&track_json(&base_for_responder, id_param("track_id")))
                    .expect("track json"),
            ),
            "/track/getFileUrl" => {
                let id = id_param("track_id");
                if id == GOOD_ID
                    && GOOD_CANNOT_BE_STREAMED.load(std::sync::atomic::Ordering::SeqCst)
                {
                    return (404, "application/json", b"{\"code\":404}".to_vec());
                }
                (
                    200,
                    "application/json",
                    serde_json::json!({
                        "url": format!("{}/stream/{}.flac", base_for_responder, id),
                        "mime_type": "audio/flac"
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "/track/search" => {
                let mut items = vec![track_json(&base_for_responder, BAD_ID)];
                if search_has_good {
                    items.push(track_json(&base_for_responder, GOOD_ID));
                }
                (
                    200,
                    "application/json",
                    serde_json::json!({"tracks": {"items": items, "total": items.len()}})
                        .to_string()
                        .into_bytes(),
                )
            }
            p if p.starts_with("/stream/") => (200, "audio/flac", flac.to_vec()),
            "/cover.jpg" => (200, "image/jpeg", jpeg.to_vec()),
            "/album/get" => (
                200,
                "application/json",
                serde_json::json!({"id": "9001", "title": ALBUM})
                    .to_string()
                    .into_bytes(),
            ),
            other => (
                404,
                "application/json",
                serde_json::json!({"error": format!("unexpected request {other}")})
                    .to_string()
                    .into_bytes(),
            ),
        }
    });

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

    MockServer { base, requests }
}

// ============================================================
// Base de datos real migrada y fixtures
// ============================================================

/// Cuenta Qobuz, pista con el ISRC bueno, su fuente apuntando al ítem malo y
/// una fila de cola con el fallback permitido (sin proveedor fijado).
async fn seed(pool: &SqlitePool, output_dir: &TempDir) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("qobuz service seeded by migrations");
    let credentials = serde_json::json!({"user_auth_token": TOKEN, "user_id": "12345"}).to_string();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts \
         (service_id, display_name, credentials_json, is_active, state, subscription_status) \
         VALUES (?, 'Qobuz', ?, 1, 'enabled', 'active') RETURNING id",
    )
    .bind(service_id)
    .bind(crypto::encrypt(&credentials).expect("encrypt credentials"))
    .fetch_one(pool)
    .await
    .expect("account fixture");

    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(ALBUM)
        .fetch_one(pool)
        .await
        .expect("album fixture");
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc, track_number, disc_number, album_id) \
         VALUES (?, ?, ?, 1, 1, ?) RETURNING id",
    )
    .bind(TITLE)
    .bind(DURATION_SECS as i64 * 1000)
    .bind(ISRC)
    .bind(album_id)
    .fetch_one(pool)
    .await
    .expect("track fixture");
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(ARTIST)
        .fetch_one(pool)
        .await
        .expect("artist fixture");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("track artist fixture");

    sqlx::query(
        "INSERT INTO track_sources \
         (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
         VALUES (?, ?, ?, 'FLAC', 16, 44100, 1000, 1)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(BAD_ID.to_string())
    .execute(pool)
    .await
    .expect("track source fixture");

    let queue_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue \
         (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
          position, requested_quality, resolved_account_id) \
         VALUES (?, ?, 'qobuz', ?, 'downloading', 1, 1, 'LOSSLESS', ?) RETURNING id",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(BAD_ID.to_string())
    .bind(account_id)
    .fetch_one(pool)
    .await
    .expect("queue fixture");

    // Sin red en los bordes auxiliares: letras apagadas, MusicBrainz y portada
    // animada servidas desde caché, sidecars apagados.
    sqlx::query("UPDATE lyrics_provider_settings SET enabled = 0")
        .execute(pool)
        .await
        .expect("disable lyrics sources");
    for isrc in [ISRC, BAD_ISRC] {
        set_cached_musicbrainz_recording(
            &MusicBrainzClient::isrc_cache_key(isrc),
            Some(MusicBrainzRecording {
                id: "00000000-0000-0000-0000-000000000939".to_string(),
                title: TITLE.to_string(),
                artist_credit: None,
                releases: None,
                genres: None,
                tags: None,
                isrcs: None,
            }),
        );
    }
    for album in [ALBUM, BAD_ALBUM] {
        set_cached_animated_cover_bytes(ARTIST, album, b"offline".to_vec());
    }
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(output_dir.path().to_string_lossy().to_string())
        .execute(pool)
        .await
        .expect("download folder");
    for key in [
        "dl_generate_lyrics_lrc",
        "dl_generate_animated_cover",
        "dl_generate_booklet",
        "dl_generate_artist_sidecars",
    ] {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, 'false') \
             ON CONFLICT(key) DO UPDATE SET value = 'false'",
        )
        .bind(key)
        .execute(pool)
        .await
        .expect("sidecar setting");
    }

    (track_id, queue_id)
}

const PREVIOUS_AUDIO: &[u8] = b"the good file of the library";
const PREVIOUS_LYRICS: &[u8] = b"[00:01.00]its lyrics";
const PREVIOUS_COVER: &[u8] = b"its cover";

static PROCESS_STATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn reset_qobuz_env() {
    for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
        std::env::remove_var(var);
    }
}

struct Row {
    status: String,
    error: Option<String>,
    effective_item: Option<String>,
}

async fn run_row(search_has_good: bool) -> (SqlitePool, TempDir, MockServer, i64, Row) {
    run_row_with_previous(search_has_good, None).await
}

/// `previous`: ruta, relativa a la biblioteca, del fichero que la pista ya tenía.
async fn run_row_with_previous(
    search_has_good: bool,
    previous: Option<&std::path::Path>,
) -> (SqlitePool, TempDir, MockServer, i64, Row) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let output_dir = TempDir::new().expect("output dir");
    let (track_id, queue_id) = seed(&pool, &output_dir).await;
    if let Some(previous) = previous {
        let audio = output_dir.path().join(previous);
        std::fs::create_dir_all(audio.parent().unwrap()).unwrap();
        std::fs::write(&audio, PREVIOUS_AUDIO).unwrap();
        std::fs::write(audio.with_extension("lrc"), PREVIOUS_LYRICS).unwrap();
        std::fs::write(audio.with_file_name("cover.jpg"), PREVIOUS_COVER).unwrap();
        sqlx::query(
            "INSERT INTO downloads (id, track_id, file_path, file_format, bit_depth) \
             VALUES (77, ?, ?, 'FLAC', 24)",
        )
        .bind(track_id)
        .bind(audio.to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .expect("previous download");
    }
    let total_samples = DURATION_SECS as u64 * SAMPLE_RATE as u64;
    let mock = spawn_mock(build_flac(total_samples), build_jpeg(), search_has_good).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();

    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
        .await;

    let (status, error, effective_item): (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT status, error_message, effective_service_track_id \
             FROM download_queue WHERE id = ?",
    )
    .bind(queue_id)
    .fetch_one(&pool)
    .await
    .expect("queue row");
    (
        pool,
        output_dir,
        mock,
        track_id,
        Row {
            status,
            error,
            effective_item,
        },
    )
}

fn streams(mock: &MockServer) -> Vec<String> {
    mock.request_targets()
        .into_iter()
        .filter(|target| target.starts_with("/stream/"))
        .collect()
}

#[tokio::test]
async fn a_gate_rejection_downloads_the_next_candidate_before_failing() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, output_dir, mock, track_id, row) = run_row(true).await;

    assert_eq!(row.status, "complete", "{:?}", row.error);
    let streamed = streams(&mock);
    assert_eq!(
        streamed,
        vec![
            format!("/stream/{BAD_ID}.flac"),
            format!("/stream/{GOOD_ID}.flac")
        ],
        "el ítem rechazado se baja una vez y después el siguiente candidato"
    );
    let ledger: Vec<String> =
        sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_all(&pool)
            .await
            .expect("ledger rows");
    assert_eq!(ledger.len(), 1, "una sola entrega en el ledger: {ledger:?}");
    assert!(
        std::path::Path::new(&ledger[0]).is_file(),
        "el fichero entregado existe"
    );
    let source: String = sqlx::query_scalar(
        "SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND s.name = 'qobuz'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("qobuz source");
    assert_eq!(
        source,
        GOOD_ID.to_string(),
        "la fuente pasa al ítem verificado"
    );
    assert_eq!(
        row.effective_item.as_deref(),
        Some(GOOD_ID.to_string().as_str()),
        "la fila registra la ruta del ítem entregado"
    );

    // #891: la fila declara el `.part` que escribió y no deja restos en staging.
    let (queue_id, staging_path): (i64, Option<String>) =
        sqlx::query_as("SELECT id, staging_path FROM download_queue WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .expect("queue row");
    let staging = output_dir.path().join(".staging");
    assert_eq!(
        staging_path,
        Some(
            staging
                .join(format!("{queue_id}.part"))
                .display()
                .to_string()
        )
    );
    let leftovers: Vec<_> = std::fs::read_dir(&staging)
        .expect("staging dir")
        .map(|entry| entry.expect("staging entry").file_name())
        .filter(|name| name != ".nomedia")
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

#[tokio::test]
async fn without_another_candidate_the_row_fails_with_the_gate_verdict() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, mock, track_id, row) = run_row(false).await;

    assert_eq!(row.status, "failed");
    let error = row.error.unwrap_or_default();
    assert!(
        error.starts_with("DeliveryVerificationFailed:") && error.contains("isrc mismatch"),
        "la fila nombra el veredicto del gate: {error}"
    );
    assert!(
        error.contains("no other candidate left"),
        "y dice que no quedó otro candidato: {error}"
    );
    assert_eq!(
        row.effective_item.as_deref(),
        Some(BAD_ID.to_string().as_str())
    );
    assert_eq!(
        streams(&mock),
        vec![format!("/stream/{BAD_ID}.flac")],
        "el ítem rechazado no se baja dos veces"
    );
    let ledger: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .expect("ledger count");
    assert_eq!(ledger, 0, "nada rechazado queda en el ledger");

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// #891: volver a descargar una pista escribe encima de su fichero. Si la
/// entrega nueva se rechaza, el fichero bueno, su letra, la portada y la fila
/// del ledger siguen como estaban.
#[tokio::test]
async fn a_rejected_redownload_keeps_the_previous_file() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    // Una primera pasada dice en qué ruta cae el fichero rechazado.
    let (_, library, _mock, _, _) = run_row(false).await;
    let quarantine = library.path().join(".syncify-quarantine");
    let rejected = find_flac(&quarantine).expect("a quarantined file");
    let relative = rejected.strip_prefix(&quarantine).unwrap();
    let name = relative.file_name().unwrap().to_str().unwrap();
    let previous = relative.with_file_name(format!(
        "{}.flac",
        name.split(".rejected-q").next().unwrap()
    ));

    let (pool, library, _mock, track_id, row) = run_row_with_previous(false, Some(&previous)).await;

    assert_eq!(row.status, "failed", "{:?}", row.error);
    assert!(
        find_flac(&library.path().join(".syncify-quarantine")).is_some(),
        "the new file was promoted over the previous one and then rejected"
    );
    let audio = library.path().join(&previous);
    let read = |path: &std::path::Path| std::fs::read(path).ok();
    assert_eq!(read(&audio).as_deref(), Some(PREVIOUS_AUDIO));
    assert_eq!(
        read(&audio.with_extension("lrc")).as_deref(),
        Some(PREVIOUS_LYRICS)
    );
    assert_eq!(
        read(&audio.with_file_name("cover.jpg")).as_deref(),
        Some(PREVIOUS_COVER)
    );
    let ledger: (i64, String, i64) =
        sqlx::query_as("SELECT id, file_path, bit_depth FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .expect("the ledger row of the previous file");
    assert_eq!(ledger, (77, audio.display().to_string(), 24));

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

fn find_flac(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            find_flac(&path)
        } else {
            path.extension()
                .is_some_and(|ext| ext == "flac")
                .then_some(path)
        }
    })
}

/// #939 (revisión): una fila de Smart Studio con el ítem fijado y el fallback
/// apagado no sustituye ese ítem por búsqueda tras un rechazo del gate, aunque
/// el catálogo tenga una copia buena: falla con el veredicto del gate.
#[tokio::test]
async fn a_pinned_smart_studio_row_is_not_substituted_after_a_rejection() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let output_dir = TempDir::new().expect("output dir");
    let (track_id, queue_id) = seed(&pool, &output_dir).await;
    sqlx::query(
        "UPDATE download_queue SET allow_fallback = 0, smart_studio_origin = 1 WHERE id = ?",
    )
    .bind(queue_id)
    .execute(&pool)
    .await
    .expect("pinned smart studio row");
    let total_samples = DURATION_SECS as u64 * SAMPLE_RATE as u64;
    let mock = spawn_mock(build_flac(total_samples), build_jpeg(), true).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();

    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
        .await;

    let (status, error): (String, Option<String>) =
        sqlx::query_as("SELECT status, error_message FROM download_queue WHERE id = ?")
            .bind(queue_id)
            .fetch_one(&pool)
            .await
            .expect("queue row");
    let error = error.unwrap_or_default();
    assert_eq!(status, "failed", "{error}");
    assert!(
        error.starts_with("DeliveryVerificationFailed:"),
        "falla con el veredicto del gate: {error}"
    );
    assert_eq!(
        streams(&mock),
        vec![format!("/stream/{BAD_ID}.flac")],
        "el ítem fijado no se cambia por la copia del catálogo"
    );
    let source: String = sqlx::query_scalar(
        "SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND s.name = 'qobuz'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("qobuz source");
    assert_eq!(
        source,
        BAD_ID.to_string(),
        "la fuente fijada no se reemplaza"
    );

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

// ---- #939 (puntos 3 y 4): otra edición, sin otro candidato, va a Reviews ----

/// La única copia es otra edición de la misma pista: mismo álbum, otro ISRC y
/// un fichero que dura lo que Qobuz declara pero no lo que dice el catálogo.
async fn run_edition_variant_row() -> (SqlitePool, TempDir, MockServer, i64, i64) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let output_dir = TempDir::new().expect("output dir");
    let (track_id, queue_id) = seed(&pool, &output_dir).await;
    sqlx::query("UPDATE tracks SET duration_ms = 9000 WHERE id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .expect("catalog duration of another edition");
    BAD_ON_CATALOG_ALBUM.store(true, std::sync::atomic::Ordering::SeqCst);
    let total_samples = DURATION_SECS as u64 * SAMPLE_RATE as u64;
    let mock = spawn_mock(build_flac(total_samples), build_jpeg(), false).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();
    let root = output_dir.path().to_string_lossy().into_owned();
    let cache = StorageStatsCache::default();
    let before = cache.get_or_scan(&root).await.expect("scan").used_bytes;
    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .with_storage_stats_cache(cache.clone())
        .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
        .await;
    BAD_ON_CATALOG_ALBUM.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(
        cache.get_or_scan(&root).await.expect("scan").used_bytes > before,
        "the quarantined delivery takes space in the library"
    );
    (pool, output_dir, mock, track_id, queue_id)
}

async fn queue_state(pool: &SqlitePool, queue_id: i64) -> (String, Option<String>, Option<String>) {
    sqlx::query_as("SELECT status, error_message, failure_class FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(pool)
        .await
        .expect("queue row")
}

#[tokio::test]
async fn another_edition_with_no_other_candidate_waits_in_reviews_and_keep_completes_it() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, _mock, track_id, queue_id) = run_edition_variant_row().await;

    let (status, error, class) = queue_state(&pool, queue_id).await;
    assert_eq!(status, "failed");
    assert_eq!(class.as_deref(), Some("needs_review"), "{error:?}");
    let error = error.unwrap_or_default();
    assert!(
        error.contains("SentToReviews") && error.contains("isrc mismatch"),
        "la fila dice que espera en Reviews y por qué: {error}"
    );

    let reviews = delivery_review::list_pending(&pool).await.expect("reviews");
    assert_eq!(reviews.len(), 1, "{reviews:?}");
    let review = &reviews[0];
    assert_eq!(review.kind, "edition_variant");
    assert_eq!(review.queue_id, queue_id);
    assert!(review.file_present, "el fichero espera en la cuarentena");
    assert!(review.evidence.contains("isrc mismatch"));
    assert!(!std::path::Path::new(&review.destination_path).exists());

    delivery_review::keep(&pool, &DownloadWorkerState::new(1), review.id)
        .await
        .expect("keep anyway");

    let (status, _, _) = queue_state(&pool, queue_id).await;
    assert_eq!(status, "complete");
    assert!(std::path::Path::new(&review.destination_path).is_file());
    assert!(!std::path::Path::new(&review.quarantined_path).exists());
    let ledger: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .expect("ledger count");
    assert_eq!(ledger, 1, "la entrega conservada queda en el ledger");
    assert!(delivery_review::list_pending(&pool)
        .await
        .unwrap()
        .is_empty());
    let resolved: String = sqlx::query_scalar("SELECT status FROM download_reviews WHERE id = ?")
        .bind(review.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(resolved, "kept");

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

#[tokio::test]
async fn reject_deletes_the_quarantined_file_and_leaves_the_row_failed() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, output_dir, _mock, track_id, queue_id) = run_edition_variant_row().await;
    let review = delivery_review::list_pending(&pool)
        .await
        .expect("reviews")
        .pop()
        .expect("one review");

    let root = output_dir.path().to_string_lossy().into_owned();
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(1),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    let state = app.state::<AppState>();
    let before = state.storage_stats_cache.get_or_scan(&root).await.unwrap();
    resolve_download_review(review.id, "reject".to_string(), app.state())
        .await
        .expect("reject");
    let after = state.storage_stats_cache.get_or_scan(&root).await.unwrap();
    assert!(after.used_bytes < before.used_bytes);

    assert!(!std::path::Path::new(&review.quarantined_path).exists());
    assert!(!std::path::Path::new(&review.destination_path).exists());
    let (status, _, _) = queue_state(&pool, queue_id).await;
    assert_eq!(status, "failed");
    let ledger: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .expect("ledger count");
    assert_eq!(ledger, 0);
    assert!(delivery_review::list_pending(&pool)
        .await
        .unwrap()
        .is_empty());
    // Una revisión cerrada no se vuelve a abrir.
    assert!(
        delivery_review::keep(&pool, &DownloadWorkerState::new(1), review.id)
            .await
            .is_err()
    );

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// Un rechazo que no es de edición (otro álbum, otro ISRC) no va a Reviews.
#[tokio::test]
async fn a_plain_rejection_does_not_open_a_review() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, _mock, _track_id, row) = run_row(false).await;
    assert_eq!(row.status, "failed");
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_reviews")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 0, "{:?}", row.error);

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

// ---- La revisión por identidad también prueba los demás candidatos ----

async fn run_compilation_row(
    search_has_good: bool,
    good_cannot_be_streamed: bool,
) -> (SqlitePool, TempDir, MockServer, i64, Row) {
    use std::sync::atomic::Ordering::SeqCst;
    BAD_IS_A_COMPILATION.store(true, SeqCst);
    GOOD_CANNOT_BE_STREAMED.store(good_cannot_be_streamed, SeqCst);
    let run = run_row(search_has_good).await;
    BAD_IS_A_COMPILATION.store(false, SeqCst);
    GOOD_CANNOT_BE_STREAMED.store(false, SeqCst);
    run
}

/// La recopilación llega primero y el álbum pedido existe: se baja el álbum en
/// vez de parar la fila en Reviews.
#[tokio::test]
async fn an_identity_review_downloads_the_next_candidate_first() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, mock, _track_id, row) = run_compilation_row(true, false).await;

    assert_eq!(row.status, "complete", "{:?}", row.error);
    assert_eq!(
        streams(&mock),
        vec![
            format!("/stream/{BAD_ID}.flac"),
            format!("/stream/{GOOD_ID}.flac")
        ]
    );
    assert_eq!(
        row.effective_item.as_deref(),
        Some(GOOD_ID.to_string().as_str())
    );
    assert!(delivery_review::list_pending(&pool)
        .await
        .unwrap()
        .is_empty());

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// Sin otro candidato la recopilación espera en Reviews con su fichero, y la
/// persona puede quedársela.
#[tokio::test]
async fn an_identity_review_without_another_candidate_waits_in_reviews() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, _mock, _track_id, row) = run_compilation_row(false, false).await;

    assert_eq!(row.status, "failed");
    let error = row.error.unwrap_or_default();
    assert!(
        error.contains("SentToReviews") && error.contains("no other candidate left"),
        "{error}"
    );
    let reviews = delivery_review::list_pending(&pool).await.expect("reviews");
    assert_eq!(reviews.len(), 1, "{reviews:?}");
    assert_eq!(reviews[0].kind, "identity_conflict");
    assert!(reviews[0].file_present);

    delivery_review::keep(&pool, &DownloadWorkerState::new(1), reviews[0].id)
        .await
        .expect("keep anyway");
    let (status, _, _) = queue_state(&pool, reviews[0].queue_id).await;
    assert_eq!(status, "complete");

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// El siguiente candidato falla en el proveedor, sin llegar al gate: la fila
/// dice ese fallo, pero la primera entrega sigue ofreciéndose en Reviews.
#[tokio::test]
async fn a_held_delivery_survives_a_provider_failure_of_the_next_candidate() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _output_dir, mock, _track_id, row) = run_compilation_row(true, true).await;

    assert_eq!(row.status, "failed", "{:?}", row.error);
    assert_eq!(streams(&mock), vec![format!("/stream/{BAD_ID}.flac")]);
    let error = row.error.unwrap_or_default();
    assert!(
        !error.contains("SentToReviews"),
        "la fila conserva el fallo del proveedor: {error}"
    );
    let reviews = delivery_review::list_pending(&pool).await.expect("reviews");
    assert_eq!(reviews.len(), 1, "{error}");
    assert_eq!(reviews[0].service_track_id, Some(BAD_ID.to_string()));
    assert!(reviews[0].file_present);

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

// ---- El recorte de silencio previo al gate no cambia la grabación ----

/// La única copia trae otro ISRC, suena 5 s y acaba en 4 s de silencio que el
/// recorte, si está activo, quita antes del gate. El catálogo dice 9 s, como Qobuz.
async fn run_row_with_a_silent_tail(
    catalog_is_compilation: bool,
    trim: bool,
) -> (SqlitePool, TempDir, Row) {
    use std::sync::atomic::Ordering::SeqCst;
    const AUDIBLE_SECS: u32 = 5;
    const SILENT_SECS: u32 = 4;
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let output_dir = TempDir::new().expect("output dir");
    let (track_id, queue_id) = seed(&pool, &output_dir).await;
    sqlx::query("UPDATE tracks SET duration_ms = ? WHERE id = ?")
        .bind(i64::from(AUDIBLE_SECS + SILENT_SECS) * 1000)
        .bind(track_id)
        .execute(&pool)
        .await
        .expect("catalog duration");
    sqlx::query("UPDATE albums SET is_compilation = ? WHERE title = ?")
        .bind(catalog_is_compilation)
        .bind(ALBUM)
        .execute(&pool)
        .await
        .expect("compilation flag");
    if trim {
        sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_trim_digital_silence', 'true')")
            .execute(&pool)
            .await
            .expect("trim setting");
    }
    DECLARED_SECS.store(AUDIBLE_SECS + SILENT_SECS, SeqCst);
    BAD_ON_CATALOG_ALBUM.store(!catalog_is_compilation, SeqCst);
    let flac = build_flac_with_silent_tail(
        u64::from(AUDIBLE_SECS * SAMPLE_RATE),
        u64::from(SILENT_SECS * SAMPLE_RATE),
    );
    let mock = spawn_mock(flac, build_jpeg(), false).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();
    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
        .await;
    DECLARED_SECS.store(DURATION_SECS, SeqCst);
    BAD_ON_CATALOG_ALBUM.store(false, SeqCst);
    std::env::remove_var(QOBUZ_API_BASE_ENV);
    let (status, error, effective_item) = sqlx::query_as(
        "SELECT status, error_message, effective_service_track_id FROM download_queue WHERE id = ?",
    )
    .bind(queue_id)
    .fetch_one(&pool)
    .await
    .expect("queue row");
    let row = Row {
        status,
        error,
        effective_item,
    };
    (pool, output_dir, row)
}

/// ADR-0030: `(milisegundos quitados, segundos del fichero)` de la entrega.
async fn delivered_edges(pool: &SqlitePool) -> (i64, i64, f64) {
    let (start, end, path): (i64, i64, String) =
        sqlx::query_as("SELECT trimmed_start_ms, trimmed_end_ms, file_path FROM downloads")
            .fetch_one(pool)
            .await
            .expect("ledger row");
    let audio = syncify_tauri_lib::download::file_io::inspect_audio(std::path::Path::new(&path))
        .await
        .expect("audio");
    (start, end, audio.duration_secs.expect("duration"))
}

/// De fábrica el audio se guarda como llega, también el silencio digital.
#[tokio::test]
async fn silence_is_kept_unless_the_user_asks_to_trim_it() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (pool, _dir, row) = run_row_with_a_silent_tail(false, false).await;
    assert_eq!(row.status, "complete", "{:?}", row.error);
    assert_eq!(delivered_edges(&pool).await, (0, 0, 9.0));

    let (pool, _dir, row) = run_row_with_a_silent_tail(false, true).await;
    assert_eq!(row.status, "complete", "{:?}", row.error);
    let (start, end, secs) = delivered_edges(&pool).await;
    assert_eq!(start, 0);
    assert!((3_700..=3_850).contains(&end), "{end}");
    assert!((secs + end as f64 / 1000.0 - 9.0).abs() < 0.01, "{secs}");
}

#[tokio::test]
async fn a_trimmed_silent_tail_is_still_the_same_recording() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (_pool, _dir, row) = run_row_with_a_silent_tail(false, true).await;
    assert_eq!(row.status, "complete", "{:?}", row.error);
}

/// La excepción de las recopilaciones (#871) exige la duración entregada como
/// prueba: recortar el fichero no la borra.
#[tokio::test]
async fn a_trimmed_silent_tail_keeps_the_original_release_evidence() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (_pool, _dir, row) = run_row_with_a_silent_tail(true, true).await;
    assert_eq!(row.status, "complete", "{:?}", row.error);
}
