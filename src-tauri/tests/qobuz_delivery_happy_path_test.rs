//! Camino feliz de entrega de Qobuz, de punta a punta y sin red real.
//!
//! Contrato que ancla (comportamiento observable, no nombres internos):
//! cuando una cuenta Qobuz válida resuelve una pista en un proveedor que sirve
//! un FLAC completo con portada JPEG, el flujo real de descarga escribe el
//! fichero final con sus metadatos y portada, y el cierre del worker deja la
//! fila de cola en `complete` con su fila en el ledger `downloads`.
//!
//! Es de larga vida: ancla el formato de entrega (FLAC + VorbisComments +
//! PICTURE), el contrato de la API (`/track/get`, `/track/getFileUrl` firmado,
//! `/stream`, `/cover`) y el estado persistido. No afirma el orden interno de
//! llamadas ni que un mock fue invocado por sí solo: la evidencia es el
//! fichero releído y las filas en SQLite.
//!
//! Todo ocurre en loopback (`127.0.0.1:0`), sin `sleep` y sin herramientas
//! externas: el FLAC se construye en memoria con frames válidos (verbatim), la
//! portada es un JPEG mínimo con SOF, y las dependencias de red auxiliares del
//! flujo (letras, portada animada, MusicBrainz) se neutralizan con sus propias
//! semillas de caché o con la configuración persistida, no con mocks del código
//! que se prueba.

mod synthetic_media;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::progress::{ArtifactPolicy, DownloadRequest};
use syncify_tauri_lib::download::qobuz::QobuzDownloader;
use syncify_tauri_lib::download::verification::ExpectedDelivery;
use syncify_tauri_lib::services::animated_cover::set_cached_animated_cover_bytes;
use syncify_tauri_lib::services::musicbrainz::{
    set_cached_musicbrainz_recording, MusicBrainzClient, MusicBrainzRecording,
};
use syncify_tauri_lib::services::qobuz::{QOBUZ_API_BASE_ENV, QOBUZ_APP_ID, QOBUZ_APP_SECRET};
use syncify_tauri_lib::worker::{CompletionOutcome, DownloadWorker, DownloadWorkerState};
use synthetic_media::{build_flac, build_jpeg, SAMPLE_RATE};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TRACK_ID: i64 = 12_345;
const ISRC: &str = "USAAA2000001";
const TOKEN: &str = "qobuz_happy_token_0123456789";
const TITLE: &str = "Happy Path Track";
const ARTIST: &str = "Happy Path Artist";
const ALBUM: &str = "Happy Path Album";
const DURATION_SECS: u32 = 1;

// ============================================================
// Proveedor simulado en loopback
// ============================================================

type Recorded = Arc<Mutex<Vec<(String, String)>>>;
type SignatureChecks = Arc<Mutex<Vec<bool>>>;

type Responder =
    Arc<dyn Fn(&str, &str, &HashMap<String, String>) -> (u16, &'static str, Vec<u8>) + Send + Sync>;

struct MockServer {
    base: String,
    requests: Recorded,
    signature_checks: SignatureChecks,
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

/// Firma de `track/getFileUrl` calculada de forma independiente al productor:
/// `trackgetFileUrl` + parámetros en orden + secreto.
fn expected_file_url_signature(params: &HashMap<String, String>, secret: &str) -> String {
    let raw = format!(
        "trackgetFileUrlformat_id{}intentstreamtrack_id{}{}{}",
        params.get("format_id").cloned().unwrap_or_default(),
        params.get("track_id").cloned().unwrap_or_default(),
        params.get("request_ts").cloned().unwrap_or_default(),
        secret
    );
    format!("{:x}", md5::compute(raw.as_bytes()))
}

fn track_json(base: &str) -> serde_json::Value {
    serde_json::json!({
        "id": TRACK_ID,
        "title": TITLE,
        "duration": DURATION_SECS,
        "isrc": ISRC,
        "track_number": 1,
        "media_number": 1,
        "maximum_bit_depth": 16,
        "maximum_sampling_rate": 44.1,
        "performer": {"name": ARTIST},
        "album": {
            "id": "9001",
            "title": ALBUM,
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

async fn spawn_mock(flac: Vec<u8>, jpeg: Vec<u8>) -> MockServer {
    spawn_mock_with_stream_status(flac, jpeg, 200).await
}

async fn spawn_mock_with_stream_status(
    flac: Vec<u8>,
    jpeg: Vec<u8>,
    stream_status: u16,
) -> MockServer {
    spawn_mock_serving(flac, jpeg, stream_status, track_json).await
}

async fn spawn_mock_serving(
    flac: Vec<u8>,
    jpeg: Vec<u8>,
    stream_status: u16,
    track: fn(&str) -> serde_json::Value,
) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    let base = format!("http://{}", address);

    let requests: Recorded = Arc::new(Mutex::new(Vec::new()));
    let signature_checks: SignatureChecks = Arc::new(Mutex::new(Vec::new()));

    let base_for_responder = base.clone();
    let flac = Arc::new(flac);
    let jpeg = Arc::new(jpeg);
    let checks_for_responder = signature_checks.clone();
    let responder: Responder = Arc::new(move |method, target, headers| {
        assert_eq!(method, "GET", "la API de Qobuz solo usa GET");
        let (path, _) = target.split_once('?').unwrap_or((target, ""));

        match path {
            "/track/get" => (
                200,
                "application/json",
                serde_json::to_vec(&track(&base_for_responder)).expect("track json"),
            ),
            "/track/getFileUrl" => {
                let params = query_params(target);
                let expected_track_id = TRACK_ID.to_string();
                let expected_signature = expected_file_url_signature(&params, QOBUZ_APP_SECRET);
                let ok = headers.get("x-app-id").map(String::as_str) == Some(QOBUZ_APP_ID)
                    && headers.get("x-user-auth-token").map(String::as_str) == Some(TOKEN)
                    && params.get("intent").map(String::as_str) == Some("stream")
                    && params.get("track_id") == Some(&expected_track_id)
                    && params.get("request_sig") == Some(&expected_signature);
                checks_for_responder
                    .lock()
                    .expect("signature checks")
                    .push(ok);
                if !ok {
                    return (
                        500,
                        "application/json",
                        br#"{"error":"bad signature or headers"}"#.to_vec(),
                    );
                }
                (
                    200,
                    "application/json",
                    serde_json::json!({
                        "url": format!("{}/stream/track.flac", base_for_responder),
                        "mime_type": "audio/flac"
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "/stream/track.flac" => (stream_status, "audio/flac", flac.to_vec()),
            "/cover.jpg" => (200, "image/jpeg", jpeg.to_vec()),
            "/album/get" => (
                200,
                "application/json",
                br#"{"id":"9001","title":"Happy Path Album"}"#.to_vec(),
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

    MockServer {
        base,
        requests,
        signature_checks,
    }
}

// ============================================================
// Base de datos real migrada y fixtures
// ============================================================

async fn migrated_pool() -> SqlitePool {
    syncify_tauri_lib::db::test_migrated_memory_pool().await
}

async fn seed_account_track_and_queue(pool: &SqlitePool) -> (i64, i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("qobuz service seeded by migrations");

    let credentials = serde_json::json!({
        "user_auth_token": TOKEN,
        "user_id": "12345"
    })
    .to_string();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts \
         (service_id, display_name, credentials_json, is_active, state, subscription_status) \
         VALUES (?, 'Happy Qobuz', ?, 1, 'enabled', 'active') RETURNING id",
    )
    .bind(service_id)
    .bind(crypto::encrypt(&credentials).expect("encrypt credentials"))
    .fetch_one(pool)
    .await
    .expect("account fixture");

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc, track_number, disc_number) \
         VALUES (?, ?, ?, 1, 1) RETURNING id",
    )
    .bind(TITLE)
    .bind(DURATION_SECS as i64 * 1000)
    .bind(ISRC)
    .fetch_one(pool)
    .await
    .expect("track fixture");

    sqlx::query(
        "INSERT INTO track_sources \
         (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
         VALUES (?, ?, ?, 'FLAC', 16, 44100, 1000, 1)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(TRACK_ID.to_string())
    .execute(pool)
    .await
    .expect("track source fixture");

    let queue_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue \
         (track_id, service_id, service_name, service_track_id, status, allow_fallback, \
          position, requested_quality, resolved_account_id) \
         VALUES (?, ?, 'qobuz', ?, 'downloading', 0, 1, 'LOSSLESS', ?) RETURNING id",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(TRACK_ID.to_string())
    .bind(account_id)
    .fetch_one(pool)
    .await
    .expect("queue fixture");

    (account_id, track_id, queue_id)
}

/// Deja el flujo sin salir a la red en los bordes auxiliares: sin fuentes de
/// letras habilitadas y con la caché de MusicBrainz ya resuelta para el ISRC.
async fn seed_offline_edges(pool: &SqlitePool) {
    sqlx::query("UPDATE lyrics_provider_settings SET enabled = 0")
        .execute(pool)
        .await
        .expect("disable lyrics sources");

    set_cached_musicbrainz_recording(
        &MusicBrainzClient::isrc_cache_key(ISRC),
        Some(MusicBrainzRecording {
            id: "00000000-0000-0000-0000-000000000001".to_string(),
            title: TITLE.to_string(),
            artist_credit: None,
            releases: None,
            genres: None,
            tags: None,
            isrcs: None,
        }),
    );
    // La portada animada se resuelve contra Apple Music; una entrada de caché
    // para este álbum evita esa consulta. Los bytes no son un WebP válido, así
    // que el flujo cae a la portada estática, que es la que se verifica.
    set_cached_animated_cover_bytes(ARTIST, ALBUM, b"offline".to_vec());
}

/// Petición de entrega de la pista simulada, con la política de sidecars dada.
fn delivery_request(
    queue_id: i64,
    track_id: i64,
    output_dir: &TempDir,
    artifact_policy: ArtifactPolicy,
) -> DownloadRequest {
    DownloadRequest {
        item_id: queue_id.to_string(),
        canonical_track_id: Some(track_id),
        queue_id: Some(queue_id),
        isrc: Some(ISRC.to_string()),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some(TRACK_ID.to_string()),
        service_album_id: Some("9001".to_string()),
        track_name: TITLE.to_string(),
        artist_name: ARTIST.to_string(),
        album_name: ALBUM.to_string(),
        album_artist: Some(ARTIST.to_string()),
        duration_ms: DURATION_SECS as i64 * 1000,
        track_number: 1,
        disc_number: 1,
        total_tracks: 1,
        release_date: Some("2020-01-01".to_string()),
        output_dir: output_dir.path().to_string_lossy().to_string(),
        quality: "LOSSLESS".to_string(),
        embed_lyrics: false,
        embed_artwork: true,
        artifact_policy,
        smart_studio_origin: false,
        allow_fallback: false,
        strict_quality: false,
        resolution_plan: None,
        ..Default::default()
    }
}

// ============================================================
// Prueba
// ============================================================

/// Variables de entorno y cachés en memoria son de proceso: los tests de este
/// binario se serializan con esta cerradura para no pisarse.
static PROCESS_STATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn qobuz_delivery_happy_path_is_offline_and_persists_completion() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    // Se limpian para que un entorno de CI no cambie app id/secreto/base.
    std::env::remove_var("QOBUZ_APP_ID");
    std::env::remove_var("QOBUZ_APP_SECRET");
    std::env::remove_var("QOBUZ_USER_TOKEN");

    let pool = migrated_pool().await;
    let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
    seed_offline_edges(&pool).await;

    let total_samples = DURATION_SECS as u64 * SAMPLE_RATE as u64;
    let flac = build_flac(total_samples);
    let jpeg = build_jpeg();
    let mock = spawn_mock(flac, jpeg).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();

    let output_dir = TempDir::new().expect("output dir");
    let request = delivery_request(
        queue_id,
        track_id,
        &output_dir,
        ArtifactPolicy {
            lyrics_lrc: false,
            animated_cover: false,
            booklet: false,
            artist_sidecars: false,
            ..Default::default()
        },
    );

    let downloader = QobuzDownloader::new();
    let result = downloader
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la descarga real completa contra el proveedor simulado");

    // 1. Peticiones vistas por el proveedor simulado, con firma verificada.
    let targets = mock.request_targets();
    let path_of = |target: &str| target.split('?').next().unwrap_or(target).to_string();
    let paths: Vec<String> = targets.iter().map(|target| path_of(target)).collect();
    for expected in [
        "/track/get",
        "/track/getFileUrl",
        "/stream/track.flac",
        "/cover.jpg",
    ] {
        assert!(
            paths.iter().any(|path| path == expected),
            "falta la petición {expected}: {paths:?}"
        );
    }
    let checks = mock.signature_checks.lock().expect("signature checks");
    assert!(
        !checks.is_empty() && checks.iter().all(|ok| *ok),
        "la firma de track/getFileUrl debe verificar"
    );

    // 2. Fichero final presente y sin `.part` huérfano en staging.
    let final_path = PathBuf::from(&result.file_path);
    let metadata = std::fs::metadata(&final_path).expect("el fichero final existe");
    assert!(metadata.len() > 0, "el fichero final no está vacío");
    let staging = output_dir.path().join(".staging");
    let orphans: Vec<String> = std::fs::read_dir(&staging)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.ends_with(".part"))
                .collect()
        })
        .unwrap_or_default();
    assert!(orphans.is_empty(), "sin .part huérfano: {orphans:?}");

    // 3. Relectura física con metaflac: tags y portada con dimensiones reales.
    let tag = metaflac::Tag::read_from_path(&final_path).expect("FLAC releído por metaflac");
    let comments = tag.vorbis_comments().expect("VorbisComments presentes");
    let first = |key: &str| comments.get(key).and_then(|values| values.first()).cloned();
    assert_eq!(first("TITLE").as_deref(), Some(TITLE));
    assert_eq!(first("ARTIST").as_deref(), Some(ARTIST));
    assert_eq!(first("ALBUM").as_deref(), Some(ALBUM));
    assert_eq!(first("TRACKNUMBER").as_deref(), Some("1"));
    assert_eq!(first("ISRC").as_deref(), Some(ISRC));

    let picture = tag
        .pictures()
        .find(|picture| picture.picture_type == metaflac::block::PictureType::CoverFront)
        .expect("bloque CoverFront incrustado");
    assert_eq!(picture.mime_type, "image/jpeg");
    assert!(
        picture.width > 0 && picture.height > 0,
        "dimensiones reales de la portada: {}x{}",
        picture.width,
        picture.height
    );

    // 4. Cierre real del worker: cola `complete` y ledger `downloads`.
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let expected = ExpectedDelivery {
        title: TITLE.to_string(),
        artist: ARTIST.to_string(),
        album: Some(ALBUM.to_string()),
        track_number: Some(1),
        disc_number: Some(1),
        isrc: None,
        catalog_duration_ms: Some(DURATION_SECS as i64 * 1000),
    };
    let (verified, outcome) = worker
        .verify_then_complete(queue_id, &result, expected, true, false, 0.0)
        .await
        .expect("la entrega pasa el gate de verificación");
    assert_eq!(outcome, CompletionOutcome::Completed);
    assert!(verified.delivered.has_valid_cover);

    let queue_status: String = sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(&pool)
        .await
        .expect("fila de cola");
    assert_eq!(queue_status, "complete");

    let (ledger_track_id, ledger_path, ledger_size): (i64, String, i64) = sqlx::query_as(
        "SELECT track_id, file_path, file_size_bytes FROM downloads WHERE track_id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("fila en downloads");
    assert_eq!(ledger_track_id, track_id);
    assert_eq!(ledger_path, result.file_path);
    assert!(ledger_size > 0, "file_size registrado: {ledger_size}");

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// Lo que Qobuz sirve aparte o sucio (la versión, los espacios, las editoriales)
/// llega bien al fichero y pasa el gate de entrega.
#[tokio::test]
async fn qobuz_writes_the_version_the_date_and_clean_credits() {
    fn remastered(base: &str) -> serde_json::Value {
        let mut track = track_json(base);
        track["version"] = "2009 Remaster".into();
        track["performers"] =
            "Fictional Music, MusicPublisher - Happy Path Artist, MainArtist, Guitar".into();
        track["album"]["title"] = format!("{ALBUM} ").into();
        track["album"]["label"] = serde_json::json!({"name": "Fictional Label "});
        track["album"]["genre"] = serde_json::json!({"name": "Varios"});
        track
    }

    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
        std::env::remove_var(var);
    }
    let pool = migrated_pool().await;
    let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
    seed_offline_edges(&pool).await;
    let flac = build_flac(DURATION_SECS as u64 * SAMPLE_RATE as u64);
    let mock = spawn_mock_serving(flac, build_jpeg(), 200, remastered).await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();
    let output_dir = TempDir::new().expect("output dir");
    let request = delivery_request(
        queue_id,
        track_id,
        &output_dir,
        ArtifactPolicy {
            lyrics_lrc: false,
            animated_cover: false,
            booklet: false,
            artist_sidecars: false,
            ..Default::default()
        },
    );

    let result = QobuzDownloader::new()
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la descarga completa contra el proveedor simulado");
    std::env::remove_var(QOBUZ_API_BASE_ENV);

    let tag = metaflac::Tag::read_from_path(&result.file_path).expect("FLAC releído");
    let comments = tag.vorbis_comments().expect("VorbisComments presentes");
    let all = |key: &str| comments.get(key).cloned().unwrap_or_default();
    assert_eq!(all("TITLE"), [format!("{TITLE} (2009 Remaster)")]);
    assert_eq!(all("VERSION"), ["2009 Remaster"]);
    assert_eq!(all("DATE"), ["2020-01-01"]);
    assert_eq!(all("ALBUM"), [ALBUM]);
    assert_eq!(all("LABEL"), ["Fictional Label"]);
    assert_eq!(all("GENRE"), Vec::<String>::new());
    let performers = all("PERFORMER").join("; ");
    assert!(!performers.contains("Fictional Music"), "{performers}");

    let expected = ExpectedDelivery {
        title: TITLE.to_string(),
        artist: ARTIST.to_string(),
        album: Some(ALBUM.to_string()),
        track_number: Some(1),
        disc_number: Some(1),
        isrc: None,
        catalog_duration_ms: Some(DURATION_SECS as i64 * 1000),
    };
    let (_, outcome) = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .verify_then_complete(queue_id, &result, expected, true, false, 0.0)
        .await
        .expect("la entrega pasa el gate de verificación");
    assert_eq!(outcome, CompletionOutcome::Completed);
}

// ============================================================
// #760 — no duplicar en sidecars lo que ya está incrustado en el audio
// ============================================================

const LRC_TEXT: &str = "[00:00.00]Una linea sincronizada\n[00:00.50]Otra linea\n";

/// Ficheros bajo `root` (sin el staging) cuyo nombre cumple `matches`.
fn find_files(root: &std::path::Path, matches: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name != ".staging" {
                    pending.push(path);
                }
            } else if matches(&name) {
                found.push(path);
            }
        }
    }
    found
}

struct EmbeddedDelivery {
    output_dir: TempDir,
    final_path: PathBuf,
    pool: SqlitePool,
    track_id: i64,
    unsaved_files: Vec<String>,
}

/// Una entrega completa de Qobuz con letra sincronizada resuelta (sembrada en
/// la caché por identidad, sin red) y la política de sidecars indicada.
async fn deliver_with_synced_lyrics(artifact_policy: ArtifactPolicy) -> EmbeddedDelivery {
    deliver_with_synced_lyrics_into(TempDir::new().expect("output dir"), artifact_policy).await
}

async fn deliver_with_synced_lyrics_into(
    output_dir: TempDir,
    artifact_policy: ArtifactPolicy,
) -> EmbeddedDelivery {
    let pool = migrated_pool().await;
    let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
    seed_offline_edges(&pool).await;

    let resolution = syncify_tauri_lib::download::lyrics::LyricsResolution::new_resolved(
        "offline-fixture",
        "fixture",
        syncify_tauri_lib::download::lyrics::LyricsSyncType::LineSynced,
        Some(LRC_TEXT.to_string()),
        None,
        Vec::new(),
        false,
        "fixture",
    );
    syncify_tauri_lib::download::lyrics::clear_lyrics_cache();
    syncify_tauri_lib::download::lyrics::set_cached_lyrics(
        ARTIST,
        TITLE,
        Some(ALBUM),
        resolution,
        Some(LRC_TEXT.to_string()),
    );

    let mock = spawn_mock(
        build_flac(DURATION_SECS as u64 * SAMPLE_RATE as u64),
        build_jpeg(),
    )
    .await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();

    let request = delivery_request(queue_id, track_id, &output_dir, artifact_policy);
    let result = QobuzDownloader::new()
        .download_track(&request, Some(&pool), None)
        .await
        .expect("la descarga completa contra el proveedor simulado");

    EmbeddedDelivery {
        output_dir,
        final_path: PathBuf::from(&result.file_path),
        pool,
        track_id,
        unsaved_files: result.unsaved_files,
    }
}

fn embedded_lyrics_and_cover(final_path: &std::path::Path) -> (Option<String>, bool) {
    let tag = metaflac::Tag::read_from_path(final_path).expect("FLAC releído por metaflac");
    let lyrics = tag
        .vorbis_comments()
        .and_then(|comments| comments.get("LYRICS"))
        .and_then(|values| values.first().cloned());
    let cover = tag
        .pictures()
        .any(|picture| picture.picture_type == metaflac::block::PictureType::CoverFront);
    (lyrics, cover)
}

#[tokio::test]
async fn qobuz_embedded_lyrics_and_cover_skip_their_sidecars_only_when_asked() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
        std::env::remove_var(var);
    }
    let is_lrc = |name: &str| name.ends_with(".lrc");
    let is_cover = |name: &str| name == "cover.jpg";
    let base_policy = ArtifactPolicy {
        animated_cover: false,
        booklet: false,
        artist_sidecars: false,
        ..Default::default()
    };

    // Ajustes apagados (por defecto): el comportamiento histórico escribe
    // el .lrc y cover.jpg aparte, además de incrustarlos.
    let default_run = deliver_with_synced_lyrics(base_policy).await;
    let (lyrics, cover) = embedded_lyrics_and_cover(&default_run.final_path);
    assert!(lyrics.is_some() && cover, "letra y portada incrustadas");
    assert_eq!(find_files(default_run.output_dir.path(), &is_lrc).len(), 1);
    assert_eq!(
        find_files(default_run.output_dir.path(), &is_cover).len(),
        1
    );

    // Ajustes activos: con letra y portada realmente incrustadas, ni .lrc ni
    // cover.jpg aparte; la letra sigue persistida en la BD.
    let skipping = deliver_with_synced_lyrics(ArtifactPolicy {
        skip_lrc_when_lyrics_embedded: true,
        skip_cover_when_embedded: true,
        ..base_policy
    })
    .await;
    let (lyrics, cover) = embedded_lyrics_and_cover(&skipping.final_path);
    assert!(lyrics.is_some() && cover, "lo incrustado se conserva");
    assert!(
        find_files(skipping.output_dir.path(), &is_lrc).is_empty(),
        "sin .lrc aparte si la letra va incrustada"
    );
    assert!(
        find_files(skipping.output_dir.path(), &is_cover).is_empty(),
        "sin cover.jpg aparte si la portada va incrustada"
    );
    let persisted: Option<String> =
        sqlx::query_scalar("SELECT content FROM lyrics WHERE track_id = ? AND format = 'lrc'")
            .bind(skipping.track_id)
            .fetch_optional(&skipping.pool)
            .await
            .expect("lectura de letras");
    assert_eq!(
        persisted.as_deref(),
        Some(LRC_TEXT),
        "la letra se persiste en BD aunque no se escriba el .lrc"
    );

    // Los dos ajustes son independientes: solo el de la letra.
    let lyrics_only = deliver_with_synced_lyrics(ArtifactPolicy {
        skip_lrc_when_lyrics_embedded: true,
        ..base_policy
    })
    .await;
    assert!(find_files(lyrics_only.output_dir.path(), &is_lrc).is_empty());
    assert_eq!(
        find_files(lyrics_only.output_dir.path(), &is_cover).len(),
        1
    );

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// Una descarga sin letra guarda qué contestó cada Fuente. Spotify sin
/// credenciales falla antes de tocar la red.
#[tokio::test]
async fn a_qobuz_download_without_lyrics_records_why() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = migrated_pool().await;
    let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
    seed_offline_edges(&pool).await;
    sqlx::query(
        "UPDATE lyrics_provider_settings SET enabled = 1 WHERE provider_id = 'spotify_color'",
    )
    .execute(&pool)
    .await
    .expect("enable one offline source");
    syncify_tauri_lib::download::lyrics::clear_lyrics_cache();

    let mock = spawn_mock(
        build_flac(DURATION_SECS as u64 * SAMPLE_RATE as u64),
        build_jpeg(),
    )
    .await;
    std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
    let _loopback_covers = syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();
    let output_dir = TempDir::new().expect("output dir");
    let policy = ArtifactPolicy {
        lyrics_lrc: true,
        animated_cover: false,
        booklet: false,
        artist_sidecars: false,
        ..Default::default()
    };
    QobuzDownloader::new()
        .download_track(
            &delivery_request(queue_id, track_id, &output_dir, policy),
            Some(&pool),
            None,
        )
        .await
        .expect("la falta de letra no estropea la descarga");

    let reasons: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT track_id, provider_id, reason FROM lyrics_resolution_failures")
            .fetch_all(&pool)
            .await
            .expect("lectura de motivos");
    assert_eq!(
        reasons,
        vec![(
            track_id,
            "spotify_color".to_string(),
            "requires_auth".to_string()
        )]
    );

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

/// #660 (F4): si la letra o la portada no se pueden guardar, el audio se entrega
/// y el resultado dice qué falta y por qué. Una carpeta con el nombre del
/// fichero hace fallar la copia también como root.
#[tokio::test]
async fn qobuz_reports_the_lyrics_and_cover_it_could_not_save() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
        std::env::remove_var(var);
    }
    let policy = ArtifactPolicy {
        animated_cover: false,
        booklet: false,
        artist_sidecars: false,
        ..Default::default()
    };

    let clean = deliver_with_synced_lyrics(policy).await;
    assert_eq!(clean.unsaved_files, Vec::<String>::new());
    let track = clean
        .final_path
        .strip_prefix(clean.output_dir.path())
        .expect("la pista está en la biblioteca")
        .to_path_buf();

    let blocked = TempDir::new().expect("output dir");
    let blocked_track = blocked.path().join(&track);
    let blocked_lrc = blocked_track.with_extension("lrc");
    let blocked_cover = blocked_track.with_file_name("cover.jpg");
    std::fs::create_dir_all(&blocked_lrc).unwrap();
    std::fs::create_dir_all(&blocked_cover).unwrap();

    let delivery = deliver_with_synced_lyrics_into(blocked, policy).await;

    assert_eq!(delivery.final_path, blocked_track);
    assert!(delivery.final_path.is_file());
    let lrc_name = blocked_lrc.file_name().unwrap().to_str().unwrap();
    for name in [lrc_name, "cover.jpg"] {
        let expected = format!("{name} could not be saved next to the track: ");
        assert!(
            delivery.unsaved_files.iter().any(|message| message
                .strip_prefix(&expected)
                .is_some_and(|cause| !cause.is_empty())),
            "falta {name} en {:?}",
            delivery.unsaved_files
        );
    }
    assert_eq!(delivery.unsaved_files.len(), 2);
    let stored: Option<String> =
        sqlx::query_scalar("SELECT content FROM lyrics WHERE track_id = ? AND format = 'lrc'")
            .bind(delivery.track_id)
            .fetch_optional(&delivery.pool)
            .await
            .expect("lectura de letras");
    assert_eq!(stored.as_deref(), Some(LRC_TEXT));

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

// ============================================================
// #782 — ajustes que antes no leía nadie
// ============================================================

/// Deja la cola lista para que el worker real entregue en `output_dir`.
async fn seed_worker_delivery(pool: &SqlitePool, output_dir: &TempDir) {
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
}

fn reset_qobuz_env() {
    for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
        std::env::remove_var(var);
    }
}

async fn save_retry_settings(pool: &SqlitePool, max_retries: i64, delay_secs: i64) {
    let mut settings: syncify_tauri_lib::models::AdvancedSettings =
        sqlx::query_as("SELECT * FROM advanced_settings WHERE id = 1")
            .fetch_one(pool)
            .await
            .expect("advanced settings");
    settings.max_retries = max_retries;
    settings.retry_delay_seconds = delay_secs;
    syncify_tauri_lib::commands::perform_update_advanced_settings(pool, &settings)
        .await
        .expect("save advanced settings");
}

#[tokio::test]
async fn max_retries_guardado_manda_en_los_intentos_de_la_descarga() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    // Sin cablear el ajuste, ambos casos harían 3 peticiones y dejarían
    // reintento programado.
    for (max_retries, expected_requests) in [(0, 1), (4, 5)] {
        let pool = migrated_pool().await;
        let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
        seed_offline_edges(&pool).await;
        let output_dir = TempDir::new().expect("output dir");
        seed_worker_delivery(&pool, &output_dir).await;
        save_retry_settings(&pool, max_retries, 0).await;

        let mock = spawn_mock_with_stream_status(Vec::new(), build_jpeg(), 503).await;
        std::env::set_var(QOBUZ_API_BASE_ENV, &mock.base);
        let _loopback_covers =
            syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();

        DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
            .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
            .await;

        let streams = mock
            .request_targets()
            .iter()
            .filter(|target| target.starts_with("/stream/"))
            .count();
        assert_eq!(streams, expected_requests, "max_retries = {max_retries}");
    }

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

#[tokio::test]
async fn max_retries_a_cero_no_deja_reintento_en_la_cola() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);

    for (max_retries, retried) in [(0, false), (3, true)] {
        let pool = migrated_pool().await;
        let (_account_id, _track_id, queue_id) = seed_account_track_and_queue(&pool).await;
        save_retry_settings(&pool, max_retries, 0).await;

        DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
            .mark_failed(queue_id, "connection reset by peer")
            .await;

        let next_attempt: Option<String> =
            sqlx::query_scalar("SELECT next_attempt_at FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_one(&pool)
                .await
                .expect("queue row");
        assert_eq!(
            next_attempt.is_some(),
            retried,
            "max_retries = {max_retries}: {next_attempt:?}"
        );
    }
}

/// Un segundo de tono: el FLAC en silencio de este fichero no tiene sonoridad
/// que medir.
fn sine_flac() -> Vec<u8> {
    let dir = TempDir::new().expect("tone dir");
    let path = dir.path().join("tone.flac");
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency=440:duration={DURATION_SECS}"))
        .args(["-ar", "44100", "-ac", "1", "-sample_fmt", "s16"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg generates the tone");
    std::fs::read(path).expect("tone bytes")
}

/// Entrega completa por el worker con el modo de ReplayGain dado; devuelve el
/// fichero final, la BD y la pista.
async fn deliver_with_replaygain(mode: &str) -> (TempDir, PathBuf, SqlitePool, i64) {
    let pool = migrated_pool().await;
    let (_account_id, track_id, queue_id) = seed_account_track_and_queue(&pool).await;
    seed_offline_edges(&pool).await;
    let output_dir = TempDir::new().expect("output dir");
    seed_worker_delivery(&pool, &output_dir).await;

    let mut audio: syncify_tauri_lib::models::AudioProcessingSettings =
        sqlx::query_as("SELECT * FROM audio_processing_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("audio settings");
    audio.replay_gain_mode = mode.to_string();
    audio.target_loudness_lufs = -14.0;
    syncify_tauri_lib::commands::perform_update_audio_processing_settings(&pool, &audio)
        .await
        .expect("every mode offered by the UI can be saved");

    let mock = spawn_mock(sine_flac(), build_jpeg()).await;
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
    assert_eq!(status, "complete", "{error:?}");
    let path: String = sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .expect("ledger row");

    (output_dir, PathBuf::from(path), pool, track_id)
}

fn vorbis(path: &std::path::Path, key: &str) -> Option<String> {
    metaflac::Tag::read_from_path(path)
        .expect("FLAC")
        .vorbis_comments()
        .and_then(|comments| comments.get(key))
        .and_then(|values| values.first().cloned())
}

fn db_gain(text: &str) -> f64 {
    text.trim_end_matches(" dB").parse().expect("gain in dB")
}

#[tokio::test]
async fn replaygain_activo_etiqueta_la_descarga_y_apagado_no() {
    let _process_state = PROCESS_STATE.lock().await;
    let _ = crypto::init_crypto([42u8; 32]);
    reset_qobuz_env();

    let (_dir, path, pool, track_id) = deliver_with_replaygain("both").await;
    let track_gain = vorbis(&path, "REPLAYGAIN_TRACK_GAIN").expect("track gain");
    let album_gain = vorbis(&path, "REPLAYGAIN_ALBUM_GAIN").expect("album gain");
    assert_eq!(track_gain, album_gain, "una sola pista en el álbum");
    assert!(vorbis(&path, "REPLAYGAIN_TRACK_PEAK").is_some());
    assert!(vorbis(&path, "REPLAYGAIN_ALBUM_PEAK").is_some());
    assert_eq!(
        vorbis(&path, "REPLAYGAIN_REFERENCE_LOUDNESS").as_deref(),
        Some("-14.00 LUFS")
    );
    // La BD guarda la referencia -18 LUFS del reproductor.
    let (stored_track, stored_album): (String, String) = sqlx::query_as(
        "SELECT replaygain_track_gain, replaygain_album_gain FROM tracks WHERE id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("gains stored");
    assert!((db_gain(&track_gain) - db_gain(&stored_track) - 4.0).abs() < 0.02);
    assert_eq!(stored_track, stored_album);

    let (_dir, path, _pool, _track) = deliver_with_replaygain("track").await;
    assert!(vorbis(&path, "REPLAYGAIN_TRACK_GAIN").is_some());
    assert!(vorbis(&path, "REPLAYGAIN_ALBUM_GAIN").is_none());

    let (_dir, path, _pool, _track) = deliver_with_replaygain("off").await;
    assert!(vorbis(&path, "REPLAYGAIN_TRACK_GAIN").is_none());
    assert!(vorbis(&path, "REPLAYGAIN_ALBUM_GAIN").is_none());

    std::env::remove_var(QOBUZ_API_BASE_ENV);
}

// ============================================================
// #782 — «Delay between downloads (ms)»
// ============================================================

#[tokio::test]
async fn el_retardo_entre_descargas_separa_los_arranques_de_la_cola() {
    let _process_state = PROCESS_STATE.lock().await;
    let pool = migrated_pool().await;
    // Dos filas vencidas y sin identidad de fuente: fallan sin salir a la red,
    // que es suficiente para observar cuándo las arranca el worker.
    for title in ["First", "Second"] {
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(title)
                .fetch_one(&pool)
                .await
                .expect("track");
        sqlx::query(
            "INSERT INTO download_queue (track_id, status, allow_fallback, next_attempt_at) \
             VALUES (?, 'failed', 0, '2000-01-01 00:00:00')",
        )
        .bind(track_id)
        .execute(&pool)
        .await
        .expect("queue row");
    }
    sqlx::query("UPDATE sync_settings SET rate_limit_delay_ms = 1500 WHERE id = 1")
        .execute(&pool)
        .await
        .expect("delay setting");

    let state = DownloadWorkerState::new(3);
    let worker = DownloadWorker::new(pool.clone(), state.clone());
    let run = tokio::spawn(async move { worker.run().await });

    let began = std::time::Instant::now();
    let mut starts = Vec::new();
    while starts.len() < 2 {
        assert!(
            began.elapsed() < std::time::Duration::from_secs(20),
            "the worker claims both rows"
        );
        let started: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE started_at IS NOT NULL")
                .fetch_one(&pool)
                .await
                .expect("started rows");
        while (starts.len() as i64) < started {
            starts.push(std::time::Instant::now());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    state.stop();
    run.abort();

    let gap = starts[1] - starts[0];
    assert!(
        gap >= std::time::Duration::from_millis(1_300),
        "second download started after {gap:?}"
    );
}
