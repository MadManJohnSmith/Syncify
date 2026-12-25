//! Señales deterministas de la capa de decisiones (#526, #527, #529, #532;
//! `docs/features/decisiones-tipadas.md`, DT-04/05/07/10).
//!
//! Son reglas locales, sin modelo ni red. Ninguna modifica nada: dicen qué se
//! ve raro y el código que llama (o una persona) decide.

use crate::metadata::clean_title_and_extract_featured;

// ── DT-04: impostores ───────────────────────────────────────────────────────

/// Por qué un candidato parece otra cosa que lo pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpostorMarker {
    Karaoke,
    Tribute,
    SpedOrSlowed,
    Clean,
}

impl ImpostorMarker {
    pub fn code(self) -> &'static str {
        match self {
            Self::Karaoke => "karaoke",
            Self::Tribute => "tribute",
            Self::SpedOrSlowed => "sped_or_slowed",
            Self::Clean => "clean",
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
    let joined = text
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
    ) {
        found.push(ImpostorMarker::Karaoke);
    }
    if has_any(&everything, &["tribute", "tributo", "cover band"]) {
        found.push(ImpostorMarker::Tribute);
    }
    if has_any(
        &everything,
        &["sped up", "speed up", "nightcore", "slowed", "slowed down"],
    ) {
        found.push(ImpostorMarker::SpedOrSlowed);
    }
    // «Clean» es también un título de canción: solo cuenta como calificador.
    let clean_qualifier = qualifiers(t.title)
        .iter()
        .map(String::as_str)
        .chain(t.version)
        .map(words)
        .any(|q| q == " clean " || has_any(&q, &["clean version", "clean edit"]));
    let clean_album = t
        .album
        .is_some_and(|a| has_any(&words(a), &["clean version"]));
    if clean_qualifier || clean_album {
        found.push(ImpostorMarker::Clean);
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
        && w.iter()
            .any(|w| matches!(*w, "remaster" | "remastered" | "explicit" | "version"))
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

fn title_case(title: &str) -> String {
    title
        .split(' ')
        .map(|word| {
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
        issues.push(issue("all_caps_title", Some(title_case(title))));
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

/// Códigos de lo que parece mal en una letra: `lyrics_filler` (anuncio, aviso o
/// relleno), `lyrics_translation` y `lyrics_other_song`.
pub fn lyrics_issues(content: &str, title: &str) -> Vec<&'static str> {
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
    let repeated = lines.len() >= 8 && lines.iter().all(|l| l.eq_ignore_ascii_case(&lines[0]));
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
        if !crate::metadata::title_matches(title, tagged) {
            issues.push("lyrics_other_song");
        }
    }
    issues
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
    fn explicit_words_are_counted_as_whole_words() {
        assert_eq!(
            explicit_word_count("[00:01.00]What the fuck, qué mierda"),
            2
        );
        assert_eq!(explicit_word_count("Scunthorpe computa"), 0);
    }
}
