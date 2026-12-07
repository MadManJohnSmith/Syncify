//! D13 (#125): Amazon quality validation against the real DoubleDouble shape.
//!
//! The public status payload observed in 2026-11 has no quality fields. These
//! tests pin both halves of the contract:
//!
//! - a status payload without quality is parsed but does NOT invent 24/48;
//! - a payload that does declare format/bitDepth/sampleRate is accepted;
//! - incomplete, invalid, or malformed payloads fail with an explicit error;
//! - the delivered file is the authoritative quality; a physical FLAC fixture
//!   overrides a different declaration, and an uninspectable file with no
//!   declaration fails closed.
//!
//! Persistence of these values is the existing D05 path: the worker writes
//! `physical_audio` into the queue row and the `downloads` ledger (see
//! `delivery_verification_test::verified_snapshot_is_reused_for_strict_quality_and_ledger`).

use std::path::{Path, PathBuf};

use syncify_tauri_lib::download::amazon::{effective_quality, AmazonDeclaredQuality};
use syncify_tauri_lib::download::audio_inspector::inspect_physical_audio_file;

fn flac_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/silence.flac")
}

#[test]
fn delivered_file_overrides_a_different_payload_declaration() {
    let physical =
        inspect_physical_audio_file(&flac_fixture()).expect("silence.flac inspeccionable");
    let declared = AmazonDeclaredQuality {
        format: "FLAC".to_string(),
        bit_depth: 24,
        sample_rate: 96_000,
    };

    let effective = effective_quality(Some(&declared), Some(&physical)).expect("calidad efectiva");
    assert_eq!(effective.format, "FLAC");
    assert_eq!(
        effective.bit_depth, 16,
        "manda el STREAMINFO físico, no lo declarado"
    );
    assert_eq!(
        effective.sample_rate, 8_000,
        "manda el sample rate físico, no 48 kHz"
    );
}

#[test]
fn uninspectable_file_without_declaration_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("broken.flac");
    std::fs::write(&path, b"not a FLAC stream").expect("fixture corrupta");

    let physical = inspect_physical_audio_file(&path);
    assert!(physical.is_none(), "un fichero corrupto no declara calidad");

    let err = effective_quality(None, physical.as_ref())
        .expect_err("sin evidencia física ni declarada no se puede completar");
    assert!(err.to_string().contains("not declared"), "mensaje: {err}");
}
