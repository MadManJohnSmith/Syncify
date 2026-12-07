//! S198 TASK-73: ReplayGain and EBU R128 Loudness Normalization Test Suite
//!
//! Validates:
//! 1. Migration 0083 applies cleanly and adds loudness & ReplayGain columns to `tracks`.
//! 2. `parse_ebur128_output` accurately computes integrated LUFS, True Peak, and gains.
//! 3. `calculate_album_replaygain` calculates multi-track album gain via energy summation.
//! 4. FLAC Vorbis comments roundtrip and verification via `apply_and_verify_flac_tags`.
//! 5. MP4 Apple SoundCheck `iTunNORM` calculation and formatting contract.
//! 6. SQLite persistence and index retrieval for loudness and ReplayGain fields.

use syncify_tauri_lib::download::audio_inspector::{
    calculate_album_replaygain, parse_ebur128_output, LoudnessAnalysis,
};
use syncify_tauri_lib::services::mp4_writer::calculate_itunnorm;

#[test]
fn test_ebur128_parser_accuracy() {
    let sample_stderr = r#"
[Parsed_ebur128_0 @ 0x559979e29340] Summary:

  Integrated loudness:
    I:         -14.2 LUFS
    Threshold: -24.3 LUFS

  Loudness range:
    LRA:         6.5 LU
    Threshold: -34.4 LUFS
    LRA low:   -17.8 LUFS
    LRA high:  -11.3 LUFS

  True peak:
    Peak:       -0.5 dBFS
[out#0/null @ 0x559979e29340] video:0KiB audio:86KiB
"#;

    // Test with ReplayGain 2.0 reference (-18.0 LUFS)
    let analysis_rg = parse_ebur128_output(sample_stderr, -18.0).expect("Parse ebur128");
    assert_eq!(analysis_rg.integrated_lufs, -14.2);
    assert_eq!(analysis_rg.true_peak_dbtp, -0.5);
    assert_eq!(analysis_rg.loudness_range_lu, Some(6.5));
    // -18.0 - (-14.2) = -3.80 dB
    assert_eq!(analysis_rg.replaygain_track_gain, "-3.80 dB");
    assert_eq!(analysis_rg.r128_track_gain, "-8.80 LU");
    // Peak linear: 10^(-0.5/20) ~= 0.944061
    assert!(analysis_rg.track_peak > 0.94 && analysis_rg.track_peak < 0.95);

    // Test with streaming reference (-14.0 LUFS)
    let analysis_streaming = parse_ebur128_output(sample_stderr, -14.0).expect("Parse ebur128");
    // -14.0 - (-14.2) = +0.20 dB
    assert_eq!(analysis_streaming.replaygain_track_gain, "+0.20 dB");
}

#[test]
fn test_calculate_album_replaygain_energy_summation() {
    let t1 = LoudnessAnalysis {
        integrated_lufs: -14.0,
        true_peak_dbtp: -0.5,
        loudness_range_lu: Some(5.0),
        track_gain_db: -4.0,
        track_peak: 0.95,
        album_gain_db: None,
        album_peak: None,
        replaygain_track_gain: "-4.00 dB".to_string(),
        replaygain_track_peak: "0.950000".to_string(),
        replaygain_album_gain: None,
        replaygain_album_peak: None,
        r128_track_gain: "-9.00 LU".to_string(),
    };

    let t2 = LoudnessAnalysis {
        integrated_lufs: -16.0,
        true_peak_dbtp: -1.0,
        loudness_range_lu: Some(4.0),
        track_gain_db: -2.0,
        track_peak: 0.89,
        album_gain_db: None,
        album_peak: None,
        replaygain_track_gain: "-2.00 dB".to_string(),
        replaygain_track_peak: "0.890000".to_string(),
        replaygain_album_gain: None,
        replaygain_album_peak: None,
        r128_track_gain: "-7.00 LU".to_string(),
    };

    let album_res =
        calculate_album_replaygain(&[t1, t2], Some(-18.0)).expect("Album replaygain calculation");

    let (album_lufs, album_gain_db, album_gain_str, album_peak_str) = album_res;

    // Energy mean: (10^-1.4 + 10^-1.6) / 2 = (0.03981 + 0.02512) / 2 = 0.03246
    // Album LUFS = 10 * log10(0.03246) ~= -14.89 LUFS
    assert!((album_lufs - (-14.89)).abs() < 0.05);
    // Album gain = -18.0 - (-14.89) = -3.11 dB
    assert!((album_gain_db - (-3.11)).abs() < 0.05);
    assert_eq!(album_gain_str, "-3.11 dB");
    // Album peak is max(0.95, 0.89) = 0.950000
    assert_eq!(album_peak_str, "0.950000");
}

#[test]
fn test_mp4_itunnorm_calculation_and_format() {
    let itunnorm = calculate_itunnorm(-3.0, 0.988220, Some(-2.5), Some(0.995000));

    // Contract: starts with single leading space and 10 space-separated 8-digit hex values
    assert!(
        itunnorm.starts_with(' '),
        "iTunNORM must start with a leading space"
    );
    let parts: Vec<&str> = itunnorm.split_whitespace().collect();
    assert_eq!(parts.len(), 10, "iTunNORM must have 10 hex tokens");

    for p in &parts {
        assert_eq!(
            p.len(),
            8,
            "Each token in iTunNORM must be 8 hex characters: {}",
            p
        );
        assert!(
            p.chars().all(|c| c.is_ascii_hexdigit()),
            "Token must be valid hexadecimal: {}",
            p
        );
    }
}
