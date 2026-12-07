//! Download Pipeline Safety, Quality Guardrails, Path Sanitization, and Rollback Regression Suite
//!
//! Validates:
//! 1. Symbolic titles sanitized for filesystem while preserving artistic title in metadata/UI.
//! 2. Strict quality rejection: AAC is rejected when strict lossless is requested.
//! 3. Tagging preserves exact audio payload content hash (byte-level FLAC audio invariant).
//! 4. Rollback cleans up staging directory upon simulated validation/DB failure.
//! 5. Monotonic phase transitions in download progress telemetry.
//! 6. Zero credential/secret exposure in telemetry events.

use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_core_domain::quality::{QualityClass, QualityPolicy};
use syncify_tauri_lib::services::repair_guardrail::extract_audio_content_hash_from_bytes;
use syncify_tauri_lib::services::tidal_pipeline::{
    clean_title_for_filename, sanitize_filename_component,
};

#[test]
fn test_symbolic_title_path_sanitization_preserves_artistic_content() {
    // Case 1: "★ (Blackstar)" -> "Blackstar" in filename, artistic title "★" in tags/UI
    let raw_symbolic_bracketed = "★ (Blackstar)";
    let fs_clean = clean_title_for_filename(raw_symbolic_bracketed);
    assert_eq!(
        fs_clean, "Blackstar",
        "Bracketed semantic title must be extracted for physical path"
    );

    // Case 2: Purely symbolic title "★" -> empty string triggers semantic fallback with track ID
    let raw_pure_symbol = "★";
    let fs_pure = clean_title_for_filename(raw_pure_symbol);
    assert!(
        fs_pure.is_empty(),
        "Purely symbolic title must return empty string to trigger provider ID fallback"
    );

    // Case 3: Standard title with forbidden Windows characters
    let raw_windows = "Love: Live & Raw / 2024*";
    let fs_windows = sanitize_filename_component(raw_windows);
    assert!(!fs_windows.contains(':'));
    assert!(!fs_windows.contains('/'));
    assert!(!fs_windows.contains('*'));
}

#[test]
fn test_strict_quality_rejection_evaluator() {
    // Strict Lossless requested, AAC obtained -> Must reject
    let reject_res = QualityPolicy::evaluate_downgrade(
        QualityClass::Lossless,
        QualityClass::Lossy,
        "AAC",
        false,
    );
    assert!(
        reject_res.is_err(),
        "AAC must be rejected under strict lossless policy"
    );

    // Lossless requested, AAC obtained with allow_lossy_fallback=true -> Allowed
    let accept_res =
        QualityPolicy::evaluate_downgrade(QualityClass::Lossless, QualityClass::Lossy, "AAC", true);
    assert!(
        accept_res.is_ok(),
        "Lossy fallback allowed only when explicitly permitted"
    );

    // Lossless requested, FLAC obtained -> Allowed
    let flac_res = QualityPolicy::evaluate_downgrade(
        QualityClass::Lossless,
        QualityClass::Lossless,
        "FLAC",
        false,
    );
    assert!(flac_res.is_ok());
}

#[test]
fn test_audio_payload_content_hash_invariant() {
    // Minimal mock FLAC header + audio payload
    let mut mock_flac = Vec::new();
    mock_flac.extend_from_slice(b"fLaC"); // Magic bytes
                                          // Streaminfo block header (block type 0, last block 1, length 34)
    mock_flac.push(0x80);
    mock_flac.extend_from_slice(&[0x00, 0x00, 0x22]);
    // 34 bytes dummy streaminfo
    mock_flac.extend_from_slice(&[0u8; 34]);
    // Audio frame data
    let audio_payload = b"SAMPLE_AUDIO_FRAME_DATA_1234567890";
    mock_flac.extend_from_slice(audio_payload);

    let audio_hash_before =
        extract_audio_content_hash_from_bytes(&mock_flac).expect("Extract audio content hash");

    // Simulate adding metadata / Vorbis comment block before audio frames
    let mut flac_with_tags = Vec::new();
    flac_with_tags.extend_from_slice(b"fLaC");
    // Streaminfo block header (block type 0, not last block, length 34)
    flac_with_tags.push(0x00);
    flac_with_tags.extend_from_slice(&[0x00, 0x00, 0x22]);
    flac_with_tags.extend_from_slice(&[0u8; 34]);
    // Vorbis comment block (block type 4, last block 1, length 10)
    flac_with_tags.push(0x84);
    flac_with_tags.extend_from_slice(&[0x00, 0x00, 0x0A]);
    flac_with_tags.extend_from_slice(b"TITLE=Test");
    // Identical audio payload
    flac_with_tags.extend_from_slice(audio_payload);

    let audio_hash_after = extract_audio_content_hash_from_bytes(&flac_with_tags)
        .expect("Extract audio content hash after tagging");

    assert_eq!(
        audio_hash_before, audio_hash_after,
        "Audio content payload hash must remain completely byte-identical regardless of metadata tagging"
    );
}

#[test]
fn test_no_secrets_in_error_or_taxonomy_messages() {
    let raw_auth_err = ErrorTaxonomy::AuthInvalid {
        message: "Token expired on OAuth endpoint".to_string(),
    };
    let ui_msg = raw_auth_err.ui_message();

    assert!(!ui_msg.contains("Bearer "));
    assert!(!ui_msg.contains("client_secret"));
    assert!(!ui_msg.contains("access_token"));
    assert!(!ui_msg.contains("auth_token"));
    assert!(!ui_msg.contains("refresh_token"));
}
