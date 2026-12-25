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

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::delivery_review;
use syncify_tauri_lib::services::animated_cover::set_cached_animated_cover_bytes;
use syncify_tauri_lib::services::musicbrainz::{
    set_cached_musicbrainz_recording, MusicBrainzClient, MusicBrainzRecording,
};
use syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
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
// FLAC válido y decodificable, construido en memoria
// ============================================================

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

fn track_json(base: &str, id: i64) -> serde_json::Value {
    let bad_album = if BAD_ON_CATALOG_ALBUM.load(std::sync::atomic::Ordering::SeqCst) {
        ALBUM
    } else {
        BAD_ALBUM
    };
    let (isrc, album, album_id) = if id == GOOD_ID {
        (ISRC, ALBUM, "9001")
    } else {
        (BAD_ISRC, bad_album, "9002")
    };
    serde_json::json!({
        "id": id,
        "title": TITLE,
        "duration": DURATION_SECS,
        "isrc": isrc,
        "track_number": 1,
        "media_number": 1,
        "maximum_bit_depth": 16,
        "maximum_sampling_rate": 44.1,
        "performer": {"name": ARTIST},
        "album": {
            "id": album_id,
            "title": album,
            "release_type": "album",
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
    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
        .process_download_claimed(queue_id, track_id, TITLE, ARTIST)
        .await;
    BAD_ON_CATALOG_ALBUM.store(false, std::sync::atomic::Ordering::SeqCst);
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

    let (pool, _output_dir, _mock, track_id, queue_id) = run_edition_variant_row().await;
    let review = delivery_review::list_pending(&pool)
        .await
        .expect("reviews")
        .pop()
        .expect("one review");

    delivery_review::reject(&pool, review.id)
        .await
        .expect("reject");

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
