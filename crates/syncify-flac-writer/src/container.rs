//! Completa el contenedor de un FLAC entregado sin MD5 de audio o sin tabla de
//! búsqueda.
//!
//! Un proveedor que genera el FLAC al vuelo (DASH, `ffmpeg -c copy`) deja el MD5
//! de `STREAMINFO` a cero y ningún `SEEKTABLE`: ningún programa puede comprobar
//! el audio y saltar dentro de la pista obliga a buscar a ciegas. Los frames no
//! se tocan nunca.

use crate::{compute_pcm_stream_md5_and_sample_count, patch_flac_streaminfo_fields};
use metaflac::block::{BlockType, SeekPoint, SeekTable};
use std::path::Path;

/// Separación entre puntos de búsqueda, la misma que usa `flac` por defecto.
const SEEKPOINT_INTERVAL_SECS: u64 = 10;

/// Lo que le falta al contenedor de un FLAC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FlacContainerGaps {
    pub md5: bool,
    pub seektable: bool,
}

impl FlacContainerGaps {
    pub fn any(self) -> bool {
        self.md5 || self.seektable
    }
}

/// Resultado de [`complete_flac_container`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FlacContainerCompletion {
    pub filled: FlacContainerGaps,
    /// Motivos por los que un hueco se dejó como estaba.
    pub skipped: Vec<String>,
}

/// Lee solo los metadatos y dice qué falta.
pub fn flac_container_gaps(path: &Path) -> Result<FlacContainerGaps, String> {
    let tag = metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to read FLAC metadata from {path:?}: {e}"))?;
    let info = tag
        .get_streaminfo()
        .ok_or_else(|| format!("FLAC file missing STREAMINFO block: {path:?}"))?;
    let has_seekpoints = tag
        .get_blocks(BlockType::SeekTable)
        .any(|block| matches!(block, metaflac::Block::SeekTable(t) if !t.seekpoints.is_empty()));
    Ok(FlacContainerGaps {
        md5: info.md5.iter().all(|b| *b == 0),
        seektable: !has_seekpoints,
    })
}

/// Rellena en `path` el MD5 y el `SEEKTABLE` que falten.
///
/// El MD5 solo se escribe si el audio decodificado tiene las muestras que
/// declara `STREAMINFO`: certificar un fichero truncado lo haría pasar por bueno.
/// La tabla solo se escribe si los frames son consecutivos desde el primero.
pub fn complete_flac_container(path: &Path) -> Result<FlacContainerCompletion, String> {
    let gaps = flac_container_gaps(path)?;
    let mut completion = FlacContainerCompletion::default();
    if gaps.md5 {
        match fill_md5(path) {
            Ok(()) => completion.filled.md5 = true,
            Err(reason) => completion.skipped.push(reason),
        }
    }
    if gaps.seektable {
        match add_seektable(path) {
            Ok(()) => completion.filled.seektable = true,
            Err(reason) => completion.skipped.push(reason),
        }
    }
    Ok(completion)
}

fn stream_info(path: &Path) -> Result<metaflac::block::StreamInfo, String> {
    metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to read FLAC metadata from {path:?}: {e}"))?
        .get_streaminfo()
        .cloned()
        .ok_or_else(|| format!("FLAC file missing STREAMINFO block: {path:?}"))
}

fn fill_md5(path: &Path) -> Result<(), String> {
    let info = stream_info(path)?;
    // El MD5 de FLAC empaqueta las muestras en bytes enteros; con otra
    // profundidad (12 o 20 bits) el decodificador de respaldo las desplaza.
    if info.bits_per_sample % 8 != 0 {
        return Err(format!(
            "MD5 not computed for {}-bit audio",
            info.bits_per_sample
        ));
    }
    let (md5, decoded) = compute_pcm_stream_md5_and_sample_count(path)?;
    if decoded == 0 || (info.total_samples > 0 && decoded != info.total_samples) {
        return Err(format!(
            "MD5 not written: decoded {decoded} samples, STREAMINFO declares {}",
            info.total_samples
        ));
    }
    patch_flac_streaminfo_fields(path, decoded, md5).map(|_| ())
}

fn add_seektable(path: &Path) -> Result<(), String> {
    let info = stream_info(path)?;
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read {path:?}: {e}"))?;
    let seekpoints = scan_seekpoints(&bytes, info.sample_rate, info.total_samples)?;
    drop(bytes);

    let mut tag = metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to read FLAC metadata from {path:?}: {e}"))?;
    tag.remove_blocks(BlockType::SeekTable);
    tag.push_block(metaflac::Block::SeekTable(SeekTable { seekpoints }));
    tag.write_to_path(path)
        .map_err(|e| format!("Failed to write the SEEKTABLE of {path:?}: {e}"))
}

/// Posición del primer frame: justo tras el último bloque de metadatos.
pub fn flac_first_frame_offset(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(b"fLaC") {
        return None;
    }
    let mut pos = 4usize;
    loop {
        let header = bytes.get(pos..pos + 4)?;
        let length = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        pos = pos.checked_add(4 + length)?;
        if header[0] & 0x80 != 0 {
            return (pos < bytes.len()).then_some(pos);
        }
    }
}

struct FrameHeader {
    /// Número de frame (bloque fijo) o de muestra (bloque variable).
    number: u64,
    variable: bool,
    samples: u64,
}

/// Cabecera de frame válida al principio de `bytes`, o `None`.
fn parse_frame_header(bytes: &[u8]) -> Option<FrameHeader> {
    let fixed = bytes.get(..4)?;
    if fixed[0] != 0xFF || fixed[1] & 0xFE != 0xF8 || fixed[3] & 1 != 0 {
        return None;
    }
    let block_code = fixed[2] >> 4;
    let rate_code = fixed[2] & 0x0F;
    if block_code == 0 || rate_code == 0x0F || fixed[3] >> 4 > 10 {
        return None;
    }

    let mut pos = 4;
    let first = *bytes.get(pos)?;
    pos += 1;
    let extra = match first.leading_ones() {
        0 => 0,
        n @ 2..=7 => n - 1,
        _ => return None,
    };
    let mut number = match extra {
        0 => u64::from(first),
        6 => 0,
        n => u64::from(first & (0x3F >> n)),
    };
    for _ in 0..extra {
        let next = *bytes.get(pos)?;
        if next & 0xC0 != 0x80 {
            return None;
        }
        number = (number << 6) | u64::from(next & 0x3F);
        pos += 1;
    }

    let samples = match block_code {
        1 => 192,
        n @ 2..=5 => 576 << (n - 2),
        6 => {
            let value = u64::from(*bytes.get(pos)?) + 1;
            pos += 1;
            value
        }
        7 => {
            let raw = bytes.get(pos..pos + 2)?;
            pos += 2;
            u64::from(u16::from_be_bytes([raw[0], raw[1]])) + 1
        }
        n => 256 << (n - 8),
    };
    pos += match rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    if crc8(bytes.get(..pos)?) != *bytes.get(pos)? {
        return None;
    }
    Some(FrameHeader {
        number,
        variable: fixed[1] & 1 == 1,
        samples,
    })
}

fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            }
        })
    })
}

/// Recorre todos los frames y elige un punto cada
/// [`SEEKPOINT_INTERVAL_SECS`]. Un código de sincronía dentro del audio no
/// cuela: cada cabecera debe llevar su CRC y el número que toca, y la suma de
/// muestras tiene que cuadrar con `STREAMINFO`.
fn scan_seekpoints(
    bytes: &[u8],
    sample_rate: u32,
    total_samples: u64,
) -> Result<Vec<SeekPoint>, String> {
    let start = flac_first_frame_offset(bytes).ok_or("SEEKTABLE not written: no audio frames")?;
    if sample_rate == 0 || total_samples == 0 {
        return Err("SEEKTABLE not written: STREAMINFO has no length".to_string());
    }
    let audio = &bytes[start..];
    let interval = u64::from(sample_rate) * SEEKPOINT_INTERVAL_SECS;
    let mut points = Vec::new();
    let mut next_target = 0u64;
    let (mut frames, mut samples, mut pos) = (0u64, 0u64, 0usize);
    while pos < audio.len() {
        let header = parse_frame_header(&audio[pos..])
            .filter(|h| h.number == if h.variable { samples } else { frames });
        let Some(header) = header else {
            if frames == 0 {
                return Err("SEEKTABLE not written: the first frame is not frame 0".to_string());
            }
            // Dentro de un frame: hasta el siguiente código de sincronía.
            pos += 1;
            match audio[pos..].iter().position(|byte| *byte == 0xFF) {
                Some(skip) => pos += skip,
                None => break,
            }
            continue;
        };
        if samples >= next_target {
            let mut raw = [0u8; 18];
            raw[..8].copy_from_slice(&samples.to_be_bytes());
            raw[8..16].copy_from_slice(&(pos as u64).to_be_bytes());
            let length = u16::try_from(header.samples).unwrap_or(u16::MAX);
            raw[16..].copy_from_slice(&length.to_be_bytes());
            points.push(SeekPoint::from_bytes(&raw));
            next_target = (samples / interval + 1) * interval;
        }
        frames += 1;
        samples += header.samples;
        pos += 1;
    }
    if samples != total_samples {
        return Err(format!(
            "SEEKTABLE not written: the frames hold {samples} samples, STREAMINFO declares \
             {total_samples}"
        ));
    }
    Ok(points)
}
