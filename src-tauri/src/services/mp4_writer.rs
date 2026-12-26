//! MP4 / M4A Metadata Tag Writer and Verifier for `src-tauri` using `mp4ameta`.
//! Applies standard iTunes-compatible metadata atoms (`©nam`, `©ART`, `aART`, `©alb`, `©day`, `trkn`, `disk`, `covr`, `©lyr`, etc.)
//! and performs post-write verification to ensure tags are physically present in the file.

use crate::services::tag_writer::join_multi_value;
use mp4ameta::{Data, Fourcc, FreeformIdent, Tag};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};

/// Metadata DTO for MP4/M4A audio containers
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mp4Metadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub performer: Option<String>,
    /// Cadena de créditos del proveedor (`Nombre, Rol - Nombre, Rol`, #857).
    /// Se reparte por rol en átomos libres de iTunes (`PRODUCER`, `MIXER`,
    /// `ENGINEER`, …) igual que el FLAC lo hace en comentarios Vorbis.
    pub credits: Option<String>,
    pub genre: Option<String>,
    pub release_year: Option<String>,
    pub release_date: Option<String>,
    pub original_date: Option<String>,
    pub track_number: u32,
    pub track_total: u32,
    pub disc_number: u32,
    pub disc_total: u32,
    pub total_discs: Option<u32>,
    pub disc_track_total: Option<u32>,
    pub isrc: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub barcode: Option<String>,
    pub release_country: Option<String>,
    pub language: Option<String>,
    pub copyright: Option<String>,
    pub bpm: Option<u32>,
    pub initial_key: Option<String>,
    pub comment: Option<String>,
    pub lyrics: Option<String>,
    pub cover_data: Option<Vec<u8>>,
    pub cover_mime: Option<String>,
    pub musicbrainz_track_id: Option<String>,
    pub musicbrainz_artist_id: Option<String>,
    pub musicbrainz_album_id: Option<String>,
    pub musicbrainz_albumartist_id: Option<String>,
    pub musicbrainz_release_group_id: Option<String>,
    pub musicbrainz_work_id: Option<String>,
    pub acoustid_id: Option<String>,
    pub acoustid_fingerprint: Option<String>,
    pub replaygain_track_gain: Option<String>,
    pub replaygain_track_peak: Option<String>,
    pub replaygain_album_gain: Option<String>,
    pub replaygain_album_peak: Option<String>,
    pub replaygain_reference_loudness: Option<String>,
    pub r128_track_gain: Option<String>,
    pub itunnorm: Option<String>,
    pub itunsmpb: Option<String>,
    pub audio_source: Option<String>,
    pub explicit: Option<bool>,
    pub compilation: Option<bool>,
    pub grouping: Option<String>,
    pub style: Option<String>,
    pub mood: Option<String>,
    pub tags: Option<String>,
    pub artist_tags: Option<Vec<String>>,
    pub media_type: Option<String>,
    /// S-07: ajuste «Multi-value separator»; `None` escribe `; `.
    pub multi_value_separator: Option<String>,
}

impl Mp4Metadata {
    /// Return the effective total tracks for the specific disc.
    /// In multidisc releases, track total must reflect the local disc track count,
    /// preferring `disc_track_total` if set, otherwise falling back to `track_total`.
    pub fn effective_track_total(&self) -> u32 {
        self.disc_track_total
            .filter(|&t| t > 0)
            .unwrap_or(self.track_total)
    }

    /// Return the effective disc total for the release.
    /// Prefers `total_discs` if set, otherwise falling back to `disc_total`.
    pub fn effective_disc_total(&self) -> u32 {
        self.total_discs
            .filter(|&d| d > 0)
            .unwrap_or(self.disc_total)
    }
}

/// Calculates Apple SoundCheck iTunNORM comment string from track gain (dB), track peak (linear),
/// and optional album gain / peak.
/// Format is: 10 8-digit uppercase hex values separated by spaces, preceded by a space.
pub fn calculate_itunnorm(
    track_gain_db: f64,
    track_peak: f64,
    album_gain_db: Option<f64>,
    album_peak: Option<f64>,
) -> String {
    let track_sc = (1000.0 * 10.0_f64.powf(-track_gain_db / 10.0))
        .round()
        .clamp(1.0, 65535.0) as u32;
    let album_gain = album_gain_db.unwrap_or(track_gain_db);
    let album_sc = (1000.0 * 10.0_f64.powf(-album_gain / 10.0))
        .round()
        .clamp(1.0, 65535.0) as u32;
    let track_peak_sc = (track_peak * 32768.0).round().clamp(0.0, 65535.0) as u32;
    let album_peak_sc = (album_peak.unwrap_or(track_peak) * 32768.0)
        .round()
        .clamp(0.0, 65535.0) as u32;

    format!(
        " {:08X} {:08X} {:08X} {:08X} {:08X} {:08X} {:08X} {:08X} {:08X} {:08X}",
        track_sc,
        track_sc,
        album_sc,
        album_sc,
        track_peak_sc,
        track_peak_sc,
        album_peak_sc,
        album_peak_sc,
        track_sc,
        track_sc,
    )
}

/// Parses gain string (e.g. "-6.50 dB" or "-6.50") into f64.
pub fn parse_gain_db(s: &str) -> Option<f64> {
    let clean = s.trim().trim_end_matches("dB").trim();
    clean.parse::<f64>().ok()
}

/// Parses peak string (e.g. "0.988220") into f64.
pub fn parse_peak_linear(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// Verification report after writing MP4/M4A tags
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Mp4TagVerification {
    pub file_exists: bool,
    pub tags_match: bool,
    pub title_matches: bool,
    pub artist_matches: bool,
    pub album_matches: bool,
    pub album_artist_matches: bool,
    pub track_number_matches: bool,
    pub cover_present: bool,
    pub lyrics_present: bool,
    pub isrc_present: bool,
    pub musicbrainz_present: bool,
    pub acoustid_present: bool,
    pub mismatches: Vec<(String, String, String)>,
}

/// #624: declara la duración de un MP4 fragmentado en `mvhd`/`tkhd`/`mdhd`.
///
/// Tidal entrega AAC/M4A por DASH: un init (`ftyp` + `moov`) seguido de
/// segmentos `moof`+`mdat`. En ese init `mvhd` y `mdhd` llevan duración 0 por
/// diseño, así que `mp4ameta::Tag::duration()` (y el gate D05, que lo usa)
/// leen 0.0 s aunque el audio esté completo. Esta función suma las duraciones
/// de los `trun` de cada fragmento y las escribe en las cabeceras: no remuxea,
/// no recodifica y no toca el audio. Un MP4 normal (sin `moof`) no se toca.
///
/// Devuelve la duración declarada en segundos, o `None` si el fichero no es
/// fragmentado.
pub fn declare_fragmented_mp4_duration(path: &Path) -> Result<Option<f64>, String> {
    if !file_path_has_fragments(path)? {
        return Ok(None);
    }

    let mut bytes = std::fs::read(path)
        .map_err(|e| format!("Failed to read fragmented MP4 {:?}: {}", path, e))?;

    let parsed = parse_fragmented_mp4(&bytes)?;
    let Some(parsed) = parsed else {
        return Ok(None);
    };
    let duration_secs = parsed.total_seconds();

    apply_fragmented_durations(&mut bytes, &parsed, path)?;
    std::fs::write(path, &bytes)
        .map_err(|e| format!("Failed to write declared MP4 duration to {:?}: {}", path, e))?;
    debug!(
        duration_secs,
        path = %path.display(),
        "Declared duration on fragmented MP4 delivery"
    );
    Ok(Some(duration_secs))
}

fn file_path_has_fragments(path: &Path) -> Result<bool, String> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Failed to open MP4 {:?}: {}", path, e))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("Failed to stat MP4 {:?}: {}", path, e))?
        .len();
    let mut offset: u64 = 0;
    while offset + 8 <= file_len {
        let mut header = [0u8; 8];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut header))
            .map_err(|e| format!("Failed to read MP4 box header at {offset}: {e}"))?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let fourcc = [header[4], header[5], header[6], header[7]];
        if &fourcc == b"moof" {
            return Ok(true);
        }
        let size = match size32 {
            0 => file_len - offset,
            1 => {
                let mut large = [0u8; 8];
                file.seek(SeekFrom::Start(offset + 8))
                    .and_then(|_| file.read_exact(&mut large))
                    .map_err(|e| format!("Failed to read 64-bit MP4 box size: {e}"))?;
                u64::from_be_bytes(large)
            }
            n => u64::from(n),
        };
        if size < 8 || offset.saturating_add(size) > file_len {
            return Err(format!(
                "Malformed MP4 box {:?} at offset {offset} (size {size})",
                String::from_utf8_lossy(&fourcc)
            ));
        }
        offset += size;
    }
    Ok(false)
}

/// Cabecera de una caja ISO-BMFF dentro del buffer leído.
#[derive(Debug, Clone, Copy)]
struct Mp4BoxSpan {
    fourcc: [u8; 4],
    start: usize,
    header_len: usize,
    size: usize,
}

impl Mp4BoxSpan {
    fn payload_start(&self) -> usize {
        self.start + self.header_len
    }

    fn payload_end(&self) -> usize {
        self.start + self.size
    }
}

fn read_mp4_box(bytes: &[u8], offset: usize, end: usize) -> Result<Mp4BoxSpan, String> {
    if offset + 8 > end {
        return Err(format!("Truncated MP4 box header at offset {offset}"));
    }
    let size32 = read_be_u32(bytes, offset)?;
    let fourcc = [
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ];
    let (header_len, size) = match size32 {
        0 => (8usize, end - offset),
        1 => {
            if offset + 16 > end {
                return Err(format!("Truncated 64-bit MP4 box at offset {offset}"));
            }
            (16usize, read_be_u64(bytes, offset + 8)? as usize)
        }
        n => (8usize, n as usize),
    };
    if size < header_len || offset.saturating_add(size) > end {
        return Err(format!(
            "Malformed MP4 box {:?} at offset {offset} (size {size})",
            String::from_utf8_lossy(&fourcc)
        ));
    }
    Ok(Mp4BoxSpan {
        fourcc,
        start: offset,
        header_len,
        size,
    })
}

fn mp4_children(bytes: &[u8], parent: &Mp4BoxSpan) -> Result<Vec<Mp4BoxSpan>, String> {
    let mut children = Vec::new();
    let mut offset = parent.payload_start();
    let end = parent.payload_end();
    while offset + 8 <= end {
        let child = read_mp4_box(bytes, offset, end)?;
        let next = offset + child.size;
        children.push(child);
        if next <= offset {
            return Err(format!("MP4 box at offset {offset} does not advance"));
        }
        offset = next;
    }
    Ok(children)
}

fn mp4_child(
    bytes: &[u8],
    parent: &Mp4BoxSpan,
    fourcc: &[u8; 4],
) -> Result<Option<Mp4BoxSpan>, String> {
    Ok(mp4_children(bytes, parent)?
        .into_iter()
        .find(|child| &child.fourcc == fourcc))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let chunk = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| format!("MP4 buffer ends before u32 at offset {offset}"))?;
    Ok(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
}

fn read_be_u64(bytes: &[u8], offset: usize) -> Result<u64, String> {
    let chunk = bytes
        .get(offset..offset + 8)
        .ok_or_else(|| format!("MP4 buffer ends before u64 at offset {offset}"))?;
    Ok(u64::from_be_bytes([
        chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
    ]))
}

fn write_be_u32(bytes: &mut [u8], offset: usize, value: u32) -> Result<(), String> {
    let chunk = bytes
        .get_mut(offset..offset + 4)
        .ok_or_else(|| format!("MP4 buffer ends before writable u32 at offset {offset}"))?;
    chunk.copy_from_slice(&value.to_be_bytes());
    Ok(())
}

fn write_be_u64(bytes: &mut [u8], offset: usize, value: u64) -> Result<(), String> {
    let chunk = bytes
        .get_mut(offset..offset + 8)
        .ok_or_else(|| format!("MP4 buffer ends before writable u64 at offset {offset}"))?;
    chunk.copy_from_slice(&value.to_be_bytes());
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct DurationField {
    offset: usize,
    wide: bool,
}

#[derive(Debug, Clone)]
struct FragmentedTrackTiming {
    track_id: u32,
    media_timescale: u32,
    mdhd_duration: Option<DurationField>,
    tkhd_duration: DurationField,
}

#[derive(Debug, Clone)]
struct FragmentedDurationPlan {
    tracks: Vec<FragmentedTrackTiming>,
    media_durations: std::collections::HashMap<u32, u64>,
    mvhd_timescale: u32,
    mvhd_duration: DurationField,
    mehd_duration: Option<DurationField>,
}

impl FragmentedDurationPlan {
    fn total_seconds(&self) -> f64 {
        self.media_durations
            .iter()
            .filter_map(|(track_id, duration)| {
                self.tracks
                    .iter()
                    .find(|track| track.track_id == *track_id && track.media_timescale > 0)
                    .map(|track| *duration as f64 / track.media_timescale as f64)
            })
            .fold(0.0f64, f64::max)
    }
}

fn versioned_duration_field(
    bytes: &[u8],
    atom: &Mp4BoxSpan,
    v0_offset: usize,
    v1_offset: usize,
) -> Result<DurationField, String> {
    let version = *bytes.get(atom.payload_start()).ok_or_else(|| {
        format!(
            "MP4 {:?} box is truncated",
            String::from_utf8_lossy(&atom.fourcc)
        )
    })?;
    Ok(DurationField {
        offset: atom.payload_start() + if version == 1 { v1_offset } else { v0_offset },
        wide: version == 1,
    })
}

fn parse_fragmented_mp4(bytes: &[u8]) -> Result<Option<FragmentedDurationPlan>, String> {
    let file_len = bytes.len();
    let mut moov = None;
    let mut moofs = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= file_len {
        let atom = read_mp4_box(bytes, offset, file_len)?;
        match &atom.fourcc {
            b"moov" => moov = Some(atom),
            b"moof" => moofs.push(atom),
            _ => {}
        }
        let next = offset + atom.size;
        if next <= offset {
            return Err(format!("MP4 box at offset {offset} does not advance"));
        }
        offset = next;
    }
    if moofs.is_empty() {
        return Ok(None);
    }
    let moov = moov.ok_or_else(|| "Fragmented MP4 has no moov atom".to_string())?;
    let mvhd = mp4_child(bytes, &moov, b"mvhd")?
        .ok_or_else(|| "Fragmented MP4 has no mvhd atom".to_string())?;
    let mvhd_duration = versioned_duration_field(bytes, &mvhd, 16, 24)?;
    let mvhd_timescale = read_be_u32(bytes, mvhd_duration.offset - 4)?;
    if mvhd_timescale == 0 {
        return Err("Fragmented MP4 declares mvhd timescale 0".to_string());
    }

    let mut tracks = Vec::new();
    let mut trex_defaults = std::collections::HashMap::new();
    let mut mehd_duration = None;
    for child in mp4_children(bytes, &moov)? {
        if &child.fourcc == b"trak" {
            let Some(tkhd) = mp4_child(bytes, &child, b"tkhd")? else {
                continue;
            };
            let version = *bytes
                .get(tkhd.payload_start())
                .ok_or_else(|| "tkhd atom is truncated".to_string())?;
            let track_id = read_be_u32(
                bytes,
                tkhd.payload_start() + if version == 1 { 20 } else { 12 },
            )?;
            let tkhd_duration = versioned_duration_field(bytes, &tkhd, 20, 28)?;
            let mdia = mp4_child(bytes, &child, b"mdia")?;
            let mdhd = match mdia {
                Some(mdia) => mp4_child(bytes, &mdia, b"mdhd")?,
                None => None,
            };
            let (media_timescale, mdhd_duration) = match mdhd {
                Some(mdhd) => {
                    let duration = versioned_duration_field(bytes, &mdhd, 16, 24)?;
                    (read_be_u32(bytes, duration.offset - 4)?, Some(duration))
                }
                // An init without mdia still declares its track in tkhd; the
                // movie timescale is the only available scale.
                None => (mvhd_timescale, None),
            };
            tracks.push(FragmentedTrackTiming {
                track_id,
                media_timescale,
                mdhd_duration,
                tkhd_duration,
            });
        } else if &child.fourcc == b"mvex" {
            for entry in mp4_children(bytes, &child)? {
                if &entry.fourcc == b"trex" {
                    let track_id = read_be_u32(bytes, entry.payload_start() + 4)?;
                    let default_duration = read_be_u32(bytes, entry.payload_start() + 12)?;
                    trex_defaults.insert(track_id, default_duration);
                } else if &entry.fourcc == b"mehd" {
                    let version = *bytes
                        .get(entry.payload_start())
                        .ok_or_else(|| "mehd atom is truncated".to_string())?;
                    mehd_duration = Some(DurationField {
                        offset: entry.payload_start() + 4,
                        wide: version == 1,
                    });
                }
            }
        }
    }
    if tracks.is_empty() {
        return Err("Fragmented MP4 has no track timings".to_string());
    }

    let mut media_durations: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
    for moof in &moofs {
        for traf in mp4_children(bytes, moof)? {
            if &traf.fourcc != b"traf" {
                continue;
            }
            let Some(tfhd) = mp4_child(bytes, &traf, b"tfhd")? else {
                continue;
            };
            let tfhd_flags = read_be_u32(bytes, tfhd.payload_start())?;
            let track_id = read_be_u32(bytes, tfhd.payload_start() + 4)?;
            let mut cursor = tfhd.payload_start() + 8;
            if tfhd_flags & 0x000001 != 0 {
                cursor += 8;
            }
            if tfhd_flags & 0x000002 != 0 {
                cursor += 4;
            }
            let default_duration = if tfhd_flags & 0x000008 != 0 {
                Some(read_be_u32(bytes, cursor)?)
            } else {
                trex_defaults.get(&track_id).copied()
            };
            for trun in mp4_children(bytes, &traf)? {
                if &trun.fourcc != b"trun" {
                    continue;
                }
                let flags = read_be_u32(bytes, trun.payload_start())?;
                let sample_count = read_be_u32(bytes, trun.payload_start() + 4)?;
                let mut sample_cursor = trun.payload_start() + 8;
                if flags & 0x000001 != 0 {
                    sample_cursor += 4;
                }
                if flags & 0x000004 != 0 {
                    sample_cursor += 4;
                }
                let duration_present = flags & 0x000100 != 0;
                let other_sample_fields_len = usize::from(flags & 0x000200 != 0) * 4
                    + usize::from(flags & 0x000400 != 0) * 4
                    + usize::from(flags & 0x000800 != 0) * 4;
                let mut samples_duration = 0u64;
                for _ in 0..sample_count {
                    if duration_present {
                        samples_duration += u64::from(read_be_u32(bytes, sample_cursor)?);
                    } else {
                        let duration = default_duration.ok_or_else(|| {
                            format!(
                                "Track {track_id} fragment has samples without duration or default"
                            )
                        })?;
                        samples_duration += u64::from(duration);
                    }
                    sample_cursor += usize::from(duration_present) * 4 + other_sample_fields_len;
                }
                if sample_cursor > trun.payload_end() {
                    return Err(format!(
                        "Track {track_id} trun declares {sample_count} samples beyond its box"
                    ));
                }
                *media_durations.entry(track_id).or_insert(0) += samples_duration;
            }
        }
    }
    if media_durations.values().all(|duration| *duration == 0) {
        return Err("Fragmented MP4 fragments declare no sample durations".to_string());
    }
    Ok(Some(FragmentedDurationPlan {
        tracks,
        media_durations,
        mvhd_timescale,
        mvhd_duration,
        mehd_duration,
    }))
}

fn apply_fragmented_durations(
    bytes: &mut [u8],
    plan: &FragmentedDurationPlan,
    path: &Path,
) -> Result<(), String> {
    let mut movie_duration = 0u64;
    for track in &plan.tracks {
        let Some(media_duration) = plan.media_durations.get(&track.track_id) else {
            continue;
        };
        if track.media_timescale == 0 {
            return Err(format!(
                "Track {} declares mdhd timescale 0 in {:?}",
                track.track_id, path
            ));
        }
        if let Some(field) = track.mdhd_duration {
            write_duration_field(bytes, field, *media_duration, path)?;
        }
        let track_movie_duration = (*media_duration as u128 * u128::from(plan.mvhd_timescale)
            / u128::from(track.media_timescale)) as u64;
        write_duration_field(bytes, track.tkhd_duration, track_movie_duration, path)?;
        movie_duration = movie_duration.max(track_movie_duration);
    }
    write_duration_field(bytes, plan.mvhd_duration, movie_duration, path)?;
    if let Some(mehd) = plan.mehd_duration {
        write_duration_field(bytes, mehd, movie_duration, path)?;
    }
    Ok(())
}

fn write_duration_field(
    bytes: &mut [u8],
    field: DurationField,
    value: u64,
    path: &Path,
) -> Result<(), String> {
    if field.wide {
        write_be_u64(bytes, field.offset, value)
    } else if value <= u64::from(u32::MAX) {
        write_be_u32(bytes, field.offset, value as u32)
    } else {
        Err(format!(
            "Declared duration {value} does not fit the 32-bit header of {:?}",
            path
        ))
    }
}

/// Escribe los créditos por rol como átomos libres `----:com.apple.iTunes:*`,
/// una entrada de datos por persona, y el compositor en `©wrt` si el proveedor
/// no dio uno (#857).
///
/// Sin créditos con rol no toca nada: `PERFORMER` conserva el valor de
/// `Mp4Metadata::performer`. Con ellos, las claves gestionadas se sustituyen
/// en bloque (también las que quedan vacías), como en el escritor FLAC.
fn write_credit_atoms(tag: &mut Tag, metadata: &Mp4Metadata) {
    let Some(raw) = metadata.credits.as_deref().filter(|c| !c.trim().is_empty()) else {
        return;
    };
    let credits = syncify_core_domain::credit_tags_from_string(raw);
    if credits.is_empty() {
        return;
    }

    for (key, values) in credits.entries() {
        if key == "COMPOSER" {
            continue;
        }
        tag.remove_data_of(&FreeformIdent::new_borrowed("com.apple.iTunes", key));
        for value in values.iter().filter(|v| !v.trim().is_empty()) {
            tag.add_data(
                FreeformIdent::new_borrowed("com.apple.iTunes", key),
                Data::Utf8(value.trim().to_string()),
            );
        }
    }

    // `©wrt` solo del compositor del proveedor; si falta, el de los créditos.
    let has_composer = metadata
        .composer
        .as_deref()
        .is_some_and(|c| !c.trim().is_empty())
        || tag.composers().next().is_some();
    if !has_composer && !credits.composer.is_empty() {
        tag.set_composer(join_multi_value(
            &credits.composer,
            metadata.multi_value_separator.as_deref(),
        ));
    }
}

/// Apply metadata tags to an MP4/M4A file using `mp4ameta`
pub fn apply_mp4_tags(file_path: &Path, metadata: &Mp4Metadata) -> Result<(), String> {
    if !file_path.exists() {
        return Err(format!("File does not exist: {:?}", file_path));
    }

    // #624: un init DASH de Tidal declara duración 0. Se rellena antes de que
    // el verificador (mp4ameta) la lea; si el fichero es un MP4 normal es un
    // no-op.
    declare_fragmented_mp4_duration(file_path)?;

    let mut tag = Tag::read_from_path(file_path).map_err(|e| {
        format!(
            "Failed to read MP4/M4A file for tagging {:?}: {}",
            file_path, e
        )
    })?;

    // Title (©nam)
    if !metadata.title.trim().is_empty() {
        tag.set_title(metadata.title.trim());
    }

    // Artist (©ART)
    if !metadata.artist.trim().is_empty() {
        tag.set_artist(metadata.artist.trim());
    }

    // Album (©alb)
    if !metadata.album.trim().is_empty() {
        tag.set_album(metadata.album.trim());
    }

    // Album Artist (aART)
    if let Some(ref aa) = metadata.album_artist {
        if !aa.trim().is_empty() {
            tag.set_album_artist(aa.trim());
        }
    }

    // Composer (©wrt)
    if let Some(ref c) = metadata.composer {
        if !c.trim().is_empty() {
            tag.set_composer(c.trim());
        }
    }

    // Genre (standard ©gen atom).
    // Do NOT additionally write a freeform ----:com.apple.iTunes:GENRE atom: while both
    // exist, ffmpeg/ffprobe exports only "GENRE" and drops the standard lowercase "genre"
    // key regardless of atom order (verified empirically against Lavf63), which breaks
    // external-tool tag parity. `tag.genre()` reads ©gen for all internal consumers.
    if let Some(ref g) = metadata.genre {
        if !g.trim().is_empty() {
            let fused = syncify_metadata_domain::fuse_genres(&[g.as_str()]);
            let genre_str = if !fused.is_empty() {
                join_multi_value(&fused, metadata.multi_value_separator.as_deref())
            } else {
                g.trim().to_string()
            };
            tag.set_genre(&genre_str);
        }
    }

    // BPM / Tempo (tmpo & ©tmp)
    if let Some(bpm) = metadata.bpm {
        if bpm > 0 {
            tag.set_bpm(bpm as u16);
            let ident_bpm = FreeformIdent::new_static("com.apple.iTunes", "BPM");
            tag.set_data(ident_bpm, Data::Utf8(bpm.to_string()));
            tag.set_data(Fourcc(*b"\xa9tmp"), Data::Utf8(bpm.to_string()));
        }
    }

    // Key / Initial Key (INITIALKEY)
    if let Some(ref key) = metadata.initial_key {
        if !key.trim().is_empty() {
            let ident_key = FreeformIdent::new_static("com.apple.iTunes", "INITIALKEY");
            tag.set_data(ident_key, Data::Utf8(key.trim().to_string()));
            let ident_key_lower = FreeformIdent::new_static("com.apple.iTunes", "initialkey");
            tag.set_data(ident_key_lower, Data::Utf8(key.trim().to_string()));
            let ident_key_std = FreeformIdent::new_static("com.apple.iTunes", "KEY");
            tag.set_data(ident_key_std, Data::Utf8(key.trim().to_string()));
        }
    }

    // Year / Release Date (©day)
    if let Some(ref date) = metadata.release_date {
        if !date.trim().is_empty() {
            tag.set_year(date.trim());
        }
    } else if let Some(ref yr) = metadata.release_year {
        if !yr.trim().is_empty() {
            tag.set_year(yr.trim());
        }
    }

    // Track Number & Total (trkn)
    let effective_track_total = metadata.effective_track_total();
    if metadata.track_number > 0 {
        tag.set_track_number(metadata.track_number as u16);
        if effective_track_total > 0 {
            tag.set_total_tracks(effective_track_total as u16);
        }
    } else if effective_track_total > 0 {
        tag.set_total_tracks(effective_track_total as u16);
    }

    // Disc Number & Total (disk)
    let effective_disc_total = metadata.effective_disc_total();
    if metadata.disc_number > 0 || effective_disc_total > 0 {
        let disc_num = if metadata.disc_number > 0 {
            metadata.disc_number
        } else {
            1
        };
        tag.set_disc_number(disc_num as u16);
        if effective_disc_total > 0 {
            tag.set_total_discs(effective_disc_total as u16);
        }
    }

    // Comment (©cmt)
    if let Some(ref cmt) = metadata.comment {
        if !cmt.trim().is_empty() {
            tag.set_comment(cmt.trim());
        }
    }

    // Lyrics (©lyr)
    if let Some(ref lyr) = metadata.lyrics {
        if !lyr.trim().is_empty() {
            tag.set_lyrics(lyr.trim());
        }
    }

    // Freeform standard iTunes atoms (----:com.apple.iTunes:*)
    if let Some(ref isrc) = metadata.isrc {
        if !isrc.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "ISRC");
            tag.set_data(ident, Data::Utf8(isrc.trim().to_string()));
        }
    }

    if let Some(ref perf) = metadata.performer {
        if !perf.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "PERFORMER");
            tag.set_data(ident, Data::Utf8(perf.trim().to_string()));
        }
    }

    write_credit_atoms(&mut tag, metadata);

    if let Some(ref od) = metadata.original_date {
        if !od.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "ORIGINALDATE");
            tag.set_data(ident, Data::Utf8(od.trim().to_string()));
        }
    }

    // Copyright (cprt)
    if let Some(ref cprt) = metadata.copyright {
        if !cprt.trim().is_empty() {
            tag.set_copyright(syncify_core_domain::dedupe_copyright(cprt));
        }
    }

    if let Some(ref lbl) = metadata.label {
        if !lbl.trim().is_empty() {
            let labels = syncify_metadata_domain::fuse_labels(&[lbl.as_str()]);
            let label_str = if !labels.is_empty() {
                join_multi_value(&labels, metadata.multi_value_separator.as_deref())
            } else {
                lbl.trim().to_string()
            };
            let ident = FreeformIdent::new_static("com.apple.iTunes", "LABEL");
            tag.set_data(ident, Data::Utf8(label_str.clone()));
            let ident_rl = FreeformIdent::new_static("com.apple.iTunes", "RECORDLABEL");
            tag.set_data(ident_rl, Data::Utf8(label_str.clone()));
            let ident_org = FreeformIdent::new_static("com.apple.iTunes", "ORGANIZATION");
            tag.set_data(ident_org, Data::Utf8(label_str));
        }
    }

    if let Some(ref cat) = metadata.catalog_number {
        if !cat.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "CATALOGNUMBER");
            tag.set_data(ident, Data::Utf8(cat.trim().to_string()));
        }
    }

    if let Some(ref bc) = metadata.barcode {
        if !bc.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "BARCODE");
            tag.set_data(ident, Data::Utf8(bc.trim().to_string()));
            let ident_upc = FreeformIdent::new_static("com.apple.iTunes", "UPC");
            tag.set_data(ident_upc, Data::Utf8(bc.trim().to_string()));
        }
    }

    if let Some(ref cntry) = metadata.release_country {
        if !cntry.trim().is_empty() {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            // Freeform COUNTRY / RELEASECOUNTRY atoms carry the canonical English name
            // when resolvable ("DE"/"Germany" -> "Germany"); regions keep their canonical
            // name and unrecognized values pass through verbatim (never invented). The
            // SAME domain helper (wire_country_value) backs verification below, so the
            // auditor always compares against exactly what was written.
            let norm_cntry = syncify_metadata_domain::wire_country_value(cntry.trim());
            let ident = FreeformIdent::new_static("com.apple.iTunes", "COUNTRY");
            tag.set_data(ident, Data::Utf8(norm_cntry.clone()));
            let ident_rc = FreeformIdent::new_static("com.apple.iTunes", "RELEASECOUNTRY");
            tag.set_data(ident_rc, Data::Utf8(norm_cntry.clone()));
            let ident_lc = FreeformIdent::new_static("com.apple.iTunes", "country");
            tag.set_data(ident_lc, Data::Utf8(norm_cntry));
        }
    }

    // Language (©lng) — standard iTunes atom.
    // NOTE (S184): the freeform ----:com.apple.iTunes:LANGUAGE atom must stay ABSENT per
    // the standing Symfonium contract (language_tag_roundtrip_test and four more suites
    // pin its absence), so the owner-directive name travels in ©lng. The shared
    // wire_language_value helper backs both this write and the verifier below.
    if let Some(ref lang) = metadata.language {
        if !lang.trim().is_empty() {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            let norm_lang = syncify_metadata_domain::wire_language_value(lang.trim());
            tag.set_data(Fourcc(*b"\xa9lng"), Data::Utf8(norm_lang));
        }
    }

    // Compilation (cpil & TCMP)
    if let Some(comp) = metadata.compilation {
        if comp {
            let ident_cpil = FreeformIdent::new_static("com.apple.iTunes", "COMPILATION");
            tag.set_data(ident_cpil, Data::Utf8("1".to_string()));
            tag.set_data(Fourcc(*b"cpil"), Data::Reserved(vec![1]));
            tag.set_data(Fourcc(*b"TCMP"), Data::Utf8("1".to_string()));
        }
    }

    // Grouping (©grp)
    if let Some(ref grp) = metadata.grouping {
        if !grp.trim().is_empty() {
            tag.set_data(Fourcc(*b"\xa9grp"), Data::Utf8(grp.trim().to_string()));
            let ident_grp = FreeformIdent::new_static("com.apple.iTunes", "GROUPING");
            tag.set_data(ident_grp, Data::Utf8(grp.trim().to_string()));
        }
    }

    // Style, Mood & Freeform Tags
    if let Some(ref style) = metadata.style {
        if !style.trim().is_empty() {
            let ident_style = FreeformIdent::new_static("com.apple.iTunes", "STYLE");
            tag.set_data(ident_style, Data::Utf8(style.trim().to_string()));
        }
    }
    if let Some(ref mood) = metadata.mood {
        if !mood.trim().is_empty() {
            let ident_mood = FreeformIdent::new_static("com.apple.iTunes", "MOOD");
            tag.set_data(ident_mood, Data::Utf8(mood.trim().to_string()));
        }
    }
    if let Some(ref tags) = metadata.tags {
        if !tags.trim().is_empty() {
            let ident_tags = FreeformIdent::new_static("com.apple.iTunes", "TAGS");
            tag.set_data(ident_tags, Data::Utf8(tags.trim().to_string()));
        }
    }
    if let Some(ref artist_tags) = metadata.artist_tags {
        let valid_tags: Vec<String> = artist_tags
            .iter()
            .flat_map(|t| syncify_metadata_domain::fuse_genres(&[t.as_str()]))
            .filter(|t| !t.trim().is_empty())
            .collect();
        if !valid_tags.is_empty() {
            let ident_art_tags = FreeformIdent::new_static("com.apple.iTunes", "ARTISTS_TAGS");
            tag.set_data(
                ident_art_tags,
                Data::Utf8(join_multi_value(
                    &valid_tags,
                    metadata.multi_value_separator.as_deref(),
                )),
            );
        }
    }
    if let Some(ref media_type) = metadata.media_type {
        if !media_type.trim().is_empty() {
            let ident_media = FreeformIdent::new_static("com.apple.iTunes", "MEDIA");
            tag.set_data(ident_media, Data::Utf8(media_type.trim().to_string()));
        }
    }

    if let Some(ref src) = metadata.audio_source {
        if !src.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "SOURCE");
            tag.set_data(ident, Data::Utf8(src.trim().to_string()));
            let ident_eng = FreeformIdent::new_static("com.apple.iTunes", "ENGINE");
            tag.set_data(ident_eng, Data::Utf8("Syncify Production".to_string()));
        }
    }

    // MusicBrainz Identifiers
    if let Some(ref mb_trk) = metadata.musicbrainz_track_id {
        if !mb_trk.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Track Id");
            tag.set_data(ident, Data::Utf8(mb_trk.trim().to_string()));
        }
    }

    if let Some(ref mb_art) = metadata.musicbrainz_artist_id {
        if !mb_art.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Artist Id");
            tag.set_data(ident, Data::Utf8(mb_art.trim().to_string()));
            // TASK-75: Picard/Symfonium-standard uppercase freeform so the artist MBID is
            // readable for MusicBrainz discography navigation and affinity graph linking.
            let ident_upper = FreeformIdent::new_static("com.apple.iTunes", "MUSICBRAINZ_ARTISTID");
            tag.set_data(ident_upper, Data::Utf8(mb_art.trim().to_string()));
        }
    }

    if let Some(ref mb_alb) = metadata.musicbrainz_album_id {
        if !mb_alb.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Album Id");
            tag.set_data(ident, Data::Utf8(mb_alb.trim().to_string()));
        }
    }

    if let Some(ref mb_albart) = metadata.musicbrainz_albumartist_id {
        if !mb_albart.trim().is_empty() {
            let ident =
                FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Album Artist Id");
            tag.set_data(ident, Data::Utf8(mb_albart.trim().to_string()));
        }
    }

    if let Some(ref mb_rg) = metadata.musicbrainz_release_group_id {
        if !mb_rg.trim().is_empty() {
            let ident =
                FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Release Group Id");
            tag.set_data(ident, Data::Utf8(mb_rg.trim().to_string()));
        }
    }

    if let Some(ref mb_work) = metadata.musicbrainz_work_id {
        if !mb_work.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Work Id");
            tag.set_data(ident, Data::Utf8(mb_work.trim().to_string()));
        }
    }

    // AcoustID Identifiers (TASK-75): uppercase freeform atoms are the
    // MusicBrainz Picard / Symfonium standard (`----:com.apple.iTunes:ACOUSTID_ID`);
    // the legacy human-labeled variants are kept for readers that expect them.
    if let Some(ref aid) = metadata.acoustid_id {
        if !aid.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "AcoustID Id");
            tag.set_data(ident, Data::Utf8(aid.trim().to_string()));
            let ident_upper = FreeformIdent::new_static("com.apple.iTunes", "ACOUSTID_ID");
            tag.set_data(ident_upper, Data::Utf8(aid.trim().to_string()));
        }
    }
    if let Some(ref afp) = metadata.acoustid_fingerprint {
        if !afp.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "AcoustID Fingerprint");
            tag.set_data(ident, Data::Utf8(afp.trim().to_string()));
            let ident_upper = FreeformIdent::new_static("com.apple.iTunes", "ACOUSTID_FINGERPRINT");
            tag.set_data(ident_upper, Data::Utf8(afp.trim().to_string()));
        }
    }

    // ReplayGain
    if let Some(ref rgtg) = metadata.replaygain_track_gain {
        if !rgtg.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_track_gain");
            tag.set_data(ident, Data::Utf8(rgtg.trim().to_string()));
        }
    }
    if let Some(ref rgtp) = metadata.replaygain_track_peak {
        if !rgtp.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_track_peak");
            tag.set_data(ident, Data::Utf8(rgtp.trim().to_string()));
        }
    }
    if let Some(ref rgag) = metadata.replaygain_album_gain {
        if !rgag.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_album_gain");
            tag.set_data(ident, Data::Utf8(rgag.trim().to_string()));
        }
    }
    if let Some(ref rgap) = metadata.replaygain_album_peak {
        if !rgap.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_album_peak");
            tag.set_data(ident, Data::Utf8(rgap.trim().to_string()));
        }
    }
    if let Some(ref ref_l) = metadata.replaygain_reference_loudness {
        if !ref_l.trim().is_empty() {
            let ident =
                FreeformIdent::new_static("com.apple.iTunes", "replaygain_reference_loudness");
            tag.set_data(ident, Data::Utf8(ref_l.trim().to_string()));
        }
    }

    // Apple SoundCheck (iTunNORM)
    if let Some(ref norm) = metadata.itunnorm {
        if !norm.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "iTunNORM");
            tag.set_data(ident, Data::Utf8(norm.clone()));
        }
    } else if let Some(ref rgtg) = metadata.replaygain_track_gain {
        if let Some(gain_db) = parse_gain_db(rgtg) {
            let peak_lin = metadata
                .replaygain_track_peak
                .as_deref()
                .and_then(parse_peak_linear)
                .unwrap_or(0.988220);
            let album_gain = metadata
                .replaygain_album_gain
                .as_deref()
                .and_then(parse_gain_db);
            let album_peak = metadata
                .replaygain_album_peak
                .as_deref()
                .and_then(parse_peak_linear);
            let itunnorm_str = calculate_itunnorm(gain_db, peak_lin, album_gain, album_peak);
            let ident = FreeformIdent::new_static("com.apple.iTunes", "iTunNORM");
            tag.set_data(ident, Data::Utf8(itunnorm_str));
        }
    }

    // Gapless playback info (iTunSMPB)
    if let Some(ref smpb) = metadata.itunsmpb {
        if !smpb.trim().is_empty() {
            let ident = FreeformIdent::new_static("com.apple.iTunes", "iTunSMPB");
            tag.set_data(ident, Data::Utf8(smpb.clone()));
        }
    }

    // Artwork (covr)
    if let Some(ref cover_bytes) = metadata.cover_data {
        if !cover_bytes.is_empty() {
            let is_png = cover_bytes.starts_with(b"\x89PNG");
            let data = if is_png {
                Data::Png(cover_bytes.clone())
            } else {
                Data::Jpeg(cover_bytes.clone())
            };
            tag.set_data(Fourcc(*b"covr"), data);
            debug!(
                "Embedded {} bytes cover art in MP4/M4A at {:?}",
                cover_bytes.len(),
                file_path
            );
        }
    }

    tag.write_to_path(file_path)
        .map_err(|e| format!("Failed to write MP4/M4A tags to {:?}: {}", file_path, e))?;

    info!("Successfully wrote MP4/M4A tags to {:?}", file_path);
    Ok(())
}

/// Verify that tags are physically present and match expectations in the MP4/M4A file
pub fn verify_mp4_tags(
    file_path: &Path,
    expected: &Mp4Metadata,
) -> Result<Mp4TagVerification, String> {
    if !file_path.exists() {
        return Err(format!("File does not exist: {:?}", file_path));
    }

    let tag = Tag::read_from_path(file_path).map_err(|e| {
        format!(
            "Failed to read MP4/M4A file for verification {:?}: {}",
            file_path, e
        )
    })?;

    let mut verification = Mp4TagVerification {
        file_exists: true,
        tags_match: true,
        ..Default::default()
    };

    let mut mismatches = Vec::new();

    // Check title
    if !expected.title.trim().is_empty() {
        match tag.title() {
            Some(t) if t.trim() == expected.title.trim() => {
                verification.title_matches = true;
            }
            Some(t) => {
                verification.tags_match = false;
                mismatches.push(("TITLE".to_string(), expected.title.clone(), t.to_string()));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "TITLE".to_string(),
                    expected.title.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    // Check artist
    if !expected.artist.trim().is_empty() {
        match tag.artist() {
            Some(a) if a.trim() == expected.artist.trim() => {
                verification.artist_matches = true;
            }
            Some(a) => {
                verification.tags_match = false;
                mismatches.push(("ARTIST".to_string(), expected.artist.clone(), a.to_string()));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "ARTIST".to_string(),
                    expected.artist.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    // Check album
    if !expected.album.trim().is_empty() {
        match tag.album() {
            Some(a) if a.trim() == expected.album.trim() => {
                verification.album_matches = true;
            }
            Some(a) => {
                verification.tags_match = false;
                mismatches.push(("ALBUM".to_string(), expected.album.clone(), a.to_string()));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "ALBUM".to_string(),
                    expected.album.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    // Check album artist
    if let Some(ref exp_aa) = expected.album_artist {
        if !exp_aa.trim().is_empty() {
            match tag.album_artist() {
                Some(aa) if aa.trim() == exp_aa.trim() => {
                    verification.album_artist_matches = true;
                }
                Some(aa) => {
                    verification.tags_match = false;
                    mismatches.push(("ALBUMARTIST".to_string(), exp_aa.clone(), aa.to_string()));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push((
                        "ALBUMARTIST".to_string(),
                        exp_aa.clone(),
                        "<missing>".to_string(),
                    ));
                }
            }
        }
    }

    // Check track number
    if expected.track_number > 0 {
        match tag.track_number() {
            Some(tn) if tn == expected.track_number as u16 => {
                verification.track_number_matches = true;
            }
            Some(tn) => {
                verification.tags_match = false;
                mismatches.push((
                    "TRACKNUMBER".to_string(),
                    expected.track_number.to_string(),
                    tn.to_string(),
                ));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "TRACKNUMBER".to_string(),
                    expected.track_number.to_string(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    // Check disc number & total discs
    if expected.disc_number > 0 {
        match tag.disc_number() {
            Some(dn) if dn == expected.disc_number as u16 => {}
            Some(dn) => {
                verification.tags_match = false;
                mismatches.push((
                    "DISCNUMBER".to_string(),
                    expected.disc_number.to_string(),
                    dn.to_string(),
                ));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "DISCNUMBER".to_string(),
                    expected.disc_number.to_string(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    let effective_disc_total = expected.effective_disc_total();
    if effective_disc_total > 0 {
        match tag.total_discs() {
            Some(dt) if dt == effective_disc_total as u16 => {}
            Some(dt) => {
                verification.tags_match = false;
                mismatches.push((
                    "DISCTOTAL".to_string(),
                    effective_disc_total.to_string(),
                    dt.to_string(),
                ));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "DISCTOTAL".to_string(),
                    effective_disc_total.to_string(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    // Check genre
    if let Some(ref exp_g) = expected.genre {
        if !exp_g.trim().is_empty() {
            let fused = syncify_metadata_domain::fuse_genres(&[exp_g.as_str()]);
            let fused_exp = if fused.is_empty() {
                exp_g.trim().to_string()
            } else {
                join_multi_value(&fused, expected.multi_value_separator.as_deref())
            };
            match tag.genre() {
                Some(g) if g.trim() == exp_g.trim() || g.trim() == fused_exp.trim() => {}
                Some(g) => {
                    verification.tags_match = false;
                    mismatches.push(("GENRE".to_string(), exp_g.clone(), g.to_string()));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push(("GENRE".to_string(), exp_g.clone(), "<missing>".to_string()));
                }
            }
        }
    }

    // Check bpm
    if let Some(bpm) = expected.bpm {
        if bpm > 0 {
            match tag.bpm() {
                Some(b) if b == bpm as u16 => {}
                Some(b) => {
                    verification.tags_match = false;
                    mismatches.push(("BPM".to_string(), bpm.to_string(), b.to_string()));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push(("BPM".to_string(), bpm.to_string(), "<missing>".to_string()));
                }
            }
        }
    }

    // Check initial_key
    if let Some(ref exp_key) = expected.initial_key {
        if !exp_key.trim().is_empty() {
            let key_ident = FreeformIdent::new_static("com.apple.iTunes", "INITIALKEY");
            let found_key = tag.strings_of(&key_ident).next().map(|s| s.to_string());
            match found_key {
                Some(ref k) if k.trim() == exp_key.trim() => {}
                Some(k) => {
                    verification.tags_match = false;
                    mismatches.push(("INITIALKEY".to_string(), exp_key.clone(), k));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push((
                        "INITIALKEY".to_string(),
                        exp_key.clone(),
                        "<missing>".to_string(),
                    ));
                }
            }
        }
    }

    // Check country
    if let Some(ref exp_cntry) = expected.release_country {
        if !exp_cntry.trim().is_empty() {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            // Mirror of apply_mp4_tags via the SAME shared helper: canonical English
            // name for sovereign countries, region name for regions, unknown verbatim.
            let norm_cntry = syncify_metadata_domain::wire_country_value(exp_cntry.trim());
            let cntry_ident = FreeformIdent::new_static("com.apple.iTunes", "COUNTRY");
            let found_cntry = tag.strings_of(&cntry_ident).next().map(|s| s.to_string());
            match found_cntry {
                Some(c) if c.trim() == norm_cntry => {}
                Some(c) => {
                    verification.tags_match = false;
                    mismatches.push(("COUNTRY".to_string(), norm_cntry, c));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push(("COUNTRY".to_string(), norm_cntry, "<missing>".to_string()));
                }
            }
        }
    }

    // Check language (©lng standard atom)
    if let Some(ref exp_lang) = expected.language {
        if !exp_lang.trim().is_empty() {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            let norm_lang = syncify_metadata_domain::wire_language_value(exp_lang.trim());
            let found_lang = tag
                .strings_of(&Fourcc(*b"\xa9lng"))
                .next()
                .map(|s| s.to_string());
            match found_lang {
                Some(l) if l.trim() == norm_lang => {}
                Some(l) => {
                    verification.tags_match = false;
                    mismatches.push(("LANGUAGE".to_string(), norm_lang, l));
                }
                None => {
                    verification.tags_match = false;
                    mismatches.push(("LANGUAGE".to_string(), norm_lang, "<missing>".to_string()));
                }
            }
        }
    }

    // Check artwork
    if tag.artwork().is_some() || tag.artworks().next().is_some() {
        verification.cover_present = true;
    } else if expected
        .cover_data
        .as_ref()
        .is_some_and(|cover| !cover.is_empty())
    {
        // #624: pedir la portada y no encontrarla en el fichero escrito es un
        // fallo de la entrega, no un reporte informativo. Antes el pipeline
        // anunciaba «written and verified» con `cover:false` y el gate D05
        // acababa poniendo el fichero en cuarentena.
        verification.tags_match = false;
        mismatches.push((
            "COVER".to_string(),
            "<embedded artwork>".to_string(),
            "<missing>".to_string(),
        ));
    }

    // Check lyrics
    if tag.lyrics().is_some() {
        verification.lyrics_present = true;
    }

    // Check ISRC
    if expected.isrc.is_some() {
        let isrc_ident = FreeformIdent::new_static("com.apple.iTunes", "ISRC");
        if tag.strings_of(&isrc_ident).next().is_some() {
            verification.isrc_present = true;
        }
    }

    // Check MBIDs
    if expected.musicbrainz_track_id.is_some() {
        let mb_ident = FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Track Id");
        if tag.strings_of(&mb_ident).next().is_some() {
            verification.musicbrainz_present = true;
        }
    }

    // Check AcoustID identifiers (TASK-75): presence-only contract, mirroring the
    // ISRC / MusicBrainz identity-tag family (identity atoms never abort promotion).
    if expected.acoustid_id.is_some() {
        let acoustid_ident = FreeformIdent::new_static("com.apple.iTunes", "ACOUSTID_ID");
        if tag.strings_of(&acoustid_ident).next().is_some() {
            verification.acoustid_present = true;
        }
    }

    // Check ReplayGain tags
    if let Some(ref exp_rgtg) = expected.replaygain_track_gain {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_track_gain");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_rgtg.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("REPLAYGAIN_TRACK_GAIN".to_string(), exp_rgtg.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "REPLAYGAIN_TRACK_GAIN".to_string(),
                    exp_rgtg.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    if let Some(ref exp_rgtp) = expected.replaygain_track_peak {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_track_peak");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_rgtp.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("REPLAYGAIN_TRACK_PEAK".to_string(), exp_rgtp.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "REPLAYGAIN_TRACK_PEAK".to_string(),
                    exp_rgtp.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    if let Some(ref exp_rgag) = expected.replaygain_album_gain {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_album_gain");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_rgag.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("REPLAYGAIN_ALBUM_GAIN".to_string(), exp_rgag.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "REPLAYGAIN_ALBUM_GAIN".to_string(),
                    exp_rgag.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    if let Some(ref exp_rgap) = expected.replaygain_album_peak {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "replaygain_album_peak");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_rgap.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("REPLAYGAIN_ALBUM_PEAK".to_string(), exp_rgap.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "REPLAYGAIN_ALBUM_PEAK".to_string(),
                    exp_rgap.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    if let Some(ref exp_norm) = expected.itunnorm {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "iTunNORM");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_norm.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("iTunNORM".to_string(), exp_norm.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "iTunNORM".to_string(),
                    exp_norm.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }
    if let Some(ref exp_smpb) = expected.itunsmpb {
        let ident = FreeformIdent::new_static("com.apple.iTunes", "iTunSMPB");
        let found = tag.strings_of(&ident).next().map(|s| s.to_string());
        match found {
            Some(v) if v.trim() == exp_smpb.trim() => {}
            Some(v) => {
                verification.tags_match = false;
                mismatches.push(("iTunSMPB".to_string(), exp_smpb.clone(), v));
            }
            None => {
                verification.tags_match = false;
                mismatches.push((
                    "iTunSMPB".to_string(),
                    exp_smpb.clone(),
                    "<missing>".to_string(),
                ));
            }
        }
    }

    verification.mismatches = mismatches;
    Ok(verification)
}

/// Apply tags and immediately verify them in one step
pub fn apply_and_verify_mp4_tags(
    file_path: &Path,
    metadata: &Mp4Metadata,
) -> Result<Mp4TagVerification, String> {
    apply_mp4_tags(file_path, metadata)?;
    let verification = verify_mp4_tags(file_path, metadata)?;

    if !verification.tags_match {
        let mismatch_desc = verification
            .mismatches
            .iter()
            .map(|(k, exp, got)| format!("{}: expected '{}', got '{}'", k, exp, got))
            .collect::<Vec<_>>()
            .join("; ");
        warn!(
            "[MP4TagVerification] Tag verification mismatches in {:?}: {}",
            file_path, mismatch_desc
        );
        return Err(format!("MP4 tag verification failed: {}", mismatch_desc));
    }

    Ok(verification)
}

/// Ensure M4A sidecars are intact in `target_dir`:
/// If `cover.jpg` and `cover.webp` are missing or 0 bytes:
/// Extract cover art from the M4A file's `covr` atom and write `cover.jpg` (or `.png`).
/// If `target_dir` is a Disc directory (`Disc 1`, `CD 1`, etc.), also propagate to parent album root.
/// Preserves Symfonium invariant: existing cover.webp is NEVER overwritten.
/// Returns list of paths created/repaired.
pub fn ensure_m4a_sidecars_intact<P: AsRef<Path>, Q: AsRef<Path>>(
    m4a_path: P,
    target_dir: Q,
) -> Result<Vec<PathBuf>, String> {
    let m4a_path = m4a_path.as_ref();
    let target_dir = target_dir.as_ref();

    if !m4a_path.exists() {
        return Err(format!("M4A file not found: {:?}", m4a_path));
    }

    // Check if target_dir already has a valid cover.webp or cover.jpg (> 0 bytes)
    let cover_jpg = target_dir.join("cover.jpg");
    let cover_webp = target_dir.join("cover.webp");
    let cover_png = target_dir.join("cover.png");

    let has_valid_cover = (cover_jpg.exists()
        && cover_jpg.metadata().map(|m| m.len() > 0).unwrap_or(false))
        || (cover_webp.exists() && cover_webp.metadata().map(|m| m.len() > 0).unwrap_or(false))
        || (cover_png.exists() && cover_png.metadata().map(|m| m.len() > 0).unwrap_or(false));

    if has_valid_cover {
        return Ok(Vec::new());
    }

    let tag = Tag::read_from_path(m4a_path)
        .map_err(|e| format!("Failed to read MP4/M4A tags from {:?}: {}", m4a_path, e))?;

    let artwork = match tag.artwork().or_else(|| tag.artworks().next()) {
        Some(a) => a,
        None => return Ok(Vec::new()),
    };

    let data = artwork.data;
    if data.is_empty() {
        return Ok(Vec::new());
    }

    let is_png = data.starts_with(b"\x89PNG");
    let cover_filename = if is_png { "cover.png" } else { "cover.jpg" };
    let dest = target_dir.join(cover_filename);

    let mut regenerated = Vec::new();
    if let Err(e) = std::fs::write(&dest, data) {
        warn!(error = %e, path = %dest.display(), "[Mp4Writer] Failed to write extracted M4A cover art");
        return Err(e.to_string());
    }
    info!(path = %dest.display(), "[Mp4Writer] Regenerated sidecar from M4A covr atom");
    regenerated.push(dest);

    // If target_dir is a Disc subdirectory, also propagate to album root if missing
    if let Some(parent) = target_dir.parent() {
        let dir_name = target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if dir_name.starts_with("Disc") || dir_name.starts_with("CD") {
            let root_dest = parent.join(cover_filename);
            let root_valid =
                root_dest.exists() && root_dest.metadata().map(|m| m.len() > 0).unwrap_or(false);
            if !root_valid {
                if let Ok(()) = std::fs::write(&root_dest, data) {
                    info!(path = %root_dest.display(), "[Mp4Writer] Propagated regenerated cover to album root");
                    regenerated.push(root_dest);
                }
            }
        }
    }

    Ok(regenerated)
}
