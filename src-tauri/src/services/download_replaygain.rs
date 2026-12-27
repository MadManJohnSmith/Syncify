//! ReplayGain de las descargas (#782).
//!
//! Gobernado por `audio_processing_settings.replay_gain_mode` (`off`, `track`,
//! `album`, `both`) y `target_loudness_lufs`. Se mide con ffmpeg EBU R128.
//!
//! * En el **fichero**, las ganancias se refieren al objetivo del usuario, que se
//!   anota en `REPLAYGAIN_REFERENCE_LOUDNESS`.
//! * En la **BD** se guardan referidas a -18 LUFS, que es lo que asume el
//!   reproductor.
//!
//! La ganancia de pista se escribe antes del gate de entrega. La de álbum se
//! calcula al completar cada descarga sobre las pistas del álbum ya descargadas
//! por Syncify, y reescribe sus ficheros. Ningún fallo aquí falla la descarga:
//! queda en el log y el audio intacto.

use crate::download::audio_inspector::calculate_loudness_ebur128_async;
use crate::services::enriched_file_tags::{
    persist_file_fingerprint, replace_atomically_checking, FileFingerprint,
};
use crate::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};
use crate::services::repair_guardrail::{
    compute_bytes_sha256, extract_audio_content_hash_from_bytes,
};
use crate::services::tag_writer::{apply_flac_tags_with_options, FlacMetadata, TagWriteOptions};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tracing::{debug, warn};

/// Referencia de ReplayGain 2.0, la que usan la BD y el reproductor.
const DB_REFERENCE_LUFS: f64 = -18.0;
/// Por debajo de la puerta absoluta de EBU R128 no hay nada que normalizar.
const SILENCE_LUFS: f64 = -70.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Settings {
    track: bool,
    album: bool,
    target_lufs: f64,
}

#[derive(Debug, Clone, Copy)]
struct Measurement {
    lufs: f64,
    peak: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Gains {
    track: Option<Measurement>,
    album: Option<Measurement>,
}

async fn load_settings(db: &SqlitePool) -> Option<Settings> {
    let row: Result<Option<(String, f64)>, _> = sqlx::query_as(
        "SELECT replay_gain_mode, target_loudness_lufs FROM audio_processing_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await;
    let (mode, target) = match row {
        Ok(row) => row?,
        Err(error) => {
            warn!(%error, "Could not read the ReplayGain settings");
            return None;
        }
    };
    let (track, album) = match mode.trim().to_ascii_lowercase().as_str() {
        "track" => (true, false),
        "album" => (false, true),
        // `smart` es el nombre antiguo de «ambos».
        "both" | "smart" => (true, true),
        _ => return None,
    };
    Some(Settings {
        track,
        album,
        target_lufs: target,
    })
}

/// Mediciones de este proceso: la ganancia de álbum las reutiliza en vez de
/// volver a decodificar el álbum entero con cada pista. Reetiquetar no cambia
/// el audio y una descarga nueva sobrescribe su entrada.
fn measurements() -> &'static Mutex<HashMap<PathBuf, Measurement>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Measurement>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

async fn measure(path: &Path) -> Option<Measurement> {
    let analysis = match calculate_loudness_ebur128_async(path, Some(DB_REFERENCE_LUFS)).await {
        Ok(analysis) => analysis,
        Err(error) => {
            warn!(?path, %error, "ReplayGain analysis failed");
            return None;
        }
    };
    if !analysis.integrated_lufs.is_finite() || analysis.integrated_lufs <= SILENCE_LUFS {
        debug!(?path, "ReplayGain skipped: nothing audible to measure");
        return None;
    }
    let measurement = Measurement {
        lufs: analysis.integrated_lufs,
        peak: analysis.track_peak.clamp(0.0, 1.0),
    };
    measurements()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_path_buf(), measurement);
    Some(measurement)
}

fn cached(path: &Path) -> Option<Measurement> {
    measurements()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(path)
        .copied()
}

fn gain(measurement: Measurement, reference: f64) -> String {
    format!("{:+.2} dB", reference - measurement.lufs)
}

fn peak(measurement: Measurement) -> String {
    format!("{:.6}", measurement.peak)
}

/// Media de energía de las pistas; el pico es el mayor.
fn album_measurement(tracks: &[Measurement]) -> Option<Measurement> {
    if tracks.is_empty() {
        return None;
    }
    let mean_power = tracks
        .iter()
        .map(|t| 10.0_f64.powf(t.lufs / 10.0))
        .sum::<f64>()
        / tracks.len() as f64;
    Some(Measurement {
        lufs: 10.0 * mean_power.log10(),
        peak: tracks.iter().map(|t| t.peak).fold(0.0, f64::max),
    })
}

#[derive(Clone, Copy)]
enum Container {
    Flac,
    Mp4,
    Mp3,
}

fn container_of(path: &Path) -> Option<Container> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("flac") => Some(Container::Flac),
        Some("m4a") | Some("mp4") => Some(Container::Mp4),
        Some("mp3") => Some(Container::Mp3),
        _ => None,
    }
}

/// Hash de los frames MPEG: sin la cabecera ID3v2 ni la cola ID3v1, que son lo
/// que cambia al etiquetar.
fn mp3_audio_hash(bytes: &[u8]) -> Result<String, String> {
    let mut start = 0;
    if bytes.len() > 10 && bytes.starts_with(b"ID3") {
        let size = bytes[6..10]
            .iter()
            .fold(0usize, |acc, b| (acc << 7) | usize::from(b & 0x7F));
        let footer = if bytes[5] & 0x10 != 0 { 10 } else { 0 };
        start = 10 + size + footer;
    }
    // El relleno entre la etiqueta y el primer frame no es audio.
    while bytes.get(start) == Some(&0) {
        start += 1;
    }
    let mut end = bytes.len();
    if end >= start + 128 && bytes[end - 128..].starts_with(b"TAG") {
        end -= 128;
    }
    bytes
        .get(start..end)
        .filter(|audio| !audio.is_empty())
        .map(compute_bytes_sha256)
        .ok_or_else(|| "MP3 file has no audio payload".to_string())
}

fn write_mp3(path: &Path, frames: &[(&str, String)]) -> Result<(), String> {
    use id3::TagLike;
    let mut tag = match id3::Tag::read_from_path(path) {
        Ok(tag) => tag,
        Err(error) if matches!(error.kind, id3::ErrorKind::NoTag) => id3::Tag::new(),
        Err(error) => return Err(format!("Failed to read ID3 tags from {path:?}: {error}")),
    };
    for (description, value) in frames {
        tag.add_frame(id3::frame::ExtendedText {
            description: (*description).to_string(),
            value: value.clone(),
        });
    }
    tag.write_to_path(path, id3::Version::Id3v23)
        .map_err(|e| format!("Failed to write ID3 tags to {path:?}: {e}"))
}

/// Escribe las ganancias en el fichero, referidas a `target_lufs`.
fn write_tags(path: &Path, gains: Gains, target_lufs: f64) -> Result<FileFingerprint, String> {
    #[cfg(test)]
    record_tag_write(path);

    let Some(container) = container_of(path) else {
        return Err(format!("ReplayGain is not supported for {path:?}"));
    };
    let track_gain = gains.track.map(|m| gain(m, target_lufs));
    let track_peak = gains.track.map(peak);
    let album_gain = gains.album.map(|m| gain(m, target_lufs));
    let album_peak = gains.album.map(peak);
    let reference = format!("{target_lufs:.2} LUFS");

    match container {
        Container::Flac => {
            let meta = FlacMetadata {
                replaygain_track_gain: track_gain,
                replaygain_track_peak: track_peak,
                replaygain_album_gain: album_gain,
                replaygain_album_peak: album_peak,
                replaygain_reference_loudness: Some(reference),
                ..Default::default()
            };
            let options = TagWriteOptions {
                preserve_custom_tags: true,
            };
            replace_atomically_checking(path, extract_audio_content_hash_from_bytes, |tmp| {
                apply_flac_tags_with_options(tmp, &meta, &options)
            })
        }
        Container::Mp4 => {
            let meta = Mp4Metadata {
                replaygain_track_gain: track_gain,
                replaygain_track_peak: track_peak,
                replaygain_album_gain: album_gain,
                replaygain_album_peak: album_peak,
                replaygain_reference_loudness: Some(reference),
                ..Default::default()
            };
            replace_atomically_checking(path, extract_audio_content_hash_from_bytes, |tmp| {
                apply_and_verify_mp4_tags(tmp, &meta).map(|_| ())
            })
        }
        Container::Mp3 => {
            let mut frames = vec![("REPLAYGAIN_REFERENCE_LOUDNESS", reference)];
            for (description, value) in [
                ("REPLAYGAIN_TRACK_GAIN", track_gain),
                ("REPLAYGAIN_TRACK_PEAK", track_peak),
                ("REPLAYGAIN_ALBUM_GAIN", album_gain),
                ("REPLAYGAIN_ALBUM_PEAK", album_peak),
            ] {
                if let Some(value) = value {
                    frames.push((description, value));
                }
            }
            replace_atomically_checking(path, mp3_audio_hash, |tmp| write_mp3(tmp, &frames))
        }
    }
}

async fn write_tags_blocking(
    path: &Path,
    gains: Gains,
    target_lufs: f64,
) -> Result<FileFingerprint, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || write_tags(&path, gains, target_lufs))
        .await
        .map_err(|e| format!("ReplayGain write task failed: {e}"))?
}

async fn persist_track(db: &SqlitePool, track_id: i64, m: Measurement) {
    let result = sqlx::query(
        "UPDATE tracks SET loudness = ?, replaygain_track_gain = ?, replaygain_track_peak = ?
         WHERE id = ?",
    )
    .bind(m.lufs)
    .bind(gain(m, DB_REFERENCE_LUFS))
    .bind(peak(m))
    .bind(track_id)
    .execute(db)
    .await;
    if let Err(error) = result {
        warn!(track_id, %error, "Could not persist the track ReplayGain");
    }
}

/// Ganancia de pista de una descarga recién terminada. Devuelve `true` si
/// reescribió el fichero.
pub async fn apply_to_new_download(db: &SqlitePool, track_id: i64, path: &Path) -> bool {
    let Some(settings) = load_settings(db).await else {
        return false;
    };
    let Some(measurement) = measure(path).await else {
        return false;
    };
    persist_track(db, track_id, measurement).await;
    if !settings.track {
        return false;
    }
    let gains = Gains {
        track: Some(measurement),
        album: None,
    };
    match write_tags_blocking(path, gains, settings.target_lufs).await {
        Ok(_) => true,
        Err(error) => {
            warn!(track_id, %error, "Could not write the track ReplayGain");
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AlbumLockKey {
    Album(i64),
    Track(i64),
}

fn album_lock(key: AlbumLockKey) -> Arc<tokio::sync::Mutex<()>> {
    static ALBUM_LOCKS: OnceLock<Mutex<HashMap<AlbumLockKey, Weak<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let mut locks = ALBUM_LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }
    if locks.len() > 256 {
        locks.retain(|_, v| v.strong_count() > 0);
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

#[derive(Debug, Clone, PartialEq)]
struct AlbumPassSignature {
    files: Vec<(i64, i64, PathBuf)>,
    settings: Settings,
    album_gain: String,
    album_peak: String,
}

fn completed_album_passes() -> &'static Mutex<HashMap<AlbumLockKey, AlbumPassSignature>> {
    static COMPLETED: OnceLock<Mutex<HashMap<AlbumLockKey, AlbumPassSignature>>> = OnceLock::new();
    COMPLETED.get_or_init(Default::default)
}

async fn has_active_album_queue_items(
    db: &SqlitePool,
    key: AlbumLockKey,
) -> Result<bool, sqlx::Error> {
    match key {
        AlbumLockKey::Album(album_id) => {
            sqlx::query_scalar(
                "SELECT EXISTS(
                     SELECT 1
                     FROM download_queue dq
                     JOIN tracks t ON t.id = dq.track_id
                     WHERE t.album_id = ?
                       AND dq.status IN ('queued', 'downloading')
                 )",
            )
            .bind(album_id)
            .fetch_one(db)
            .await
        }
        AlbumLockKey::Track(track_id) => {
            sqlx::query_scalar(
                "SELECT EXISTS(
                     SELECT 1
                     FROM download_queue
                     WHERE track_id = ?
                       AND status IN ('queued', 'downloading')
                 )",
            )
            .bind(track_id)
            .fetch_one(db)
            .await
        }
    }
}

/// Recalcula la ganancia de álbum con las pistas descargadas del álbum de
/// `track_id` y la escribe en todas una vez que no quedan pistas hermanas
/// `queued` o `downloading`. Se llama con la descarga ya en el ledger o al
/// cerrar en estado terminal una pista hermana.
pub async fn refresh_album_gain(db: &SqlitePool, track_id: i64) {
    let Some(settings) = load_settings(db).await else {
        return;
    };
    if !settings.album {
        return;
    }
    let album_row: Result<Option<(Option<i64>,)>, _> =
        sqlx::query_as("SELECT album_id FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_optional(db)
            .await;
    let lock_key = match album_row {
        Ok(Some((Some(album_id),))) => AlbumLockKey::Album(album_id),
        Ok(Some((None,))) => AlbumLockKey::Track(track_id),
        Ok(None) => return,
        Err(error) => {
            warn!(track_id, %error, "Could not resolve album for ReplayGain");
            return;
        }
    };

    // Lock por álbum antes de comprobar la cola: dos pistas finales del mismo
    // álbum no pueden saltarse ni duplicar la pasada, y álbumes distintos no se
    // bloquean entre sí.
    let pass_lock = album_lock(lock_key);
    let _pass = pass_lock.lock().await;

    match has_active_album_queue_items(db, lock_key).await {
        Ok(true) => {
            debug!(
                track_id,
                ?lock_key,
                "Deferring album ReplayGain pass until album queue settles"
            );
            return;
        }
        Ok(false) => {}
        Err(error) => {
            warn!(
                track_id,
                %error,
                "Could not check active album queue items for ReplayGain"
            );
            return;
        }
    }

    // Una pista sin álbum es su propio álbum.
    let rows: Result<Vec<(i64, i64, String)>, _> = sqlx::query_as(
        "SELECT d.id, d.track_id, d.file_path
         FROM tracks origin
         JOIN tracks t ON t.id = origin.id OR t.album_id = origin.album_id
         JOIN downloads d ON d.track_id = t.id
         WHERE origin.id = ? AND d.file_path IS NOT NULL AND TRIM(d.file_path) != ''
           AND LOWER(COALESCE(d.effective_service, '')) != 'local'
         ORDER BY d.id DESC",
    )
    .bind(track_id)
    .fetch_all(db)
    .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            warn!(track_id, %error, "Could not list the album for ReplayGain");
            return;
        }
    };

    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for (download_id, id, file_path) in rows {
        let path = PathBuf::from(file_path);
        if !seen.insert(id) || !path.is_file() {
            continue;
        }
        let measurement = match cached(&path) {
            Some(measurement) => measurement,
            None => match measure(&path).await {
                Some(measurement) => {
                    persist_track(db, id, measurement).await;
                    measurement
                }
                None => continue,
            },
        };
        files.push((download_id, id, path, measurement));
    }

    let values: Vec<Measurement> = files.iter().map(|(_, _, _, m)| *m).collect();
    let Some(album) = album_measurement(&values) else {
        return;
    };

    let mut sig_files: Vec<(i64, i64, PathBuf)> = files
        .iter()
        .map(|(download_id, id, path, _)| (*id, *download_id, path.clone()))
        .collect();
    sig_files.sort();
    let signature = AlbumPassSignature {
        files: sig_files,
        settings,
        album_gain: gain(album, settings.target_lufs),
        album_peak: peak(album),
    };
    {
        let completed = completed_album_passes()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if completed.get(&lock_key) == Some(&signature) {
            debug!(
                track_id,
                ?lock_key,
                "Skipping duplicate album ReplayGain pass already written for settled album"
            );
            return;
        }
    }

    let mut all_succeeded = true;
    for (download_id, id, path, measurement) in files {
        let persisted = sqlx::query(
            "UPDATE tracks SET replaygain_album_gain = ?, replaygain_album_peak = ? WHERE id = ?",
        )
        .bind(gain(album, DB_REFERENCE_LUFS))
        .bind(peak(album))
        .bind(id)
        .execute(db)
        .await;
        if let Err(error) = persisted {
            warn!(track_id = id, %error, "Could not persist the album ReplayGain");
        }
        let gains = Gains {
            track: settings.track.then_some(measurement),
            album: Some(album),
        };
        match write_tags_blocking(&path, gains, settings.target_lufs).await {
            Ok(fingerprint) => persist_file_fingerprint(db, download_id, &fingerprint).await,
            Err(error) => {
                all_succeeded = false;
                warn!(track_id = id, %error, "Could not write the album ReplayGain");
            }
        }
    }

    if all_succeeded {
        completed_album_passes()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(lock_key, signature);
    }
}

#[cfg(test)]
pub(crate) fn seed_measurement_for_test(path: &Path, lufs: f64, peak: f64) {
    measurements()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_path_buf(), Measurement { lufs, peak });
}

#[cfg(test)]
fn tag_write_counts() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static COUNTS: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

#[cfg(test)]
fn record_tag_write(path: &Path) {
    *tag_write_counts()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(path.to_path_buf())
        .or_insert(0) += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_ganancia_de_album_promedia_energia_y_toma_el_pico_mayor() {
        let album = album_measurement(&[
            Measurement {
                lufs: -10.0,
                peak: 0.5,
            },
            Measurement {
                lufs: -20.0,
                peak: 0.9,
            },
        ])
        .expect("two tracks");
        assert!((album.lufs - -12.596).abs() < 0.001, "{}", album.lufs);
        assert_eq!(album.peak, 0.9);
    }

    #[test]
    fn el_hash_mp3_ignora_las_etiquetas() {
        let audio = [0xFF, 0xFB, 0x90, 0x00, 1, 2, 3];
        let mut tagged = b"ID3\x03\x00\x00\x00\x00\x00\x04abcd".to_vec();
        tagged.extend_from_slice(&audio);
        tagged.extend_from_slice(b"TAG");
        tagged.extend_from_slice(&[0u8; 125]);
        assert_eq!(mp3_audio_hash(&tagged), mp3_audio_hash(&audio));
    }

    async fn setup_replaygain_test_db(mode: &str, target_lufs: f64) -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite");
        sqlx::query(
            "CREATE TABLE audio_processing_settings (
                id INTEGER PRIMARY KEY,
                replay_gain_mode TEXT NOT NULL,
                target_loudness_lufs REAL NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO audio_processing_settings (id, replay_gain_mode, target_loudness_lufs)
             VALUES (1, ?, ?)",
        )
        .bind(mode)
        .bind(target_lufs)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "CREATE TABLE tracks (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                album_id INTEGER,
                loudness REAL,
                replaygain_track_gain TEXT,
                replaygain_track_peak TEXT,
                replaygain_album_gain TEXT,
                replaygain_album_peak TEXT
            )",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "CREATE TABLE download_queue (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL,
                status TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "CREATE TABLE downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL,
                file_path TEXT,
                effective_service TEXT,
                file_size_bytes INTEGER,
                file_hash TEXT
            )",
        )
        .execute(&pool)
        .await
        .unwrap();

        pool
    }

    fn write_test_mp3(dir: &Path, name: &str, seed_byte: u8) -> PathBuf {
        let path = dir.join(name);
        let audio = [0xFFu8, 0xFB, 0x90, 0x00, seed_byte, 1, 2, 3, 4];
        std::fs::write(&path, audio).unwrap();
        path
    }

    fn seed_measurement(path: &Path, lufs: f64, peak: f64) {
        measurements()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.to_path_buf(), Measurement { lufs, peak });
    }

    fn write_count_for(path: &Path) -> usize {
        tag_write_counts()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
            .copied()
            .unwrap_or(0)
    }

    fn total_write_count(paths: &[PathBuf]) -> usize {
        paths.iter().map(|p| write_count_for(p)).sum()
    }

    #[tokio::test]
    async fn sequential_album_completions_defer_retagging_until_final_track() {
        let db = setup_replaygain_test_db("both", -14.0).await;
        let dir = tempfile::TempDir::new().unwrap();
        let album_id = 10_001i64;
        let track_count = 5i64;
        let mut paths = Vec::new();

        for i in 1..=track_count {
            let track_id = album_id * 10 + i;
            sqlx::query("INSERT INTO tracks (id, title, album_id) VALUES (?, ?, ?)")
                .bind(track_id)
                .bind(format!("Track {i}"))
                .bind(album_id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (?, 'queued')")
                .bind(track_id)
                .execute(&db)
                .await
                .unwrap();
        }

        for i in 1..=track_count {
            let track_id = album_id * 10 + i;
            let path = write_test_mp3(dir.path(), &format!("track_{i}.mp3"), i as u8);
            seed_measurement(&path, -12.0 - i as f64, 0.5 + 0.05 * i as f64);
            let initial_bytes = std::fs::read(&path).unwrap();
            let initial_hash = compute_bytes_sha256(&initial_bytes);

            sqlx::query(
                "INSERT INTO downloads (track_id, file_path, effective_service, file_size_bytes, file_hash)
                 VALUES (?, ?, 'qobuz', ?, ?)",
            )
            .bind(track_id)
            .bind(path.to_string_lossy().to_string())
            .bind(initial_bytes.len() as i64)
            .bind(&initial_hash)
            .execute(&db)
            .await
            .unwrap();

            sqlx::query("UPDATE download_queue SET status = 'complete' WHERE track_id = ?")
                .bind(track_id)
                .execute(&db)
                .await
                .unwrap();

            paths.push(path);
            refresh_album_gain(&db, track_id).await;

            if i < track_count {
                assert_eq!(
                    total_write_count(&paths),
                    0,
                    "no intermediate album rewrites should occur while siblings remain queued (track {i})"
                );
                let db_gain: Option<String> =
                    sqlx::query_scalar("SELECT replaygain_album_gain FROM tracks WHERE id = ?")
                        .bind(track_id)
                        .fetch_one(&db)
                        .await
                        .unwrap();
                assert!(db_gain.is_none());
            }
        }

        // Final track settles the album: exactly K rewrites (1 per track), not K*(K+1)/2.
        assert_eq!(total_write_count(&paths), track_count as usize);
        for (idx, path) in paths.iter().enumerate() {
            assert_eq!(write_count_for(path), 1, "track {} rewritten once", idx + 1);
            let track_id = album_id * 10 + (idx as i64 + 1);
            let (album_gain, album_peak): (Option<String>, Option<String>) = sqlx::query_as(
                "SELECT replaygain_album_gain, replaygain_album_peak FROM tracks WHERE id = ?",
            )
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
            assert!(album_gain.is_some());
            assert_eq!(album_peak.as_deref(), Some("0.750000"));

            // Ledger size & SHA-256 must match the rewritten file on disk.
            let disk_bytes = std::fs::read(path).unwrap();
            let (db_size, db_hash): (i64, String) = sqlx::query_as(
                "SELECT file_size_bytes, file_hash FROM downloads WHERE track_id = ?",
            )
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
            assert_eq!(db_size, disk_bytes.len() as i64);
            assert_eq!(db_hash, compute_bytes_sha256(&disk_bytes));
        }
    }

    #[tokio::test]
    async fn terminal_non_complete_final_track_settles_album_for_downloaded_siblings() {
        for (case_idx, terminal_status) in [
            "failed",
            "cancelled",
            "not_found",
            "rejected_quality",
            "requires_auth",
        ]
        .into_iter()
        .enumerate()
        {
            let db = setup_replaygain_test_db("album", -18.0).await;
            let dir = tempfile::TempDir::new().unwrap();
            let album_id = 20_000 + case_idx as i64;
            let mut downloaded_paths = Vec::new();

            for i in 1..=3i64 {
                let track_id = album_id * 10 + i;
                sqlx::query("INSERT INTO tracks (id, title, album_id) VALUES (?, ?, ?)")
                    .bind(track_id)
                    .bind(format!("Track {i}"))
                    .bind(album_id)
                    .execute(&db)
                    .await
                    .unwrap();
                let status = if i < 3 { "complete" } else { "downloading" };
                sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (?, ?)")
                    .bind(track_id)
                    .bind(status)
                    .execute(&db)
                    .await
                    .unwrap();

                if i < 3 {
                    let path = write_test_mp3(dir.path(), &format!("t{i}.mp3"), i as u8);
                    seed_measurement(&path, -14.0, 0.8);
                    sqlx::query(
                        "INSERT INTO downloads (track_id, file_path, effective_service, file_size_bytes, file_hash)
                         VALUES (?, ?, 'tidal', 9, 'oldhash')",
                    )
                    .bind(track_id)
                    .bind(path.to_string_lossy().to_string())
                    .execute(&db)
                    .await
                    .unwrap();
                    downloaded_paths.push(path);
                }
            }

            // While track 3 is still downloading, tracks 1 & 2 defer retagging.
            refresh_album_gain(&db, album_id * 10 + 2).await;
            assert_eq!(total_write_count(&downloaded_paths), 0);

            // Track 3 transitions to a terminal non-complete state.
            let final_track_id = album_id * 10 + 3;
            sqlx::query("UPDATE download_queue SET status = ? WHERE track_id = ?")
                .bind(terminal_status)
                .bind(final_track_id)
                .execute(&db)
                .await
                .unwrap();

            refresh_album_gain(&db, final_track_id).await;
            assert_eq!(
                total_write_count(&downloaded_paths),
                2,
                "terminal status '{terminal_status}' must settle album ReplayGain for downloaded siblings"
            );
            for i in 1..=2i64 {
                let gain_val: Option<String> =
                    sqlx::query_scalar("SELECT replaygain_album_gain FROM tracks WHERE id = ?")
                        .bind(album_id * 10 + i)
                        .fetch_one(&db)
                        .await
                        .unwrap();
                assert_eq!(gain_val.as_deref(), Some("-4.00 dB"));
            }
        }
    }

    #[tokio::test]
    async fn different_albums_use_independent_locks_without_blocking() {
        let db = setup_replaygain_test_db("album", -18.0).await;
        let dir = tempfile::TempDir::new().unwrap();
        let album_a = 30_001i64;
        let album_b = 30_002i64;
        let track_b = album_b * 10 + 1;

        sqlx::query("INSERT INTO tracks (id, title, album_id) VALUES (?, 'B1', ?)")
            .bind(track_b)
            .bind(album_b)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (?, 'complete')")
            .bind(track_b)
            .execute(&db)
            .await
            .unwrap();
        let path_b = write_test_mp3(dir.path(), "b1.mp3", 9);
        seed_measurement(&path_b, -15.0, 0.7);
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, effective_service, file_size_bytes, file_hash)
             VALUES (?, ?, 'qobuz', 9, 'hashb')",
        )
        .bind(track_b)
        .bind(path_b.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();

        // Hold Album A's lock across Album B's entire refresh_album_gain call.
        let lock_a = album_lock(AlbumLockKey::Album(album_a));
        let _guard_a = lock_a.lock().await;

        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            refresh_album_gain(&db, track_b),
        )
        .await
        .expect("Album B must not block on Album A's lock");

        assert_eq!(write_count_for(&path_b), 1);
    }

    #[tokio::test]
    async fn concurrent_final_tracks_of_same_album_do_not_skip_or_duplicate_pass() {
        let db = setup_replaygain_test_db("album", -18.0).await;
        let dir = tempfile::TempDir::new().unwrap();
        let album_id = 40_001i64;
        let mut paths = Vec::new();

        for i in 1..=4i64 {
            let track_id = album_id * 10 + i;
            sqlx::query("INSERT INTO tracks (id, title, album_id) VALUES (?, ?, ?)")
                .bind(track_id)
                .bind(format!("Track {i}"))
                .bind(album_id)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (?, 'complete')")
                .bind(track_id)
                .execute(&db)
                .await
                .unwrap();
            let path = write_test_mp3(dir.path(), &format!("c{i}.mp3"), i as u8);
            seed_measurement(&path, -16.0, 0.6);
            sqlx::query(
                "INSERT INTO downloads (track_id, file_path, effective_service, file_size_bytes, file_hash)
                 VALUES (?, ?, 'qobuz', 9, 'hash')",
            )
            .bind(track_id)
            .bind(path.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
            paths.push(path);
        }

        // Two final tracks of the same album finish simultaneously.
        tokio::join!(
            refresh_album_gain(&db, album_id * 10 + 3),
            refresh_album_gain(&db, album_id * 10 + 4),
        );

        assert_eq!(
            total_write_count(&paths),
            4,
            "concurrent final tracks must write album tags once per track without duplicating"
        );
    }
}
