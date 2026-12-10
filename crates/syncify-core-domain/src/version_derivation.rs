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
        if is_version_disambiguation(mb_clean) {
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

/// Un comentario de desambiguación de MusicBrainz es texto libre («live»,
/// «2011 remaster»). Un MBID o los centinelas de búsqueda no lo son.
fn is_version_disambiguation(value: &str) -> bool {
    !value.is_empty()
        && !value.eq_ignore_ascii_case("NOT_FOUND")
        && !value.eq_ignore_ascii_case("MISMATCH")
        && !is_uuid_like(value)
}

fn is_uuid_like(value: &str) -> bool {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let mut parts = value.split('-');
    for expected_len in GROUPS {
        let Some(part) = parts.next() else {
            return false;
        };
        if part.len() != expected_len || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
    }
    parts.next().is_none()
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
            track_number: Some(1),
            is_duplicate_title_in_album: true,
        }
    }

    fn derived(
        input: &VersionDerivationInput,
    ) -> (VersionConfidence, Option<String>, Option<String>) {
        let info = derive_track_version(input);
        (info.confidence, info.file_disambiguator, info.display_title)
    }

    fn high(
        disambiguator: &str,
        display: &str,
    ) -> (VersionConfidence, Option<String>, Option<String>) {
        (
            VersionConfidence::High,
            Some(disambiguator.to_string()),
            Some(display.to_string()),
        )
    }

    const NOTHING: (VersionConfidence, Option<String>, Option<String>) =
        (VersionConfidence::Low, None, None);

    /// Solo High y Medium con desambiguador pueden renombrar en disco y
    /// catálogo; Low es diagnóstico.
    #[test]
    fn only_medium_or_high_with_a_disambiguator_may_touch_disk() {
        let info = |confidence, disambiguator: Option<&str>| DerivedVersionInfo {
            source_title: "Song".to_string(),
            display_title: None,
            file_disambiguator: disambiguator.map(str::to_string),
            confidence,
            reason: String::new(),
        };
        assert!(info(VersionConfidence::High, Some("Live")).can_apply_to_catalog_and_disk());
        assert!(info(VersionConfidence::Medium, Some("X Remix")).can_apply_to_catalog_and_disk());
        assert!(!info(VersionConfidence::Low, Some("Live")).can_apply_to_catalog_and_disk());
        assert!(!info(VersionConfidence::High, None).can_apply_to_catalog_and_disk());
    }

    #[test]
    fn provider_version_wins_unless_blank_or_album_version() {
        let mut song = input("Song");
        song.provider_version = Some(" Extended Mix ".to_string());
        assert_eq!(derived(&song), high("Extended Mix", "Song (Extended Mix)"));

        // Entre paréntesis o corchetes completos se quitan; a medias, no.
        song.provider_version = Some("(Live)".to_string());
        assert_eq!(derived(&song), high("Live", "Song (Live)"));
        song.provider_version = Some("[Mono]".to_string());
        assert_eq!(derived(&song), high("Mono", "Song (Mono)"));
        song.provider_version = Some("Live (Remastered)".to_string());
        assert_eq!(
            derived(&song),
            high("Live (Remastered)", "Song (Live (Remastered))")
        );

        // Si el título ya lo dice, no se repite.
        let mut live = input("Song (Live)");
        live.provider_version = Some("Live".to_string());
        assert_eq!(derived(&live), high("Live", "Song (Live)"));

        for ignored in ["Album Version", "album version", "   "] {
            song.provider_version = Some(ignored.to_string());
            assert_eq!(derived(&song), NOTHING, "{ignored:?}");
        }
    }

    #[test]
    fn musicbrainz_disambiguation_is_high_confidence_when_present() {
        let mut song = input("DARE");
        song.musicbrainz_disambiguation = Some("Live [Bonus Track]".to_string());
        assert_eq!(
            derived(&song),
            high("Live [Bonus Track]", "DARE (Live [Bonus Track])")
        );
        song.musicbrainz_disambiguation = Some("  ".to_string());
        assert_eq!(derived(&song), NOTHING);
    }

    /// #712: el llamador puede pasar por error el MBID de la grabación o un
    /// centinela de «sin resultado»; no son desambiguaciones de versión y no
    /// deben convertirse en un sufijo del título. El resto de señales sigue
    /// evaluándose.
    #[test]
    fn musicbrainz_disambiguation_ignores_mbids_and_sentinels() {
        for invalid in [
            "5441c29d-3602-4898-b1a1-b77fa23b8e50",
            "NOT_FOUND",
            "MISMATCH",
            "not_found",
            "  mismatch  ",
        ] {
            let mut song = input("Heroes");
            song.musicbrainz_disambiguation = Some(invalid.to_string());
            assert_eq!(derived(&song), NOTHING, "{invalid:?}");
        }

        let mut song = input("Song (Radio Edit)");
        song.musicbrainz_disambiguation = Some("5441c29d-3602-4898-b1a1-b77fa23b8e50".to_string());
        assert_eq!(
            derived(&song),
            high("Radio Edit", "Song (Radio Edit)"),
            "una desambiguación inválida no debe tapar un marcador real del título"
        );
    }

    #[test]
    fn title_markers_in_parentheses_brackets_or_after_a_dash() {
        let cases = [
            ("Song (Radio Edit)", high("Radio Edit", "Song (Radio Edit)")),
            (
                "Song [Extended Mix]",
                high("Extended Mix", "Song (Extended Mix)"),
            ),
            (
                "Song - Live at Wembley",
                high("Live at Wembley", "Song (Live at Wembley)"),
            ),
            // Un paréntesis sin palabra de versión no es marcador.
            ("Song (Part 2)", NOTHING),
        ];
        for (title, expected) in cases {
            assert_eq!(derived(&input(title)), expected, "{title:?}");
        }
    }

    #[test]
    fn remixer_credit_forms_give_medium_confidence() {
        for credit in [
            "Remixed by Soulwax",
            "Remix by Soulwax",
            "Remix: Soulwax",
            "Soulwax Remix",
            "Soulwax",
        ] {
            let mut song = input("NY Excuse");
            song.performer_or_remixer_credit = Some(credit.to_string());
            assert_eq!(
                derived(&song),
                (
                    VersionConfidence::Medium,
                    Some("Soulwax Remix".to_string()),
                    Some("NY Excuse (Soulwax Remix)".to_string()),
                ),
                "{credit:?}"
            );
        }
        // Un crédito largo sin forma de remezcla no es un nombre de remezclador.
        let mut song = input("NY Excuse");
        song.performer_or_remixer_credit =
            Some("Additional production and mixing at the studio".to_string());
        assert_eq!(derived(&song), NOTHING);
    }
}
