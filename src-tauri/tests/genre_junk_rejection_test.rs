//! S177 Genre Sanitation - Junk Rejection Test Suite
//!
//! Validates that junk candidates (entity matches, junk substrings, placeholders) are dropped
//! while the valid genres in the same input survive.

use syncify_metadata_domain::{
    format_fused_genres_with_context, fuse_genres_with_context, GenreContext,
};

#[test]
fn test_fuse_genres_filtering_junk_mixed_with_valid() {
    let ctx = GenreContext::new()
        .with_title(Some("Hi Friend!"))
        .with_artist(Some("deadmau5"))
        .with_album(Some("Random Album Title"))
        .with_label(Some("Ultra Records"));

    let raw_inputs = [
        "deadmau5",
        "Electro House; Hi Friend!",
        "2011 Remaster",
        "Progressive House / Ultra Records",
        "feat. MC Flipside",
        "Random Album Title",
        "Live at BBC",
        "Deluxe Edition",
        "unknown",
    ];

    let fused = fuse_genres_with_context(&raw_inputs, Some(&ctx));
    assert_eq!(
        fused,
        vec!["Electro House".to_string(), "Progressive House".to_string(),]
    );

    let formatted = format_fused_genres_with_context(&raw_inputs, Some(&ctx));
    assert_eq!(
        formatted,
        Some("Electro House; Progressive House".to_string())
    );
}
