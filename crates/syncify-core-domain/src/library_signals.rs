//! Señales deterministas de la capa de decisiones (#526, #527, #529, #532;
//! `docs/features/decisiones-tipadas.md`, DT-04/05/07/10).
//!
//! Son reglas locales, sin modelo ni red. Ninguna modifica nada: dicen qué se
//! ve raro y el código que llama (o una persona) decide.

use unicode_normalization::UnicodeNormalization;

use crate::metadata::clean_title_and_extract_featured;

/// Sube cuando una regla cambia lo que marca: cada decisión guarda con cuál se
/// tomó.
pub const RULES_VERSION: i64 = 2;

// ── DT-04: impostores ───────────────────────────────────────────────────────

/// Por qué un candidato parece otra cosa que lo pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpostorMarker {
    Karaoke,
    Tribute,
    SpedOrSlowed,
    Clean,
    /// Versión de otro intérprete (incluye 8-bit y arreglos de cuna).
    Cover,
    Instrumental,
}

impl ImpostorMarker {
    pub fn code(self) -> &'static str {
        match self {
            Self::Karaoke => "karaoke",
            Self::Tribute => "tribute",
            Self::SpedOrSlowed => "sped_or_slowed",
            Self::Clean => "clean",
            Self::Cover => "cover",
            Self::Instrumental => "instrumental",
        }
    }
}

/// Lo que se sabe de un lado (lo pedido o lo que ofrece el proveedor).
#[derive(Debug, Clone, Copy, Default)]
pub struct TrackText<'a> {
    pub title: &'a str,
    /// Calificador que algunos catálogos sirven fuera del título.
    pub version: Option<&'a str>,
    pub artist: &'a str,
    pub album: Option<&'a str>,
}

/// Minúsculas, solo palabras, con un espacio a cada lado para buscar frases
/// enteras.
fn words(text: &str) -> String {
    // NFC: una tilde descompuesta partiría la palabra en dos.
    let joined = text
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    format!(" {joined} ")
}

fn has_any(haystack: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| haystack.contains(&format!(" {p} ")))
}

/// Trozos entre paréntesis o corchetes, o tras « - ».
fn qualifiers(title: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut inside = false;
    for c in title.replace(" - ", "\u{1}").chars() {
        match c {
            '(' | '[' | '\u{1}' => {
                if inside {
                    found.push(std::mem::take(&mut current));
                }
                current.clear();
                inside = true;
            }
            ')' | ']' => {
                if inside {
                    found.push(std::mem::take(&mut current));
                }
                inside = false;
            }
            _ if inside => current.push(c),
            _ => {}
        }
    }
    if inside {
        found.push(current);
    }
    found
}

fn markers_of(t: TrackText<'_>) -> Vec<ImpostorMarker> {
    let everything = words(&format!(
        "{} {} {} {}",
        t.title,
        t.version.unwrap_or_default(),
        t.artist,
        t.album.unwrap_or_default()
    ));
    let mut found = Vec::new();
    if has_any(
        &everything,
        &[
            "karaoke",
            "originally performed by",
            "in the style of",
            "made famous by",
            "backing track",
        ],
    ) || everything.contains("カラオケ")
    {
        found.push(ImpostorMarker::Karaoke);
    }
    // Un disco propio puede llamarse «Tribute»: en el álbum solo cuenta la
    // fórmula de homenaje.
    let performer = words(&format!(
        "{} {} {}",
        t.title,
        t.version.unwrap_or_default(),
        t.artist
    ));
    let tribute_album = t.album.is_some_and(|a| {
        has_any(
            &words(a),
            &[
                "tribute to",
                "a tribute",
                "tribute band",
                "tribute album",
                "tributo a",
                "homenaje a",
                "cover band",
            ],
        )
    });
    if has_any(
        &performer,
        &["tribute", "tributo", "homenaje a", "cover band"],
    ) || tribute_album
    {
        found.push(ImpostorMarker::Tribute);
    }
    if has_any(
        &everything,
        &[
            "sped up",
            "spedup",
            "speed up",
            "nightcore",
            "slowed",
            "slowed down",
        ],
    ) {
        found.push(ImpostorMarker::SpedOrSlowed);
    }
    // «Clean», «Cover» o «Instrumental» son también títulos de canción: solo
    // cuentan como calificador.
    let qualifiers: Vec<String> = qualifiers(t.title)
        .iter()
        .map(String::as_str)
        .chain(t.version)
        .map(words)
        .collect();
    let clean_qualifier = qualifiers.iter().any(|q| {
        q == " clean "
            || has_any(q, &["censored", "censurada", "censurado"])
            || (has_any(q, &["clean"]) && has_any(q, &["version", "edit", "radio"]))
    });
    let clean_album = t
        .album
        .is_some_and(|a| has_any(&words(a), &["clean version"]));
    if clean_qualifier || clean_album {
        found.push(ImpostorMarker::Clean);
    }
    let cover_qualifier = qualifiers
        .iter()
        .any(|q| q.ends_with(" cover ") || has_any(q, &["cover version", "version cover"]));
    let arranged = qualifiers
        .iter()
        .any(|q| has_any(q, &["8 bit", "lullaby version", "lullaby rendition"]));
    if cover_qualifier || arranged {
        found.push(ImpostorMarker::Cover);
    }
    if qualifiers.iter().any(|q| has_any(q, &["instrumental"])) {
        found.push(ImpostorMarker::Instrumental);
    }
    found
}

/// Marcas que lleva el candidato y que lo pedido no lleva.
pub fn impostor_markers(wanted: TrackText<'_>, candidate: TrackText<'_>) -> Vec<ImpostorMarker> {
    let asked = markers_of(wanted);
    markers_of(candidate)
        .into_iter()
        .filter(|m| !asked.contains(m))
        .collect()
}

// ── DT-07: limpieza de etiquetas ────────────────────────────────────────────

/// Un problema en las etiquetas, con el cambio propuesto cuando hay uno que no
/// pierde información.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagIssue {
    pub code: &'static str,
    pub proposed_title: Option<String>,
}

fn is_neutral_tag_qualifier(q: &str) -> bool {
    let w = words(q);
    let w: Vec<&str> = w.split_whitespace().collect();
    !w.is_empty()
        && w.iter().all(|w| {
            matches!(
                *w,
                "remaster" | "remastered" | "explicit" | "version" | "album"
            ) || w.parse::<u16>().is_ok_and(|y| (1900..2100).contains(&y))
        })
        // «Version» a secas o con un año puede ser una regrabación.
        && (w
            .iter()
            .any(|w| matches!(*w, "remaster" | "remastered" | "explicit"))
            || w == ["album", "version"])
}

fn strip_neutral_qualifiers(title: &str) -> String {
    let mut out = title.trim().to_string();
    for q in qualifiers(title) {
        if !is_neutral_tag_qualifier(&q) {
            continue;
        }
        for wrapped in [format!("({q})"), format!("[{q}]"), format!(" - {q}")] {
            out = out.replace(&wrapped, "");
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_all_caps(title: &str) -> bool {
    let long_words = title
        .split_whitespace()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .count();
    long_words >= 2
        && title.chars().any(char::is_uppercase)
        && !title.chars().any(char::is_lowercase)
}

/// El título declara entre paréntesis que es la versión explícita.
pub fn title_declares_explicit(title: &str) -> bool {
    qualifiers(title)
        .iter()
        .any(|q| is_neutral_tag_qualifier(q) && has_any(&words(q), &["explicit"]))
}

/// Siglas habituales que tienen vocales y no se distinguen de una palabra.
const ACRONYMS: &[&str] = &[
    "abba", "ac", "bts", "dj", "dna", "ii", "iii", "iv", "mia", "uk", "usa", "vi", "vii",
];

fn keeps_capitals(word: &str) -> bool {
    let letters: String = word
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    ACRONYMS.contains(&letters.as_str())
        || word.chars().any(|c| c.is_ascii_digit() || c == '/')
        || word.trim_end_matches('.').contains('.')
        || (letters.is_ascii() && !letters.contains(['a', 'e', 'i', 'o', 'u', 'y']))
}

/// Qué palabras forman el nombre completo de un artista que se escribe en
/// mayúsculas.
fn credited_spans(parts: &[&str], credited: &[&str]) -> Vec<bool> {
    let mut keep = vec![false; parts.len()];
    for artist in credited {
        let name: Vec<&str> = artist.split_whitespace().collect();
        if name.is_empty() || artist.chars().any(char::is_lowercase) {
            continue;
        }
        for (start, window) in parts.windows(name.len()).enumerate() {
            if window == name.as_slice() {
                keep[start..start + name.len()].fill(true);
            }
        }
    }
    keep
}

fn title_case(title: &str, credited: &[&str]) -> String {
    let parts: Vec<&str> = title.split(' ').collect();
    let named = credited_spans(&parts, credited);
    parts
        .iter()
        .zip(named)
        .map(|(&word, named)| {
            if named || keeps_capitals(word) {
                return word.to_string();
            }
            let mut first = true;
            word.chars()
                .flat_map(|c| {
                    let out: Vec<char> = if first && c.is_alphabetic() {
                        first = false;
                        vec![c]
                    } else {
                        c.to_lowercase().collect()
                    };
                    out
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_placeholder_title(title: &str) -> bool {
    let w = words(title);
    let w: Vec<&str> = w.split_whitespace().collect();
    match w.as_slice() {
        ["track" | "pista", n] => n.chars().all(|c| c.is_ascii_digit()),
        ["unknown"] | ["unknown", "title" | "track"] | ["untitled", "track"] => true,
        _ => false,
    }
}

/// `credited` son los artistas que la pista ya tiene enlazados.
pub fn tag_issues(title: &str, credited: &[&str]) -> Vec<TagIssue> {
    let mut issues = Vec::new();
    let title = title.trim();
    let issue = |code, proposed_title: Option<String>| TagIssue {
        code,
        proposed_title: proposed_title.filter(|p| !p.is_empty() && p != title),
    };

    if is_placeholder_title(title) {
        issues.push(issue("placeholder_title", None));
    }
    if credited.is_empty()
        || credited.iter().all(|a| {
            matches!(
                words(a).trim(),
                "" | "unknown" | "unknown artist" | "artista desconocido"
            )
        })
    {
        issues.push(issue("unknown_artist", None));
    }
    let (base, featured) = clean_title_and_extract_featured(title);
    if !featured.is_empty() {
        // Quitar el «feat.» solo si nadie se pierde: todos ya están acreditados.
        let all_credited = featured
            .iter()
            .all(|f| credited.iter().any(|c| words(c) == words(f)));
        issues.push(issue("featured_in_title", all_credited.then_some(base)));
    }
    let stripped = strip_neutral_qualifiers(title);
    if stripped != title {
        issues.push(issue("qualifier_in_title", Some(stripped)));
    }
    if is_all_caps(title) {
        let proposed = title_case(title, credited);
        // Solo siglas: no hay nada que corregir.
        if proposed != title {
            issues.push(issue("all_caps_title", Some(proposed)));
        }
    }
    issues
}

// ── DT-05: letras basura ────────────────────────────────────────────────────

/// Quita marcas de tiempo LRC y etiquetas TTML; una línea por verso.
fn lyric_lines(content: &str) -> Vec<String> {
    let text = if content.trim_start().starts_with('<') {
        content.replace("</p>", "\n")
    } else {
        content.to_string()
    };
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut line = String::new();
        let mut depth = 0u32;
        for c in raw.chars() {
            match c {
                '<' | '[' => depth += 1,
                '>' | ']' => depth = depth.saturating_sub(1),
                _ if depth == 0 => line.push(c),
                _ => {}
            }
        }
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

fn lrc_tag<'a>(content: &'a str, tag: &str) -> Option<&'a str> {
    content.lines().find_map(|line| {
        line.trim()
            .strip_prefix('[')?
            .strip_suffix(']')?
            .strip_prefix(tag)?
            .strip_prefix(':')
            .map(str::trim)
            .filter(|v| !v.is_empty())
    })
}

fn has_non_latin(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_alphabetic() && !matches!(u32::from(c), 0..=0x24F | 0x1E00..=0x1EFF))
}

/// Resultado de analizar una letra en una sola pasada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsAnalysis {
    pub issues: Vec<&'static str>,
    pub has_explicit_word: bool,
}

/// Analiza una letra en una sola pasada de `lyric_lines` y normalización NFC:
/// detecta los códigos de problema y, si `check_explicit` es verdadero,
/// corta en cuanto encuentra la primera palabra explícita.
pub fn analyze_lyrics(content: &str, title: &str, check_explicit: bool) -> LyricsAnalysis {
    let mut issues = Vec::new();
    let lines = lyric_lines(content);
    let head = words(&lines.iter().take(3).cloned().collect::<Vec<_>>().join(" "));
    let all = words(&lines.join(" "));

    let advert = lines.iter().any(|l| {
        let l = l.to_lowercase();
        l.contains("http://") || l.contains("https://") || l.contains("www.")
    }) || has_any(
        &all,
        &[
            "you might also like",
            "lyrics not available",
            "letra no disponible",
            "lorem ipsum",
        ],
    );
    // Una canción puede ser solo su título repetido.
    let repeated = lines.len() >= 8
        && lines.iter().all(|l| l.eq_ignore_ascii_case(&lines[0]))
        && words(title) != words(&lines[0]);
    if advert || repeated {
        issues.push("lyrics_filler");
    }

    let translated_header = has_any(
        &head,
        &[
            "english translation",
            "traducción al español",
            "traduccion al español",
            "letra traducida",
            "translation by",
        ],
    ) || lines
        .first()
        .is_some_and(|l| matches!(words(l).trim(), "translation" | "traducción"));
    if translated_header && !has_any(&words(title), &["translation", "traducción"]) {
        issues.push("lyrics_translation");
    }

    if let Some(tagged) = lrc_tag(content, "ti") {
        // Un título romanizado no se puede comparar con el original, y el
        // apóstrofo tipográfico es el mismo apóstrofo.
        let plain = |s: &str| s.nfc().collect::<String>().replace('’', "'");
        if has_non_latin(title) == has_non_latin(tagged)
            && !crate::metadata::title_matches(&plain(title), &plain(tagged))
        {
            issues.push("lyrics_other_song");
        }
    }

    let has_explicit_word =
        check_explicit && all.split_whitespace().any(|w| EXPLICIT_WORDS.contains(&w));

    LyricsAnalysis {
        issues,
        has_explicit_word,
    }
}

/// Códigos de lo que parece mal en una letra: `lyrics_filler` (anuncio, aviso o
/// relleno), `lyrics_translation` y `lyrics_other_song`.
pub fn lyrics_issues(content: &str, title: &str) -> Vec<&'static str> {
    analyze_lyrics(content, title, false).issues
}

// ── DT-10: explícito sin la marca del proveedor ─────────────────────────────

const EXPLICIT_WORDS: &[&str] = &[
    "fuck",
    "fucked",
    "fucking",
    "fuckin",
    "motherfucker",
    "motherfucking",
    "shit",
    "bullshit",
    "bitch",
    "bitches",
    "pussy",
    "asshole",
    "nigga",
    "niggas",
    "puta",
    "putas",
    "puto",
    "putos",
    "mierda",
    "verga",
    "pendejo",
    "pendejos",
    "chingada",
    "chingado",
    "chingar",
    "cabrón",
    "cabron",
];

/// Cuántas palabras fuertes (inglés y español) hay en la letra.
pub fn explicit_word_count(content: &str) -> usize {
    lyric_lines(content)
        .iter()
        .map(|l| {
            words(l)
                .split_whitespace()
                .filter(|w| EXPLICIT_WORDS.contains(w))
                .count()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text<'a>(title: &'a str, artist: &'a str, album: Option<&'a str>) -> TrackText<'a> {
        TrackText {
            title,
            version: None,
            artist,
            album,
        }
    }

    #[test]
    fn a_karaoke_or_tribute_release_is_an_impostor() {
        let wanted = text("Yellow", "Coldplay", None);
        assert_eq!(
            impostor_markers(
                wanted,
                text("Yellow", "Coldplay", Some("Karaoke Hits Vol. 3"))
            ),
            vec![ImpostorMarker::Karaoke]
        );
        assert_eq!(
            impostor_markers(wanted, text("Yellow", "Coldplay Tribute Band", None)),
            vec![ImpostorMarker::Tribute]
        );
        assert_eq!(
            impostor_markers(wanted, text("Yellow (Sped Up)", "Coldplay", None)),
            vec![ImpostorMarker::SpedOrSlowed]
        );
    }

    #[test]
    fn what_was_asked_for_is_not_an_impostor() {
        let wanted = text("Tribute", "Tenacious D", None);
        assert!(impostor_markers(wanted, text("Tribute", "Tenacious D", None)).is_empty());
        // Una canción que se llama «Clean» no es una versión censurada.
        let clean = text("Clean", "Taylor Swift", None);
        assert!(impostor_markers(clean, clean).is_empty());
    }

    #[test]
    fn a_clean_qualifier_counts() {
        assert_eq!(
            impostor_markers(text("Song", "A", None), text("Song (Clean)", "A", None)),
            vec![ImpostorMarker::Clean]
        );
    }

    #[test]
    fn tag_issues_only_propose_what_loses_nothing() {
        let issues = tag_issues("Song (feat. B)", &["A"]);
        assert_eq!(issues[0].code, "featured_in_title");
        assert_eq!(issues[0].proposed_title, None, "B no está acreditado");
        let issues = tag_issues("Song (feat. B)", &["A", "B"]);
        assert_eq!(issues[0].proposed_title.as_deref(), Some("Song"));
        assert_eq!(
            tag_issues("Heroes - 2017 Remaster", &["Bowie"])[0]
                .proposed_title
                .as_deref(),
            Some("Heroes")
        );
        assert!(tag_issues("Heroes (Live)", &["Bowie"]).is_empty());
        assert_eq!(
            tag_issues("DON'T STOP ME", &["Queen"])[0]
                .proposed_title
                .as_deref(),
            Some("Don't Stop Me")
        );
        assert_eq!(tag_issues("Track 01", &["A"])[0].code, "placeholder_title");
        assert_eq!(
            tag_issues("Song", &["Unknown Artist"])[0].code,
            "unknown_artist"
        );
    }

    #[test]
    fn junk_lyrics_are_flagged_and_real_ones_are_not() {
        let real = "[00:01.00]Look at the stars\n[00:05.00]Look how they shine for you";
        assert!(lyrics_issues(real, "Yellow").is_empty());
        assert_eq!(
            lyrics_issues("Visit www.example.com for lyrics", "Yellow"),
            vec!["lyrics_filler"]
        );
        assert_eq!(
            lyrics_issues("[ti:Fix You]\n[00:01.00]When you try", "Yellow"),
            vec!["lyrics_other_song"]
        );
        assert_eq!(
            lyrics_issues("English Translation\nLook at the stars", "Amarillo"),
            vec!["lyrics_translation"]
        );
    }

    #[test]
    fn covers_instrumentals_and_translated_markers_are_impostors() {
        let wanted = text("Yellow", "Coldplay", None);
        for (title, artist, marker) in [
            ("Yellow (Metal Cover)", "X", ImpostorMarker::Cover),
            ("Yellow (8-Bit Version)", "X", ImpostorMarker::Cover),
            ("Yellow (Lullaby Rendition)", "X", ImpostorMarker::Cover),
            (
                "Yellow (Pista Instrumental)",
                "X",
                ImpostorMarker::Instrumental,
            ),
            ("Yellow", "Homenaje a Coldplay", ImpostorMarker::Tribute),
            ("Yellow (カラオケ)", "X", ImpostorMarker::Karaoke),
            ("Yellow (Spedup)", "X", ImpostorMarker::SpedOrSlowed),
            ("Yellow (Censurada)", "X", ImpostorMarker::Clean),
            ("Yellow (Clean Radio Edit)", "X", ImpostorMarker::Clean),
        ] {
            assert_eq!(
                impostor_markers(wanted, text(title, artist, None)),
                vec![marker],
                "{title} / {artist}"
            );
        }
    }

    #[test]
    fn an_original_album_called_tribute_is_not_an_impostor() {
        let wanted = text("Crazy Train", "Ozzy Osbourne", None);
        let candidate = text("Crazy Train", "Ozzy Osbourne", Some("Tribute"));
        assert!(impostor_markers(wanted, candidate).is_empty());
        let other = text("Crazy Train", "Ozzy Osbourne", Some("A Tribute to Ozzy"));
        assert_eq!(
            impostor_markers(wanted, other),
            vec![ImpostorMarker::Tribute]
        );
        let cover = text("Cover Me", "Bruce Springsteen", None);
        assert!(impostor_markers(wanted, cover).is_empty());
    }

    #[test]
    fn a_version_may_be_a_rerecording_and_acronyms_stay() {
        assert!(tag_issues("Song (2019 Version)", &["A"]).is_empty());
        assert!(tag_issues("Song (Version)", &["A"]).is_empty());
        assert_eq!(
            tag_issues("Song (Album Version)", &["A"])[0]
                .proposed_title
                .as_deref(),
            Some("Song")
        );
        assert!(title_declares_explicit("Song (Explicit)"));
        assert!(!title_declares_explicit("Explicit Content"));
        assert_eq!(
            tag_issues("ABBA MAMMA MIA", &["A"])[0]
                .proposed_title
                .as_deref(),
            Some("ABBA Mamma MIA")
        );
        assert!(tag_issues("AC DC TNT", &["A"]).is_empty());
    }

    #[test]
    fn repetitive_songs_romaji_and_decomposed_accents_are_not_errors() {
        let repeated = ["Around the world"; 12].join("\n");
        assert!(lyrics_issues(&repeated, "Around the World").is_empty());
        assert!(lyrics_issues("[ti:Yoru ni Kakeru]\nx", "夜に駆ける").is_empty());
        assert!(lyrics_issues("[ti:Don’t Stop]\nx", "Don't Stop").is_empty());
        assert_eq!(explicit_word_count("cabro\u{301}n"), 1);
    }

    #[test]
    fn markers_and_capitals_only_match_what_they_name() {
        let wanted = text("Song", "A", None);
        assert!(impostor_markers(wanted, text("Song", "A", Some("8-Bit Adventures"))).is_empty());
        assert!(!title_declares_explicit(
            "Song (Non-Explicit) (2011 Remaster)"
        ));
        assert_eq!(
            tag_issues("THE DAY IS", &["THE OFFSPRING"])[0]
                .proposed_title
                .as_deref(),
            Some("The Day Is")
        );
        assert_eq!(
            tag_issues("DJ KHALED INTRO", &["DJ KHALED"])[0]
                .proposed_title
                .as_deref(),
            Some("DJ KHALED Intro")
        );
        let love = ["Love"; 8].join("\n");
        assert_eq!(lyrics_issues(&love, "Love Story"), vec!["lyrics_filler"]);
    }

    #[test]
    fn explicit_words_are_counted_as_whole_words() {
        assert_eq!(
            explicit_word_count("[00:01.00]What the fuck, qué mierda"),
            2
        );
        assert_eq!(explicit_word_count("Scunthorpe computa"), 0);
    }

    #[test]
    fn single_pass_analyze_lyrics_matches_issues_and_explicit_across_formats() {
        let cases = [
            (
                "[00:01.00]Look at the stars\n[00:05.00]Look how they shine for you",
                "Yellow",
            ),
            (
                "[ti:Fix You]\n[00:01.00]What the fuck\n[00:05.00]Visit www.example.com",
                "Yellow",
            ),
            (
                "<tt><body><div><p begin=\"00:01.00\">English Translation</p><p begin=\"00:05.00\">Eres un cabro\u{301}n</p></div></body></tt>",
                "Amarillo",
            ),
            (
                "<tt><body><div><p>Scunthorpe computa</p><p>Clean verse</p></div></body></tt>",
                "Clean",
            ),
            (
                "cabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n\ncabro\u{301}n",
                "Other Title",
            ),
        ];

        for (content, title) in cases {
            let with_explicit = analyze_lyrics(content, title, true);
            assert_eq!(with_explicit.issues, lyrics_issues(content, title));
            assert_eq!(
                with_explicit.has_explicit_word,
                explicit_word_count(content) > 0
            );

            let without_explicit = analyze_lyrics(content, title, false);
            assert_eq!(without_explicit.issues, lyrics_issues(content, title));
            assert!(!without_explicit.has_explicit_word);
        }
    }
}
