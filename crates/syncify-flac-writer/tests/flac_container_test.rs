//! MD5 de audio y `SEEKTABLE` de los FLAC que un proveedor sirve sin ellos.

use std::path::{Path, PathBuf};
use std::process::Command;
use syncify_flac_writer::{
    complete_flac_container, compute_pcm_stream_md5, flac_container_gaps, flac_first_frame_offset,
};
use tempfile::TempDir;

const SAMPLE_RATE: u64 = 44_100;

/// FLAC de 25 s como lo deja una descarga al vuelo: sin MD5 y sin tabla.
fn streamed_flac(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("streamed.flac");
    let status = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("sine=frequency=440:duration=25:sample_rate=44100")
        .args(["-ac", "2", "-c:a", "flac"])
        .arg(&path)
        .status()
        .expect("ffmpeg");
    assert!(status.success());
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[26..42].fill(0);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn frames(path: &Path) -> Vec<u8> {
    let bytes = std::fs::read(path).unwrap();
    bytes[flac_first_frame_offset(&bytes).unwrap()..].to_vec()
}

/// `(muestra, posición tras los metadatos, muestras del frame)` de cada punto,
/// leídos del bloque crudo.
fn seekpoints(path: &Path) -> Vec<(u64, usize, u64)> {
    let bytes = std::fs::read(path).unwrap();
    let mut pos = 4;
    while pos < bytes.len() {
        let kind = bytes[pos] & 0x7F;
        let length = u32::from_be_bytes([0, bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        let body = &bytes[pos + 4..pos + 4 + length as usize];
        if kind == 3 {
            return body
                .as_chunks::<18>()
                .0
                .iter()
                .map(|p| {
                    let sample = u64::from_be_bytes(p[..8].try_into().unwrap());
                    let offset = u64::from_be_bytes(p[8..16].try_into().unwrap());
                    let length = u16::from_be_bytes(p[16..].try_into().unwrap());
                    (sample, offset as usize, u64::from(length))
                })
                .collect();
        }
        if bytes[pos] & 0x80 != 0 {
            break;
        }
        pos += 4 + length as usize;
    }
    Vec::new()
}

#[test]
fn a_streamed_flac_gets_its_md5_and_a_seektable_that_points_at_frames() {
    let dir = TempDir::new().unwrap();
    let path = streamed_flac(&dir);
    let before = frames(&path);
    let gaps = flac_container_gaps(&path).unwrap();
    assert!(gaps.md5 && gaps.seektable);

    let completion = complete_flac_container(&path).unwrap();

    assert!(completion.filled.md5 && completion.filled.seektable);
    assert_eq!(completion.skipped, Vec::<String>::new());
    assert!(!flac_container_gaps(&path).unwrap().any());
    let audio = frames(&path);
    assert_eq!(audio, before, "los frames no se tocan");

    let tag = metaflac::Tag::read_from_path(&path).unwrap();
    let info = tag.get_streaminfo().unwrap();
    assert_eq!(info.total_samples, 25 * SAMPLE_RATE);
    assert_eq!(info.md5, compute_pcm_stream_md5(&path).unwrap().to_vec());

    let points = seekpoints(&path);
    assert_eq!(points.len(), 3, "uno por cada 10 s empezados");
    for (index, (sample, offset, length)) in points.into_iter().enumerate() {
        assert_eq!(audio[offset], 0xFF, "apunta a una cabecera de frame");
        assert_eq!(audio[offset + 1] & 0xFE, 0xF8);
        let wanted = index as u64 * 10 * SAMPLE_RATE;
        assert!((wanted..wanted + 2 * length).contains(&sample));
    }

    // Otra pasada no encuentra nada que hacer.
    let written = std::fs::read(&path).unwrap();
    assert!(!complete_flac_container(&path).unwrap().filled.any());
    assert_eq!(std::fs::read(&path).unwrap(), written);
}

/// Un MD5 sobre audio incompleto haría pasar por bueno un fichero truncado.
#[test]
fn truncated_audio_is_never_certified() {
    let dir = TempDir::new().unwrap();
    let path = streamed_flac(&dir);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();

    let completion = complete_flac_container(&path).unwrap();

    assert!(!completion.filled.any(), "{completion:?}");
    assert_eq!(completion.skipped.len(), 2);
    let gaps = flac_container_gaps(&path).unwrap();
    assert!(gaps.md5 && gaps.seektable);
}
