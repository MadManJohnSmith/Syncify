//! S176M Exhaustive Enrichment - Language Fusion Precedence Test Suite
//!
//! Validates `fuse_languages` precedence (streaming service > MusicBrainz > Spotify) and
//! majority voting within an equal tier.

use syncify_metadata_domain::fuse_languages;

#[test]
fn test_language_fusion_precedence_and_majority() {
    // 1. StreamingService (Qobuz) beats Spotify
    let candidates = [("English", "spotify", 0.90), ("French", "qobuz", 0.95)];
    let resolved = fuse_languages(&candidates);
    assert_eq!(resolved, Some("fra".to_string()));

    // 2. MusicBrainz beats Spotify
    let mb_candidates = [("English", "spotify", 0.90), ("spa", "musicbrainz", 0.85)];
    let resolved_mb = fuse_languages(&mb_candidates);
    assert_eq!(resolved_mb, Some("spa".to_string()));

    // 3. Majority vote across equal tier
    let equal_tier = [
        ("deu", "qobuz", 0.90),
        ("German", "tidal", 0.90),
        ("English", "deezer", 0.90),
    ];
    let resolved_eq = fuse_languages(&equal_tier);
    assert_eq!(resolved_eq, Some("deu".to_string()));

    // 4. Non-empty guarantee: single valid language from any tier is preserved
    let single_spotify = [("Japanese", "spotify", 0.80)];
    let resolved_single = fuse_languages(&single_spotify);
    assert_eq!(resolved_single, Some("jpn".to_string()));
}
