//! Cabeceras de una letra, también de la sincronizada (ADR-0027 §4.2).
//!
//! [`crate::header`] limpia la copia plana con reglas que no conocen la pista.
//! Aquí sí se conoce: con el título y el artista se reconocen las líneas
//! «Robbie Williams - Angels» o «作词 : Guy Chambers» que varias Fuentes ponen
//! antes de cantar, con su marca de tiempo como si fueran un verso.
//!
//! Solo se mira el principio, hasta el primer verso. Un título suelto también
//! puede ser el primer verso, así que solo cuenta como cabecera si le sigue otra
//! línea de cabecera.

use crate::header::{clean_lyrics_header, HeaderCleanOptions};
use crate::matching::split_artists;
use crate::strip_lrc_timestamps;
use crate::text::{fold, words};

/// Líneas con texto que se miran como mucho antes de dar por empezada la letra.
const MAX_HEADER_LINES: usize = 20;

/// Etiquetas de crédito además de las de [`crate::header::DEFAULT_CREDIT_LABELS`].
/// Solo cuentan seguidas de dos puntos y al principio de la letra.
const CREDIT_LABELS: &[&str] = &[
    "written by",
    "lyrics by",
    "composed by",
    "produced by",
    "arranged by",
    "music by",
    "vocals by",
    "performed by",
    "lyrics",
    "composer",
    "songwriter",
    "songwriters",
    "title",
    "artist",
    "album",
    "letra",
    "musica",
    "compositores",
    "productor",
    "作詞",
    "編曲",
    "词曲",
    "制作",
    "制作公司",
    "混音师",
    "混音工程师",
    "录音师",
    "录音室",
    "录音工程师",
    "母带工程师",
    "母带处理",
    "吉他",
    "贝斯",
    "鼓",
    "键盘",
    "弦乐",
    "和音",
    "企划",
    "统筹",
    "出品人",
    "出品公司",
    "发行公司",
    "原唱",
    "演唱",
    "歌手",
    "歌名",
    "专辑",
    "op",
    "sp",
];

/// Avisos con los que una Fuente dice que no hay letra. No son un verso.
const NO_LYRICS_NOTICES: &[&str] = &[
    "纯音乐，请欣赏",
    "纯音乐,请欣赏",
    "此歌曲为没有填词的纯音乐，请您欣赏",
    "暂无歌词",
    "该歌曲暂无歌词",
    "instrumental",
    "[instrumental]",
    "(instrumental)",
];

/// Palabras que unen título y artista en una línea de cabecera.
const JOINING_WORDS: &[&str] = &["by", "de", "feat", "ft", "featuring", "with", "and", "y"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderLine {
    /// Cabecera sin duda: crédito o título con artista.
    Sure,
    /// Solo título o solo artista: depende de lo que tenga al lado.
    NameOnly,
    No,
}

/// Quita de `words` la primera aparición seguida de `run`.
fn remove_run(words: &mut Vec<String>, run: &[String]) -> bool {
    if run.is_empty() || run.len() > words.len() {
        return false;
    }
    match words.windows(run.len()).position(|window| window == run) {
        Some(at) => {
            words.drain(at..at + run.len());
            true
        }
        None => false,
    }
}

/// Nombres de la pista ya normalizados.
struct TrackNames {
    /// Título tal cual y sin calificativos, del más largo al más corto.
    titles: Vec<Vec<String>>,
    artists: Vec<Vec<String>>,
}

impl TrackNames {
    fn new(title: &str, artist: &str) -> Self {
        let base = title
            .split(['(', '['])
            .next()
            .and_then(|head| head.split(" - ").next())
            .unwrap_or_default();
        let mut titles = vec![words(title), words(base)];
        titles.retain(|name| !name.is_empty());
        titles.dedup();
        let mut artists: Vec<Vec<String>> =
            split_artists(artist).iter().map(|a| words(a)).collect();
        artists.push(words(artist));
        artists.retain(|name| !name.is_empty());
        artists.sort_by_key(|name| std::cmp::Reverse(name.len()));
        Self { titles, artists }
    }

    fn is_title(&self, text: &str) -> bool {
        self.titles.contains(&words(text))
    }

    fn classify(&self, text: &str) -> HeaderLine {
        let original = words(text);
        if original.is_empty() {
            return HeaderLine::No;
        }
        let mut rest = original.clone();
        let has_title = self.titles.iter().any(|title| remove_run(&mut rest, title));
        let mut has_artist = false;
        for artist in &self.artists {
            has_artist |= remove_run(&mut rest, artist);
        }
        rest.retain(|word| !JOINING_WORDS.contains(&word.as_str()));
        if !rest.is_empty() {
            return HeaderLine::No;
        }
        match (has_title, has_artist) {
            (true, true) => HeaderLine::Sure,
            (true, false) | (false, true) => HeaderLine::NameOnly,
            (false, false) => HeaderLine::No,
        }
    }
}

fn credit_options() -> HeaderCleanOptions {
    let mut options = HeaderCleanOptions::conservative();
    options
        .credit_labels
        .extend(CREDIT_LABELS.iter().map(|label| label.to_string()));
    options
}

/// `作词 : X`, `Written by：X`, `Provided to YouTube by …`. El espacio antes de
/// los dos puntos es habitual en NetEase.
fn is_credit(text: &str, options: &HeaderCleanOptions) -> bool {
    let compact = fold(text).replace(" :", ":").replace(" ：", "：");
    !clean_lyrics_header(&compact, options).is_unchanged()
}

/// Si una línea es un aviso de «sin letra» y no un verso.
pub fn is_no_lyrics_notice(text: &str) -> bool {
    let folded = fold(text.trim());
    NO_LYRICS_NOTICES.contains(&folded.as_str())
}

/// Qué líneas son cabecera. `texts` son las líneas ya sin marcas de tiempo.
pub fn song_header_lines(texts: &[&str], title: &str, artist: &str) -> Vec<bool> {
    let names = TrackNames::new(title, artist);
    let options = credit_options();
    let classify = |text: &str| {
        if is_credit(text, &options) {
            HeaderLine::Sure
        } else {
            names.classify(text)
        }
    };

    let mut header = vec![false; texts.len()];
    let filled: Vec<usize> = (0..texts.len())
        .filter(|index| !texts[*index].trim().is_empty())
        .take(MAX_HEADER_LINES + 1)
        .collect();
    for (nth, index) in filled.iter().enumerate().take(MAX_HEADER_LINES) {
        let next = filled
            .get(nth + 1)
            .map_or(HeaderLine::No, |next| classify(texts[*next]));
        let is_header = match classify(texts[*index]) {
            HeaderLine::Sure => true,
            // Un nombre suelto es cabecera si le sigue otra línea de cabecera, o si
            // es el artista justo debajo de una. El título en ese sitio puede
            // ser ya el primer verso.
            HeaderLine::NameOnly => {
                let repeated = filled
                    .get(nth + 1)
                    .is_some_and(|next| words(texts[*next]) == words(texts[*index]));
                (next != HeaderLine::No && !repeated) || (nth > 0 && !names.is_title(texts[*index]))
            }
            HeaderLine::No => false,
        };
        if !is_header {
            break;
        }
        header[*index] = true;
    }
    header
}

/// Quita la cabecera de una letra o LRC entero. El resto queda byte a byte,
/// incluida `[offset:…]`, que mueve los tiempos.
pub fn strip_song_header(raw: &str, title: &str, artist: &str) -> String {
    let options = credit_options();
    let lines: Vec<&str> = raw.lines().collect();
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    // Línea, su texto y si es una etiqueta que se conserva sin ser letra.
    let mut body: Vec<(&str, String, bool)> = Vec::with_capacity(lines.len());
    for line in &lines {
        let trimmed = line.trim();
        let tag =
            trimmed.starts_with('[') && !clean_lyrics_header(trimmed, &options).is_unchanged();
        if tag && strip_lrc_timestamps(trimmed) == trimmed {
            continue; // `[ar:…]`, `[ti:…]`
        }
        if fold(trimmed).starts_with("[offset:") {
            body.push((line, String::new(), true));
            continue;
        }
        body.push((line, strip_lrc_timestamps(line), false));
    }
    let texts: Vec<&str> = body.iter().map(|(_, text, _)| text.as_str()).collect();
    let mut header = song_header_lines(&texts, title, artist);
    // La línea vacía que separaba la cabecera se va con ella.
    if let Some(last) = header.iter().rposition(|is_header| *is_header) {
        for (index, text) in texts.iter().enumerate().take(last) {
            header[index] |= text.trim().is_empty();
        }
        if texts
            .get(last + 1)
            .is_some_and(|text| text.trim().is_empty())
        {
            header[last + 1] = true;
        }
    }
    for ((line, text, is_tag), is_header) in body.iter().zip(&header) {
        if *is_tag || (!is_header && !is_no_lyrics_notice(text)) {
            kept.push(line);
        }
    }
    if kept.len() == lines.len() {
        return raw.to_string();
    }
    let mut out = kept.join("\n");
    if !out.is_empty() && raw.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(raw: &str) -> String {
        strip_song_header(raw, "Angels", "Robbie Williams")
    }

    const VERSES: &str = "[00:20.00]I sit and wait\n[00:23.00]Does an angel contemplate my fate\n";

    #[test]
    fn removes_the_header_of_a_synced_lyric_whatever_its_shape() {
        for header in [
            "[00:00.00]Robbie Williams - Angels\n",
            "[00:00.00]Angels - Robbie Williams\n[00:03.00]Written by：Guy Chambers/Robbie Williams\n",
            "[00:00.00] 作词 : Guy Chambers\n[00:01.00] 作曲 : Robbie Williams\n",
            "[ti:Angels]\n[ar:Robbie Williams]\n[00:00.00]Angels\n[00:01.00]Robbie Williams\n",
            "[00:00.00]Provided to YouTube by Universal Music Group\n",
            "[00:00.00]Angels (by Robbie Williams)\n[00:01.00]\n",
            "[00:00.00]<00:00.00>Robbie <00:00.50>Williams <00:01.00>- <00:01.20>Angels\n",
        ] {
            assert_eq!(strip(&format!("{header}{VERSES}")), VERSES, "{header}");
        }
    }

    #[test]
    fn a_first_verse_equal_to_the_title_stays() {
        for body in [
            "[00:10.00]Angels\n[00:12.00]All around us\n",
            "[00:10.00]Angels\n[00:12.00]Angels\n[00:14.00]All around us\n",
            "[00:10.00]Robbie Williams on the radio\n",
        ] {
            assert_eq!(strip(body), body);
        }
        assert_eq!(
            strip("[00:00.00]作词 : Guy Chambers\n[00:10.00]Angels\n[00:12.00]All around us\n"),
            "[00:10.00]Angels\n[00:12.00]All around us\n"
        );
    }

    #[test]
    fn nothing_after_the_first_verse_is_touched() {
        let body = format!("{VERSES}[00:30.00]Robbie Williams - Angels\n[00:31.00]Lyrics: me\n");
        assert_eq!(strip(&body), body);
    }

    #[test]
    fn keeps_the_offset_and_untouched_text_byte_for_byte() {
        let raw = format!("[offset:+500]\r\n{VERSES}");
        assert_eq!(strip(&raw), raw);
        assert_eq!(
            strip("[offset:+500]\n[ti:Angels]\n[00:20.00]I sit"),
            "[offset:+500]\n[00:20.00]I sit"
        );
    }

    #[test]
    fn a_no_lyrics_notice_leaves_nothing() {
        assert_eq!(strip("[00:00.00] 作曲 : X\n[00:05.00]纯音乐，请欣赏\n"), "");
        assert_eq!(strip("[00:00.00]Instrumental\n"), "");
    }

    #[test]
    fn plain_text_headers_go_too() {
        assert_eq!(
            strip("Angels\nRobbie Williams\n\nI sit and wait"),
            "I sit and wait"
        );
    }

    #[test]
    fn hostile_text_never_panics() {
        for text in crate::hostile_input::strings(256, 64) {
            let _ = strip_song_header(&text, &text, &text);
            let _ = strip_song_header(&text, "a", "表");
        }
    }

    #[test]
    fn an_offset_tag_stays_and_does_not_hide_the_header() {
        let raw = "[offset:+500]\n[00:00.00]Robbie Williams - Angels\n[00:20.00]I sit and wait\n";
        assert_eq!(
            strip_song_header(raw, "Angels", "Robbie Williams"),
            "[offset:+500]\n[00:20.00]I sit and wait\n"
        );
        let after = "[00:00.00]Robbie Williams - Angels\n[offset:+500]\n[00:20.00]I sit and wait";
        assert_eq!(
            strip_song_header(after, "Angels", "Robbie Williams"),
            "[offset:+500]\n[00:20.00]I sit and wait"
        );
    }
}
