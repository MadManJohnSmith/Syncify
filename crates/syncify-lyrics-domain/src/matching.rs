//! Porcentaje de coincidencia entre la pista pedida y la que devolvió una
//! Fuente (ADR-0027 §4.1).
//!
//! Se compara lo que la Fuente diga de su resultado: título, artista y duración.
//! Un dato que falta no resta: su peso se reparte entre los demás. Sin título ni
//! artista no hay con qué juzgar y el porcentaje es desconocido (`None`).

use crate::text::words;

const TITLE_WEIGHT: f64 = 0.5;
const ARTIST_WEIGHT: f64 = 0.3;
const DURATION_WEIGHT: f64 = 0.2;

/// Hasta aquí la duración es la misma; a partir de [`DURATION_FAR_SEC`] no aporta.
const DURATION_SAME_SEC: f64 = 2.0;
const DURATION_FAR_SEC: f64 = 10.0;

/// Lo que cuesta que una sea en vivo, remix, etc. y la otra no.
const VARIANT_PENALTY: f64 = 0.4;

/// Por debajo de esto el resultado es de otra canción y se descarta.
pub const MIN_MATCH_PERCENT: u8 = 50;
/// Desde aquí la coincidencia es fiable; por debajo, solo vale si no hay otra.
pub const TRUSTED_MATCH_PERCENT: u8 = 70;
/// Desde aquí dos candidatas cuentan como igual de exactas.
pub const EXACT_MATCH_PERCENT: u8 = 90;

/// Un título por debajo de este parecido es otra canción, digan lo que digan el
/// artista y la duración.
const MIN_TITLE_SCORE: f64 = 0.4;
/// Parecido de un título contenido entero en el otro («天使 Angels»).
const CONTAINED_TITLE_SCORE: f64 = 0.6;

/// Datos de la pista que una Fuente dice haber encontrado.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchedTrack {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration_sec: Option<f64>,
}

/// Versiones que son otra interpretación de la misma canción.
const VARIANTS: &[(&str, &[&str])] = &[
    ("live", &["live", "vivo", "unplugged"]),
    ("remix", &["remix", "rmx"]),
    ("acoustic", &["acoustic", "acustico", "acustica"]),
    ("demo", &["demo"]),
    ("karaoke", &["karaoke"]),
    ("instrumental", &["instrumental"]),
    ("speed", &["nightcore", "slowed", "sped"]),
];

/// Calificativos del título (paréntesis, corchetes y lo que sigue a « - »).
fn split_qualifiers(title: &str) -> (String, String) {
    let mut base = String::new();
    let mut rest = String::new();
    let mut depth = 0usize;
    let head_end = title.find(" - ").unwrap_or(title.len());
    for (index, c) in title.char_indices() {
        match c {
            '(' | '[' | '（' | '【' => depth += 1,
            ')' | ']' | '）' | '】' => {
                depth = depth.saturating_sub(1);
                rest.push(' ');
            }
            _ if depth > 0 || index >= head_end => rest.push(c),
            _ => base.push(c),
        }
    }
    if base.trim().is_empty() {
        return (title.to_string(), String::new());
    }
    (base, rest)
}

fn variants(qualifier: &str) -> Vec<&'static str> {
    let words = words(qualifier);
    VARIANTS
        .iter()
        .filter(|(_, marks)| words.iter().any(|word| marks.contains(&word.as_str())))
        .map(|(name, _)| *name)
        .collect()
}

fn dice<T: PartialEq + Clone>(a: &[T], b: &[T]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut pending: Vec<T> = b.to_vec();
    let mut shared = 0usize;
    for item in a {
        if let Some(at) = pending.iter().position(|other| other == item) {
            pending.swap_remove(at);
            shared += 1;
        }
    }
    2.0 * shared as f64 / (a.len() + b.len()) as f64
}

/// Parecido 0–1 de dos textos: por palabras o por parejas de letras, lo mayor.
/// Las parejas cubren las erratas y las escrituras sin espacios.
fn similarity(a: &str, b: &str) -> f64 {
    let (a_words, b_words) = (words(a), words(b));
    if a_words.is_empty() || b_words.is_empty() {
        // Títulos de solo signos («???»): iguales o nada.
        return if a.trim() == b.trim() { 1.0 } else { 0.0 };
    }
    let (a_flat, b_flat) = (a_words.concat(), b_words.concat());
    if a_flat == b_flat {
        return 1.0;
    }
    let pairs = |text: &str| -> Vec<(char, char)> {
        let chars: Vec<char> = text.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let (short, long) = if a_words.len() <= b_words.len() {
        (&a_words, &b_words)
    } else {
        (&b_words, &a_words)
    };
    let contained = if long.windows(short.len()).any(|run| run == short.as_slice()) {
        CONTAINED_TITLE_SCORE
    } else {
        0.0
    };
    dice(&a_words, &b_words)
        .max(dice(&pairs(&a_flat), &pairs(&b_flat)))
        .max(contained)
}

/// Lo que cuesta que solo un título diga qué parte es: puede ser la misma.
const MISSING_PART_PENALTY: f64 = 0.1;

/// Número de parte que dice un título («Part 2», «Pt. II»): cada parte es otra
/// canción con el mismo título base.
fn part_number(title: &str) -> Option<u32> {
    const ROMAN: &[&str] = &["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];
    title
        .split(['(', ')', '[', ']', '（', '）', ',', ':', '-', '/'])
        .find_map(|section| {
            let words = words(section);
            let at = words
                .iter()
                .position(|word| matches!(word.as_str(), "part" | "pt" | "parte"))?;
            let number = words.get(at + 1)?;
            if let Ok(number) = number.parse() {
                return Some(number);
            }
            // Un romano solo cierra el tramo: «The Part I Played» no es la parte 1.
            let roman = ROMAN.iter().position(|roman| roman == number)?;
            (at + 2 == words.len()).then_some(roman as u32 + 1)
        })
}

fn title_score(expected: &str, found: &str) -> f64 {
    let part_penalty = match (part_number(expected), part_number(found)) {
        (Some(a), Some(b)) if a != b => return 0.0,
        (Some(_), None) | (None, Some(_)) => MISSING_PART_PENALTY,
        _ => 0.0,
    };
    let (expected_base, expected_rest) = split_qualifiers(expected);
    let (found_base, found_rest) = split_qualifiers(found);
    let score =
        similarity(&expected_base, &found_base).max(similarity(expected, found)) - part_penalty;
    if variants(&expected_rest) == variants(&found_rest) {
        score
    } else {
        (score - VARIANT_PENALTY).max(0.0)
    }
}

/// Artistas sueltos de una lista («A, B feat. C»).
pub(crate) fn split_artists(artists: &str) -> Vec<String> {
    let mut text = format!(" {} ", artists);
    for separator in [
        " feat. ", " feat ", " ft. ", " ft ", " x ", " X ", " with ", " vs. ",
    ] {
        text = text.replace(separator, ",");
    }
    text.split([',', '&', '/', ';', '、', '|'])
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .map(str::to_string)
        .collect()
}

/// Basta con que un artista de cada lado sea el mismo: unas Fuentes listan solo
/// al principal y otras a todos.
fn artist_score(expected: &str, found: &str) -> f64 {
    let expected_all = split_artists(expected);
    let found_all = split_artists(found);
    expected_all
        .iter()
        .flat_map(|a| found_all.iter().map(move |b| similarity(a, b)))
        .fold(similarity(expected, found), f64::max)
}

fn duration_score(expected: f64, found: f64) -> f64 {
    let drift = (expected - found).abs();
    if drift <= DURATION_SAME_SEC {
        1.0
    } else {
        ((DURATION_FAR_SEC - drift) / (DURATION_FAR_SEC - DURATION_SAME_SEC)).max(0.0)
    }
}

/// Porcentaje 0–100, o `None` si la Fuente no dijo ni título ni artista.
pub fn match_percent(
    artist: &str,
    title: &str,
    duration_sec: f64,
    found: &MatchedTrack,
) -> Option<u8> {
    let known = |text: &Option<String>| -> Option<String> {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let mut total = 0.0;
    let mut weight = 0.0;
    let mut other_song = false;
    let mut add = |score: f64, share: f64| {
        total += score * share;
        weight += share;
    };
    if let Some(found_title) = known(&found.title).filter(|_| !title.trim().is_empty()) {
        let score = title_score(title, &found_title);
        other_song = score < MIN_TITLE_SCORE;
        add(score, TITLE_WEIGHT);
    }
    if let Some(found_artist) = known(&found.artist).filter(|_| !artist.trim().is_empty()) {
        add(artist_score(artist, &found_artist), ARTIST_WEIGHT);
    }
    if weight == 0.0 {
        return None;
    }
    if let Some(found_sec) = found
        .duration_sec
        .filter(|sec| sec.is_finite() && *sec > 0.0 && duration_sec > 0.0)
    {
        total += duration_score(duration_sec, found_sec) * DURATION_WEIGHT;
        weight += DURATION_WEIGHT;
    }
    let percent = (total / weight * 100.0).round().clamp(0.0, 100.0) as u8;
    Some(if other_song {
        percent.min(MIN_MATCH_PERCENT - 1)
    } else {
        percent
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(title: &str, artist: &str, duration_sec: f64) -> MatchedTrack {
        MatchedTrack {
            title: (!title.is_empty()).then(|| title.to_string()),
            artist: (!artist.is_empty()).then(|| artist.to_string()),
            duration_sec: (duration_sec > 0.0).then_some(duration_sec),
        }
    }

    fn percent(expected: (&str, &str, f64), other: (&str, &str, f64)) -> Option<u8> {
        match_percent(
            expected.1,
            expected.0,
            expected.2,
            &found(other.0, other.1, other.2),
        )
    }

    const ANGELS: (&str, &str, f64) = ("Angels", "Robbie Williams", 265.0);

    #[test]
    fn the_same_track_is_exact_however_it_is_written() {
        for other in [
            ("Angels", "Robbie Williams", 265.0),
            ("ANGELS (Remastered)", "robbie williams", 266.5),
            ("Angels", "Robbie Williams, Guy Chambers", 0.0),
        ] {
            assert_eq!(percent(ANGELS, other), Some(100), "{other:?}");
        }
        assert_eq!(
            percent(
                ("Don't Stop Me Now", "Beyoncé", 0.0),
                ("Dont Stop Me Now", "Beyonce", 0.0)
            ),
            Some(100)
        );
    }

    #[test]
    fn another_song_falls_below_the_minimum() {
        for other in [
            ("Feel", "Robbie Williams", 265.0),
            ("Wonderwall", "Oasis", 265.0),
        ] {
            let got = percent(ANGELS, other).unwrap();
            assert!(got < MIN_MATCH_PERCENT, "{other:?} dio {got}");
        }
    }

    #[test]
    fn a_live_or_remix_result_is_worse_than_the_studio_one() {
        let studio = percent(ANGELS, ("Angels", "Robbie Williams", 265.0)).unwrap();
        for title in ["Angels (Live)", "Angels - Remix", "Angels [Acoustic]"] {
            let other = percent(ANGELS, (title, "Robbie Williams", 265.0)).unwrap();
            assert!(other < EXACT_MATCH_PERCENT && other < studio, "{title}");
        }
        // Y al revés: quien pide la versión en vivo encuentra exacta la en vivo.
        assert_eq!(
            percent(
                ("Angels (Live)", "Robbie Williams", 300.0),
                ("Angels - Live at Knebworth", "Robbie Williams", 300.0)
            ),
            Some(100)
        );
    }

    #[test]
    fn a_translated_artist_with_the_right_title_and_length_is_still_trusted() {
        let got = percent(ANGELS, ("Angels", "罗比·威廉姆斯", 265.0)).unwrap();
        assert!(got >= TRUSTED_MATCH_PERCENT, "{got}");
        let got = percent(ANGELS, ("天使 Angels", "Robbie Williams", 265.0)).unwrap();
        assert!(got >= TRUSTED_MATCH_PERCENT, "{got}");
    }

    #[test]
    fn without_title_and_artist_the_match_is_unknown() {
        assert_eq!(percent(ANGELS, ("", "", 265.0)), None);
        assert_eq!(percent(("", "", 265.0), ANGELS), None);
        assert!(percent(ANGELS, ("Angels", "", 0.0)).is_some());
    }

    #[test]
    fn hostile_metadata_never_panics_and_stays_in_range() {
        for title in ["", "???", "(", ")(", " - ", "İ", "\0", "表🎵", "((((x"] {
            for sec in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300] {
                let got = match_percent("a", title, sec, &found(title, title, sec));
                assert!(got.is_none_or(|p| p <= 100));
            }
        }
    }

    #[test]
    fn another_part_of_the_song_is_another_song() {
        let percent = |title: &str, found: &str| {
            match_percent(
                "Pink Floyd",
                title,
                0.0,
                &MatchedTrack {
                    title: Some(found.into()),
                    artist: Some("Pink Floyd".into()),
                    duration_sec: None,
                },
            )
            .unwrap()
        };
        let part_two = "Another Brick in the Wall, Pt. 2";
        assert!(percent(part_two, "Another Brick in the Wall (Part 1)") < MIN_MATCH_PERCENT);
        assert!(percent(part_two, "Another Brick in the Wall (Part I)") < MIN_MATCH_PERCENT);
        for same in [
            "Another Brick in the Wall (Part 2)",
            "Another Brick in the Wall, Part II",
            "Another Brick in the Wall (Part Two) - Pt. 2",
        ] {
            assert!(percent(part_two, same) >= EXACT_MATCH_PERCENT, "{same}");
        }
        // Sin decir la parte puede ser ella, pero gana la que la dice.
        let unsaid = percent(part_two, "Another Brick in the Wall");
        assert!((TRUSTED_MATCH_PERCENT..100).contains(&unsaid), "{unsaid}");
        assert_eq!(percent("The Part I Played", "The Part I Played"), 100);
        assert_eq!(part_number("The Part I Played"), None);
    }
}
