//! S177 Genre Hardening - Mood Descriptors Rejection Test Suite
//!
//! Validates that non-musical mood descriptors are stripped while real genres survive fusion.

use syncify_metadata_domain::fuse_genres;

#[test]
fn test_fuse_genres_strips_moods_and_retains_valid_genres() {
    let input = [
        "Rock; Energetic; Melancholy; Post-Punk",
        "Happy; Indie Pop; Upbeat; Dream Pop",
        "Smooth; Jazz; Mellow; Soul",
    ];

    let fused = fuse_genres(&input);
    assert_eq!(
        fused,
        vec![
            "Rock".to_string(),
            "Post-Punk".to_string(),
            "Indie Pop".to_string(),
            "Dream Pop".to_string(),
            "Jazz".to_string(),
            "Soul".to_string(),
        ]
    );
}
