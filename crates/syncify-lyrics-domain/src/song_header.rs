//! Cabeceras de una letra, también de la sincronizada (ADR-0027 §4.2).
//!
//! [`crate::header`] limpia la copia plana con reglas que no conocen la pista.
//! Aquí sí se conoce: con el título y el artista se reconocen las líneas
//! «Robbie Williams - Angels» o «作词 : Guy Chambers» que varias Fuentes ponen
//! antes de cantar, con su marca de tiempo como si fueran un verso.
//!
//! Solo se mira el principio. Un título suelto también puede ser el primer verso,
//! así que solo cuenta como cabecera si le sigue otra línea de cabecera. Una línea
//! que no se reconoce se queda, pero no tapa los créditos que tenga justo debajo;
//! con dos seguidas ya ha empezado la canción.

use crate::header::{clean_lyrics_header, HeaderCleanOptions};
use crate::matching::split_artists;
use crate::strip_lrc_timestamps;
use crate::text::{fold, words};

/// Líneas con texto que se miran como mucho antes de dar por empezada la letra.
/// Las fichas chinas pasan a menudo de veinte créditos.
const MAX_HEADER_LINES: usize = 40;

/// Largo máximo, en caracteres, de lo que va antes de los dos puntos.
const MAX_LABEL_CHARS: usize = 48;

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

/// Oficios de una ficha. Una etiqueta hecha solo de estas palabras y de
/// [`ROLE_MODIFIERS`] es un crédito («Mixing Engineer: …», «Bass Guitar: …»).
/// Faltan a propósito las que nombran a quien canta en un dueto (chorus, choir,
/// singer, rapper, dj): «Chorus: …» puede ser letra.
const ROLE_WORDS: &[&str] = &[
    "accordion",
    "acoustic",
    "arrangement",
    "arranger",
    "arreglos",
    "arreglista",
    "bajo",
    "banjo",
    "bass",
    "bateria",
    "batterie",
    "cello",
    "clarinet",
    "compositor",
    "compositora",
    "compositeur",
    "composer",
    "composers",
    "composition",
    "conductor",
    "copyist",
    "distributor",
    "distribution",
    "drum",
    "drums",
    "engineer",
    "engineers",
    "flute",
    "guitar",
    "guitare",
    "guitarist",
    "guitarra",
    "guitars",
    "harmonica",
    "harp",
    "horns",
    "ingeniero",
    "keyboard",
    "keyboards",
    "komponist",
    "letrista",
    "lyricist",
    "lyricists",
    "mandolin",
    "mastering",
    "mezcla",
    "mixage",
    "mixer",
    "mixing",
    "musicians",
    "orchestra",
    "organ",
    "orchestration",
    "percussion",
    "percusion",
    "piano",
    "producer",
    "producers",
    "producteur",
    "production",
    "productor",
    "productora",
    "produtor",
    "produzent",
    "programming",
    "publisher",
    "publishers",
    "publishing",
    "recording",
    "saxophone",
    "songwriter",
    "songwriters",
    "songwriting",
    "strings",
    "synth",
    "synths",
    "synthesizer",
    "teclados",
    "trombone",
    "trumpet",
    "viola",
    "violin",
    "violins",
    "writer",
    "writers",
];

/// Palabras que acompañan a un oficio, pero no lo son por sí solas.
const ROLE_MODIFIERS: &[&str] = &[
    "a",
    "additional",
    "and",
    "assistant",
    "associate",
    "backing",
    "background",
    "chief",
    "co",
    "de",
    "del",
    "digital",
    "e",
    "ejecutivo",
    "electric",
    "et",
    "executive",
    "head",
    "label",
    "lead",
    "live",
    "main",
    "masterizacion",
    "music",
    "musical",
    "of",
    "por",
    "record",
    "rhythm",
    "second",
    "solo",
    "sound",
    "studio",
    "track",
    "und",
    "upright",
    "vocal",
    "vocals",
    "y",
];

/// Con lo que empieza una línea «Written by …», lleve o no dos puntos.
const CREDIT_VERBS: &[&str] = &[
    "arranged",
    "co-produced",
    "co-written",
    "composed",
    "distributed",
    "engineered",
    "lyrics",
    "mastered",
    "mixed",
    "music",
    "performed",
    "produced",
    "programmed",
    "published",
    "recorded",
    "remixed",
    "words",
    "written",
];

/// Oficios en chino, japonés y coreano. Basta con que la etiqueta los contenga:
/// «电吉他手», «录音工程师/录音室». Sin «合唱», «男» ni «女», que en un dueto dicen
/// quién canta.
const CJK_ROLES: &[&str] = &[
    "作词",
    "作詞",
    "填词",
    "填詞",
    "作曲",
    "谱曲",
    "譜曲",
    "编曲",
    "編曲",
    "改编",
    "改編",
    "制作",
    "製作",
    "制谱",
    "监制",
    "監製",
    "监棚",
    "录音",
    "錄音",
    "録音",
    "混音",
    "缩混",
    "母带",
    "母帶",
    "工程师",
    "工程師",
    "吉他",
    "贝斯",
    "貝斯",
    "鼓手",
    "架子鼓",
    "键盘",
    "鍵盤",
    "钢琴",
    "鋼琴",
    "提琴",
    "弦乐",
    "弦樂",
    "管乐",
    "合成器",
    "打击乐",
    "和声",
    "和聲",
    "和音",
    "配唱",
    "人声编辑",
    "出品",
    "发行",
    "發行",
    "版权",
    "版權",
    "企划",
    "企劃",
    "统筹",
    "統籌",
    "策划",
    "营销",
    "推广",
    "宣发",
    "封面",
    "经纪",
    "艺人",
    "作词者",
    "プロデュ",
    "ミックス",
    "ギター",
    "ベース",
    "ドラム",
    "キーボード",
    "작사",
    "작곡",
    "편곡",
    "제작",
    "녹음",
    "믹싱",
    "마스터링",
    "프로듀",
];

/// Avisos legales y de traducción que QQ Music y NetEase mezclan con la letra.
const LEGAL_NOTICES: &[&str] = &[
    "著作权",
    "著作權",
    "版权所有",
    "版權所有",
    "未经许可",
    "未經許可",
    "未经授权",
    "未經授權",
    "翻译由",
    "翻譯由",
    "翻译贡献",
    "翻譯貢獻",
    "all rights reserved",
    "unauthorized copying",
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
    /// Tiene forma de ficha («Etiqueta: valor», «X - Y», «Written by X») pero
    /// también puede ser letra: depende de lo que tenga al lado.
    Shaped,
    No,
}

/// Quita lo que va entre paréntesis o corchetes. Un paréntesis sin cerrar se
/// queda como está.
fn without_brackets(text: &str) -> String {
    const PAIRS: &[(char, char)] = &[
        ('(', ')'),
        ('[', ']'),
        ('（', '）'),
        ('【', '】'),
        ('《', '》'),
        ('「', '」'),
    ];
    let mut out = text.to_string();
    while let Some((start, end)) = PAIRS.iter().find_map(|(open, close)| {
        let end = out.find(*close)?;
        let start = out[..end].rfind(*open)?;
        Some((start, end + close.len_utf8()))
    }) {
        out.replace_range(start..end, " ");
    }
    out
}

/// Trozos separados por un guion con espacios. El guion pegado («Jay-Z») no parte.
fn dash_segments(text: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut from = 0;
    for (at, dash) in text.char_indices() {
        let next = at + dash.len_utf8();
        if matches!(dash, '-' | '–' | '—' | '－')
            && text[..at].ends_with(char::is_whitespace)
            && text[next..].starts_with(char::is_whitespace)
        {
            segments.push(text[from..at].trim());
            from = next;
        }
    }
    segments.push(text[from..].trim());
    segments
}

/// Lo que va delante de «feat. X», ya en palabras y sin paréntesis.
fn credited_words(text: &str) -> Vec<String> {
    let mut found = words(&without_brackets(text));
    if let Some(at) = found
        .iter()
        .position(|word| matches!(word.as_str(), "feat" | "ft" | "featuring"))
        .filter(|at| *at > 0)
    {
        found.truncate(at);
    }
    found
}

/// Un estribillo repite el título con adornos: «Angels» y «Angels (oh)».
fn same_name(a: &str, b: &str) -> bool {
    words(&without_brackets(a)) == words(&without_brackets(b))
}

fn without_article(name: &[String]) -> &[String] {
    match name {
        [article, rest @ ..] if article == "the" && !rest.is_empty() => rest,
        _ => name,
    }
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
        let mut titles = vec![words(title), words(&without_brackets(title)), words(base)];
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

    /// «título … - artista …» o al revés. Cada lado tiene que ser el nombre
    /// entero, sin contar paréntesis ni «feat.»: «(Explicit)», «(涅槃)» y lo que
    /// haya entre dos guiones («- 2011 Remaster -») no lo estropean.
    fn names_both_sides(&self, text: &str) -> bool {
        let segments = dash_segments(text);
        let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
            return false;
        };
        segments.len() > 1
            && ((self.side_is_title(first) && self.side_is_artist(last))
                || (self.side_is_artist(first) && self.side_is_title(last)))
    }

    fn side_is_title(&self, side: &str) -> bool {
        self.is_title(side) || self.titles.contains(&credited_words(side))
    }

    fn side_is_artist(&self, side: &str) -> bool {
        let is_known = |name: &[String]| {
            !name.is_empty()
                && self
                    .artists
                    .iter()
                    .any(|artist| without_article(artist) == without_article(name))
        };
        is_known(&words(side))
            || is_known(&credited_words(side))
            || split_artists(&without_brackets(side))
                .iter()
                .any(|name| is_known(&words(name)))
    }

    fn classify(&self, text: &str) -> HeaderLine {
        if self.names_both_sides(text) {
            return HeaderLine::Sure;
        }
        let plain = without_brackets(text);
        match self.classify_whole(text) {
            HeaderLine::No if plain != text => self.classify_whole(&plain),
            kind => kind,
        }
    }

    /// Si la línea solo tiene nombres de la pista, sin nada más.
    fn classify_whole(&self, text: &str) -> HeaderLine {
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
        // En una canción que se llama como su artista, repetir el nombre no es
        // «título y artista»: puede ser el estribillo.
        let self_titled = self.titles.iter().any(|title| self.artists.contains(title));
        let joined = words(text)
            .iter()
            .any(|word| JOINING_WORDS.contains(&word.as_str()));
        match (has_title, has_artist) {
            (true, true) if self_titled && !joined => HeaderLine::No,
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

/// `作词 : X`, `Mixing Engineer: X`, `Written by：X`, `Provided to YouTube by …`
/// o un aviso legal. El espacio antes de los dos puntos es habitual en NetEase.
fn is_credit(text: &str, options: &HeaderCleanOptions) -> bool {
    let folded = fold(text.trim());
    if folded.starts_with(['©', '℗']) || LEGAL_NOTICES.iter().any(|notice| folded.contains(notice))
    {
        return true;
    }
    let compact = folded.replace(" :", ":").replace(" ：", "：");
    label_of(&compact).is_some_and(is_credit_label)
        || !clean_lyrics_header(&compact, options).is_unchanged()
}

/// Lo que va antes de los dos puntos, si es corto y no un número de una hora.
fn label_of(folded: &str) -> Option<&str> {
    let label = folded.split([':', '：']).next()?.trim();
    (label.len() < folded.trim_end().len()
        && label.chars().count() <= MAX_LABEL_CHARS
        && label.chars().any(char::is_alphabetic))
    .then_some(label)
}

fn is_credit_label(label: &str) -> bool {
    if CJK_ROLES.iter().any(|role| label.contains(role)) {
        return true;
    }
    if starts_with_credit_verb(label) && label.ends_with(" by") {
        return true;
    }
    let label = words(label);
    label.iter().any(|word| ROLE_WORDS.contains(&word.as_str()))
        && label.iter().all(|word| {
            ROLE_WORDS.contains(&word.as_str()) || ROLE_MODIFIERS.contains(&word.as_str())
        })
}

/// «Written by …», «Lyrics and music by …».
fn starts_with_credit_verb(folded: &str) -> bool {
    let head = folded
        .split(" by")
        .next()
        .filter(|head| head.len() < folded.len())
        .unwrap_or_default();
    let mut verbs = head
        .split([' ', ',', '&', '/'])
        .filter(|word| !word.is_empty() && *word != "and");
    let mut any = false;
    verbs.all(|word| {
        any = true;
        CREDIT_VERBS.contains(&word)
    }) && any
}

/// Si detrás de «by» vienen nombres («Guy Chambers & X») y no una frase
/// («the stars above»).
fn names_follow_by(text: &str) -> bool {
    const PARTICLES: &[&str] = &["and", "de", "del", "der", "la", "van", "von", "y", "e"];
    let mut names = text
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '&' | '/' | ';' | '、'))
        .skip_while(|word| !word.eq_ignore_ascii_case("by"))
        .skip(1)
        .filter(|word| !word.is_empty())
        .peekable();
    names.peek().is_some()
        && names.all(|word| {
            PARTICLES.contains(&word) || !word.chars().next().is_some_and(char::is_lowercase)
        })
}

/// Líneas con forma de ficha que por sí solas también pueden ser letra.
fn is_header_shaped(text: &str) -> bool {
    let folded = fold(text.trim());
    label_of(&folded).is_some()
        || dash_segments(&folded).len() > 1
        || (starts_with_credit_verb(&folded) && folded.contains(" by "))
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
    let filled: Vec<usize> = (0..texts.len())
        .filter(|index| !texts[*index].trim().is_empty())
        .take(MAX_HEADER_LINES + 1)
        .collect();
    let mut kinds: Vec<HeaderLine> = filled
        .iter()
        .map(|index| {
            let text = texts[*index];
            if is_credit(text, &options) {
                return HeaderLine::Sure;
            }
            match names.classify(text) {
                HeaderLine::No if is_header_shaped(text) => HeaderLine::Shaped,
                kind => kind,
            }
        })
        .collect();
    // «Boy: …» o «sí - no» son letra salvo que debajo siga la ficha. «Written
    // by X», sin dos puntos, también vale justo debajo de una cabecera.
    for nth in (0..kinds.len()).rev() {
        if kinds[nth] == HeaderLine::Shaped {
            let above = nth > 0 && kinds[nth - 1] == HeaderLine::Sure;
            let text = texts[filled[nth]].trim();
            let verb = starts_with_credit_verb(&fold(text)) && names_follow_by(text);
            let below = kinds.get(nth + 1) == Some(&HeaderLine::Sure);
            kinds[nth] = if below || (above && verb) {
                HeaderLine::Sure
            } else {
                HeaderLine::No
            };
        }
    }

    let mut header = vec![false; texts.len()];
    let mut unknown = 0;
    for (nth, index) in filled.iter().enumerate().take(MAX_HEADER_LINES) {
        let next = kinds.get(nth + 1).copied().unwrap_or(HeaderLine::No);
        let is_header = match kinds[nth] {
            HeaderLine::Sure => unknown == 0 || is_credit(texts[*index], &options),
            // Un nombre suelto es cabecera si le sigue otra línea de cabecera, o si
            // es el artista justo debajo de una. El título en ese sitio puede
            // ser ya el primer verso.
            HeaderLine::NameOnly => {
                let repeated = filled
                    .get(nth + 1)
                    .is_some_and(|next| same_name(texts[*next], texts[*index]));
                unknown == 0
                    && ((next != HeaderLine::No && !repeated)
                        || (nth > 0 && !names.side_is_title(texts[*index])))
            }
            HeaderLine::Shaped | HeaderLine::No => false,
        };
        if is_header {
            header[*index] = true;
            continue;
        }
        unknown += 1;
        if unknown > 1 {
            break;
        }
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
        let first = header.iter().position(|is_header| *is_header).unwrap_or(0);
        let kept_above = (0..last).any(|index| !header[index] && !texts[index].trim().is_empty());
        for (index, text) in texts.iter().enumerate().take(last) {
            header[index] |= text.trim().is_empty() && (!kept_above || index >= first);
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
    fn a_title_line_may_carry_qualifiers_on_either_side() {
        for header in [
            "Robbie Williams - Angels (Explicit)",
            "Angels (Live at Home) - Robbie Williams (罗比)",
            "Angels - 2011 Remaster - Robbie Williams",
            "Robbie Williams feat. Nobody – Angels",
            "Robbie Williams/Nobody - Angels【Explicit】",
            "Angels (Explicit)\n[00:01.00]Robbie Williams (罗比)",
        ] {
            assert_eq!(
                strip(&format!("[00:00.00]{header}\n{VERSES}")),
                VERSES,
                "{header}"
            );
        }
        let the = "[00:00.00]Tides (潮) - Paper Boats\n[00:09.00]Row on";
        assert_eq!(
            strip_song_header(the, "Paper Boats (Main Title)", "The Tides"),
            "[00:09.00]Row on"
        );
    }

    #[test]
    fn an_unknown_line_stays_and_does_not_hide_the_credits_below() {
        let raw = format!(
            "[00:00.00]From the motion picture\n[00:01.00]电吉他手：X\n[00:02.00]Mixing Engineer: Y\n\
             [00:03.00]Recorded by：Z\n[00:04.00]未经许可，不得翻唱\n[00:05.00]℗ 1999 W\n{VERSES}"
        );
        assert_eq!(
            strip(&raw),
            format!("[00:00.00]From the motion picture\n{VERSES}")
        );
    }

    #[test]
    fn a_shaped_line_is_a_header_only_next_to_one() {
        // Un título en otro alfabeto o un crédito raro, con la ficha debajo.
        for header in [
            "罗比 - 天使\n[00:01.00]作词：X\n",
            "Studio: Y\n[00:01.00]Producer: Z\n",
            "Angels - Robbie Williams\n[00:01.00]Written by Guy Chambers\n",
        ] {
            assert_eq!(
                strip(&format!("[00:00.00]{header}{VERSES}")),
                VERSES,
                "{header}"
            );
        }
        // Sin ficha al lado son versos, aunque nombren la canción.
        for body in [
            "[00:10.00]Boy: hold my hand\n[00:12.00]Girl: not today\n",
            "[00:10.00]Yes - no - maybe\n[00:12.00]All around us\n",
            "[00:10.00]Written by the stars above\n[00:12.00]All around us\n",
            "[00:10.00]Angels - all of them\n[00:12.00]All around us\n",
            "[00:10.00]Angels watch me now\n[00:12.00]Chorus: angels\n",
            "[00:10.00]Bass in my chest: boom\n[00:12.00]All around us\n",
        ] {
            assert_eq!(strip(body), body);
        }
    }

    #[test]
    fn a_long_credit_list_goes_whole() {
        let credits: String = (0..35)
            .map(|n| format!("[00:{n:02}.00]录音师{n} : X\n"))
            .collect();
        assert_eq!(strip(&format!("{credits}{VERSES}")), VERSES);
    }

    #[test]
    fn a_first_verse_equal_to_the_title_stays() {
        for body in [
            "[00:10.00]Angels\n[00:12.00]All around us\n",
            "[00:10.00]Angels\n[00:12.00]Angels\n[00:14.00]All around us\n",
            "[00:10.00]Robbie Williams on the radio\n",
            "[00:10.00]Angels (angels)\n[00:12.00]Angels\n[00:14.00]All around us\n",
        ] {
            assert_eq!(strip(body), body);
        }
        assert_eq!(
            strip("[00:00.00]作词 : Guy Chambers\n[00:10.00]Angels\n[00:12.00]All around us\n"),
            "[00:10.00]Angels\n[00:12.00]All around us\n"
        );
        assert_eq!(
            strip("[00:00.00]Robbie Williams - Angels\n[00:10.00]Angels (oh yeah)\n[00:12.00]All around us\n"),
            "[00:10.00]Angels (oh yeah)\n[00:12.00]All around us\n"
        );
    }

    #[test]
    fn a_verse_with_by_under_the_header_stays() {
        for verse in [
            "Written by the stars above",
            "Words by the fire, soft and low",
            "Music by the river",
        ] {
            let raw = format!("[00:00.00]Robbie Williams - Angels\n[00:10.00]{verse}\n{VERSES}");
            assert_eq!(
                strip(&raw),
                format!("[00:10.00]{verse}\n{VERSES}"),
                "{verse}"
            );
        }
    }

    #[test]
    fn verses_with_names_or_the_title_and_a_dash_stay() {
        for verse in [
            "Angels - falling over me",
            "Angels by my side",
            "Robbie, where did you go",
            "Mary: don't you weep",
            "Johnny and Sally - gone by June",
            "Angels",
        ] {
            let body = format!("[00:10.00]{verse}\n{VERSES}");
            assert_eq!(strip(&body), body, "{verse}");
            let raw = format!("[00:00.00]Robbie Williams - Angels\n{body}");
            assert_eq!(strip(&raw), body, "{verse}");
        }
    }

    #[test]
    fn a_self_titled_chorus_stays() {
        let body = "[00:10.00]Paper Boats, Paper Boats\n[00:12.00]All around us\n";
        assert_eq!(strip_song_header(body, "Paper Boats", "Paper Boats"), body);
        assert_eq!(
            strip_song_header(
                &format!("[00:00.00]Paper Boats - Paper Boats\n{body}"),
                "Paper Boats",
                "Paper Boats"
            ),
            body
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
