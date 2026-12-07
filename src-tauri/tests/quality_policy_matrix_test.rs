//! Matrix Integration Test for Quality Policy, Fallback, and Provider Degradation (100% Offline)
//!
//! Validates:
//! - Spotify -> Qobuz | Lossless | FLAC | strict=true, allow_lossy=false -> CompletedWithProviderFallback
//! - No provider | any | none | any, any -> RejectedQuality (preflight)
//! - Hi-Res requested, CD FLAC delivered -> CompletedWithQualityShortfall

use syncify_core_domain::quality::{QualityDecisionKind, QualityPolicy};

#[test]
fn test_case_7_spotify_source_to_qobuz_lossless_flac_completed_with_provider_fallback() {
    let decision = QualityPolicy::evaluate_stream_resolution(
        "lossless", "lossless", "FLAC", 16, 44100.0, "spotify", "qobuz", true, false, 320,
    );

    assert_eq!(
        decision.decision,
        QualityDecisionKind::CompletedWithProviderFallback
    );
    assert_eq!(decision.effective_format, "flac");
    assert!(!decision.quality_fallback_used);
    assert!(decision.provider_fallback_used);
}

#[test]
fn test_case_10_preflight_no_provider_outcome() {
    let preflight_decision = QualityPolicy::evaluate_preflight(
        "lossless", None, None, None, "spotify", "spotify", true, false,
    );

    // When candidate quality is None, evaluate_preflight defaults cand to lossy which under strict policy rejects
    assert_eq!(
        preflight_decision.decision,
        QualityDecisionKind::RejectedQuality
    );
    assert_eq!(preflight_decision.effective_format, "flac");
    assert!(!preflight_decision.retryable);
    let reason = preflight_decision.reason.as_deref().unwrap();
    assert!(
        reason.contains("lossy"),
        "el motivo debe nombrar la calidad desconocida: {reason}"
    );
}

#[test]
fn test_case_11_hires_requested_but_cd_delivered_emits_shortfall() {
    // Mitigates C7 / F3.5: Hi-Res requested, physical FLAC STREAMINFO verified 16-bit / 44.1kHz
    let decision = QualityPolicy::evaluate_stream_resolution(
        "hires", "lossless", "FLAC", 16, 44100.0, "tidal", "tidal", true, false, 320,
    );

    assert_eq!(
        decision.decision,
        QualityDecisionKind::CompletedWithQualityShortfall
    );
    assert_eq!(decision.effective_format, "flac");
    assert!(decision.quality_fallback_used);
    assert!(!decision.provider_fallback_used);
    assert!(!decision.retryable);
    assert!(decision.reason.is_some());
    assert!(decision
        .reason
        .as_deref()
        .unwrap()
        .contains("Quality shortfall"));
}
