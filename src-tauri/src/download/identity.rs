//! Shared identity-agreement rules for provider tracks.
//!
//! Provider catalogues are not always trustworthy. Observed live: Qobuz
//! serves the *same* ISRC on two different recordings ("After Dark" by Mang
//! Dynasty and "Run River" by Mozez both carry `GB53R1200006`), and a locked
//! `service_track_id` can resolve to a live-but-wrong track. These rules are
//! the single source of truth shared by:
//!
//! * the S197 live ISRC resolution (`commands/queue.rs`), which must never
//!   lock a catalogue hit that the provider metadata itself contradicts, and
//! * the download-time verification of a locked source (`download/qobuz.rs`,
//!   `services/tidal_pipeline.rs`), which must never silently download a
//!   recording the request metadata contradicts.
//!
//! A contradiction requires evidence on BOTH axes (title AND duration). One
//! matching axis is enough to keep the historical tolerant behavior: editions
//! legitimately differ in title (remaster/feat./re-release suffixes) or in
//! catalog duration (padded compilations), never in both at once for the same
//! recording.

use syncify_core_domain::metadata::{
    artist_matches, clean_title_and_extract_featured, title_matches,
};

/// Max |expected − candidate| duration delta (ms) that still counts as a
/// plausible same-recording duration. Mirrors the ±10 s rule already used by
/// every ISRC search in the codebase; keeps mastering/padding differences from
/// being mistaken for a different recording.
pub const IDENTITY_DURATION_TOLERANCE_MS: i64 = 10_000;

/// Lightweight provider-track metadata used to prove identity. Callers build it
/// from whatever the provider returned (search hit or `track/get`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityCandidate {
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    /// Release the hit belongs to. Never proves or disproves the recording
    /// (one ISRC lives on the album, its reissues and every compilation); it
    /// only ranks same-ISRC copies so the canonical release wins.
    pub album: Option<String>,
    pub track_number: Option<i32>,
}

impl IdentityCandidate {
    pub fn new(title: impl Into<String>, artist: impl Into<String>, duration_ms: i64) -> Self {
        Self {
            title: title.into(),
            artist: artist.into(),
            duration_ms,
            album: None,
            track_number: None,
        }
    }

    /// Release position used to prefer the canonical copy among same-ISRC hits.
    pub fn with_release(mut self, album: Option<String>, track_number: Option<i32>) -> Self {
        self.album = album.filter(|a| !a.trim().is_empty());
        self.track_number = track_number.filter(|n| *n > 0);
        self
    }
}

/// True when the provider metadata *contradicts* the expected recording on
/// both title and duration. A contradiction is proof the `(service, track_id)`
/// does not belong to the requested recording; anything else (title matches,
/// duration matches, or not enough data to judge) is not a contradiction and
/// keeps the tolerant legacy behavior.
pub fn identity_conflicts(
    expected_title: &str,
    expected_duration_ms: i64,
    candidate: &IdentityCandidate,
) -> bool {
    let title_mismatch = !expected_title.trim().is_empty()
        && !candidate.title.trim().is_empty()
        && !title_matches(expected_title, &candidate.title);

    let durations_known = expected_duration_ms > 0 && candidate.duration_ms > 0;
    let duration_mismatch = durations_known
        && (candidate.duration_ms - expected_duration_ms).abs() > IDENTITY_DURATION_TOLERANCE_MS;

    title_mismatch && duration_mismatch
}

/// Evidence score of a candidate against the expected recording. Only used to
/// break ties between same-ISRC catalogue duplicates, never to invent identity:
/// `0` means "no positive proof", not "contradiction".
pub fn identity_score(
    expected_title: &str,
    expected_artist: &str,
    expected_duration_ms: i64,
    candidate: &IdentityCandidate,
) -> u32 {
    let mut score = 0u32;

    if !expected_title.trim().is_empty() && title_matches(expected_title, &candidate.title) {
        score += 3;
    }
    if !expected_artist.trim().is_empty() && artist_matches(expected_artist, &candidate.artist) {
        score += 1;
    }
    if expected_duration_ms > 0 && candidate.duration_ms > 0 {
        let diff = (candidate.duration_ms - expected_duration_ms).abs();
        if diff <= 3_000 {
            score += 2;
        } else if diff <= IDENTITY_DURATION_TOLERANCE_MS {
            score += 1;
        }
    }

    score
}

/// Release agreement, `0..=3`. The exact expected album earns 2, plus 1 at
/// the expected track number; a fuzzy album match (an edition or reissue such
/// as "Supernature (20th Anniversary Deluxe Edition)") earns only 1, so it
/// never outranks the exact album. Weighted below every identity point by the
/// caller: it only breaks ties between copies of the same recording.
fn release_score(expected: &IdentityCandidate, candidate: &IdentityCandidate) -> u32 {
    let (Some(want), Some(got)) = (expected.album.as_deref(), candidate.album.as_deref()) else {
        return 0;
    };
    if want.trim().to_lowercase() == got.trim().to_lowercase() {
        let same_position = matches!(
            (expected.track_number, candidate.track_number),
            (Some(a), Some(b)) if a == b
        );
        return 2 + u32::from(same_position);
    }
    u32::from(title_matches(want, got))
}

/// Pick the best same-ISRC catalogue hit for the expected recording.
///
/// * Candidates the provider metadata *contradicts* are never chosen.
/// * Among the rest, the highest evidence score wins; ties keep catalogue
///   order (deterministic).
/// * `None` means every candidate contradicts the expected recording — the
///   caller must not lock any of them (better no source than a wrong one).
pub fn pick_identity_candidate(
    expected_title: &str,
    expected_artist: &str,
    expected_duration_ms: i64,
    candidates: &[IdentityCandidate],
) -> Option<usize> {
    pick_identity_candidate_for(
        &IdentityCandidate::new(expected_title, expected_artist, expected_duration_ms),
        candidates,
    )
}

/// [`pick_identity_candidate`] with the expected release too: among hits that
/// tie on identity evidence, the one on the expected album (and then at the
/// expected track number) wins over compilations and reissues.
pub fn pick_identity_candidate_for(
    expected: &IdentityCandidate,
    candidates: &[IdentityCandidate],
) -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    for (idx, candidate) in candidates.iter().enumerate() {
        if identity_conflicts(&expected.title, expected.duration_ms, candidate) {
            continue;
        }
        let score = identity_score(
            &expected.title,
            &expected.artist,
            expected.duration_ms,
            candidate,
        ) * 4
            + release_score(expected, candidate);
        if best.map_or(true, |(_, best_score)| score > best_score) {
            best = Some((idx, score));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Duration tolerance for a metadata-only match (owner rule, 2026-12-01: a
/// bigger difference is another recording, whatever the title says).
pub const METADATA_MATCH_DURATION_TOLERANCE_MS: i64 = 5_000;

/// Strict gate for a hit found by text search, with no ISRC to anchor it
/// (#739). [`identity_conflicts`] is lenient on purpose (it needs both axes to
/// disagree), which is only safe when the identifier already matches. Here
/// every axis must agree: same title once neutral release qualifiers are
/// dropped, same artist, and both durations known and within 5 s. Anything
/// that names another take ("Live", "Acoustic", "Remix"…) stays in the title
/// and therefore does not match.
pub fn same_recording_by_metadata(
    expected: &IdentityCandidate,
    candidate: &IdentityCandidate,
) -> bool {
    same_recording_within(expected, candidate, METADATA_MATCH_DURATION_TOLERANCE_MS)
}

/// Duration tolerance of the «same song across releases» key (#814): tighter
/// than the 5 s gate because both rows already carry an ISRC and differ only by
/// release (album, single, deluxe, compilation, remaster).
pub const SAME_SONG_DURATION_TOLERANCE_MS: i64 = 2_000;

/// [`same_recording_by_metadata`] with the duration tolerance chosen by the
/// caller. Same strictness on title and artist.
pub fn same_recording_within(
    expected: &IdentityCandidate,
    candidate: &IdentityCandidate,
    tolerance_ms: i64,
) -> bool {
    let title = comparable_title(&expected.title);
    !title.is_empty()
        && title == comparable_title(&candidate.title)
        && artist_matches(&expected.artist, &candidate.artist)
        && expected.duration_ms > 0
        && candidate.duration_ms > 0
        && (expected.duration_ms - candidate.duration_ms).abs() <= tolerance_ms
}

/// ¿Nombran el mismo release? Ignora mayúsculas, puntuación y calificadores
/// neutros («Remastered»); una edición «Deluxe» es otro release.
pub fn same_release_title(a: &str, b: &str) -> bool {
    let a = comparable_title(a);
    !a.is_empty() && a == comparable_title(b)
}

/// #872: ¿el título del lanzamiento es el de un directo («Live at …», «Album
/// (Live)», «En Vivo», «Unplugged»)? Se reconocen palabras enteras y solo cuando
/// «live» cierra el título o lo sigue un conector de directo: un álbum de
/// estudio como «Live Through This» o «We Live Here» no cuenta.
pub fn release_title_is_live(title: &str) -> bool {
    const AFTER_LIVE: [&str; 9] = [
        "at",
        "in",
        "from",
        "on",
        "session",
        "sessions",
        "version",
        "recording",
        "recordings",
    ];
    let words: Vec<String> = title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let live_word = words.iter().enumerate().any(|(i, word)| {
        word == "live"
            && words
                .get(i + 1)
                .is_none_or(|next| AFTER_LIVE.contains(&next.as_str()))
    });
    live_word
        || words.iter().any(|word| word == "unplugged")
        || words.windows(2).any(|pair| {
            matches!(
                (pair[0].as_str(), pair[1].as_str()),
                ("en", "vivo") | ("en", "directo") | ("en", "concierto") | ("in", "concert")
            )
        })
}

/// Title reduced to what names the take: no featured credits, no "Remaster" /
/// "Album Version" qualifiers, no punctuation or case.
pub(crate) fn comparable_title(title: &str) -> String {
    let (base, _) = clean_title_and_extract_featured(title);
    let mut kept = String::new();
    let mut segment = String::new();
    let flush = |segment: &mut String, kept: &mut String| {
        if !is_neutral_qualifier(segment) {
            kept.push(' ');
            kept.push_str(segment);
        }
        segment.clear();
    };
    // Qualifiers arrive as "(…)", "[…]" or " - …".
    for c in base.replace(" - ", "(").chars() {
        if matches!(c, '(' | ')' | '[' | ']') {
            flush(&mut segment, &mut kept);
        } else {
            segment.push(c);
        }
    }
    flush(&mut segment, &mut kept);
    kept.to_lowercase()
        .replace('&', " and ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_neutral_qualifier(segment: &str) -> bool {
    let words: Vec<String> = segment
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    !words.is_empty()
        && words.iter().all(|word| {
            matches!(
                word.as_str(),
                "remaster" | "remastered" | "album" | "version" | "explicit" | "original"
            ) || word.parse::<u16>().is_ok_and(|year| year >= 1900)
        })
        && words.iter().any(|word| {
            matches!(
                word.as_str(),
                "remaster" | "remastered" | "version" | "explicit"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #872: «live» solo marca un directo cuando cierra el título o lo sigue un
    /// conector; los títulos de estudio que contienen la palabra no se tocan.
    #[test]
    fn live_release_titles_are_recognised_by_whole_words() {
        for title in [
            "Live",
            "Arc (Live)",
            "Live at the Festival",
            "Arc - Live from the Park",
            "Arc En Vivo",
            "Arc Unplugged",
            "Arc in Concert",
        ] {
            assert!(release_title_is_live(title), "{title}");
        }
        for title in [
            "Live Through This",
            "We Live Here",
            "Alive 2007",
            "Original LP",
            "Deliver",
        ] {
            assert!(!release_title_is_live(title), "{title}");
        }
    }

    /// Regression case #607: Qobuz labels the same ISRC on Mang Dynasty's
    /// "After Dark - Dub Mix" (367 s) and Mozez's "Run River" (459 s). The
    /// wrong one must be rejected and the right one picked.
    #[test]
    fn duplicate_isrc_picks_the_recording_that_agrees() {
        let run_river = IdentityCandidate::new("Run River", "Mozez", 459_023);
        let after_dark = IdentityCandidate::new("After Dark", "Mang Dynasty", 367_000);

        assert!(identity_conflicts(
            "After Dark - Dub Mix",
            367_827,
            &run_river
        ));
        assert!(!identity_conflicts(
            "After Dark - Dub Mix",
            367_827,
            &after_dark
        ));

        let picked = pick_identity_candidate(
            "After Dark - Dub Mix",
            "Mang Dynasty",
            367_827,
            &[run_river, after_dark],
        );
        assert_eq!(picked, Some(1), "the contradicted hit must be skipped");
    }

    /// Regression case #256: the same recording re-released under a different
    /// title ("41421421412" vs "FUNK BAD DO BAD"). Duration agrees, so it is
    /// NOT a conflict and must stay downloadable.
    #[test]
    fn retitled_rerelease_with_matching_duration_is_not_a_conflict() {
        let funk = IdentityCandidate::new("FUNK BAD DO BAD", "DJ VTTT77", 105_417);
        assert!(!identity_conflicts("41421421412", 105_460, &funk));
    }

    /// Regression case #114: a padded compilation stores 191 s while the real
    /// master is ~172 s. Title agrees, so it is NOT a conflict.
    #[test]
    fn padded_duration_with_matching_title_is_not_a_conflict() {
        let edition = IdentityCandidate::new(
            "(Your Love Keeps Lifting Me) Higher & Higher",
            "Jackie Wilson",
            172_100,
        );
        assert!(!identity_conflicts(
            "(Your Love Keeps Lifting Me) Higher And Higher",
            191_000,
            &edition
        ));
    }

    /// #515: "Love" ya no casa con "Lovely" (ni "One" con "Someone"), así que
    /// la prueba de identidad deja de dar por buena una grabación distinta
    /// cuando la duración tampoco cuadra.
    #[test]
    fn title_fragment_inside_word_no_longer_hides_a_conflict() {
        let lovely = IdentityCandidate::new("Lovely", "Artist", 200_000);
        assert!(identity_conflicts("Love", 180_000, &lovely));
        assert_eq!(identity_score("Love", "Artist", 180_000, &lovely), 1);

        let someone = IdentityCandidate::new("Someone", "Artist", 200_000);
        assert!(identity_conflicts("One", 180_000, &someone));
        assert_eq!(identity_score("One", "Artist", 180_000, &someone), 1);
    }

    /// Without a known duration there is no second axis, so a title mismatch
    /// alone can never prove a conflict (back-compat with unknown durations).
    #[test]
    fn unknown_duration_never_conflicts_on_title_alone() {
        let candidate = IdentityCandidate::new("Some Other Title", "Other Artist", 0);
        assert!(!identity_conflicts("Expected Title", 0, &candidate));
        assert!(!identity_conflicts("Expected Title", 180_000, &candidate));
    }

    /// When every same-ISRC candidate contradicts the request, nothing may be
    /// picked (no source is preferable to a wrong one).
    #[test]
    fn all_contradicted_candidates_yield_none() {
        let wrong_a = IdentityCandidate::new("Run River", "Mozez", 459_023);
        let wrong_b = IdentityCandidate::new("Run River", "Mozez", 463_000);
        assert_eq!(
            pick_identity_candidate(
                "After Dark - Dub Mix",
                "Mang Dynasty",
                367_827,
                &[wrong_a, wrong_b]
            ),
            None
        );
    }

    /// Tie-break: with no contradicted candidates, the best evidence wins, and
    /// with no evidence at all the first catalogue hit is kept (legacy order).
    #[test]
    fn tie_break_prefers_evidence_then_catalogue_order() {
        let unknown_a = IdentityCandidate::new("Whatever A", "Someone", 0);
        let unknown_b = IdentityCandidate::new("Whatever B", "Someone", 0);
        assert_eq!(
            pick_identity_candidate("Target", "Artist", 0, &[unknown_a, unknown_b]),
            Some(0)
        );

        let weak = IdentityCandidate::new("Something Else", "Artist", 100_000);
        let strong = IdentityCandidate::new("Target", "Artist", 180_000);
        assert_eq!(
            pick_identity_candidate("Target", "Artist", 180_000, &[weak, strong]),
            Some(1)
        );
    }

    /// Caso real (2026-12-01): un ISRC de Dyke & The Blazers aparece en su
    /// recopilación propia y en «50 Top Funk Classics». Las dos copias empatan
    /// en identidad; gana la del álbum de la biblioteca aunque el catálogo la
    /// liste después.
    #[test]
    fn same_isrc_copies_prefer_the_expected_album() {
        let expected = IdentityCandidate::new("We Got More Soul", "Dyke & The Blazers", 180_000)
            .with_release(
                Some("Dyke's Greatest Hits - The Complete Singles".into()),
                Some(9),
            );
        let compilation = IdentityCandidate::new("We Got More Soul", "Dyke & The Blazers", 180_000)
            .with_release(Some("50 Top Funk Classics".into()), Some(21));
        let canonical = IdentityCandidate::new("We Got More Soul", "Dyke & The Blazers", 180_000)
            .with_release(
                Some("Dyke's Greatest Hits - The Complete Singles".into()),
                Some(9),
            );

        assert_eq!(
            pick_identity_candidate_for(&expected, &[compilation, canonical]),
            Some(1)
        );
    }

    /// El álbum solo desempata: una copia del álbum correcto con peor prueba
    /// de identidad no gana a una que coincide en título y duración.
    #[test]
    fn album_never_outweighs_identity_evidence() {
        let expected = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("Supernature".into()), Some(11));
        let right_recording = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("The Singles".into()), Some(4));
        let other_mix = IdentityCandidate::new("Number 1 - Alan Braxe Mix", "Goldfrapp", 209_000)
            .with_release(
                Some("Supernature (20th Anniversary Deluxe Edition)".into()),
                Some(11),
            );

        assert_eq!(
            pick_identity_candidate_for(&expected, &[other_mix, right_recording]),
            Some(1)
        );
    }

    /// Sin álbum esperado el orden sigue siendo el del catálogo.
    #[test]
    fn without_expected_album_catalogue_order_holds() {
        let expected = IdentityCandidate::new("Intro", "The xx", 127_000);
        let a = IdentityCandidate::new("Intro", "The xx", 127_000)
            .with_release(Some("xx".into()), Some(1));
        let b = IdentityCandidate::new("Intro", "The xx", 127_000)
            .with_release(Some("Coexist".into()), Some(1));
        assert_eq!(pick_identity_candidate_for(&expected, &[a, b]), Some(0));
    }

    /// Revisión de #548: una reedición en el mismo número de pista no gana a
    /// la copia exacta del álbum aunque esta esté en otra posición.
    #[test]
    fn exact_album_beats_a_reissue_at_the_same_track_number() {
        let expected = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("Supernature".into()), Some(11));
        let reissue = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000).with_release(
            Some("Supernature (20th Anniversary Deluxe Edition)".into()),
            Some(11),
        );
        let exact = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("Supernature".into()), Some(3));
        let compilation = IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("The Singles".into()), Some(11));

        assert_eq!(
            pick_identity_candidate_for(&expected, &[reissue.clone(), exact]),
            Some(1)
        );
        // Sin la copia exacta, la reedición sigue ganando a la recopilación.
        assert_eq!(
            pick_identity_candidate_for(&expected, &[compilation, reissue]),
            Some(1)
        );
    }

    /// #739: a text-search hit has no ISRC behind it, so every axis must agree.
    #[test]
    fn metadata_only_match_needs_title_artist_and_duration() {
        let expected = IdentityCandidate::new("Ice In My OJ", "Hayley Williams", 131_536);
        let hit = |title: &str, artist: &str, ms: i64| IdentityCandidate::new(title, artist, ms);

        for ok in [
            hit("Ice in My OJ", "Hayley Williams", 131_000),
            hit("Ice In My OJ (2025 Remaster)", "Hayley Williams", 131_000),
            hit("Ice In My OJ - Album Version", "Hayley Williams", 133_000),
        ] {
            assert!(same_recording_by_metadata(&expected, &ok), "{ok:?}");
        }
        for wrong in [
            hit("Ice In My OJ (Live)", "Hayley Williams", 131_000),
            hit("Ice In My OJ - Acoustic", "Hayley Williams", 131_000),
            hit("Ice", "Hayley Williams", 131_000),
            hit("Ice In My OJ", "Another Band", 131_000),
            hit("Ice In My OJ", "Hayley Williams", 139_000),
            hit("Ice In My OJ", "Hayley Williams", 0),
        ] {
            assert!(!same_recording_by_metadata(&expected, &wrong), "{wrong:?}");
        }
    }
}
