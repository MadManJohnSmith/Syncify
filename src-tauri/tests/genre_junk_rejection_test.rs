//! S177 Genre Sanitation - Junk Rejection Test Suite
//!
//! Validates:
//! 1. Rejection of genres matching track title (case-insensitive, trimmed).
//! 2. Rejection of genres matching track artist (case-insensitive, trimmed).
//! 3. Rejection of genres matching track album (case-insensitive, trimmed).
//! 4. Rejection of genres matching record label (case-insensitive, trimmed).
//! 5. Rejection of junk substrings: "feat.", "remaster", "version", "live", "deluxe", "edition".
//! 6. Rejection of invalid placeholders: "unknown", "n/a", "null", "none", "???", "", "-".
//! 7. Safe degradation to empty / None with warning when all candidate genres are junk.
//! 8. Preservation of valid genres when mixed with junk candidates.

use syncify_metadata_domain::{
    format_fused_genres_with_context, fuse_genres_with_context, FieldValidator, GenreContext,
};

#[test]
fn test_genre_junk_is_rejected_and_fused_safely() {
    enum Case {
        Invalid(&'static str),
        Fuse {
            ctx: GenreContext<'static>,
            inputs: Vec<&'static str>,
            fused: Vec<&'static str>,
            formatted: Option<&'static str>,
        },
    }

    let mixed_ctx = GenreContext::new()
        .with_title(Some("Hi Friend!"))
        .with_artist(Some("deadmau5"))
        .with_album(Some("Random Album Title"))
        .with_label(Some("Ultra Records"));
    let all_junk_ctx = GenreContext::new()
        .with_title(Some("Song Title"))
        .with_artist(Some("Artist Name"))
        .with_album(Some("Album Name"))
        .with_label(Some("Label Name"));

    // Los placeholders se rechazan uno a uno…
    let mut cases: Vec<Case> = [
        "", "   ", "unknown", "Unknown", "UNKNOWN", "n/a", "N/A", "null", "Null", "NULL", "None",
        "none", "NONE", "???", "-",
    ]
    .into_iter()
    .map(Case::Invalid)
    .collect();

    // …y la fusión con contexto descarta la misma basura sin perder lo válido.
    cases.push(Case::Fuse {
        ctx: mixed_ctx,
        inputs: vec![
            "deadmau5",
            "Electro House; Hi Friend!",
            "2011 Remaster",
            "Progressive House / Ultra Records",
            "feat. MC Flipside",
            "Random Album Title",
            "Live at BBC",
            "Deluxe Edition",
            "unknown",
        ],
        fused: vec!["Electro House", "Progressive House"],
        formatted: Some("Electro House; Progressive House"),
    });
    cases.push(Case::Fuse {
        ctx: all_junk_ctx,
        inputs: vec![
            "Song Title",
            "Artist Name",
            "Album Name",
            "Label Name",
            "2021 Remaster / Deluxe Edition",
            "Live in Tokyo; feat. Someone",
            "Unknown",
            "N/A",
        ],
        fused: vec![],
        formatted: None,
    });

    for case in cases {
        match case {
            Case::Invalid(placeholder) => assert!(
                !FieldValidator::is_valid_genre(placeholder),
                "Expected placeholder '{}' to be rejected",
                placeholder
            ),
            Case::Fuse {
                ctx,
                inputs,
                fused,
                formatted,
            } => {
                let expected: Vec<String> = fused.iter().map(|s| s.to_string()).collect();
                assert_eq!(fuse_genres_with_context(&inputs, Some(&ctx)), expected);
                assert_eq!(
                    format_fused_genres_with_context(&inputs, Some(&ctx)),
                    formatted.map(str::to_string)
                );
            }
        }
    }
}
