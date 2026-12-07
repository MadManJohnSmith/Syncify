//! S177 Genre Hardening - Metadata Artifacts, Contexts, and Isolated Terms Rejection Test Suite
//!
//! Validates:
//! 1. Rejection of 14 metadata artifacts and user tags.
//! 2. Rejection of 10 usage contexts, playlists, charts, and media types.
//! 3. Rejection of 3 isolated language/continent terms.

use syncify_metadata_domain::is_valid_genre;

#[test]
fn test_metadata_artifacts_contexts_and_isolated_terms_rejected() {
    // (categoría, entradas): cada entrada debe rechazarse como género.
    let cases: [(&str, &[&str]); 3] = [
        (
            "metadata artifact",
            &[
                "Hidden Track",
                "hidden track",
                "Interview",
                "interview",
                "Meme",
                "Misc",
                "Non-Music",
                "Part Ii",
                "Recordings With Subtle Differences",
                "Remark",
                "Sillyname",
                "Sitarsploitation",
                "Test",
                "Title Track",
                "Varios",
                "Well-Known",
            ],
        ),
        (
            "usage context",
            &[
                "Exercise",
                "exercise",
                "Kuschelrock",
                "Late 60's Early 70's",
                "late 60's early 70's",
                "Offizielle Charts",
                "Oldies",
                "oldies",
                "Party",
                "party",
                "Series de televisión",
                "series de television",
                "Top 40",
                "top 40",
                "Video Game",
                "video game",
            ],
        ),
        (
            "isolated term",
            &[
                "English", "english", "Spanish", "spanish", "África", "africa",
            ],
        ),
    ];

    for (category, terms) in cases {
        for term in terms {
            assert!(
                !is_valid_genre(term),
                "Expected {category} '{}' to be rejected",
                term
            );
        }
    }
}
