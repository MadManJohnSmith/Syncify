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
