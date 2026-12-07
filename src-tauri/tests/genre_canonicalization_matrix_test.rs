//! Genre Canonicalization Matrix Test (S184)
//!
//! Validates `syncify_metadata_domain::canonicalize_genre` against the owner's physical
//! audit of 531 genre terms: every audited variant resolves to its canonical spelling.
//!
//! Owner canonical rule: between variants of the same genre family, the spelling with the
//! highest audit frequency wins; on a tie the hyphen-free form wins.
//!
//! directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.

use syncify_metadata_domain::canonicalize_genre;

/// Every CANONICAL_GENRE_VARIANTS row: (variant input, expected canonical output).
/// Frequencies in parentheses come from the owner's physical audit of 531 terms.
const MATRIX_ROWS: &[(&str, &str)] = &[
    // R B(5) / R&B / Rnb(4): 5 beats 4 -> '&' form wins
    ("R B", "R&B"),
    ("r&b", "R&B"),
    ("Rnb", "R&B"),
    // Soul And R B(1) / Soul And R&b(2): 2 beats 1
    ("Soul And R B", "Soul And R&B"),
    ("Soul And R&b", "Soul And R&B"),
    // Rock And Roll(9) / Rock & Roll(8) / Rock Roll(2): 9 beats 8 beats 2
    ("Rock And Roll", "Rock And Roll"),
    ("Rock & Roll", "Rock And Roll"),
    ("Rock Roll", "Rock And Roll"),
    // Hip-Hop(20) / Hip Hop(21): 21 beats 20 — Orchestrator S184 arbitration
    ("Hip-Hop", "Hip Hop"),
    ("hip-hop", "Hip Hop"),
    ("Hip Hop", "Hip Hop"),
    // Synth-Pop(20) / Synthpop(8) / Synth Pop(2): 20 beats 8 beats 2
    ("Synth-Pop", "Synth-Pop"),
    ("Synthpop", "Synth-Pop"),
    ("Synth Pop", "Synth-Pop"),
    // Dance Pop(14) / Dance-Pop(6): 14 beats 6
    ("Dance Pop", "Dance Pop"),
    ("Dance-Pop", "Dance Pop"),
    // Alternative-Pop -> Alternative Pop (owner rule: hyphen-free preferred)
    ("Alternative-Pop", "Alternative Pop"),
    // Electro-Pop -> Electropop (owner audit: portmanteau attested winner)
    ("Electro-Pop", "Electropop"),
    // Doo-Wop(2) / Doo Wop(3): 3 beats 2
    ("Doo-Wop", "Doo Wop"),
    // Nu-Metal(2) / Nu Metal(5): 5 beats 2
    ("Nu-Metal", "Nu Metal"),
    // Folk-Rock(2) / Folk Rock(12): 12 beats 2
    ("Folk-Rock", "Folk Rock"),
    // Blues-Rock(1) / Blues Rock(11): 11 beats 1
    ("Blues-Rock", "Blues Rock"),
    // Country-Rock(1) / Country Rock(6): 6 beats 1
    ("Country-Rock", "Country Rock"),
    // Rap-Metal(3) / Rap Metal(2): 3 beats 2 — hyphenated winner KEPT
    ("Rap-Metal", "Rap-Metal"),
    ("Rap Metal", "Rap-Metal"),
    // Trip-Hop(1) / Trip Hop(10): 10 beats 1
    ("Trip-Hop", "Trip Hop"),
    // Punk-Pop(2) / Pop-Punk(1) / Pop Punk(5): owner-audited family, 5 beats 2 beats 1
    ("Punk-Pop", "Pop Punk"),
    ("Pop-Punk", "Pop Punk"),
    ("Pop Punk", "Pop Punk"),
    // Dark Wave(3) / Darkwave(2): 3 beats 2
    ("Dark Wave", "Dark Wave"),
    ("Darkwave", "Dark Wave"),
    // Hairmetal(1) / Hair Metal(2): 2 beats 1
    ("Hairmetal", "Hair Metal"),
    // Psychadelic(2) -> Psychedelic: typo correction, never emit the misspelling
    ("Psychadelic", "Psychedelic"),
];

#[test]
fn test_matrix_every_variant_resolves_to_canonical() {
    for (input, expected) in MATRIX_ROWS {
        assert_eq!(
            canonicalize_genre(input),
            *expected,
            "matrix row '{input}' must canonicalize to '{expected}'"
        );
    }
}
