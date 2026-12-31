//! Log history from disk (R15 — round trip of the log)
//!
//! The app writes logs to rotating files under the app log dir
//! (`services::logging::FileLogLayer` + `RotatingFileWriter`) but there was no
//! way to read them back. This module adds two Tauri commands:
//!
//! - `read_log_history(from, to, level, module, query, offset, limit)`: parses the
//!   rotating log files (`syncify[-dev].log` + `*.log` rotations) and returns a
//!   filtered, paginated page of `SystemLogEntry`.
//! - `export_log_range(from, to, dest_path[, level, module, query, grant_token])`: writes a range of
//!   the history to a user-chosen `.txt` file confined to default allowed write
//!   directories or a backend-issued native dialog grant.
//!
//! Line format produced by `FileLogLayer`:
//! `[RFC3339] [LEVEL] [module] [target] message [{optional fields JSON}]`

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::io::{BufRead, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    static TEST_JSON_PARSE_CALLS: Cell<usize> = const { Cell::new(0) };
    static TEST_MD5_HASH_CALLS: Cell<usize> = const { Cell::new(0) };
}

/// Hard cap on parsed entries per query: the history scan must stay bounded
/// even if retention has not pruned old files yet.
pub const MAX_HISTORY_SCAN_ENTRIES: usize = 200_000;

/// Page size cap, aligned with the in-memory ring buffer capacity.
pub const MAX_HISTORY_PAGE_LIMIT: usize = 2000;

const DEFAULT_PAGE_LIMIT: usize = 500;
const INITIAL_TAIL_PROBE_BYTES: usize = 8 * 1024;
const MAX_HEAD_PROBE_LINES: usize = 1024;

/// One page of the on-disk log history, newest entries first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogHistoryPage {
    pub entries: Vec<crate::services::logging::SystemLogEntry>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

/// Result of `export_log_range`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogHistoryExportResult {
    pub path: String,
    pub exported_count: usize,
}

/// Filters shared by `read_log_history` and `export_log_range`.
#[derive(Debug, Default, Clone)]
struct HistoryFilters {
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    level: Option<String>,
    module: Option<String>,
    query: Option<String>,
}

/// Zero-allocation parsed view of a `FileLogLayer` line header and raw body.
#[derive(Debug, Clone, Copy)]
struct RawLogHeader<'a> {
    raw_trimmed: &'a str,
    ts: DateTime<Utc>,
    level: &'a str,
    module: &'a str,
    target: &'a str,
    rest: &'a str,
}

/// Candidate log file with probed `[span_start, span_end]` timestamp bounds.
#[derive(Debug, Clone)]
struct CandidateFile {
    path: PathBuf,
    span_start: DateTime<Utc>,
    span_end: DateTime<Utc>,
}

/// Bounded selection candidate retained for the active page window.
/// Ordering prefers newer timestamps, breaking ties by earlier scan sequence.
#[derive(Debug, Clone, Eq, PartialEq)]
struct CandidateEntry {
    ts: DateTime<Utc>,
    seq: usize,
    raw_line: String,
}

impl Ord for CandidateEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.ts
            .cmp(&other.ts)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for CandidateEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Parse a range bound that can be either a full RFC3339 timestamp or a plain
/// `YYYY-MM-DD` date. For the `to` bound a bare date is expanded to the last
/// millisecond of that day so the whole day is included.
fn parse_range_bound(raw: Option<&str>, end_of_day: bool) -> Result<Option<DateTime<Utc>>, String> {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };

    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(Some(dt.with_timezone(&Utc)));
    }

    let date = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|e| format!("Invalid date '{raw}' (expected RFC3339 or YYYY-MM-DD): {e}"))?;

    let dt = if end_of_day {
        date.and_hms_milli_opt(23, 59, 59, 999)
    } else {
        date.and_hms_milli_opt(0, 0, 0, 0)
    }
    .ok_or_else(|| format!("Invalid date '{raw}'"))?;

    Ok(Some(dt.and_utc()))
}

/// Canonical alias needles matching `normalizeProviderName` in `ui/src/composables/useLogs.ts`.
fn module_filter_aliases(folded_filter: &str) -> Option<&'static [&'static str]> {
    match folded_filter {
        "apple" | "apple_music" | "applemusic" | "apple music" => Some(&["apple"]),
        "lastfm" | "last_fm" | "last.fm" => Some(&["lastfm", "last_fm", "last.fm"]),
        "downloads" | "downloader" | "download" => Some(&["download"]),
        "database" | "db" | "sqlx" => Some(&["database", "db", "sqlx"]),
        "filesystem" | "scanner" | "organize" => Some(&["filesystem", "scanner", "organize"]),
        "security" | "crypto" | "auth" => Some(&["security", "crypto", "auth"]),
        _ => None,
    }
}

fn matches_module_filter(folded_filter: &str, module: &str, target: &str) -> bool {
    if let Some(needles) = module_filter_aliases(folded_filter) {
        return needles
            .iter()
            .any(|needle| fold_contains(module, needle) || fold_contains(target, needle));
    }
    fold_contains(module, folded_filter) || fold_contains(target, folded_filter)
}

impl HistoryFilters {
    fn build(
        from: Option<&str>,
        to: Option<&str>,
        level: Option<&str>,
        module: Option<&str>,
        query: Option<&str>,
    ) -> Result<Self, String> {
        let level = level
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("all"))
            .map(|l| {
                // Acepta el alias 'warning' igual que el ring buffer en memoria.
                if l.eq_ignore_ascii_case("warning") {
                    "warn".to_string()
                } else {
                    l.to_lowercase()
                }
            });
        let module = module
            .map(str::trim)
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("all"))
            .map(fold_text);
        let query = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(fold_text);

        Ok(Self {
            from: parse_range_bound(from, false)?,
            to: parse_range_bound(to, true)?,
            level,
            module,
            query,
        })
    }

    /// Whether a file's `[span_start, span_end]` timestamp range intersects `[from, to]`.
    fn file_span_intersects(&self, span_start: DateTime<Utc>, span_end: DateTime<Utc>) -> bool {
        if let Some(from) = self.from {
            if span_end < from {
                return false;
            }
        }
        if let Some(to) = self.to {
            if span_start > to {
                return false;
            }
        }
        true
    }

    /// Evaluates all configured filters directly against lightweight header slices
    /// before JSON parsing, MD5 hashing, or `SystemLogEntry` construction.
    fn matches_raw(&self, header: &RawLogHeader<'_>) -> bool {
        if let Some(from) = self.from {
            if header.ts < from {
                return false;
            }
        }
        if let Some(to) = self.to {
            if header.ts > to {
                return false;
            }
        }
        if let Some(level) = &self.level {
            if !header.level.eq_ignore_ascii_case(level) {
                return false;
            }
        }
        if let Some(module) = &self.module {
            if !matches_module_filter(module, header.module, header.target) {
                return false;
            }
        }
        if let Some(query) = &self.query {
            if fold_contains(header.module, query) || fold_contains(header.target, query) {
                return true;
            }
            if !fold_contains(header.rest, query) {
                return false;
            }
            // If the line may have trailing JSON fields, confirm the query matches
            // the message portion rather than only the JSON fields blob.
            if has_candidate_trailing_json(header.rest) {
                let (message, _) = split_message_fields(header.rest);
                return !message.is_empty() && fold_contains(&message, query);
            }
        }
        true
    }
}

/// Misma regla que `foldText` de la vista: sin acentos ni mayúsculas, para que
/// el historial y la exportación casen lo mismo que se ve en pantalla.
fn fold_text(value: &str) -> String {
    value
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// Case-insensitive, accent-folded substring match where `folded_query` has
/// already been normalized with [`fold_text`]. Avoids heap allocation when
/// `haystack` is pure ASCII.
fn fold_contains(haystack: &str, folded_query: &str) -> bool {
    if folded_query.is_empty() {
        return true;
    }
    if haystack.is_ascii() {
        if !folded_query.is_ascii() {
            return false;
        }
        return contains_ascii_case_insensitive(haystack.as_bytes(), folded_query.as_bytes());
    }
    fold_text(haystack).contains(folded_query)
}

fn contains_ascii_case_insensitive(haystack: &[u8], lower_needle: &[u8]) -> bool {
    let n = lower_needle.len();
    if n == 0 {
        return true;
    }
    if haystack.len() < n {
        return false;
    }
    let first = lower_needle[0];
    let first_upper = first.to_ascii_uppercase();
    let last_start = haystack.len() - n;
    for i in 0..=last_start {
        let b = haystack[i];
        if (b == first || b == first_upper) && haystack[i..i + n].eq_ignore_ascii_case(lower_needle)
        {
            return true;
        }
    }
    false
}

fn skip_ws_one_or_more(s: &str) -> Option<&str> {
    let mut chars = s.chars();
    let first = chars.next()?;
    if !first.is_whitespace() {
        return None;
    }
    Some(chars.as_str().trim_start())
}

fn has_candidate_trailing_json(rest: &str) -> bool {
    let trimmed = rest.trim_end();
    trimmed.ends_with('}') && trimmed.contains(" {\"")
}

/// Lightweight zero-allocation header parser for `FileLogLayer` lines:
/// `[RFC3339] [LEVEL] [module] [target] message [{optional fields JSON}]`
fn parse_raw_header(line: &str) -> Option<RawLogHeader<'_>> {
    parse_raw_header_with_level_hint(line, None)
}

/// Variant of [`parse_raw_header`] that rejects non-matching levels before
/// parsing the RFC3339 timestamp when a level filter is active.
fn parse_raw_header_with_level_hint<'a>(
    line: &'a str,
    level_hint: Option<&str>,
) -> Option<RawLogHeader<'a>> {
    let raw_trimmed = line.trim_end();
    let s = raw_trimmed.strip_prefix('[')?;
    let ts_end = s.find(']')?;
    let ts_raw = &s[..ts_end];
    if ts_raw.is_empty() {
        return None;
    }
    let s = skip_ws_one_or_more(&s[ts_end + 1..])?;

    let s = s.strip_prefix('[')?;
    let level_end = s.find(']')?;
    let level = &s[..level_end];
    if level.is_empty() || !level.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if let Some(required_level) = level_hint {
        if !level.eq_ignore_ascii_case(required_level) {
            return None;
        }
    }
    let s = skip_ws_one_or_more(&s[level_end + 1..])?;

    let s = s.strip_prefix('[')?;
    let module_end = s.find(']')?;
    let module = &s[..module_end];
    let s = skip_ws_one_or_more(&s[module_end + 1..])?;

    let s = s.strip_prefix('[')?;
    let target_end = s.find(']')?;
    let target = &s[..target_end];
    let s = &s[target_end + 1..];

    let rest = match s.chars().next() {
        Some(c) if c.is_whitespace() => &s[c.len_utf8()..],
        _ => s,
    };

    if rest.trim_end().is_empty() {
        return None;
    }

    let ts = DateTime::parse_from_rfc3339(ts_raw.trim())
        .ok()?
        .with_timezone(&Utc);

    // Reject lines whose entire body is only a leading space + trailing JSON fields
    // object (so the stripped message would be empty), matching `parse_log_line`.
    if rest.starts_with(' ')
        && rest.trim_start().starts_with("{\"")
        && rest.ends_with('}')
        && split_message_fields(rest).0.is_empty()
    {
        return None;
    }

    Some(RawLogHeader {
        raw_trimmed,
        ts,
        level,
        module,
        target,
        rest,
    })
}

/// Splits the trailing optional fields JSON blob (`{...}` appended by
/// `FileLogLayer` after the message) from the plain message text.
fn split_message_fields(rest: &str) -> (String, Option<serde_json::Value>) {
    let trimmed = rest.trim_end();
    if !trimmed.ends_with('}') {
        return (trimmed.to_string(), None);
    }

    // FileLogLayer joins message and fields with a single space; try the last
    // few ` {"` separators (the message itself may contain JSON braces).
    let mut search_end = trimmed.len();
    for _ in 0..3 {
        let window = &trimmed[..search_end];
        let Some(rel) = window.rfind(" {\"") else {
            break;
        };
        let candidate = &trimmed[rel + 1..];
        #[cfg(test)]
        TEST_JSON_PARSE_CALLS.with(|c| c.set(c.get() + 1));
        match serde_json::from_str::<serde_json::Value>(candidate) {
            Ok(value) if value.is_object() => {
                return (trimmed[..rel].trim_end().to_string(), Some(value));
            }
            _ => {
                search_end = rel;
            }
        }
    }

    (trimmed.to_string(), None)
}

/// Materializes a full `SystemLogEntry` (including trailing JSON parsing and
/// MD5 ID computation) from a validated [`RawLogHeader`].
fn materialize_entry(
    header: &RawLogHeader<'_>,
) -> Option<crate::services::logging::SystemLogEntry> {
    let (message, fields) = split_message_fields(header.rest);
    if message.is_empty() {
        return None;
    }

    #[cfg(test)]
    TEST_MD5_HASH_CALLS.with(|c| c.set(c.get() + 1));
    let id = format!("hist-{:x}", md5::compute(header.raw_trimmed));

    Some(crate::services::logging::SystemLogEntry {
        // Stable id: the md5 of the raw line dedupes when the UI pages
        // through or reloads the same history slice.
        id,
        timestamp: header.ts.to_rfc3339(),
        level: header.level.to_ascii_lowercase(),
        target: header.target.to_string(),
        module: header.module.to_string(),
        message,
        fields,
    })
}

/// Parses one `FileLogLayer` line into `(timestamp, SystemLogEntry)`.
/// Returns `None` for lines that do not follow the format.
pub fn parse_log_line(
    line: &str,
) -> Option<(DateTime<Utc>, crate::services::logging::SystemLogEntry)> {
    let header = parse_raw_header(line)?;
    let entry = materialize_entry(&header)?;
    Some((header.ts, entry))
}

/// Lists the rotating log files of the app log dir: the active
/// `syncify[-dev].log` plus every `*.log` rotation of it.
pub fn list_history_files(log_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(log_dir) else {
        return Vec::new();
    };

    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("syncify") && n.ends_with(".log"))
                    .unwrap_or(false)
        })
        .collect();

    // Rotated files first, active file last: reading in this order approximates
    // the on-disk chronological order before the final sort.
    files.sort_by_key(|p| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .map(std::time::SystemTime::into)
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    });
    files
}

/// Probes the first and last valid log line timestamps in `path`.
/// Returns `None` if the file cannot be read or contains no valid log lines.
fn probe_file_time_span(path: &Path) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len == 0 {
        return None;
    }

    let first_ts = {
        let mut reader = std::io::BufReader::new(&file);
        let mut line_buf = String::with_capacity(256);
        let mut found = None;
        for _ in 0..MAX_HEAD_PROBE_LINES {
            line_buf.clear();
            match reader.read_line(&mut line_buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Some(header) = parse_raw_header(&line_buf) {
                        found = Some(header.ts);
                        break;
                    }
                }
            }
        }
        found
    }?;

    let last_ts = probe_last_timestamp(&mut file, file_len).unwrap_or(first_ts);
    Some((first_ts.min(last_ts), first_ts.max(last_ts)))
}

fn probe_last_timestamp(file: &mut std::fs::File, file_len: u64) -> Option<DateTime<Utc>> {
    let mut window = INITIAL_TAIL_PROBE_BYTES as u64;
    let mut buf = Vec::new();
    loop {
        let start = file_len.saturating_sub(window);
        let to_read = (file_len - start) as usize;
        buf.clear();
        buf.resize(to_read, 0);
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut buf).ok()?;

        let slice = if start > 0 {
            match buf.iter().position(|&b| b == b'\n') {
                Some(pos) => &buf[pos + 1..],
                None => &[][..],
            }
        } else {
            &buf[..]
        };

        for raw_line in slice.rsplit(|&b| b == b'\n') {
            if raw_line.is_empty() {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(raw_line) {
                if let Some(header) = parse_raw_header(text) {
                    return Some(header.ts);
                }
            }
        }

        if start == 0 {
            return None;
        }
        window = window.saturating_mul(4);
    }
}

/// Lists candidate `syncify*.log` files whose probed timestamp span intersects
/// `[filters.from, filters.to]`.
fn list_candidate_files(log_dir: &Path, filters: &HistoryFilters) -> Vec<CandidateFile> {
    let mut candidates = Vec::new();
    for path in list_history_files(log_dir) {
        // A file whose first lines are not log entries (a long backtrace) has an
        // unknown span: scan it instead of dropping its entries.
        let (span_start, span_end) = probe_file_time_span(&path)
            .unwrap_or((DateTime::<Utc>::MIN_UTC, DateTime::<Utc>::MAX_UTC));
        if filters.file_span_intersects(span_start, span_end) {
            candidates.push(CandidateFile {
                path,
                span_start,
                span_end,
            });
        }
    }
    candidates
}

fn history_log_dir() -> PathBuf {
    crate::services::logging::get_effective_log_config().log_dir
}

/// Synchronous implementation of `read_log_history` (runs on the blocking pool).
///
/// Prunes out-of-range files via head/tail timestamp probes, scans newest files
/// first with pre-parse header filtering, retains only the bounded top
/// `offset + page_limit` candidates in a min-heap, and defers JSON field parsing,
/// MD5 hashing, and `SystemLogEntry` construction until the final `<= page_limit`
/// entries are selected.
fn read_history_blocking(
    log_dir: PathBuf,
    filters: HistoryFilters,
    offset: usize,
    limit: usize,
) -> Result<LogHistoryPage, String> {
    let page_limit = limit.clamp(1, MAX_HISTORY_PAGE_LIMIT);
    let keep_cap = if offset >= MAX_HISTORY_SCAN_ENTRIES {
        0
    } else {
        offset
            .saturating_add(page_limit)
            .min(MAX_HISTORY_SCAN_ENTRIES)
    };

    let mut candidates = list_candidate_files(&log_dir, &filters);
    // Newest files first so the active page window fills immediately.
    candidates.sort_by_key(|f| (Reverse(f.span_end), Reverse(f.span_start)));

    let mut heap: BinaryHeap<Reverse<CandidateEntry>> = BinaryHeap::with_capacity(keep_cap);
    let mut total: usize = 0;
    let mut seq: usize = 0;
    let mut line_buf = String::with_capacity(256);

    'files: for candidate in candidates {
        let Ok(file) = std::fs::File::open(&candidate.path) else {
            continue;
        };
        let mut reader = std::io::BufReader::new(file);
        loop {
            line_buf.clear();
            let read = match reader.read_line(&mut line_buf) {
                Ok(n) => n,
                Err(_) => break,
            };
            if read == 0 {
                break;
            }
            if total >= MAX_HISTORY_SCAN_ENTRIES {
                tracing::warn!(
                    "Log history scan reached the {} entry cap; older lines are not included",
                    MAX_HISTORY_SCAN_ENTRIES
                );
                break 'files;
            }
            let Some(header) =
                parse_raw_header_with_level_hint(&line_buf, filters.level.as_deref())
            else {
                continue;
            };
            if !filters.matches_raw(&header) {
                continue;
            }

            total += 1;
            let current_seq = seq;
            seq += 1;

            if keep_cap == 0 {
                continue;
            }
            if heap.len() < keep_cap {
                heap.push(Reverse(CandidateEntry {
                    ts: header.ts,
                    seq: current_seq,
                    raw_line: header.raw_trimmed.to_string(),
                }));
            } else if let Some(min_entry) = heap.peek() {
                if header.ts > min_entry.0.ts {
                    heap.pop();
                    heap.push(Reverse(CandidateEntry {
                        ts: header.ts,
                        seq: current_seq,
                        raw_line: header.raw_trimmed.to_string(),
                    }));
                }
            }
        }
    }

    let mut top: Vec<CandidateEntry> = heap.into_iter().map(|Reverse(e)| e).collect();
    top.sort_by(|a, b| b.cmp(a)); // Newest first

    let entries = top
        .into_iter()
        .skip(offset)
        .take(page_limit)
        .filter_map(|candidate| {
            let header = parse_raw_header(&candidate.raw_line)?;
            materialize_entry(&header)
        })
        .collect();

    Ok(LogHistoryPage {
        entries,
        total,
        offset,
        limit: page_limit,
    })
}

/// Tauri command: reads the rotating log files from disk (R15 round trip).
///
/// Params: `from`, `to` (RFC3339 or YYYY-MM-DD), `level` ("all" or a level),
/// `module` ("all" or a provider/subsystem name), `query` (case-insensitive substring),
/// `offset`/`limit` for pagination.
#[tauri::command]
pub async fn read_log_history(
    from: Option<String>,
    to: Option<String>,
    level: Option<String>,
    module: Option<String>,
    query: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<LogHistoryPage, String> {
    let log_dir = history_log_dir();
    let filters = HistoryFilters::build(
        from.as_deref(),
        to.as_deref(),
        level.as_deref(),
        module.as_deref(),
        query.as_deref(),
    )?;
    let offset = offset.unwrap_or(0);

    // File scans can move tens of MB: keep them off the async runtime threads.
    // Sin límite explícito se usa la página por defecto (read_history_blocking
    // re-acota a 1..=MAX_HISTORY_PAGE_LIMIT).
    tauri::async_runtime::spawn_blocking(move || {
        read_history_blocking(
            log_dir,
            filters,
            offset,
            limit.unwrap_or(DEFAULT_PAGE_LIMIT),
        )
    })
    .await
    .map_err(|e| format!("Log history task failed: {e}"))?
}

const ALLOWED_LOG_EXPORT_EXTENSIONS: &[&str] = &["txt"];

fn disallowed_log_export_extension_error(ext: &str) -> String {
    format!(
        "Access denied: '.{}' files aren't allowed. Allowed: {}",
        ext,
        ALLOWED_LOG_EXPORT_EXTENSIONS.join(", ")
    )
}

/// Validates that a log history export destination path conforms to sandbox
/// confinement, path traversal restrictions, `.txt` extension allowlisting,
/// protected system path checks, and symlink safety.
pub fn validate_safe_log_export_path_with_bases(
    target_path: &Path,
    allowed_bases: &[PathBuf],
) -> Result<PathBuf, String> {
    let policy = crate::commands::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_LOG_EXPORT_EXTENSIONS,
        missing_extension_error: "Access denied: the file must have a .txt extension",
        disallowed_extension_error: disallowed_log_export_extension_error,
        check_protected_system_paths: true,
    };
    crate::commands::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

fn write_exported_header_line(
    writer: &mut BufWriter<std::fs::File>,
    header: &RawLogHeader<'_>,
    dest_path: &Path,
) -> Result<(), String> {
    let message_owned;
    let message = if has_candidate_trailing_json(header.rest) {
        let (msg, _) = split_message_fields(header.rest);
        message_owned = msg;
        message_owned.as_str()
    } else {
        header.rest.trim_end()
    };

    let level_owned;
    let level_upper = if header.level.bytes().all(|b| !b.is_ascii_lowercase()) {
        header.level
    } else {
        level_owned = header.level.to_ascii_uppercase();
        level_owned.as_str()
    };

    writeln!(
        writer,
        "[{}] [{}] [{}] [{}] {}",
        header.ts.to_rfc3339(),
        level_upper,
        header.module,
        header.target,
        message
    )
    .map_err(|e| format!("Failed to write {}: {e}", dest_path.display()))
}

fn export_sorted_file_group(
    paths: &[PathBuf],
    filters: &HistoryFilters,
    writer: &mut BufWriter<std::fs::File>,
    dest_path: &Path,
    exported_count: &mut usize,
) -> Result<bool, String> {
    let mut local: Vec<(DateTime<Utc>, String)> = Vec::new();
    let mut line_buf = String::with_capacity(256);
    let mut cap_reached = false;

    'files: for path in paths {
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        let mut reader = std::io::BufReader::new(file);
        loop {
            line_buf.clear();
            let read = match reader.read_line(&mut line_buf) {
                Ok(n) => n,
                Err(_) => break,
            };
            if read == 0 {
                break;
            }
            if *exported_count + local.len() >= MAX_HISTORY_SCAN_ENTRIES {
                tracing::warn!(
                    "Log history scan reached the {} entry cap; older lines are not included",
                    MAX_HISTORY_SCAN_ENTRIES
                );
                cap_reached = true;
                break 'files;
            }
            let Some(header) =
                parse_raw_header_with_level_hint(&line_buf, filters.level.as_deref())
            else {
                continue;
            };
            if !filters.matches_raw(&header) {
                continue;
            }
            local.push((header.ts, header.raw_trimmed.to_string()));
        }
    }

    local.sort_by_key(|(ts, _)| *ts);
    for (_, raw_line) in local {
        if let Some(header) = parse_raw_header(&raw_line) {
            write_exported_header_line(writer, &header, dest_path)?;
            *exported_count += 1;
        }
    }
    Ok(cap_reached)
}

/// Synchronous implementation of `export_log_range`.
///
/// Expects `dest_path` to have already been validated and canonicalized via
/// [`validate_safe_log_export_path_with_bases`], which safely creates any
/// missing verified subdirectories before this function runs.
fn export_history_blocking(
    log_dir: PathBuf,
    filters: HistoryFilters,
    dest_path: PathBuf,
) -> Result<LogHistoryExportResult, String> {
    let mut candidates = list_candidate_files(&log_dir, &filters);
    // Chronological (oldest first) for streaming export.
    candidates.sort_by_key(|f| (f.span_start, f.span_end));

    // Partition candidate files into non-overlapping chronological runs so
    // non-overlapping files stream directly without sorting, while overlapping
    // file spans are sorted locally.
    let mut runs: Vec<Vec<PathBuf>> = Vec::new();
    let mut current_run_end: Option<DateTime<Utc>> = None;
    for candidate in candidates {
        match current_run_end {
            Some(max_end) if candidate.span_start < max_end => {
                if let Some(last_run) = runs.last_mut() {
                    last_run.push(candidate.path);
                }
                current_run_end = Some(max_end.max(candidate.span_end));
            }
            _ => {
                current_run_end = Some(candidate.span_end);
                runs.push(vec![candidate.path]);
            }
        }
    }

    let file = std::fs::File::create(&dest_path)
        .map_err(|e| format!("Failed to create {}: {e}", dest_path.display()))?;
    let mut writer = BufWriter::new(file);

    writeln!(
        writer,
        "# Syncify Log History Export - Generated {}",
        Utc::now().to_rfc3339()
    )
    .and_then(|_| {
        writeln!(
            writer,
            "# Range: {} .. {}",
            filters
                .from
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| "(beginning)".to_string()),
            filters
                .to
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| "(now)".to_string()),
        )
    })
    .and_then(|_| {
        if let Some(module) = &filters.module {
            writeln!(writer, "# Module: {module}")?;
        }
        Ok(())
    })
    .and_then(|_| {
        writeln!(
            writer,
            "# --------------------------------------------------"
        )
    })
    .map_err(|e| format!("Failed to write {}: {e}", dest_path.display()))?;

    let mut exported_count: usize = 0;
    let mut line_buf = String::with_capacity(256);

    'runs: for run in runs {
        if run.len() > 1 {
            let cap_reached = export_sorted_file_group(
                &run,
                &filters,
                &mut writer,
                &dest_path,
                &mut exported_count,
            )?;
            if cap_reached {
                break 'runs;
            }
            continue;
        }

        let path = &run[0];
        let Ok(log_file) = std::fs::File::open(path) else {
            continue;
        };
        let file_start_pos = writer
            .stream_position()
            .map_err(|e| format!("Failed to track {}: {e}", dest_path.display()))?;
        let count_before_file = exported_count;
        let mut prev_ts: Option<DateTime<Utc>> = None;
        let mut out_of_order = false;
        let mut cap_reached = false;

        let mut reader = std::io::BufReader::new(log_file);
        loop {
            line_buf.clear();
            let read = match reader.read_line(&mut line_buf) {
                Ok(n) => n,
                Err(_) => break,
            };
            if read == 0 {
                break;
            }
            if exported_count >= MAX_HISTORY_SCAN_ENTRIES {
                tracing::warn!(
                    "Log history scan reached the {} entry cap; older lines are not included",
                    MAX_HISTORY_SCAN_ENTRIES
                );
                cap_reached = true;
                break;
            }
            let Some(header) =
                parse_raw_header_with_level_hint(&line_buf, filters.level.as_deref())
            else {
                continue;
            };
            if !filters.matches_raw(&header) {
                continue;
            }
            if let Some(prev) = prev_ts {
                if header.ts < prev {
                    out_of_order = true;
                    break;
                }
            }
            prev_ts = Some(header.ts);
            write_exported_header_line(&mut writer, &header, &dest_path)?;
            exported_count += 1;
        }

        if out_of_order {
            writer
                .flush()
                .map_err(|e| format!("Failed to flush {}: {e}", dest_path.display()))?;
            writer
                .seek(SeekFrom::Start(file_start_pos))
                .map_err(|e| format!("Failed to rewind {}: {e}", dest_path.display()))?;
            writer
                .get_ref()
                .set_len(file_start_pos)
                .map_err(|e| format!("Failed to truncate {}: {e}", dest_path.display()))?;
            exported_count = count_before_file;
            if export_sorted_file_group(
                &run,
                &filters,
                &mut writer,
                &dest_path,
                &mut exported_count,
            )? {
                break 'runs;
            }
        } else if cap_reached {
            break 'runs;
        }
    }

    writer
        .flush()
        .map_err(|e| format!("Failed to flush {}: {e}", dest_path.display()))?;

    let path = dest_path.to_string_lossy().to_string();
    tracing::info!(exported = exported_count, path = %path, "Log history exported");
    Ok(LogHistoryExportResult {
        path,
        exported_count,
    })
}

/// Tauri command: exports a range of the on-disk log history to a `.txt` file
/// confined to default allowed write directories or a single-use backend dialog
/// grant issued by `pick_save_file_path`.
///
/// `level`/`module`/`query` are optional so the UI can export exactly the filtered
/// slice it is looking at.
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters mirror the flat frontend filter payload"
)]
pub async fn export_log_range(
    grants: tauri::State<'_, crate::services::dialog_grants::DialogGrantState>,
    from: Option<String>,
    to: Option<String>,
    dest_path: String,
    level: Option<String>,
    module: Option<String>,
    query: Option<String>,
    grant_token: Option<String>,
) -> Result<LogHistoryExportResult, String> {
    let trimmed = dest_path.trim();
    if trimmed.is_empty() {
        return Err("Destination path is empty".to_string());
    }

    let dest = Path::new(trimmed);
    let bases = grants.resolve_allowed_bases(
        dest,
        grant_token.as_deref(),
        crate::services::dialog_grants::DialogGrantOp::Write,
        crate::commands::tools::get_allowed_write_directories,
    )?;
    let safe_dest = validate_safe_log_export_path_with_bases(dest, &bases)?;

    let log_dir = history_log_dir();
    let filters = HistoryFilters::build(
        from.as_deref(),
        to.as_deref(),
        level.as_deref(),
        module.as_deref(),
        query.as_deref(),
    )?;

    tauri::async_runtime::spawn_blocking(move || {
        export_history_blocking(log_dir, filters, safe_dest)
    })
    .await
    .map_err(|e| format!("Log export task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    // Formato FileLogLayer: `mensaje {opcional fields JSON}`; el token es
    // inventado y viaja en fields, nunca dentro del mensaje.
    const SAMPLE_ACTIVE: &str = concat!(
        "[2026-10-05T10:00:00+00:00] [INFO] [System] [syncify] Syncify starting...\n",
        "[2026-10-05T10:00:01+00:00] [WARN] [Worker] [syncify_tauri::worker] Slow download {\"speed_kbps\": 12} 200 OK\n",
        "[2026-10-05T10:00:02+00:00] [ERROR] [Tidal] [syncify_tauri::services::tidal] Auth failed {\"error\": 401, \"token\": \"Bearer abcdefghijklmn\"}\n",
    );
    const SAMPLE_ROTATED: &str = concat!(
        "[2026-10-04T09:00:00+00:00] [INFO] [Database] [sqlx] Vacuum finished\n",
        "[2026-10-04T09:05:00+00:00] [INFO] [System] [syncify] Old session message\n",
    );

    fn write_sample_files(dir: &Path) {
        std::fs::write(dir.join("syncify-dev.log"), SAMPLE_ACTIVE).unwrap();
        std::fs::write(dir.join("syncify-dev.20261004T090000.log"), SAMPLE_ROTATED).unwrap();
    }

    #[test]
    fn parses_file_log_layer_lines_and_fields() {
        let (ts, entry) = parse_log_line(
            "[2026-10-05T10:00:01+00:00] [WARN] [Worker] [syncify_tauri::worker] Slow download {\"speed_kbps\": 12} 200 OK",
        )
        .expect("line must parse");

        assert_eq!(ts.to_rfc3339(), "2026-10-05T10:00:01+00:00");
        assert_eq!(entry.level, "warn");
        assert_eq!(entry.module, "Worker");
        // El mensaje puede contener llaves: solo el objeto JSON final es fields.
        assert_eq!(entry.message, "Slow download {\"speed_kbps\": 12} 200 OK");
        assert!(entry.fields.is_none());
        assert!(entry.id.starts_with("hist-"));
    }

    #[test]
    fn history_search_ignores_accents_like_the_live_view() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("syncify-dev.log"),
            "[2026-10-05T10:00:00+00:00] [INFO] [System] [syncify] Playing Café del Mar\n",
        )
        .unwrap();

        for query in ["cafe", "CAFÉ"] {
            let filters = HistoryFilters::build(None, None, None, None, Some(query)).unwrap();
            let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
            assert_eq!(page.total, 1, "{query}");
        }
    }

    #[test]
    fn history_is_paginated_newest_first_and_filtered() {
        let dir = tempfile::tempdir().unwrap();
        write_sample_files(dir.path());

        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
        assert_eq!(page.total, 5);
        assert_eq!(page.entries.len(), 5);
        // Newest first: la entrada del fichero activo de las 10:00:02.
        assert_eq!(page.entries[0].message, "Auth failed");
        // La rotación del 04-10 cierra la página: la entrada más antigua
        // (09:00) es la última y la de las 09:05 va justo antes.
        assert_eq!(page.entries[4].message, "Vacuum finished");
        assert_eq!(page.entries[3].message, "Old session message");

        // Paginación
        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let page2 = read_history_blocking(dir.path().to_path_buf(), filters, 3, 2).unwrap();
        assert_eq!(page2.entries.len(), 2);
        assert_eq!(page2.total, 5);
        assert_eq!(page2.entries[0].message, "Old session message");

        // Filtro por nivel
        let filters = HistoryFilters::build(None, None, Some("error"), None, None).unwrap();
        let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.entries[0].level, "error");

        // Búsqueda de texto
        let filters = HistoryFilters::build(None, None, None, None, Some("vacuum")).unwrap();
        let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.entries[0].module, "Database");

        // Rango de fechas (solo el 04-10)
        let filters =
            HistoryFilters::build(Some("2026-10-04"), Some("2026-10-04"), None, None, None)
                .unwrap();
        let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
        assert_eq!(page.total, 2);
    }

    #[test]
    fn export_writes_chronological_text_file() {
        let dir = tempfile::tempdir().unwrap();
        write_sample_files(dir.path());
        let dest = dir.path().join("export").join("history.txt");
        let safe_dest =
            validate_safe_log_export_path_with_bases(&dest, &[dir.path().to_path_buf()]).unwrap();

        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let result =
            export_history_blocking(dir.path().to_path_buf(), filters, safe_dest.clone()).unwrap();

        assert_eq!(result.exported_count, 5);
        assert!(safe_dest.exists());
        let content = std::fs::read_to_string(&safe_dest).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        // Cronológico: lo más antiguo (04-10 09:00) primero tras la cabecera.
        assert!(lines[3].contains("2026-10-04T09:00:00+00:00"));
        assert!(content.contains("Syncify Log History Export"));
        assert!(content.contains("Auth failed"));
    }

    #[tokio::test]
    async fn export_log_range_rejects_unconfined_traversal_extensions_dotfiles_and_protected_paths()
    {
        use crate::services::dialog_grants::DialogGrantState;
        use tauri::Manager;

        let app = tauri::test::mock_app();
        app.manage(DialogGrantState::default());
        let grants = app.state::<DialogGrantState>();

        let work_dir = tempfile::tempdir().unwrap();
        let allowed_dir = work_dir.path().join("allowed");
        let outside_dir = work_dir.path().join("outside");
        std::fs::create_dir_all(&allowed_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        // 1. Out-of-root non-.txt nested path without grant
        let case1_dest = outside_dir.join("nested").join("canary.conf");
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            case1_dest.to_string_lossy().to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("Access denied"), "unexpected error: {err}");
        assert!(!case1_dest.exists());
        assert!(!outside_dir.join("nested").exists());

        // 2. Out-of-root .txt path without grant
        let outside_txt = outside_dir.join("unconfined.txt");
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            outside_txt.to_string_lossy().to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("Access denied"), "unexpected error: {err}");
        assert!(!outside_txt.exists());

        // 3. '..' traversal path
        let case2_dest = allowed_dir.join("..").join("outside").join("traversed.txt");
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            case2_dest.to_string_lossy().to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains(".."), "unexpected error: {err}");
        assert!(!outside_dir.join("traversed.txt").exists());

        // 4. Relative path
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            "relative/export.txt".to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("absolute"), "unexpected error: {err}");

        // 5. Non-.txt extension even with a valid write grant
        let granted_conf = outside_dir.join("not_allowed.conf");
        let conf_grant = grants
            .issue_file_grant(
                &granted_conf,
                crate::services::dialog_grants::DialogGrantOp::Write,
            )
            .unwrap();
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            conf_grant.path.clone(),
            None,
            None,
            None,
            Some(conf_grant.grant_token),
        )
        .await
        .unwrap_err();
        assert!(err.contains("aren't allowed"), "unexpected error: {err}");
        assert!(!granted_conf.exists());

        // 6. Hidden dotfile even with a valid write grant
        let hidden_txt = outside_dir.join(".hidden.txt");
        let hidden_grant = grants
            .issue_file_grant(
                &hidden_txt,
                crate::services::dialog_grants::DialogGrantOp::Write,
            )
            .unwrap();
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            hidden_grant.path.clone(),
            None,
            None,
            None,
            Some(hidden_grant.grant_token),
        )
        .await
        .unwrap_err();
        assert!(err.contains("hidden"), "unexpected error: {err}");
        assert!(!hidden_txt.exists());

        // 7. Protected system folder
        #[cfg(unix)]
        let protected_path = "/etc/syncify-export.txt";
        #[cfg(windows)]
        let protected_path = r"C:\Windows\syncify-export.txt";
        assert!(crate::commands::path_confinement::is_protected_system_path(
            Path::new(r"C:\Windows\syncify-export.txt")
        ));
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            protected_path.to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(
            err.contains("protected system folder"),
            "unexpected error: {err}"
        );

        let protected_ssh_path = outside_dir.join(".ssh").join("syncify-export.txt");
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            protected_ssh_path.to_string_lossy().to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(
            err.contains("protected system folder"),
            "unexpected error: {err}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn export_log_range_rejects_symlink_targets() {
        use crate::services::dialog_grants::{DialogGrantOp, DialogGrantState};
        use tauri::Manager;

        let app = tauri::test::mock_app();
        app.manage(DialogGrantState::default());
        let grants = app.state::<DialogGrantState>();

        let work_dir = tempfile::tempdir().unwrap();
        let target_file = work_dir.path().join("target.txt");
        std::fs::write(&target_file, "original-content").unwrap();

        let symlink_path = work_dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target_file, &symlink_path).expect("create symlink");

        // Without a grant
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            symlink_path.to_string_lossy().to_string(),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("Access denied"), "unexpected error: {err}");
        assert_eq!(
            std::fs::read_to_string(&target_file).unwrap(),
            "original-content"
        );

        // Even with a write grant for the symlink path, overwriting symlinks is blocked
        let grant = grants
            .issue_file_grant(&symlink_path, DialogGrantOp::Write)
            .unwrap();
        let err = export_log_range(
            grants.clone(),
            None,
            None,
            grant.path,
            None,
            None,
            None,
            Some(grant.grant_token),
        )
        .await
        .unwrap_err();
        assert!(err.contains("symbolic links"), "unexpected error: {err}");
        assert_eq!(
            std::fs::read_to_string(&target_file).unwrap(),
            "original-content"
        );
    }

    #[tokio::test]
    async fn export_log_range_allows_valid_txt_with_single_use_write_grant() {
        use crate::services::dialog_grants::{DialogGrantOp, DialogGrantState};
        use tauri::Manager;

        let app = tauri::test::mock_app();
        app.manage(DialogGrantState::default());
        let grants = app.state::<DialogGrantState>();

        let work_dir = tempfile::tempdir().unwrap();
        let dest = work_dir.path().join("custom-export.txt");
        let grant = grants
            .issue_file_grant(&dest, DialogGrantOp::Write)
            .unwrap();

        let result = export_log_range(
            grants.clone(),
            None,
            None,
            grant.path.clone(),
            None,
            None,
            None,
            Some(grant.grant_token.clone()),
        )
        .await
        .expect("granted .txt export must succeed");

        assert!(dest.exists());
        let content = std::fs::read_to_string(&dest).unwrap();
        assert!(content.contains("# Syncify Log History Export"));
        assert!(result.path.ends_with("custom-export.txt"));

        // Single-use grant cannot be reused
        let reuse_err = export_log_range(
            grants.clone(),
            None,
            None,
            grant.path,
            None,
            None,
            None,
            Some(grant.grant_token),
        )
        .await
        .unwrap_err();
        assert!(
            reuse_err.contains("invalid or expired"),
            "unexpected error: {reuse_err}"
        );
    }

    #[test]
    fn validate_safe_log_export_path_allows_default_base_txt_and_rejects_other_extensions() {
        let base = tempfile::tempdir().unwrap();
        let ok_path = base.path().join("nested").join("logs.txt");
        let safe = validate_safe_log_export_path_with_bases(&ok_path, &[base.path().to_path_buf()])
            .expect("valid .txt inside allowed base must succeed");
        assert!(safe.parent().unwrap().exists());
        assert_eq!(safe.file_name().unwrap(), "logs.txt");

        let bad_ext = base.path().join("logs.log");
        let err = validate_safe_log_export_path_with_bases(&bad_ext, &[base.path().to_path_buf()])
            .unwrap_err();
        assert!(err.contains("aren't allowed"), "unexpected error: {err}");

        let no_ext = base.path().join("logs");
        let err = validate_safe_log_export_path_with_bases(&no_ext, &[base.path().to_path_buf()])
            .unwrap_err();
        assert!(err.contains(".txt"), "unexpected error: {err}");
    }

    fn reset_test_counters() {
        TEST_JSON_PARSE_CALLS.with(|c| c.set(0));
        TEST_MD5_HASH_CALLS.with(|c| c.set(0));
    }

    fn read_test_counters() -> (usize, usize) {
        let json_calls = TEST_JSON_PARSE_CALLS.with(Cell::get);
        let md5_calls = TEST_MD5_HASH_CALLS.with(Cell::get);
        (json_calls, md5_calls)
    }

    /// Reference baseline implementation matching the pre-optimization behavior:
    /// full regex parse, JSON split, MD5 hash, and full-vector sort on every line.
    fn baseline_collect_history(
        log_dir: &Path,
        filters: &HistoryFilters,
    ) -> Vec<(DateTime<Utc>, crate::services::logging::SystemLogEntry)> {
        let re = regex::Regex::new(
            r"^\[([^\]]+)\]\s+\[([A-Za-z]+)\]\s+\[([^\]]*)\]\s+\[([^\]]*)\]\s?(.*)$",
        )
        .unwrap();
        let mut collected = Vec::new();
        'files: for path in list_history_files(log_dir) {
            let Ok(file) = std::fs::File::open(&path) else {
                continue;
            };
            let reader = std::io::BufReader::new(file);
            for line in reader.lines().map_while(Result::ok) {
                if collected.len() >= MAX_HISTORY_SCAN_ENTRIES {
                    break 'files;
                }
                let Some(caps) = re.captures(line.trim_end()) else {
                    continue;
                };
                let Ok(ts) = DateTime::parse_from_rfc3339(caps[1].trim()) else {
                    continue;
                };
                let ts = ts.with_timezone(&Utc);
                let level = caps[2].to_lowercase();
                let module = caps[3].to_string();
                let target = caps[4].to_string();
                let (message, fields) = split_message_fields(&caps[5]);
                if message.is_empty() {
                    continue;
                }
                let entry = crate::services::logging::SystemLogEntry {
                    id: format!("hist-{:x}", md5::compute(line.trim_end())),
                    timestamp: ts.to_rfc3339(),
                    level,
                    target,
                    module,
                    message,
                    fields,
                };
                let passes = filters.from.map_or(true, |f| ts >= f)
                    && filters.to.map_or(true, |t| ts <= t)
                    && filters
                        .level
                        .as_deref()
                        .map_or(true, |l| entry.level.eq_ignore_ascii_case(l))
                    && filters.query.as_deref().map_or(true, |q| {
                        fold_text(&entry.message).contains(q)
                            || fold_text(&entry.module).contains(q)
                            || fold_text(&entry.target).contains(q)
                    });
                if passes {
                    collected.push((ts, entry));
                }
            }
        }
        collected.sort_by_key(|a| Reverse(a.0));
        collected
    }

    fn baseline_read_history(
        log_dir: &Path,
        filters: &HistoryFilters,
        offset: usize,
        limit: usize,
    ) -> LogHistoryPage {
        let all = baseline_collect_history(log_dir, filters);
        let total = all.len();
        let page_limit = limit.clamp(1, MAX_HISTORY_PAGE_LIMIT);
        let entries = all
            .into_iter()
            .skip(offset)
            .take(page_limit)
            .map(|(_, entry)| entry)
            .collect();
        LogHistoryPage {
            entries,
            total,
            offset,
            limit: page_limit,
        }
    }

    fn baseline_export_history(
        log_dir: &Path,
        filters: &HistoryFilters,
        dest_path: &Path,
    ) -> LogHistoryExportResult {
        let mut all = baseline_collect_history(log_dir, filters);
        all.sort_by_key(|a| a.0);

        let file = std::fs::File::create(dest_path).unwrap();
        let mut writer = BufWriter::new(file);
        writeln!(
            writer,
            "# Syncify Log History Export - Generated {}",
            Utc::now().to_rfc3339()
        )
        .unwrap();
        writeln!(
            writer,
            "# Range: {} .. {}",
            filters
                .from
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| "(beginning)".to_string()),
            filters
                .to
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| "(now)".to_string()),
        )
        .unwrap();
        writeln!(
            writer,
            "# --------------------------------------------------"
        )
        .unwrap();

        let count = all.len();
        for (_, entry) in all {
            writeln!(
                writer,
                "[{}] [{}] [{}] [{}] {}",
                entry.timestamp,
                entry.level.to_uppercase(),
                entry.module,
                entry.target,
                entry.message
            )
            .unwrap();
        }
        writer.flush().unwrap();
        LogHistoryExportResult {
            path: dest_path.to_string_lossy().to_string(),
            exported_count: count,
        }
    }

    #[test]
    fn read_history_defers_json_and_md5_and_matches_baseline_across_rotated_files() {
        let dir = tempfile::tempdir().unwrap();

        // File 1: oldest non-overlapping rotated file (2026-10-01)
        let mut f1 = String::new();
        for i in 0..20 {
            f1.push_str(&format!(
                "[2026-10-01T08:00:{i:02}+00:00] [INFO] [Database] [sqlx] Query batch {i} {{\"rows\": {i}, \"secret_only_in_json\": \"xyz\"}}\n"
            ));
        }
        std::fs::write(dir.path().join("syncify-dev.20261001.log"), &f1).unwrap();

        // File 2 & File 3: overlapping timestamps (2026-10-03 10:00:00..10:00:39)
        let mut f2 = String::new();
        let mut f3 = String::new();
        for i in 0..20 {
            let sec_even = i * 2;
            let sec_odd = i * 2 + 1;
            let level = if i % 4 == 0 { "WARN" } else { "INFO" };
            f2.push_str(&format!(
                "[2026-10-03T10:00:{sec_even:02}+00:00] [{level}] [Worker] [syncify::worker] Overlap Café event {i} {{\"idx\": {i}}}\n"
            ));
            let level2 = if i % 5 == 0 { "ERROR" } else { "DEBUG" };
            f3.push_str(&format!(
                "[2026-10-03T10:00:{sec_odd:02}+00:00] [{level2}] [Tidal] [syncify::tidal] Overlap track {i} {{\"idx\": {i}}}\n"
            ));
        }
        std::fs::write(dir.path().join("syncify-dev.20261003a.log"), &f2).unwrap();
        std::fs::write(dir.path().join("syncify-dev.20261003b.log"), &f3).unwrap();

        // File 4: newest non-overlapping active file (2026-10-05)
        let mut f4 = String::new();
        for i in 0..25 {
            let level = if i % 3 == 0 { "ERROR" } else { "INFO" };
            f4.push_str(&format!(
                "[2026-10-05T12:00:{i:02}+00:00] [{level}] [System] [syncify] Active entry {i} {{\"seq\": {i}}}\n"
            ));
        }
        std::fs::write(dir.path().join("syncify-dev.log"), &f4).unwrap();

        // 1. Unfiltered page 1 (limit = 5 out of 85 total valid lines)
        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let expected = baseline_read_history(dir.path(), &filters, 0, 5);
        reset_test_counters();
        let actual = read_history_blocking(dir.path().to_path_buf(), filters, 0, 5).unwrap();
        let (json_calls, md5_calls) = read_test_counters();
        assert_eq!(actual, expected);
        assert_eq!(actual.total, 85);
        assert_eq!(md5_calls, 5, "MD5 must only run for returned page entries");
        assert_eq!(
            json_calls, 5,
            "JSON parsing must only run for returned page entries"
        );

        // 2. Unfiltered page spanning overlapping files (offset = 30, limit = 10)
        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let expected = baseline_read_history(dir.path(), &filters, 30, 10);
        reset_test_counters();
        let actual = read_history_blocking(dir.path().to_path_buf(), filters, 30, 10).unwrap();
        let (json_calls, md5_calls) = read_test_counters();
        assert_eq!(actual, expected);
        assert_eq!(md5_calls, 10);
        assert_eq!(
            json_calls, 10,
            "JSON parsing must only run for returned page entries"
        );

        // 3. Level alias 'warning' + accent-folded query
        let filters =
            HistoryFilters::build(None, None, Some("warning"), None, Some("cafe")).unwrap();
        let expected = baseline_read_history(dir.path(), &filters, 0, 3);
        reset_test_counters();
        let actual = read_history_blocking(dir.path().to_path_buf(), filters, 0, 3).unwrap();
        let (_json_calls, md5_calls) = read_test_counters();
        assert_eq!(actual, expected);
        assert_eq!(actual.total, 5);
        assert_eq!(md5_calls, 3);

        // 4. Date range pruning (only 2026-10-01)
        let filters =
            HistoryFilters::build(Some("2026-10-01"), Some("2026-10-01"), None, None, None)
                .unwrap();
        let expected = baseline_read_history(dir.path(), &filters, 0, 4);
        reset_test_counters();
        let actual = read_history_blocking(dir.path().to_path_buf(), filters, 0, 4).unwrap();
        let (json_calls, md5_calls) = read_test_counters();
        assert_eq!(actual, expected);
        assert_eq!(actual.total, 20);
        assert_eq!(md5_calls, 4);
        assert_eq!(json_calls, 4);

        // 5. Query matching text ONLY inside trailing JSON must not match
        let filters =
            HistoryFilters::build(None, None, None, None, Some("secret_only_in_json")).unwrap();
        let expected = baseline_read_history(dir.path(), &filters, 0, 10);
        reset_test_counters();
        let actual = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
        let (_json_calls, md5_calls) = read_test_counters();
        assert_eq!(actual, expected);
        assert_eq!(actual.total, 0);
        assert_eq!(md5_calls, 0);

        // 6. Edge case: line whose body is only a leading space + JSON fields (empty message)
        let edge_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            edge_dir.path().join("syncify-dev.log"),
            concat!(
                "[2026-10-03T10:00:00+00:00] [INFO] [System] [syncify] Valid line\n",
                "[2026-10-03T10:00:59+00:00] [INFO] [System] [syncify]  {\"only_fields\": true}\n",
            ),
        )
        .unwrap();
        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let expected = baseline_read_history(edge_dir.path(), &filters, 0, 10);
        let actual = read_history_blocking(edge_dir.path().to_path_buf(), filters, 0, 10).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(actual.total, 1);
    }

    #[test]
    fn export_history_streams_chronologically_and_matches_baseline() {
        let dir = tempfile::tempdir().unwrap();

        // Non-overlapping oldest file
        std::fs::write(
            dir.path().join("syncify-dev.20261001.log"),
            concat!(
                "[2026-10-01T08:00:00+00:00] [INFO] [System] [syncify] Boot ok\n",
                "[2026-10-01T08:00:05+00:00] [WARN] [Worker] [syncify::worker] Retry {\"attempt\": 1}\n",
            ),
        )
        .unwrap();

        // Overlapping pair of files
        std::fs::write(
            dir.path().join("syncify-dev.20261002a.log"),
            concat!(
                "[2026-10-02T09:00:00+00:00] [INFO] [Tidal] [syncify::tidal] A1\n",
                "[2026-10-02T09:00:04+00:00] [ERROR] [Tidal] [syncify::tidal] A2 {\"code\": 500}\n",
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("syncify-dev.20261002b.log"),
            concat!(
                "[2026-10-02T09:00:02+00:00] [INFO] [Qobuz] [syncify::qobuz] B1\n",
                "[2026-10-02T09:00:06+00:00] [WARN] [Qobuz] [syncify::qobuz] B2\n",
            ),
        )
        .unwrap();

        // Newest file with an intra-file out-of-order timestamp boundary
        std::fs::write(
            dir.path().join("syncify-dev.log"),
            concat!(
                "[2026-10-03T10:00:10+00:00] [INFO] [System] [syncify] Late first\n",
                "[2026-10-03T10:00:05+00:00] [INFO] [System] [syncify] Earlier second\n",
                "[2026-10-03T10:00:15+00:00] [ERROR] [System] [syncify] Final {\"ok\": false}\n",
            ),
        )
        .unwrap();

        let baseline_dest = dir.path().join("baseline.txt");
        let optimized_dest = dir.path().join("optimized.txt");

        let filters = HistoryFilters::build(None, None, None, None, None).unwrap();
        let expected_res = baseline_export_history(dir.path(), &filters, &baseline_dest);
        reset_test_counters();
        let actual_res =
            export_history_blocking(dir.path().to_path_buf(), filters, optimized_dest.clone())
                .unwrap();
        let (_json_calls, md5_calls) = read_test_counters();

        assert_eq!(actual_res.exported_count, expected_res.exported_count);
        assert_eq!(actual_res.exported_count, 9);
        assert_eq!(md5_calls, 0, "export must never compute MD5 hashes");

        // Compare all lines after the generated timestamp header line.
        let expected_lines: Vec<String> = std::fs::read_to_string(&baseline_dest)
            .unwrap()
            .lines()
            .skip(1)
            .map(str::to_string)
            .collect();
        let actual_lines: Vec<String> = std::fs::read_to_string(&optimized_dest)
            .unwrap()
            .lines()
            .skip(1)
            .map(str::to_string)
            .collect();
        assert_eq!(actual_lines, expected_lines);
    }

    #[test]
    fn a_file_that_starts_with_a_long_backtrace_keeps_its_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mut content = "   at frame\n".repeat(MAX_HEAD_PROBE_LINES + 1);
        content.push_str("[2026-10-01T10:00:00Z] [ERROR] [core] [app] after the backtrace\n");
        std::fs::write(dir.path().join("syncify-dev.log"), content).unwrap();

        let filters = HistoryFilters::build(Some("2026-10-01"), None, None, None, None).unwrap();
        let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();

        assert_eq!(page.total, 1);
        assert_eq!(page.entries[0].message, "after the backtrace");
    }

    #[test]
    fn module_filter_and_aliases_work_for_history_read_and_export() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("syncify-dev.log"),
            concat!(
                "[2026-10-05T10:00:00+00:00] [INFO] [Tidal] [syncify_tauri::services::tidal] Tidal sync ok {\"tracks\": 248}\n",
                "[2026-10-05T10:00:01+00:00] [WARN] [Apple] [syncify_tauri::services::apple_music] Apple token expiring {\"ttl\": 30}\n",
                "[2026-10-05T10:00:02+00:00] [INFO] [Core] [sqlx::query] Slow SQLite query {\"ms\": 45}\n",
                "[2026-10-05T10:00:03+00:00] [INFO] [Core] [syncify_tauri::downloader] Queued FLAC download {\"id\": 7}\n",
                "[2026-10-05T10:00:04+00:00] [INFO] [Core] [syncify_tauri::scanner] Scanned local folder {\"files\": 12}\n",
                "[2026-10-05T10:00:05+00:00] [ERROR] [Core] [syncify_tauri::auth] Refresh token rejected {\"code\": 401}\n",
                "[2026-10-05T10:00:06+00:00] [INFO] [Qobuz] [syncify_tauri::services::qobuz] Qobuz stream ready {\"bit_depth\": 24}\n",
            ),
        )
        .unwrap();

        // Direct module match + deferred JSON/MD5 verification
        let tidal_filters = HistoryFilters::build(None, None, None, Some("tidal"), None).unwrap();
        reset_test_counters();
        let tidal_page =
            read_history_blocking(dir.path().to_path_buf(), tidal_filters, 0, 10).unwrap();
        let (json_calls, md5_calls) = read_test_counters();
        assert_eq!(tidal_page.total, 1);
        assert_eq!(tidal_page.entries[0].module, "Tidal");
        assert_eq!(
            json_calls, 1,
            "excluded modules must not trigger JSON parsing"
        );
        assert_eq!(
            md5_calls, 1,
            "excluded modules must not trigger MD5 hashing"
        );

        // Alias matching against both module and target
        for (filter_value, expected_message) in [
            ("apple", "Apple token expiring"),
            ("apple_music", "Apple token expiring"),
            ("database", "Slow SQLite query"),
            ("sqlx", "Slow SQLite query"),
            ("downloads", "Queued FLAC download"),
            ("downloader", "Queued FLAC download"),
            ("filesystem", "Scanned local folder"),
            ("scanner", "Scanned local folder"),
            ("security", "Refresh token rejected"),
            ("auth", "Refresh token rejected"),
        ] {
            let filters =
                HistoryFilters::build(None, None, None, Some(filter_value), None).unwrap();
            let page = read_history_blocking(dir.path().to_path_buf(), filters, 0, 10).unwrap();
            assert_eq!(
                page.total, 1,
                "filter '{filter_value}' should match 1 entry"
            );
            assert_eq!(
                page.entries[0].message, expected_message,
                "filter '{filter_value}'"
            );
        }

        // "all" and whitespace are treated as unfiltered
        let all_filters = HistoryFilters::build(None, None, None, Some("all"), None).unwrap();
        let all_page = read_history_blocking(dir.path().to_path_buf(), all_filters, 0, 20).unwrap();
        assert_eq!(all_page.total, 7);

        // Export with module filter writes only matching lines and records # Module header
        let dest = dir.path().join("tidal-only.txt");
        let export_filters =
            HistoryFilters::build(None, None, None, Some("database"), None).unwrap();
        let exported =
            export_history_blocking(dir.path().to_path_buf(), export_filters, dest.clone())
                .unwrap();
        assert_eq!(exported.exported_count, 1);
        let content = std::fs::read_to_string(&dest).unwrap();
        assert!(
            content.contains("# Module: database"),
            "header should record module: {content}"
        );
        assert!(content.contains("Slow SQLite query"));
        assert!(!content.contains("Tidal sync ok"));
        assert!(!content.contains("Qobuz stream ready"));
    }

    #[test]
    fn benchmark_200k_log_history_before_vs_after() {
        let dir = tempfile::tempdir().unwrap();
        let files_count = 10usize;
        let lines_per_file = 20_000usize;
        let base_ts = DateTime::parse_from_rfc3339("2026-10-01T00:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);

        for f in 0..files_count {
            let file_path = if f + 1 == files_count {
                dir.path().join("syncify-dev.log")
            } else {
                dir.path().join(format!("syncify-dev.rot{f:02}.log"))
            };
            let file = std::fs::File::create(&file_path).unwrap();
            let mut writer = BufWriter::new(file);
            for i in 0..lines_per_file {
                let global_idx = f * lines_per_file + i;
                let ts = base_ts + chrono::Duration::seconds(global_idx as i64);
                let (level, msg) = if global_idx % 200 == 0 {
                    (
                        "ERROR",
                        format!(
                            "Timeout syncing track {global_idx} {{\"code\": 504, \"attempt\": 3}}"
                        ),
                    )
                } else if global_idx % 10 == 0 {
                    ("WARN", format!("Slow chunk {global_idx} {{\"kbps\": 128}}"))
                } else {
                    ("INFO", format!("Processed track item {global_idx}"))
                };
                writeln!(
                    writer,
                    "[{}] [{}] [Worker] [syncify_tauri::worker] {}",
                    ts.to_rfc3339(),
                    level,
                    msg
                )
                .unwrap();
            }
            writer.flush().unwrap();
        }

        // Scenario 1: Page 1 (offset = 0, limit = 500)
        let f_page1 = HistoryFilters::build(None, None, None, None, None).unwrap();
        let t0 = std::time::Instant::now();
        let base_p1 = baseline_read_history(dir.path(), &f_page1, 0, 500);
        let base_p1_ms = t0.elapsed().as_secs_f64() * 1000.0;

        reset_test_counters();
        let t1 = std::time::Instant::now();
        let opt_p1 = read_history_blocking(dir.path().to_path_buf(), f_page1, 0, 500).unwrap();
        let opt_p1_ms = t1.elapsed().as_secs_f64() * 1000.0;
        let (_p1_json, p1_md5) = read_test_counters();
        assert_eq!(opt_p1, base_p1);
        assert_eq!(p1_md5, 500);

        // Scenario 2: Filtered search (level = error, query = timeout)
        let f_search =
            HistoryFilters::build(None, None, Some("error"), None, Some("timeout")).unwrap();
        let t2 = std::time::Instant::now();
        let base_search = baseline_read_history(dir.path(), &f_search, 0, 500);
        let base_search_ms = t2.elapsed().as_secs_f64() * 1000.0;

        reset_test_counters();
        let t3 = std::time::Instant::now();
        let opt_search = read_history_blocking(dir.path().to_path_buf(), f_search, 0, 500).unwrap();
        let opt_search_ms = t3.elapsed().as_secs_f64() * 1000.0;
        let (_s_json, s_md5) = read_test_counters();
        assert_eq!(opt_search, base_search);
        assert_eq!(s_md5, 500);

        // Scenario 3: Range export (middle 3 files: ~60,000 lines)
        let range_from = (base_ts + chrono::Duration::seconds(60_000)).to_rfc3339();
        let range_to = (base_ts + chrono::Duration::seconds(119_999)).to_rfc3339();
        let f_export =
            HistoryFilters::build(Some(&range_from), Some(&range_to), None, None, None).unwrap();
        let base_export_path = dir.path().join("bench_base.txt");
        let opt_export_path = dir.path().join("bench_opt.txt");

        let t4 = std::time::Instant::now();
        let base_exp = baseline_export_history(dir.path(), &f_export, &base_export_path);
        let base_exp_ms = t4.elapsed().as_secs_f64() * 1000.0;

        let t5 = std::time::Instant::now();
        let opt_exp =
            export_history_blocking(dir.path().to_path_buf(), f_export, opt_export_path.clone())
                .unwrap();
        let opt_exp_ms = t5.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(opt_exp.exported_count, base_exp.exported_count);
        assert_eq!(opt_exp.exported_count, 60_000);

        println!(
            "200k-line benchmark (ms): page1 baseline={base_p1_ms:.1}ms opt={opt_p1_ms:.1}ms ({:.1}x) | filtered baseline={base_search_ms:.1}ms opt={opt_search_ms:.1}ms ({:.1}x) | range_export baseline={base_exp_ms:.1}ms opt={opt_exp_ms:.1}ms ({:.1}x)",
            base_p1_ms / opt_p1_ms.max(0.001),
            base_search_ms / opt_search_ms.max(0.001),
            base_exp_ms / opt_exp_ms.max(0.001),
        );
    }
}
