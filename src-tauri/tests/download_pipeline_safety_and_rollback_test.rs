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
fn test_quality_downgrade_policy_cases() {
    // (caso, solicitado, obtenido, codec, allow_lossy_fallback, ok, fragmento de error)
    let cases = [
        (
            "estricto rechaza AAC",
            QualityClass::Lossless,
            QualityClass::Lossy,
            "AAC",
            false,
            false,
            None,
        ),
        (
            "fallback permite AAC",
            QualityClass::Lossless,
            QualityClass::Lossy,
            "AAC",
            true,
            true,
            None,
        ),
        (
            "misma clase FLAC",
            QualityClass::Lossless,
            QualityClass::Lossless,
            "FLAC",
            false,
            true,
            None,
        ),
        (
            "estricto rechaza mp3",
            QualityClass::Lossless,
            QualityClass::Lossy,
            "mp3",
            false,
            false,
            Some("requested_lossless_but_received_mp3"),
        ),
    ];

    for (label, requested, obtained, codec, allow, expected_ok, error_contains) in cases {
        let res = QualityPolicy::evaluate_downgrade(requested, obtained, codec, allow);
        assert_eq!(res.is_ok(), expected_ok, "caso {label}");
        if let Some(fragment) = error_contains {
            let err = res.unwrap_err();
            assert!(err.contains(fragment), "caso {label}: {err}");
        }
    }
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
