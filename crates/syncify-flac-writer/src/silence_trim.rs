//! Recorte del silencio digital de los bordes de un FLAC (ADR-0030), sin
//! decodificar ni volver a codificar.
//!
//! Solo se quitan tramas enteras cuyas muestras son todas cero: en FLAC, una
//! trama así lleva sus subtramas constantes a cero y todo su cuerpo son bits a
//! cero. Un fundido o un ruido de fondo, por bajos que sean, no lo cumplen. Las
//! tramas que quedan se renumeran desde cero y se rehacen STREAMINFO y
//! SEEKTABLE; sin eso el reproductor salta a un punto que no es (es lo que
//! dejaba el recorte anterior, una copia de flujo de ffmpeg).

use std::io::Read;
use std::path::{Path, PathBuf};

use super::{finalize_flac_streaminfo_after_remux, SILENCE_TRIM_TMP_SUFFIX};

const STREAMINFO: u8 = 0;
const SEEKTABLE: u8 = 3;
const CUESHEET: u8 = 5;
/// Un punto de búsqueda cada tantos segundos, como el codificador `flac`.
const SEEK_POINT_SECS: u64 = 10;

/// Qué bordes se recortan y cuánto silencio se deja en cada uno.
#[derive(Debug, Clone, Copy)]
pub struct DigitalSilenceLimits {
    /// Un borde se recorta solo si su silencio dura más que esto.
    pub min_secs: f64,
    /// Silencio que se deja junto al audio.
    pub keep_secs: f64,
}

/// Lo que se quitó de cada borde.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrimmedEdges {
    pub start_ms: i64,
    pub end_ms: i64,
}

struct FrameHeader {
    len: usize,
    number: u64,
    number_len: usize,
    variable_blocks: bool,
    block_size: u64,
}

struct Frame {
    start: usize,
    end: usize,
    header: FrameHeader,
    silent: bool,
}

struct StreamInfo {
    sample_rate: u64,
    total_samples: u64,
    max_block_size: u64,
}

fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            (crc << 1) ^ if crc & 0x80 != 0 { 0x07 } else { 0 }
        })
    })
}

const CRC16_TABLE: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = (index as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x8005 } else { 0 };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

fn crc16_step(crc: u16, byte: u8) -> u16 {
    (crc << 8) ^ CRC16_TABLE[usize::from((crc >> 8) as u8 ^ byte)]
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, byte| crc16_step(crc, *byte))
}

/// Número de trama o de muestra, en el UTF-8 extendido de FLAC (hasta 36 bits).
fn read_number(bytes: &[u8]) -> Option<(u64, usize)> {
    let first = *bytes.first()?;
    let len = match first.leading_ones() {
        0 => return Some((u64::from(first), 1)),
        1 | 8 => return None,
        ones => ones as usize,
    };
    let mut value = u64::from(first) & (0x7F >> len);
    for byte in bytes.get(1..len)? {
        if byte & 0xC0 != 0x80 {
            return None;
        }
        value = (value << 6) | u64::from(byte & 0x3F);
    }
    Some((value, len))
}

fn push_number(out: &mut Vec<u8>, value: u64) {
    if value < 0x80 {
        out.push(value as u8);
        return;
    }
    // `len` bytes llevan 5·len + 1 bits.
    let len = (2..=7)
        .find(|len| value < 1 << (5 * len + 1))
        .unwrap_or(7usize);
    let lead = (0xFF00u16 >> len) as u8;
    out.push(lead | (value >> (6 * (len - 1))) as u8);
    for index in (0..len - 1).rev() {
        out.push(0x80 | ((value >> (6 * index)) & 0x3F) as u8);
    }
}

/// Cabecera de trama con su CRC-8 comprobado, o `None` si ahí no empieza una.
fn read_frame_header(bytes: &[u8]) -> Option<FrameHeader> {
    if *bytes.first()? != 0xFF || *bytes.get(1)? & 0xFE != 0xF8 {
        return None;
    }
    let (sizes, layout) = (*bytes.get(2)?, *bytes.get(3)?);
    let (block_code, rate_code) = (sizes >> 4, sizes & 0x0F);
    if block_code == 0 || rate_code == 15 || layout >> 4 > 10 || layout & 1 != 0 {
        return None;
    }
    let (number, number_len) = read_number(bytes.get(4..)?)?;
    let mut at = 4 + number_len;
    let block_size = match block_code {
        1 => 192,
        2..=5 => 576 << (block_code - 2),
        6 => {
            at += 1;
            u64::from(*bytes.get(at - 1)?) + 1
        }
        7 => {
            at += 2;
            (u64::from(*bytes.get(at - 2)?) << 8 | u64::from(*bytes.get(at - 1)?)) + 1
        }
        code => 256 << (code - 8),
    };
    at += match rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    (crc8(bytes.get(..at)?) == *bytes.get(at)?).then_some(FrameHeader {
        len: at + 1,
        number,
        number_len,
        variable_blocks: bytes[1] & 1 == 1,
        block_size,
    })
}

/// Bloques de metadatos `(tipo, contenido)` y dónde empieza el audio.
type MetadataBlocks<'a> = Vec<(u8, &'a [u8])>;

fn read_metadata(bytes: &[u8]) -> Result<(MetadataBlocks<'_>, usize), String> {
    if !bytes.starts_with(b"fLaC") {
        return Err("The file does not start with a FLAC marker".to_string());
    }
    let mut blocks = Vec::new();
    let mut at = 4;
    loop {
        let header = bytes
            .get(at..at + 4)
            .ok_or("The FLAC metadata is truncated")?;
        let len =
            usize::from(header[1]) << 16 | usize::from(header[2]) << 8 | usize::from(header[3]);
        let body = bytes
            .get(at + 4..at + 4 + len)
            .ok_or("The FLAC metadata is truncated")?;
        blocks.push((header[0] & 0x7F, body));
        at += 4 + len;
        if header[0] & 0x80 != 0 {
            return Ok((blocks, at));
        }
    }
}

fn read_streaminfo(body: &[u8]) -> Result<StreamInfo, String> {
    let packed: [u8; 8] = body
        .get(10..18)
        .and_then(|field| field.try_into().ok())
        .ok_or("The FLAC STREAMINFO block is truncated")?;
    let packed = u64::from_be_bytes(packed);
    if body.len() != 34 {
        return Err("The FLAC STREAMINFO block has an unexpected size".to_string());
    }
    let info = StreamInfo {
        sample_rate: packed >> 44,
        total_samples: packed & 0x000F_FFFF_FFFF,
        max_block_size: u64::from(body[2]) << 8 | u64::from(body[3]),
    };
    if info.sample_rate == 0 {
        return Err("The FLAC STREAMINFO block has no sample rate".to_string());
    }
    Ok(info)
}

/// Localiza todas las tramas. Una acaba donde su CRC-16 cuadra y empieza la
/// siguiente en orden, o el fichero; si algo no encaja, el fichero no se toca.
fn read_frames(bytes: &[u8], audio_start: usize) -> Result<Vec<Frame>, String> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut start = audio_start;
    while start < bytes.len() {
        let header = read_frame_header(&bytes[start..])
            .ok_or_else(|| format!("No FLAC frame at byte {start}"))?;
        let next_number = header.number
            + if header.variable_blocks {
                header.block_size
            } else {
                1
            };
        let body = start + header.len;
        let mut crc = crc16(&bytes[start..body]);
        let mut end = None;
        for (offset, byte) in bytes[body..].iter().enumerate() {
            crc = crc16_step(crc, *byte);
            let after = body + offset + 1;
            if crc == 0
                && offset >= 1
                && (after == bytes.len()
                    || read_frame_header(&bytes[after..])
                        .is_some_and(|next| next.number == next_number))
            {
                end = Some(after);
                break;
            }
        }
        let end = end.ok_or_else(|| format!("The FLAC frame at byte {start} has no valid end"))?;
        frames.push(Frame {
            start,
            end,
            silent: bytes[body..end - 2].iter().all(|byte| *byte == 0),
            header,
        });
        start = end;
    }
    Ok(frames)
}

/// Cuántas tramas de un borde se quitan: las silenciosas seguidas, si pasan del
/// mínimo, salvo las que hacen falta para dejar `keep_secs`.
fn frames_to_drop<'a>(
    edge: impl Iterator<Item = &'a Frame> + Clone,
    sample_rate: u64,
    limits: DigitalSilenceLimits,
) -> usize {
    let silent = edge.take_while(|frame| frame.silent);
    let samples: u64 = silent.clone().map(|frame| frame.header.block_size).sum();
    if samples as f64 <= limits.min_secs * sample_rate as f64 {
        return 0;
    }
    let removable = samples.saturating_sub((limits.keep_secs * sample_rate as f64).ceil() as u64);
    silent
        .scan(0, |dropped, frame| {
            *dropped += frame.header.block_size;
            Some(*dropped)
        })
        .take_while(|dropped| *dropped <= removable)
        .count()
}

/// Bloques de metadatos y audio del fichero recortado. El MD5 de STREAMINFO
/// queda para `finalize_flac_streaminfo_after_remux`.
fn rebuild(
    bytes: &[u8],
    blocks: &MetadataBlocks<'_>,
    kept: &[Frame],
    info: &StreamInfo,
) -> Vec<u8> {
    let first = kept[0].header.number;
    let mut audio = Vec::with_capacity(kept[kept.len() - 1].end - kept[0].start);
    let (mut min_frame, mut max_frame, mut samples) = (usize::MAX, 0, 0u64);
    let mut seek_points = Vec::new();
    for frame in kept {
        let header = &frame.header;
        if samples >= seek_points.len() as u64 / 18 * SEEK_POINT_SECS * info.sample_rate {
            seek_points.extend_from_slice(&samples.to_be_bytes());
            seek_points.extend_from_slice(&(audio.len() as u64).to_be_bytes());
            seek_points.extend_from_slice(&(header.block_size as u16).to_be_bytes());
        }
        let at = audio.len();
        if first == 0 {
            audio.extend_from_slice(&bytes[frame.start..frame.end]);
        } else {
            let number = frame.start + 4;
            audio.extend_from_slice(&bytes[frame.start..number]);
            push_number(&mut audio, header.number - first);
            audio.extend_from_slice(
                &bytes[number + header.number_len..frame.start + header.len - 1],
            );
            audio.push(crc8(&audio[at..]));
            audio.extend_from_slice(&bytes[frame.start + header.len..frame.end - 2]);
            let crc = crc16(&audio[at..]);
            audio.extend_from_slice(&crc.to_be_bytes());
        }
        let len = audio.len() - at;
        (min_frame, max_frame) = (min_frame.min(len), max_frame.max(len));
        samples += header.block_size;
    }

    let mut streaminfo = blocks[0].1.to_vec();
    streaminfo[4..7].copy_from_slice(&(min_frame as u32).to_be_bytes()[1..]);
    streaminfo[7..10].copy_from_slice(&(max_frame as u32).to_be_bytes()[1..]);
    // El recuento comparte byte con la profundidad de bits.
    let total = samples.to_be_bytes();
    streaminfo[13] = (streaminfo[13] & 0xF0) | (total[3] & 0x0F);
    streaminfo[14..18].copy_from_slice(&total[4..]);
    streaminfo[18..34].fill(0);

    let metadata: Vec<(u8, &[u8])> = [(STREAMINFO, &streaminfo[..]), (SEEKTABLE, &seek_points[..])]
        .into_iter()
        .chain(
            // La hoja de cortes y la tabla vieja apuntan a muestras del original.
            blocks[1..]
                .iter()
                .filter(|(kind, _)| !matches!(*kind, SEEKTABLE | CUESHEET))
                .copied(),
        )
        .collect();
    let mut out = b"fLaC".to_vec();
    for (index, (kind, body)) in metadata.iter().enumerate() {
        let last = if index + 1 == metadata.len() { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(body);
    }
    out.append(&mut audio);
    out
}

/// Adelanta las letras sincronizadas de las etiquetas lo que se quitó del inicio.
fn shift_lyrics_tags(path: &Path, start_ms: i64) -> Result<(), String> {
    let failed = |error| format!("Could not shift the embedded lyrics: {error}");
    let mut tag = metaflac::Tag::read_from_path(path).map_err(failed)?;
    let mut changed = false;
    let comments = tag.vorbis_comments_mut();
    for key in ["LYRICS", "SYNCEDLYRICS"] {
        let Some(values) = comments.get(key) else {
            continue;
        };
        let shifted: Vec<String> = values
            .iter()
            .map(|text| syncify_lyrics_domain::shift_lrc_timestamps(text, -start_ms))
            .collect();
        if &shifted != values {
            comments.set(key, shifted);
            changed = true;
        }
    }
    if changed {
        tag.write_to_path(path).map_err(failed)?;
    }
    Ok(())
}

/// Quita el silencio digital de los bordes de `path` según `limits`. `Ok(None)`
/// si no hay nada que quitar; ante un error el fichero queda como estaba.
pub fn trim_digital_silence(
    path: &Path,
    limits: DigitalSilenceLimits,
) -> Result<Option<TrimmedEdges>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {path:?}: {e}"))?;
    let (blocks, audio_start) = read_metadata(&bytes)?;
    let info = match blocks.first() {
        Some((STREAMINFO, body)) => read_streaminfo(body)?,
        _ => return Err("The FLAC file has no STREAMINFO block".to_string()),
    };
    let frames = read_frames(&bytes, audio_start)?;
    if frames.iter().all(|frame| frame.silent) {
        return Ok(None);
    }
    let head = frames_to_drop(frames.iter(), info.sample_rate, limits);
    let tail = frames_to_drop(frames.iter().rev(), info.sample_rate, limits);
    if head + tail == 0 {
        return Ok(None);
    }
    let samples = |frames: &[Frame]| -> u64 { frames.iter().map(|f| f.header.block_size).sum() };
    let to_ms = |samples: u64| (samples * 1000 / info.sample_rate) as i64;
    let kept = &frames[head..frames.len() - tail];
    let edges = TrimmedEdges {
        start_ms: to_ms(samples(&frames[..head])),
        end_ms: to_ms(samples(&frames[frames.len() - tail..])),
    };

    let mut tmp_name = path
        .file_name()
        .ok_or_else(|| format!("{path:?} has no file name"))?
        .to_os_string();
    tmp_name.push(SILENCE_TRIM_TMP_SUFFIX);
    let tmp: PathBuf = path.with_file_name(tmp_name);
    let written = std::fs::write(&tmp, rebuild(&bytes, &blocks, kept, &info))
        .map_err(|e| format!("Could not write {tmp:?}: {e}"))
        .and_then(|()| match edges.start_ms {
            0 => Ok(()),
            start_ms => shift_lyrics_tags(&tmp, start_ms),
        })
        // Decodifica el resultado entero: si no es audio válido, no sustituye a nada.
        .and_then(|()| finalize_flac_streaminfo_after_remux(&tmp))
        .and_then(|finalized| {
            let expected = samples(kept);
            if finalized.total_samples == expected {
                std::fs::rename(&tmp, path).map_err(|e| format!("Could not replace {path:?}: {e}"))
            } else {
                Err(format!(
                    "The trimmed FLAC decodes to {} samples instead of {expected}",
                    finalized.total_samples
                ))
            }
        });
    if let Err(error) = written {
        if let Err(cleanup) = std::fs::remove_file(&tmp) {
            if cleanup.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %tmp.display(), error = %cleanup, "The trimming temporary file could not be removed");
            }
        }
        return Err(error);
    }
    Ok(Some(edges))
}

/// Lo que un FLAC conserva de haber pasado por el recorte anterior a ADR-0030,
/// una copia de flujo de ffmpeg que cortaba por trama y no renumeraba.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlacCutTrace {
    /// Lo que falta al inicio, según el número que conserva la primera trama.
    pub start_ms: i64,
    /// El audio acaba justo en una trama completa y no hay SEEKTABLE. Le pasa a
    /// todo final cortado, y por azar a uno de cada miles sin cortar: hay que
    /// confirmarlo con la duración.
    pub ends_on_whole_block: bool,
    pub duration_ms: i64,
}

/// Lee la cabecera y la primera trama; no decodifica.
pub fn read_flac_cut_trace(path: &Path) -> Result<FlacCutTrace, String> {
    let failed = |e: std::io::Error| format!("Could not read {path:?}: {e}");
    let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(failed)?);
    let mut marker = [0u8; 4];
    file.read_exact(&mut marker).map_err(failed)?;
    if &marker != b"fLaC" {
        return Err(format!("{path:?} is not a FLAC file"));
    }
    let mut info = None;
    let mut has_seektable = false;
    loop {
        let mut header = [0u8; 4];
        file.read_exact(&mut header).map_err(failed)?;
        let len = i64::from(u32::from_be_bytes([0, header[1], header[2], header[3]]));
        match header[0] & 0x7F {
            STREAMINFO => {
                let mut body = vec![0u8; len as usize];
                file.read_exact(&mut body).map_err(failed)?;
                info = Some(read_streaminfo(&body)?);
            }
            kind => {
                has_seektable |= kind == SEEKTABLE;
                file.seek_relative(len).map_err(failed)?;
            }
        }
        if header[0] & 0x80 != 0 {
            break;
        }
    }
    let info = info.ok_or_else(|| format!("{path:?} has no STREAMINFO block"))?;
    let mut start = Vec::new();
    // La cabecera más larga: 4 fijos, 7 del número, 4 de tamaños y el CRC.
    file.take(16).read_to_end(&mut start).map_err(failed)?;
    let first =
        read_frame_header(&start).ok_or_else(|| format!("{path:?} has no FLAC frame to read"))?;
    let missing_samples = if first.variable_blocks {
        first.number
    } else {
        first.number * info.max_block_size
    };
    Ok(FlacCutTrace {
        start_ms: (missing_samples * 1000 / info.sample_rate) as i64,
        ends_on_whole_block: !has_seektable
            && info.max_block_size > 0
            && info.total_samples > 0
            && info.total_samples % info.max_block_size == 0,
        duration_ms: (info.total_samples * 1000 / info.sample_rate) as i64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_numbers_survive_the_round_trip() {
        for value in [
            0,
            1,
            0x7F,
            0x80,
            0x7FF,
            0x800,
            0xFFFF,
            0x1_0000,
            0x1F_FFFF,
            0x20_0000,
            0x3FF_FFFF,
            0x400_0000,
            0x7FFF_FFFF,
            0x8000_0000,
            0xF_FFFF_FFFF,
        ] {
            let mut bytes = Vec::new();
            push_number(&mut bytes, value);
            assert_eq!(
                read_number(&bytes),
                Some((value, bytes.len())),
                "{value:#x}"
            );
        }
        assert_eq!(read_number(&[0x80]), None);
        assert_eq!(read_number(&[0xC2]), None, "truncated");
    }
}
