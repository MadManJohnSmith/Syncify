//! Genre validation, sanitation, junk rejection, and multi-value fusion.

/// Context containing track attributes used to reject genres matching entity names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GenreContext<'a> {
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    pub label: Option<&'a str>,
}

impl<'a> GenreContext<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: Option<&'a str>) -> Self {
        self.title = title;
        self
    }

    pub fn with_artist(mut self, artist: Option<&'a str>) -> Self {
        self.artist = artist;
        self
    }

    pub fn with_album(mut self, album: Option<&'a str>) -> Self {
        self.album = album;
        self
    }

    pub fn with_label(mut self, label: Option<&'a str>) -> Self {
        self.label = label;
        self
    }
}

/// Substrings that immediately disqualify a string from being a valid musical genre.
const JUNK_SUBSTRINGS: &[&str] = &["feat.", "remaster", "version", "live", "deluxe", "edition"];

/// Blacklist of exact mood descriptors that are not musical genres.
const MOOD_BLACKLIST: &[&str] = &[
    "catchy",
    "emotional",
    "energetic",
    "extremely bored",
    "fun",
    "groovy",
    "happy",
    "haunting",
    "hedonistic",
    "melancholy",
    "mellow",
    "raw",
    "rebellious",
    "reflective",
    "relaxed",
    "romantic",
    "sad",
    "self-hatred",
    "sexy",
    "smooth",
    "soothing",
    "sweet",
    "upbeat",
];

/// Blacklist of track/release metadata artifacts and user tags.
const METADATA_BLACKLIST: &[&str] = &[
    "hidden track",
    "interview",
    "meme",
    "misc",
    "non-music",
    "part ii",
    "recordings with subtle differences",
    "remark",
    "sillyname",
    "sitarsploitation",
    "test",
    "title track",
    "varias",
    "varios",
    "vários",
    "well-known",
];

/// Blacklist of usage contexts, playlist types, charts, and eras.
const CONTEXT_BLACKLIST: &[&str] = &[
    "exercise",
    "kuschelrock",
    "late 60's early 70's",
    "offizielle charts",
    "oldies",
    "party",
    "series de televisión",
    "series de television",
    "top 40",
    "video game",
];

/// Blacklist of isolated languages or continents (not composite styles).
const ISOLATED_TERMS_BLACKLIST: &[&str] = &[
    "english", "spanish", "áfrica", "africa", "afrique", "afrika", "asia", "asie", "asien", "ásia",
];

/// Checks whether a genre string is a corrupt scraper concatenation (e.g. `Dance_electronic`, `Indieindie`, `Rerip Grunge`).
pub fn is_corrupt_concatenation(lower: &str) -> bool {
    // 1. Contains underscore
    if lower.contains('_') {
        return true;
    }
    // 2. Starts with "rerip "
    if lower.starts_with("rerip ") {
        return true;
    }
    // 3. Immediate word duplication like "indieindie"
    if lower.len() >= 6 && lower.len().is_multiple_of(2) {
        let half = lower.len() / 2;
        // Guard against multi-byte UTF-8: a byte-half cut can land inside a
        // character ("осень" from real enrichment data panicked here).
        if lower.is_char_boundary(half) && lower[..half] == lower[half..] {
            return true;
        }
    }
    false
}

/// Validates whether a candidate string is a genuine genre.
pub fn is_valid_genre(val: &str) -> bool {
    is_valid_genre_with_context(val, None)
}

/// Validates whether a candidate string is a genuine genre within the context of a track.
///
/// Rules:
/// - Rejects empty strings, placeholders ("unknown", "n/a", "null", "none", "???", "-").
/// - Rejects corrupt scraper concatenations (contains `_`, duplicate word `indieindie`, `rerip ` prefix).
/// - Rejects mood descriptors (exact match, case-insensitive).
/// - Rejects track metadata artifacts (exact match, case-insensitive).
/// - Rejects usage contexts and charts (exact match, case-insensitive).
/// - Rejects isolated language/continent terms (exact match, case-insensitive).
/// - Rejects values containing junk substrings ("feat.", "remaster", "version", "live", "deluxe", "edition").
/// - Rejects values that match the track's title, artist, album, or record label (case-insensitive).
pub fn is_valid_genre_with_context(val: &str, context: Option<&GenreContext>) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() < 2
        || trimmed.eq_ignore_ascii_case("unknown")
        || trimmed.eq_ignore_ascii_case("n/a")
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed == "???"
        || trimmed == "--"
        || trimmed == "-"
    {
        return false;
    }

    let lower = trimmed.to_lowercase();

    // Check corrupt scraper concatenations
    if is_corrupt_concatenation(&lower) {
        tracing::debug!(target: "genre_validation", "Rejected corrupt concatenation genre: '{}'", val);
        return false;
    }

    // Check exact mood blacklist
    if MOOD_BLACKLIST.contains(&lower.as_str()) {
        tracing::debug!(target: "genre_validation", "Rejected mood descriptor as genre: '{}'", val);
        return false;
    }

    // Check exact metadata artifact blacklist
    if METADATA_BLACKLIST.contains(&lower.as_str()) {
        tracing::debug!(target: "genre_validation", "Rejected metadata artifact as genre: '{}'", val);
        return false;
    }

    // Check exact context / chart blacklist
    if CONTEXT_BLACKLIST.contains(&lower.as_str()) {
        tracing::debug!(target: "genre_validation", "Rejected context/chart term as genre: '{}'", val);
        return false;
    }

    // Check isolated language / continent blacklist
    if ISOLATED_TERMS_BLACKLIST.contains(&lower.as_str()) {
        tracing::debug!(target: "genre_validation", "Rejected isolated term as genre: '{}'", val);
        return false;
    }

    // Check junk substrings
    for &junk in JUNK_SUBSTRINGS {
        if lower.contains(junk) {
            tracing::debug!(target: "genre_validation", "Rejected genre containing junk substring '{}': '{}'", junk, val);
            return false;
        }
    }

    // Check context matches (title, artist, album, label)
    if let Some(ctx) = context {
        if let Some(t) = ctx.title {
            let t_clean = t.trim();
            if !t_clean.is_empty() && lower == t_clean.to_lowercase() {
                return false;
            }
        }
        if let Some(a) = ctx.artist {
            let a_clean = a.trim();
            if !a_clean.is_empty() && lower == a_clean.to_lowercase() {
                return false;
            }
        }
        if let Some(alb) = ctx.album {
            let alb_clean = alb.trim();
            if !alb_clean.is_empty() && lower == alb_clean.to_lowercase() {
                return false;
            }
        }
        if let Some(lbl) = ctx.label {
            let lbl_clean = lbl.trim();
            if !lbl_clean.is_empty() && lower == lbl_clean.to_lowercase() {
                return false;
            }
        }
    }

    true
}

/// Canonical variant matrix derived from the owner's physical audit of 531 genre terms.
///
/// Owner canonical rule: between variants of the same genre family, the spelling with the
/// highest frequency in the audit wins; on a tie the hyphen-free form wins.
///
/// Row-by-row decision table (audit frequencies in parentheses):
///   R B(5) / R&B / Rnb(4)                          -> "R&B"            (5 beats 4; '&' label is the registered winner)
///   Early R&B / Rhythm And Blues(3) / Rhythm & Blues(1) -> INTACT      (distinct R&B facets; only PURE R&B spellings fuse)
///   Soul And R B(1) / Soul And R&b(2)              -> "Soul And R&B"   (2 beats 1)
///   Adult Contemporary R&B                         -> INTACT           (compound, single variant)
///   Rock And Roll(9) / Rock & Roll(8) / Rock Roll(2) -> "Rock And Roll" (9 beats 8 beats 2)
///   Hip-Hop(20) / Hip Hop(21)                      -> "Hip Hop"        (21 beats 20; Orchestrator S184 arbitration)
///   Synth-Pop(20) / Synthpop(8) / Synth Pop(2)     -> "Synth-Pop"      (20 beats 8 beats 2)
///   Dance Pop(14) / Dance-Pop(6)                   -> "Dance Pop"      (14 beats 6)
///   Alternative-Pop                                -> "Alternative Pop" (owner rule: hyphen-free preferred for single variants)
///   Electro-Pop                                    -> "Electropop"     (owner audit: portmanteau is the attested winner)
///   Doo-Wop(2) / Doo Wop(3)                        -> "Doo Wop"        (3 beats 2)
///   Nu-Metal(2) / Nu Metal(5)                      -> "Nu Metal"       (5 beats 2)
///   Folk-Rock(2) / Folk Rock(12)                   -> "Folk Rock"      (12 beats 2)
///   Blues-Rock(1) / Blues Rock(11)                 -> "Blues Rock"     (11 beats 1)
///   Country-Rock(1) / Country Rock(6)              -> "Country Rock"   (6 beats 1)
///   Jazz-Rock(2) = Jazz Rock(2)                    -> "Jazz Rock"      (TIE -> hyphen-free)
///   Rap-Metal(3) / Rap Metal(2)                    -> "Rap-Metal"      (3 beats 2; hyphenated winner KEPT)
///   Rap-Rock(2) = Rap Rock(2)                      -> "Rap Rock"       (TIE -> hyphen-free)
///   Trip-Hop(1) / Trip Hop(10)                     -> "Trip Hop"       (10 beats 1)
///   Post-Bop = Post Bop                            -> "Post Bop"       (TIE -> hyphen-free)
///   Punk-Pop(2) / Pop-Punk(1) / Pop Punk(5)        -> "Pop Punk"       (family winner 5 beats 2 beats 1)
///   Emo-Pop                                        -> INTACT           (single variant, no fusion)
///   Dark Wave(3) / Darkwave(2)                     -> "Dark Wave"      (3 beats 2)
///   Neo Glam = Neo-Glam                            -> "Neo Glam"       (TIE -> hyphen-free)
///   Hairmetal(1) / Hair Metal(2)                   -> "Hair Metal"     (2 beats 1)
///   Psychadelic(2) / Psychedelic                   -> "Psychedelic"    (typo correction, never emit "Psychadelic")
///   2 Tone(1) = Two Tone(1)                        -> "2 Tone"         (TIE -> numeric form per audit label)
///   World-Fusion                                   -> INTACT           (single variant, no fusion)
///   Jazz Vocal / Jazz Vocals / Vocal Jazz          -> INTACT           (NO fusion: distinct facets per source, documented)
///
/// ARBITRATED ROW (Orchestrator S184): Hip-Hop(20) -> "Hip Hop"(21) initially conflicted
/// with the protected pin `genre_case_dedupe_test::... == ["Hip-Hop"]` and was suspended
/// per the sprint protocol. The Orchestrator resolved the conflict by hierarchical rule:
/// the 5 protected suites guard the owner's ANTI-JUNK semantics (what counts as junk),
/// they do not freeze historical casing/hyphen; the owner's S184 directive explicitly
/// fuses variants of the same genre and its own audit gives Hip Hop(21) > Hip-Hop(20).
/// The row is ACTIVE and the protected expectation was updated with citation.
///
/// Matching is EXACT over a normalized key (lowercase, diacritic-free, '&'/'-'/'_' folded
/// to spaces, standalone 'and' dropped, whitespace collapsed) — NEVER substring — so
/// compounds like "Party Rap", "Oldies Rock", "English Folk" or "Spanish Pop" can never
/// collide with a row key.
const CANONICAL_GENRE_VARIANTS: &[(&[&str], &str)] = &[
    (&["R B", "R&B", "Rnb"], "R&B"),
    (&["Soul And R B", "Soul And R&b"], "Soul And R&B"),
    (
        &["Rock And Roll", "Rock & Roll", "Rock Roll"],
        "Rock And Roll",
    ),
    (&["Hip-Hop", "Hip Hop"], "Hip Hop"),
    (&["Synth-Pop", "Synthpop", "Synth Pop"], "Synth-Pop"),
    (&["Dance Pop", "Dance-Pop"], "Dance Pop"),
    (&["Alternative-Pop", "Alternative Pop"], "Alternative Pop"),
    (&["Electro-Pop", "Electropop"], "Electropop"),
    (&["Doo-Wop", "Doo Wop"], "Doo Wop"),
    (&["Nu-Metal", "Nu Metal"], "Nu Metal"),
    (&["Folk-Rock", "Folk Rock"], "Folk Rock"),
    (&["Blues-Rock", "Blues Rock"], "Blues Rock"),
    (&["Country-Rock", "Country Rock"], "Country Rock"),
    (&["Jazz-Rock", "Jazz Rock"], "Jazz Rock"),
    (&["Rap-Metal", "Rap Metal"], "Rap-Metal"),
    (&["Rap-Rock", "Rap Rock"], "Rap Rock"),
    (&["Trip-Hop", "Trip Hop"], "Trip Hop"),
    (&["Post-Bop", "Post Bop"], "Post Bop"),
    (&["Punk-Pop", "Pop-Punk", "Pop Punk"], "Pop Punk"),
    (&["Dark Wave", "Darkwave"], "Dark Wave"),
    (&["Neo Glam", "Neo-Glam"], "Neo Glam"),
    (&["Hairmetal", "Hair Metal"], "Hair Metal"),
    (&["Psychadelic", "Psychedelic"], "Psychedelic"),
    (&["2 Tone", "Two Tone"], "2 Tone"),
];

/// #875: nombres de género que Qobuz devuelve en el idioma de la cuenta, con su
/// forma canónica en inglés. Cada fila es `(canónico, variantes localizadas)`; el
/// canónico se incluye a sí mismo para que la función sea idempotente y fije la
/// capitalización.
///
/// La coincidencia es EXACTA sobre [`localized_genre_key`] (minúsculas, `&`/`-`/`_`
/// plegados a espacio, **con** diacríticos): así «Electrónica» (es) pasa a
/// «Electronic» pero «Electronica» (el género inglés de AllMusic) queda como está.
/// Nunca se coincide por subcadena. Un nombre sin fila pasa intacto: no se inventa.
const LOCALIZED_GENRE_TO_ENGLISH: &[(&str, &[&str])] = &[
    (
        "Alternative & Indie",
        &[
            "Alternative & Indie",
            "Alternativa & Indie",
            "Alternativa e Indie",
            "Alternativa y Indie",
            "Alternatif & Indé",
            "Alternatif & Indie",
        ],
    ),
    (
        "Electronic",
        &[
            "Electronic",
            "Electrónica",
            "Électronique",
            "Elektronisch",
            "Elektronik",
            "Elettronica",
            "Eletrônica",
            "Elektronische Musik",
            "Música electrónica",
        ],
    ),
    (
        "Soundtrack",
        &[
            "Soundtrack",
            "Soundtracks",
            "Bandas sonoras de cine",
            "Bandas sonoras",
            "Banda sonora",
            "Bandes originales de films",
            "Bandes originales",
            "Musiques de films",
            "Filmmusik",
            "Colonne sonore",
            "Trilhas sonoras",
            "Filmmuziek",
        ],
    ),
    (
        "Classical",
        &[
            "Classical",
            "Clásica",
            "Música clásica",
            "Classique",
            "Klassik",
            "Classica",
            "Clássica",
            "Klassiek",
        ],
    ),
    (
        "World",
        &[
            "World",
            "Música del mundo",
            "Musiques du monde",
            "Weltmusik",
            "Musica del mondo",
            "Música do mundo",
            "Wereldmuziek",
        ],
    ),
    (
        "Alternative Rock",
        &[
            "Alternative Rock",
            "Rock alternativo",
            "Rock alternatif",
            "Alternative-Rock",
        ],
    ),
    ("Opera", &["Opera", "Ópera", "Opéra", "Oper"]),
    (
        "Chanson française",
        &[
            "Chanson française",
            "French Chanson",
            "Chanson francesa",
            "Canción francesa",
            "Französischer Chanson",
            "Canzone francese",
            "Canção francesa",
        ],
    ),
    (
        "International Pop",
        &[
            "International Pop",
            "Variété internacional",
            "Variété internationale",
            "Variedad internacional",
            "Variété international",
        ],
    ),
    (
        "Latin",
        &[
            "Latin",
            "América latina",
            "Latin America",
            "Amérique latine",
            "Lateinamerika",
            "America latina",
        ],
    ),
    (
        "Children's",
        &[
            "Children's",
            "Infantil",
            "Música infantil",
            "Enfants",
            "Kinder",
            "Bambini",
            "Infantis",
            "Kinderen",
        ],
    ),
];

/// Clave de coincidencia de [`LOCALIZED_GENRE_TO_ENGLISH`]: minúsculas, `&`/`-`/`_`
/// plegados a espacio y espacios colapsados. Conserva los diacríticos a propósito.
fn localized_genre_key(term: &str) -> String {
    term.trim()
        .to_lowercase()
        .chars()
        .map(|c| if matches!(c, '&' | '-' | '_') { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Forma canónica en inglés de un género localizado (#875), o `None` si el
/// nombre no está en la tabla. Idempotente: el nombre canónico se devuelve a sí
/// mismo.
pub fn localized_genre_to_english(term: &str) -> Option<&'static str> {
    let key = localized_genre_key(term);
    if key.is_empty() {
        return None;
    }
    LOCALIZED_GENRE_TO_ENGLISH
        .iter()
        .find(|(_, variants)| variants.iter().any(|v| localized_genre_key(v) == key))
        .map(|(canonical, _)| *canonical)
}

/// Normalized exact-match key for a genre variant: lowercase, diacritic-free,
/// '&'-/'-'/_'-folded to spaces, standalone 'and' dropped, whitespace collapsed.
/// Used ONLY for table lookup — output values always come from CANONICAL_GENRE_VARIANTS.
fn genre_variant_key(term: &str) -> String {
    let lower = term.trim().to_lowercase();
    let mut normalized = String::with_capacity(lower.len());
    for c in lower.chars() {
        match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => normalized.push('a'),
            'é' | 'è' | 'ë' | 'ê' => normalized.push('e'),
            'í' | 'ì' | 'ï' | 'î' => normalized.push('i'),
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => normalized.push('o'),
            'ú' | 'ù' | 'ü' | 'û' => normalized.push('u'),
            'ñ' => normalized.push('n'),
            'ç' => normalized.push('c'),
            '&' | '-' | '_' => normalized.push(' '),
            _ => normalized.push(c),
        }
    }
    normalized
        .split_whitespace()
        .filter(|word| *word != "and")
        .collect::<Vec<_>>()
        .join(" ")
}

/// Canonicalizes a genre term against [`CANONICAL_GENRE_VARIANTS`] (exact key match).
///
/// Applied inside the fusion pipeline AFTER junk validation and BEFORE case-insensitive
/// dedupe. Terms with no matrix hit pass through unchanged (trimmed) — the function never
/// invents genres and never matches by substring.
pub fn canonicalize_genre(term: &str) -> String {
    let trimmed = term.trim();
    let key = genre_variant_key(trimmed);
    if key.is_empty() {
        return trimmed.to_string();
    }
    for (variants, canonical) in CANONICAL_GENRE_VARIANTS {
        for variant in *variants {
            if genre_variant_key(variant) == key {
                return (*canonical).to_string();
            }
        }
    }
    // #875: nombres localizados por la cuenta (Qobuz) -> inglés.
    if let Some(english) = localized_genre_to_english(trimmed) {
        return english.to_string();
    }
    trimmed.to_string()
}

/// Normalizes capitalization of a genre token while preserving Title Case,
/// multi-lingual characters, hyphenated subgenres, and standard acronyms.
pub fn normalize_genre_token(token: &str) -> String {
    let t = token.trim();
    if t.is_empty() {
        return String::new();
    }

    let lower = t.to_lowercase();
    match lower.as_str() {
        "r&b" => return "R&B".to_string(),
        "edm" => return "EDM".to_string(),
        "idm" => return "IDM".to_string(),
        "ost" => return "OST".to_string(),
        "dj" => return "DJ".to_string(),
        "bpm" => return "BPM".to_string(),
        "uk garage" => return "UK Garage".to_string(),
        "k-pop" => return "K-Pop".to_string(),
        "j-pop" => return "J-Pop".to_string(),
        _ => {}
    }

    // If all-uppercase (length > 2) or all-lowercase, normalize each word / hyphenated part
    let is_all_upper = t.len() > 2 && t.chars().all(|c| !c.is_alphabetic() || c.is_uppercase());
    let is_all_lower = t.chars().all(|c| !c.is_alphabetic() || c.is_lowercase());

    if is_all_upper || is_all_lower {
        let words: Vec<String> = t
            .split_whitespace()
            .map(|word| {
                if word.contains('-') {
                    let subparts: Vec<String> = word
                        .split('-')
                        .map(|sub| {
                            let s = sub.to_lowercase();
                            let mut chars = s.chars();
                            match chars.next() {
                                Some(first) => {
                                    first.to_uppercase().collect::<String>() + chars.as_str()
                                }
                                None => String::new(),
                            }
                        })
                        .collect();
                    subparts.join("-")
                } else {
                    let s = word.to_lowercase();
                    let mut chars = s.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                }
            })
            .collect();
        words.join(" ")
    } else {
        // Mixed casing present (e.g. "Variété française", "Música Latina", "Synth-pop")
        // Ensure first character is capitalized if alphabetic
        let mut chars = t.chars();
        match chars.next() {
            Some(first) if first.is_lowercase() => {
                first.to_uppercase().collect::<String>() + chars.as_str()
            }
            _ => t.to_string(),
        }
    }
}

/// Fuses multiple genre inputs across providers with context-aware junk rejection,
/// splitting across delimiters (';' and '/'), collapsing whitespace and duplicate separators,
/// case-insensitive deduplication, and capitalization normalization.
pub fn fuse_genres_with_context(
    genre_inputs: &[&str],
    context: Option<&GenreContext>,
) -> Vec<String> {
    fuse_genres_with_context_and_delimiters(genre_inputs, context, true)
}

/// Same fusion pipeline as [`fuse_genres_with_context`] but splitting ONLY on ';'.
///
/// Used for secondary descriptor fields (STYLE / MOOD / TAGS) where a '/' is part of a
/// composite descriptor (e.g. "Glam Rock / Berlin Trilogy") and must be preserved verbatim,
/// while GENRE follows the S174 contract of splitting both ';' and '/' into discrete blocks.
pub fn fuse_genres_semicolon_only_with_context(
    genre_inputs: &[&str],
    context: Option<&GenreContext>,
) -> Vec<String> {
    fuse_genres_with_context_and_delimiters(genre_inputs, context, false)
}

pub fn fuse_genres_with_context_and_delimiters(
    genre_inputs: &[&str],
    context: Option<&GenreContext>,
    split_slash: bool,
) -> Vec<String> {
    let mut unique_genres: Vec<String> = Vec::new();

    for input in genre_inputs {
        let trimmed_input = input.trim();
        if trimmed_input.is_empty() {
            continue;
        }

        // Split on ';' (and on '/' only when the caller requests multi-genre semantics)
        let tokens: Vec<&str> = if split_slash {
            trimmed_input.split([';', '/']).collect()
        } else {
            trimmed_input.split(';').collect()
        };
        for raw in tokens {
            let t = raw.trim();
            if is_valid_genre_with_context(t, context) {
                // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
                // Canonical variant matrix applied AFTER validation and BEFORE dedupe:
                // "r&b" and "R B" collapse into the audited winner "R&B", etc. Exact key
                // matching only; unmatched terms pass through untouched.
                let canonical = canonicalize_genre(t);
                let t_lower = canonical.to_lowercase();
                if !unique_genres.iter().any(|g| g.to_lowercase() == t_lower) {
                    let cleaned = normalize_genre_token(&canonical);
                    if !cleaned.is_empty() {
                        // Also check normalized form against collected genres
                        let cleaned_lower = cleaned.to_lowercase();
                        if !unique_genres
                            .iter()
                            .any(|g| g.to_lowercase() == cleaned_lower)
                        {
                            unique_genres.push(cleaned);
                        }
                    }
                }
            }
        }
    }

    unique_genres
}

/// Backwards-compatible `fuse_genres` without context.
pub fn fuse_genres(genre_inputs: &[&str]) -> Vec<String> {
    fuse_genres_with_context(genre_inputs, None)
}

/// Backwards-compatible semicolon-only `fuse_genres` without context.
pub fn fuse_genres_semicolon_only(genre_inputs: &[&str]) -> Vec<String> {
    fuse_genres_semicolon_only_with_context(genre_inputs, None)
}

/// Formats fused genres as a standard semicolon-separated string (e.g. `"Rock; Pop; Disco"`).
/// Returns `None` if all inputs are invalid, empty, or junk.
pub fn format_fused_genres_with_context(
    genre_inputs: &[&str],
    context: Option<&GenreContext>,
) -> Option<String> {
    let fused = fuse_genres_with_context(genre_inputs, context);
    if fused.is_empty() {
        None
    } else {
        Some(fused.join("; "))
    }
}

/// Backwards-compatible `format_fused_genres` without context.
pub fn format_fused_genres(genre_inputs: &[&str]) -> Option<String> {
    format_fused_genres_with_context(genre_inputs, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_corrupt_concatenation_is_utf8_safe() {
        // Regresión: el corte a la mitad por bytes paniqueaba con multi-byte
        // ("осень" de datos reales de enriquecimiento — genre.rs byte 5 dentro
        // de 'е'); la detección de duplicados sí aplica en frontera.
        assert!(!is_corrupt_concatenation("осень"));
        assert!(!is_corrupt_concatenation("Жо-ба"));
        assert!(is_corrupt_concatenation("осеньосень"));
        assert!(is_corrupt_concatenation("indieindie"));
        assert!(is_corrupt_concatenation("Dance_electronic"));
        assert!(is_corrupt_concatenation("rerip grunge"));
    }

    #[test]
    fn test_canonicalize_genre_matrix_rows() {
        // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183
        assert_eq!(canonicalize_genre("R B"), "R&B");
        assert_eq!(canonicalize_genre("r&b"), "R&B");
        assert_eq!(canonicalize_genre("Rnb"), "R&B");
        assert_eq!(canonicalize_genre("Soul And R B"), "Soul And R&B");
        assert_eq!(canonicalize_genre("Soul And R&b"), "Soul And R&B");
        assert_eq!(canonicalize_genre("Rock & Roll"), "Rock And Roll");
        assert_eq!(canonicalize_genre("Rock Roll"), "Rock And Roll");
        assert_eq!(canonicalize_genre("Rock And Roll"), "Rock And Roll");
        assert_eq!(canonicalize_genre("Synthpop"), "Synth-Pop");
        assert_eq!(canonicalize_genre("Synth Pop"), "Synth-Pop");
        assert_eq!(canonicalize_genre("synth-pop"), "Synth-Pop");
        assert_eq!(canonicalize_genre("Dance-Pop"), "Dance Pop");
        assert_eq!(canonicalize_genre("Alternative-Pop"), "Alternative Pop");
        assert_eq!(canonicalize_genre("Electro-Pop"), "Electropop");
        assert_eq!(canonicalize_genre("Electropop"), "Electropop");
        assert_eq!(canonicalize_genre("Doo-Wop"), "Doo Wop");
        assert_eq!(canonicalize_genre("Nu-Metal"), "Nu Metal");
        assert_eq!(canonicalize_genre("Folk-Rock"), "Folk Rock");
        assert_eq!(canonicalize_genre("Blues-Rock"), "Blues Rock");
        assert_eq!(canonicalize_genre("Country-Rock"), "Country Rock");
        assert_eq!(canonicalize_genre("Jazz-Rock"), "Jazz Rock"); // TIE -> hyphen-free
        assert_eq!(canonicalize_genre("Rap Metal"), "Rap-Metal"); // winner keeps hyphen
        assert_eq!(canonicalize_genre("Rap-Rock"), "Rap Rock"); // TIE -> hyphen-free
        assert_eq!(canonicalize_genre("Trip-Hop"), "Trip Hop");
        assert_eq!(canonicalize_genre("Post-Bop"), "Post Bop"); // TIE -> hyphen-free
        assert_eq!(canonicalize_genre("Punk-Pop"), "Pop Punk");
        assert_eq!(canonicalize_genre("Pop-Punk"), "Pop Punk");
        assert_eq!(canonicalize_genre("Darkwave"), "Dark Wave");
        assert_eq!(canonicalize_genre("Neo-Glam"), "Neo Glam"); // TIE -> hyphen-free
        assert_eq!(canonicalize_genre("Hairmetal"), "Hair Metal");
        assert_eq!(canonicalize_genre("Psychadelic"), "Psychedelic"); // typo correction
        assert_eq!(canonicalize_genre("Two Tone"), "2 Tone"); // TIE -> audited label

        // ARBITRATED ROW (Orchestrator S184): Hip-Hop(20)/Hip Hop(21) fuse to the audit
        // winner "Hip Hop"; every spelling and casing collapses to it.
        assert_eq!(canonicalize_genre("Hip-Hop"), "Hip Hop");
        assert_eq!(canonicalize_genre("hip-hop"), "Hip Hop");
        assert_eq!(canonicalize_genre("HIP-HOP"), "Hip Hop");
        assert_eq!(canonicalize_genre("Hip Hop"), "Hip Hop");
    }

    #[test]
    fn test_canonicalize_genre_leaves_facets_and_compounds_intact() {
        // Ni las facetas de una sola variante ni los compuestos que comparten
        // palabras con filas de la matriz se fusionan o mutan.
        let cases = [
            "Early R&B",
            "Rhythm And Blues",
            "Rhythm & Blues",
            "Adult Contemporary R&B",
            "Emo-Pop",
            "World-Fusion",
            // Jazz vocal facets stay separate (owner decision, documented in matrix)
            "Jazz Vocal",
            "Jazz Vocals",
            "Vocal Jazz",
            "Party Rap",
            "Oldies Rock",
            "English Folk",
            "Spanish Pop",
            "Post-Punk",
            "Indie Rock",
            "K-Pop",
            "Synthpop Legends",
            "Progressive / Ambient",
            "Glam Rock / Berlin Trilogy",
        ];

        for genre in cases {
            assert_eq!(canonicalize_genre(genre), genre, "{genre} no debe mutar");
        }
    }

    #[test]
    fn test_fuse_genres_applies_matrix_after_validation_before_dedupe() {
        // Owner integration example from S184
        let fused = fuse_genres(&["r&b; R B; Funk"]);
        assert_eq!(fused, vec!["R&B".to_string(), "Funk".to_string()]);

        // Variants arriving from different providers collapse into one winner
        let fused_multi = fuse_genres(&["Synthpop", "Synth Pop", "Rock"]);
        assert_eq!(
            fused_multi,
            vec!["Synth-Pop".to_string(), "Rock".to_string()]
        );

        // Junk still wins over canonicalization: validation happens first
        assert_eq!(
            fuse_genres(&["Synthpop_soft Rock_pop"]),
            Vec::<String>::new()
        );
    }

    /// Marcadores de relleno de los proveedores y cadenas de un carácter: no
    /// son géneros. Con dos caracteres ya puede serlo («Oi»).
    #[test]
    fn test_placeholders_and_single_characters_are_not_genres() {
        for junk in ["x", "Unknown", "N/A", "null", "None", "???", "--", "-"] {
            assert!(!is_valid_genre(junk), "{junk:?}");
        }
        assert!(is_valid_genre("Oi"));
    }

    /// El enriquecimiento pasa título, artista, álbum y sello: un «género»
    /// que repite cualquiera de ellos es un error de scraping.
    #[test]
    fn test_genre_equal_to_a_context_field_is_rejected() {
        let ctx = GenreContext::new()
            .with_title(Some("Heroes"))
            .with_artist(Some("David Bowie"))
            .with_album(Some("Low"))
            .with_label(Some("RCA"));
        for same in ["heroes", " DAVID BOWIE ", "Low", "rca"] {
            assert!(!is_valid_genre_with_context(same, Some(&ctx)), "{same:?}");
        }
        for genre in ["Art Rock", "Heroes Rock"] {
            assert!(is_valid_genre_with_context(genre, Some(&ctx)), "{genre:?}");
        }
    }

    /// La duplicación inmediata («Indieindie») solo se busca en cadenas de
    /// longitud par y de 6 bytes o más: un género real de longitud par no la
    /// dispara, ni uno corto que repite sílaba («Juju»).
    #[test]
    fn test_even_length_genres_are_not_taken_for_duplicated_words() {
        for genre in ["Garage", "Techno", "Shoegaze", "Juju"] {
            assert!(is_valid_genre(genre), "{genre}");
        }
    }

    /// Siglas conocidas en mayúsculas; una etiqueta toda en mayúsculas o toda
    /// en minúsculas pasa a Title Case por palabra y por tramo con guion; con
    /// mayúsculas mezcladas solo se sube la primera letra.
    #[test]
    fn test_normalize_genre_token_casing() {
        for (input, expected) in [
            ("edm", "EDM"),
            ("Idm", "IDM"),
            ("ost", "OST"),
            ("dj", "DJ"),
            ("Bpm", "BPM"),
            ("uk garage", "UK Garage"),
            ("ART ROCK", "Art Rock"),
            ("art rock", "Art Rock"),
            ("post-punk revival", "Post-Punk Revival"),
            ("música Latina", "Música Latina"),
            ("Synth-pop", "Synth-pop"),
        ] {
            assert_eq!(normalize_genre_token(input), expected, "{input:?}");
        }
    }

    /// La clave de la matriz ignora tildes y separadores: una variante con
    /// tilde o con otro separador cae en su fila canónica.
    #[test]
    fn test_variant_spellings_with_accents_or_separators_fold_onto_their_row() {
        for (input, expected) in [
            ("Électro-Pop", "Electropop"),
            ("Nü Metal", "Nu Metal"),
            ("Röck & Röll", "Rock And Roll"),
            ("Punk Pop", "Pop Punk"),
            ("R & B", "R&B"),
        ] {
            assert_eq!(fuse_genres(&[input]), [expected], "{input:?}");
        }
    }

    /// #875: Qobuz devuelve el género en el idioma de la cuenta. La forma
    /// canónica es el inglés, sea cual sea el país.
    #[test]
    fn localized_qobuz_genres_become_english() {
        for (input, expected) in [
            ("Alternativa & Indie", "Alternative & Indie"),
            ("Alternatif & Indé", "Alternative & Indie"),
            ("Electrónica", "Electronic"),
            ("Électronique", "Electronic"),
            ("Elektronisch", "Electronic"),
            ("Bandas sonoras de cine", "Soundtrack"),
            ("Bandes originales de films", "Soundtrack"),
            ("Clásica", "Classical"),
            ("Música del mundo", "World"),
            ("Rock alternativo", "Alternative Rock"),
            ("ELECTRÓNICA", "Electronic"),
            ("  electrónica  ", "Electronic"),
        ] {
            assert_eq!(canonicalize_genre(input), expected, "{input:?}");
            assert_eq!(fuse_genres(&[input]), [expected], "fusion de {input:?}");
        }
    }

    /// Idempotente: aplicar la normalización a su propia salida no cambia nada,
    /// y los géneros ya en inglés (de otras fuentes) quedan como están.
    #[test]
    fn localized_genre_normalisation_is_idempotent_and_leaves_english_alone() {
        for (canonical, variants) in LOCALIZED_GENRE_TO_ENGLISH {
            assert_eq!(canonicalize_genre(canonical), *canonical);
            for variant in *variants {
                let once = canonicalize_genre(variant);
                assert_eq!(once, *canonical, "{variant:?}");
                assert_eq!(canonicalize_genre(&once), once, "{variant:?}");
            }
        }
        for english in [
            "Alternative Rock",
            "Electronic",
            "Jazz",
            "Video Game Soundtrack",
        ] {
            assert_eq!(canonicalize_genre(english), english);
        }
        // Sin acento es otro término (género inglés de AllMusic): no se toca.
        assert_eq!(canonicalize_genre("Electronica"), "Electronica");
        // Sin coincidencia exacta no se inventa nada.
        assert_eq!(
            canonicalize_genre("Electrónica experimental"),
            "Electrónica experimental"
        );
        assert_eq!(localized_genre_to_english(""), None);
        assert_eq!(localized_genre_to_english("Shoegaze"), None);
    }

    /// El mismo género en español (Qobuz) e inglés (otra fuente) es uno solo.
    #[test]
    fn the_same_genre_in_two_languages_fuses_to_one() {
        assert_eq!(
            fuse_genres(&["Electrónica", "Electronic", "Alternative Rock"]),
            ["Electronic", "Alternative Rock"]
        );
        assert_eq!(
            format_fused_genres(&["Bandas sonoras de cine; Clásica"]).as_deref(),
            Some("Soundtrack; Classical")
        );
    }

    /// STYLE, MOOD y TAGS solo se parten por ';': ahí la barra es parte de un
    /// descriptor compuesto. GENRE parte también por '/'.
    #[test]
    fn test_semicolon_only_fusion_keeps_slash_composites() {
        let inputs = ["Glam Rock / Berlin Trilogy", "Art Rock; Krautrock"];
        assert_eq!(
            fuse_genres_semicolon_only(&inputs),
            ["Glam Rock / Berlin Trilogy", "Art Rock", "Krautrock"]
        );
        assert_eq!(
            fuse_genres(&inputs),
            ["Glam Rock", "Berlin Trilogy", "Art Rock", "Krautrock"]
        );
    }
}

// ── DT-06 (#528): taxonomía fija de familias ────────────────────────────────

/// Sube cuando cambia [`GENRE_FAMILIES`]: lo guardado con otra versión se
/// recalcula.
pub const GENRE_TAXONOMY_VERSION: i64 = 1;

/// `(familia, nombres que pertenecen a ella)`. Una familia vale también para
/// los compuestos que terminan en su nombre o en uno de la lista («Indie Rock»
/// es Rock). Lo que no encaja se queda sin familia: no se adivina.
const GENRE_FAMILIES: &[(&str, &[&str])] = &[
    ("Pop", &["k pop", "j pop", "electropop"]),
    ("Rock", &["grunge", "rock and roll", "shoegaze"]),
    ("Metal", &["rap metal", "metalcore"]),
    ("Punk", &["hardcore", "post hardcore", "emo"]),
    ("Hip Hop", &["rap", "trap", "drill"]),
    (
        "Electronic",
        &[
            "electronica",
            "house",
            "techno",
            "trance",
            "dubstep",
            "drum and bass",
            "drum bass",
            "edm",
            "idm",
            "ambient",
            "trip hop",
            "synthwave",
            "dance",
            "disco",
        ],
    ),
    ("R&B", &["r b", "rnb", "soul", "funk"]),
    ("Jazz", &["bebop", "post bop", "swing"]),
    ("Blues", &[]),
    ("Classical", &["opera", "baroque"]),
    ("Country", &["bluegrass", "americana"]),
    ("Folk", &["singer songwriter"]),
    (
        "Latin",
        &[
            "reggaeton",
            "salsa",
            "bachata",
            "cumbia",
            "merengue",
            "bolero",
            "regional mexicano",
            "banda",
            "norteño",
            "corridos",
            "mariachi",
            "bossa nova",
        ],
    ),
    ("Reggae", &["ska", "dub", "dancehall"]),
    ("Soundtrack", &["film score", "ost"]),
    ("World", &["afrobeat", "flamenco"]),
    ("Children's", &[]),
];

/// Familia de un género según la taxonomía fija, o `None`.
pub fn genre_family(term: &str) -> Option<&'static str> {
    let key = genre_variant_key(&canonicalize_genre(term));
    if key.is_empty() {
        return None;
    }
    let names = |family: &str, extra: &'static [&'static str]| {
        std::iter::once(genre_variant_key(family))
            .chain(extra.iter().map(|n| genre_variant_key(n)))
            .collect::<Vec<_>>()
    };
    // Primero el nombre exacto («Trip Hop» no es Hip Hop, «Rap Metal» es Metal).
    for (family, extra) in GENRE_FAMILIES {
        if names(family, extra).contains(&key) {
            return Some(family);
        }
    }
    for (family, extra) in GENRE_FAMILIES {
        if names(family, extra)
            .iter()
            .any(|n| key.ends_with(&format!(" {n}")))
        {
            return Some(family);
        }
    }
    None
}

#[cfg(test)]
mod family_tests {
    use super::genre_family;

    #[test]
    fn genres_map_to_a_fixed_family_or_to_none() {
        for (genre, family) in [
            ("Indie Rock", Some("Rock")),
            ("Alternativa y Indie", None),
            ("Trip-Hop", Some("Electronic")),
            ("Rap-Metal", Some("Metal")),
            ("Latin Pop", Some("Pop")),
            ("Música electrónica", Some("Electronic")),
            ("Rnb", Some("R&B")),
            ("Shibuya-kei", None),
        ] {
            assert_eq!(genre_family(genre), family, "{genre}");
        }
    }
}
