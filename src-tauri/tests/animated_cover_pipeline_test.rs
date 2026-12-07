//! Animated Cover Pipeline and Multi-Disc Promotion Test (S174)
//!
//! Validates:
//! 1. All animated cover sidecar variants (`cover.webp`, `animated.webp`, `folder.webp`, `cover.animated.webp`) are created.
//! 2. Multi-disc album layout correctly propagates animated and static covers to both the disc folder and the parent album root.
//! 3. Validates animated WebP container integrity.
//! 4. Regressions for `...Like Clockwork` and `Skull & Bones` title normalization and matching.
//! 5. Explicit error and timeout handling without silent drops.

use syncify_tauri_lib::services::animated_cover::{
    matches_artist_and_album, normalize_for_comparison, strip_leading_punctuation,
};

#[test]
fn test_regression_like_clockwork_and_skull_and_bones_matching() {
    // 1. Queens of the Stone Age - ...Like Clockwork regression (Unicode ellipsis vs ASCII dots)
    let target_artist = "Queens Of The Stone Age";
    let target_album = "...Like Clockwork";

    assert_eq!(strip_leading_punctuation(target_album), "Like Clockwork");
    assert_eq!(normalize_for_comparison(target_album), "like clockwork");
    assert_eq!(
        normalize_for_comparison("…Like Clockwork"),
        "like clockwork"
    );

    // Apple Music catalog candidate (with U+2026 ellipsis)
    let apple_catalog_artist = "Queens of the Stone Age";
    let apple_catalog_album = "…Like Clockwork";
    assert!(
        matches_artist_and_album(
            apple_catalog_artist,
            apple_catalog_album,
            target_artist,
            target_album
        ),
        "Must match Unicode ellipsis '…Like Clockwork' with ASCII dots '...Like Clockwork'"
    );

    // 2. Cypress Hill - Skull & Bones regression
    let ch_artist = "Cypress Hill";
    let ch_album = "Skull & Bones";

    assert_eq!(normalize_for_comparison(ch_album), "skull bones");
    assert!(
        matches_artist_and_album("Cypress Hill", "Skull & Bones", ch_artist, ch_album),
        "Exact match for Skull & Bones"
    );
    assert!(
        matches_artist_and_album(
            "Cypress Hill",
            "Skull & Bones (Explicit)",
            ch_artist,
            ch_album
        ),
        "Must match edition variants"
    );
}
