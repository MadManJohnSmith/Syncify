//! Letra con roles vocales: quién canta cada línea (dueto) y qué son coros
//! (ADR-0031).
//!
//! Es el modelo que se guarda como TTML canónico para el reproductor de Syncify.
//! Todo lo que leen otros programas (`.lrc`, etiqueta `LYRICS`) sale de su
//! proyección a LRC ([`VocalLyrics::to_elrc`]), con los coros entre paréntesis y
//! sin marcas propias.
//!
//! El TTML llega de terceros: no se aceptan DTD ni entidades propias, y el
//! tamaño y la profundidad están acotados.

use std::collections::HashSet;
use std::fmt;

use quick_xml::escape::{escape, resolve_predefined_entity};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::censorship::restore_censored_words;
use crate::pauses::ms_to_word_timestamp;
use crate::song_header::{is_no_lyrics_notice, song_header_lines};
use crate::{ms_to_lrc_timestamp, LyricsLineDomain};

/// Tamaño máximo de un TTML. Las letras más largas rondan los 300 KB.
pub const MAX_TTML_BYTES: usize = 2 * 1024 * 1024;
/// Profundidad máxima de elementos; una letra real no pasa de ocho.
const MAX_TTML_DEPTH: usize = 32;
/// Ninguna marca útil pasa de un día: más allá es basura del documento.
const MAX_CLOCK_MS: f64 = 86_400_000.0;
/// Espacio de nombres del crédito que Syncify añade al TTML.
const CREDIT_NS: &str = "urn:syncify:lyrics";

/// Clase de voz de un `ttm:agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Person,
    Group,
    Other,
}

impl AgentKind {
    fn from_type(kind: &str) -> Self {
        match kind {
            "group" => Self::Group,
            "other" => Self::Other,
            _ => Self::Person,
        }
    }

    fn as_type(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Group => "group",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocalAgent {
    pub id: String,
    pub kind: AgentKind,
}

impl VocalAgent {
    /// `kind` es el `type` que da la Fuente. Sin él se usa la convención de Apple
    /// Music, donde `v1000` es el conjunto.
    pub fn new(id: &str, kind: Option<&str>) -> Self {
        Self {
            id: id.to_string(),
            kind: match kind {
                Some(kind) => AgentKind::from_type(kind),
                None if id == "v1000" => AgentKind::Group,
                None => AgentKind::Person,
            },
        }
    }
}

/// Palabra o sílaba. El espacio que la separa de la siguiente va en `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocalWord {
    pub begin_ms: i64,
    pub end_ms: Option<i64>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VocalLine {
    pub begin_ms: i64,
    pub end_ms: Option<i64>,
    pub agent: Option<String>,
    /// Voz principal; vacía si la línea es solo de coros.
    pub words: Vec<VocalWord>,
    /// Coros de la línea, sin paréntesis.
    pub backing: Vec<VocalWord>,
}

/// Crédito que la licencia de una Fuente obliga a mostrar con la letra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsCredit {
    pub source: String,
    pub url: String,
    pub by: Option<String>,
    pub by_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VocalLyrics {
    pub agents: Vec<VocalAgent>,
    pub lines: Vec<VocalLine>,
    /// Las palabras llevan tiempo propio; si no, solo lo lleva la línea.
    pub word_timed: bool,
    pub credit: Option<LyricsCredit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VocalTtmlError {
    TooLarge,
    TooDeep,
    DoctypeNotAllowed,
    Malformed(String),
    NoTimedLines,
}

impl fmt::Display for VocalTtmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "TTML larger than {MAX_TTML_BYTES} bytes"),
            Self::TooDeep => write!(f, "TTML nested deeper than {MAX_TTML_DEPTH} elements"),
            Self::DoctypeNotAllowed => write!(f, "TTML with a DOCTYPE is not accepted"),
            Self::Malformed(detail) => write!(f, "malformed TTML: {detail}"),
            Self::NoTimedLines => write!(f, "TTML without timed lines"),
        }
    }
}

impl std::error::Error for VocalTtmlError {}

impl VocalLine {
    fn text_of(words: &[VocalWord]) -> String {
        words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    fn backing_leads(&self) -> bool {
        match (self.backing.first(), self.words.first()) {
            (Some(backing), Some(word)) => backing.begin_ms < word.begin_ms,
            _ => false,
        }
    }

    /// Texto de la línea para quien no distingue voces: los coros entre
    /// paréntesis, delante si empiezan antes.
    fn text(&self) -> String {
        let main = Self::text_of(&self.words);
        if self.backing.is_empty() {
            return main;
        }
        let backing = format!("({})", Self::text_of(&self.backing));
        if main.is_empty() {
            backing
        } else if self.backing_leads() {
            format!("{backing} {main}")
        } else {
            format!("{main} {backing}")
        }
    }

    fn end(&self) -> Option<i64> {
        self.words
            .iter()
            .chain(&self.backing)
            .filter_map(|word| word.end_ms)
            .chain(self.end_ms)
            .max()
    }

    /// Las palabras en el orden de [`Self::text`], con los paréntesis puestos.
    fn projected_words(&self) -> Vec<(i64, String)> {
        let main: Vec<_> = self
            .words
            .iter()
            .map(|word| (word.begin_ms, word.text.clone()))
            .collect();
        let mut backing: Vec<_> = self
            .backing
            .iter()
            .map(|word| (word.begin_ms, word.text.clone()))
            .collect();
        if let Some((_, first)) = backing.first_mut() {
            first.insert(0, '(');
        }
        if let Some((_, last)) = backing.last_mut() {
            *last = format!("{})", last.trim_end());
        }
        let (mut first, second) = if self.backing_leads() {
            (backing, main)
        } else {
            (main, backing)
        };
        if let Some((_, text)) = first.last_mut().filter(|_| !second.is_empty()) {
            if !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        first.extend(second);
        first
    }
}

/// Quita los paréntesis de los coros (la proyección los vuelve a poner) y las
/// palabras que se quedan sin texto.
fn clean_backing(backing: Vec<VocalWord>) -> Vec<VocalWord> {
    let mut clean: Vec<VocalWord> = Vec::with_capacity(backing.len());
    for mut word in backing {
        word.text.retain(|c| !matches!(c, '(' | ')' | '（' | '）'));
        if word.text.trim().is_empty() {
            if let Some(previous) = clean.last_mut().filter(|_| !word.text.is_empty()) {
                push_boundary(&mut previous.text);
            }
        } else {
            clean.push(word);
        }
    }
    trim_edges(&mut clean);
    clean
}

fn push_boundary(text: &mut String) {
    if !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
}

fn trim_edges(words: &mut [VocalWord]) {
    if let Some(first) = words.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = words.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
}

impl VocalLyrics {
    /// Deja las líneas en orden, los coros sin paréntesis y una línea solo de
    /// coros dentro de la línea que está sonando cuando empieza.
    pub fn normalized(mut self) -> Self {
        self.lines.sort_by_key(|line| line.begin_ms);
        let mut lines: Vec<VocalLine> = Vec::with_capacity(self.lines.len());
        for mut line in self.lines {
            line.words.retain(|word| !word.text.is_empty());
            if line.words.iter().all(|word| word.text.trim().is_empty()) {
                line.words.clear();
            }
            trim_edges(&mut line.words);
            line.backing = clean_backing(line.backing);
            if line.words.is_empty() && line.backing.is_empty() {
                continue;
            }
            let host = lines.last_mut().filter(|previous| {
                line.words.is_empty() && previous.end().is_some_and(|end| line.begin_ms < end)
            });
            match host {
                Some(host) => {
                    if let Some(last) = host.backing.last_mut() {
                        push_boundary(&mut last.text);
                    }
                    host.end_ms = host.end().max(line.end());
                    host.backing.append(&mut line.backing);
                }
                None => lines.push(line),
            }
        }
        self.lines = lines;
        self
    }

    /// Si dice algo que un LRC no puede decir: más de una voz o coros.
    pub fn has_roles(&self) -> bool {
        let voices: HashSet<&str> = self
            .lines
            .iter()
            .filter(|line| !line.words.is_empty())
            .filter_map(|line| line.agent.as_deref())
            .collect();
        voices.len() > 1 || self.lines.iter().any(|line| !line.backing.is_empty())
    }

    /// Si hay que guardar el TTML además del LRC.
    pub fn is_worth_keeping(&self) -> bool {
        self.has_roles() || self.credit.is_some()
    }

    /// Líneas de texto para quien no distingue voces.
    pub fn plain_lines(&self) -> Vec<LyricsLineDomain> {
        self.lines
            .iter()
            .map(|line| LyricsLineDomain {
                start_time_ms: line.begin_ms,
                words: line.text(),
                end_time_ms: line.end(),
            })
            .collect()
    }

    /// Textos de palabra de cada línea, para saber si el tiempo es por sílaba.
    pub fn word_texts(&self) -> impl Iterator<Item = Vec<&str>> {
        self.lines.iter().flat_map(|line| {
            [&line.words, &line.backing]
                .map(|words| words.iter().map(|word| word.text.as_str()).collect())
        })
    }

    /// LRC mejorado estándar; `None` si la letra no lleva tiempo por palabra.
    pub fn to_elrc(&self) -> Option<String> {
        if !self.word_timed {
            return None;
        }
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&ms_to_lrc_timestamp(line.begin_ms));
            // Los coros pueden pisar a la voz principal; en una misma línea LRC
            // el tiempo no puede ir hacia atrás.
            let mut at = line.begin_ms;
            for (begin, text) in line.projected_words() {
                at = at.max(begin);
                out.push_str(&ms_to_word_timestamp(at));
                out.push_str(&text);
            }
            out.push('\n');
        }
        Some(out)
    }

    /// Quita las líneas de cabecera (título, créditos), como en el LRC.
    pub fn strip_header(&mut self, title: &str, artist: &str) {
        let texts: Vec<String> = self.lines.iter().map(VocalLine::text).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let mut keep = song_header_lines(&texts, title, artist)
            .into_iter()
            .zip(&texts)
            .map(|(header, text)| !header && !is_no_lyrics_notice(text));
        self.lines.retain(|_| keep.next().unwrap_or(true));
    }

    /// Restaura las palabras tapadas con lo que digan otras letras.
    pub fn restore_censored(&mut self, references: &[&str]) {
        const MARK: &str = "<00:00.00>";
        let joined = self
            .lines
            .iter()
            .map(|line| {
                line.words
                    .iter()
                    .chain(&line.backing)
                    .map(|word| format!("{MARK}{}", word.text))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let restored = restore_censored_words(&joined, references);
        if restored == joined || restored.split('\n').count() != self.lines.len() {
            return;
        }
        for (line, row) in self.lines.iter_mut().zip(restored.split('\n')) {
            let texts: Vec<&str> = row.split(MARK).skip(1).collect();
            if texts.len() != line.words.len() + line.backing.len() {
                continue;
            }
            for (word, text) in line.words.iter_mut().chain(&mut line.backing).zip(texts) {
                word.text = text.to_string();
            }
        }
    }

    /// TTML canónico: el que se guarda y lee el reproductor.
    pub fn to_ttml(&self) -> String {
        let mut out = String::from(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
             xmlns:ttm=\"http://www.w3.org/ns/ttml#metadata\" \
             xmlns:itunes=\"http://music.apple.com/lyric-ttml-internal\" itunes:timing=\"",
        );
        out.push_str(if self.word_timed { "Word" } else { "Line" });
        out.push_str("\"><head><metadata>");
        for agent in &self.agents {
            out.push_str("<ttm:agent");
            push_attr(&mut out, "type", agent.kind.as_type());
            push_attr(&mut out, "xml:id", &agent.id);
            out.push_str("/>");
        }
        if let Some(credit) = &self.credit {
            out.push_str("<syncify:credit");
            push_attr(&mut out, "xmlns:syncify", CREDIT_NS);
            push_attr(&mut out, "source", &credit.source);
            push_attr(&mut out, "url", &credit.url);
            if let Some(by) = &credit.by {
                push_attr(&mut out, "by", by);
            }
            if let Some(by_url) = &credit.by_url {
                push_attr(&mut out, "byUrl", by_url);
            }
            out.push_str("/>");
        }
        out.push_str("</metadata></head><body><div>");
        for line in &self.lines {
            out.push_str("\n<p");
            push_times(&mut out, line.begin_ms, line.end_ms);
            if let Some(agent) = &line.agent {
                push_attr(&mut out, "ttm:agent", agent);
            }
            out.push('>');
            self.push_words(&mut out, &line.words);
            if let Some(first) = line.backing.first() {
                out.push_str("<span ttm:role=\"x-bg\"");
                let end = line.backing.iter().filter_map(|word| word.end_ms).max();
                push_times(&mut out, first.begin_ms, end);
                out.push('>');
                self.push_words(&mut out, &line.backing);
                out.push_str("</span>");
            }
            out.push_str("</p>");
        }
        out.push_str("\n</div></body></tt>\n");
        out
    }

    fn push_words(&self, out: &mut String, words: &[VocalWord]) {
        for word in words {
            if !self.word_timed {
                push_text(out, &word.text);
                continue;
            }
            // El espacio fuera del `span`, como lo escribe Apple Music.
            let text = word.text.trim_end();
            out.push_str("<span");
            push_times(out, word.begin_ms, word.end_ms);
            out.push('>');
            push_text(out, text);
            out.push_str("</span>");
            if text.len() < word.text.len() {
                out.push(' ');
            }
        }
    }

    /// Lee un TTML de letra. Conserva `ttm:agent` y `x-bg`, y descarta los demás
    /// papeles auxiliares (`x-translation`, `x-roman`).
    pub fn parse_ttml(input: &str) -> Result<Self, VocalTtmlError> {
        if input.len() > MAX_TTML_BYTES {
            return Err(VocalTtmlError::TooLarge);
        }
        let mut reader = Reader::from_str(input);
        let mut parser = TtmlParser::default();
        loop {
            let event = reader
                .read_event()
                .map_err(|error| VocalTtmlError::Malformed(error.to_string()))?;
            match event {
                Event::Start(start) => parser.open(&start)?,
                Event::Empty(start) => {
                    parser.open(&start)?;
                    parser.close();
                }
                Event::End(_) => parser.close(),
                Event::Text(text) => parser.text(&text.xml10_content()),
                Event::CData(text) => parser.text(&text.xml10_content()),
                Event::GeneralRef(reference) => {
                    let resolved = reference
                        .resolve_char_ref()
                        .map_err(|error| VocalTtmlError::Malformed(error.to_string()))?;
                    match (resolved, resolve_predefined_entity(&reference)) {
                        (Some(c), _) => parser.text(c.encode_utf8(&mut [0; 4])),
                        (None, Some(text)) => parser.text(text),
                        (None, None) => {
                            return Err(VocalTtmlError::Malformed(format!(
                                "unknown entity &{};",
                                &*reference
                            )))
                        }
                    }
                }
                Event::DocType(_) => return Err(VocalTtmlError::DoctypeNotAllowed),
                Event::Eof => break,
                Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
            }
        }
        parser.finish()
    }
}

fn push_attr(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    push_text(out, value);
    out.push('"');
}

/// Texto escapado y sin los caracteres de control que XML 1.0 no admite.
fn push_text(out: &mut String, text: &str) {
    let legal: String = text
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{FFFE}' | '\u{FFFF}') || matches!(c, '\t' | '\n')
        })
        .collect();
    out.push_str(&escape(legal.as_str()));
}

fn push_times(out: &mut String, begin: i64, end: Option<i64>) {
    push_attr(out, "begin", &clock(begin));
    if let Some(end) = end {
        push_attr(out, "end", &clock(end));
    }
}

fn clock(ms: i64) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}.{:03}",
        ms / 60_000,
        ms % 60_000 / 1_000,
        ms % 1_000
    )
}

/// `12.345`, `12.345s`, `450ms`, `1:02.345` o `1:01:02.345` en milisegundos.
fn parse_clock(value: &str) -> Option<i64> {
    let value = value.trim();
    let ms = if let Some(ms) = value.strip_suffix("ms") {
        ms.parse::<f64>().ok()?
    } else {
        let mut seconds = 0.0;
        for part in value.strip_suffix('s').unwrap_or(value).split(':') {
            seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
        }
        seconds * 1000.0
    };
    (0.0..=MAX_CLOCK_MS)
        .contains(&ms)
        .then(|| ms.round() as i64)
}

/// Qué abrió cada elemento, para saber qué cierra su etiqueta final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Head,
    Body,
    Paragraph,
    Backing,
    Word,
    /// Traducción, romanización u otro texto auxiliar: su contenido no cuenta.
    Skipped,
    Other,
}

/// Atributos que interesan, por nombre local: los prefijos cambian entre Fuentes.
#[derive(Default)]
struct Attrs {
    begin: Option<i64>,
    end: Option<i64>,
    agent: Option<String>,
    role: Option<String>,
    id: Option<String>,
    kind: Option<String>,
    credit_ns: bool,
    source: Option<String>,
    url: Option<String>,
    by: Option<String>,
    by_url: Option<String>,
}

impl Attrs {
    fn read(start: &BytesStart<'_>) -> Result<Self, VocalTtmlError> {
        let malformed = |error: String| VocalTtmlError::Malformed(error);
        let mut attrs = Self::default();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|error| malformed(error.to_string()))?;
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| malformed(error.to_string()))?
                .into_owned();
            attrs.credit_ns |= value == CREDIT_NS;
            match attribute.key.local_name().as_ref() {
                "begin" => attrs.begin = parse_clock(&value),
                "end" => attrs.end = parse_clock(&value),
                "agent" => attrs.agent = Some(value).filter(|agent| !agent.is_empty()),
                "role" => attrs.role = Some(value),
                "id" => attrs.id = Some(value),
                "type" => attrs.kind = Some(value),
                "source" => attrs.source = Some(value),
                "url" => attrs.url = Some(value),
                "by" => attrs.by = Some(value),
                "byUrl" => attrs.by_url = Some(value),
                _ => {}
            }
        }
        Ok(attrs)
    }

    fn credit(self) -> Option<LyricsCredit> {
        let https = |url: &String| url.starts_with("https://");
        Some(LyricsCredit {
            source: self.source.filter(|_| self.credit_ns)?,
            url: self.url.filter(https)?,
            by: self.by,
            by_url: self.by_url.filter(https),
        })
    }
}

#[derive(Default)]
struct TtmlParser {
    frames: Vec<Frame>,
    lyrics: VocalLyrics,
    line: Option<VocalLine>,
    /// La línea abierta no traía `begin`: vale el de su primera palabra.
    line_untimed: bool,
}

impl TtmlParser {
    fn inside(&self, frame: Frame) -> bool {
        self.frames.contains(&frame)
    }

    fn open(&mut self, start: &BytesStart<'_>) -> Result<(), VocalTtmlError> {
        if self.frames.len() >= MAX_TTML_DEPTH {
            return Err(VocalTtmlError::TooDeep);
        }
        let attrs = Attrs::read(start)?;
        let name = start.local_name();
        let in_line = self.line.is_some();
        let frame = match name.as_ref() {
            _ if self.inside(Frame::Skipped) => Frame::Skipped,
            "head" => Frame::Head,
            "body" => Frame::Body,
            "agent" if self.inside(Frame::Head) => {
                if let Some(id) = attrs.id.as_deref().filter(|id| !id.is_empty()) {
                    self.lyrics
                        .agents
                        .push(VocalAgent::new(id, attrs.kind.as_deref()));
                }
                Frame::Other
            }
            "credit" if self.inside(Frame::Head) => {
                self.lyrics.credit = attrs.credit();
                Frame::Other
            }
            "p" if self.inside(Frame::Body) && !in_line => {
                self.line_untimed = attrs.begin.is_none();
                self.line = Some(VocalLine {
                    begin_ms: attrs.begin.unwrap_or_default(),
                    end_ms: attrs.end,
                    agent: attrs.agent,
                    ..VocalLine::default()
                });
                Frame::Paragraph
            }
            "br" if in_line => {
                self.boundary();
                Frame::Other
            }
            "span" if in_line => self.open_span(&attrs),
            _ => Frame::Other,
        };
        self.frames.push(frame);
        Ok(())
    }

    fn open_span(&mut self, attrs: &Attrs) -> Frame {
        let mut roles = attrs.role.as_deref().unwrap_or("").split_whitespace();
        let backing = roles.clone().any(|role| role == "x-bg");
        if !backing && roles.any(|role| role.starts_with("x-")) {
            return Frame::Skipped;
        }
        if backing {
            // Dos coros seguidos son frases distintas.
            if let Some(last) = self.line.as_mut().and_then(|line| line.backing.last_mut()) {
                push_boundary(&mut last.text);
            }
            return Frame::Backing;
        }
        let Some(begin) = attrs.begin else {
            return Frame::Other;
        };
        let word = VocalWord {
            begin_ms: begin,
            end_ms: attrs.end,
            text: String::new(),
        };
        self.lyrics.word_timed = true;
        if let Some(words) = self.words() {
            words.push(word);
        }
        Frame::Word
    }

    /// Las palabras donde cae lo que se lee ahora: coros o voz principal.
    fn words(&mut self) -> Option<&mut Vec<VocalWord>> {
        let backing = self.inside(Frame::Backing);
        self.line.as_mut().map(|line| {
            if backing {
                &mut line.backing
            } else {
                &mut line.words
            }
        })
    }

    fn boundary(&mut self) {
        if let Some(word) = self.words().and_then(|words| words.last_mut()) {
            push_boundary(&mut word.text);
        }
    }

    fn text(&mut self, text: &str) {
        if self.line.is_none() || self.inside(Frame::Skipped) || text.is_empty() {
            return;
        }
        let begin_ms = self.line.as_ref().map_or(0, |line| line.begin_ms);
        let Some(words) = self.words() else {
            return;
        };
        // Los saltos de línea del documento separan palabras, no son letra.
        let mut clean = String::with_capacity(text.len());
        for c in text.chars() {
            if c.is_whitespace() {
                push_boundary(&mut clean);
            } else {
                clean.push(c);
            }
        }
        match words.last_mut() {
            Some(word) if clean == " " => push_boundary(&mut word.text),
            Some(word) => {
                if word.text.ends_with(' ') && clean.starts_with(' ') {
                    clean.remove(0);
                }
                word.text.push_str(&clean);
            }
            // Texto sin `span` propio: toma el tiempo de la línea.
            None if clean != " " => words.push(VocalWord {
                begin_ms,
                end_ms: None,
                text: clean,
            }),
            None => {}
        }
    }

    fn close(&mut self) {
        if self.frames.pop() != Some(Frame::Paragraph) {
            return;
        }
        let Some(mut line) = self.line.take() else {
            return;
        };
        if self.line_untimed {
            let first = line.words.iter().chain(&line.backing);
            match first.map(|word| word.begin_ms).filter(|ms| *ms > 0).min() {
                Some(begin) => line.begin_ms = begin,
                None => return,
            }
        }
        self.lyrics.lines.push(line);
    }

    fn finish(self) -> Result<VocalLyrics, VocalTtmlError> {
        if !self.frames.is_empty() {
            return Err(VocalTtmlError::Malformed("truncated document".to_string()));
        }
        let mut lyrics = self.lyrics.normalized();
        if lyrics.lines.is_empty() {
            return Err(VocalTtmlError::NoTimedLines);
        }
        // Una voz usada sin declarar en la cabecera sigue siendo una voz.
        for line in &lyrics.lines {
            if let Some(id) = line.agent.as_deref() {
                if lyrics.agents.iter().all(|agent| agent.id != id) {
                    lyrics.agents.push(VocalAgent::new(id, None));
                }
            }
        }
        Ok(lyrics)
    }
}

/// El TTML canónico con todos sus tiempos movidos `delta_ms`, como
/// [`crate::shift_lrc_timestamps`] con el LRC: lo que caería antes del inicio
/// queda en 0.
pub fn shift_ttml_timestamps(ttml: &str, delta_ms: i64) -> Result<String, VocalTtmlError> {
    if delta_ms == 0 {
        return Ok(ttml.to_string());
    }
    let mut lyrics = VocalLyrics::parse_ttml(ttml)?;
    let shift = |ms: &mut i64| *ms = ms.saturating_add(delta_ms).max(0);
    for line in &mut lyrics.lines {
        shift(&mut line.begin_ms);
        line.end_ms.iter_mut().for_each(shift);
        for word in line.words.iter_mut().chain(&mut line.backing) {
            shift(&mut word.begin_ms);
            word.end_ms.iter_mut().for_each(shift);
        }
    }
    Ok(lyrics.to_ttml())
}

/// Texto que otros programas pueden leer de una letra guardada: un TTML se
/// proyecta a LRC y cualquier otra cosa se devuelve tal cual.
pub fn ttml_to_lrc(content: &str) -> Option<String> {
    let lyrics = VocalLyrics::parse_ttml(content).ok()?;
    Some(lyrics.to_elrc().unwrap_or_else(|| {
        lyrics
            .plain_lines()
            .iter()
            .map(|line| {
                format!(
                    "{}{}\n",
                    ms_to_lrc_timestamp(line.start_time_ms),
                    line.words
                )
            })
            .collect()
    }))
}

#[cfg(test)]
#[path = "vocals_tests.rs"]
mod tests;
