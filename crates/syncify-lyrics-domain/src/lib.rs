//! Syncify Lyrics Domain Contract & Pure Deterministic Engine

/// Shared deterministic fixtures & verification tests. Pure test-support data:
/// compiled into the crate's own unit tests and into consumers that enable the
/// `test-fixtures` feature (src-tauri's dev-dependencies) — never in production builds.
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;

use serde::{Deserialize, Serialize};

/// Explicit Resolution Status
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionStatus {
    Resolved,
    NotFound,
    NotSupported,
    SourceUnavailable,
    RequiresAuth,
    Failed(String),
    NotRequested,
}

/// Synchronization Type
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LyricsSyncType {
    KaraokeWordSynced,
    LineSynced,
    Plain,
    Instrumental,
    None,
}

/// A single timestamped line of lyrics
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsLineDomain {
    #[serde(rename = "startTimeMs")]
    pub start_time_ms: i64,
    pub words: String,
    #[serde(rename = "endTimeMs")]
    pub end_time_ms: Option<i64>,
}

/// Unified tagging contract for audio embedding and sidecar generation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsTagContract {
    /// Embedded synchronized lyrics (Enhanced LRC or Line LRC) for Vorbis tag `LYRICS`
    pub lyrics: Option<String>,
    /// Embedded clean un-timestamped plain lyrics for Vorbis tag `UNSYNCEDLYRICS`
    pub unsynced_lyrics: Option<String>,
    /// Lyrics source identifier for Vorbis tag `SYNCIFY_LYRICS_SOURCE`
    pub source: Option<String>,
    /// Sidecar `.lrc` file content (populated ONLY when valid synced lyrics exist)
    pub sidecar_lrc: Option<String>,
    /// Explicit tag key-value pairs for audio tag writer
    pub vorbis_tags: Vec<(String, String)>,
}

/// Domain contract representing the result of lyrics resolution
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsResolution {
    pub status: ResolutionStatus,
    pub provider: String,
    pub strategy: String,
    pub format: String,
    pub sync_type: LyricsSyncType,
    pub provenance: String,
    pub fallback_applied: bool,
    pub error: Option<String>,
    pub synced_content: Option<String>,
    pub plain_text: Option<String>,
    pub lines: Vec<LyricsLineDomain>,
    pub is_instrumental: bool,
    /// TTML canónico cuando la letra distingue voces o coros, o lleva un crédito
    /// que hay que mostrar (ADR-0031). Solo para la BD y el reproductor: nunca
    /// entra en las etiquetas ni en el `.lrc`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocal_ttml: Option<String>,
}

/// `format` con el que una resolución de karaoke por sílaba viaja desde el
/// motor (#818). El enum `LyricsSyncType` no distingue sílaba de palabra: esta
/// marca es lo único que lo hace sin tocar todos sus `match`.
pub const KARAOKE_SYLLABLE_SYNC_FORMAT: &str = "KARAOKE_SYLLABLE_SYNCED";

impl LyricsResolution {
    /// `sync_level` con el que se guarda la resolución en `lyrics` y
    /// `lyrics_versions`: `"syllable"` solo si es karaoke y el motor la marcó
    /// por sílaba; el resto conserva el nivel del `sync_type`.
    pub fn stored_sync_level(&self) -> &'static str {
        match self.sync_type {
            LyricsSyncType::KaraokeWordSynced if self.format == KARAOKE_SYLLABLE_SYNC_FORMAT => {
                "syllable"
            }
            LyricsSyncType::KaraokeWordSynced => "word",
            LyricsSyncType::LineSynced => "line",
            LyricsSyncType::Plain | LyricsSyncType::Instrumental | LyricsSyncType::None => "none",
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_resolved(
        provider: impl Into<String>,
        strategy: impl Into<String>,
        sync_type: LyricsSyncType,
        synced_content: Option<String>,
        plain_text: Option<String>,
        lines: Vec<LyricsLineDomain>,
        is_instrumental: bool,
        provenance: impl Into<String>,
    ) -> Self {
        Self {
            status: ResolutionStatus::Resolved,
            provider: provider.into(),
            strategy: strategy.into(),
            format: format!("{:?}", sync_type),
            sync_type,
            provenance: provenance.into(),
            fallback_applied: false,
            error: None,
            synced_content,
            plain_text,
            lines,
            is_instrumental,
            vocal_ttml: None,
        }
    }

    pub fn new_not_found(provider: impl Into<String>, strategy: impl Into<String>) -> Self {
        Self {
            status: ResolutionStatus::NotFound,
            provider: provider.into(),
            strategy: strategy.into(),
            format: "NONE".to_string(),
            sync_type: LyricsSyncType::None,
            provenance: "none".to_string(),
            fallback_applied: false,
            error: None,
            synced_content: None,
            plain_text: None,
            lines: Vec::new(),
            is_instrumental: false,
            vocal_ttml: None,
        }
    }

    pub fn new_source_unavailable(
        provider: impl Into<String>,
        strategy: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        let err_msg = reason.into();
        Self {
            status: ResolutionStatus::SourceUnavailable,
            provider: provider.into(),
            strategy: strategy.into(),
            format: "NONE".to_string(),
            sync_type: LyricsSyncType::None,
            provenance: "unavailable".to_string(),
            fallback_applied: false,
            error: Some(err_msg),
            synced_content: None,
            plain_text: None,
            lines: Vec::new(),
            is_instrumental: false,
            vocal_ttml: None,
        }
    }

    pub fn new_requires_auth(
        provider: impl Into<String>,
        strategy: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        let err_msg = reason.into();
        Self {
            status: ResolutionStatus::RequiresAuth,
            provider: provider.into(),
            strategy: strategy.into(),
            format: "NONE".to_string(),
            sync_type: LyricsSyncType::None,
            provenance: "requires_auth".to_string(),
            fallback_applied: false,
            error: Some(err_msg),
            synced_content: None,
            plain_text: None,
            lines: Vec::new(),
            is_instrumental: false,
            vocal_ttml: None,
        }
    }

    /// Rejection or failure reason if resolution did not succeed
    pub fn rejection_reason(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Estimate language using heuristic analysis on text content
    pub fn language(&self) -> Option<String> {
        let text = self
            .plain_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .or(self.synced_content.as_deref())?;
        detect_language_heuristic(text)
    }

    /// #875: idioma de la letra solo cuando hay evidencia. A diferencia de
    /// [`Self::language`], no cae en inglés por defecto ante un texto que no se
    /// reconoce, y quita las marcas de tiempo del LRC antes de mirar el texto.
    /// `None` = no se conoce; el llamador no debe inventar un valor.
    pub fn language_if_known(&self) -> Option<String> {
        if self.is_instrumental {
            return None;
        }
        let plain = self
            .plain_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string);
        let text = plain.or_else(|| {
            self.synced_content
                .as_deref()
                .map(strip_lrc_timestamps)
                .filter(|t| !t.trim().is_empty())
        })?;
        // #875: los proveedores anteponen créditos («Written by：…», etiquetas CJK)
        // a la letra. Se quitan solo para mirar el idioma: el payload y sus copias
        // derivadas conservan el texto original. El título localizado de la cabecera
        // lo neutraliza la proporción de escritura de `detect_language_confident`,
        // no una regla de línea (un título y un verso se parecen demasiado).
        let mut options = HeaderCleanOptions::aggressive();
        options.credit_labels.extend(
            ["written by", "lyrics by", "composed by", "produced by"]
                .iter()
                .map(|label| label.to_string()),
        );
        let cleaned = strip_lyrics_header_with(&text, &options);
        detect_language_confident(&cleaned)
    }

    /// Generate unified tag contract for Vorbis tags (`LYRICS`, `UNSYNCEDLYRICS`, `SYNCIFY_LYRICS_SOURCE`) and sidecar `.lrc`
    pub fn to_tag_contract(&self) -> LyricsTagContract {
        if self.status != ResolutionStatus::Resolved || self.is_instrumental {
            return LyricsTagContract {
                lyrics: None,
                unsynced_lyrics: None,
                source: None,
                sidecar_lrc: None,
                vorbis_tags: Vec::new(),
            };
        }

        // 1. Synced lyrics (Enhanced LRC or Line-synced LRC) -> LYRICS
        let lrc_content = if let Some(ref synced) = self.synced_content {
            if !synced.trim().is_empty() {
                Some(synced.clone())
            } else {
                None
            }
        } else if !self.lines.is_empty() && self.sync_type != LyricsSyncType::Plain {
            let mut buf = String::new();
            for line in &self.lines {
                let ts = ms_to_lrc_timestamp(line.start_time_ms);
                buf.push_str(&format!("{}{}\n", ts, line.words));
            }
            if !buf.is_empty() {
                Some(buf)
            } else {
                None
            }
        } else {
            None
        };

        // 2. Unsynced clean lyrics (without timestamps) -> UNSYNCEDLYRICS
        let plain_content = if let Some(ref plain) = self.plain_text {
            if !plain.trim().is_empty() {
                Some(plain.clone())
            } else {
                None
            }
        } else if let Some(ref lrc) = lrc_content {
            let stripped = strip_lrc_timestamps(lrc);
            if !stripped.is_empty() {
                Some(stripped)
            } else {
                None
            }
        } else {
            None
        };

        // Clean only the derived/plain copy. Synced content and sidecar remain verbatim.
        let plain_content = plain_content.and_then(|plain| {
            let cleaned = strip_lyrics_header(&plain);
            (!cleaned.trim().is_empty()).then_some(cleaned)
        });

        // 3. Provider source -> SYNCIFY_LYRICS_SOURCE
        let source_content = if !self.provider.is_empty() && self.provider != "None" {
            Some(self.provider.clone())
        } else {
            None
        };

        // 4. Sidecar .lrc -> ONLY populated when valid synced content exists
        let sidecar_lrc = match self.sync_type {
            LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => lrc_content.clone(),
            _ => None,
        };

        let mut vorbis_tags = Vec::new();
        if let Some(ref lyr) = lrc_content {
            vorbis_tags.push(("LYRICS".to_string(), lyr.clone()));
        }
        if let Some(ref unsynced) = plain_content {
            vorbis_tags.push(("UNSYNCEDLYRICS".to_string(), unsynced.clone()));
        }
        if let Some(ref src) = source_content {
            vorbis_tags.push(("SYNCIFY_LYRICS_SOURCE".to_string(), src.clone()));
        }

        LyricsTagContract {
            lyrics: lrc_content,
            unsynced_lyrics: plain_content,
            source: source_content,
            sidecar_lrc,
            vorbis_tags,
        }
    }

    /// Generate sidecar `.lrc` content (returns Some only for synced lyrics)
    pub fn generate_sidecar_lrc(&self) -> Option<String> {
        self.to_tag_contract().sidecar_lrc
    }
}

/// Detect sync type from payload fields
pub fn detect_sync_type(
    synced_lyrics: Option<&str>,
    plain_lyrics: Option<&str>,
    is_instrumental: bool,
) -> LyricsSyncType {
    if is_instrumental {
        return LyricsSyncType::Instrumental;
    }
    if let Some(synced) = synced_lyrics {
        if synced.contains('<') && synced.contains('>') {
            return LyricsSyncType::KaraokeWordSynced;
        } else if synced.contains('[') && synced.contains(']') {
            return LyricsSyncType::LineSynced;
        }
    }
    if plain_lyrics.is_some_and(|p| !p.trim().is_empty()) {
        return LyricsSyncType::Plain;
    }
    LyricsSyncType::None
}

/// Clean timestamps from LRC string for UNSYNCEDLYRICS without altering text.
/// A timed `…` line marks an instrumental pause: without its time it says nothing.
pub fn strip_lrc_timestamps(lrc: &str) -> String {
    static LRC_TIMESTAMP_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = LRC_TIMESTAMP_RE.get_or_init(|| {
        regex::Regex::new(r"\[\d{2}:\d{2}\.\d{2,3}\]|<\d{2}:\d{2}\.\d{2,3}>")
            .expect("LRC timestamp regex must compile")
    });
    lrc.lines()
        .filter_map(|line| {
            let text = re.replace_all(line, "");
            let clean = text.trim();
            let pause = clean == pauses::INSTRUMENTAL_PAUSE_TEXT && text.len() < line.len();
            (!clean.is_empty() && !pause).then(|| clean.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Moves every `[mm:ss.xx]` and `<mm:ss.xx>` by `delta_ms`, keeping the precision
/// each one was written with. A time that would fall before the start stays at 0.
pub fn shift_lrc_timestamps(lrc: &str, delta_ms: i64) -> String {
    let re = regex::Regex::new(r"([\[<])(\d{1,3}):(\d{2})(?:([.:])(\d{2,3}))?([\]>])").unwrap();
    re.replace_all(lrc, |time: &regex::Captures<'_>| {
        let number = |group: usize| -> i64 {
            time.get(group)
                .and_then(|digits| digits.as_str().parse().ok())
                .unwrap_or(0)
        };
        let decimals = time.get(5).map_or(0, |digits| digits.as_str().len());
        // Milisegundos por unidad de la última cifra escrita.
        let unit = 10i64.pow(3 - decimals as u32);
        let ms = (number(2) * 60 + number(3)) * 1000 + number(5) * unit + delta_ms;
        let units = (ms.max(0) + unit / 2) / unit;
        let per_second = 1000 / unit;
        let seconds = units / per_second;
        let mut shifted = format!("{}{:02}:{:02}", &time[1], seconds / 60, seconds % 60);
        if let Some(separator) = time.get(4) {
            shifted.push_str(separator.as_str());
            shifted.push_str(&format!("{:0decimals$}", units % per_second));
        }
        shifted + &time[6]
    })
    .into_owned()
}

/// Parse a single LRC line like `[01:23.45]Hello world`
pub fn parse_lrc_line(line: &str) -> Option<LyricsLineDomain> {
    if !line.starts_with('[') {
        return None;
    }
    let closing = line.find(']')?;
    let time_str = &line[1..closing];
    let words = line[closing + 1..].trim().to_string();

    let parts: Vec<&str> = time_str.split(':').collect();
    if parts.len() != 2 {
        return None;
    }

    let mins: i64 = parts[0].parse().ok()?;
    let secs: f64 = parts[1].parse().ok()?;
    let start_time_ms = mins
        .saturating_mul(60000)
        .saturating_add((secs * 1000.0) as i64);

    // Strip internal word timestamps from `words` if present
    let clean_words = strip_lrc_timestamps(&words);

    Some(LyricsLineDomain {
        start_time_ms,
        words: clean_words,
        end_time_ms: None,
    })
}

/// Convert MS to standard LRC timestamp format `[mm:ss.xx]`
pub fn ms_to_lrc_timestamp(ms: i64) -> String {
    let mins = ms / 60000;
    let secs = (ms % 60000) as f64 / 1000.0;
    format!("[{:02}:{:05.2}]", mins, secs)
}

/// Parse time string like `01:23.45` or `01:23:45.67` into milliseconds
pub fn parse_time_str_to_ms(t: &str) -> Option<i64> {
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() == 3 {
        let mins: i64 = parts[1].parse().ok()?;
        let secs: f64 = parts[2].parse().ok()?;
        Some(
            mins.saturating_mul(60000)
                .saturating_add((secs * 1000.0) as i64),
        )
    } else if parts.len() == 2 {
        let mins: i64 = parts[0].parse().ok()?;
        let secs: f64 = parts[1].parse().ok()?;
        Some(
            mins.saturating_mul(60000)
                .saturating_add((secs * 1000.0) as i64),
        )
    } else {
        None
    }
}

/// Convert Apple Music TTML Timed Text XML into Enhanced Karaoke LRC (ELRC) format.
///
/// A well-formed document goes through [`VocalLyrics`]: backing vocals in
/// parentheses, translations and romanizations left out. The text scan below
/// only serves loose fragments that are not a document.
pub fn parse_ttml_to_elrc(input: &str) -> String {
    if !input.contains("<tt") && !input.contains("<p") {
        return input.to_string();
    }
    if let Some(elrc) = VocalLyrics::parse_ttml(input)
        .ok()
        .and_then(|lyrics| lyrics.to_elrc())
    {
        return elrc;
    }
    let mut out = String::new();
    for p_block in input.split("<p ").skip(1) {
        if let Some(begin_pos) = p_block.find("begin=\"") {
            let start = &p_block[begin_pos + 7..];
            if let Some(end_quote) = start.find('"') {
                let time_str = &start[..end_quote];
                if let Some(ms) = parse_time_str_to_ms(time_str) {
                    let line_ts = ms_to_lrc_timestamp(ms);
                    let mut line_buf = line_ts;

                    for span in p_block.split("<span ").skip(1) {
                        if let Some(s_begin) = span.find("begin=\"") {
                            let s_start = &span[s_begin + 7..];
                            if let Some(s_quote) = s_start.find('"') {
                                let w_time = &s_start[..s_quote];
                                if let Some(w_ms) = parse_time_str_to_ms(w_time) {
                                    if let Some(c_end) = span.find('>') {
                                        let text_part = &span[c_end + 1..];
                                        let text = text_part.split('<').next().unwrap_or("").trim();
                                        if !text.is_empty() {
                                            let mins = w_ms / 60000;
                                            let secs = (w_ms % 60000) as f64 / 1000.0;
                                            line_buf.push_str(&format!(
                                                "<{:02}:{:05.2}>{} ",
                                                mins, secs, text
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if line_buf.contains('<') {
                        out.push_str(line_buf.trim_end());
                        out.push('\n');
                    }
                }
            }
        }
    }
    if out.is_empty() {
        input.to_string()
    } else {
        out
    }
}

/// Convert UltraStar USDB Beat-Clock TXT into Enhanced Karaoke LRC (ELRC) format
pub fn parse_ultrastar_to_elrc(us_txt: &str) -> (Vec<LyricsLineDomain>, String) {
    let mut bpm = 120.0;
    for line in us_txt.lines() {
        if let Some(value) = line.strip_prefix("#BPM:") {
            if let Ok(b) = value.trim().replace(',', ".").parse::<f64>() {
                bpm = b;
            }
        }
    }
    let beat_duration_ms = (60.0 / (bpm * 4.0)) * 1000.0;

    let mut lines = Vec::new();
    let mut elrc_buf = String::new();

    let mut current_start_ms: Option<i64> = None;
    let mut current_elrc_line = String::new();
    let mut current_line_text = String::new();

    for line in us_txt.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with(':') || trimmed.starts_with('*') {
            let parts: Vec<&str> = trimmed[1..].split_whitespace().collect();
            if parts.len() >= 4 {
                let beat: i64 = parts[0].parse().unwrap_or(0);
                let text = parts[3..].join(" ");

                let ms = (beat as f64 * beat_duration_ms) as i64;
                let mins = ms / 60000;
                let secs = (ms % 60000) as f64 / 1000.0;
                let syl_ts = format!(" <{:02}:{:05.2}>{}", mins, secs, text);

                if current_start_ms.is_none() {
                    current_start_ms = Some(ms);
                    current_elrc_line = format!("[{:02}:{:05.2}]", mins, secs);
                }

                current_elrc_line.push_str(&syl_ts);
                current_line_text.push_str(&text);
            }
        } else if (trimmed.starts_with('-') || trimmed.starts_with('E'))
            && current_start_ms.is_some()
        {
            if !current_line_text.trim().is_empty() {
                elrc_buf.push_str(&current_elrc_line);
                elrc_buf.push('\n');

                lines.push(LyricsLineDomain {
                    start_time_ms: current_start_ms.unwrap(),
                    words: current_line_text.trim().to_string(),
                    end_time_ms: None,
                });
            }
            current_elrc_line.clear();
            current_line_text.clear();
            current_start_ms = None;
        }
    }

    (lines, elrc_buf)
}

/// Case-insensitive search for an ASCII `needle` in `haystack`, returning a
/// byte offset guaranteed to be a char boundary of `haystack` itself. Local
/// copy of `syncify_core_domain::metadata::find_ascii_case_insensitive` (this
/// crate does not depend on core-domain); see that fn for the rationale.
fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    debug_assert!(needle.is_ascii(), "needle must be ASCII");
    if needle.is_empty() {
        return Some(0);
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.len() > hb.len() {
        return None;
    }
    (0..=hb.len() - nb.len()).find(|&i| hb[i..i + nb.len()].eq_ignore_ascii_case(nb))
}

/// Simplify track name by stripping metadata patterns
pub fn simplify_track_name(track: &str) -> String {
    let mut simplified = track.to_string();

    let patterns = [
        " - Remastered",
        " - Remaster",
        " - Deluxe Edition",
        " - Live",
        " (Remastered",
        " (Remaster",
        " (Deluxe",
        " (Live",
        " [Remastered",
        " [Deluxe",
        " [Live",
    ];

    for pattern in patterns {
        if let Some(pos) = simplified.find(pattern) {
            simplified = simplified[..pos].to_string();
        }
    }

    for pattern in [" (feat.", " (ft.", " feat.", " ft."] {
        // Buscar sobre `simplified` (no sobre un to_lowercase()): ese lowercase
        // puede cambiar la longitud en bytes (U+212A, U+0130) y el índice de la
        // copia panicaría al cortar el original.
        if let Some(pos) = find_ascii_case_insensitive(&simplified, pattern) {
            simplified = simplified[..pos].to_string();
        }
    }

    let trimmed = simplified.trim();
    trimmed
        .trim_matches(|c: char| c == '?' || c == '!' || c == '_' || c == '.' || c == ':')
        .trim()
        .to_string()
}

/// Preserve word-level timestamps exact byte-for-byte
pub fn preserve_word_timestamps_exact(elrc_input: &str) -> String {
    elrc_input.to_string()
}

/// Validate timestamps for monotonic non-decreasing order and validity
pub fn validate_lyrics_timestamps(lines: &[LyricsLineDomain]) -> bool {
    if lines.is_empty() {
        return false;
    }
    let mut prev_time = -1i64;
    for line in lines {
        if line.start_time_ms < 0 {
            return false;
        }
        if line.start_time_ms < prev_time {
            return false; // Non-monotonic timestamp
        }
        if let Some(end) = line.end_time_ms {
            if end < line.start_time_ms {
                return false; // End time before start time
            }
        }
        prev_time = line.start_time_ms;
    }
    true
}

/// Deduplicate consecutive identical lines or timestamps
pub fn deduplicate_lines(lines: Vec<LyricsLineDomain>) -> Vec<LyricsLineDomain> {
    let mut deduped: Vec<LyricsLineDomain> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(last) = deduped.last() {
            if last.start_time_ms == line.start_time_ms && last.words == line.words {
                continue; // Skip duplicate timestamp and text
            }
        }
        deduped.push(line);
    }
    deduped
}

/// Calculate confidence score based on resolution status, tier, and lines
pub fn calculate_confidence_score(
    status: &ResolutionStatus,
    sync_type: &LyricsSyncType,
    line_count: usize,
    duration_diff_sec: Option<f64>,
) -> f32 {
    if *status != ResolutionStatus::Resolved {
        return 0.0f32;
    }
    let base_score: f32 = match sync_type {
        LyricsSyncType::KaraokeWordSynced => 0.98f32,
        LyricsSyncType::LineSynced => 0.88f32,
        LyricsSyncType::Plain => 0.70f32,
        LyricsSyncType::Instrumental => 0.95f32,
        LyricsSyncType::None => 0.0f32,
    };

    let line_factor: f32 = if line_count >= 10 {
        1.0f32
    } else if line_count > 0 {
        0.85f32
    } else {
        0.70f32
    };

    let dur_penalty: f32 = if let Some(diff) = duration_diff_sec {
        if diff <= 1.0 {
            0.0f32
        } else if diff <= 3.0 {
            0.05f32
        } else {
            0.20f32
        }
    } else {
        0.0f32
    };

    let score: f32 = (base_score * line_factor) - dur_penalty;
    score.clamp(0.0f32, 1.0f32)
}

/// Palabras funcionales del inglés que bastan para afirmar que un texto lo es.
const ENGLISH_EVIDENCE_WORDS: &[&str] = &[
    "the", "and", "you", "i", "to", "me", "my", "your", "it", "in", "is", "of", "that", "we",
    "for", "on", "with", "this", "all", "be", "are", "was", "not", "just", "can", "like", "love",
    "oh", "baby", "don't", "i'm", "it's", "got", "when", "they", "she", "he", "but", "so",
];

/// Cuántas palabras de [`ENGLISH_EVIDENCE_WORDS`] hacen falta para dar «en».
const ENGLISH_EVIDENCE_MIN_HITS: usize = 3;

/// Palabras funcionales o vocabulario frecuente del español que no comparten los
/// idiomas vecinos. Un solo acento no entra aquí: `ó` es español, polaco y portugués.
const SPANISH_EVIDENCE_WORDS: &[&str] = &[
    "quiero",
    "corazón",
    "lágrimas",
    "lagrimas",
    "escapan",
    "despacito",
    "cuando",
    "porque",
    "contigo",
    "mirada",
    "beso",
    "alma",
    "cielo",
    "fuego",
    "locura",
    "bailar",
    "respirar",
    "cuello",
    "noche",
    "siempre",
    "amor",
    "vida",
];

/// Alemán: artículos, pronombres y vocabulario que no aparece en inglés.
const GERMAN_EVIDENCE_WORDS: &[&str] = &[
    "und", "nicht", "ich", "wir", "mich", "dich", "nichts", "gefragt", "liebe", "habe", "haben",
    "bist", "mein", "dein", "herz", "welt", "zeit", "leben", "nacht",
];

/// Francés: palabras funcionales y vocabulario estable.
const FRENCH_EVIDENCE_WORDS: &[&str] = &[
    "les", "des", "pour", "dans", "avec", "rien", "regrette", "amour", "tout", "mais", "nous",
    "vous", "elle", "quand", "toujours", "jamais", "cœur", "nuit", "vie", "monde",
];

/// Polaco: palabras funcionales que no coinciden con los otros idiomas de la lista.
const POLISH_EVIDENCE_WORDS: &[&str] = &[
    "jest", "się", "jak", "dla", "tego", "mnie", "ciebie", "przez", "tylko", "moja", "twoja",
    "serce", "noc", "życie", "zawsze", "nigdy",
];

/// Proporción de letras que cumplen `predicate` sobre el total de letras.
fn script_share(text: &str, predicate: impl Fn(char) -> bool) -> f32 {
    let mut total = 0usize;
    let mut hits = 0usize;
    for character in text.chars().filter(|character| character.is_alphabetic()) {
        total += 1;
        if predicate(character) {
            hits += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        hits as f32 / total as f32
    }
}

/// Como [`detect_language_heuristic`], pero sin su inglés por defecto y sin
/// dejarse engañar por una cabecera localizada: una canción real usa su
/// escritura en casi todas las letras, un título o un nombre de artista en otra
/// escritura ocupa una línea. `None` = no se sabe.
///
/// #875: la versión anterior devolvía `zh` por un solo ideograma y `pl` por una
/// `ó` compartida con el español; 61 pistas inglesas con cabecera china y 8
/// españolas con `ó` habrían quedado mal etiquetadas.
pub fn detect_language_confident(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    if script_share(trimmed, |c| matches!(c, '\u{3040}'..='\u{30FF}')) >= 0.05 {
        return Some("ja".to_string());
    }
    if script_share(trimmed, |c| matches!(c, '\u{AC00}'..='\u{D7AF}')) >= 0.20 {
        return Some("ko".to_string());
    }
    if script_share(
        trimmed,
        |c| matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}'),
    ) >= 0.20
    {
        return Some("zh".to_string());
    }
    if script_share(trimmed, |c| matches!(c, '\u{0400}'..='\u{04FF}')) >= 0.20 {
        // Ucraniano y búlgaro comparten alfabeto; solo sus letras propias deciden.
        if trimmed
            .chars()
            .any(|c| matches!(c, 'і' | 'ї' | 'є' | 'ґ' | 'І' | 'Ї' | 'Є' | 'Ґ'))
        {
            return Some("uk".to_string());
        }
        return Some("ru".to_string());
    }
    if script_share(trimmed, |c| matches!(c, '\u{0370}'..='\u{03FF}')) >= 0.20 {
        return Some("el".to_string());
    }

    // Letras que el idioma no comparte con sus vecinos: no hay ambigüedad.
    if trimmed.chars().any(|c| {
        matches!(
            c,
            'ł' | 'Ł'
                | 'ą'
                | 'Ą'
                | 'ę'
                | 'Ę'
                | 'ś'
                | 'Ś'
                | 'ź'
                | 'Ź'
                | 'ż'
                | 'Ż'
                | 'ć'
                | 'Ć'
                | 'ń'
                | 'Ń'
        )
    }) {
        return Some("pl".to_string());
    }
    if trimmed.chars().any(|c| matches!(c, 'ñ' | 'Ñ' | '¿' | '¡')) {
        return Some("es".to_string());
    }
    if trimmed.chars().any(|c| matches!(c, 'ß' | 'ẞ')) {
        return Some("de".to_string());
    }

    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect();
    let hits = |list: &[&str]| words.iter().filter(|word| list.contains(word)).count();
    let mut scores = [
        ("en", hits(ENGLISH_EVIDENCE_WORDS)),
        ("es", hits(SPANISH_EVIDENCE_WORDS)),
        ("de", hits(GERMAN_EVIDENCE_WORDS)),
        ("fr", hits(FRENCH_EVIDENCE_WORDS)),
        ("pl", hits(POLISH_EVIDENCE_WORDS)),
    ];
    scores.sort_by_key(|score| std::cmp::Reverse(score.1));
    let (language, best) = scores[0];
    let second = scores[1].1;
    // El inglés exige tres aciertos: muchas de sus palabras aparecen en letras
    // de otros idiomas. El resto necesita dos y ganar sin empate.
    let minimum = if language == "en" {
        ENGLISH_EVIDENCE_MIN_HITS
    } else {
        2
    };
    (best >= minimum && best > second).then(|| language.to_string())
}

/// Heuristic language detection (detects CJK, Polish, Spanish, German, French, English default)
pub fn detect_language_heuristic(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }

    // Check CJK characters
    let has_cjk = text.chars().any(|c| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c) // CJK Unified Ideographs
            || ('\u{3040}'..='\u{309F}').contains(&c) // Hiragana
            || ('\u{30A0}'..='\u{30FF}').contains(&c) // Katakana
            || ('\u{AC00}'..='\u{D7AF}').contains(&c) // Hangul
    });
    if has_cjk {
        if text.chars().any(|c| {
            ('\u{3040}'..='\u{309F}').contains(&c) || ('\u{30A0}'..='\u{30FF}').contains(&c)
        }) {
            return Some("ja".to_string());
        }
        if text.chars().any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c)) {
            return Some("ko".to_string());
        }
        return Some("zh".to_string());
    }

    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();

    // Polish specific diacritics and common words
    let polish_chars = ['ą', 'ć', 'ę', 'ł', 'ń', 'ó', 'ś', 'ź', 'ż'];
    let polish_words = [
        "jest", "się", "nie", "jak", "dla", "tego", "mnie", "ciebie", "przez", "tylko",
    ];
    if text
        .chars()
        .any(|c| polish_chars.contains(&c.to_ascii_lowercase()))
        || words.iter().any(|w| polish_words.contains(w))
    {
        return Some("pl".to_string());
    }

    // Spanish specific markers and common words
    let spanish_chars = ['ñ', 'á', 'í', 'ú', '¡', '¿'];
    let spanish_words = [
        "quiero",
        "corazón",
        "cuando",
        "porque",
        "para",
        "amor",
        "vida",
        "tiempo",
        "noche",
        "despacito",
        "ella",
        "siempre",
    ];
    if text
        .chars()
        .any(|c| spanish_chars.contains(&c.to_ascii_lowercase()))
        || words.iter().any(|w| spanish_words.contains(w))
    {
        return Some("es".to_string());
    }

    // German umlauts/eszett and common words
    let german_chars = ['ä', 'ö', 'ü', 'ß'];
    let german_words = [
        "und", "nicht", "ich", "du", "wir", "mich", "dich", "hab", "nichts", "gefragt", "liebe",
    ];
    if text
        .chars()
        .any(|c| german_chars.contains(&c.to_ascii_lowercase()))
        || words.iter().any(|w| german_words.contains(w))
    {
        return Some("de".to_string());
    }

    // French accents and common words
    let french_chars = ['à', 'â', 'ç', 'è', 'é', 'ê', 'ë', 'î', 'ï', 'ô', 'ù', 'û'];
    let french_words = [
        "les", "des", "pour", "dans", "avec", "rien", "regrette", "amour", "tout",
    ];
    if text
        .chars()
        .any(|c| french_chars.contains(&c.to_ascii_lowercase()))
        || words.iter().any(|w| french_words.contains(w))
    {
        return Some("fr".to_string());
    }

    Some("en".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifting_moves_line_and_word_times_and_nothing_else() {
        let lrc = "[ar:Someone]\n[length:03:20]\n[00:05.00]One <00:05.500>two\n\
                   [01:00.10][02:00.10]Chorus\n[00:01.00]Intro\n[10:00]Plain [x] 3:20";
        assert_eq!(
            shift_lrc_timestamps(lrc, -3_350),
            "[ar:Someone]\n[length:03:20]\n[00:01.65]One <00:02.150>two\n\
             [00:56.75][01:56.75]Chorus\n[00:00.00]Intro\n[09:57]Plain [x] 3:20"
        );
        assert_eq!(shift_lrc_timestamps(lrc, 0), lrc);
        assert_eq!(shift_lrc_timestamps("[00:59.90]a", 200), "[01:00.10]a");
    }

    #[test]
    fn test_simplify_track_name_is_utf8_safe_when_lowercase_shifts_length() {
        // Regresión: el índice venía de to_lowercase() (U+212A cambia de
        // longitud al lowercasear) y se aplicaba sobre el original →
        // "byte index 1 is not a char boundary".
        assert_eq!(simplify_track_name("\u{212A} (feat. X"), "\u{212A}");
        assert_eq!(simplify_track_name("\u{212A} (FEAT. X"), "\u{212A}");
        assert_eq!(simplify_track_name("Song (feat. Bob"), "Song");
        assert_eq!(simplify_track_name("Song (FT. Bob"), "Song");
    }

    #[test]
    fn test_timestamp_validation_valid_and_invalid() {
        let valid = vec![
            LyricsLineDomain {
                start_time_ms: 1000,
                words: "Line 1".to_string(),
                end_time_ms: Some(2000),
            },
            LyricsLineDomain {
                start_time_ms: 2500,
                words: "Line 2".to_string(),
                end_time_ms: Some(4000),
            },
            LyricsLineDomain {
                start_time_ms: 4500,
                words: "Line 3".to_string(),
                end_time_ms: None,
            },
        ];
        assert!(validate_lyrics_timestamps(&valid));

        let non_monotonic = vec![
            LyricsLineDomain {
                start_time_ms: 2500,
                words: "Line 2".to_string(),
                end_time_ms: None,
            },
            LyricsLineDomain {
                start_time_ms: 1000,
                words: "Line 1".to_string(),
                end_time_ms: None,
            },
        ];
        assert!(!validate_lyrics_timestamps(&non_monotonic));

        let negative_time = vec![LyricsLineDomain {
            start_time_ms: -500,
            words: "Bad".to_string(),
            end_time_ms: None,
        }];
        assert!(!validate_lyrics_timestamps(&negative_time));

        let end_before_start = vec![LyricsLineDomain {
            start_time_ms: 5000,
            words: "Bad".to_string(),
            end_time_ms: Some(4000),
        }];
        assert!(!validate_lyrics_timestamps(&end_before_start));
    }

    #[test]
    fn test_deduplication_of_consecutive_lines() {
        let raw = vec![
            LyricsLineDomain {
                start_time_ms: 1000,
                words: "Echo".to_string(),
                end_time_ms: None,
            },
            LyricsLineDomain {
                start_time_ms: 1000,
                words: "Echo".to_string(),
                end_time_ms: None,
            },
            LyricsLineDomain {
                start_time_ms: 2000,
                words: "Next".to_string(),
                end_time_ms: None,
            },
            // Duplicado NO consecutivo: debe conservarse.
            LyricsLineDomain {
                start_time_ms: 3000,
                words: "Echo".to_string(),
                end_time_ms: None,
            },
        ];
        let deduped = deduplicate_lines(raw);
        assert_eq!(deduped.len(), 3, "solo se deduplica lo consecutivo");
        assert_eq!(deduped[0].start_time_ms, 1000);
        assert_eq!(deduped[1].start_time_ms, 2000);
        assert_eq!(deduped[2].start_time_ms, 3000);
        assert_eq!(deduped[2].words, "Echo");
    }

    #[test]
    fn deduplication_requires_both_timestamp_and_text_to_match() {
        let line = |start_time_ms, words: &str| LyricsLineDomain {
            start_time_ms,
            words: words.to_string(),
            end_time_ms: None,
        };
        let deduped = deduplicate_lines(vec![
            line(1000, "Echo"),
            line(1000, "Other"), // same time, different text: kept
            line(2000, "Other"), // different time, same text: kept
        ]);
        assert_eq!(deduped.len(), 3);
        assert_eq!(deduped[1].words, "Other");
        assert_eq!(deduped[2].start_time_ms, 2000);
    }

    #[test]
    fn test_tag_contract_synced_vs_plain() {
        let elrc = "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you";
        let res_karaoke = LyricsResolution::new_resolved(
            "Apple Music TTML",
            "ttml",
            LyricsSyncType::KaraokeWordSynced,
            Some(elrc.to_string()),
            None,
            vec![],
            false,
            "apple_api",
        );

        let contract_k = res_karaoke.to_tag_contract();
        assert_eq!(contract_k.lyrics, Some(elrc.to_string()));
        assert_eq!(contract_k.unsynced_lyrics, Some("I wish you".to_string()));
        assert_eq!(contract_k.source, Some("Apple Music TTML".to_string()));
        assert_eq!(contract_k.sidecar_lrc, Some(elrc.to_string()));
        assert_eq!(contract_k.vorbis_tags.len(), 3);

        let res_plain = LyricsResolution::new_resolved(
            "Musixmatch Plain",
            "plain",
            LyricsSyncType::Plain,
            None,
            Some("Plain lyrics text".to_string()),
            vec![],
            false,
            "musixmatch",
        );

        let contract_p = res_plain.to_tag_contract();
        assert_eq!(
            contract_p.lyrics, None,
            "Plain lyrics must NOT populate LYRICS sync tag"
        );
        assert_eq!(
            contract_p.unsynced_lyrics,
            Some("Plain lyrics text".to_string())
        );
        assert_eq!(contract_p.source, Some("Musixmatch Plain".to_string()));
        assert_eq!(
            contract_p.sidecar_lrc, None,
            "Sidecar LRC must NOT be created for plain lyrics"
        );
    }

    #[test]
    fn test_tag_contract_cleans_only_unsynced_boundary_copy() {
        let raw = "[ti:Song]\n[ar:Artist]\n[00:10.00]First line\n[00:20.00]- Keep this verse";
        let resolution = LyricsResolution::new_resolved(
            "Provider",
            "lrc",
            LyricsSyncType::LineSynced,
            Some(raw.to_string()),
            None,
            vec![],
            false,
            "provider",
        );
        let tags = resolution.to_tag_contract();
        assert_eq!(tags.lyrics.as_deref(), Some(raw));
        assert_eq!(tags.sidecar_lrc.as_deref(), Some(raw));
        assert_eq!(
            tags.unsynced_lyrics.as_deref(),
            Some("First line\n- Keep this verse")
        );
        assert_eq!(
            tags.vorbis_tags
                .iter()
                .find(|(key, _)| key == "UNSYNCEDLYRICS")
                .map(|(_, value)| value.as_str()),
            Some("First line\n- Keep this verse")
        );

        let plain = LyricsResolution::new_resolved(
            "Provider",
            "plain",
            LyricsSyncType::Plain,
            None,
            Some(
                "Provided to YouTube by Label\n作词：Composer\n\nTitle\n\nFirst verse".to_string(),
            ),
            vec![],
            false,
            "provider",
        );
        let tags = plain.to_tag_contract();
        assert_eq!(tags.lyrics, None);
        assert_eq!(tags.sidecar_lrc, None);
        assert_eq!(
            tags.unsynced_lyrics.as_deref(),
            Some("Title\n\nFirst verse")
        );
    }

    #[test]
    fn test_language_detection() {
        assert_eq!(
            detect_language_heuristic("Hello world, this is a song"),
            Some("en".to_string())
        );
        assert_eq!(
            detect_language_heuristic("Nie płacz Ewka, bo tu miejsca brak"),
            Some("pl".to_string())
        );
        assert_eq!(
            detect_language_heuristic("Despacito, quiero respirar tu cuello despacito"),
            Some("es".to_string())
        );
        assert_eq!(
            detect_language_heuristic("Du hast mich gefragt und ich hab nichts gesagt"),
            Some("de".to_string())
        );
        assert_eq!(
            detect_language_heuristic("Non, je ne regrette rien"),
            Some("fr".to_string())
        );
        assert_eq!(
            detect_language_heuristic("我和你心连心 同住地球村"),
            Some("zh".to_string())
        );
    }
}

// ---------------------------------------------------------------------------
// LY-02 — boundary cleanup of lyrics payload headers.
//
// Declared at the END of the file on purpose: adding it at the top would shift
// every line number cited by `docs/historico/PLAN-Correccion-168.md`, `docs/auditoria/`
// and the test comments inside this file.
pub mod header;

pub use header::{
    clean_lyrics_header, strip_lyrics_header, strip_lyrics_header_with, AmbiguousHeaderLine,
    HeaderCleanOptions, HeaderCleanReport, HeaderLineReason, RemovedHeaderLine,
};

// ---------------------------------------------------------------------------
// LY02 (#183) — sequential resolution selection with improvement.
//
// Declared at the END of the file for the same reason as `header`: adding it at
// the top would shift every line number cited by `docs/auditoria/` and tests.
/// Lectura de palabras tapadas y su restauración desde otra Fuente.
pub mod censorship;
/// Saneado único de una letra, nueva o guardada.
pub mod cleanup;
/// Porcentaje de coincidencia entre la pista y el resultado de una Fuente.
pub mod matching;
/// Fin de línea y pausas instrumentales del LRC mejorado.
pub mod pauses;
/// Karaoke e instrumentales: qué letra le corresponde a cada grabación.
pub mod recording;
pub mod selection;
/// Cabeceras de la letra sincronizada, conociendo la pista.
pub mod song_header;
mod text;
pub mod vocals;

pub use censorship::{censored_word_count, restore_censored_words, wording, Wording};
pub use cleanup::{
    clean_lyrics_text, decode_html_entities, fits_the_audio, last_line_start_ms, repair_word_times,
    without_word_times, WordTimeCheck,
};
pub use matching::{
    match_percent, MatchedTrack, EXACT_MATCH_PERCENT, MIN_MATCH_PERCENT, TRUSTED_MATCH_PERCENT,
};
pub use pauses::{close_lines_and_mark_pauses, INSTRUMENTAL_PAUSE_MS, INSTRUMENTAL_PAUSE_TEXT};
pub use recording::{
    karaoke_timings_apply, lyrics_query, lyrics_title, LyricsQuery, RecordingKind,
};
pub use selection::{
    native_candidate_wins, SelectionOutcome, SequentialSelection, SourceOutcome, SyncLevel,
};
pub use song_header::{is_no_lyrics_notice, song_header_lines, strip_song_header};
pub use vocals::{
    shift_ttml_timestamps, ttml_to_lrc, LyricsCredit, VocalAgent, VocalLine, VocalLyrics, VocalWord,
};

/// Robustez de los parsers de letras (LRC, TTML y UltraStar) ante texto externo
/// arbitrario. Corpus acotado y sembrado: mismo barrido en cada ejecución.
#[cfg(test)]
mod syllable_level_tests {
    use super::*;

    fn karaoke(format: &str) -> LyricsResolution {
        let mut resolution = LyricsResolution::new_resolved(
            "LyricsPlus",
            "lyricsplus",
            LyricsSyncType::KaraokeWordSynced,
            Some("[00:01.00]<00:01.00>es<00:01.30>press<00:01.60>o".to_string()),
            None,
            Vec::new(),
            false,
            "lyricsplus",
        );
        resolution.format = format.to_string();
        resolution
    }

    #[test]
    fn stored_sync_level_distinguishes_syllable_from_word_karaoke() {
        assert_eq!(
            karaoke(KARAOKE_SYLLABLE_SYNC_FORMAT).stored_sync_level(),
            "syllable"
        );
        assert_eq!(karaoke("KARAOKE_WORD_SYNCED").stored_sync_level(), "word");
        assert_eq!(karaoke("KaraokeWordSynced").stored_sync_level(), "word");
    }

    #[test]
    fn stored_sync_level_ignores_the_syllable_mark_outside_karaoke() {
        let mut line = karaoke(KARAOKE_SYLLABLE_SYNC_FORMAT);
        line.sync_type = LyricsSyncType::LineSynced;
        assert_eq!(line.stored_sync_level(), "line");
        line.sync_type = LyricsSyncType::Plain;
        assert_eq!(line.stored_sync_level(), "none");
    }
}

#[cfg(test)]
mod hostile_input_tests {
    use super::*;
    use crate::hostile_input::strings;

    const HOSTILE: &[&str] = &[
        "",
        "[",
        "]",
        "[:]",
        "[00:00]",
        "[00:00.00]",
        "[01:23.45]Hello",
        "[01:23.45]<01:23.50>He<01:23.60>llo",
        "[offset:100]",
        "[ar:Artist]\n[ti:Title]\n[00:01.00]hola",
        "<p begin=\"00:01.00\">hola</p>",
        "<tt><p begin=\"1:02.5\"><span begin=\"1:02.6\">a</span></p></tt>",
        "<p begin=\"x\"><span begin=\"y\">z",
        "<p ",
        "<span begin=\"",
        "#BPM:120\n: 4 4 100 Hola\n- 10\nE",
        "#BPM:0\n: 1 1 1 a\n- 0\n",
        "#BPM:inf\n: 1 1 1 a\n- 0\n",
        ": 1 1 1\n: 2 2 2 b\n- 5\n",
        "\r\n\r\n",
        "\0\0",
        "é𝄞表🎵",
        "\u{200F}\u{202E}",
    ];

    fn corpus() -> Vec<String> {
        // #701: minutos enormes desbordan i64 en `parse_lrc_line` /
        // `parse_time_str_to_ms` (pánico con overflow checks). No se incluyen
        // aquí hasta que se decida el contrato; la entrada mínima está en el issue.
        let mut all: Vec<String> = HOSTILE.iter().map(|s| (*s).to_string()).collect();
        all.extend(strings(256, 64));
        all
    }

    #[test]
    fn lrc_line_parser_is_total() {
        for raw in corpus() {
            if let Some(line) = parse_lrc_line(&raw) {
                assert_eq!(strip_lrc_timestamps(&line.words), line.words);
                assert!(line.end_time_ms.is_none());
            }
        }
    }

    #[test]
    fn time_parsers_are_total_at_the_numeric_extremes() {
        for raw in corpus() {
            let _ = parse_time_str_to_ms(&raw);
        }
        for ms in [i64::MIN, i64::MAX, 0, -1] {
            let stamp = ms_to_lrc_timestamp(ms);
            assert!(stamp.starts_with('[') && stamp.ends_with(']'), "{stamp}");
        }
    }

    #[test]
    fn ttml_parser_keeps_its_output_shape() {
        for raw in corpus() {
            let out = parse_ttml_to_elrc(&raw);
            if out != raw {
                for line in out.lines() {
                    assert!(
                        line.starts_with('[') && line.contains('<'),
                        "línea ELRC mal formada: {line:?} (de {raw:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn ultrastar_parser_output_is_consistent() {
        for raw in corpus() {
            let (lines, elrc) = parse_ultrastar_to_elrc(&raw);
            for line in &lines {
                assert_eq!(line.words, line.words.trim());
                assert!(!line.words.is_empty());
            }
            for line in elrc.lines() {
                assert!(line.starts_with('['), "línea ELRC sin timestamp: {line:?}");
            }
        }
    }

    #[test]
    fn remaining_lyrics_helpers_are_total() {
        for raw in corpus() {
            let _ = detect_sync_type(Some(&raw), Some(&raw), false);
            let _ = detect_sync_type(None, Some(&raw), true);
            let _ = simplify_track_name(&raw);
            let _ = detect_language_heuristic(&raw);

            let score = calculate_confidence_score(
                &ResolutionStatus::Resolved,
                &LyricsSyncType::LineSynced,
                raw.len(),
                Some(f64::NAN),
            );
            assert!(score.is_finite(), "score no finito para {raw:?}: {score}");
            assert!(
                (0.0..=1.0).contains(&score),
                "score fuera de rango: {score}"
            );
        }
    }
}

#[cfg(test)]
mod mutation_regressions {
    use super::*;
    // ---- contrato de los constructores y accesores de LyricsResolution ----

    #[test]
    fn resolution_accessors_expose_what_the_constructors_set() {
        let resolved = LyricsResolution::new_resolved(
            "Provider",
            "strategy",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]A".to_string()),
            Some("A".to_string()),
            vec![LyricsLineDomain {
                start_time_ms: 1000,
                words: "A".to_string(),
                end_time_ms: Some(1500),
            }],
            false,
            "provenance",
        );
        assert_eq!(resolved.status, ResolutionStatus::Resolved);
        assert_eq!(resolved.format, "LineSynced");
        assert_eq!(resolved.rejection_reason(), None);

        let unavailable = LyricsResolution::new_source_unavailable("P", "s", "boom");
        assert_eq!(unavailable.status, ResolutionStatus::SourceUnavailable);
        assert_eq!(unavailable.rejection_reason(), Some("boom"));

        let auth = LyricsResolution::new_requires_auth("P", "s", "token");
        assert_eq!(auth.status, ResolutionStatus::RequiresAuth);
        assert_eq!(auth.rejection_reason(), Some("token"));
    }

    #[test]
    fn language_prefers_plain_text_and_falls_back_to_synced() {
        let mut res = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::Plain,
            None,
            Some("hello world".to_string()),
            vec![],
            false,
            "p",
        );
        assert_eq!(res.language(), Some("en".to_string()));

        res.plain_text = None;
        res.synced_content = Some("[00:01.00]bonjour les amis".to_string());
        assert_eq!(res.language(), Some("fr".to_string()));

        // #705: un plain_text en blanco se trata como ausente; ver
        // `language_falls_back_to_synced_when_plain_text_is_blank`.
    }

    #[test]
    fn language_falls_back_to_synced_when_plain_text_is_blank() {
        // #705: un plain_text en blanco no oculta las letras sincronizadas.
        let mut res = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]bonjour les amis".to_string()),
            Some("   ".to_string()),
            vec![],
            false,
            "p",
        );
        assert_eq!(res.language(), Some("fr".to_string()));

        // Ambos en blanco siguen sin idioma.
        res.synced_content = Some(" \t\n".to_string());
        assert_eq!(res.language(), None);

        // La precedencia no cambia cuando plain_text tiene contenido.
        res.plain_text = Some("hello world".to_string());
        res.synced_content = Some("[00:01.00]bonjour les amis".to_string());
        assert_eq!(res.language(), Some("en".to_string()));
    }

    // ---- contrato de tags: puertas por estado, sidecar y origen ----

    #[test]
    fn tag_contract_gates_on_status_and_instrumental() {
        let mut res = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]A".to_string()),
            Some("A".to_string()),
            vec![],
            false,
            "p",
        );
        res.status = ResolutionStatus::NotFound;
        let tags = res.to_tag_contract();
        assert!(tags.lyrics.is_none());
        assert!(tags.unsynced_lyrics.is_none());
        assert!(tags.source.is_none());
        assert!(tags.sidecar_lrc.is_none());
        assert!(tags.vorbis_tags.is_empty());

        res.status = ResolutionStatus::Resolved;
        res.is_instrumental = true;
        let tags = res.to_tag_contract();
        assert!(tags.lyrics.is_none());
        assert!(tags.sidecar_lrc.is_none());
        assert!(tags.vorbis_tags.is_empty());
    }

    #[test]
    fn tag_contract_builds_lyrics_from_lines_when_synced_content_is_absent() {
        let res = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::LineSynced,
            None,
            None,
            vec![
                LyricsLineDomain {
                    start_time_ms: 1000,
                    words: "One".to_string(),
                    end_time_ms: None,
                },
                LyricsLineDomain {
                    start_time_ms: 61000,
                    words: "Two".to_string(),
                    end_time_ms: None,
                },
            ],
            false,
            "p",
        );
        let tags = res.to_tag_contract();
        assert_eq!(
            tags.lyrics.as_deref(),
            Some("[00:01.00]One\n[01:01.00]Two\n")
        );
        assert_eq!(tags.sidecar_lrc, tags.lyrics);
    }

    #[test]
    fn tag_contract_ignores_lines_for_plain_sync_type() {
        let res = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::Plain,
            None,
            Some("plain".to_string()),
            vec![LyricsLineDomain {
                start_time_ms: 1000,
                words: "One".to_string(),
                end_time_ms: None,
            }],
            false,
            "p",
        );
        let tags = res.to_tag_contract();
        assert!(tags.lyrics.is_none());
        assert!(tags.sidecar_lrc.is_none());
        assert_eq!(tags.unsynced_lyrics.as_deref(), Some("plain"));
    }

    #[test]
    fn tag_contract_skips_blank_payloads_and_the_none_provider() {
        let res = LyricsResolution::new_resolved(
            "None",
            "s",
            LyricsSyncType::LineSynced,
            Some("   ".to_string()),
            Some("  ".to_string()),
            vec![],
            false,
            "p",
        );
        let tags = res.to_tag_contract();
        assert!(tags.lyrics.is_none());
        assert!(tags.unsynced_lyrics.is_none());
        assert!(tags.source.is_none());
        assert!(tags.sidecar_lrc.is_none());
        assert!(tags.vorbis_tags.is_empty());
    }

    #[test]
    fn sidecar_lrc_is_generated_only_for_synced_types() {
        let line_synced = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]A".to_string()),
            None,
            vec![],
            false,
            "p",
        );
        assert_eq!(
            line_synced.generate_sidecar_lrc().as_deref(),
            Some("[00:01.00]A")
        );

        let plain = LyricsResolution::new_resolved(
            "P",
            "s",
            LyricsSyncType::Plain,
            None,
            Some("A".to_string()),
            vec![],
            false,
            "p",
        );
        assert_eq!(plain.generate_sidecar_lrc(), None);
    }

    // ---- detección de tipo de sincronización ----

    #[test]
    fn detect_sync_type_requires_both_timestamp_delimiters() {
        assert_eq!(
            detect_sync_type(Some("<00:01.00partial"), None, false),
            LyricsSyncType::None
        );
        assert_eq!(
            detect_sync_type(Some("[00:01.00partial"), None, false),
            LyricsSyncType::None
        );
        assert_eq!(
            detect_sync_type(Some("[00:01.00] <00:01.00>A"), None, false),
            LyricsSyncType::KaraokeWordSynced
        );
        assert_eq!(
            detect_sync_type(Some("[00:01.00]A"), None, false),
            LyricsSyncType::LineSynced
        );
        assert_eq!(
            detect_sync_type(None, Some("   "), false),
            LyricsSyncType::None
        );
        assert_eq!(
            detect_sync_type(Some("[00:01.00]A"), Some("plain"), true),
            LyricsSyncType::Instrumental
        );
    }

    // ---- parsers LRC/TTML/UltraStar con valores dorados ----

    #[test]
    fn parse_lrc_line_reads_minutes_seconds_and_strips_word_timestamps() {
        let parsed = parse_lrc_line("[01:23.45]Hello world").expect("line");
        assert_eq!(parsed.start_time_ms, 83450);
        assert_eq!(parsed.words, "Hello world");
        assert_eq!(parsed.end_time_ms, None);

        let karaoke = parse_lrc_line("[00:10.00] <00:10.00>I <00:10.50>wish").expect("line");
        assert_eq!(karaoke.start_time_ms, 10000);
        assert_eq!(karaoke.words, "I wish");

        assert!(parse_lrc_line("no bracket").is_none());
        assert!(parse_lrc_line("[bad]text").is_none());
        assert!(parse_lrc_line("[1:2:3]text").is_none());
    }

    #[test]
    fn ms_to_lrc_timestamp_formats_minutes_and_hundredths() {
        assert_eq!(ms_to_lrc_timestamp(0), "[00:00.00]");
        assert_eq!(ms_to_lrc_timestamp(1000), "[00:01.00]");
        assert_eq!(ms_to_lrc_timestamp(61000), "[01:01.00]");
        assert_eq!(ms_to_lrc_timestamp(83450), "[01:23.45]");
    }

    #[test]
    fn parse_time_str_to_ms_accepts_two_and_three_part_forms() {
        assert_eq!(parse_time_str_to_ms("01:23.45"), Some(83450));
        assert_eq!(parse_time_str_to_ms("00:01:23.45"), Some(83450));
        assert_eq!(parse_time_str_to_ms("12:34"), Some(754000));
        assert_eq!(parse_time_str_to_ms("bad"), None);
        assert_eq!(parse_time_str_to_ms("01:bad"), None);
        assert_eq!(parse_time_str_to_ms("01:23:bad"), None);
    }

    #[test]
    fn parse_time_parsers_saturate_on_huge_minutes() {
        // #701: minutos enormes desbordaban i64 (pánico con overflow checks en
        // dev/test y vuelta silenciosa en release). El contrato es saturar.
        let line = parse_lrc_line("[9223372036854775807:00.00]x").expect("line");
        assert_eq!(line.start_time_ms, i64::MAX);
        let line = parse_lrc_line("[153722867280912931:00.00]x").expect("line");
        assert_eq!(line.start_time_ms, i64::MAX);

        assert_eq!(
            parse_time_str_to_ms("9223372036854775807:00.00"),
            Some(i64::MAX)
        );
        assert_eq!(
            parse_time_str_to_ms("00:9223372036854775807:00.00"),
            Some(i64::MAX)
        );
    }

    #[test]
    fn parse_ttml_to_elrc_emits_exact_enhanced_lrc() {
        assert_eq!(
            parse_ttml_to_elrc(crate::fixtures::FIXTURE_APPLE_TTML_XML),
            "[00:10.00]<00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could\n"
        );
        assert_eq!(
            parse_ttml_to_elrc(
                "<p begin=\"00:00:10.00\"><span begin=\"00:00:12.50\">Hi</span></p>"
            ),
            "[00:10.00]<00:12.50>Hi\n"
        );
        assert_eq!(parse_ttml_to_elrc("plain text"), "plain text");
    }

    #[test]
    fn parse_ultrastar_to_elrc_uses_the_beat_clock() {
        let input = "#BPM:120\n: 0 20 0 First line\n- 1 40 0\n: 8 40 0 Second line\nE 9 40 0\n";
        let (lines, elrc) = parse_ultrastar_to_elrc(input);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_time_ms, 0);
        assert_eq!(lines[0].words, "First line");
        assert_eq!(lines[1].start_time_ms, 1000);
        assert_eq!(lines[1].words, "Second line");
        assert_eq!(
            elrc,
            "[00:00.00] <00:00.00>First line\n[00:01.00] <00:01.00>Second line\n"
        );

        // Coma decimal y BPM por defecto.
        let (comma, _) = parse_ultrastar_to_elrc("#BPM:120,5\n: 8 40 0 X\n- 9 40 0\n");
        assert_eq!(comma[0].start_time_ms, 995);
        let (default_bpm, _) = parse_ultrastar_to_elrc(": 8 40 0 X\n- 9 40 0\n");
        assert_eq!(default_bpm[0].start_time_ms, 1000);
    }

    #[test]
    fn parse_ultrastar_to_elrc_does_not_flush_on_comment_or_blank_lines() {
        // A comment or blank line between the `:` beat and its `-`/`E` terminator
        // must be ignored: the beat line still owns the next syllable and only the
        // terminator closes the lyric line.
        for input in [
            ": 0 20 0 First\n#comment\n: 8 40 0 Second\n- 9 40 0\n",
            ": 0 20 0 First\n\n: 8 40 0 Second\n- 9 40 0\n",
        ] {
            let (lines, elrc) = parse_ultrastar_to_elrc(input);
            assert_eq!(lines.len(), 1, "input: {input:?}");
            assert_eq!(lines[0].words, "FirstSecond", "input: {input:?}");
            assert_eq!(
                elrc, "[00:00.00] <00:00.00>First <00:01.00>Second\n",
                "input: {input:?}"
            );
        }
    }

    // ---- búsqueda ASCII insensible a mayúsculas ----

    #[test]
    fn ascii_case_insensitive_search_returns_char_safe_offsets() {
        assert_eq!(find_ascii_case_insensitive("Hello World", "world"), Some(6));
        assert_eq!(find_ascii_case_insensitive("xxxABCxxx", "abc"), Some(3));
        assert_eq!(find_ascii_case_insensitive("abc", "zz"), None);
        assert_eq!(find_ascii_case_insensitive("abc", ""), Some(0));
        assert_eq!(find_ascii_case_insensitive("ab", "AB"), Some(0));
        assert_eq!(find_ascii_case_insensitive("ab", "abc"), None);
    }

    // ---- normalización de nombres ----

    #[test]
    fn simplify_track_name_strips_noise_and_edge_punctuation() {
        assert_eq!(simplify_track_name("Song - Remastered 2011"), "Song");
        assert_eq!(simplify_track_name("Song - Live"), "Song");
        assert_eq!(simplify_track_name("Song (Deluxe Edition)"), "Song");
        assert_eq!(simplify_track_name("Song [Live]"), "Song");
        assert_eq!(simplify_track_name("Song feat. X"), "Song");
        assert_eq!(simplify_track_name("Song ft. X"), "Song");
        assert_eq!(simplify_track_name("Song (FEAT. X)"), "Song");
        assert_eq!(simplify_track_name("  Plain Song  "), "Plain Song");
        for (raw, expected) in [
            ("Song?", "Song"),
            ("Song!", "Song"),
            ("Song_", "Song"),
            ("Song.", "Song"),
            ("Song:", "Song"),
            ("??Song!!", "Song"),
        ] {
            assert_eq!(simplify_track_name(raw), expected, "raw: {raw:?}");
        }
    }

    #[test]
    fn preserve_word_timestamps_exact_is_the_identity() {
        let elrc = "[00:10.00] <00:10.00>I <00:10.50>wish";
        assert_eq!(preserve_word_timestamps_exact(elrc), elrc);
    }

    // ---- validación y deduplicación ----

    #[test]
    fn timestamp_validation_boundaries() {
        let line = |start, end| LyricsLineDomain {
            start_time_ms: start,
            words: "x".to_string(),
            end_time_ms: end,
        };
        assert!(!validate_lyrics_timestamps(&[]));
        assert!(validate_lyrics_timestamps(&[line(0, None)]));
        assert!(validate_lyrics_timestamps(&[
            line(1000, None),
            line(1000, None)
        ]));
        assert!(validate_lyrics_timestamps(&[line(1000, Some(1000))]));
        assert!(!validate_lyrics_timestamps(&[line(1000, Some(999))]));
        assert!(!validate_lyrics_timestamps(&[
            line(2000, None),
            line(1000, None)
        ]));
    }

    // ---- puntuación de calidad ----

    #[test]
    fn confidence_score_table() {
        let resolved = ResolutionStatus::Resolved;
        let cases = [
            (
                resolved.clone(),
                LyricsSyncType::KaraokeWordSynced,
                10usize,
                None,
                0.98f32,
            ),
            (resolved.clone(), LyricsSyncType::LineSynced, 3, None, 0.748),
            (resolved.clone(), LyricsSyncType::Plain, 0, None, 0.49),
            (
                resolved.clone(),
                LyricsSyncType::Instrumental,
                12,
                Some(0.5),
                0.95,
            ),
            (resolved.clone(), LyricsSyncType::None, 10, None, 0.0),
            (
                resolved.clone(),
                LyricsSyncType::LineSynced,
                10,
                Some(1.0),
                0.88,
            ),
            (
                resolved.clone(),
                LyricsSyncType::LineSynced,
                10,
                Some(3.0),
                0.83,
            ),
            (
                resolved.clone(),
                LyricsSyncType::LineSynced,
                10,
                Some(3.5),
                0.68,
            ),
            (
                ResolutionStatus::NotFound,
                LyricsSyncType::KaraokeWordSynced,
                10,
                None,
                0.0,
            ),
        ];
        for (status, sync, lines, diff, expected) in cases {
            let actual = calculate_confidence_score(&status, &sync, lines, diff);
            assert!(
                (actual - expected).abs() < 1e-6,
                "expected {expected}, got {actual}"
            );
        }
    }

    // ---- detección de idioma ----

    #[test]
    fn language_if_known_does_not_default_to_english() {
        let resolution = |plain: Option<&str>, synced: Option<&str>| {
            let mut res = LyricsResolution::new_not_found("test", "strategy");
            res.plain_text = plain.map(str::to_string);
            res.synced_content = synced.map(str::to_string);
            res
        };
        // Texto sin marcadores reconocibles: la heurística diría «en», aquí no se sabe.
        assert_eq!(
            resolution(Some("lorem ipsum dolor sit amet"), None).language_if_known(),
            None
        );
        assert_eq!(
            resolution(Some("Parole di una canzone qualsiasi"), None).language_if_known(),
            None
        );
        assert_eq!(resolution(None, None).language_if_known(), None);
        assert_eq!(resolution(Some("   "), None).language_if_known(), None);
        // Con evidencia se rellena.
        assert_eq!(
            resolution(Some("I love you and you love me"), None).language_if_known(),
            Some("en".to_string())
        );
        assert_eq!(
            resolution(Some("Quiero respirar tu cuello despacito"), None).language_if_known(),
            Some("es".to_string())
        );
        assert_eq!(
            resolution(Some("こんにちは世界"), None).language_if_known(),
            Some("ja".to_string())
        );
    }

    #[test]
    fn language_if_known_reads_synced_lyrics_without_timestamps() {
        let mut res = LyricsResolution::new_not_found("test", "strategy");
        res.synced_content = Some(
            "[00:01.00]I love you\n[00:03.50]and you love me\n[00:06.00]<00:06.00>oh baby"
                .to_string(),
        );
        assert_eq!(res.language_if_known(), Some("en".to_string()));
        // Solo marcas de tiempo: nada que detectar.
        res.synced_content = Some("[00:01.00]\n[00:03.50]".to_string());
        assert_eq!(res.language_if_known(), None);
        // Una pista instrumental no tiene idioma.
        res.synced_content = Some("[00:01.00]I love you and you love me".to_string());
        res.is_instrumental = true;
        assert_eq!(res.language_if_known(), None);
    }

    #[test]
    fn language_if_known_is_not_fooled_by_a_localized_header() {
        let resolution = |plain: &str| {
            let mut res = LyricsResolution::new_not_found("test", "strategy");
            res.plain_text = Some(plain.to_string());
            res
        };
        // #875: un título localizado chino en la cabecera no vuelve china una
        // canción inglesa (61 pistas reales de la biblioteca).
        assert_eq!(
            resolution(
                "If I were a swan - The Band (天鹅)\nIf I were a swan, I would be gone\n\
                 and you would be here with me"
            )
            .language_if_known(),
            Some("en".to_string())
        );
        // Una `ó` compartida con el polaco no basta para etiquetar español.
        assert_eq!(resolution("Sólo un momento más").language_if_known(), None);
        // Español real, sin letras exclusivas, por vocabulario.
        assert_eq!(
            resolution("Lágrimas escapan, corazón").language_if_known(),
            Some("es".to_string())
        );
        // El cirílico no caía en ninguna rama y quedaba sin idioma.
        assert_eq!(
            resolution("С крыш наших домов, и с неба").language_if_known(),
            Some("ru".to_string())
        );
        assert_eq!(
            resolution("こんにちは世界、今日はいい天気ですね").language_if_known(),
            Some("ja".to_string())
        );
    }

    #[test]
    fn language_detection_by_script_and_markers() {
        assert_eq!(detect_language_heuristic(""), None);
        assert_eq!(detect_language_heuristic("   "), None);
        assert_eq!(
            detect_language_heuristic("just some words"),
            Some("en".to_string())
        );
        assert_eq!(
            detect_language_heuristic("こんにちは"),
            Some("ja".to_string())
        );
        assert_eq!(
            detect_language_heuristic("カタカナ"),
            Some("ja".to_string())
        );
        assert_eq!(
            detect_language_heuristic("안녕하세요"),
            Some("ko".to_string())
        );
        assert_eq!(
            detect_language_heuristic("你好世界"),
            Some("zh".to_string())
        );
        assert_eq!(
            detect_language_heuristic("to jest tylko test"),
            Some("pl".to_string())
        );
        assert_eq!(
            detect_language_heuristic("quiero bailar"),
            Some("es".to_string())
        );
        assert_eq!(
            detect_language_heuristic("ich liebe dich"),
            Some("de".to_string())
        );
        assert_eq!(
            detect_language_heuristic("les amours"),
            Some("fr".to_string())
        );
    }

    #[test]
    fn strip_lrc_timestamps_caches_regex_and_preserves_behavior() {
        let input = concat!(
            "[00:01.23]First line\n",
            "[00:02.345]<00:02.345>Karaoke <00:02.900>words\n",
            "[00:03.00]…\n",
            "…\n",
            "[00:04.00]   \n",
            "Plain untimed line\n",
        );
        let expected = "First line\nKaraoke words\n…\nPlain untimed line";
        for _ in 0..10 {
            assert_eq!(strip_lrc_timestamps(input), expected);
        }
    }

    #[test]
    fn parse_lrc_line_handles_karaoke_and_invalid_lines() {
        let line = parse_lrc_line("[01:02.345]<01:02.345>Hello <01:02.800>world").unwrap();
        assert_eq!(line.start_time_ms, 62_345);
        assert_eq!(line.words, "Hello world");
        assert_eq!(line.end_time_ms, None);

        assert!(parse_lrc_line("[ar:Artist]").is_none());
        assert!(parse_lrc_line("not a timestamp").is_none());
        assert!(parse_lrc_line("[01:02:03.00]bad").is_none());
    }
}

// Declared at the END of the file so the test-support module does not shift the
// line numbers cited by `docs/auditoria/` and existing tests.
#[cfg(test)]
mod hostile_input;
