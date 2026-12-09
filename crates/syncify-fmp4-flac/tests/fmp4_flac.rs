//! Verificación offline del conversor con un fMP4-FLAC real y pequeño
//! (generado con ffmpeg: 2 s de seno, 44.1 kHz, 16 bits, 4 fragmentos).

use std::fs::File;
use std::path::{Path, PathBuf};

use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use syncify_fmp4_flac::{
    convert_fmp4_to_flac, demux_segment, read_flac_header, read_init, write_flac_header,
    Fmp4FlacError,
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny-fmp4-flac.m4a")
}

/// Divide el fichero en (init, segmentos moof+mdat).
fn split_segments(data: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut init: Vec<u8> = Vec::new();
    let mut segments: Vec<Vec<u8>> = Vec::new();
    let mut current: Option<Vec<u8>> = None;
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        if size < 8 || pos + size > data.len() {
            break;
        }
        let typ = &data[pos + 4..pos + 8];
        let end = pos + size;
        match typ {
            b"moof" => current = Some(data[pos..end].to_vec()),
            b"mdat" => {
                if let Some(mut seg) = current.take() {
                    seg.extend_from_slice(&data[pos..end]);
                    segments.push(seg);
                }
            }
            _ => {
                if segments.is_empty() && current.is_none() {
                    init.extend_from_slice(&data[pos..end]);
                }
            }
        }
        pos = end;
    }
    (init, segments)
}

/// Offset del primer byte de audio: el payload del primer `mdat`. El `trun`
/// del fixture apunta ahí (data_offset = tamaño del moof + 8).
fn first_audio_offset(data: &[u8]) -> usize {
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        if &data[pos + 4..pos + 8] == b"mdat" {
            return pos + 8;
        }
        pos += size;
    }
    panic!("el fixture no trae mdat");
}

/// Offset del tamaño de la primera muestra en el primer `trun` del fixture.
fn first_sample_size_offset(data: &[u8]) -> usize {
    let payload = data.windows(4).position(|w| w == b"trun").expect("trun") + 4;
    let flags = u32::from_be_bytes(data[payload..payload + 4].try_into().unwrap()) & 0xFF_FFFF;
    assert_eq!(flags, 0x201, "trun con data_offset y tamaño por muestra");
    payload + 4 + 4 + 4 // version/flags, sample_count, data_offset
}

/// Copia del fixture con otro total_samples (los 36 bits bajos del campo
/// empaquetado) en el STREAMINFO que el init lleva dentro de `dfLa`.
fn with_declared_total(data: &[u8], total: u64) -> Vec<u8> {
    // fourcc dfLa, version/flags, cabecera de bloque y 10 bytes de STREAMINFO.
    let at = data.windows(4).position(|w| w == b"dfLa").expect("dfLa") + 4 + 4 + 4 + 10;
    let mut out = data.to_vec();
    let packed = u64::from_be_bytes(out[at..at + 8].try_into().unwrap());
    let packed = (packed & !0xF_FFFF_FFFF) | total;
    out[at..at + 8].copy_from_slice(&packed.to_be_bytes());
    out
}

fn decode_flac_samples(path: &Path) -> u64 {
    let file = File::open(path).expect("open flac");
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .expect("probe flac");
    let mut format = probed.format;
    let params = format
        .default_track()
        .expect("default track")
        .codec_params
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .expect("flac decoder");
    let mut total = 0u64;
    while let Ok(packet) = format.next_packet() {
        match decoder.decode(&packet) {
            Ok(audio) => total += audio.frames() as u64,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }
    total
}

#[test]
fn segments_convert_to_a_native_flac_that_decodes_identically() {
    let data = std::fs::read(fixture()).expect("read fixture");
    let (init, segments) = split_segments(&data);
    assert_eq!(segments.len(), 4, "el fixture debe traer 4 fragmentos");

    let info = read_init(&init).expect("init FLAC");
    assert_eq!(info.sample_rate, 44_100);
    assert_eq!(info.channels, 2);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(info.total_samples, 88_200);

    // Un directorio propio por ejecución: dos procesos de test a la vez
    // (cargo-mutants -j N, dos worktrees) no deben leer el FLAC del otro.
    let dir = tempfile::tempdir().expect("tempdir");
    let by_segments = dir.path().join("by-segments.flac");
    let mut out: Vec<u8> = Vec::new();
    write_flac_header(&mut out, &info).expect("header");
    let mut samples = 0u64;
    for segment in &segments {
        samples += demux_segment(&init, segment, &mut |frame| {
            out.extend_from_slice(frame);
            Ok(())
        })
        .expect("demux segment");
    }
    std::fs::write(&by_segments, &out).expect("write flac");
    assert_eq!(samples, 88_200);
    assert_eq!(decode_flac_samples(&by_segments), 88_200);

    let converted = dir.path().join("converted.flac");
    let converted_samples =
        convert_fmp4_to_flac(&fixture(), &converted).expect("convert whole file");
    assert_eq!(converted_samples, 88_200);
    assert_eq!(decode_flac_samples(&converted), 88_200);

    // Ambas rutas (por segmento y fichero completo) deben producir el mismo
    // FLAC: misma cabecera y mismos frames.
    assert_eq!(
        std::fs::read(&by_segments).unwrap(),
        std::fs::read(&converted).unwrap()
    );
}

/// Un primer paquete que no empieza por el sync code de FLAC se rechaza en las
/// dos rutas (segmento a segmento y fichero completo) en vez de escribir bytes
/// que no son audio: roto en cualquiera de sus dos bytes o cortado a uno solo.
#[test]
fn a_first_packet_without_flac_sync_is_rejected_on_both_paths() {
    let original = std::fs::read(fixture()).expect("read fixture");
    let audio = first_audio_offset(&original);
    assert_eq!(&original[audio..audio + 2], &[0xFF, 0xF8], "frame FLAC");
    let size_at = first_sample_size_offset(&original);

    let mut first_byte = original.clone();
    first_byte[audio] = 0x00;
    let mut second_byte = original.clone();
    second_byte[audio + 1] = 0x00;
    let mut one_byte = original.clone();
    one_byte[size_at..size_at + 4].copy_from_slice(&1u32.to_be_bytes());

    let dir = tempfile::tempdir().expect("tempdir");
    for (case, data) in [
        ("primer byte del sync", first_byte),
        ("segundo byte del sync", second_byte),
        ("paquete de un byte", one_byte),
    ] {
        let (init, segments) = split_segments(&data);
        let by_segment = demux_segment(&init, &segments[0], &mut |_| Ok(()));
        // Rechazado por la comprobación del sync, no por el demuxer.
        assert!(
            matches!(&by_segment, Err(Fmp4FlacError::Segment(m)) if m.contains("sync")),
            "{case}: {by_segment:?}"
        );

        let src = dir.path().join("broken.m4a");
        std::fs::write(&src, &data).expect("write");
        let whole = convert_fmp4_to_flac(&src, &dir.path().join("broken.flac"));
        assert!(
            matches!(&whole, Err(Fmp4FlacError::Segment(m)) if m.contains("sync")),
            "{case}: {whole:?}"
        );
    }
}

/// El STREAMINFO del init se copia tal cual: solo un total desconocido (0) se
/// rellena con las muestras realmente escritas; uno declarado se respeta.
#[test]
fn convert_fills_in_an_unknown_total_and_keeps_a_declared_one() {
    let original = std::fs::read(fixture()).expect("read fixture");
    let dir = tempfile::tempdir().expect("tempdir");
    for (declared, expected) in [(0u64, 88_200u64), (1_000, 1_000)] {
        let src = dir.path().join("declared.m4a");
        std::fs::write(&src, with_declared_total(&original, declared)).expect("write");
        let dst = dir.path().join("declared.flac");
        let written = convert_fmp4_to_flac(&src, &dst).expect("convert");
        assert_eq!(written, 88_200, "declarado {declared}");

        let info = read_flac_header(&mut File::open(&dst).expect("open")).expect("header");
        assert_eq!(info.total_samples, expected, "declarado {declared}");
        assert_eq!(
            (info.sample_rate, info.channels, info.bits_per_sample),
            (44_100, 2, 16),
            "declarado {declared}"
        );
    }
}

/// `convert_fmp4_to_flac` busca el init en los primeros 4 MiB: un `moov`
/// detrás de 2 MiB de cajas iniciales se encuentra igual, y la salida es la
/// misma que sin ellas.
#[test]
fn convert_finds_the_init_behind_large_leading_boxes() {
    let original = std::fs::read(fixture()).expect("read fixture");
    let ftyp_len = u32::from_be_bytes(original[0..4].try_into().unwrap()) as usize;
    let free_len = 2 * 1024 * 1024;
    let mut padded = original[..ftyp_len].to_vec();
    padded.extend_from_slice(&(free_len as u32).to_be_bytes());
    padded.extend_from_slice(b"free");
    padded.resize(ftyp_len + free_len, 0);
    padded.extend_from_slice(&original[ftyp_len..]);

    let dir = tempfile::tempdir().expect("tempdir");
    let src = dir.path().join("padded.m4a");
    std::fs::write(&src, &padded).expect("write");
    let plain = dir.path().join("plain.flac");
    let behind = dir.path().join("behind.flac");
    assert_eq!(
        convert_fmp4_to_flac(&fixture(), &plain).expect("plain"),
        88_200
    );
    assert_eq!(convert_fmp4_to_flac(&src, &behind).expect("behind"), 88_200);
    assert_eq!(
        std::fs::read(&behind).unwrap(),
        std::fs::read(&plain).unwrap()
    );
}
