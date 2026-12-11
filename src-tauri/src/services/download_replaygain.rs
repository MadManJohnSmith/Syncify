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
use crate::services::enriched_file_tags::{refresh_file_fingerprint, replace_atomically_checking};
use crate::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};
use crate::services::repair_guardrail::{
    compute_bytes_sha256, extract_audio_content_hash_from_bytes,
};
use crate::services::tag_writer::{apply_flac_tags_with_options, FlacMetadata, TagWriteOptions};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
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
fn write_tags(path: &Path, gains: Gains, target_lufs: f64) -> Result<(), String> {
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

async fn write_tags_blocking(path: &Path, gains: Gains, target_lufs: f64) -> Result<(), String> {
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
        Ok(()) => true,
        Err(error) => {
            warn!(track_id, %error, "Could not write the track ReplayGain");
            false
        }
    }
}

/// Recalcula la ganancia de álbum con las pistas descargadas del álbum de
/// `track_id` y la escribe en todas. Se llama con la descarga ya en el ledger.
pub async fn refresh_album_gain(db: &SqlitePool, track_id: i64) {
    let Some(settings) = load_settings(db).await else {
        return;
    };
    if !settings.album {
        return;
    }
    // Dos descargas del mismo álbum pueden acabar a la vez.
    static ALBUM_PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _pass = ALBUM_PASS.lock().await;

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
            Ok(()) => refresh_file_fingerprint(db, download_id, &path).await,
            Err(error) => warn!(track_id = id, %error, "Could not write the album ReplayGain"),
        }
    }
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
}
