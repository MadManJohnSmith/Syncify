//! TASK-7.1 / CR-8: the ReplayGain/R128 tag strings are produced by the shared
//! loudness domain (`AudioLoudnessMetrics` / `LoudnessStandard`).
//!
//! The inspector feeds BOTH the FLAC VorbisComments and the 0083 `tracks`
//! loudness columns, so this is the single place where the standards
//! (-18 LUFS ReplayGain 2.0, -23 LUFS EBU R128) must be applied — once, in the
//! domain — and not re-derived as format strings at the call site.

use syncify_core_domain::quality::AudioLoudnessMetrics;
use syncify_tauri_lib::download::audio_inspector::parse_ebur128_output;

fn metrics_from(
    analysis: &syncify_tauri_lib::download::audio_inspector::LoudnessAnalysis,
) -> AudioLoudnessMetrics {
    AudioLoudnessMetrics {
        integrated_lufs: analysis.integrated_lufs,
        true_peak_dbfs: analysis.true_peak_dbtp,
        loudness_range_lu: analysis.loudness_range_lu.unwrap_or(0.0),
    }
}

#[test]
fn digital_silence_never_produces_an_invalid_peak_tag() {
    // ffmpeg reports `-inf` true peak for digital silence.
    let silence = r#"
Summary:

  Integrated loudness:
    I:         -70.0 LUFS
    Threshold: -90.0 LUFS

  True peak:
    Peak:       -inf dBFS
"#;
    let analysis = parse_ebur128_output(silence, -18.0).expect("parse ebur128");
    assert_eq!(analysis.track_peak, 0.0);
    assert_eq!(analysis.replaygain_track_peak, "0.000000");

    // No Peak line at all falls back to the -0.1 dBFS floor, not to "NaN".
    let no_peak = r#"
Summary:

  Integrated loudness:
    I:         -14.2 LUFS
    Threshold: -24.3 LUFS
"#;
    let fallback = parse_ebur128_output(no_peak, -18.0).expect("parse ebur128");
    assert_eq!(fallback.true_peak_dbtp, -0.1);
    assert_eq!(
        fallback.replaygain_track_peak,
        metrics_from(&fallback).format_replaygain_track_peak()
    );
    assert!(!fallback.replaygain_track_peak.contains("NaN"));
}
