//! #624: una entrega AAC/M4A de Tidal llega como MP4 fragmentado (`ftyp`,
//! `moov`, `moof`+`mdat`…) con `mvhd`/`mdhd` a duración 0 y sin `covr`. El
//! gate D05 la rechazaba con «cover art missing» y «duration 0.0s».
//!
//! El fixture se construye con átomos sintéticos mínimos (sin ffmpeg ni
//! ImageMagick): ftyp + moov (mvhd/trak/mvex) + dos fragmentos moof+mdat. El
//! primer `trun` declara la duración de cada muestra; el segundo se apoya en
//! el `default_sample_duration` del `tfhd`, que es lo que publica un init
//! DASH real.
//!
//! Contrato que se fija:
//! 1. La ruta de etiquetado de la entrega declara la duración del fragmento
//!    (no 0) y escribe `covr`; el gate con `require_cover=true` la acepta.
//! 2. Sin portada, el gate sigue rechazando con su razón (el verificador no
//!    se relaja): la entrega debe traerla.

use std::path::Path;

use syncify_tauri_lib::download::verification::{verify_delivery_snapshot, ExpectedDelivery};
use syncify_tauri_lib::services::mp4_writer::{
    apply_and_verify_mp4_tags, verify_mp4_tags, Mp4Metadata,
};
use tempfile::TempDir;

const SAMPLE_RATE: u32 = 44_100;
const SAMPLE_DURATION: u32 = 1_024;
const FIRST_FRAGMENT_SAMPLES: u32 = 100;
const SECOND_FRAGMENT_SAMPLES: u32 = 50;

/// PNG mínimo con la magia que valida `is_valid_image_payload`.
fn synthetic_png() -> Vec<u8> {
    vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13]
}

fn boxed(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + payload.len());
    bytes.extend_from_slice(&u32::try_from(8 + payload.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(fourcc);
    bytes.extend_from_slice(payload);
    bytes
}

fn full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.extend_from_slice(&((u32::from(version) << 24) | flags).to_be_bytes());
    body.extend_from_slice(payload);
    boxed(fourcc, &body)
}

fn mvhd() -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0u32.to_be_bytes()); // creation
    payload.extend_from_slice(&0u32.to_be_bytes()); // modification
    payload.extend_from_slice(&SAMPLE_RATE.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes()); // duration: DASH init
    payload.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate
    payload.extend_from_slice(&0x0100u16.to_be_bytes()); // volume
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&[0u8; 8]);
    payload.extend_from_slice(&[
        0x00, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x01, 0x00, 0x00, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x00, 0x00, 0x00,
    ]);
    payload.extend_from_slice(&[0u8; 24]);
    payload.extend_from_slice(&2u32.to_be_bytes()); // next_track_ID
    full_box(b"mvhd", 0, 0, &payload)
}

fn tkhd() -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0u32.to_be_bytes()); // creation
    payload.extend_from_slice(&0u32.to_be_bytes()); // modification
    payload.extend_from_slice(&1u32.to_be_bytes()); // track_ID
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes()); // duration: DASH init
    payload.extend_from_slice(&[0u8; 8]);
    payload.extend_from_slice(&0i16.to_be_bytes());
    payload.extend_from_slice(&0i16.to_be_bytes());
    payload.extend_from_slice(&0x0100u16.to_be_bytes());
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&[
        0x00, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x01, 0x00, 0x00, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x00, 0x00, 0x00,
    ]);
    payload.extend_from_slice(&0u32.to_be_bytes()); // width
    payload.extend_from_slice(&0u32.to_be_bytes()); // height
    full_box(b"tkhd", 0, 3, &payload)
}

fn mdhd() -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0u32.to_be_bytes()); // creation
    payload.extend_from_slice(&0u32.to_be_bytes()); // modification
    payload.extend_from_slice(&SAMPLE_RATE.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes()); // duration: DASH init
    payload.extend_from_slice(&0x55C4u16.to_be_bytes()); // language 'und'
    payload.extend_from_slice(&0u16.to_be_bytes());
    full_box(b"mdhd", 0, 0, &payload)
}

fn trex() -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1u32.to_be_bytes()); // track_ID
    payload.extend_from_slice(&1u32.to_be_bytes()); // default_sample_description_index
    payload.extend_from_slice(&SAMPLE_DURATION.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes()); // default_sample_size
    payload.extend_from_slice(&0u32.to_be_bytes()); // default_sample_flags
    full_box(b"trex", 0, 0, &payload)
}

fn tfhd(default_duration: u32) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1u32.to_be_bytes()); // track_ID
    payload.extend_from_slice(&default_duration.to_be_bytes());
    // default-base-is-moof (0x020000) | default_sample_duration (0x08)
    full_box(b"tfhd", 0, 0x020008, &payload)
}

fn trun(sample_count: u32, durations: Option<u32>, data_offset: i32) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&sample_count.to_be_bytes());
    payload.extend_from_slice(&data_offset.to_be_bytes());
    if let Some(duration) = durations {
        for _ in 0..sample_count {
            payload.extend_from_slice(&duration.to_be_bytes());
        }
    }
    // data-offset-present (0x1) | sample-duration-present (0x100)
    let flags = if durations.is_some() { 0x101 } else { 0x1 };
    full_box(b"trun", 0, flags, &payload)
}

fn moof_and_mdat(sequence: u32, sample_count: u32, explicit_durations: bool) -> Vec<u8> {
    let mfhd = full_box(b"mfhd", 0, 0, &sequence.to_be_bytes());
    let tfhd = tfhd(SAMPLE_DURATION);
    let trun_size = 8
        + 4
        + 4
        + 4
        + if explicit_durations {
            sample_count * 4
        } else {
            0
        };
    // moof header + mfhd + traf header + tfhd + trun; the mdat payload starts
    // right after the moof header + the mdat header.
    let moof_size = 8 + mfhd.len() + 8 + tfhd.len() + trun_size as usize;
    let data_offset = i32::try_from(moof_size + 8).unwrap();
    let trun = trun(
        sample_count,
        if explicit_durations {
            Some(SAMPLE_DURATION)
        } else {
            None
        },
        data_offset,
    );
    let traf = boxed(b"traf", &[tfhd, trun].concat());
    let moof = boxed(b"moof", &[mfhd, traf].concat());
    let mdat = boxed(b"mdat", &vec![0x21; sample_count as usize * 4]);
    [moof, mdat].concat()
}

/// Entrega como la real: init DASH con duración 0 y dos fragmentos, sin covr.
fn write_fragmented_m4a(path: &Path) {
    let ftyp = boxed(b"ftyp", b"M4A \0\0\0\0M4A mp42isom");
    let moov_children = [
        mvhd(),
        boxed(b"trak", &[tkhd(), boxed(b"mdia", &mdhd())].concat()),
        boxed(b"mvex", &trex()),
    ]
    .concat();
    let moov = boxed(b"moov", &moov_children);
    let first = moof_and_mdat(1, FIRST_FRAGMENT_SAMPLES, true);
    let second = moof_and_mdat(2, SECOND_FRAGMENT_SAMPLES, false);
    std::fs::write(path, [ftyp, moov, first, second].concat()).unwrap();
}

fn catalog_duration_ms() -> i64 {
    let samples = u64::from(FIRST_FRAGMENT_SAMPLES + SECOND_FRAGMENT_SAMPLES);
    ((samples * u64::from(SAMPLE_DURATION) * 1000) / u64::from(SAMPLE_RATE)) as i64
}

fn expected_delivery() -> ExpectedDelivery {
    ExpectedDelivery {
        title: "Fragmentada".to_string(),
        artist: "Artista".to_string(),
        album: Some("Álbum".to_string()),
        track_number: Some(1),
        disc_number: Some(1),
        catalog_duration_ms: Some(catalog_duration_ms()),
        isrc: None,
    }
}

fn metadata_with_cover(cover: Option<Vec<u8>>) -> Mp4Metadata {
    Mp4Metadata {
        title: "Fragmentada".to_string(),
        artist: "Artista".to_string(),
        album: "Álbum".to_string(),
        album_artist: Some("Artista".to_string()),
        track_number: 1,
        track_total: 1,
        disc_number: 1,
        disc_total: 1,
        cover_data: cover,
        cover_mime: Some("image/png".to_string()),
        ..Default::default()
    }
}

/// La entrega que producía el pipeline antes del arreglo: fragmentada, con
/// tags pero `mvhd`/`mdhd` a 0 y sin `covr`. El gate la rechaza con razón; el
/// test fija que el verificador no se relaja para tapar el defecto.
#[test]
fn legacy_fragmented_delivery_without_duration_or_cover_is_rejected() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("legacy_fragmented.m4a");
    write_fragmented_m4a(&path);

    let mut tag = mp4ameta::Tag::read_from_path(&path).expect("leer el init DASH sintético");
    tag.set_title("Fragmentada");
    tag.set_artist("Artista");
    tag.set_album("Álbum");
    tag.set_album_artist("Artista");
    tag.set_track_number(1);
    tag.set_disc_number(1);
    tag.set_total_discs(1);
    tag.write_to_path(&path).expect("escribir tags sin covr");

    let verification = verify_mp4_tags(&path, &metadata_with_cover(Some(synthetic_png())))
        .expect("releer los tags escritos");
    assert!(
        !verification.tags_match,
        "pedir covr y no encontrarlo no puede reportarse como verificado"
    );
    assert!(!verification.cover_present);
    assert!(
        verification
            .mismatches
            .iter()
            .any(|(tag, _, _)| tag == "COVER"),
        "el mismatch debe nombrar COVER: {:?}",
        verification.mismatches
    );

    let failures = verify_delivery_snapshot(&path, &expected_delivery(), None, true, 0.0, None)
        .expect_err("una entrega sin duración ni portada no pasa el gate");
    let reason = failures.into_failures().join("; ");
    assert!(
        reason.contains("cover art missing or invalid"),
        "motivo con portada ausente: {reason}"
    );
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo con duración 0: {reason}"
    );
}

#[test]
fn fragmented_delivery_with_cover_declares_duration_and_passes_gate() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("aac_fragmented.m4a");
    write_fragmented_m4a(&path);

    let report = apply_and_verify_mp4_tags(&path, &metadata_with_cover(Some(synthetic_png())))
        .expect("etiquetar y verificar la entrega fragmentada");
    assert!(report.cover_present, "covr debe existir tras etiquetar");

    let tag = mp4ameta::Tag::read_from_path(&path).expect("releer el M4A");
    assert!(
        tag.duration().as_secs_f64() > 3.0,
        "mvhd debe declarar la duración de los fragmentos: {:?}",
        tag.duration()
    );

    let verified = verify_delivery_snapshot(&path, &expected_delivery(), None, true, 0.0, None)
        .expect("la entrega fragmentada con portada pasa el gate D05");
    assert!(verified.delivered.has_valid_cover);
    assert_eq!(verified.parser_reads, 1);
}

#[test]
fn fragmented_delivery_without_cover_is_rejected_with_reason() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("aac_without_cover.m4a");
    write_fragmented_m4a(&path);
    apply_and_verify_mp4_tags(&path, &metadata_with_cover(None))
        .expect("los tags se escriben aunque no haya portada");

    let failures = verify_delivery_snapshot(&path, &expected_delivery(), None, true, 0.0, None)
        .expect_err("sin covr el gate debe rechazar la entrega");
    let reason = failures.into_failures().join("; ");
    assert!(
        reason.contains("cover art missing or invalid"),
        "motivo con portada ausente: {reason}"
    );
    assert!(
        !reason.contains("duration out of tolerance"),
        "la duración ya está declarada: {reason}"
    );
}
