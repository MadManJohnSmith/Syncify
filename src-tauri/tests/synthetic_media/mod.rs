//! Audio y portada válidos construidos en memoria, para probar descargas
//! completas sin red ni herramientas externas.
#![allow(dead_code)] // Cada binario usa una parte.

pub const SAMPLE_RATE: u32 = 44_100;
pub const BLOCK_SIZE: u32 = 4_096;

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

/// Un frame FLAC fijo y válido: cabecera con CRC-8, un subframe con `samples`
/// (constante si todo es silencio, como cualquier codificador; si no, verbatim)
/// y CRC-16 de frame.
fn flac_frame(frame_number: u32, samples: &[i16], constant_silence: bool) -> Vec<u8> {
    let block_size = samples.len() as u32;
    assert!(frame_number < 128, "número de frame en un byte UTF-8");
    assert!(block_size > 0 && block_size <= 65_535);

    let mut frame = Vec::new();
    frame.extend_from_slice(&[0xFF, 0xF8]); // sync + fixed blocking
    frame.push(0x70); // block size code 7 (16 bits), sample rate code 0 (STREAMINFO)
    frame.push(0x08); // mono, sample size code 4 (16 bits)
    frame.push(frame_number as u8);
    frame.extend_from_slice(&((block_size - 1) as u16).to_be_bytes());
    frame.push(crc8(&frame));

    // Cero de relleno, tipo 000000 (constante) o 000001 (verbatim), sin bits
    // desperdiciados.
    if constant_silence && samples.iter().all(|sample| *sample == 0) {
        frame.extend_from_slice(&[0x00, 0x00, 0x00]);
    } else {
        frame.push(0x02);
        for sample in samples {
            frame.extend_from_slice(&sample.to_be_bytes());
        }
    }

    let frame_crc = crc16(&frame);
    frame.extend_from_slice(&frame_crc.to_be_bytes());
    frame
}

fn streaminfo(
    samples: &[i16],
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
    let total_samples = samples.len() as u64;
    let packed = ((SAMPLE_RATE as u64) << 44) | (15u64 << 36) | (total_samples & 0xF_FFFF_FFFF);
    info[10..18].copy_from_slice(&packed.to_be_bytes());

    // MD5 del PCM sin codificar: muestras 16-bit little-endian.
    let pcm: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    info[18..34].copy_from_slice(&md5::compute(&pcm).0);
    info
}

/// FLAC en silencio: STREAMINFO con la duración del catálogo y todos sus frames.
pub fn build_flac(total_samples: u64) -> Vec<u8> {
    encode_flac(&vec![0; total_samples as usize], 0, false)
}

/// FLAC que conserva la numeración de tramas del original al que se le quitaron
/// las `missing_frames` primeras: lo que dejaba el recorte anterior a ADR-0030.
pub fn build_flac_missing_its_start(total_samples: u64, missing_frames: u32) -> Vec<u8> {
    encode_flac(&vec![0; total_samples as usize], missing_frames, false)
}

/// FLAC que suena `audible_samples` y termina en `silent_samples` de silencio
/// digital, lo que recorta el trimmer.
pub fn build_flac_with_silent_tail(audible_samples: u64, silent_samples: u64) -> Vec<u8> {
    let mut samples: Vec<i16> = (0..audible_samples)
        .map(|i| if (i / 50) % 2 == 0 { 8_000 } else { -8_000 })
        .collect();
    samples.resize((audible_samples + silent_samples) as usize, 0);
    encode_flac(&samples, 0, true)
}

fn encode_flac(samples: &[i16], first_frame: u32, constant_silence: bool) -> Vec<u8> {
    let total_samples = samples.len() as u64;
    let frames: Vec<Vec<u8>> = samples
        .chunks(BLOCK_SIZE as usize)
        .enumerate()
        .map(|(number, block)| flac_frame(first_frame + number as u32, block, constant_silence))
        .collect();

    let min_block = total_samples.min(BLOCK_SIZE as u64) as u16;
    let max_block = BLOCK_SIZE.min(total_samples as u32) as u16;
    let min_frame = frames.iter().map(Vec::len).min().unwrap_or(0) as u32;
    let max_frame = frames.iter().map(Vec::len).max().unwrap_or(0) as u32;

    let mut flac = Vec::new();
    flac.extend_from_slice(b"fLaC");
    flac.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]); // STREAMINFO, último bloque
    flac.extend_from_slice(&streaminfo(
        samples, min_block, max_block, min_frame, max_frame,
    ));
    for frame in frames {
        flac.extend_from_slice(&frame);
    }
    flac
}

/// JPEG mínimo con SOI, APP0, DQT, SOF0 (32x32) y SOS+EOI. Suficiente para que
/// el validador de dimensiones y el sanitizador lean un `image/jpeg` real con
/// ancho/alto > 0, sin necesitar ningún decodificador externo.
pub fn build_jpeg() -> Vec<u8> {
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

/// M4A mínimo (`ftyp`, `moov` con su `mvhd` y `mdat`): suficiente para etiquetar.
pub fn build_m4a(payload: usize) -> Vec<u8> {
    fn boxed(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        out
    }
    let mut mvhd = vec![0u8; 100];
    // Escala de tiempo y duración: un segundo.
    mvhd[12..16].copy_from_slice(&1_000u32.to_be_bytes());
    mvhd[16..20].copy_from_slice(&1_000u32.to_be_bytes());
    let mut out = boxed(b"ftyp", b"M4A \0\0\0\0M4A mp42isom");
    out.extend(boxed(b"moov", &boxed(b"mvhd", &mvhd)));
    out.extend(boxed(b"mdat", &vec![0x21; payload]));
    out
}
