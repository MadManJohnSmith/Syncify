//! S177 Genre Sanitation - Case Deduplication & Delimiter Collapsing Test Suite
//!
//! Validates:
//! 1. Delimiter splitting and collapsing: ';', '/', multiple ';;', '//', ' ; / '.
//! 2. Case-insensitive deduplication: ["Rock", "rock", "ROCK", "Rock;"] -> ["Rock"].
//! 3. Proper formatting as standard semicolon-separated string.

use syncify_metadata_domain::{format_fused_genres, fuse_genres};

#[test]
fn test_case_insensitive_deduplication_variations() {
    let inputs = ["Rock", "rock", "ROCK", "Rock;", "  rock  ", "RoCk"];
    let fused = fuse_genres(&inputs);
    assert_eq!(fused, vec!["Rock".to_string()]);

    let formatted = format_fused_genres(&inputs).unwrap();
    assert_eq!(formatted, "Rock");
}

#[test]
fn test_delimiter_splitting_and_collapsing() {
    let inputs = [
        "Rock;;;Pop // / Disco / ; ",
        "  Indie Rock / Alternative Rock ; ; ",
        "Electronic/Ambient;;Downtempo",
    ];

    let fused = fuse_genres(&inputs);
    assert_eq!(
        fused,
        vec![
            "Rock".to_string(),
            "Pop".to_string(),
            "Disco".to_string(),
            "Indie Rock".to_string(),
            "Alternative Rock".to_string(),
            "Electronic".to_string(),
            "Ambient".to_string(),
            "Downtempo".to_string(),
        ]
    );

    let formatted = format_fused_genres(&inputs).unwrap();
    assert_eq!(
        formatted,
        "Rock; Pop; Disco; Indie Rock; Alternative Rock; Electronic; Ambient; Downtempo"
    );
}
