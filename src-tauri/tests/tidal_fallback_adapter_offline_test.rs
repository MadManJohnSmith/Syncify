//! Offline Integration Test: Tidal Fallback Adapter & Quality Policies (S169 Audit Gate)
//!
//! Verifies that `allow_fallback = false` strictly enforces Lossless and rejects AAC
//! streams as `RejectedQuality`, while `allow_fallback = true` allows declared fallback.

use syncify_tauri_lib::services::tidal_pipeline::validate_tidal_codec;

#[test]
fn planned_codec_gate_rejects_strict_and_allows_declared_fallback() {
    for quality in ["LOSSLESS", "HI_RES_LOSSLESS", "24-192"] {
        assert!(validate_tidal_codec(quality, "AAC", false)
            .unwrap_err()
            .contains("RejectedQuality"));
        assert!(validate_tidal_codec(quality, "FLAC", false).is_ok());
        assert!(validate_tidal_codec(quality, "AAC", true).is_ok());
    }
}
