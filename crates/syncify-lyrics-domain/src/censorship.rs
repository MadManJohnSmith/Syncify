//! Letras censuradas: detectarlas y devolver la palabra desde otra Fuente
//! (#852, ADR-0027 §4.3).
//!
//! Una palabra tapada («f**k», «sh*t», «f--k», `[__]`, `****`) solo se restaura
//! si otra letra sin censura trae, en ese mismo sitio, una palabra que encaja con
//! las letras visibles. El sitio lo fijan las palabras de alrededor: primero la
//! línea entera y, si no cuadra, las tres de cada lado. Si dos sitios dan palabras
//! distintas, o ninguna Fuente la trae, la palabra se queda como está. Aquí no
//! hay diccionario con el que adivinar.
//!
//! Los tiempos no se tocan: en un LRC mejorado solo cambian los caracteres de la
//! censura, aunque la palabra esté partida en sílabas.

use std::ops::Range;

use crate::text::{fold, words};

/// Palabras de contexto a cada lado cuando la línea entera no cuadra.
const CONTEXT_WORDS: usize = 3;
/// Mínimo de palabras visibles que deben coincidir alrededor de la tapada.
const MIN_CONTEXT_MATCHES: usize = 3;

/// Cómo de explícito es un texto, de peor a mejor para elegir entre iguales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wording {
    /// Tiene palabras tapadas.
    Censored,
    /// Ni censura ni palabras explícitas: puede ser la limpia o no llevarlas.
    Neutral,
    /// Trae las palabras explícitas a la vista.
    Explicit,
}

/// Raíces que solo aparecen en una letra explícita. Sirven para preferir la
/// explícita entre dos letras iguales de buenas, nunca para restaurar.
const EXPLICIT_STEMS: &[&str] = &[
    "fuck",
    "motherfuck",
    "shit",
    "bullshit",
    "bitch",
    "nigga",
    "pussy",
    "asshole",
    "cunt",
    "mierda",
    "puta",
    "puto",
    "pendej",
    "chinga",
    "culero",
    "cabron",
    "verga",
    "culiao",
    "merde",
    "putain",
    "cazzo",
    "caralho",
    "scheisse",
];

/// Marcas que tapan una palabra entera.
const WHOLE_WORD_MARKS: &[&str] = &["bleep", "censored", "expletive"];

fn is_mask_char(c: char) -> bool {
    matches!(c, '*' | '＊' | '_' | '-' | '–' | '—')
}

/// Trozo de una palabra: una letra visible o un tramo tapado.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Letter(char),
    /// Tramo de caracteres de censura; guarda sus posiciones en la palabra.
    Mask(Vec<usize>),
}

/// Una palabra del texto visible con la posición en bytes de cada carácter.
#[derive(Debug, Clone)]
struct Token {
    chars: Vec<(usize, char)>,
}

#[derive(Debug, Clone)]
struct MaskedWord {
    /// Letras y tapados, sin los signos que rodean la palabra.
    pieces: Vec<Piece>,
}

impl Token {
    fn text(&self) -> String {
        self.chars.iter().map(|(_, c)| *c).collect()
    }

    /// La palabra tapada, si lo está.
    fn masked(&self) -> Option<MaskedWord> {
        let text: Vec<char> = self.chars.iter().map(|(_, c)| *c).collect();
        // `[__]`, `[bleep]`: la marca entera es el tapado.
        if let (Some(open), Some(close)) = (
            text.iter().position(|c| matches!(c, '[' | '(')),
            text.iter().rposition(|c| matches!(c, ']' | ')')),
        ) {
            if open < close {
                let inner: String = text[open + 1..close].iter().collect();
                let blank = !inner.is_empty() && inner.chars().all(|c| matches!(c, '_' | '*'));
                if blank || WHOLE_WORD_MARKS.contains(&fold(&inner).as_str()) {
                    return Some(MaskedWord {
                        pieces: vec![Piece::Mask((open..=close).collect())],
                    });
                }
            }
        }

        let core = |c: &char| c.is_alphanumeric() || is_mask_char(*c);
        let start = text.iter().position(core)?;
        let end = text.iter().rposition(core)?;
        let mut pieces: Vec<Piece> = Vec::new();
        for (at, c) in text.iter().enumerate().take(end + 1).skip(start) {
            if is_mask_char(*c) {
                if let Some(Piece::Mask(run)) = pieces.last_mut() {
                    run.push(at);
                } else {
                    pieces.push(Piece::Mask(vec![at]));
                }
            } else {
                pieces.push(Piece::Letter(*c));
            }
        }
        is_censored(&text, &pieces).then_some(MaskedWord { pieces })
    }
}

/// Distingue la censura de lo que usa los mismos signos: guiones de verdad
/// («uh-huh», «wait--what», «I--I»), notas («word*») y acotaciones («*laughs*»).
fn is_censored(text: &[char], pieces: &[Piece]) -> bool {
    let letters = |piece: &Piece| matches!(piece, Piece::Letter(c) if c.is_alphanumeric());
    let has_letters = pieces.iter().any(letters);
    let first = pieces.iter().position(letters);
    let last = pieces.iter().rposition(letters);
    pieces.iter().enumerate().any(|(index, piece)| {
        let Piece::Mask(run) = piece else {
            return false;
        };
        let inside = first.is_some_and(|f| f < index) && last.is_some_and(|l| l > index);
        let stars = run.iter().all(|at| matches!(text[*at], '*' | '＊'));
        let underscores = run.iter().all(|at| text[*at] == '_');
        if stars {
            return inside || run.len() >= 2;
        }
        if underscores {
            return run.len() >= 2;
        }
        // Guiones: solo «f--k», una letra, dos o más guiones y un final corto que
        // no repita la primera letra (un tartamudeo).
        let tail = pieces.len() - index - 1;
        inside
            && has_letters
            && index == 1
            && run.len() >= 2
            && (1..=3).contains(&tail)
            && match (&pieces[0], &pieces[index + 1]) {
                (Piece::Letter(a), Piece::Letter(b)) => !a.to_lowercase().eq(b.to_lowercase()),
                _ => false,
            }
    })
}

/// Texto visible de una línea: sin marcas `[mm:ss]` ni `<mm:ss>`, partido en
/// palabras, con la posición de cada carácter en la línea original.
fn tokens(line: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut current: Vec<(usize, char)> = Vec::new();
    let mut skip_until = 0usize;
    for (at, c) in line.char_indices() {
        if at < skip_until {
            continue;
        }
        if let Some(length) = timestamp_len(&line[at..]) {
            skip_until = at + length;
            continue;
        }
        if c.is_whitespace() {
            if !current.is_empty() {
                found.push(Token {
                    chars: std::mem::take(&mut current),
                });
            }
        } else {
            current.push((at, c));
        }
    }
    if !current.is_empty() {
        found.push(Token { chars: current });
    }
    found
}

/// Largo de una marca de tiempo al principio de `text`, si la hay.
fn timestamp_len(text: &str) -> Option<usize> {
    let close = match text.as_bytes().first()? {
        b'[' => ']',
        b'<' => '>',
        _ => return None,
    };
    let end = text.find(close)?;
    let inner = &text[1..end];
    let stamp = inner.contains(':')
        && inner
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.'));
    stamp.then_some(end + 1)
}

/// Una palabra de la letra de referencia.
#[derive(Debug, Clone)]
struct ReferenceWord {
    /// Normalizada, para comparar.
    key: String,
    /// En minúsculas y con sus tildes, para escribirla.
    shown: Vec<char>,
}

impl ReferenceWord {
    fn new(text: &str) -> Option<Self> {
        let key = words(text).concat();
        if key.is_empty() {
            return None;
        }
        let shown: Vec<char> = text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        // Si la normalización cambió el número de letras, la normalizada es la
        // única que cuadra posición a posición.
        let shown = if shown.len() == key.chars().count() {
            shown
        } else {
            key.chars().collect()
        };
        Some(Self { key, shown })
    }
}

/// Palabras de una letra en orden, para buscar en ellas. `None` es un hueco:
/// esa Fuente tampoco dice la palabra.
fn reference_words(text: &str) -> Vec<Option<ReferenceWord>> {
    text.lines()
        .flat_map(tokens)
        .filter_map(|token| {
            if token.masked().is_some() {
                return Some(None);
            }
            ReferenceWord::new(&token.text()).map(Some)
        })
        .collect()
}

/// Qué letras de `word` van en cada tramo tapado, si encaja con lo visible.
fn hidden_letters(masked: &MaskedWord, word: &str) -> Option<Vec<Range<usize>>> {
    let word: Vec<char> = word.chars().collect();
    let runs = masked
        .pieces
        .iter()
        .filter(|piece| matches!(piece, Piece::Mask(_)))
        .count();
    let same_length = {
        let total: usize = masked
            .pieces
            .iter()
            .map(|piece| match piece {
                Piece::Mask(run) => run.len(),
                Piece::Letter(c) => usize::from(c.is_alphanumeric()),
            })
            .sum();
        total == word.len()
    };
    // Con varios tramos solo hay una solución si cada signo es una letra.
    if runs > 1 && !same_length {
        return None;
    }
    let visible_after = |index: usize| {
        masked.pieces[index + 1..]
            .iter()
            .filter(|piece| matches!(piece, Piece::Letter(c) if c.is_alphanumeric()))
            .count()
    };

    let mut at = 0usize;
    let mut hidden = Vec::with_capacity(runs);
    for (index, piece) in masked.pieces.iter().enumerate() {
        match piece {
            Piece::Letter(c) if !c.is_alphanumeric() => {}
            Piece::Letter(c) => {
                let folded = fold(&c.to_string());
                for expected in folded.chars() {
                    if word.get(at) != Some(&expected) {
                        return None;
                    }
                    at += 1;
                }
            }
            Piece::Mask(run) => {
                let end = if same_length {
                    at + run.len()
                } else {
                    word.len().checked_sub(visible_after(index))?
                };
                if end <= at {
                    return None;
                }
                if end > word.len() {
                    return None;
                }
                hidden.push(at..end);
                at = end;
            }
        }
    }
    (at == word.len()).then_some(hidden)
}

/// Palabra de una línea para comparar con la referencia.
enum Slot {
    Word(String),
    Masked(MaskedWord),
}

impl Slot {
    fn fits(&self, reference: &Option<ReferenceWord>) -> bool {
        match (self, reference) {
            (Slot::Word(word), Some(other)) => *word == other.key,
            (Slot::Masked(masked), Some(other)) => hidden_letters(masked, &other.key).is_some(),
            (Slot::Masked(_), None) => true,
            (Slot::Word(_), None) => false,
        }
    }
}

/// La palabra que la referencia pone en `target`, si todas las apariciones de
/// esa ventana de palabras dicen la misma.
fn word_in_window<'a>(
    window: &[&Slot],
    target: usize,
    reference: &'a [Option<ReferenceWord>],
    min_visible: usize,
) -> Option<&'a ReferenceWord> {
    let visible = window
        .iter()
        .filter(|slot| matches!(slot, Slot::Word(_)))
        .count();
    if visible < min_visible || window.len() > reference.len() {
        return None;
    }
    let mut answer: Option<&ReferenceWord> = None;
    for candidate in reference.windows(window.len()) {
        if !window
            .iter()
            .zip(candidate)
            .all(|(slot, word)| slot.fits(word))
        {
            continue;
        }
        let Some(word) = &candidate[target] else {
            continue;
        };
        match answer {
            Some(previous) if previous.key != word.key => return None,
            _ => answer = Some(word),
        }
    }
    answer
}

/// Escribe las letras que faltan en la línea, con la caja de la palabra.
fn write_hidden(line: &mut String, token: &Token, masked: &MaskedWord, hidden: &[String]) {
    let visible: Vec<char> = masked
        .pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Letter(c) if c.is_alphabetic() => Some(*c),
            _ => None,
        })
        .collect();
    let shouting = visible.len() >= 2 && visible.iter().all(|c| c.is_uppercase());
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut hidden = hidden.iter();
    for piece in &masked.pieces {
        let Piece::Mask(run) = piece else { continue };
        let Some(letters) = hidden.next() else { break };
        let letters = if shouting {
            letters.to_uppercase()
        } else {
            letters.clone()
        };
        for (nth, position) in run.iter().enumerate() {
            let (at, c) = token.chars[*position];
            // Un signo por letra mientras alcance; el último se lleva el resto.
            // Así cada letra cae en la sílaba donde estaba su signo.
            let mut rest = letters.chars().skip(nth);
            let text: String = if nth + 1 == run.len() {
                rest.collect()
            } else {
                rest.next().map(String::from).unwrap_or_default()
            };
            edits.push((at, c.len_utf8(), text));
        }
    }
    edits.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    for (at, length, text) in edits {
        line.replace_range(at..at + length, &text);
    }
}

/// Cuántas palabras tapadas quedan en un texto o LRC.
pub fn censored_word_count(text: &str) -> usize {
    text.lines()
        .flat_map(tokens)
        .filter(|token| token.masked().is_some())
        .count()
}

/// Clasifica una letra por su vocabulario.
pub fn wording(text: &str) -> Wording {
    if censored_word_count(text) > 0 {
        return Wording::Censored;
    }
    let explicit = text.lines().flat_map(tokens).any(|token| {
        let word = words(&token.text()).concat();
        EXPLICIT_STEMS.iter().any(|stem| word.starts_with(stem))
    });
    if explicit {
        Wording::Explicit
    } else {
        Wording::Neutral
    }
}

/// Devuelve `text` con cada palabra tapada que alguna de las `references` (otras
/// letras de la misma canción, en orden de preferencia) diga en ese sitio.
/// Los saltos de línea, tiempos y signos quedan igual.
pub fn restore_censored_words(text: &str, references: &[&str]) -> String {
    if censored_word_count(text) == 0 {
        return text.to_string();
    }
    let references: Vec<Vec<Option<ReferenceWord>>> = references
        .iter()
        .map(|other| reference_words(other))
        .collect();

    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    // Palabras de toda la letra en fila, con la línea de la que salen: el
    // contexto puede cruzar de línea porque cada Fuente las corta distinto.
    let mut slots: Vec<(usize, Token, Slot)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        for token in tokens(line) {
            let slot = match token.masked() {
                Some(masked) => Slot::Masked(masked),
                None => {
                    let word = words(&token.text()).concat();
                    if word.is_empty() {
                        continue;
                    }
                    Slot::Word(word)
                }
            };
            slots.push((index, token, slot));
        }
    }

    let all: Vec<&Slot> = slots.iter().map(|(_, _, slot)| slot).collect();
    let mut answers: Vec<(usize, Vec<String>)> = Vec::new();
    for (at, (line, _, slot)) in slots.iter().enumerate() {
        let Slot::Masked(masked) = slot else { continue };
        let line_start = slots.partition_point(|(other, _, _)| other < line);
        let line_end = slots.partition_point(|(other, _, _)| other <= line);
        let near_start = at.saturating_sub(CONTEXT_WORDS);
        let near_end = (at + CONTEXT_WORDS + 1).min(slots.len());
        let word = references.iter().find_map(|reference| {
            word_in_window(
                &all[line_start..line_end],
                at - line_start,
                reference,
                MIN_CONTEXT_MATCHES,
            )
            .or_else(|| {
                word_in_window(
                    &all[near_start..near_end],
                    at - near_start,
                    reference,
                    MIN_CONTEXT_MATCHES,
                )
            })
        });
        let Some(word) = word else { continue };
        if let Some(ranges) = hidden_letters(masked, &word.key) {
            let hidden = ranges
                .into_iter()
                .map(|range| word.shown[range].iter().collect())
                .collect();
            answers.push((at, hidden));
        }
    }

    // De atrás adelante: cada cambio mueve los bytes que le siguen en su línea.
    for (at, hidden) in answers.iter().rev() {
        let (line, token, slot) = &slots[*at];
        if let Slot::Masked(masked) = slot {
            write_hidden(&mut lines[*line], token, masked, hidden);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_every_usual_way_of_censoring() {
        for word in [
            "f**k",
            "sh*t",
            "b****",
            "****",
            "f***in'",
            "[__]",
            "[***]",
            "____",
            "f__k",
            "f--k",
            "s--t,",
            "(f**k)",
            "m*th*rf*ck*r",
            "[bleep]",
            "\"F**K!\"",
        ] {
            assert_eq!(censored_word_count(word), 1, "{word}");
        }
    }

    #[test]
    fn ordinary_signs_are_not_censorship() {
        for text in [
            "uh-huh",
            "wait--what",
            "I--I",
            "*laughs*",
            "word*",
            "rock - roll",
            "A$AP",
            "(yeah)",
            "[Chorus]",
            "[00:12.34]<00:12.34>hey <00:12.90>you",
            "—",
            "twenty-one",
            "…",
        ] {
            assert_eq!(censored_word_count(text), 0, "{text}");
        }
    }

    #[test]
    fn restores_from_the_same_line_of_another_source() {
        let censored = "I don't give a f**k about you\nSh*t, I said it";
        let other = "I don't give a fuck about you\nShit, I said it";
        assert_eq!(restore_censored_words(censored, &[other]), other);
    }

    #[test]
    fn keeps_word_and_syllable_timings() {
        let censored = "[00:01.00]<00:01.00>you <00:01.20>mother<00:01.40>f***<00:01.60>er <00:02.00>get <00:02.20>out";
        let plain = "You motherfucker get out";
        assert_eq!(
            restore_censored_words(censored, &[plain]),
            "[00:01.00]<00:01.00>you <00:01.20>mother<00:01.40>fuck<00:01.60>er <00:02.00>get <00:02.20>out"
        );
    }

    #[test]
    fn the_context_can_cross_lines_when_the_source_breaks_them_elsewhere() {
        let censored = "Now everybody\nknows this sh*t\nis real";
        let other = "Now everybody knows this shit is real";
        assert_eq!(
            restore_censored_words(censored, &[other]),
            "Now everybody\nknows this shit\nis real"
        );
    }

    #[test]
    fn a_whole_masked_word_needs_the_words_around_it() {
        assert_eq!(
            restore_censored_words("what the [__] is this", &["what the hell is this"]),
            "what the hell is this"
        );
        assert_eq!(
            restore_censored_words("oh ****", &["oh damn", "oh shit"]),
            "oh ****",
            "dos palabras no bastan para saber cuál es"
        );
    }

    #[test]
    fn never_guesses() {
        let line = "I don't give a f**k about you";
        for other in [
            // No encaja con las letras visibles.
            "I don't give a damn about you",
            // Otra frase.
            "You never say fuck around here baby",
            // También censurada.
            "I don't give a f*** about you",
            "",
        ] {
            assert_eq!(restore_censored_words(line, &[other]), line, "{other}");
        }
        // Dos sitios iguales con palabras distintas: no hay forma de elegir.
        assert_eq!(
            restore_censored_words(
                "this is some b*** right here",
                &["this is some bull right here\nthis is some bish right here"]
            ),
            "this is some b*** right here"
        );
    }

    #[test]
    fn uses_the_next_source_when_the_first_is_censored_too() {
        assert_eq!(
            restore_censored_words(
                "all of this sh*t is mine",
                &["all of this s**t is mine", "All of this shit is mine"]
            ),
            "all of this shit is mine"
        );
    }

    #[test]
    fn keeps_the_case_of_the_word() {
        for (censored, other, expected) in [
            (
                "F**k the whole world",
                "fuck the whole world",
                "Fuck the whole world",
            ),
            (
                "WHAT THE F**K IS THIS",
                "what the fuck is this",
                "WHAT THE FUCK IS THIS",
            ),
            (
                "eres un cabr*n de verdad",
                "Eres un cabrón de verdad",
                "eres un cabrón de verdad",
            ),
            (
                "you m*th*rf*ck*r get out",
                "you motherfucker get out",
                "you motherfucker get out",
            ),
        ] {
            assert_eq!(restore_censored_words(censored, &[other]), expected);
        }
    }

    #[test]
    fn wording_orders_censored_neutral_explicit() {
        assert_eq!(wording("what the f**k"), Wording::Censored);
        assert_eq!(wording("what the heck"), Wording::Neutral);
        assert_eq!(wording("what the fuckin' hell"), Wording::Explicit);
        assert_eq!(wording("qué putada, cabrón"), Wording::Explicit);
        assert!(Wording::Censored < Wording::Neutral && Wording::Neutral < Wording::Explicit);
    }

    #[test]
    fn hostile_text_never_panics_and_clean_text_is_untouched() {
        for text in crate::hostile_input::strings(256, 64) {
            let once = restore_censored_words(&text, &[text.as_str(), "a b c d"]);
            if censored_word_count(&text) == 0 {
                assert_eq!(once, text);
            }
            let _ = wording(&text);
        }
    }
}
