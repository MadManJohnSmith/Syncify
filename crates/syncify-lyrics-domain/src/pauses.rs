//! Fin de línea y pausas instrumentales de una letra por palabra o sílaba
//! (ADR-0027 §4.4).
//!
//! El LRC mejorado solo guarda cuándo empieza cada palabra. Sin un fin, la
//! última de una línea parece durar hasta la siguiente, solo de guitarra
//! incluido. Aquí se escribe ese fin (`<mm:ss.xx>` tras la última palabra, la
//! forma habitual del formato) cuando la Fuente lo da, y una línea `…` donde
//! empieza una pausa de [`INSTRUMENTAL_PAUSE_MS`] o más.

use crate::{ms_to_lrc_timestamp, parse_lrc_line, parse_time_str_to_ms};

/// Hueco mínimo para marcar una pausa instrumental.
pub const INSTRUMENTAL_PAUSE_MS: i64 = 5_000;
/// Texto de la línea que marca la pausa.
pub const INSTRUMENTAL_PAUSE_TEXT: &str = "…";

/// Duración supuesta de una última palabra sin fin conocido: la de sus vecinas,
/// entre estos límites. Solo coloca la pausa; nunca se escribe como fin.
const GUESSED_WORD_MS: std::ops::RangeInclusive<i64> = 400..=1_500;

/// `<mm:ss.xx>` con el mismo redondeo que las marcas de línea.
pub fn ms_to_word_timestamp(ms: i64) -> String {
    let stamp = ms_to_lrc_timestamp(ms);
    format!("<{}>", &stamp[1..stamp.len() - 1])
}

/// Inicios de palabra de una línea y si termina en una marca sin texto (su fin).
pub(crate) fn word_times(line: &str) -> (Vec<i64>, bool) {
    let mut times = Vec::new();
    let mut closed = false;
    for part in line.split('<').skip(1) {
        let Some((stamp, text)) = part.split_once('>') else {
            continue;
        };
        if let Some(ms) = parse_time_str_to_ms(stamp) {
            times.push(ms);
            closed = text.trim().is_empty();
        }
    }
    (times, closed)
}

struct Row<'a> {
    raw: &'a str,
    start_ms: Option<i64>,
    blank: bool,
}

/// Completa un LRC mejorado. `line_ends` son los pares (inicio de línea, fin) que
/// dio la Fuente, en ms.
pub fn close_lines_and_mark_pauses(elrc: &str, line_ends: &[(i64, i64)]) -> String {
    let rows: Vec<Row<'_>> = elrc
        .lines()
        .map(|raw| {
            let parsed = parse_lrc_line(raw.trim());
            Row {
                raw,
                start_ms: parsed.as_ref().map(|line| line.start_time_ms),
                blank: parsed.is_some_and(|line| {
                    line.words.is_empty() || line.words == INSTRUMENTAL_PAUSE_TEXT
                }),
            }
        })
        .collect();

    let mut out = String::with_capacity(elrc.len());
    for (index, row) in rows.iter().enumerate() {
        out.push_str(row.raw);
        let (times, closed) = word_times(row.raw);
        // Solo líneas con tiempos por palabra: en una por línea no se sabe
        // cuándo acaba el canto.
        if let (Some(start), Some(last_word), false) = (row.start_ms, times.last(), row.blank) {
            let next = rows[index + 1..]
                .iter()
                .find(|next| next.start_ms.is_some());
            let next_start = next.and_then(|next| next.start_ms);
            let known_end = if closed {
                Some(*last_word)
            } else {
                line_ends
                    .iter()
                    // Las marcas van en centésimas: un mismo inicio puede diferir.
                    .find(|(line_start, _)| line_start.abs_diff(start) <= 10)
                    .map(|(_, end)| next_start.map_or(*end, |next| (*end).min(next)))
                    .filter(|end| end > last_word)
            };
            if let Some(end) = known_end.filter(|_| !closed) {
                out.push_str(&ms_to_word_timestamp(end));
            }
            let end =
                known_end.unwrap_or_else(|| last_word.saturating_add(guessed_word_ms(&times)));
            let next_is_pause = next.is_some_and(|next| next.blank);
            if next_start.is_some_and(|next| next.saturating_sub(end) >= INSTRUMENTAL_PAUSE_MS)
                && !next_is_pause
            {
                out.push('\n');
                out.push_str(&ms_to_lrc_timestamp(end));
                out.push_str(INSTRUMENTAL_PAUSE_TEXT);
            }
        }
        out.push('\n');
    }
    if !elrc.ends_with('\n') {
        out.pop();
    }
    out
}

/// Ritmo medio de la línea como duración supuesta de su última palabra.
fn guessed_word_ms(times: &[i64]) -> i64 {
    let span = times
        .last()
        .unwrap_or(&0)
        .saturating_sub(*times.first().unwrap_or(&0));
    let pace = span / (times.len() as i64 - 1).max(1);
    pace.clamp(*GUESSED_WORD_MS.start(), *GUESSED_WORD_MS.end())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "[00:10.00]<00:10.00>hold <00:10.50>on";

    #[test]
    fn a_long_gap_after_the_last_word_becomes_a_pause() {
        let elrc = format!("{LINE}\n[00:30.00]<00:30.00>again\n");
        assert_eq!(
            close_lines_and_mark_pauses(&elrc, &[(10_000, 12_000), (30_000, 31_000)]),
            format!("{LINE}<00:12.00>\n[00:12.00]…\n[00:30.00]<00:30.00>again<00:31.00>\n")
        );
    }

    #[test]
    fn a_short_gap_only_gets_the_end_of_the_line() {
        let elrc = format!("{LINE}\n[00:16.99]<00:16.99>again");
        assert_eq!(
            close_lines_and_mark_pauses(&elrc, &[(10_000, 12_000)]),
            format!("{LINE}<00:12.00>\n[00:16.99]<00:16.99>again")
        );
        let exact = format!("{LINE}\n[00:17.00]<00:17.00>again");
        assert!(close_lines_and_mark_pauses(&exact, &[(10_000, 12_000)]).contains("[00:12.00]…"));
    }

    #[test]
    fn without_a_known_end_the_pause_is_placed_but_no_end_is_invented() {
        let elrc = format!("{LINE}\n[00:30.00]<00:30.00>again");
        assert_eq!(
            close_lines_and_mark_pauses(&elrc, &[]),
            format!("{LINE}\n[00:11.00]…\n[00:30.00]<00:30.00>again")
        );
    }

    #[test]
    fn an_end_past_the_next_line_or_before_the_word_is_not_trusted() {
        let elrc = format!("{LINE}\n[00:11.00]<00:11.00>again");
        assert_eq!(
            close_lines_and_mark_pauses(&elrc, &[(10_000, 60_000)]),
            format!("{LINE}<00:11.00>\n[00:11.00]<00:11.00>again")
        );
        assert_eq!(
            close_lines_and_mark_pauses(&elrc, &[(10_000, 10_200)]),
            elrc
        );
    }

    #[test]
    fn is_idempotent_and_leaves_blank_markers_and_line_lyrics_alone() {
        let elrc = format!("{LINE}\n[00:30.00]<00:30.00>again\n");
        let once = close_lines_and_mark_pauses(&elrc, &[(10_000, 12_000)]);
        assert_eq!(
            close_lines_and_mark_pauses(&once, &[(10_000, 12_000)]),
            once
        );

        let marked = format!("{LINE}<00:12.00>\n[00:12.00]\n[00:30.00]<00:30.00>again");
        assert_eq!(close_lines_and_mark_pauses(&marked, &[]), marked);

        let line_synced = "[00:10.00]hold on\n[00:30.00]again";
        assert_eq!(close_lines_and_mark_pauses(line_synced, &[]), line_synced);
    }

    #[test]
    fn hostile_text_never_panics() {
        for text in crate::hostile_input::strings(256, 64) {
            let _ = close_lines_and_mark_pauses(&text, &[(0, 1), (i64::MAX, i64::MIN)]);
        }
    }
}
