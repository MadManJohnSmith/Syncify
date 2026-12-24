//! Qué grabación es la pista y qué canción hay que buscarle (ADR-0027 §3).
//!
//! Una versión de karaoke canta la letra de la original, así que se busca la
//! original; una instrumental pura no tiene letra que buscar. La versión se lee
//! de los calificativos del título («(Karaoke Version)», «- Instrumental»),
//! nunca del título base: «Karaoke» de Drake es una canción normal.

use crate::text::fold;

/// Tipo de grabación a efectos de letra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingKind {
    /// Una canción con voz: se busca su propia letra.
    Song,
    /// Karaoke o pista de acompañamiento: usa la letra de la original.
    Karaoke,
    /// Instrumental pura: no tiene letra.
    Instrumental,
}

/// Con qué título y artista se pide la letra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsQuery {
    pub kind: RecordingKind,
    pub artist: String,
    pub title: String,
}

/// Margen para dar por igual la duración de una karaoke y la de la original: el
/// mismo ±2 s con el que el resto de la app une grabaciones.
pub const KARAOKE_SYNC_TOLERANCE_SEC: f64 = 2.0;

const KARAOKE_MARKS: &[&str] = &[
    "karaoke",
    "backing track",
    "minus one",
    "originally performed by",
    "originally by",
    "made famous by",
    "in the style of",
    "pista de acompanamiento",
    "al estilo de",
    "popularizado por",
];

/// Tras una de estas fórmulas viene el artista de la original.
const ORIGINAL_ARTIST_MARKS: &[&str] = &[
    "originally performed by ",
    "made famous by ",
    "in the style of ",
    "originally by ",
    "popularizado por ",
    "al estilo de ",
];

/// Un calificativo del título: su texto y el tramo de bytes que ocupa, con sus
/// paréntesis o su guion.
struct Qualifier<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// `(…)`, `[…]` y el tramo tras cada « - ».
fn qualifiers(title: &str) -> Vec<Qualifier<'_>> {
    let mut found = Vec::new();
    let mut open: Option<(usize, char)> = None;
    for (index, c) in title.char_indices() {
        match (c, open) {
            ('(', None) => open = Some((index, ')')),
            ('[', None) => open = Some((index, ']')),
            (c, Some((start, close))) if c == close => {
                found.push(Qualifier {
                    text: &title[start + 1..index],
                    start,
                    end: index + c.len_utf8(),
                });
                open = None;
            }
            _ => {}
        }
    }
    for (index, _) in title.match_indices(" - ") {
        let text_start = index + " - ".len();
        let end = title[text_start..]
            .find(['(', '['])
            .into_iter()
            .chain(title[text_start..].find(" - "))
            .min()
            .map_or(title.len(), |offset| text_start + offset);
        found.push(Qualifier {
            text: &title[text_start..end],
            start: index,
            end,
        });
    }
    found
}

fn has_mark(text: &str, marks: &[&str]) -> bool {
    let folded = fold(text);
    marks.iter().any(|mark| folded.contains(mark))
}

fn is_instrumental_mark(text: &str) -> bool {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word, "instrumental" | "instrumentals" | "instrumentale"))
}

/// Artista de la original si el calificativo lo nombra, con su grafía.
fn original_artist(text: &str) -> Option<String> {
    let folded = fold(text);
    // `fold` puede cambiar el número de bytes pero no el de caracteres salvo en
    // minúsculas que se expanden; entonces no se puede cortar el original.
    if folded.chars().count() != text.chars().count() {
        return None;
    }
    let (mark_at, mark) = ORIGINAL_ARTIST_MARKS
        .iter()
        .filter_map(|mark| folded.find(mark).map(|at| (at, *mark)))
        .min_by_key(|(at, _)| *at)?;
    let skip = folded[..mark_at + mark.len()].chars().count();
    let artist: String = text.chars().skip(skip).collect();
    let artist = artist.trim();
    // «[Originally Performed By X] karaoke version» en un mismo tramo.
    // El corte se cuenta en caracteres: con tildes los bytes no coinciden.
    let folded = fold(artist);
    let keep = folded
        .find(" karaoke")
        .map_or(usize::MAX, |at| folded[..at].chars().count());
    let artist: String = artist.chars().take(keep).collect();
    let artist = artist.trim();
    (!artist.is_empty()).then(|| artist.to_string())
}

/// Traduce la pista a la consulta de letra que le corresponde.
pub fn lyrics_query(artist: &str, title: &str) -> LyricsQuery {
    let qualifiers = qualifiers(title);
    let karaoke: Vec<&Qualifier<'_>> = qualifiers
        .iter()
        .filter(|q| has_mark(q.text, KARAOKE_MARKS))
        .collect();

    if karaoke.is_empty() {
        let kind = if qualifiers.iter().any(|q| is_instrumental_mark(q.text)) {
            RecordingKind::Instrumental
        } else {
            RecordingKind::Song
        };
        return LyricsQuery {
            kind,
            artist: artist.to_string(),
            title: title.to_string(),
        };
    }

    let original = karaoke.iter().find_map(|q| original_artist(q.text));
    let mut clean = String::with_capacity(title.len());
    for (index, c) in title.char_indices() {
        let dropped = qualifiers.iter().any(|q| {
            (q.start..q.end).contains(&index)
                && (has_mark(q.text, KARAOKE_MARKS) || is_instrumental_mark(q.text))
        });
        if !dropped {
            clean.push(c);
        }
    }
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    LyricsQuery {
        kind: RecordingKind::Karaoke,
        artist: original.unwrap_or_else(|| artist.to_string()),
        title: if clean.is_empty() {
            title.to_string()
        } else {
            clean
        },
    }
}

/// Título para pedir la letra de una pista cuyo servicio sirve la versión aparte
/// del título. Solo se añade la que cambia qué letra le toca (karaoke o
/// instrumental): «Remastered» o «Live» no ayudan a encontrarla.
pub fn lyrics_title(title: &str, version: Option<&str>) -> String {
    match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(version) if has_mark(version, KARAOKE_MARKS) || is_instrumental_mark(version) => {
            format!("{title} ({version})")
        }
        _ => title.to_string(),
    }
}

/// Si los tiempos de la original sirven para una karaoke de `track_sec`. Sin una
/// de las dos duraciones no se puede saber, y entonces no sirven.
pub fn karaoke_timings_apply(track_sec: f64, original_sec: Option<f64>) -> bool {
    track_sec > 0.0
        && original_sec.is_some_and(|original| {
            original > 0.0 && (original - track_sec).abs() <= KARAOKE_SYNC_TOLERANCE_SEC
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(artist: &str, title: &str) -> (RecordingKind, String, String) {
        let q = lyrics_query(artist, title);
        (q.kind, q.artist, q.title)
    }

    #[test]
    fn a_karaoke_track_asks_for_the_original_song_and_artist() {
        for title in [
            "Angels (Originally Performed by Robbie Williams) [Karaoke Version]",
            "Angels (Karaoke Version) [Originally Performed By Robbie Williams]",
            "Angels - Karaoke Version Originally Performed By Robbie Williams",
            "Angels (In the Style of Robbie Williams) [Karaoke Instrumental]",
        ] {
            assert_eq!(
                query("Karaoke Universe", title),
                (
                    RecordingKind::Karaoke,
                    "Robbie Williams".into(),
                    "Angels".into()
                ),
                "{title}"
            );
        }
    }

    #[test]
    fn an_official_karaoke_keeps_its_own_artist_and_other_qualifiers() {
        assert_eq!(
            query("Sabrina Carpenter", "Espresso (feat. X) (Karaoke)"),
            (
                RecordingKind::Karaoke,
                "Sabrina Carpenter".into(),
                "Espresso (feat. X)".into()
            )
        );
    }

    #[test]
    fn an_accented_original_artist_is_not_cut_short() {
        for (name, title) in [
            ("Björk", "Jóga (Originally by Björk karaoke version)"),
            (
                "Sigur Rós",
                "Hoppípolla [In the Style of Sigur Rós Karaoke]",
            ),
            ("Ñu Ñandú", "X (Originally Performed By Ñu Ñandú karaoke)"),
        ] {
            assert_eq!(query("Karaoke Universe", title).1, name);
        }
    }

    #[test]
    fn a_pure_instrumental_is_recognised_only_by_its_qualifier() {
        for title in [
            "Numb (Instrumental)",
            "Numb - Instrumental Version",
            "Numb [Official Instrumental]",
        ] {
            assert_eq!(query("Linkin Park", title).0, RecordingKind::Instrumental);
        }
        for title in ["Karaoke", "Instrumental", "Numb", "Numb (Live)", "A - B"] {
            assert_eq!(
                query("Drake", title),
                (RecordingKind::Song, "Drake".into(), title.into()),
                "{title}"
            );
        }
    }

    #[test]
    fn a_separate_version_only_counts_when_it_changes_the_lyrics() {
        assert_eq!(
            lyrics_title("Numb", Some(" Instrumental ")),
            "Numb (Instrumental)"
        );
        assert_eq!(
            query("X", &lyrics_title("Numb", Some("Karaoke Version"))).0,
            RecordingKind::Karaoke
        );
        for version in [None, Some(""), Some("Remastered 2011"), Some("Live")] {
            assert_eq!(lyrics_title("Numb", version), "Numb");
        }
    }

    #[test]
    fn original_timings_need_a_known_and_matching_duration() {
        assert!(karaoke_timings_apply(265.0, Some(266.9)));
        assert!(!karaoke_timings_apply(265.0, Some(268.0)));
        assert!(!karaoke_timings_apply(265.0, None));
        assert!(!karaoke_timings_apply(0.0, Some(265.0)));
    }

    #[test]
    fn hostile_titles_never_panic() {
        for title in [
            "",
            "(",
            ")",
            "([)]",
            " - ",
            "İ (karaoke) İ",
            "a - b - (c",
            "【カラオケ】",
            "( - )",
            "x (İoriginally by İ)",
        ] {
            let _ = lyrics_query("a", title);
        }
    }
}
