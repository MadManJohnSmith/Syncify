//! ADR-0030: el recorte solo quita silencio digital (muestras cero) de los
//! bordes y deja un FLAC en el que buscar lleva al punto pedido.
//!
//! El audio se genera aquí con ffmpeg; nada sale de una biblioteca real.

use std::path::{Path, PathBuf};
use std::process::Command;

use syncify_flac_writer::inspect_and_verify_flac_stream;
use syncify_flac_writer::silence_trim::{
    read_flac_cut_trace, trim_digital_silence, DigitalSilenceLimits,
};

const RATE: usize = 44_100;
const BYTES_PER_SAMPLE: usize = 4; // estéreo de 16 bits
const LIMITS: DigitalSilenceLimits = DigitalSilenceLimits {
    min_secs: 2.0,
    keep_secs: 0.15,
};

fn has_ffmpeg() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|out| out.status.success())
}

fn ffmpeg(args: &[&str], path: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "ffmpeg {args:?} failed");
}

/// Muestras estéreo en FLAC, con el mismo códec que usa cualquier descarga.
fn encode(dir: &Path, name: &str, samples: &[i16]) -> PathBuf {
    let raw = dir.join(format!("{name}.raw"));
    let pcm: Vec<u8> = samples
        .iter()
        .flat_map(|sample| [sample.to_le_bytes(), sample.to_le_bytes()].concat())
        .collect();
    std::fs::write(&raw, pcm).unwrap();
    let flac = dir.join(format!("{name}.flac"));
    ffmpeg(
        &[
            "-f",
            "s16le",
            "-ar",
            "44100",
            "-ac",
            "2",
            "-i",
            raw.to_str().unwrap(),
        ],
        &flac,
    );
    flac
}

fn silence(secs: f64) -> Vec<i16> {
    vec![0; (secs * RATE as f64) as usize]
}

/// Señal que no se repite, para reconocer cada punto del audio.
fn sweep(secs: f64, amplitude: f64) -> Vec<i16> {
    (0..(secs * RATE as f64) as usize)
        .map(|n| {
            let t = n as f64 / RATE as f64;
            let value = amplitude * (std::f64::consts::TAU * (200.0 + 40.0 * t) * t).sin();
            // Nunca cero exacto: el borde del audio queda donde dice la prueba.
            if value >= 0.0 {
                value.ceil().max(1.0) as i16
            } else {
                value.floor() as i16
            }
        })
        .collect()
}

fn decode(path: &Path, seek_secs: Option<&str>) -> Vec<u8> {
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error"]);
    if let Some(secs) = seek_secs {
        command.args(["-ss", secs]);
    }
    let out = command
        .arg("-i")
        .arg(path)
        .args(["-f", "s16le", "-"])
        .output()
        .expect("decode");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn samples_of_ms(ms: i64) -> usize {
    ms as usize * RATE / 1000
}

#[test]
fn only_digital_silence_goes_and_seeking_lands_where_asked() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not available; skipping");
        return;
    }
    let dir = tempfile::TempDir::new().unwrap();
    let samples = [silence(3.5), sweep(25.0, 9_000.0), silence(4.0)].concat();
    let path = encode(dir.path(), "song", &samples);
    let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
    tag.set_vorbis("TITLE", vec!["Invented song"]);
    tag.set_vorbis(
        "LYRICS",
        vec!["[00:05.00]First <00:05.50>line\n[00:20.25]Last"],
    );
    tag.set_vorbis("UNSYNCEDLYRICS", vec!["First line\nLast"]);
    tag.add_picture(
        "image/png",
        metaflac::block::PictureType::CoverFront,
        vec![7; 300],
    );
    tag.write_to_path(&path).unwrap();
    let original = decode(&path, None);

    let edges = trim_digital_silence(&path, LIMITS)
        .unwrap()
        .expect("a trim");

    // Queda el margen pedido y menos de dos tramas (hasta 105 ms cada una según
    // la versión de ffmpeg): se quitan enteras y la última lleva ya música.
    assert!((3_140..=3_350).contains(&edges.start_ms), "{edges:?}");
    assert!((3_640..=3_850).contains(&edges.end_ms), "{edges:?}");

    let trimmed = decode(&path, None);
    // `start_ms` está redondeado: se busca el corte exacto a su alrededor.
    let from = (0..RATE / 500)
        .map(|n| samples_of_ms(edges.start_ms) + n)
        .find(|at| original[at * BYTES_PER_SAMPLE..].starts_with(&trimmed))
        .expect("the trimmed audio is a slice of the original");
    let rest = original.len() - from * BYTES_PER_SAMPLE - trimmed.len();
    assert!(original[..from * BYTES_PER_SAMPLE].iter().all(|b| *b == 0));
    assert!(original[original.len() - rest..].iter().all(|b| *b == 0));

    let report = inspect_and_verify_flac_stream(&path).unwrap();
    assert!(report.streaminfo_md5_valid && report.verified, "{report:?}");

    let tag = metaflac::Tag::read_from_path(&path).unwrap();
    let info = tag.get_streaminfo().unwrap();
    assert_eq!(
        info.total_samples as usize * BYTES_PER_SAMPLE,
        trimmed.len()
    );
    let comment = |key: &str| tag.get_vorbis(key).and_then(|mut v| v.next()).unwrap();
    assert_eq!(comment("TITLE"), "Invented song");
    assert_eq!(comment("UNSYNCEDLYRICS"), "First line\nLast");
    assert_eq!(
        comment("LYRICS"),
        syncify_lyrics_domain::shift_lrc_timestamps(
            "[00:05.00]First <00:05.50>line\n[00:20.25]Last",
            -edges.start_ms
        )
    );
    assert_eq!(tag.pictures().count(), 1);

    // Las tramas cuentan desde cero y la tabla de búsqueda apunta a cada una.
    assert_eq!(read_flac_cut_trace(&path).unwrap().start_ms, 0);
    let bytes = std::fs::read(&path).unwrap();
    let (audio_start, points) = seek_points(&bytes);
    assert_eq!(points.len(), 3, "one every 10 s: {points:?}");
    for (index, (sample, offset)) in points.iter().enumerate() {
        assert!(*sample as usize >= index * 10 * RATE, "{points:?}");
        let frame = &bytes[audio_start + *offset as usize..];
        assert_eq!(&frame[..2], [0xFF, 0xF8], "{points:?}");
    }
    for seconds in ["2", "11.5", "21"] {
        let at = (seconds.parse::<f64>().unwrap() * RATE as f64) as usize * BYTES_PER_SAMPLE;
        assert!(
            decode(&path, Some(seconds)) == trimmed[at..],
            "seeking to {seconds} s plays another point"
        );
    }

    // Una segunda pasada no encuentra nada.
    assert_eq!(trim_digital_silence(&path, LIMITS).unwrap(), None);
    assert_eq!(leftovers(dir.path()), 0);
}

/// Dónde empieza el audio y los puntos `(muestra, desplazamiento)` del SEEKTABLE.
fn seek_points(bytes: &[u8]) -> (usize, Vec<(u64, u64)>) {
    let number = |at: usize| u64::from_be_bytes(bytes[at..at + 8].try_into().unwrap());
    let mut points = Vec::new();
    let mut at = 4;
    loop {
        let len = u32::from_be_bytes([0, bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        let (kind, last) = (bytes[at] & 0x7F, bytes[at] & 0x80 != 0);
        at += 4;
        if kind == 3 {
            points = (at..at + len)
                .step_by(18)
                .map(|point| (number(point), number(point + 8)))
                .collect();
        }
        at += len;
        if last {
            return (at, points);
        }
    }
}

fn leftovers(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().contains("silencetrim")
        })
        .count()
}

/// Lo que el recorte anterior se comía: por debajo de -50 dB, pero no es cero.
#[test]
fn quiet_music_noise_and_short_silence_are_left_alone() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not available; skipping");
        return;
    }
    let dir = tempfile::TempDir::new().unwrap();
    let music = sweep(4.0, 9_000.0);
    let fade: Vec<i16> = (0..8 * RATE)
        .map(|n| {
            if n % 2 == 0 {
                60 - (n / 6_000) as i16
            } else {
                (n / 6_000) as i16 - 60
            }
        })
        .collect();
    let hiss: Vec<i16> = (0..5 * RATE).map(|n| (n % 3 == 0) as i16).collect();
    for (name, samples) in [
        ("fade", [music.clone(), fade].concat()),
        ("hiss", [hiss.clone(), music.clone(), hiss].concat()),
        (
            "short",
            [silence(1.5), music.clone(), silence(1.5)].concat(),
        ),
        ("only-silence", silence(6.0)),
        ("pause", [music.clone(), silence(6.0), music].concat()),
    ] {
        let path = encode(dir.path(), name, &samples);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(trim_digital_silence(&path, LIMITS).unwrap(), None, "{name}");
        assert!(
            std::fs::read(&path).unwrap() == before,
            "{name} was rewritten"
        );
    }
}

/// Solo el final: no hay nada que adelantar y las tramas no cambian de número.
#[test]
fn a_trimmed_end_does_not_move_the_start() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not available; skipping");
        return;
    }
    let dir = tempfile::TempDir::new().unwrap();
    let path = encode(
        dir.path(),
        "tail",
        &[sweep(6.0, 9_000.0), silence(5.0)].concat(),
    );
    let original = decode(&path, None);

    let edges = trim_digital_silence(&path, LIMITS)
        .unwrap()
        .expect("a trim");

    assert_eq!(edges.start_ms, 0);
    assert!(edges.end_ms > 4_500, "{edges:?}");
    let trimmed = decode(&path, None);
    assert!(original.starts_with(&trimmed));
    assert!(original[trimmed.len()..].iter().all(|b| *b == 0));
    // Recortado con el ajuste nuevo no se confunde con el recorte anterior.
    assert!(!read_flac_cut_trace(&path).unwrap().ends_on_whole_block);
}

#[test]
fn a_file_that_cannot_be_followed_frame_by_frame_is_not_touched() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not available; skipping");
        return;
    }
    let dir = tempfile::TempDir::new().unwrap();
    let path = encode(
        dir.path(),
        "damaged",
        &[sweep(3.0, 9_000.0), silence(4.0)].concat(),
    );
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = seek_points(&bytes).0 + 5_000;
    bytes[middle] ^= 0x55;
    std::fs::write(&path, &bytes).unwrap();

    assert!(trim_digital_silence(&path, LIMITS).is_err());
    assert!(std::fs::read(&path).unwrap() == bytes);
    assert_eq!(leftovers(dir.path()), 0);
}

/// Los ficheros que dejó el recorte anterior, con sus mismos comandos de ffmpeg.
#[test]
fn files_cut_by_the_previous_trim_are_recognised() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not available; skipping");
        return;
    }
    let dir = tempfile::TempDir::new().unwrap();
    let path = encode(dir.path(), "source", &sweep(20.0, 9_000.0));
    let untouched = read_flac_cut_trace(&path).unwrap();
    assert_eq!((untouched.start_ms, untouched.duration_ms), (0, 20_000));
    assert!(!untouched.ends_on_whole_block);

    let cut = |name: &str, window: &[&str]| {
        let out = dir.path().join(name);
        let mut args = vec!["-i", path.to_str().unwrap()];
        args.extend(window);
        args.extend([
            "-map",
            "0:a:0",
            "-c",
            "copy",
            "-map_metadata",
            "-1",
            "-f",
            "flac",
        ]);
        ffmpeg(&args, &out);
        syncify_flac_writer::finalize_flac_streaminfo_after_remux(&out).unwrap();
        read_flac_cut_trace(&out).unwrap()
    };
    let start = cut("start.flac", &["-ss", "3.35"]);
    assert!((3_200..=3_450).contains(&start.start_ms), "{start:?}");
    let end = cut("end.flac", &["-to", "15.2"]);
    assert_eq!(end.start_ms, 0);
    assert!(end.ends_on_whole_block, "{end:?}");
    assert!((15_100..=15_400).contains(&end.duration_ms), "{end:?}");
}
