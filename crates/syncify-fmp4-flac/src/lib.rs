//! FLAC-en-ISOBMFF fragmentado → FLAC nativo.
//!
//! Tidal entrega las pistas lossless/hi-res como un manifiesto DASH: un
//! segmento `init` (`ftyp` + `moov` con un sample entry `fLaC` y el bloque
//! `dfLa` que lleva el STREAMINFO real) seguido de N segmentos `moof`+`mdat`.
//! Ese flujo no es reproducible de forma progresiva (symphonia no tolera un
//! fichero que crece y rodio no puede buscar dentro de él), así que aquí se
//! extraen los frames FLAC tal cual vienen en los `mdat` y se escriben en un
//! FLAC nativo: cabecera `fLaC` + STREAMINFO + frames.
//!
//! Es una copia de paquetes, no una recodificación: el resultado decodifica
//! exactamente igual que el original (verificado en vivo contra el fMP4
//! completo: 85.862.400 muestras en ambos, 24 bits / 192 kHz).
//!
//! También sustituye al `ffmpeg` externo que usaba la descarga de Tidal para
//! este mismo remux, con lo que una instalación limpia no necesita nada más.

use std::fs::File;
use std::io::{BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Longitud del bloque STREAMINFO (sin su cabecera de bloque).
pub const STREAMINFO_LEN: usize = 34;

/// STREAMINFO real leído del `dfLa` del init. `bytes` son los 34 bytes crudos,
/// tal y como se copian a la cabecera FLAC nativa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlacStreamInfo {
    pub bytes: [u8; STREAMINFO_LEN],
    pub min_block_size: u16,
    pub max_block_size: u16,
    pub min_frame_size: u32,
    pub max_frame_size: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub total_samples: u64,
}

impl FlacStreamInfo {
    /// Duración declarada por el propio STREAMINFO (0.0 si no la trae).
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.total_samples as f64 / self.sample_rate as f64
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Fmp4FlacError {
    #[error("el init no declara una pista FLAC (sample entry fLaC)")]
    NotFlacTrack,
    #[error("el fichero no empieza por una cabecera FLAC nativa válida ({0})")]
    NotFlacStream(String),
    #[error("el manifiesto está encriptado ({0})")]
    Encrypted(String),
    #[error("no se encontró el bloque dfLa/STREAMINFO en el init")]
    MissingStreamInfo,
    #[error("STREAMINFO inválido: {0}")]
    InvalidStreamInfo(String),
    #[error("el segmento no contiene frames FLAC válidos: {0}")]
    Segment(String),
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
}

/// Lee el init y devuelve el STREAMINFO real. Rechaza pistas que no sean FLAC
/// (un manifiesto AAC nunca debe etiquetarse como FLAC) y encriptadas.
pub fn read_init(init: &[u8]) -> Result<FlacStreamInfo, Fmp4FlacError> {
    let moov = find_box(init, b"moov").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    let trak = find_box(moov, b"trak").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    let mdia = find_box(trak, b"mdia").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    let minf = find_box(mdia, b"minf").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    let stbl = find_box(minf, b"stbl").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    let stsd = find_box(stbl, b"stsd").ok_or(Fmp4FlacError::MissingStreamInfo)?;

    // `stsd`: version/flags (4) + entry_count (4) + entries.
    if stsd.len() < 8 {
        return Err(Fmp4FlacError::MissingStreamInfo);
    }
    let entries = &stsd[8..];
    let (entry_type, entry_payload) = box_iter(entries)
        .next()
        .ok_or(Fmp4FlacError::MissingStreamInfo)?;

    if &entry_type == b"enca" || init.windows(4).any(|w| w == b"sinf") {
        return Err(Fmp4FlacError::Encrypted(
            "sample entry enca/sinf".to_string(),
        ));
    }
    if &entry_type != b"fLaC" {
        return Err(Fmp4FlacError::NotFlacTrack);
    }

    let dfla = find_box_scanned(entry_payload, b"dfLa").ok_or(Fmp4FlacError::MissingStreamInfo)?;
    // `dfLa`: version/flags (4) + bloques de metadatos FLAC.
    let mut pos = 4usize;
    while pos + 4 <= dfla.len() {
        let header = dfla[pos];
        let is_last = header & 0x80 != 0;
        let block_type = header & 0x7f;
        let len = ((dfla[pos + 1] as usize) << 16)
            | ((dfla[pos + 2] as usize) << 8)
            | dfla[pos + 3] as usize;
        if block_type == 0 && len == STREAMINFO_LEN && pos + 4 + STREAMINFO_LEN <= dfla.len() {
            let mut bytes = [0u8; STREAMINFO_LEN];
            bytes.copy_from_slice(&dfla[pos + 4..pos + 4 + STREAMINFO_LEN]);
            return parse_stream_info(bytes);
        }
        if is_last {
            break;
        }
        pos += 4 + len;
    }
    Err(Fmp4FlacError::MissingStreamInfo)
}

fn parse_stream_info(bytes: [u8; STREAMINFO_LEN]) -> Result<FlacStreamInfo, Fmp4FlacError> {
    let min_block_size = u16::from_be_bytes([bytes[0], bytes[1]]);
    let max_block_size = u16::from_be_bytes([bytes[2], bytes[3]]);
    let min_frame_size = ((bytes[4] as u32) << 16) | ((bytes[5] as u32) << 8) | bytes[6] as u32;
    let max_frame_size = ((bytes[7] as u32) << 16) | ((bytes[8] as u32) << 8) | bytes[9] as u32;
    let packed = u64::from_be_bytes(bytes[10..18].try_into().unwrap_or([0u8; 8]));
    let sample_rate = ((packed >> 44) & 0xF_FFFF) as u32;
    let channels = (((packed >> 41) & 0x7) as u8) + 1;
    let bits_per_sample = (((packed >> 36) & 0x1F) as u8) + 1;
    let total_samples = packed & 0xF_FFFF_FFFF;

    if sample_rate == 0 {
        return Err(Fmp4FlacError::InvalidStreamInfo(
            "frecuencia de muestreo 0".to_string(),
        ));
    }
    if !(4..=32).contains(&bits_per_sample) {
        return Err(Fmp4FlacError::InvalidStreamInfo(format!(
            "profundidad de bits inválida ({})",
            bits_per_sample
        )));
    }
    if !(1..=8).contains(&channels) {
        return Err(Fmp4FlacError::InvalidStreamInfo(format!(
            "canales inválidos ({})",
            channels
        )));
    }

    Ok(FlacStreamInfo {
        bytes,
        min_block_size,
        max_block_size,
        min_frame_size,
        max_frame_size,
        sample_rate,
        channels,
        bits_per_sample,
        total_samples,
    })
}

/// Escribe la cabecera de un FLAC nativo: `fLaC` + STREAMINFO como último
/// bloque de metadatos. Los frames se añaden después tal cual.
pub fn write_flac_header(out: &mut impl Write, info: &FlacStreamInfo) -> Result<(), Fmp4FlacError> {
    out.write_all(b"fLaC")?;
    out.write_all(&[0x80, 0x00, 0x00, STREAMINFO_LEN as u8])?;
    out.write_all(&info.bytes)?;
    Ok(())
}

/// Lee y valida la cabecera de un FLAC nativo: exactamente la que escribe
/// `write_flac_header` (`fLaC` + STREAMINFO como último bloque de metadatos).
/// Es la validación previa a dar un parcial de caché por bueno y reanudarlo:
/// un fichero que no empiece por el magic o cuyo STREAMINFO no se pueda
/// interpretar se rechaza en vez de primar el motor con audio mentiroso.
pub fn read_flac_header(reader: &mut impl Read) -> Result<FlacStreamInfo, Fmp4FlacError> {
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|e| Fmp4FlacError::NotFlacStream(format!("cabecera ilegible ({e})")))?;
    if &magic != b"fLaC" {
        return Err(Fmp4FlacError::NotFlacStream(
            "magic distinto de fLaC".to_string(),
        ));
    }
    let mut block = [0u8; 4];
    reader
        .read_exact(&mut block)
        .map_err(|e| Fmp4FlacError::NotFlacStream(format!("bloque ilegible ({e})")))?;
    let is_last = block[0] & 0x80 != 0;
    let block_type = block[0] & 0x7f;
    let len = ((block[1] as usize) << 16) | ((block[2] as usize) << 8) | block[3] as usize;
    if block_type != 0 || len != STREAMINFO_LEN || !is_last {
        return Err(Fmp4FlacError::NotFlacStream(format!(
            "primer bloque de metadatos no es STREAMINFO (tipo {block_type}, len {len})"
        )));
    }
    let mut bytes = [0u8; STREAMINFO_LEN];
    reader
        .read_exact(&mut bytes)
        .map_err(|e| Fmp4FlacError::NotFlacStream(format!("STREAMINFO ilegible ({e})")))?;
    parse_stream_info(bytes)
}

/// Demuxea un segmento (`moof`+`mdat`) usando el init como contexto y entrega
/// los frames FLAC en orden. Devuelve las muestras (frames por canal) escritas.
///
/// El primer frame se comprueba contra el sync code de FLAC: si no lo parece,
/// el segmento se rechaza en vez de escribir bytes que no son audio.
pub fn demux_segment(
    init: &[u8],
    segment: &[u8],
    on_frame: &mut dyn FnMut(&[u8]) -> Result<(), Fmp4FlacError>,
) -> Result<u64, Fmp4FlacError> {
    let mut buf = Vec::with_capacity(init.len() + segment.len());
    buf.extend_from_slice(init);
    buf.extend_from_slice(segment);

    let mss = MediaSourceStream::new(Box::new(Cursor::new(buf)), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| Fmp4FlacError::Segment(e.to_string()))?;
    let mut format = probed.format;

    let mut samples = 0u64;
    let mut first = true;
    loop {
        match format.next_packet() {
            Ok(packet) => {
                let frame = packet.buf();
                if first {
                    if frame.len() < 2 || frame[0] != 0xFF || (frame[1] & 0xFE) != 0xF8 {
                        return Err(Fmp4FlacError::Segment(format!(
                            "frame sin sync FLAC ({:02x?})",
                            &frame[..frame.len().min(4)]
                        )));
                    }
                    first = false;
                }
                samples += packet.dur();
                on_frame(frame)?;
            }
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(symphonia::core::errors::Error::ResetRequired) => continue,
            Err(e) => return Err(Fmp4FlacError::Segment(e.to_string())),
        }
    }
    Ok(samples)
}

/// Convierte un fMP4 completo (init + segmentos concatenados, lo que deja la
/// descarga de Tidal en el fichero temporal) a FLAC nativo. Devuelve las
/// muestras totales escritas.
pub fn convert_fmp4_to_flac(src: &Path, dst: &Path) -> Result<u64, Fmp4FlacError> {
    let head = read_head(src, 4 * 1024 * 1024)?;
    let info = read_init(&head)?;

    let mut out = BufWriter::new(File::create(dst)?);
    write_flac_header(&mut out, &info)?;

    let file = File::open(src)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| Fmp4FlacError::Segment(e.to_string()))?;
    let mut format = probed.format;

    let mut samples = 0u64;
    let mut first = true;
    loop {
        match format.next_packet() {
            Ok(packet) => {
                let frame = packet.buf();
                if first {
                    if frame.len() < 2 || frame[0] != 0xFF || (frame[1] & 0xFE) != 0xF8 {
                        return Err(Fmp4FlacError::Segment(format!(
                            "frame sin sync FLAC ({:02x?})",
                            &frame[..frame.len().min(4)]
                        )));
                    }
                    first = false;
                }
                samples += packet.dur();
                out.write_all(frame)?;
            }
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(symphonia::core::errors::Error::ResetRequired) => continue,
            Err(e) => return Err(Fmp4FlacError::Segment(e.to_string())),
        }
    }
    out.flush()?;
    drop(out);

    // Si el init no declaraba el total (0 = desconocido), el FLAC nativo
    // tampoco sabría su duración; se parchea con lo realmente escrito.
    if info.total_samples == 0 && samples > 0 {
        patch_total_samples(dst, samples)?;
    }
    Ok(samples)
}

/// Parchea en sitio el `total_samples` del STREAMINFO (campo empaquetado de 8
/// bytes en el offset 18 del fichero) para que la duración sea exacta.
pub fn patch_total_samples(path: &Path, total_samples: u64) -> Result<(), Fmp4FlacError> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    let mut packed = [0u8; 8];
    file.seek(SeekFrom::Start(18))?;
    file.read_exact(&mut packed)?;
    let mut value = u64::from_be_bytes(packed);
    value = (value & !0xF_FFFF_FFFF) | (total_samples & 0xF_FFFF_FFFF);
    file.seek(SeekFrom::Start(18))?;
    file.write_all(&value.to_be_bytes())?;
    file.flush()?;
    Ok(())
}

fn read_head(path: &Path, max: usize) -> Result<Vec<u8>, Fmp4FlacError> {
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; max];
    let mut filled = 0usize;
    while filled < max {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    buf.truncate(filled);
    Ok(buf)
}

/// Itera cajas ISO-BMFF de primer nivel de `data`, devolviendo (tipo, payload).
fn box_iter(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        if pos + 8 > data.len() {
            return None;
        }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let mut typ = [0u8; 4];
        typ.copy_from_slice(&data[pos + 4..pos + 8]);
        let (size, header) = match size32 {
            0 => (data.len() - pos, 8),
            1 => {
                if pos + 16 > data.len() {
                    return None;
                }
                let big = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().ok()?) as usize;
                (big, 16)
            }
            s if s >= 8 => (s, 8),
            _ => return None,
        };
        if size < header || pos + size > data.len() {
            return None;
        }
        let payload = &data[pos + header..pos + size];
        pos += size;
        Some((typ, payload))
    })
}

fn find_box<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    box_iter(data)
        .find(|(typ, _)| typ == name)
        .map(|(_, payload)| payload)
}

/// Busca una caja por su fourcc validando que la precede un tamaño coherente.
/// Necesario dentro de un *sample entry*: antes de `dfLa` hay campos que no son
/// cajas y un iterador secuencial se desorientaría.
fn find_box_scanned<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    for pos in 0..data.len().saturating_sub(8) {
        if &data[pos + 4..pos + 8] != name {
            continue;
        }
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        if size >= 8 && pos + size <= data.len() {
            return Some(&data[pos + 8..pos + size]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream_info_bytes(sample_rate: u32, channels: u8, bps: u8, total: u64) -> [u8; 34] {
        let mut bytes = [0u8; 34];
        bytes[0..2].copy_from_slice(&4096u16.to_be_bytes());
        bytes[2..4].copy_from_slice(&4096u16.to_be_bytes());
        let packed: u64 = ((sample_rate as u64 & 0xF_FFFF) << 44)
            | (((channels as u64 - 1) & 0x7) << 41)
            | (((bps as u64 - 1) & 0x1F) << 36)
            | (total & 0xF_FFFF_FFFF);
        bytes[10..18].copy_from_slice(&packed.to_be_bytes());
        bytes
    }

    fn init_with(entry_type: &[u8; 4], with_dfla: bool) -> Vec<u8> {
        let si = stream_info_bytes(192_000, 2, 24, 42_931_200);
        let mut dfla = Vec::new();
        if with_dfla {
            dfla.extend_from_slice(&0u32.to_be_bytes()); // version/flags
            dfla.push(0x80); // último bloque + STREAMINFO
            dfla.extend_from_slice(&[0x00, 0x00, 34]);
            dfla.extend_from_slice(&si);
        }
        let mut entry = Vec::new();
        entry.extend_from_slice(&[0u8; 6]); // reserved
        entry.extend_from_slice(&[0u8, 1u8]); // data_reference_index
        entry.extend_from_slice(&boxed(b"dfLa", &dfla).unwrap());
        init_with_stsd(&stsd_with_entry(entry_type, &entry))
    }

    /// Payload de `stsd` con una sola entrada: version/flags + entry_count + entrada.
    fn stsd_with_entry(entry_type: &[u8; 4], entry: &[u8]) -> Vec<u8> {
        let mut stsd = Vec::new();
        stsd.extend_from_slice(&0u32.to_be_bytes());
        stsd.extend_from_slice(&1u32.to_be_bytes());
        stsd.extend_from_slice(&boxed(entry_type, entry).unwrap());
        stsd
    }

    /// `ftyp` + `moov/trak/mdia/minf/stbl/stsd` con el payload de `stsd` dado.
    fn init_with_stsd(stsd: &[u8]) -> Vec<u8> {
        let stbl = boxed(b"stbl", &boxed(b"stsd", stsd).unwrap()).unwrap();
        let minf = boxed(b"minf", &stbl).unwrap();
        let mdia = boxed(b"mdia", &minf).unwrap();
        let trak = boxed(b"trak", &mdia).unwrap();
        let moov = boxed(b"moov", &trak).unwrap();
        let mut init = boxed(b"ftyp", b"isom\0\0\0\0isom").unwrap();
        init.extend_from_slice(&moov);
        init
    }

    fn boxed(typ: &[u8; 4], payload: &[u8]) -> Option<Vec<u8>> {
        let size = u32::try_from(payload.len() + 8).ok()?;
        let mut out = Vec::with_capacity(payload.len() + 8);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
        Some(out)
    }

    #[test]
    fn parses_the_real_streaminfo_from_the_init() {
        let init = init_with(b"fLaC", true);
        let info = read_init(&init).expect("init FLAC");
        assert_eq!(info.sample_rate, 192_000);
        assert_eq!(info.channels, 2);
        assert_eq!(info.bits_per_sample, 24);
        assert_eq!(info.total_samples, 42_931_200);
        assert!((info.duration_secs() - 223.6).abs() < 0.01);
    }

    fn init_with_dfla(dfla: &[u8]) -> Vec<u8> {
        let mut entry = Vec::new();
        entry.extend_from_slice(&[0u8; 6]); // reserved
        entry.extend_from_slice(&[0u8, 1u8]); // data_reference_index
        entry.extend_from_slice(&boxed(b"dfLa", dfla).unwrap());
        init_with_stsd(&stsd_with_entry(b"fLaC", &entry))
    }

    #[test]
    fn read_init_skips_metadata_blocks_with_multibyte_lengths() {
        let si = stream_info_bytes(48_000, 2, 16, 1000);
        // One non-STREAMINFO block before it, with a length that exercises each
        // of the three length bytes. Its payload is hostile: every byte reads as
        // a "last block" header, so a length that is off by any amount lands
        // inside it and stops the scan (a zero payload is walked in steps of
        // four and can realign onto the STREAMINFO by luck). A PADDING block of
        // exactly STREAMINFO_LEN bytes must still be skipped by its type.
        for padding_len in [1usize, STREAMINFO_LEN, 0x100, 0x1_0000] {
            let mut dfla = Vec::new();
            dfla.extend_from_slice(&0u32.to_be_bytes()); // version/flags
            dfla.push(0x01); // PADDING, not the last block
            dfla.extend_from_slice(&(padding_len as u32).to_be_bytes()[1..]);
            dfla.resize(dfla.len() + padding_len, 0x80);
            dfla.push(0x80); // last block + STREAMINFO
            dfla.extend_from_slice(&[0x00, 0x00, 34]);
            dfla.extend_from_slice(&si);

            let info = read_init(&init_with_dfla(&dfla))
                .unwrap_or_else(|e| panic!("padding {padding_len}: {e}"));
            assert_eq!(info.sample_rate, 48_000, "padding {padding_len}");
            assert_eq!(info.total_samples, 1000, "padding {padding_len}");
        }
    }

    /// Inits cut short or whose boxes overrun their parent: each one ends in
    /// `MissingStreamInfo` instead of panicking on an out-of-range slice.
    #[test]
    fn read_init_reports_truncated_structures_as_missing_streaminfo() {
        let si = stream_info_bytes(48_000, 2, 16, 1000);
        // dfLa whose STREAMINFO header declares 34 bytes and carries 30.
        let mut short_streaminfo = 0u32.to_be_bytes().to_vec();
        short_streaminfo.extend_from_slice(&[0x80, 0x00, 0x00, 34]);
        short_streaminfo.extend_from_slice(&si[..30]);
        // dfLa with one empty PADDING block, not flagged last, and nothing after it.
        let mut unterminated = 0u32.to_be_bytes().to_vec();
        unterminated.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);
        // fLaC sample entry whose dfLa declares more bytes than the entry holds.
        let mut overrun_entry = vec![0u8; 6]; // reserved
        overrun_entry.extend_from_slice(&[0u8, 1u8]); // data_reference_index
        overrun_entry.extend_from_slice(&200u32.to_be_bytes());
        overrun_entry.extend_from_slice(b"dfLa");
        overrun_entry.extend_from_slice(&[0u8; 16]);

        let cases = [
            (
                "stsd shorter than its own header",
                init_with_stsd(&[0u8; 4]),
            ),
            (
                "dfLa overruns the sample entry",
                init_with_stsd(&stsd_with_entry(b"fLaC", &overrun_entry)),
            ),
            ("STREAMINFO cut short", init_with_dfla(&short_streaminfo)),
            ("blocks run off the end", init_with_dfla(&unterminated)),
        ];
        for (case, init) in cases {
            assert!(
                matches!(read_init(&init), Err(Fmp4FlacError::MissingStreamInfo)),
                "{case}"
            );
        }
    }

    /// Block and frame sizes live in their own byte ranges of STREAMINFO;
    /// a distinct value in every byte catches a shift or a mask applied to the
    /// wrong one. No other test sets them: the helper leaves them at 4096/0.
    #[test]
    fn streaminfo_block_and_frame_sizes_are_decoded_byte_exact() {
        let mut si = stream_info_bytes(44_100, 2, 16, 12_345);
        si[0..2].copy_from_slice(&0x1234u16.to_be_bytes());
        si[2..4].copy_from_slice(&0x5678u16.to_be_bytes());
        si[4..7].copy_from_slice(&[0x0A, 0x0B, 0x0C]);
        si[7..10].copy_from_slice(&[0x0D, 0x0E, 0x0F]);
        let mut native = b"fLaC\x80\x00\x00\x22".to_vec();
        native.extend_from_slice(&si);

        let info = read_flac_header(&mut Cursor::new(native)).expect("valid header");
        assert_eq!((info.min_block_size, info.max_block_size), (0x1234, 0x5678));
        assert_eq!(
            (info.min_frame_size, info.max_frame_size),
            (0x0A_0B_0C, 0x0D_0E_0F)
        );
        assert_eq!(info.bytes, si);
    }

    #[test]
    fn rejects_aac_and_encrypted_manifests() {
        assert!(matches!(
            read_init(&init_with(b"mp4a", true)),
            Err(Fmp4FlacError::NotFlacTrack)
        ));
        assert!(matches!(
            read_init(&init_with(b"enca", true)),
            Err(Fmp4FlacError::Encrypted(_))
        ));
        assert!(matches!(
            read_init(&init_with(b"fLaC", false)),
            Err(Fmp4FlacError::MissingStreamInfo)
        ));
    }

    #[test]
    fn read_flac_header_accepts_what_write_flac_header_writes() {
        let info = read_init(&init_with(b"fLaC", true)).unwrap();
        let mut out = Vec::new();
        write_flac_header(&mut out, &info).unwrap();
        assert_eq!(&out[0..4], b"fLaC");
        assert_eq!(&out[4..8], &[0x80, 0x00, 0x00, 34]);
        assert_eq!(&out[8..42], &info.bytes[..]);
        let mut cursor = Cursor::new(out);
        let reread = read_flac_header(&mut cursor).expect("cabecera válida");
        assert_eq!(reread, info);
    }

    #[test]
    fn read_flac_header_rejects_garbage_and_truncated_headers() {
        let mut garbage = Cursor::new(b"<html>error</html>".to_vec());
        assert!(matches!(
            read_flac_header(&mut garbage),
            Err(Fmp4FlacError::NotFlacStream(_))
        ));
        let mut magic_only = Cursor::new(b"fLaC".to_vec());
        assert!(matches!(
            read_flac_header(&mut magic_only),
            Err(Fmp4FlacError::NotFlacStream(_))
        ));
        // Magic correcto pero el primer bloque no es STREAMINFO.
        let mut wrong_block = Cursor::new(b"fLaC\x40\x00\x00\x22xxxx".to_vec());
        assert!(matches!(
            read_flac_header(&mut wrong_block),
            Err(Fmp4FlacError::NotFlacStream(_))
        ));
    }

    /// A cached partial is only resumed when its first block is exactly what
    /// `write_flac_header` writes: STREAMINFO, flagged last, 34 bytes long.
    /// Each header breaks one of those properties (the length in each of its
    /// three bytes) and is followed by a well-formed STREAMINFO body, so only
    /// the header check stands between it and an `Ok`.
    #[test]
    fn read_flac_header_rejects_any_other_first_block_header() {
        let si = stream_info_bytes(44_100, 2, 16, 1000);
        for header in [
            [0x00, 0x00, 0x00, 34], // STREAMINFO not flagged last
            [0x81, 0x00, 0x00, 34], // PADDING flagged last, STREAMINFO-sized
            [0x80, 0x00, 0x00, 33], // STREAMINFO one byte short
            [0x80, 0x00, 0x01, 34], // length 0x000122
            [0x80, 0x01, 0x00, 34], // length 0x010022
        ] {
            let mut native = b"fLaC".to_vec();
            native.extend_from_slice(&header);
            native.extend_from_slice(&si);
            assert!(
                matches!(
                    read_flac_header(&mut Cursor::new(native)),
                    Err(Fmp4FlacError::NotFlacStream(_))
                ),
                "header {header:02x?}"
            );
        }
    }

    /// `patch_total_samples` rewrites only the 36-bit sample count: rate,
    /// channels and depth share those eight bytes and survive, and every byte
    /// around the field (MD5, frames) is left as it was.
    #[test]
    fn patch_total_samples_rewrites_only_the_36_bit_count() {
        let mut si = stream_info_bytes(96_000, 2, 24, 0);
        si[18..34].fill(0xA5); // MD5
        let info = parse_stream_info(si).expect("valid STREAMINFO");
        let mut native = Vec::new();
        write_flac_header(&mut native, &info).expect("header");
        native.extend_from_slice(&[0xFF, 0xF8, 0x69, 0x18]); // start of a frame

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("partial.flac");
        std::fs::write(&path, &native).expect("write");
        let total = 0x9_8765_4321; // above u32::MAX: all 36 bits matter
        patch_total_samples(&path, total).expect("patch");

        let patched = std::fs::read(&path).expect("read");
        let reread = read_flac_header(&mut Cursor::new(&patched)).expect("still valid");
        assert_eq!(reread.total_samples, total);
        assert_eq!(
            (reread.sample_rate, reread.channels, reread.bits_per_sample),
            (96_000, 2, 24)
        );
        assert_eq!(patched[..18], native[..18]);
        assert_eq!(patched[26..], native[26..]);
    }

    #[test]
    fn rejects_invalid_streaminfo() {
        let mut init = init_with(b"fLaC", true);
        // Pone a cero la frecuencia de muestreo dentro del STREAMINFO del init.
        let df_la = init.windows(4).position(|w| w == b"dfLa").unwrap();
        let si = df_la + 8 + 4;
        init[si + 10..si + 18].fill(0);
        assert!(matches!(
            read_init(&init),
            Err(Fmp4FlacError::InvalidStreamInfo(_))
        ));
    }

    /// Box header with the 64-bit `largesize` (size field 1).
    fn large_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = 1u32.to_be_bytes().to_vec();
        out.extend_from_slice(typ);
        out.extend_from_slice(&(16 + payload.len() as u64).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn box_iterator_handles_truncated_and_64bit_boxes() {
        assert!(box_iter(&[0, 0, 0]).next().is_none());
        // size 0 = hasta el final.
        let mut data = Vec::new();
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(b"free");
        data.extend_from_slice(b"payload");
        let (typ, payload) = box_iter(&data).next().unwrap();
        assert_eq!(&typ, b"free");
        assert_eq!(payload, b"payload");

        // size 0 after another box: runs from its own offset to the end.
        let mut after = boxed(b"ftyp", b"isom").unwrap();
        after.extend_from_slice(&0u32.to_be_bytes());
        after.extend_from_slice(b"mdat");
        after.extend_from_slice(b"frames");
        let boxes: Vec<_> = box_iter(&after).collect();
        assert_eq!(
            boxes,
            [(*b"ftyp", &b"isom"[..]), (*b"mdat", &b"frames"[..])]
        );

        // 64-bit largesize, then an empty box that ends exactly at the end.
        let mut large = large_box(b"mdat", b"audio");
        large.extend_from_slice(&boxed(b"free", b"").unwrap());
        let boxes: Vec<_> = box_iter(&large).collect();
        assert_eq!(boxes, [(*b"mdat", &b"audio"[..]), (*b"free", &b""[..])]);

        // An empty 64-bit box whose 16-byte header ends exactly at the end.
        let mut large_last = boxed(b"ftyp", b"isom").unwrap();
        large_last.extend_from_slice(&large_box(b"skip", b""));
        let boxes: Vec<_> = box_iter(&large_last).collect();
        assert_eq!(boxes, [(*b"ftyp", &b"isom"[..]), (*b"skip", &b""[..])]);

        // Malformed: 64-bit header cut short, largesize below its own header,
        // and a size past the end of the data.
        let mut cut = 1u32.to_be_bytes().to_vec();
        cut.extend_from_slice(b"mdat");
        cut.extend_from_slice(&[0, 0, 0]);
        let mut undersized = large_box(b"mdat", b"audio");
        undersized[8..16].copy_from_slice(&8u64.to_be_bytes());
        let mut overrun = 64u32.to_be_bytes().to_vec();
        overrun.extend_from_slice(b"mdat");
        overrun.extend_from_slice(b"audio");
        for bad in [cut, undersized, overrun] {
            assert!(box_iter(&bad).next().is_none(), "{bad:02x?}");
        }
    }

    /// Corpus determinista y acotado: truncaciones de semillas válidas,
    /// mutaciones estructurales y bytes aleatorios. Sin dependencia de fuzz.
    fn hostile_byte_corpus(seeds: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut state = 0x5EED_1234_5678_9ABCu64;
        let mut rng = move || {
            let mut x = state;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            state = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };

        let mut all: Vec<Vec<u8>> = Vec::new();
        for seed in seeds {
            all.extend((0..=seed.len()).map(|len| seed[..len].to_vec()));
        }
        for _ in 0..256 {
            let seed = seeds[(rng() % seeds.len() as u64) as usize];
            let mut data = seed.to_vec();
            for _ in 0..=(rng() % 4) {
                match rng() % 5 {
                    0 if !data.is_empty() => {
                        let at = (rng() as usize) % data.len();
                        data.truncate(at);
                    }
                    1 if !data.is_empty() => {
                        let at = (rng() as usize) % data.len();
                        data[at] ^= 1u8 << (rng() % 8);
                    }
                    2 if !data.is_empty() => {
                        let at = (rng() as usize) % data.len();
                        data[at] = [0x00, 0x01, 0x7F, 0x80, 0xFF][(rng() % 5) as usize];
                    }
                    3 => {
                        let at = (rng() as usize) % (data.len() + 1);
                        data.insert(at, 0xFF);
                    }
                    _ => {
                        let at = (rng() as usize) % (data.len() + 1);
                        let tail = seeds[(rng() % seeds.len() as u64) as usize];
                        data.truncate(at);
                        data.extend_from_slice(tail);
                    }
                }
                data.truncate(512);
            }
            all.push(data);
        }
        for _ in 0..64 {
            let len = (rng() % 129) as usize;
            all.push((0..len).map(|_| rng() as u8).collect());
        }
        all
    }

    #[test]
    fn read_init_is_total_on_hostile_manifests() {
        let seeds = [init_with(b"fLaC", true), init_with(b"enca", true)];
        let seed_refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        for bytes in hostile_byte_corpus(&seed_refs) {
            match read_init(&bytes) {
                Ok(info) => {
                    assert!(info.sample_rate > 0, "STREAMINFO sin frecuencia");
                    assert!((4..=32).contains(&info.bits_per_sample));
                    assert!((1..=8).contains(&info.channels));
                }
                Err(err) => assert!(!err.to_string().is_empty()),
            }
        }
    }

    #[test]
    fn read_flac_header_is_total_on_hostile_streams() {
        let info = read_init(&init_with(b"fLaC", true)).unwrap();
        let mut valid = Vec::new();
        write_flac_header(&mut valid, &info).unwrap();
        let seeds = [valid, b"fLaC".to_vec(), b"fLaC\x80\x00\x00\x22".to_vec()];
        let seed_refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();

        for bytes in hostile_byte_corpus(&seed_refs) {
            let mut cursor = bytes.as_slice();
            match read_flac_header(&mut cursor) {
                Ok(info) => {
                    assert!(info.sample_rate > 0);
                    assert!((4..=32).contains(&info.bits_per_sample));
                    assert!((1..=8).contains(&info.channels));
                }
                Err(err) => assert!(!err.to_string().is_empty()),
            }
        }
    }
}
