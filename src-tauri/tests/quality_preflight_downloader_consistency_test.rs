//! Preflight & Downloader Consistency Test (100% Offline)
//!
//! Asserts that Preflight Queue Evaluation and Downloader Stream Resolution
//! adhere to the exact same Quality Decision engine and yield consistent decisions.

use syncify_core_domain::quality::{QualityDecisionKind, QualityPolicy};

#[test]
fn test_preflight_downloader_consistency_by_policy_mode() {
    struct Case {
        label: &'static str,
        strict_quality: bool,
        allow_lossy_fallback: bool,
        preflight_decision: QualityDecisionKind,
        downloader_decision: QualityDecisionKind,
        check_terminal: bool,
        expected_quality_fallback: Option<bool>,
        expected_effective_format: Option<&'static str>,
    }

    let cases = [
        Case {
            label: "estricto rechaza",
            strict_quality: true,
            allow_lossy_fallback: false,
            preflight_decision: QualityDecisionKind::RejectedQuality,
            downloader_decision: QualityDecisionKind::RejectedQuality,
            check_terminal: true,
            expected_quality_fallback: None,
            expected_effective_format: None,
        },
        Case {
            label: "opt-in permite",
            strict_quality: false,
            allow_lossy_fallback: true,
            preflight_decision: QualityDecisionKind::ReadyQualityFallback,
            downloader_decision: QualityDecisionKind::CompletedWithQualityFallback,
            check_terminal: false,
            expected_quality_fallback: Some(true),
            expected_effective_format: Some("aac"),
        },
    ];

    for case in cases {
        let requested_quality = "lossless";
        let candidate_quality = "high"; // lossy / AAC
        let candidate_codec = "AAC";
        let origin_service = "tidal";
        let target_service = "tidal";

        let preflight = QualityPolicy::evaluate_preflight(
            requested_quality,
            Some(candidate_quality),
            Some(candidate_codec),
            None,
            origin_service,
            target_service,
            case.strict_quality,
            case.allow_lossy_fallback,
        );

        let downloader = QualityPolicy::evaluate_stream_resolution(
            requested_quality,
            candidate_quality,
            candidate_codec,
            16,
            44100.0,
            origin_service,
            target_service,
            case.strict_quality,
            case.allow_lossy_fallback,
            320,
        );

        assert_eq!(
            preflight.decision, case.preflight_decision,
            "caso {}: preflight",
            case.label
        );
        assert_eq!(
            downloader.decision, case.downloader_decision,
            "caso {}: downloader",
            case.label
        );
        assert_eq!(
            preflight.quality_fallback_used, downloader.quality_fallback_used,
            "caso {}: fallback de calidad",
            case.label
        );
        assert_eq!(
            preflight.provider_fallback_used, downloader.provider_fallback_used,
            "caso {}: fallback de proveedor",
            case.label
        );
        assert_eq!(
            preflight.strict_quality, downloader.strict_quality,
            "caso {}: strict_quality",
            case.label
        );
        assert_eq!(
            preflight.allow_lossy_fallback, downloader.allow_lossy_fallback,
            "caso {}: allow_lossy_fallback",
            case.label
        );

        if case.check_terminal {
            assert!(
                !preflight.retryable,
                "caso {}: preflight terminal",
                case.label
            );
            assert!(
                !downloader.retryable,
                "caso {}: downloader terminal",
                case.label
            );
        }

        if let Some(expected) = case.expected_quality_fallback {
            assert_eq!(
                preflight.quality_fallback_used, expected,
                "caso {}: preflight usó fallback",
                case.label
            );
            assert_eq!(
                downloader.quality_fallback_used, expected,
                "caso {}: downloader usó fallback",
                case.label
            );
        }

        if let Some(expected) = case.expected_effective_format {
            assert_eq!(
                preflight.effective_format, expected,
                "caso {}: preflight nunca flac",
                case.label
            );
            assert_eq!(
                downloader.effective_format, expected,
                "caso {}: downloader nunca flac",
                case.label
            );
        }
    }
}
