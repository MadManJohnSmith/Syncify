//! S189-Fase-0 / S198 — Shared import pagination policy.
//!
//! Generalizes the S187 Tidal semantics to every importer:
//! - Advance by the REAL page length (a short page is not the end when a
//!   provider total is known; server-side filtering can shrink pages).
//! - Stop as soon as `offset + page_len >= total` when the provider declared
//!   a total, taking the MAX of declared and observed totals.
//! - Without any total, stop on the first short page (classic offset paging).
//! - A zero-length page always ends pagination (defensive: avoids infinite
//!   loops against misbehaving endpoints).
//!
//! Pure decision logic only: each caller keeps its own fetch loop (response
//! types differ per service) but termination/advancement decisions live here
//! so they are unit-testable and identical across the 6 services.

/// Decide whether pagination continues and at which offset.
///
/// * `current_offset` — offset used for the page just received.
/// * `page_len` — number of items actually received in that page.
/// * `requested_limit` — limit the caller asked for (needed to detect a short
///   page when the endpoint exposes no total).
/// * `provider_total` — best-known total: max(provider-declared, locally
///   declared fallback). `None` when the endpoint exposes no total at all.
///
/// Returns `Some(next_offset)` to continue or `None` when done.
pub fn next_offset(
    current_offset: i32,
    page_len: i32,
    requested_limit: i32,
    provider_total: Option<i64>,
) -> Option<i32> {
    if page_len <= 0 {
        return None;
    }
    if let Some(total) = provider_total {
        if total > 0 && current_offset as i64 + page_len as i64 >= total {
            return None;
        }
        return Some(current_offset + page_len);
    }
    // No total known: continue only while pages come back full; a short page
    // is the natural end (legacy semantics for endpoints without totals).
    if page_len < requested_limit {
        return None;
    }
    Some(current_offset + page_len)
}

/// True when a page shorter than the requested limit should be surfaced as a
/// coverage gap even though pagination continues (S187 warn-and-continue).
///
/// If `current_offset + page_len >= provider_total`, the short page is simply
/// the natural end of the collection and NOT a gap.
pub fn is_short_page(
    current_offset: i32,
    page_len: i32,
    requested_limit: i32,
    provider_total: Option<i64>,
) -> bool {
    if page_len <= 0 || page_len >= requested_limit {
        return false;
    }
    match provider_total {
        Some(total) if total > 0 => (current_offset as i64 + page_len as i64) < total,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_page_and_total_policy_decides_next_offset() {
        // (offset actual, largo de página, límite pedido, total del proveedor, siguiente offset)
        let cases = [
            // Server filtered 2 items out of a 100-page; total still far away.
            (0, 98, 100, Some(500), Some(98)),
            // 400 + 30 = 430 < 500 → still one more page to request.
            (400, 30, 100, Some(500), Some(430)),
            (430, 70, 100, Some(500), None),
            // Sin total: página llena continúa, página corta termina.
            (0, 50, 50, None, Some(50)),
            (50, 49, 50, None, None),
        ];
        for (offset, page_len, limit, total, expected) in cases {
            assert_eq!(
                next_offset(offset, page_len, limit, total),
                expected,
                "offset={offset}, page_len={page_len}, limit={limit}, total={total:?}"
            );
        }
    }

    #[test]
    fn short_page_detection_matches_s187_gap_reporting() {
        // Gap mid-stream: offset 0 + 98 items < total 500
        assert!(is_short_page(0, 98, 100, Some(500)));
        // Full page: no gap
        assert!(!is_short_page(0, 100, 100, Some(500)));
        // Natural end of collection: offset 100 + 50 items == total 150 (NOT a gap)
        assert!(!is_short_page(100, 50, 100, Some(150)));
        // Overshoot/exact end: offset 100 + 50 items >= total 140 (NOT a gap)
        assert!(!is_short_page(100, 50, 100, Some(140)));
        // Premature short page before total: offset 100 + 30 items < total 150 (IS a gap)
        assert!(is_short_page(100, 30, 100, Some(150)));
        // No total: no gap verdict
        assert!(
            !is_short_page(0, 98, 100, None),
            "no total → no gap verdict"
        );
        // Empty page: ends pagination, not a gap
        assert!(
            !is_short_page(0, 0, 100, Some(500)),
            "empty page ends, not a gap"
        );
    }
}

/// S189-Fase-2: continuation decision for cursor-paginated endpoints
/// (Spotify `/me/following`). Mirrors the S187 semantics generalized in
/// [`next_offset`]: when the provider declares a total, trust it over page
/// length; otherwise a full page with a non-empty cursor continues and a
/// short page terminates.
pub fn next_cursor(
    after: Option<String>,
    page_len: usize,
    requested_limit: i32,
    declared_total: Option<i64>,
    imported_so_far: u64,
) -> Option<String> {
    let cursor = after?;
    if cursor.is_empty() {
        return None;
    }
    match declared_total {
        Some(total) if total > 0 => {
            if imported_so_far < total as u64 {
                Some(cursor)
            } else {
                None
            }
        }
        _ => {
            if page_len >= requested_limit.max(1) as usize {
                Some(cursor)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn test_next_cursor_uses_declared_total_over_short_page() {
        // (cursor, largo de página, límite, total declarado, importados, esperado)
        let cases = [
            // Sin total: una página corta termina.
            (Some("abc".into()), 30, 50, None, 30, None),
            // Total 120, importados 80 de dos páginas (50+30): seguir aunque la
            // página sea corta porque el proveedor dice que quedan más.
            (
                Some("xyz".into()),
                30,
                50,
                Some(120),
                80,
                Some("xyz".to_string()),
            ),
        ];
        for (after, page_len, limit, total, imported, expected) in cases {
            assert_eq!(
                next_cursor(after.clone(), page_len, limit, total, imported),
                expected,
                "after={after:?}, page_len={page_len}, total={total:?}, imported={imported}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// TASK-103: Catalog preview detection, placeholder filtering & stub ingestion
// ---------------------------------------------------------------------------

/// Threshold in milliseconds under which a track is classified as a preview/snippet (30 seconds).
pub const PREVIEW_DURATION_THRESHOLD_MS: i64 = 30_000;

/// Return whether the given duration in milliseconds represents a preview track (< 30s and > 0s).
#[cfg(test)]
pub fn is_preview_duration(duration_ms: i64) -> bool {
    duration_ms > 0 && duration_ms < PREVIEW_DURATION_THRESHOLD_MS
}

/// Evaluation outcome for track duration during catalog ingestion.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackDurationClassification {
    /// Valid full track (>= 30 seconds)
    FullTrack,
    /// Preview track (< 30 seconds and > 0 seconds)
    Preview,
    /// Invalid or zero duration (<= 0 seconds or missing)
    InvalidOrZero,
}

/// Classify track duration for ingestion decisions.
#[cfg(test)]
pub fn classify_track_duration(duration_ms: Option<i64>) -> TrackDurationClassification {
    match duration_ms {
        Some(d) if d >= PREVIEW_DURATION_THRESHOLD_MS => TrackDurationClassification::FullTrack,
        Some(d) if d > 0 => TrackDurationClassification::Preview,
        _ => TrackDurationClassification::InvalidOrZero,
    }
}

/// Check if a title matches known junk or placeholder patterns.
pub fn is_placeholder_title(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    if t.is_empty() {
        return true;
    }
    if t == "unavailable" || t == "unknown" || t == "unknown title" || t == "unknown track" {
        return true;
    }
    if t == "track" {
        return true;
    }
    if let Some(rest) = t.strip_prefix("track") {
        let rest = rest.trim();
        if !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_digit() || c == '#' || c == '-' || c == '.')
        {
            return true;
        }
    }
    if let Some(rest) = t.strip_prefix("unknown") {
        let rest = rest.trim();
        if rest.is_empty()
            || rest == "track"
            || rest == "title"
            || rest
                .chars()
                .all(|c| c.is_ascii_digit() || c == '#' || c == '-' || c == '.')
        {
            return true;
        }
    }
    false
}

/// Decide if track should be rejected or marked as preview during ingestion.
///
/// * `duration_ms` — track duration in milliseconds.
/// * `reject_previews` — if true, preview tracks will return an `Err`.
///
/// Returns `Ok(is_preview)` where `is_preview` is true if duration < 30s.
#[cfg(test)]
pub fn evaluate_track_ingest_preview(
    duration_ms: Option<i64>,
    reject_previews: bool,
) -> Result<bool, &'static str> {
    match classify_track_duration(duration_ms) {
        TrackDurationClassification::FullTrack => Ok(false),
        TrackDurationClassification::Preview => {
            if reject_previews {
                Err("Track rejected: duration is less than 30 seconds (preview)")
            } else {
                Ok(true)
            }
        }
        TrackDurationClassification::InvalidOrZero => {
            if reject_previews {
                Err("Track rejected: invalid or zero duration")
            } else {
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
mod preview_stub_tests {
    use super::*;

    #[test]
    fn test_preview_duration_classification() {
        assert_eq!(
            classify_track_duration(Some(35_000)),
            TrackDurationClassification::FullTrack
        );
        assert_eq!(
            classify_track_duration(Some(30_000)),
            TrackDurationClassification::FullTrack
        );
        assert_eq!(
            classify_track_duration(Some(29_999)),
            TrackDurationClassification::Preview
        );
        assert_eq!(
            classify_track_duration(Some(1)),
            TrackDurationClassification::Preview
        );
        assert_eq!(
            classify_track_duration(Some(0)),
            TrackDurationClassification::InvalidOrZero
        );
        assert_eq!(
            classify_track_duration(Some(-100)),
            TrackDurationClassification::InvalidOrZero
        );
        assert_eq!(
            classify_track_duration(None),
            TrackDurationClassification::InvalidOrZero
        );
    }

    #[test]
    fn test_is_placeholder_title() {
        assert!(is_placeholder_title(""));
        assert!(is_placeholder_title("   "));
        assert!(is_placeholder_title("Unavailable"));
        assert!(is_placeholder_title("unavailable"));
        assert!(is_placeholder_title("Unknown"));
        assert!(is_placeholder_title("Unknown Track"));
        assert!(is_placeholder_title("Track 01"));
        assert!(is_placeholder_title("Track 9"));
        assert!(!is_placeholder_title("Track of My Tears"));
    }
}

// ---------------------------------------------------------------------------
// TASK-108: Added_at normalization and Apple Music pagination helpers
// ---------------------------------------------------------------------------

/// Normalizes a library entry `added_at` string.
///
/// Guarantees that `added_at` is NEVER null, empty, or epoch 1970 (`1970-01-01...`).
/// If a valid RFC 3339 or ISO 8601 date is provided, it is returned (standardized to UTC RFC 3339).
/// If missing, empty, epoch 0/1970, or unparseable, defaults to `chrono::Utc::now().to_rfc3339()`.
pub fn normalize_added_at(raw_added_at: Option<&str>) -> String {
    let raw = match raw_added_at {
        Some(s) => s.trim(),
        None => return chrono::Utc::now().to_rfc3339(),
    };

    if raw.is_empty() || raw == "0" || raw.starts_with("1970-01-01") {
        return chrono::Utc::now().to_rfc3339();
    }

    // Try parsing as RFC 3339 / ISO 8601 with offset
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        let utc: chrono::DateTime<chrono::Utc> = dt.with_timezone(&chrono::Utc);
        if utc.timestamp() <= 86400 {
            return chrono::Utc::now().to_rfc3339();
        }
        return utc.to_rfc3339();
    }

    // Try parsing as NaiveDateTime: "YYYY-MM-DD HH:MM:SS" or "YYYY-MM-DDTHH:MM:SS"
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S"))
    {
        let dt = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc);
        if dt.timestamp() <= 86400 {
            return chrono::Utc::now().to_rfc3339();
        }
        return dt.to_rfc3339();
    }

    // Try parsing as NaiveDate: "YYYY-MM-DD"
    if let Ok(naive_date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        if let Some(naive_dt) = naive_date.and_hms_opt(0, 0, 0) {
            let dt =
                chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive_dt, chrono::Utc);
            if dt.timestamp() <= 86400 {
                return chrono::Utc::now().to_rfc3339();
            }
            return dt.to_rfc3339();
        }
    }

    // Try parsing as numeric timestamp (epoch seconds or millis)
    if let Ok(num) = raw.parse::<i64>() {
        if num > 1_000_000_000_000 {
            // milliseconds
            if let Some(dt) = chrono::DateTime::from_timestamp_millis(num) {
                return dt.to_rfc3339();
            }
        } else if num > 86400 {
            // seconds
            if let Some(dt) = chrono::DateTime::from_timestamp(num, 0) {
                return dt.to_rfc3339();
            }
        }
    }

    // Fallback to current timestamp
    chrono::Utc::now().to_rfc3339()
}

/// Normalizes a provider-supplied playlist track `added_at` timestamp to UTC RFC 3339
/// (`YYYY-MM-DDTHH:MM:SSZ`) without ever fabricating a timestamp.
///
/// Returns `None` (`NULL`) when the input is missing, empty, an epoch sentinel
/// (`0` / `1970-01-01...`), or unparseable.
pub fn normalize_optional_added_at(raw_added_at: Option<&str>) -> Option<String> {
    let raw = raw_added_at?.trim();
    if raw.is_empty() || raw == "0" || raw.starts_with("1970-01-01") {
        return None;
    }

    let format_utc = |dt: chrono::DateTime<chrono::Utc>| -> Option<String> {
        if dt.timestamp() <= 86400 {
            return None;
        }
        Some(dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    };

    // 1. RFC 3339 (Spotify, Apple Music, ISO-8601 with colon offset or trailing Z).
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return format_utc(dt.with_timezone(&chrono::Utc));
    }

    // 2. ISO-8601 with non-colon numeric timezone offset (Tidal: `2024-05-25T14:02:45.798+0000`).
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(raw, fmt) {
            return format_utc(dt.with_timezone(&chrono::Utc));
        }
    }

    // 3. Naive UTC datetime (`YYYY-MM-DD HH:MM:SS` or `YYYY-MM-DDTHH:MM:SS[.fff]`).
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            return format_utc(chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(
                naive,
                chrono::Utc,
            ));
        }
    }

    // 4. Date-only (`YYYY-MM-DD`).
    if let Ok(naive_date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        if let Some(naive_dt) = naive_date.and_hms_opt(0, 0, 0) {
            return format_utc(chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(
                naive_dt,
                chrono::Utc,
            ));
        }
    }

    // 5. Numeric Unix timestamp string (seconds or milliseconds).
    if let Ok(num) = raw.parse::<i64>() {
        return normalize_optional_unix_added_at(Some(num));
    }

    None
}

/// Normalizes an optional Unix timestamp (seconds or milliseconds) to UTC RFC 3339
/// (`YYYY-MM-DDTHH:MM:SSZ`), returning `None` for missing, zero, or 1970-sentinel values.
pub fn normalize_optional_unix_added_at(ts: Option<i64>) -> Option<String> {
    let num = ts?;
    let dt = if num > 1_000_000_000_000 {
        chrono::DateTime::from_timestamp_millis(num)?
    } else if num > 86400 {
        chrono::DateTime::from_timestamp(num, 0)?
    } else {
        return None;
    };
    if dt.timestamp() <= 86400 {
        return None;
    }
    Some(dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Extract the `offset` parameter from an Apple Music `next` URL (e.g. `/v1/me/library/songs?offset=100`).
pub fn parse_apple_music_next_offset(next_url: &str) -> Option<i32> {
    if let Some(pos) = next_url.find("offset=") {
        let after = &next_url[pos + 7..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<i32>().ok()
    } else {
        None
    }
}

/// TASK-108: Continuation decision for Apple Music paginated endpoints.
///
/// Handles Apple Music's `next` relative/absolute URLs as well as offset-based pagination.
/// - If `page_len <= 0`, terminates (`None`).
/// - If `next_url` is provided:
///     * Extracts `offset` from the query string if present and greater than `current_offset`.
///     * Otherwise advances by `current_offset + page_len`.
/// - If `next_url` is `None`:
///     * Uses the canonical `next_offset` logic (using `provider_total` or stopping on short page).
pub fn next_apple_music_offset(
    current_offset: i32,
    page_len: i32,
    requested_limit: i32,
    next_url: Option<&str>,
    provider_total: Option<i64>,
) -> Option<i32> {
    if page_len <= 0 {
        return None;
    }

    if let Some(url) = next_url {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            if let Some(extracted) = parse_apple_music_next_offset(trimmed) {
                if extracted > current_offset {
                    return Some(extracted);
                }
            }
            return Some(current_offset + page_len);
        }
    }

    next_offset(current_offset, page_len, requested_limit, provider_total)
}

#[cfg(test)]
mod task_108_tests {
    use super::*;

    #[test]
    fn test_normalize_added_at_replaces_1970_epoch() {
        let before = chrono::Utc::now() - chrono::Duration::minutes(5);

        let res_epoch = normalize_added_at(Some("1970-01-01T00:00:00Z"));
        let parsed_epoch = chrono::DateTime::parse_from_rfc3339(&res_epoch)
            .unwrap_or_else(|e| panic!("1970 epoch no es RFC3339 válido ({res_epoch}): {e}"));
        assert!(
            parsed_epoch.with_timezone(&chrono::Utc) > before,
            "Must replace 1970 epoch: {res_epoch}"
        );

        let res_zero = normalize_added_at(Some("0"));
        let parsed_zero = chrono::DateTime::parse_from_rfc3339(&res_zero)
            .unwrap_or_else(|e| panic!("0 epoch no es RFC3339 válido ({res_zero}): {e}"));
        assert!(
            parsed_zero.with_timezone(&chrono::Utc) > before,
            "Must replace 0 epoch: {res_zero}"
        );
    }

    #[test]
    fn test_next_apple_music_offset_follows_next_url() {
        assert_eq!(
            next_apple_music_offset(0, 100, 100, Some("/v1/me/library/songs?offset=100"), None),
            Some(100)
        );
        assert_eq!(
            next_apple_music_offset(100, 100, 100, Some("/v1/me/library/songs?offset=200"), None),
            Some(200)
        );
        // Next URL without explicit offset advances by page length
        assert_eq!(
            next_apple_music_offset(0, 50, 50, Some("/v1/me/library/playlists/next"), None),
            Some(50)
        );
        // Empty page terminates even with next url
        assert_eq!(
            next_apple_music_offset(100, 0, 100, Some("/v1/me/library/songs?offset=200"), None),
            None
        );
        // Fallback to next_offset when next_url is None
        assert_eq!(next_apple_music_offset(0, 50, 100, None, Some(50)), None);
        assert_eq!(
            next_apple_music_offset(0, 100, 100, None, Some(300)),
            Some(100)
        );
    }
}
