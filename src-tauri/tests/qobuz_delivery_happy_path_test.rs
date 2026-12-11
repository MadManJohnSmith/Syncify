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
// FLAC válido y decodificable, construido en memoria
// ============================================================

const SAMPLE_RATE: u32 = 44_100;
const BLOCK_SIZE: u32 = 4_096;

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Un frame FLAC fijo y válido: cabecera con CRC-8, un subframe verbatim de
/// silencio (PCM real) y CRC-16 de frame.
fn flac_frame(frame_number: u32, block_size: u32) -> Vec<u8> {
    assert!(frame_number < 128, "número de frame en un byte UTF-8");
    assert!(block_size > 0 && block_size <= 65_535);

    let mut frame = Vec::new();
    frame.extend_from_slice(&[0xFF, 0xF8]); // sync + fixed blocking
    frame.push(0x70); // block size code 7 (16 bits), sample rate code 0 (STREAMINFO)
    frame.push(0x08); // mono, sample size code 4 (16 bits)
    frame.push(frame_number as u8);
    frame.extend_from_slice(&((block_size - 1) as u16).to_be_bytes());
    frame.push(crc8(&frame));

    // Subframe verbatim: cero de relleno, tipo 000001, sin bits desperdiciados.
    frame.push(0x02);
    frame.resize(frame.len() + block_size as usize * 2, 0u8); // 16-bit samples

    let frame_crc = crc16(&frame);
    frame.extend_from_slice(&frame_crc.to_be_bytes());
    frame
}

fn streaminfo(
    total_samples: u64,
    min_block: u16,
    max_block: u16,
    min_frame: u32,
    max_frame: u32,
) -> [u8; 34] {
    let mut info = [0u8; 34];
    info[0..2].copy_from_slice(&min_block.to_be_bytes());
    info[2..4].copy_from_slice(&max_block.to_be_bytes());
    info[4..7].copy_from_slice(&min_frame.to_be_bytes()[1..]);
    info[7..10].copy_from_slice(&max_frame.to_be_bytes()[1..]);

    // sample rate 20 bits, channels-1 3 bits (mono = 0), bps-1 5 bits (16-bit
    // = 15), total samples 36 bits.
    let packed = ((SAMPLE_RATE as u64) << 44) | (15u64 << 36) | (total_samples & 0xF_FFFF_FFFF);
    info[10..18].copy_from_slice(&packed.to_be_bytes());

    // MD5 del PCM sin codificar: muestras 16-bit little-endian, todas a cero.
    let pcm = vec![0u8; total_samples as usize * 2];
    info[18..34].copy_from_slice(&md5::compute(&pcm).0);
    info
}

/// FLAC completo: STREAMINFO con la duración del catálogo y todos sus frames.
fn build_flac(total_samples: u64) -> Vec<u8> {
    let mut frames = Vec::new();
    let mut remaining = total_samples;
    let mut frame_number = 0u32;
    while remaining > 0 {
        let block = remaining.min(BLOCK_SIZE as u64) as u32;
        frames.push(flac_frame(frame_number, block));
        remaining -= block as u64;
        frame_number += 1;
    }
    assert!(frame_number < 128);

    let min_block = total_samples.min(BLOCK_SIZE as u64) as u16;
    let max_block = BLOCK_SIZE.min(total_samples as u32) as u16;
    let min_frame = frames.iter().map(Vec::len).min().unwrap_or(0) as u32;
    let max_frame = frames.iter().map(Vec::len).max().unwrap_or(0) as u32;

    let mut flac = Vec::new();
    flac.extend_from_slice(b"fLaC");
    flac.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]); // STREAMINFO, último bloque
    flac.extend_from_slice(&streaminfo(
        total_samples,
        min_block,
        max_block,
        min_frame,
        max_frame,
    ));
    for frame in frames {
        flac.extend_from_slice(&frame);
    }
    flac
}

/// JPEG mínimo con SOI, APP0, DQT, SOF0 (32x32) y SOS+EOI. Suficiente para que
/// el validador de dimensiones y el sanitizador lean un `image/jpeg` real con
/// ancho/alto > 0, sin necesitar ningún decodificador externo.
fn build_jpeg() -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8];

    jpeg.extend_from_slice(&[0xFF, 0xE0]);
    let app0 = b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00";
    jpeg.extend_from_slice(&((app0.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(app0);

    jpeg.extend_from_slice(&[0xFF, 0xDB]);
    let mut dqt = vec![0u8];
    dqt.extend(std::iter::repeat(16u8).take(64));
    jpeg.extend_from_slice(&((dqt.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&dqt);

    jpeg.extend_from_slice(&[0xFF, 0xC0]);
    let mut sof = vec![8u8]; // precisión
    sof.extend_from_slice(&32u16.to_be_bytes()); // alto
    sof.extend_from_slice(&32u16.to_be_bytes()); // ancho
    sof.push(1); // componentes
    sof.extend_from_slice(&[1, 0x11, 0]); // id, muestreo, tabla de cuantización
    jpeg.extend_from_slice(&((sof.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&sof);

    jpeg.extend_from_slice(&[0xFF, 0xDA]);
    let sos = [1u8, 1, 0x00, 0, 63, 0];
    jpeg.extend_from_slice(&((sos.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&sos);

    jpeg.extend_from_slice(&[0x00, 0xFF, 0xD9]);
    jpeg
}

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
                serde_json::to_vec(&track_json(&base_for_responder)).expect("track json"),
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
            "/stream/track.flac" => (200, "audio/flac", flac.to_vec()),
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
}

/// Una entrega completa de Qobuz con letra sincronizada resuelta (sembrada en
/// la caché por identidad, sin red) y la política de sidecars indicada.
async fn deliver_with_synced_lyrics(artifact_policy: ArtifactPolicy) -> EmbeddedDelivery {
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

    let output_dir = TempDir::new().expect("output dir");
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
