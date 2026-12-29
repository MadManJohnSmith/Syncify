//! Saneado de una letra: entidades HTML, cabecera, créditos y tiempos
//! (ADR-0030, enmienda de limpieza).
//!
//! Es el único sitio donde se decide qué sobra. Lo usan el motor, con cada
//! respuesta de una Fuente, y la acción que limpia lo ya guardado: una letra
//! nueva y una antigua acaban igual.

use quick_xml::escape::resolve_html5_entity;

use crate::pauses::word_times;
use crate::song_header::strip_song_header;
use crate::vocals::{VocalLyrics, VocalWord};
use crate::{parse_lrc_line, strip_lrc_timestamps};

/// Una letra puede acabar algo después del final declarado: las duraciones van
/// redondeadas y los másteres difieren. Más allá es de otra grabación.
pub const PAST_THE_END_TOLERANCE_SEC: f64 = 8.0;

/// Retroceso que se debe a redondeos o a sílabas que se pisan, no a un desorden.
const BACKWARDS_TOLERANCE_MS: i64 = 100;

/// Con más de una de cada diez líneas desordenada, sus tiempos por palabra no
/// son de fiar.
const BROKEN_LINES_PER_TEN: usize = 1;

/// Entidad más larga que se intenta leer (`&CounterClockwiseContourIntegral;`).
const MAX_ENTITY_BYTES: usize = 40;

/// Carácter de una entidad HTML sin `&` ni `;`.
fn entity_text(name: &str) -> Option<String> {
    let Some(number) = name.strip_prefix('#') else {
        return resolve_html5_entity(name).map(str::to_string);
    };
    let code = match number.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => number.parse(),
    };
    char::from_u32(code.ok()?)
        .filter(|c| *c != '\0')
        .map(String::from)
}

fn decode_once(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest
            .bytes()
            .take(MAX_ENTITY_BYTES)
            .position(|byte| byte == b';')
            .and_then(|end| Some((entity_text(&rest[1..end])?, end + 1)));
        match decoded {
            Some((decoded, length)) => {
                // Un salto o un espacio duro dentro de un verso es un espacio.
                out.extend(decoded.chars().map(|c| {
                    if c.is_control() || c == '\u{a0}' {
                        ' '
                    } else {
                        c
                    }
                }));
                rest = &rest[length..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `&apos;` → `'`. Algunas Fuentes escapan dos veces (`&amp;apos;`). Un `&` que no
/// forma una entidad se queda.
pub fn decode_html_entities(text: &str) -> String {
    let once = decode_once(text);
    if once.contains('&') {
        decode_once(&once)
    } else {
        once
    }
}

fn goes_backwards(times: impl IntoIterator<Item = i64>) -> bool {
    let mut latest = i64::MIN;
    times.into_iter().any(|at| {
        let back = at.saturating_add(BACKWARDS_TOLERANCE_MS) < latest;
        latest = latest.max(at);
        back
    })
}

/// Cuántas líneas tienen las palabras fuera de orden, y si son tantas que la
/// letra entera deja de servir por palabra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WordTimeCheck {
    pub broken: usize,
    pub timed: usize,
}

impl WordTimeCheck {
    pub fn is_unreliable(self) -> bool {
        self.broken * 10 > self.timed * BROKEN_LINES_PER_TEN
    }
}

/// Deja sin tiempos por palabra las líneas donde van desordenados: esa línea se
/// sigue como una letra por línea. Las demás no cambian.
pub fn repair_word_times(elrc: &str) -> (String, WordTimeCheck) {
    let mut check = WordTimeCheck::default();
    let mut lines: Vec<String> = Vec::new();
    for raw in elrc.lines() {
        let (times, _) = word_times(raw);
        check.timed += usize::from(!times.is_empty());
        let stamp = raw.find(']').filter(|_| goes_backwards(times));
        match stamp {
            Some(end) => {
                check.broken += 1;
                lines.push(format!("{}{}", &raw[..=end], strip_lrc_timestamps(raw)));
            }
            None => lines.push(raw.to_string()),
        }
    }
    if check.broken == 0 {
        return (elrc.to_string(), check);
    }
    let mut out = lines.join("\n");
    if elrc.ends_with('\n') {
        out.push('\n');
    }
    (out, check)
}

/// Quita todas las marcas de palabra y deja un LRC por línea.
pub fn without_word_times(elrc: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in elrc.lines() {
        match raw.find(']').filter(|_| !word_times(raw).0.is_empty()) {
            Some(end) => out.push(format!("{}{}", &raw[..=end], strip_lrc_timestamps(raw))),
            None => out.push(raw.to_string()),
        }
    }
    let mut joined = out.join("\n");
    if elrc.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Inicio de la última línea con texto de un LRC, en ms.
pub fn last_line_start_ms(lrc: &str) -> Option<i64> {
    lrc.lines()
        .filter_map(|line| parse_lrc_line(line.trim()))
        .filter(|line| !line.words.is_empty())
        .map(|line| line.start_time_ms)
        .max()
}

/// Si la última línea cabe en el audio. Sin duración conocida no se puede juzgar.
pub fn fits_the_audio(last_start_ms: i64, duration_sec: f64) -> bool {
    duration_sec <= 0.0
        || last_start_ms as f64 / 1000.0 <= duration_sec + PAST_THE_END_TOLERANCE_SEC
}

/// Texto o LRC sin entidades, cabecera ni créditos. Lo demás queda byte a byte.
pub fn clean_lyrics_text(raw: &str, title: &str, artist: &str) -> String {
    strip_song_header(&decode_html_entities(raw), title, artist)
}

impl VocalLyrics {
    /// Lo mismo que [`clean_lyrics_text`] y [`repair_word_times`], conservando
    /// quién canta cada línea.
    pub fn clean(&mut self, title: &str, artist: &str) -> WordTimeCheck {
        let mut check = WordTimeCheck::default();
        for line in &mut self.lines {
            for words in [&mut line.words, &mut line.backing] {
                for word in words.iter_mut() {
                    word.text = decode_html_entities(&word.text);
                }
                check.timed += usize::from(self.word_timed && !words.is_empty());
                if goes_backwards(words.iter().map(|word| word.begin_ms)) {
                    check.broken += 1;
                    let begin_ms = words.iter().map(|word| word.begin_ms).min();
                    *words = vec![VocalWord {
                        begin_ms: begin_ms.unwrap_or(line.begin_ms),
                        end_ms: words.iter().filter_map(|word| word.end_ms).max(),
                        text: words.iter().map(|word| word.text.as_str()).collect(),
                    }];
                }
            }
        }
        self.strip_header(title, artist);
        if check.is_unreliable() {
            self.word_timed = false;
        }
        check
    }

    /// Inicio de la última línea, en ms.
    pub fn last_line_start_ms(&self) -> Option<i64> {
        self.lines.iter().map(|line| line.begin_ms).max()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_decoded_once_or_twice_and_a_lone_ampersand_stays() {
        for (raw, expected) in [
            ("Don&apos;t &quot;go&quot;", "Don't \"go\""),
            ("Rock &amp; roll", "Rock & roll"),
            ("it&amp;#39;s", "it's"),
            ("caf&eacute; &#x4F60;", "café 你"),
            ("one&nbsp;two&#10;three", "one two three"),
            (
                "Q&A; salt & pepper; &nothing;",
                "Q&A; salt & pepper; &nothing;",
            ),
            ("&#0;&#xFFFFFFFF;&", "&#0;&#xFFFFFFFF;&"),
        ] {
            assert_eq!(decode_html_entities(raw), expected, "{raw}");
        }
    }

    #[test]
    fn a_line_with_shuffled_words_keeps_its_text_and_its_line_time() {
        let raw = "[00:01.00]<00:01.00>one <00:01.50>two<00:02.00>\n\
                   [00:03.00]<00:03.00>paper <00:04.50>boats <00:03.10>(ooh)\n";
        let (repaired, check) = repair_word_times(raw);
        assert_eq!(
            repaired,
            "[00:01.00]<00:01.00>one <00:01.50>two<00:02.00>\n[00:03.00]paper boats (ooh)\n"
        );
        assert_eq!((check.broken, check.timed), (1, 2));
        assert!(check.is_unreliable());
    }

    #[test]
    fn overlapping_syllables_within_the_rounding_are_not_a_disorder() {
        let raw = "[00:01.00]<00:01.00>o<00:01.40>ne <00:01.35>two";
        let (repaired, check) = repair_word_times(raw);
        assert_eq!(repaired, raw);
        assert_eq!(check.broken, 0);
        assert!(!check.is_unreliable());
    }

    #[test]
    fn a_few_broken_lines_do_not_condemn_the_whole_lyric() {
        let reliable = WordTimeCheck {
            broken: 2,
            timed: 20,
        };
        assert!(!reliable.is_unreliable());
        assert!(WordTimeCheck {
            broken: 3,
            timed: 20
        }
        .is_unreliable());
    }

    #[test]
    fn word_times_can_be_dropped_without_losing_the_lines() {
        assert_eq!(
            without_word_times("[ti:X]\n[00:01.00]<00:01.00>one <00:01.50>two\n[00:03.00]three"),
            "[ti:X]\n[00:01.00]one two\n[00:03.00]three"
        );
    }

    #[test]
    fn the_last_line_must_fit_in_the_audio() {
        let last = last_line_start_ms("[00:10.00]one\n[03:20.00]two\n[09:00.00]\n").unwrap();
        assert_eq!(last, 200_000, "una marca vacía es un final, no un verso");
        assert!(fits_the_audio(last, 195.0));
        assert!(!fits_the_audio(last, 180.0));
        assert!(fits_the_audio(last, 0.0), "sin duración no se juzga");
    }

    #[test]
    fn entities_do_not_hide_the_header() {
        assert_eq!(
            clean_lyrics_text(
                "[00:00.00]Don&apos;t Sail - The Tides\n[00:09.00]It&apos;s late\n",
                "Don't Sail",
                "Tides"
            ),
            "[00:09.00]It's late\n"
        );
    }

    #[test]
    fn voices_are_cleaned_like_the_text() {
        let word = |begin_ms: i64, text: &str| VocalWord {
            begin_ms,
            end_ms: None,
            text: text.to_string(),
        };
        let line = |begin_ms: i64, words: Vec<VocalWord>| crate::VocalLine {
            begin_ms,
            words,
            agent: Some("v1".to_string()),
            ..Default::default()
        };
        let mut lines = vec![
            line(0, vec![word(0, "Paper Boats - Nobody")]),
            line(5_000, vec![word(5_000, "don&apos;t "), word(5_400, "go")]),
            line(
                9_000,
                vec![
                    word(9_000, "far "),
                    word(9_900, "away "),
                    word(9_100, "now"),
                ],
            ),
        ];
        lines.extend((10..30).map(|n| line(n * 1000, vec![word(n * 1000, "la")])));
        let mut vocals = VocalLyrics {
            lines,
            word_timed: true,
            ..Default::default()
        };
        let check = vocals.clean("Paper Boats", "Nobody");
        assert_eq!(check.broken, 1);
        assert!(vocals.word_timed);
        assert_eq!(vocals.lines[0].words[0].text, "don't ");
        assert_eq!(vocals.lines[1].words.len(), 1);
        assert_eq!(vocals.lines[1].words[0].text, "far away now");
    }

    #[test]
    fn hostile_text_never_panics() {
        for text in crate::hostile_input::strings(256, 64) {
            let _ = clean_lyrics_text(&text, &text, &text);
            let _ = repair_word_times(&text);
            let _ = without_word_times(&text);
            let _ = last_line_start_ms(&text);
        }
    }
}
