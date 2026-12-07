//! Version derivation: confidence levels and when a disambiguator may be applied.

use syncify_core_domain::{derive_track_version, VersionConfidence, VersionDerivationInput};

#[test]
fn test_version_derivation_confidence_levels() {
    // 1. High Confidence: Explicit provider version field
    let input_provider_ver = VersionDerivationInput {
        title: "Clint Eastwood".to_string(),
        provider_version: Some("Ed Case / Sweetie Irie Refix".to_string()),
        musicbrainz_disambiguation: None,
        performer_or_remixer_credit: None,
        comment_text: None,
        track_number: Some(16),
        is_duplicate_title_in_album: true,
    };
    let res1 = derive_track_version(&input_provider_ver);
    assert_eq!(res1.confidence, VersionConfidence::High);
    assert!(res1.can_apply_to_catalog_and_disk());
    assert_eq!(
        res1.file_disambiguator.as_deref(),
        Some("Ed Case / Sweetie Irie Refix")
    );
    assert_eq!(
        res1.display_title.as_deref(),
        Some("Clint Eastwood (Ed Case / Sweetie Irie Refix)")
    );

    // 2. High Confidence: Explicit title suffix with keywords
    let input_title_suffix = VersionDerivationInput {
        title: "Feel Good Inc. (Stanton Warriors Remix)".to_string(),
        provider_version: None,
        musicbrainz_disambiguation: None,
        performer_or_remixer_credit: None,
        comment_text: None,
        track_number: Some(2),
        is_duplicate_title_in_album: false,
    };
    let res2 = derive_track_version(&input_title_suffix);
    assert_eq!(res2.confidence, VersionConfidence::High);
    assert!(res2.can_apply_to_catalog_and_disk());
    assert_eq!(
        res2.file_disambiguator.as_deref(),
        Some("Stanton Warriors Remix")
    );
    assert_eq!(
        res2.display_title.as_deref(),
        Some("Feel Good Inc. (Stanton Warriors Remix)")
    );

    // 3. High Confidence: MusicBrainz disambiguation provenance
    let input_mb = VersionDerivationInput {
        title: "DARE".to_string(),
        provider_version: None,
        musicbrainz_disambiguation: Some("DFA remix".to_string()),
        performer_or_remixer_credit: None,
        comment_text: None,
        track_number: Some(3),
        is_duplicate_title_in_album: true,
    };
    let res3 = derive_track_version(&input_mb);
    assert_eq!(res3.confidence, VersionConfidence::High);
    assert!(res3.can_apply_to_catalog_and_disk());
    assert_eq!(res3.file_disambiguator.as_deref(), Some("DFA remix"));
    assert_eq!(res3.display_title.as_deref(), Some("DARE (DFA remix)"));

    // 4. Medium Confidence: Structured performer/remixer credit on duplicate track
    let input_medium = VersionDerivationInput {
        title: "19-2000".to_string(),
        provider_version: None,
        musicbrainz_disambiguation: None,
        performer_or_remixer_credit: Some("Remix: Soulchild".to_string()),
        comment_text: None,
        track_number: Some(17),
        is_duplicate_title_in_album: true,
    };
    let res4 = derive_track_version(&input_medium);
    assert_eq!(res4.confidence, VersionConfidence::Medium);
    assert!(res4.can_apply_to_catalog_and_disk());
    assert_eq!(res4.file_disambiguator.as_deref(), Some("Soulchild Remix"));
    assert_eq!(
        res4.display_title.as_deref(),
        Some("19-2000 (Soulchild Remix)")
    );

    // 5. Low Confidence: Free-text heuristic comment (MUST NOT apply to disk or catalog)
    let input_low = VersionDerivationInput {
        title: "Tomorrow Comes Today".to_string(),
        provider_version: None,
        musicbrainz_disambiguation: None,
        performer_or_remixer_credit: None,
        comment_text: Some("maybe this was a live version?".to_string()),
        track_number: Some(5),
        is_duplicate_title_in_album: false,
    };
    let res5 = derive_track_version(&input_low);
    assert_eq!(res5.confidence, VersionConfidence::Low);
    assert!(
        !res5.can_apply_to_catalog_and_disk(),
        "Low confidence signals must never mutate disk/catalog"
    );
    assert_eq!(res5.display_title, None);
    assert_eq!(res5.file_disambiguator, None);
}
