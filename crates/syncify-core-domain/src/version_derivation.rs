//! Version Derivation & Disambiguation Engine
//! Provides confidence-based policy (High, Medium, Low) for deriving display_title and file_disambiguator.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionConfidence {
    /// Low confidence: Unstructured text, raw filenames, duration heuristics.
    /// NEVER automatically mutates disk or catalog; diagnostic/suggestion only.
    Low = 1,
    /// Medium confidence: Structured performer/remixer credits + distinct track position/ISRC in album.
    Medium = 2,
    /// High confidence: Provider explicit version field, explicit version title suffix, or MusicBrainz disambiguation.
    High = 3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDerivationInput {
    pub title: String,
    pub provider_version: Option<String>,
    pub musicbrainz_disambiguation: Option<String>,
    pub performer_or_remixer_credit: Option<String>,
    pub comment_text: Option<String>,
    pub track_number: Option<i32>,
    pub is_duplicate_title_in_album: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedVersionInfo {
    pub source_title: String,
    pub display_title: Option<String>,
    pub file_disambiguator: Option<String>,
    pub confidence: VersionConfidence,
    pub reason: String,
}

impl DerivedVersionInfo {
    /// Rule: Only High and Medium confidence can produce display_title or file_disambiguator.
    pub fn can_apply_to_catalog_and_disk(&self) -> bool {
        self.confidence >= VersionConfidence::Medium && self.file_disambiguator.is_some()
    }
}

/// Derive version information and confidence from multiple metadata signals
pub fn derive_track_version(input: &VersionDerivationInput) -> DerivedVersionInfo {
    let raw_title = input.title.trim();
    let source_title = raw_title.to_string();

    // 1. Check for High Confidence: Explicit provider version field (e.g. Qobuz/Tidal version property)
    if let Some(ref ver) = input.provider_version {
        let v_clean = ver.trim();
        if !v_clean.is_empty() && !v_clean.eq_ignore_ascii_case("album version") {
            let disambiguator = clean_disambiguator(v_clean);
            let display_title = format_display_title(raw_title, &disambiguator);
            return DerivedVersionInfo {
                source_title,
                display_title: Some(display_title),
                file_disambiguator: Some(disambiguator),
                confidence: VersionConfidence::High,
                reason: format!("Explicit provider version field: '{}'", v_clean),
            };
        }
    }

    // 2. Check for High Confidence: MusicBrainz recording / release disambiguation
    if let Some(ref mb_dis) = input.musicbrainz_disambiguation {
        let mb_clean = mb_dis.trim();
        if !mb_clean.is_empty() {
            let disambiguator = clean_disambiguator(mb_clean);
            let display_title = format_display_title(raw_title, &disambiguator);
            return DerivedVersionInfo {
                source_title,
                display_title: Some(display_title),
                file_disambiguator: Some(disambiguator),
                confidence: VersionConfidence::High,
                reason: format!("MusicBrainz disambiguation provenance: '{}'", mb_clean),
            };
        }
    }

    // 3. Check for High Confidence: Explicit title version indicators (e.g. "(... Remix)", "[... Mix]")
    if let Some(extracted) = extract_version_from_title(raw_title) {
        let base_title = extract_base_title(raw_title);
        let disambiguator = clean_disambiguator(&extracted);
        let display_title = format_display_title(&base_title, &disambiguator);
        return DerivedVersionInfo {
            source_title,
            display_title: Some(display_title),
            file_disambiguator: Some(disambiguator),
            confidence: VersionConfidence::High,
            reason: format!("Explicit title version marker: '{}'", extracted),
        };
    }

    // 4. Check for Medium Confidence: Structured performer/remixer credit on duplicate album track
    if let Some(ref credit) = input.performer_or_remixer_credit {
        let cr = credit.trim();
        if !cr.is_empty() {
            if let Some(remix_name) = extract_remixer_from_credit(cr) {
                let disambiguator = format!("{} Remix", remix_name);
                let display_title = format_display_title(raw_title, &disambiguator);
                return DerivedVersionInfo {
                    source_title,
                    display_title: Some(display_title),
                    file_disambiguator: Some(disambiguator),
                    confidence: VersionConfidence::Medium,
                    reason: format!("Structured performer/remixer credit: '{}'", cr),
                };
            }
        }
    }

    // 5. Check for Low Confidence: Unstructured comment text or notes
    if let Some(ref comment) = input.comment_text {
        let cm = comment.trim();
        if cm.to_ascii_lowercase().contains("remix")
            || cm.to_ascii_lowercase().contains("live")
            || cm.to_ascii_lowercase().contains("version")
        {
            return DerivedVersionInfo {
                source_title,
                display_title: None,
                file_disambiguator: None,
                confidence: VersionConfidence::Low,
                reason: format!(
                    "Low confidence heuristic from free-form comment text: '{}'",
                    cm
                ),
            };
        }
    }

    // No version derivation detected
    DerivedVersionInfo {
        source_title,
        display_title: None,
        file_disambiguator: None,
        confidence: VersionConfidence::Low,
        reason: "No version signals detected".to_string(),
    }
}

fn clean_disambiguator(raw: &str) -> String {
    let mut s = raw.trim();
    if ((s.starts_with('(') && s.ends_with(')')) || (s.starts_with('[') && s.ends_with(']')))
        && s.len() >= 2
    {
        s = &s[1..s.len() - 1];
    }
    s.trim().to_string()
}

fn format_display_title(base_title: &str, disambiguator: &str) -> String {
    let clean_base = base_title.trim();
    let lower_base = clean_base.to_ascii_lowercase();
    let lower_dis = disambiguator.to_ascii_lowercase();

    if lower_base.contains(&lower_dis) {
        clean_base.to_string()
    } else {
        format!("{} ({})", clean_base, disambiguator)
    }
}

fn extract_version_from_title(title: &str) -> Option<String> {
    let keywords = [
        "remix",
        "mix",
        "edit",
        "live",
        "remaster",
        "remastered",
        "version",
        "acoustic",
        "deluxe",
        "extended",
        "instrumental",
        "re-recorded",
        "club mix",
        "radio edit",
    ];

    // Check parentheses (...)
    if let Some(start) = title.rfind('(') {
        if let Some(end) = title[start..].find(')') {
            let inner = &title[start + 1..start + end];
            let lower = inner.to_ascii_lowercase();
            if keywords.iter().any(|k| lower.contains(k)) {
                return Some(inner.trim().to_string());
            }
        }
    }

    // Check brackets [...]
    if let Some(start) = title.rfind('[') {
        if let Some(end) = title[start..].find(']') {
            let inner = &title[start + 1..start + end];
            let lower = inner.to_ascii_lowercase();
            if keywords.iter().any(|k| lower.contains(k)) {
                return Some(inner.trim().to_string());
            }
        }
    }

    // Check hyphen suffix: "Title - Radio Edit"
    if let Some(dash_pos) = title.rfind(" - ") {
        let suffix = &title[dash_pos + 3..];
        let lower = suffix.to_ascii_lowercase();
        if keywords.iter().any(|k| lower.contains(k)) {
            return Some(suffix.trim().to_string());
        }
    }

    None
}

fn extract_base_title(title: &str) -> String {
    if let Some(start) = title.rfind('(') {
        if let Some(end) = title[start..].find(')') {
            let before = title[..start].trim();
            let after = title[start + end + 1..].trim();
            return format!("{} {}", before, after).trim().to_string();
        }
    }
    if let Some(start) = title.rfind('[') {
        if let Some(end) = title[start..].find(']') {
            let before = title[..start].trim();
            let after = title[start + end + 1..].trim();
            return format!("{} {}", before, after).trim().to_string();
        }
    }
    if let Some(dash_pos) = title.rfind(" - ") {
        return title[..dash_pos].trim().to_string();
    }
    title.trim().to_string()
}

fn extract_remixer_from_credit(credit: &str) -> Option<String> {
    let lower = credit.to_ascii_lowercase();
    if let Some(pos) = lower.find("remixed by ") {
        return Some(credit[pos + 11..].trim().to_string());
    }
    if let Some(pos) = lower.find("remix by ") {
        return Some(credit[pos + 9..].trim().to_string());
    }
    if let Some(pos) = lower.find("remix: ") {
        return Some(credit[pos + 7..].trim().to_string());
    }
    if lower.ends_with(" remix") {
        return Some(credit[..credit.len() - 6].trim().to_string());
    }
    let parts: Vec<&str> = credit.split(&[':', '-', ','][..]).collect();
    if let Some(first) = parts.first() {
        let f = first.trim();
        if !f.is_empty() && f.len() < 30 {
            return Some(f.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(title: &str) -> VersionDerivationInput {
        VersionDerivationInput {
            title: title.to_string(),
            provider_version: None,
            musicbrainz_disambiguation: None,
            performer_or_remixer_credit: None,
            comment_text: None,
            track_number: None,
            is_duplicate_title_in_album: false,
        }
    }

    #[test]
    fn test_provider_version_wins_and_is_cleaned() {
        let mut i = input("  Song  ");
        i.provider_version = Some(" (2020 Remaster) ".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.source_title, "Song");
        assert_eq!(d.display_title.as_deref(), Some("Song (2020 Remaster)"));
        assert_eq!(d.file_disambiguator.as_deref(), Some("2020 Remaster"));
        assert_eq!(d.confidence, VersionConfidence::High);
        assert!(d.can_apply_to_catalog_and_disk());
        assert!(d.reason.contains("2020 Remaster"));

        i.provider_version = Some("[Deluxe Edition]".to_string());
        assert_eq!(
            derive_track_version(&i).file_disambiguator.as_deref(),
            Some("Deluxe Edition")
        );

        // Square brackets and no marker at all both behave.
        i.provider_version = Some("Album Version".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.confidence, VersionConfidence::Low);
        assert_eq!(d.display_title, None);

        i.provider_version = Some("   ".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.display_title, None);
        assert_eq!(d.file_disambiguator, None);
    }

    #[test]
    fn test_provider_version_beats_musicbrainz_and_title_marker() {
        let mut i = input("Song (Radio Edit)");
        i.provider_version = Some("Provider Mix".to_string());
        i.musicbrainz_disambiguation = Some("MB Disambiguation".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.file_disambiguator.as_deref(), Some("Provider Mix"));
        assert_eq!(d.confidence, VersionConfidence::High);
    }

    #[test]
    fn test_musicbrainz_disambiguation_is_high_confidence() {
        let mut i = input("Song");
        i.musicbrainz_disambiguation = Some(" live recording ".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.file_disambiguator.as_deref(), Some("live recording"));
        assert_eq!(d.display_title.as_deref(), Some("Song (live recording)"));
        assert_eq!(d.confidence, VersionConfidence::High);
        assert!(d.reason.contains("MusicBrainz"));

        i.musicbrainz_disambiguation = Some("   ".to_string());
        let d = derive_track_version(&i);
        assert_eq!(d.display_title, None);
        assert_eq!(d.confidence, VersionConfidence::Low);
    }

    #[test]
    fn test_title_version_markers_are_extracted_from_parens_brackets_and_dash() {
        let cases = [
            ("Song (Radio Edit)", "Radio Edit", "Song (Radio Edit)"),
            ("Song [Extended Mix]", "Extended Mix", "Song (Extended Mix)"),
            (
                "Song - Live at Wembley",
                "Live at Wembley",
                "Song (Live at Wembley)",
            ),
            ("Song (REMIX)", "REMIX", "Song (REMIX)"),
            (
                "Song (intro) (Club Mix)",
                "Club Mix",
                "Song (intro) (Club Mix)",
            ),
            ("Song (Remix) feat. X", "Remix", "Song feat. X (Remix)"),
        ];
        for (title, disambiguator, display) in cases {
            let d = derive_track_version(&input(title));
            assert_eq!(d.confidence, VersionConfidence::High, "{title}");
            assert_eq!(
                d.file_disambiguator.as_deref(),
                Some(disambiguator),
                "{title}"
            );
            assert_eq!(d.display_title.as_deref(), Some(display), "{title}");
            assert!(d.can_apply_to_catalog_and_disk(), "{title}");
        }

        // "Intro" is not a version keyword: nothing is derived.
        let d = derive_track_version(&input("Song (Intro)"));
        assert_eq!(d.display_title, None);
        assert_eq!(d.confidence, VersionConfidence::Low);
    }

    #[test]
    fn test_display_title_does_not_repeat_a_disambiguator_already_present() {
        let mut i = input("Song (Remix)");
        i.provider_version = Some("Remix".to_string());
        assert_eq!(
            derive_track_version(&i).display_title.as_deref(),
            Some("Song (Remix)")
        );

        assert_eq!(format_display_title(" Song ", "Rock"), "Song (Rock)");
        assert_eq!(format_display_title("Song (rock)", "Rock"), "Song (rock)");
        assert_eq!(format_display_title("Song", ""), "Song");
    }

    #[test]
    fn test_remixer_credit_is_medium_confidence() {
        let cases = [
            ("Remixed by DJ X", "DJ X Remix"),
            ("remix by Someone", "Someone Remix"),
            ("Remix: Someone", "Someone Remix"),
            ("Someone remix", "Someone Remix"),
            ("DJ Foo", "DJ Foo Remix"),
            ("DJ Foo: extra", "DJ Foo Remix"),
            ("A - B", "A Remix"),
            ("A, B", "A Remix"),
        ];
        for (credit, expected) in cases {
            let mut i = input("Song");
            i.performer_or_remixer_credit = Some(credit.to_string());
            let d = derive_track_version(&i);
            assert_eq!(d.confidence, VersionConfidence::Medium, "{credit}");
            assert_eq!(d.file_disambiguator.as_deref(), Some(expected), "{credit}");
            assert_eq!(
                d.display_title.as_deref(),
                Some(format!("Song ({expected})").as_str()),
                "{credit}"
            );
            assert!(d.can_apply_to_catalog_and_disk(), "{credit}");
        }

        // Blank credit and an over-long first token fall through to no signal.
        for credit in ["   ", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx junk"] {
            let mut i = input("Song");
            i.performer_or_remixer_credit = Some(credit.to_string());
            let d = derive_track_version(&i);
            assert_eq!(d.confidence, VersionConfidence::Low, "{credit}");
            assert_eq!(d.display_title, None, "{credit}");
        }

        // A title marker outranks the credit.
        let mut i = input("Song (Live)");
        i.performer_or_remixer_credit = Some("Remixed by DJ".to_string());
        assert_eq!(
            derive_track_version(&i).file_disambiguator.as_deref(),
            Some("Live")
        );
    }

    #[test]
    fn test_comment_text_is_only_a_low_confidence_signal() {
        for comment in [
            "This is a remix",
            "LIVE recording",
            "special VERSION",
            "Remix",
        ] {
            let mut i = input("Song");
            i.comment_text = Some(comment.to_string());
            let d = derive_track_version(&i);
            assert_eq!(d.confidence, VersionConfidence::Low, "{comment}");
            assert_eq!(d.display_title, None, "{comment}");
            assert_eq!(d.file_disambiguator, None, "{comment}");
            assert!(d.reason.contains("comment"), "{comment}");
            assert!(!d.can_apply_to_catalog_and_disk(), "{comment}");
        }

        let mut i = input("Song");
        i.comment_text = Some("nothing relevant".to_string());
        let d = derive_track_version(&i);
        assert!(d.reason.contains("No version signals"), "{}", d.reason);

        // A structured credit still wins over the free-form comment.
        i.performer_or_remixer_credit = Some("DJ Foo".to_string());
        i.comment_text = Some("remix".to_string());
        assert_eq!(
            derive_track_version(&i).confidence,
            VersionConfidence::Medium
        );
    }

    #[test]
    fn test_no_signals_is_low_confidence_without_derived_fields() {
        let d = derive_track_version(&input("Plain Title"));
        assert_eq!(d.source_title, "Plain Title");
        assert_eq!(d.display_title, None);
        assert_eq!(d.file_disambiguator, None);
        assert_eq!(d.confidence, VersionConfidence::Low);
        assert!(!d.can_apply_to_catalog_and_disk());
    }

    #[test]
    fn test_can_apply_requires_medium_or_higher_and_a_disambiguator() {
        let base = DerivedVersionInfo {
            source_title: "S".to_string(),
            display_title: Some("D".to_string()),
            file_disambiguator: Some("x".to_string()),
            confidence: VersionConfidence::Medium,
            reason: String::new(),
        };
        assert!(base.can_apply_to_catalog_and_disk());

        let mut low = base.clone();
        low.confidence = VersionConfidence::Low;
        assert!(!low.can_apply_to_catalog_and_disk());

        let mut high = base.clone();
        high.confidence = VersionConfidence::High;
        assert!(high.can_apply_to_catalog_and_disk());

        let mut no_disambiguator = base.clone();
        no_disambiguator.file_disambiguator = None;
        assert!(!no_disambiguator.can_apply_to_catalog_and_disk());

        assert!(VersionConfidence::High > VersionConfidence::Medium);
        assert!(VersionConfidence::Medium > VersionConfidence::Low);
    }

    #[test]
    fn test_clean_disambiguator_edges() {
        assert_eq!(clean_disambiguator(" (X) "), "X");
        assert_eq!(clean_disambiguator("[X]"), "X");
        assert_eq!(clean_disambiguator(" [ X ] "), "X");
        assert_eq!(clean_disambiguator("(X"), "(X");
        assert_eq!(clean_disambiguator("X)"), "X)");
        assert_eq!(clean_disambiguator("("), "(");
        assert_eq!(clean_disambiguator("( )"), "");
    }

    #[test]
    fn test_extract_helpers_directly() {
        assert_eq!(extract_version_from_title("Song"), None);
        assert_eq!(extract_version_from_title("Song (Intro)"), None);
        assert_eq!(
            extract_version_from_title("[Live] Song"),
            Some("Live".to_string())
        );
        assert_eq!(extract_version_from_title("Song - Something"), None);
        assert_eq!(
            extract_version_from_title("Song [Remix] (Intro)"),
            Some("Remix".to_string())
        );

        assert_eq!(extract_base_title("Song (Remix)"), "Song");
        assert_eq!(extract_base_title("Song [Remix]"), "Song");
        assert_eq!(extract_base_title("Song - Live"), "Song");
        assert_eq!(extract_base_title("Song"), "Song");
        assert_eq!(extract_base_title("  Song  "), "Song");
        assert_eq!(extract_base_title("Song (Remix) feat. X"), "Song feat. X");

        assert_eq!(
            extract_remixer_from_credit("xx Remixed By DJ"),
            Some("DJ".to_string())
        );
        assert_eq!(
            extract_remixer_from_credit("xx remix by DJ"),
            Some("DJ".to_string())
        );
        assert_eq!(
            extract_remixer_from_credit("xx remix: DJ"),
            Some("DJ".to_string())
        );
        assert_eq!(
            extract_remixer_from_credit("Someone Remix"),
            Some("Someone".to_string())
        );
        assert_eq!(extract_remixer_from_credit("   "), None);
        assert_eq!(extract_remixer_from_credit("x".repeat(30).as_str()), None);
    }
}
