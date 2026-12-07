//! Integration tests for Tidal Single Track E2E Pipeline in `src-tauri` (Corte 2)

use syncify_core_domain::quality::{QualityClass, QualityPolicy};
use syncify_tauri_lib::services::tidal_pipeline::sanitize_filename_component;

#[tokio::test]
async fn test_sanitize_filename_component() {
    assert_eq!(
        sanitize_filename_component("Artist / Name: 2024?"),
        "Artist _ Name_ 2024_"
    );
    assert_eq!(sanitize_filename_component(".."), "Unknown");
    assert_eq!(
        sanitize_filename_component("Standard Track Title"),
        "Standard Track Title"
    );
}

#[tokio::test]
async fn test_quality_policy_rejection_in_pipeline() {
    let result = QualityPolicy::evaluate_downgrade(
        QualityClass::Lossless,
        QualityClass::Lossy,
        "MP3",
        false,
    );
    assert!(result.is_err());
    let err_msg = result.unwrap_err();
    assert!(err_msg.contains("requested_lossless_but_received_mp3"));

    let fallback_allowed =
        QualityPolicy::evaluate_downgrade(QualityClass::Lossless, QualityClass::Lossy, "MP3", true);
    assert!(fallback_allowed.is_ok());
}
