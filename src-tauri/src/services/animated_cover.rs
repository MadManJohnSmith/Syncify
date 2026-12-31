//! Motion / Animated Cover Art Downloader & Converter for `src-tauri`
//!
//! Fuentes, en orden:
//! 1. Apple Music: token (JWT) del bundle JS del web player -> iTunes Search
//!    -> Catálogo con `editorialVideo` (HLS .m3u8) probando storefronts.
//! 2. Tidal (fallback): búsqueda anónima con `x-tidal-token` (bundle público)
//!    -> campo `videoCover` del álbum (UUID) -> MP4 en resources.tidal.com.
//!
//! Pipeline común:
//! 3. Convierte el stream a sidecars WebP animado (`cover.webp`,
//!    `cover.animated.webp`) con ffmpeg.
//! 4. Preserva la portada JPEG estándar dentro del FLAC, manteniendo el
//!    artwork animado puramente como sidecar externo.

use futures::StreamExt;
use reqwest::Client;
use std::path::{Path, PathBuf};
use syncify_core_domain::byte_validators::ImageByteValidator;
use syncify_core_domain::metadata::find_ascii_case_insensitive;
use tracing::{debug, info, warn};

/// Explicit Animated Cover Resolution Status
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnimatedCoverStatus {
    Success(PathBuf),
    NotFound,
    SourceUnavailable(String),
    Failed(String),
}

/// Redact sensitive stream/HLS URLs by retaining only the scheme, host, high-level resource type,
/// and a non-reversible truncated SHA-256 hash, stripping all query parameters, tokens,
/// signatures, and cookies.
pub fn redact_stream_url(raw_url: &str) -> String {
    if let Ok(parsed) = reqwest::Url::parse(raw_url) {
        let host = parsed.host_str().unwrap_or("[unknown_host]");
        let path = parsed.path();
        let resource_type = if path.ends_with(".m3u8") {
            "HLS playlist (.m3u8)"
        } else if path.ends_with(".mpd") {
            "DASH manifest (.mpd)"
        } else if path.ends_with(".mp4") || path.ends_with(".m4v") {
            "Video stream (.mp4)"
        } else if path.ends_with(".webp") {
            "WebP image (.webp)"
        } else if path.ends_with(".js") {
            "JavaScript bundle (.js)"
        } else {
            "Media resource"
        };

        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(raw_url.as_bytes());
        let hash = format!("{:x}", hasher.finalize());
        let short_hash = &hash[..8];

        format!(
            "https://{}/.../{} [id_hash:{}]",
            host, resource_type, short_hash
        )
    } else {
        "[REDACTED_STREAM_URL]".to_string()
    }
}

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// Session-level Apple Music Developer Token cache with TTL (12 hours)
static CACHED_APPLE_MUSIC_TOKEN: RwLock<Option<(String, Instant)>> = RwLock::new(None);

/// Clear the Apple Music token cache (useful for testing or re-authentication)
#[cfg(any(test, feature = "test-helpers"))]
pub fn clear_apple_music_token_cache() {
    if let Ok(mut guard) = CACHED_APPLE_MUSIC_TOKEN.write() {
        *guard = None;
    }
}

/// Set the Apple Music token in the cache directly
pub fn set_cached_apple_music_token(token: &str) {
    if let Ok(mut guard) = CACHED_APPLE_MUSIC_TOKEN.write() {
        *guard = Some((token.to_string(), Instant::now()));
    }
}

/// Get the currently cached Apple Music token if valid
pub fn get_cached_apple_music_token() -> Option<String> {
    if let Ok(guard) = CACHED_APPLE_MUSIC_TOKEN.read() {
        if let Some((ref token, ref instant)) = *guard {
            if instant.elapsed() < Duration::from_secs(12 * 3600) {
                return Some(token.clone());
            }
        }
    }
    None
}

/// Extract Apple Music developer token (JWT) from the web player JavaScript bundle with session-level caching.
pub async fn extract_apple_music_token(client: &Client) -> Option<String> {
    if let Some(cached) = get_cached_apple_music_token() {
        return Some(cached);
    }

    use regex::Regex;

    info!("[AnimatedCover] Extracting Apple Music web player token...");

    // Step 1: Fetch music.apple.com to find JS bundle URL
    let page = match client
        .get("https://music.apple.com/")
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => res.text().await.unwrap_or_default(),
        _ => {
            warn!("[AnimatedCover] Failed to fetch music.apple.com");
            return None;
        }
    };

    // Step 2: Find JS bundle path (index-legacy~*.js, index-*.js, web-player-*.js)
    let js_re = match Regex::new(r#"(/assets/(?:index|web-player|app)[^"'\s>]+\.js)"#)
        .or_else(|_| Regex::new(r#"(/assets/[^"'\s>]+\.js)"#))
    {
        Ok(re) => re,
        Err(_) => return None,
    };
    let js_path = match js_re.captures(&page).and_then(|c| c.get(1)) {
        Some(m) => m.as_str(),
        None => return None,
    };

    let js_url = format!("https://music.apple.com{}", js_path);
    debug!(
        "[AnimatedCover] Fetching JS bundle from: {}",
        redact_stream_url(&js_url)
    );

    // Step 3: Download JS bundle and extract JWT token
    let js_content = match client
        .get(&js_url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => res.text().await.unwrap_or_default(),
        _ => {
            warn!("[AnimatedCover] Failed to download JS bundle");
            return None;
        }
    };

    let token_re = match Regex::new(r"eyJ[A-Za-z0-9_-]+\.eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+") {
        Ok(re) => re,
        Err(_) => return None,
    };

    for cap in token_re.find_iter(&js_content) {
        let token = cap.as_str();
        if token.starts_with("eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ") {
            info!("[AnimatedCover] Successfully extracted Apple Music WebPlayKid token");
            set_cached_apple_music_token(token);
            return Some(token.to_string());
        }
    }

    if let Some(cap) = token_re.find(&js_content) {
        let token = cap.as_str().to_string();
        info!("[AnimatedCover] Using fallback JWT token from Apple Music JS bundle");
        set_cached_apple_music_token(&token);
        return Some(token);
    }

    warn!("[AnimatedCover] No JWT token found in Apple Music JS bundle");
    None
}

/// Cached album animated cover entry.
/// Only confirmed outcomes (`Bytes` or confirmed `NotFound`) are ever cached;
/// transient errors (`SourceUnavailable`, `Failed`) are never cached.
#[derive(Debug, Clone)]
enum CachedAlbumCover {
    Bytes(Vec<u8>),
    NotFound,
}

/// Album-level cache for motion covers (prevents duplicate queries for multiple tracks in the same album)
static ANIMATED_COVER_ALBUM_CACHE: RwLock<Option<HashMap<String, CachedAlbumCover>>> =
    RwLock::new(None);

/// Per-album in-flight locks so concurrent tracks of the same album coalesce
/// onto a single API lookup instead of firing duplicate bursts.
static ALBUM_INFLIGHT_LOCKS: std::sync::LazyLock<
    std::sync::Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

fn album_inflight_lock(cache_key: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    let mut map = ALBUM_INFLIGHT_LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(cache_key.to_string())
        .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Clear the album-level animated cover cache (useful for testing)
#[cfg(any(test, feature = "test-helpers"))]
pub fn clear_animated_cover_cache() {
    if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
        *guard = Some(HashMap::new());
    }
}

/// Set an animated cover in the album-level cache directly (useful for testing)
#[cfg(any(test, feature = "test-helpers"))]
pub fn set_cached_animated_cover_bytes(artist: &str, album: &str, bytes: Vec<u8>) {
    let cache_key = album_cache_key(artist, album);
    if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
        let cache = guard.get_or_insert_with(HashMap::new);
        cache.insert(cache_key, CachedAlbumCover::Bytes(bytes));
    }
}

fn album_cache_key(artist: &str, album: &str) -> String {
    format!(
        "{}:::{}",
        artist.to_lowercase().trim(),
        album.to_lowercase().trim()
    )
}

/// Global rate limiter and cooldown gate shared across all Apple Music / iTunes
/// animated-cover lookups (downloads, sweep, and playback covers).
#[derive(Debug)]
struct MotionCoverGate {
    next_slot: Instant,
    cooldown_until: Option<Instant>,
    consecutive_busy: u32,
    cooldown_epoch: u64,
    warned_cooldown_epoch: u64,
    min_interval: Duration,
}

const MOTION_MIN_INTERVAL: Duration = Duration::from_millis(350);
const MOTION_BASE_COOLDOWN: Duration = Duration::from_secs(5);
const MOTION_MAX_COOLDOWN: Duration = Duration::from_secs(120);
const MOTION_MAX_INLINE_WAIT: Duration = Duration::from_secs(10);

impl MotionCoverGate {
    fn new(now: Instant) -> Self {
        Self {
            next_slot: now,
            cooldown_until: None,
            consecutive_busy: 0,
            cooldown_epoch: 0,
            warned_cooldown_epoch: 0,
            min_interval: MOTION_MIN_INTERVAL,
        }
    }

    fn cooldown_remaining(&mut self, now: Instant) -> Option<Duration> {
        let until = self.cooldown_until?;
        if now < until {
            Some(until - now)
        } else {
            self.cooldown_until = None;
            None
        }
    }

    fn take_cooldown_warning(&mut self, now: Instant) -> Option<Duration> {
        let remaining = self.cooldown_remaining(now)?;
        if self.warned_cooldown_epoch == self.cooldown_epoch {
            return None;
        }
        self.warned_cooldown_epoch = self.cooldown_epoch;
        Some(remaining)
    }

    fn reserve(&mut self, now: Instant) -> Result<Duration, Duration> {
        if let Some(remaining) = self.cooldown_remaining(now) {
            return Err(remaining);
        }
        let slot = self.next_slot.max(now);
        self.next_slot = slot + self.min_interval;
        Ok(slot - now)
    }

    fn observe(&mut self, busy: bool, retry_after: Option<Duration>, now: Instant) {
        if !busy {
            self.consecutive_busy = 0;
            return;
        }
        let starting_new_window = self.cooldown_until.is_none_or(|until| now >= until);
        let factor = 1u32 << self.consecutive_busy.min(5);
        let exp_cooldown = (MOTION_BASE_COOLDOWN * factor).min(MOTION_MAX_COOLDOWN);
        let cooldown = match retry_after {
            Some(ra) if !ra.is_zero() => ra.clamp(Duration::from_secs(1), MOTION_MAX_COOLDOWN),
            _ => exp_cooldown,
        };
        self.consecutive_busy = self.consecutive_busy.saturating_add(1);
        self.cooldown_until = Some(now + cooldown);
        self.next_slot = self.next_slot.max(now + cooldown);
        if starting_new_window {
            self.cooldown_epoch = self.cooldown_epoch.wrapping_add(1);
        }
    }

    #[cfg(test)]
    fn reset_for_tests(&mut self, now: Instant, min_interval: Duration) {
        self.next_slot = now;
        self.cooldown_until = None;
        self.consecutive_busy = 0;
        self.min_interval = min_interval;
    }
}

static MOTION_COVER_GATE: std::sync::LazyLock<std::sync::Mutex<MotionCoverGate>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(MotionCoverGate::new(Instant::now())));

fn motion_gate() -> std::sync::MutexGuard<'static, MotionCoverGate> {
    MOTION_COVER_GATE.lock().unwrap_or_else(|e| e.into_inner())
}

async fn acquire_motion_slot(max_inline_wait: Duration) -> Result<(), String> {
    loop {
        let reservation = motion_gate().reserve(Instant::now());
        match reservation {
            Ok(wait) => {
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                return Ok(());
            }
            Err(remaining) => {
                let should_warn = motion_gate()
                    .take_cooldown_warning(Instant::now())
                    .is_some();
                if !max_inline_wait.is_zero() && remaining <= max_inline_wait {
                    if should_warn {
                        warn!(
                            cooldown_secs = remaining.as_secs().max(1),
                            "[AnimatedCover] Apple Music / iTunes rate limited; waiting for cooldown"
                        );
                    }
                    tokio::time::sleep(remaining).await;
                    continue;
                }
                if should_warn {
                    warn!(
                        cooldown_secs = remaining.as_secs().max(1),
                        "[AnimatedCover] Apple Music / iTunes in cooldown; deferring animated cover lookup"
                    );
                }
                return Err(format!(
                    "Apple Music / iTunes rate limited; lookups paused for {}s",
                    remaining.as_secs().max(1)
                ));
            }
        }
    }
}

fn observe_motion_http_status(status: reqwest::StatusCode, headers: &reqwest::header::HeaderMap) {
    let code = status.as_u16();
    let busy = code == 429 || code == 503 || code == 403;
    let retry_after = busy
        .then(|| crate::services::rate_limiter::retry_after_delay(headers, Duration::ZERO))
        .filter(|d| !d.is_zero());
    motion_gate().observe(busy, retry_after, Instant::now());
}

/// Registered DB pool for durably recording albums whose animated cover lookup
/// hit a transient error so the background worker retries and embeds them later.
static PENDING_COVER_DB: RwLock<Option<sqlx::SqlitePool>> = RwLock::new(None);
static PENDING_COVER_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// Register the application database pool so transient animated cover errors
/// during downloads are durably queued for background retry and FLAC embedding.
pub fn register_pending_db(db: sqlx::SqlitePool) {
    if let Ok(mut guard) = PENDING_COVER_DB.write() {
        *guard = Some(db);
    }
}

fn pending_db() -> Option<sqlx::SqlitePool> {
    PENDING_COVER_DB.read().ok().and_then(|g| g.clone())
}

/// Record an album in `animated_cover_pending` after a transient lookup error.
pub async fn enqueue_pending_animated_cover(
    db: &sqlx::SqlitePool,
    artist: &str,
    album: &str,
    reason: &str,
) {
    let artist = artist.trim();
    let album = album.trim();
    if artist.is_empty() || album.is_empty() {
        return;
    }
    let res = sqlx::query(
        r#"INSERT INTO animated_cover_pending (artist, album, retry_count, last_error, next_retry_at)
           VALUES (?, ?, 0, ?, datetime('now', '+60 seconds'))
           ON CONFLICT(artist, album) DO UPDATE SET
               last_error = excluded.last_error,
               next_retry_at = CASE
                   WHEN animated_cover_pending.next_retry_at > datetime('now', '+60 seconds')
                       THEN datetime('now', '+60 seconds')
                   ELSE animated_cover_pending.next_retry_at
               END"#,
    )
    .bind(artist)
    .bind(album)
    .bind(reason)
    .execute(db)
    .await;
    if let Err(error) = res {
        debug!(artist, album, %error, "[AnimatedCover] Could not persist pending animated cover retry");
    } else {
        PENDING_COVER_WAKE.notify_one();
    }
}

/// Remove a resolved or confirmed-absent album from `animated_cover_pending`.
pub async fn clear_pending_animated_cover(db: &sqlx::SqlitePool, artist: &str, album: &str) {
    crate::db::write_or_log("animated_cover_pending", sqlx::query(
        "DELETE FROM animated_cover_pending WHERE artist = ? COLLATE NOCASE AND album = ? COLLATE NOCASE",
    )
    .bind(artist.trim())
    .bind(album.trim())
    .execute(db)).await;
}

/// Explicit 3-state lookup result separating confirmed absence from transient failures.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MotionLookupResult<T> {
    Found(T),
    NotFound,
    TransientError(String),
}

/// Base URLs for motion cover providers (overridable in offline tests).
#[derive(Debug, Clone)]
struct MotionApiEndpoints {
    itunes_base: String,
    apple_catalog_base: String,
    tidal_base: String,
}

impl Default for MotionApiEndpoints {
    fn default() -> Self {
        Self {
            itunes_base: "https://itunes.apple.com".to_string(),
            apple_catalog_base: "https://amp-api.music.apple.com".to_string(),
            tidal_base: TIDAL_CATALOG_BASE.to_string(),
        }
    }
}

pub fn strip_album_edition_suffixes(title: &str) -> String {
    let mut cleaned = title.to_string();
    let suffixes = [
        "(Deluxe Edition)",
        "(Deluxe)",
        "(Extended Edition)",
        "(Extended)",
        "(The Complete Edition)",
        "(Complete Edition)",
        "(Special Edition)",
        "[Deluxe Edition]",
        "[Deluxe]",
        "[Extended Edition]",
        "[Extended]",
        "Deluxe Edition",
        "Extended Edition",
        "The Complete Edition",
    ];
    for suf in &suffixes {
        // Buscar sobre `cleaned` (no sobre un to_lowercase()): ese lowercase
        // puede cambiar la longitud en bytes (U+212A, U+0130) y el índice de
        // la copia panicaría al cortar el original.
        if let Some(pos) = find_ascii_case_insensitive(&cleaned, suf) {
            cleaned = cleaned[..pos].trim().to_string();
            break;
        }
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream_line(codec: &str, size: u32, bandwidth: u64) -> String {
        format!(
            "#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=1,BANDWIDTH={bandwidth},CODECS=\"{codec}\",RESOLUTION={size}x{size}\nv/{codec}-{size}-{bandwidth}.m3u8"
        )
    }

    /// Prueba de escritorio de la 0.6.5: FFmpeg abría el máster entero y la
    /// portada tardaba ~25 s (o caía en el límite de 30 s).
    #[test]
    fn hls_variant_is_the_smallest_h264_that_covers_the_artwork() {
        let master = [
            "#EXTM3U".to_string(),
            stream_line("hvc1.2", 768, 1_800_000),
            stream_line("avc1.64", 486, 1_700_000),
            stream_line("avc1.64", 2160, 20_000_000),
            stream_line("avc1.64", 768, 900_000),
            stream_line("avc1.64", 768, 2_400_000),
        ]
        .join("\n");
        let base = reqwest::Url::parse("https://mvod.itunes.apple.com/a/master.m3u8").unwrap();

        assert_eq!(
            pick_hls_variant(&master, &base).map(|url| url.to_string()),
            Some("https://mvod.itunes.apple.com/a/v/avc1.64-768-2400000.m3u8".to_string())
        );
        assert_eq!(
            pick_hls_variant("#EXTM3U\n#EXTINF:6,\nseg0.mp4\n", &base),
            None,
            "un manifiesto que no es máster se usa tal cual"
        );
    }

    /// Con la portada o la marca en la caché no se toca la red: el cliente de
    /// la prueba apunta a un proxy cerrado y cualquier petición fallaría.
    #[tokio::test]
    async fn playback_cover_reuses_the_cache_and_remembers_albums_without_motion() {
        let offline = Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:9").unwrap())
            .build()
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\xf3\x01\0\xf3\x01\0".to_vec();
        webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        for _ in 0..2 {
            webp.extend_from_slice(b"ANMF\x18\0\0\0");
            webp.extend_from_slice(&[0u8; 16]);
            webp.extend_from_slice(b"VP8L\0\0\0\0");
        }
        let riff = (webp.len() as u32 - 8).to_le_bytes();
        webp[4..8].copy_from_slice(&riff);
        assert!(validate_animated_webp_bytes(&webp).is_ok(), "fixture");

        let hit = playback_cover_dir(root.path(), "Artist", "Album");
        std::fs::create_dir_all(&hit).unwrap();
        std::fs::write(hit.join(PLAYBACK_COVER_FILE), &webp).unwrap();
        assert_eq!(
            resolve_playback_animated_cover(&offline, " artist", "ALBUM ", root.path()).await,
            Ok(Some(hit.join(PLAYBACK_COVER_FILE)))
        );

        let miss = playback_cover_dir(root.path(), "Artist", "Other");
        std::fs::create_dir_all(&miss).unwrap();
        std::fs::write(miss.join(PLAYBACK_COVER_MISS), b"").unwrap();
        assert_eq!(
            resolve_playback_animated_cover(&offline, "Artist", "Other", root.path()).await,
            Ok(None)
        );
        assert_eq!(
            resolve_playback_animated_cover(&offline, "Artist", "", root.path()).await,
            Ok(None),
            "sin álbum no hay portada que buscar"
        );
    }

    /// #849: la variante de mayor resolución se prueba primero.
    #[test]
    fn tidal_video_cover_files_prefer_largest_first() {
        assert_eq!(
            TIDAL_VIDEO_COVER_FILES,
            ["origin.mp4", "1280x1280.mp4", "640x640.mp4"]
        );
        let uuid = "d5e48fde-b33c-400a-a632-b1e667731cd4";
        let album = serde_json::json!({ "videoCover": uuid });
        let candidates = extract_tidal_video_candidates(&album);
        let files: Vec<&str> = candidates
            .iter()
            .map(|url| url.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(files, ["origin.mp4", "1280x1280.mp4", "640x640.mp4"]);
    }

    #[test]
    fn test_strip_album_edition_suffixes_is_utf8_safe() {
        // Regresión: el índice venía de to_lowercase() (cambia longitud con
        // U+212A) y se aplicaba sobre el original → "not a char boundary".
        assert_eq!(
            strip_album_edition_suffixes("\u{212A} Deluxe Edition"),
            "\u{212A}"
        );
        assert_eq!(
            strip_album_edition_suffixes("Album (Deluxe Edition)"),
            "Album"
        );
        assert_eq!(strip_album_edition_suffixes("Album [Deluxe]"), "Album");
        assert_eq!(strip_album_edition_suffixes("Album"), "Album");
    }

    #[test]
    fn ffmpeg_args_suppress_banner_for_webp_and_mp4() {
        let webp_args =
            build_ffmpeg_animated_cover_args("https://example.com/master.m3u8", "cover.webp");
        assert!(webp_args.contains(&"-hide_banner"), "{webp_args:?}");

        let mp4_args = build_ffmpeg_webp_to_mp4_args("cover.webp", "animated_cover.mp4");
        assert!(mp4_args.contains(&"-hide_banner"), "{mp4_args:?}");
    }

    #[test]
    fn summarize_ffmpeg_stderr_skips_banner_and_preserves_error_tail() {
        let stderr = b"ffmpeg version 6.1.1 Copyright (c) 2000-2023 the FFmpeg developers\n\
built with gcc 13 (Ubuntu 13.2.0)\n\
configuration: --enable-libwebp --enable-libx264\n\
libavutil      58. 29.100 / 58. 29.100\n\
libavcodec     60. 31.102 / 60. 31.102\n\
[https @ 0x55] HTTP error 403 Forbidden\n\
https://mvod.itunes.apple.com/stream.m3u8: Server returned 403 Forbidden (access denied)\n";

        let summary = summarize_ffmpeg_stderr(stderr);
        assert!(
            !summary.contains("Copyright"),
            "banner must be stripped: {summary}"
        );
        assert!(
            summary.contains("403 Forbidden"),
            "actual error tail must be preserved: {summary}"
        );
    }
}

/// Strip leading and trailing punctuation/ellipses (e.g. "...Like Clockwork" -> "Like Clockwork")
pub fn strip_leading_punctuation(s: &str) -> String {
    s.trim_start_matches(|c: char| {
        c == '.'
            || c == '…'
            || c == '!'
            || c == '?'
            || c == '-'
            || c == '_'
            || c == ':'
            || c.is_whitespace()
    })
    .trim_end_matches(|c: char| {
        c == '.'
            || c == '…'
            || c == '!'
            || c == '?'
            || c == '-'
            || c == '_'
            || c == ':'
            || c.is_whitespace()
    })
    .to_string()
}

/// Normalize text for comparison by replacing unicode ellipsis with dots,
/// stripping edition suffixes, and keeping alphanumeric tokens.
pub fn normalize_for_comparison(s: &str) -> String {
    let un_ellipsed = s.replace('…', "...");
    let cleaned = strip_album_edition_suffixes(&un_ellipsed);
    let stripped = strip_leading_punctuation(&cleaned);
    stripped
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Check if iTunes / Apple Music artist and album match the requested search target
pub fn matches_artist_and_album(
    r_artist: &str,
    r_album: &str,
    target_artist: &str,
    target_album: &str,
) -> bool {
    let norm_r_art = normalize_for_comparison(r_artist);
    let norm_tgt_art = normalize_for_comparison(target_artist);
    let norm_r_alb = normalize_for_comparison(r_album);
    let norm_tgt_alb = normalize_for_comparison(target_album);

    let artist_match = norm_r_art.is_empty()
        || norm_tgt_art.is_empty()
        || norm_r_art.contains(&norm_tgt_art)
        || norm_tgt_art.contains(&norm_r_art);

    let album_match = norm_r_alb == norm_tgt_alb
        || norm_r_alb.contains(&norm_tgt_alb)
        || norm_tgt_alb.contains(&norm_r_alb);

    artist_match && album_match
}

/// Validate whether bytes contain a valid animated WebP image with VP8X, ANIM, and ANMF frames
pub fn validate_animated_webp_bytes(bytes: &[u8]) -> Result<usize, &'static str> {
    match syncify_core_domain::byte_validators::WebpByteValidator::validate_animated_webp(bytes) {
        Ok(info) => Ok(info.anmf_frame_count),
        Err(syncify_core_domain::byte_validators::WebpValidationError::TooSmall { .. }) => {
            Err("WebP data too small (< 30 bytes)")
        }
        Err(syncify_core_domain::byte_validators::WebpValidationError::InvalidRiffHeader)
        | Err(syncify_core_domain::byte_validators::WebpValidationError::InvalidWebpHeader) => {
            Err("Not a valid RIFF WEBP container")
        }
        Err(syncify_core_domain::byte_validators::WebpValidationError::MissingVp8xChunk)
        | Err(syncify_core_domain::byte_validators::WebpValidationError::AnimationBitNotSet) => {
            Err("WebP does not declare VP8X animation flag")
        }
        Err(syncify_core_domain::byte_validators::WebpValidationError::NoAnmfFramesFound) => {
            Err("WebP contains 0 ANMF animation frames")
        }
        Err(_) => Err("Invalid animated WebP"),
    }
}

/// Authorized protocols for FFmpeg HLS stream ingestion [SEC-015].
pub const FFMPEG_HLS_PROTOCOL_WHITELIST: &str = "https,tls,tcp";

/// Validate an animated-artwork stream URL [SEC-015 / TASK-99].
///
/// Ensures:
/// 1. The URL is syntactically valid and can be parsed by `reqwest::Url`.
/// 2. The URL scheme is strictly HTTPS (`url.scheme() == "https"`).
/// 3. The host is present and belongs to authorized media domains:
///    `apple.com` / `*.apple.com`, `mzstatic.com` / `*.mzstatic.com` (Apple
///    Music HLS) or `tidal.com` / `*.tidal.com` (Tidal motion-cover MP4s),
///    case-insensitive.
/// 4. Disallows dangerous protocols (`file://`, `http://`, `concat:`, `gopher://`, etc.)
///    preventing SSRF and local file inclusion when passed to FFmpeg.
pub fn validate_hls_stream_url(m3u8_url: &str) -> Result<reqwest::Url, String> {
    validate_hls_stream_url_opts(m3u8_url, false)
}

/// Helper specifically for testing or local development environments to validate
/// stream URLs allowing loopback/localhost.
#[cfg(any(test, feature = "test-helpers"))]
pub fn validate_hls_stream_url_for_test(m3u8_url: &str) -> Result<reqwest::Url, String> {
    validate_hls_stream_url_opts(m3u8_url, true)
}

/// Validate an Apple Music animated artwork HLS stream URL with configurable loopback permission.
pub fn validate_hls_stream_url_opts(
    m3u8_url: &str,
    allow_loopback: bool,
) -> Result<reqwest::Url, String> {
    let trimmed = m3u8_url.trim();
    if trimmed.is_empty() {
        return Err("HLS stream URL cannot be empty".to_string());
    }

    let url =
        reqwest::Url::parse(trimmed).map_err(|e| format!("Invalid stream URL format: {}", e))?;

    // Scheme validation: strictly https, unless loopback is explicitly allowed for testing
    let scheme = url.scheme();
    let is_https = scheme == "https";
    let is_test_http = allow_loopback && scheme == "http";

    if !is_https && !is_test_http {
        return Err(format!(
            "Insecure URL scheme '{}': only 'https' is permitted",
            scheme
        ));
    }

    // Userinfo check (credentials in URL like https://user:pass@host/ are disallowed)
    if !url.username().is_empty() || url.password().is_some() {
        return Err("HLS stream URL must not contain user credentials".to_string());
    }

    // Host validation
    let host = url
        .host_str()
        .ok_or_else(|| "Stream URL does not contain a valid host".to_string())?;
    let host_lower = host.to_ascii_lowercase();
    let host_clean = host_lower.trim_end_matches('.');

    let is_authorized_domain = host_clean == "apple.com"
        || host_clean.ends_with(".apple.com")
        || host_clean == "mzstatic.com"
        || host_clean.ends_with(".mzstatic.com")
        || host_clean == "tidal.com"
        || host_clean.ends_with(".tidal.com");

    if is_authorized_domain {
        return Ok(url);
    }

    if allow_loopback {
        let is_named_loopback = host_clean == "localhost"
            || host_clean == "127.0.0.1"
            || host_clean == "::1"
            || host_clean == "[::1]";

        if is_named_loopback {
            return Ok(url);
        }

        let ip_str = host_clean.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = ip_str.parse::<std::net::IpAddr>() {
            if ip.is_loopback() {
                return Ok(url);
            }
        }
    }

    Err(format!(
        "Unauthorized stream host '{}': host must belong to .apple.com, .mzstatic.com or .tidal.com",
        host
    ))
}

// ==============================================
// TIDAL MOTION-COVER FALLBACK (fuente secundaria tras Apple Music)
// ==============================================

/// Catálogo v1 de Tidal: acepta el bundle público vía header `x-tidal-token`
/// sin sesión de usuario (verificado en vivo: la búsqueda responde con el
/// token del web player; credenciales personales nunca entran aquí).
const TIDAL_CATALOG_BASE: &str = "https://api.tidal.com/v1";

/// País de la tienda Tidal para la búsqueda del álbum.
const TIDAL_CATALOG_COUNTRIES: [&str; 2] = ["US", "ES"];

/// Ficheros publicados por Tidal para un UUID de portada animada, de mayor a
/// menor resolución (patrón verificado contra `resources.tidal.com/videos/`).
/// Los candidatos se prueban en este orden y el siguiente solo se intenta si
/// la conversión del anterior falla (#849).
const TIDAL_VIDEO_COVER_FILES: [&str; 3] = ["origin.mp4", "1280x1280.mp4", "640x640.mp4"];

/// Límite de URLs de video por búsqueda para acotar llamadas.
const TIDAL_MAX_ALBUM_LOOKUPS: usize = 5;

/// Whether the string looks like a Tidal UUID (8-4-4-4-12 hex), the shape of
/// the `videoCover` field.
fn is_tidal_uuid(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    parts.len() == 5
        && [8usize, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(len, part)| part.len() == *len && part.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Whether the URL is an HTTPS resource hosted on a tidal.com domain.
fn is_tidal_media_url(url: &str) -> bool {
    reqwest::Url::parse(url.trim())
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| {
            u.host_str().map(|h| {
                let host = h.to_ascii_lowercase();
                host == "tidal.com" || host.ends_with(".tidal.com")
            })
        })
        .unwrap_or(false)
}

/// Build the motion-cover MP4 URL for a `videoCover` UUID, mirroring the
/// dash-to-slash path of Tidal's static cover images.
pub fn tidal_video_cover_url(video_cover_uuid: &str, file: &str) -> Option<String> {
    let uuid = video_cover_uuid.trim();
    if !is_tidal_uuid(uuid) {
        return None;
    }
    Some(format!(
        "https://resources.tidal.com/videos/{}/{}",
        uuid.replace('-', "/"),
        file
    ))
}

/// Walk a `videoThumbnail`-shaped value (string, object with size keys, or
/// array) collecting HTTPS tidal.com media URLs. Tolerant on purpose: the
/// field only appears populated on a sliver of the catalog and its shape
/// varies between payloads.
fn collect_tidal_media_urls(value: Option<&serde_json::Value>, out: &mut Vec<String>) {
    match value {
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if is_tidal_media_url(trimmed) {
                out.push(trimmed.to_string());
            } else if is_tidal_uuid(trimmed) {
                for file in TIDAL_VIDEO_COVER_FILES {
                    if let Some(url) = tidal_video_cover_url(trimmed, file) {
                        out.push(url);
                    }
                }
            }
        }
        Some(serde_json::Value::Object(map)) => {
            for key in ["large", "medium", "small", "video", "url"] {
                collect_tidal_media_urls(map.get(key), out);
            }
        }
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                collect_tidal_media_urls(Some(item), out);
            }
        }
        _ => {}
    }
}

/// URLs candidatas de portada animada para un payload de álbum de Tidal.
/// `videoCover` (UUID, campo verificado en el endpoint de álbum) primero;
/// `videoThumbnail` como variante tolerada.
pub fn extract_tidal_video_candidates(album: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_tidal_media_urls(album.get("videoCover"), &mut out);
    collect_tidal_media_urls(album.get("videoThumbnail"), &mut out);
    let mut unique = Vec::new();
    for url in out {
        if !unique.contains(&url) {
            unique.push(url);
        }
    }
    unique
}

async fn tidal_get_json(
    client: &Client,
    url: &str,
    country: &str,
    label: &str,
) -> MotionLookupResult<serde_json::Value> {
    let response = match client
        .get(url)
        .header(
            "x-tidal-token",
            syncify_tidal_downloader::DEFAULT_TIDAL_CLIENT_ID_FALLBACK,
        )
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = e.without_url().to_string();
            warn!(country, error = %msg, "[AnimatedCover] {label} request failed");
            return MotionLookupResult::TransientError(format!("{label} request failed: {msg}"));
        }
    };
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return MotionLookupResult::NotFound;
    }
    if !status.is_success() {
        warn!(
            status = status.as_u16(),
            country,
            "[AnimatedCover] {label} returned HTTP {}",
            status.as_u16()
        );
        return MotionLookupResult::TransientError(format!(
            "{label} returned HTTP {}",
            status.as_u16()
        ));
    }
    response
        .json::<serde_json::Value>()
        .await
        .map(MotionLookupResult::Found)
        .unwrap_or_else(|e| {
            MotionLookupResult::TransientError(format!("{label} invalid JSON: {e}"))
        })
}

/// Look up motion-cover URLs for `artist - album` on Tidal's anonymous
/// catalog, distinguishing confirmed absence from transient HTTP/network errors.
async fn tidal_motion_cover_candidates_at(
    client: &Client,
    tidal_base: &str,
    artist: &str,
    album: &str,
) -> MotionLookupResult<Vec<String>> {
    let query = format!("{} {}", artist.trim(), album.trim());
    let base = tidal_base.trim_end_matches('/');
    let mut last_transient: Option<String> = None;

    for country in TIDAL_CATALOG_COUNTRIES {
        let search_url = format!(
            "{}/search?query={}&limit=10&countryCode={}",
            base,
            urlencoding::encode(&query),
            country
        );
        let json = match tidal_get_json(client, &search_url, country, "Tidal catalog search").await
        {
            MotionLookupResult::Found(v) => v,
            MotionLookupResult::NotFound => continue,
            MotionLookupResult::TransientError(err) => {
                let stop =
                    err.contains("429") || err.contains("HTTP 5") || err.contains("request failed");
                last_transient = Some(err);
                if stop {
                    break;
                }
                continue;
            }
        };
        let Some(items) = json["albums"]["items"].as_array() else {
            continue;
        };

        // Search items carry `videoCover` but elide the artist, so the match
        // happens on the album endpoint (which includes artist.name).
        let lookups = items
            .iter()
            .filter(|item| item.get("videoCover").is_some_and(|v| !v.is_null()))
            .take(TIDAL_MAX_ALBUM_LOOKUPS);

        for item in lookups {
            let Some(id) = item["id"]
                .as_str()
                .map(str::to_string)
                .or_else(|| item["id"].as_u64().map(|v| v.to_string()))
            else {
                continue;
            };
            let album_url = format!("{}/albums/{}?countryCode={}", base, id, country);
            let album_json =
                match tidal_get_json(client, &album_url, country, "Tidal album lookup").await {
                    MotionLookupResult::Found(v) => v,
                    MotionLookupResult::NotFound => continue,
                    MotionLookupResult::TransientError(err) => {
                        last_transient = Some(err);
                        continue;
                    }
                };
            let r_artist = album_json["artist"]["name"].as_str().unwrap_or("");
            let r_album = album_json["title"].as_str().unwrap_or("");
            if !matches_artist_and_album(r_artist, r_album, artist, album) {
                continue;
            }
            let urls = extract_tidal_video_candidates(&album_json);
            if !urls.is_empty() {
                info!(
                    "[AnimatedCover] ✓ Found Tidal motion cover ({}) for '{} - {}'",
                    country, artist, album
                );
                return MotionLookupResult::Found(urls);
            }
        }
    }

    match last_transient {
        Some(err) => MotionLookupResult::TransientError(err),
        None => MotionLookupResult::NotFound,
    }
}

/// Extract the actionable error tail from FFmpeg's stderr, skipping the build
/// banner and configuration lines so logs and error statuses keep the real cause.
pub fn summarize_ffmpeg_stderr(stderr: &[u8]) -> String {
    let raw = String::from_utf8_lossy(stderr);
    let meaningful: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("ffmpeg version ")
                && !line.starts_with("built with ")
                && !line.starts_with("configuration:")
                && !line.starts_with("libav")
                && !line.starts_with("libsw")
                && !line.starts_with("libpostproc")
        })
        .collect();

    let lines = if meaningful.is_empty() {
        raw.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect()
    } else {
        meaningful
    };

    if lines.is_empty() {
        return "unknown error".to_string();
    }

    let tail_start = lines.len().saturating_sub(5);
    let joined = lines[tail_start..].join(" | ");
    if joined.chars().count() <= 600 {
        joined
    } else {
        let mut out: String = joined.chars().take(600).collect();
        out.push_str("...");
        out
    }
}

/// Construct secure FFmpeg command line arguments for HLS stream conversion to animated WebP.
/// Enforces protocol whitelist before the input argument to prevent SSRF and local file leaks.
pub fn build_ffmpeg_animated_cover_args<'a>(
    m3u8_url: &'a str,
    output_path: &'a str,
) -> Vec<&'a str> {
    vec![
        "-hide_banner",
        "-y",
        "-protocol_whitelist",
        FFMPEG_HLS_PROTOCOL_WHITELIST,
        "-i",
        m3u8_url,
        "-t",
        "8",
        "-vf",
        "fps=15,scale=500:500:flags=lanczos",
        "-vcodec",
        "libwebp",
        "-loop",
        "0",
        "-q:v",
        "75",
        "-an",
        output_path,
    ]
}

/// Construct FFmpeg arguments to transcode an animated WebP cover to an MP4 sidecar (`animated_cover.mp4`)
/// for Symfonium compatibility [TASK-77].
///
/// Parameters:
/// - `-hide_banner`: suppress version/build banner so stderr retains the actual error
/// - `-y`: overwrite output file without prompting
/// - `-i`: input animated WebP path
/// - `-movflags +faststart`: enables progressive streaming playback (moves moov atom to beginning)
/// - `-pix_fmt yuv420p`: ensures baseline/main H.264 profile compatibility across all mobile decoders
/// - `-vf "scale='min(1000,iw)':-2,crop='trunc(iw/2)*2':'trunc(ih/2)*2',fps=30"`: scales to <=1000px, crops to even dimensions, enforces 30 fps
/// - `-c:v libx264`: standard H.264 video codec
/// - `-crf 23`: high visual fidelity with modest file size
/// - `-an`: disables audio track completely (cover video has no sound)
pub fn build_ffmpeg_webp_to_mp4_args<'a>(webp_path: &'a str, output_path: &'a str) -> Vec<&'a str> {
    vec![
        "-hide_banner",
        "-y",
        "-i",
        webp_path,
        "-movflags",
        "+faststart",
        "-pix_fmt",
        "yuv420p",
        "-vf",
        "scale='min(1000,iw)':-2,crop='trunc(iw/2)*2':'trunc(ih/2)*2',fps=30",
        "-c:v",
        "libx264",
        "-crf",
        "23",
        "-an",
        output_path,
    ]
}

/// Validate whether a specific static cover JPEG exists and meets the minimum 1000x1000
/// resolution standard required for Symfonium static fallback [TASK-77].
pub fn validate_static_cover_jpg(cover_path: &Path) -> Result<(u32, u32), String> {
    if !cover_path.exists() {
        return Err(format!("Static cover does not exist at {:?}", cover_path));
    }

    let bytes = std::fs::read(cover_path)
        .map_err(|e| format!("Failed to read static cover {:?}: {}", cover_path, e))?;

    if bytes.len() < 4 {
        return Err(format!(
            "Static cover {:?} is too small (< 4 bytes)",
            cover_path
        ));
    }

    let dims = ImageByteValidator::parse_dimensions(&bytes)
        .ok_or_else(|| format!("Failed to parse image dimensions from {:?}", cover_path))?;

    if dims.mime_type != "image/jpeg" {
        return Err(format!(
            "Static cover {:?} is not a JPEG (detected mime type '{}')",
            cover_path, dims.mime_type
        ));
    }

    if dims.width < 1000 || dims.height < 1000 {
        return Err(format!(
            "Static cover {:?} resolution {}x{} is below the minimum required 1000x1000",
            cover_path, dims.width, dims.height
        ));
    }

    Ok((dims.width, dims.height))
}

/// Validate high-resolution static cover.jpg in an album directory [TASK-77].
pub fn validate_high_res_static_cover(album_dir: &Path) -> Result<(u32, u32), String> {
    let cover_jpg = album_dir.join("cover.jpg");
    validate_static_cover_jpg(&cover_jpg)
}

/// Associate the `animated_cover.mp4` path to an album in SQLite if the `animated_cover_path`
/// column exists in the `albums` table [TASK-77].
/// Returns Ok(true) if the association was performed, Ok(false) if the column/ledger is not yet present.
pub async fn associate_animated_cover_in_db(
    pool: &sqlx::SqlitePool,
    album_id: i64,
    mp4_path: &Path,
) -> Result<bool, String> {
    let check_query =
        "SELECT COUNT(*) FROM pragma_table_info('albums') WHERE name = 'animated_cover_path'";
    let has_col: bool = sqlx::query_scalar(check_query)
        .fetch_one(pool)
        .await
        .map(|cnt: i32| cnt > 0)
        .unwrap_or(false);

    if has_col {
        let path_str = mp4_path.to_string_lossy().to_string();
        sqlx::query("UPDATE albums SET animated_cover_path = ? WHERE id = ?")
            .bind(&path_str)
            .bind(album_id)
            .execute(pool)
            .await
            .map_err(|e| format!("Failed to update animated_cover_path in SQLite: {}", e))?;
        info!(
            "[AnimatedCover] Associated animated_cover.mp4 to album id {}",
            album_id
        );
        Ok(true)
    } else {
        debug!("[AnimatedCover] Column 'animated_cover_path' not present in 'albums' table; skipping association");
        Ok(false)
    }
}

/// Associate the `animated_cover.mp4` path to an album by title in SQLite if the column exists [TASK-77].
#[cfg(any(test, feature = "test-helpers"))]
pub async fn associate_animated_cover_by_title_in_db(
    pool: &sqlx::SqlitePool,
    album_title: &str,
    mp4_path: &Path,
) -> Result<bool, String> {
    let check_query =
        "SELECT COUNT(*) FROM pragma_table_info('albums') WHERE name = 'animated_cover_path'";
    let has_col: bool = sqlx::query_scalar(check_query)
        .fetch_one(pool)
        .await
        .map(|cnt: i32| cnt > 0)
        .unwrap_or(false);

    if has_col {
        let path_str = mp4_path.to_string_lossy().to_string();
        sqlx::query("UPDATE albums SET animated_cover_path = ? WHERE title = ? COLLATE NOCASE")
            .bind(&path_str)
            .bind(album_title)
            .execute(pool)
            .await
            .map_err(|e| {
                format!(
                    "Failed to update animated_cover_path in SQLite by title: {}",
                    e
                )
            })?;
        info!(
            "[AnimatedCover] Associated animated_cover.mp4 to album '{}'",
            album_title
        );
        Ok(true)
    } else {
        debug!("[AnimatedCover] Column 'animated_cover_path' not present in 'albums' table; skipping association");
        Ok(false)
    }
}

/// Transcode an animated WebP file to `animated_cover.mp4` sidecar for Symfonium [TASK-77].
///
/// Invariant: Preserves the CoverFront (0x03) = image/webp animated invariant and existing WebP
/// sidecars (`cover.webp`, `cover.animated.webp`). The MP4 sidecar is complementary to ensure
/// fluid playback on external media players and Symfonium.
pub async fn transcode_webp_to_animated_mp4(
    webp_path: &Path,
    output_mp4_path: &Path,
    require_static_cover: bool,
    db_pool: Option<&sqlx::SqlitePool>,
    album_id: Option<i64>,
) -> Result<PathBuf, String> {
    if !webp_path.exists() {
        return Err(format!("Input WebP file does not exist: {:?}", webp_path));
    }

    let webp_bytes = std::fs::read(webp_path)
        .map_err(|e| format!("Failed to read input WebP {:?}: {}", webp_path, e))?;

    validate_animated_webp_bytes(&webp_bytes)
        .map_err(|e| format!("Input file is not a valid animated WebP: {}", e))?;

    if require_static_cover {
        if let Some(parent) = webp_path.parent() {
            validate_high_res_static_cover(parent)
                .map_err(|e| format!("Static cover validation failed: {}", e))?;
        }
    }

    if let Some(parent) = output_mp4_path.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }

    let parent_dir = output_mp4_path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_mp4_path =
        crate::download::promotion::unique_temp_with_extension(parent_dir, "animated_cover", "mp4");

    let webp_str = webp_path.to_str().ok_or("Invalid UTF-8 in webp path")?;
    let output_str = tmp_mp4_path
        .to_str()
        .ok_or("Invalid UTF-8 in output path")?;
    let args = build_ffmpeg_webp_to_mp4_args(webp_str, output_str);

    let ffmpeg_child = crate::cmd_utils::create_tokio_command("ffmpeg")
        .args(&args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .output();

    let result = match tokio::time::timeout(std::time::Duration::from_secs(30), ffmpeg_child).await
    {
        Ok(res) => res,
        Err(_) => {
            let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
            return Err("FFmpeg WebP to MP4 transcode timed out after 30s".to_string());
        }
    };

    match result {
        Ok(output) => {
            if !output.status.success() {
                let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
                let err_summary = summarize_ffmpeg_stderr(&output.stderr);
                return Err(format!(
                    "FFmpeg WebP to MP4 transcode failed with status {}: {}",
                    output.status, err_summary
                ));
            }

            if tmp_mp4_path.exists() {
                let size = std::fs::metadata(&tmp_mp4_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                if size >= 100 {
                    if let Err(e) = tokio::fs::rename(&tmp_mp4_path, output_mp4_path).await {
                        let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
                        return Err(format!(
                            "Failed to promote transcoded animated_cover.mp4 into place: {}",
                            e
                        ));
                    }
                    info!(
                        "[AnimatedCover] ✓ Successfully transcoded animated WebP to {:?} ({} bytes)",
                        output_mp4_path, size
                    );

                    if let (Some(pool), Some(aid)) = (db_pool, album_id) {
                        let _ = crate::db::write_or_log(
                            "associate_animated_cover",
                            associate_animated_cover_in_db(pool, aid, output_mp4_path),
                        )
                        .await;
                    }

                    return Ok(output_mp4_path.to_path_buf());
                }

                let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
                return Err(format!("FFmpeg generated undersized MP4 ({} bytes)", size));
            }

            let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
            Err("FFmpeg reported success but did not create the MP4 output".to_string())
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp_mp4_path).await;
            Err(format!("Failed to spawn FFmpeg: {}", e))
        }
    }
}

async fn write_cover_or_log(path: &Path, bytes: &[u8]) {
    let dest = path.to_path_buf();
    let payload = bytes.to_vec();
    let res = tokio::task::spawn_blocking(move || {
        crate::download::promotion::write_bytes_atomic_blocking(&dest, &payload)
    })
    .await;
    match res {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            warn!(path = %path.display(), %error, "[AnimatedCover] Could not save an animated cover");
        }
        Err(error) => {
            warn!(path = %path.display(), %error, "[AnimatedCover] Animated cover save task failed");
        }
    }
}

/// Download animated album cover art from Apple Music with explicit status and album-level caching.
pub async fn resolve_and_download_animated_cover(
    client: &Client,
    artist: &str,
    album: &str,
    target_dir: &Path,
) -> AnimatedCoverStatus {
    resolve_and_download_animated_cover_with_options(client, artist, album, target_dir, false).await
}

/// Download animated album cover art with optional bypass of cached `NotFound`
/// entries (used by `sweep_animated_covers` and the pending retry worker so a
/// previously cached negative result is never recycled as a false "no").
pub async fn resolve_and_download_animated_cover_with_options(
    client: &Client,
    artist: &str,
    album: &str,
    target_dir: &Path,
    bypass_negative_cache: bool,
) -> AnimatedCoverStatus {
    if artist.trim().is_empty() || album.trim().is_empty() {
        return AnimatedCoverStatus::NotFound;
    }

    let cache_key = album_cache_key(artist, album);
    let inflight_lock = album_inflight_lock(&cache_key);
    let _inflight_guard = inflight_lock.lock().await;

    // Check album-level cache (lock is dropped immediately)
    let cached_entry = if let Ok(guard) = ANIMATED_COVER_ALBUM_CACHE.read() {
        guard.as_ref().and_then(|c| c.get(&cache_key).cloned())
    } else {
        None
    };

    if let Some(cached) = cached_entry {
        match cached {
            CachedAlbumCover::NotFound if !bypass_negative_cache => {
                debug!(
                    "[AnimatedCover] Reusing cached NotFound for '{} - {}'",
                    artist, album
                );
                return AnimatedCoverStatus::NotFound;
            }
            CachedAlbumCover::NotFound => {
                debug!(
                    "[AnimatedCover] Bypassing cached NotFound for '{} - {}'",
                    artist, album
                );
            }
            CachedAlbumCover::Bytes(bytes) => {
                let target_path = target_dir.join("cover.webp");
                let anim_path = target_dir.join("cover.animated.webp");
                let _ = tokio::fs::create_dir_all(target_dir).await;
                let target_is_valid = target_path.exists()
                    && target_path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                if !target_is_valid {
                    write_cover_or_log(&target_path, &bytes).await;
                }
                let anim_is_valid = anim_path.exists()
                    && anim_path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                if !anim_is_valid {
                    write_cover_or_log(&anim_path, &bytes).await;
                }
                let mp4_path = target_dir.join("animated_cover.mp4");
                let mp4_is_valid =
                    mp4_path.exists() && mp4_path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                if !mp4_is_valid {
                    let _ =
                        transcode_webp_to_animated_mp4(&target_path, &mp4_path, false, None, None)
                            .await;
                }
                debug!(
                    "[AnimatedCover] Reusing cached animated WebP for '{} - {}'",
                    artist, album
                );
                return AnimatedCoverStatus::Success(target_path);
            }
        }
    }

    let status =
        resolve_and_download_animated_cover_uncached(client, artist, album, target_dir).await;

    // Cache ONLY confirmed outcomes (`Success` bytes or confirmed `NotFound`).
    // Never cache `SourceUnavailable` or `Failed`: those are transient errors.
    match &status {
        AnimatedCoverStatus::Success(path) => {
            if let Ok(bytes) = tokio::fs::read(path).await {
                if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
                    let cache = guard.get_or_insert_with(HashMap::new);
                    cache.insert(cache_key, CachedAlbumCover::Bytes(bytes));
                }
            }
            // El pendiente lo cierra quien aplica la portada a todo el álbum: otra
            // pista suya pudo quedarse sin ella mientras la fuente fallaba.
        }
        AnimatedCoverStatus::NotFound => {
            if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
                let cache = guard.get_or_insert_with(HashMap::new);
                cache.insert(cache_key, CachedAlbumCover::NotFound);
            }
            if let Some(db) = pending_db() {
                clear_pending_animated_cover(&db, artist, album).await;
            }
        }
        AnimatedCoverStatus::SourceUnavailable(reason) => {
            // Do not cache transient errors; queue album for background completion.
            if let Some(db) = pending_db() {
                enqueue_pending_animated_cover(&db, artist, album, reason).await;
            }
        }
        AnimatedCoverStatus::Failed(_) => {}
    }

    status
}

/// Tiendas de Apple Music en orden de sondeo.
const MOTION_STOREFRONTS: [&str; 12] = [
    "us", "gb", "es", "de", "fr", "mx", "it", "ca", "au", "jp", "nl", "br",
];
/// Para la pista que suena bastan las primeras: cuenta más responder pronto.
const PLAYBACK_STOREFRONTS: usize = 3;
/// Consultas al catálogo en vuelo a la vez.
const MOTION_LOOKUP_CONCURRENCY: usize = 4;

/// Vídeo de portada de un álbum del catálogo de Apple Music.
fn motion_video_url(attributes: &serde_json::Value) -> Option<&str> {
    let editorial = &attributes["editorialVideo"];
    editorial["motionDetailSquare"]["video"]
        .as_str()
        .or_else(|| editorial["motionSquareVideo1x1"]["video"].as_str())
        .or_else(|| editorial["motionDetailTall"]["video"].as_str())
        .or_else(|| attributes["editorialArtwork"]["motionDetailSquare"]["video"].as_str())
}

/// Shared gated JSON GET for Apple Music catalog and iTunes search:
/// respects global pacing + `Retry-After`, logs HTTP status codes, retries
/// once on short 429/5xx/network hiccups, and never downgrades transient
/// failures to `NotFound`.
async fn fetch_motion_json<F>(
    label: &str,
    allow_404: bool,
    invalidate_am_token_on_401: bool,
    mut build_req: F,
) -> MotionLookupResult<serde_json::Value>
where
    F: FnMut() -> reqwest::RequestBuilder,
{
    for attempt in 0..2 {
        if let Err(err) = acquire_motion_slot(MOTION_MAX_INLINE_WAIT).await {
            return MotionLookupResult::TransientError(err);
        }
        let response = match build_req().send().await {
            Ok(resp) => resp,
            Err(err) => {
                let err_msg = err.without_url().to_string();
                warn!(error = %err_msg, "[AnimatedCover] {label} request failed");
                if attempt == 0 {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                return MotionLookupResult::TransientError(format!(
                    "{label} request failed: {err_msg}"
                ));
            }
        };

        let status = response.status();
        observe_motion_http_status(status, response.headers());

        if allow_404 && status == reqwest::StatusCode::NOT_FOUND {
            return MotionLookupResult::NotFound;
        }
        if invalidate_am_token_on_401 && status == reqwest::StatusCode::UNAUTHORIZED {
            warn!(
                status = 401,
                "[AnimatedCover] {label} returned HTTP 401; invalidating token cache"
            );
            if let Ok(mut guard) = CACHED_APPLE_MUSIC_TOKEN.write() {
                *guard = None;
            }
            return MotionLookupResult::TransientError(format!("{label} returned HTTP 401"));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || status == reqwest::StatusCode::FORBIDDEN
            || status.is_server_error()
        {
            warn!(
                status = status.as_u16(),
                attempt = attempt + 1,
                "[AnimatedCover] {label} returned HTTP {}",
                status.as_u16()
            );
            let can_retry = attempt == 0
                && status != reqwest::StatusCode::FORBIDDEN
                && motion_gate()
                    .cooldown_remaining(Instant::now())
                    .is_none_or(|rem| rem <= MOTION_MAX_INLINE_WAIT);
            if can_retry {
                continue;
            }
            return MotionLookupResult::TransientError(format!(
                "{label} returned HTTP {}",
                status.as_u16()
            ));
        }
        if !status.is_success() {
            warn!(
                status = status.as_u16(),
                "[AnimatedCover] {label} returned HTTP {}",
                status.as_u16()
            );
            return MotionLookupResult::TransientError(format!(
                "{label} returned HTTP {}",
                status.as_u16()
            ));
        }
        return match response.json().await {
            Ok(json) => MotionLookupResult::Found(json),
            Err(err) => {
                warn!(error = %err, "[AnimatedCover] {label} returned invalid JSON");
                MotionLookupResult::TransientError(format!("{label} returned invalid JSON: {err}"))
            }
        };
    }

    MotionLookupResult::TransientError(format!("{label} retries exhausted"))
}

async fn apple_catalog_json(
    client: &Client,
    am_token: &str,
    url: String,
) -> MotionLookupResult<serde_json::Value> {
    fetch_motion_json("Apple Music catalog", true, true, || {
        client
            .get(&url)
            .header("Authorization", format!("Bearer {}", am_token))
            .header("Origin", "https://music.apple.com")
            .header("Referer", "https://music.apple.com/")
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
    })
    .await
}

/// Consulta con dueño de sus datos: así cabe en un stream con concurrencia.
fn catalog_lookup(
    client: &Client,
    am_token: &str,
    storefront: &str,
    url: String,
) -> futures::future::BoxFuture<'static, (String, MotionLookupResult<serde_json::Value>)> {
    let (client, am_token, storefront) =
        (client.clone(), am_token.to_string(), storefront.to_string());
    Box::pin(async move {
        let json = apple_catalog_json(&client, &am_token, url).await;
        (storefront, json)
    })
}

/// Términos de búsqueda, del más preciso al más laxo y sin repetidos.
fn motion_search_terms(artist: &str, album: &str) -> Vec<String> {
    let clean_album = strip_album_edition_suffixes(album);
    let stripped_album = strip_leading_punctuation(&clean_album);
    let un_ellipsed_album = album.replace('…', "...");

    let mut terms = vec![
        format!("{} {}", artist, stripped_album),
        format!("{} {}", artist, clean_album),
        format!("{} {}", artist, album),
        stripped_album,
        clean_album,
    ];
    if album.contains('&') {
        let and_variant = album.replace('&', "and");
        terms.push(format!(
            "{} {}",
            artist,
            strip_leading_punctuation(&and_variant)
        ));
    }
    if un_ellipsed_album != album {
        terms.push(format!(
            "{} {}",
            artist,
            strip_leading_punctuation(&un_ellipsed_album)
        ));
    }
    let mut seen = std::collections::HashSet::new();
    terms.retain(|term| seen.insert(term.clone()));
    terms
}

async fn itunes_collection_ids_at(
    client: &Client,
    itunes_base: &str,
    term: &str,
    artist: &str,
    album: &str,
) -> MotionLookupResult<Vec<u64>> {
    let itunes_url = format!(
        "{}/search?term={}&entity=album&limit=15",
        itunes_base.trim_end_matches('/'),
        urlencoding::encode(term)
    );
    let json =
        match fetch_motion_json("iTunes search", false, false, || client.get(&itunes_url)).await {
            MotionLookupResult::Found(v) => v,
            MotionLookupResult::NotFound => return MotionLookupResult::NotFound,
            MotionLookupResult::TransientError(e) => return MotionLookupResult::TransientError(e),
        };
    let Some(results) = json["results"].as_array() else {
        return MotionLookupResult::NotFound;
    };
    let ids: Vec<u64> = results
        .iter()
        .filter(|item| {
            matches_artist_and_album(
                item["artistName"].as_str().unwrap_or(""),
                item["collectionName"].as_str().unwrap_or(""),
                artist,
                album,
            )
        })
        .filter_map(|item| item["collectionId"].as_u64())
        .collect();
    if ids.is_empty() {
        MotionLookupResult::NotFound
    } else {
        MotionLookupResult::Found(ids)
    }
}

/// Vídeo de portada en Apple Music: primero por id de álbum y, si ninguno lo
/// tiene, por búsqueda en el catálogo de cada tienda. Acaba en el primero, y
/// jamás degrada un error transitorio (429/403/5xx/red) a `NotFound`.
async fn apple_motion_stream_at(
    client: &Client,
    endpoints: &MotionApiEndpoints,
    am_token: &str,
    artist: &str,
    album: &str,
    storefronts: &[&str],
) -> MotionLookupResult<String> {
    let catalog_base = endpoints.apple_catalog_base.trim_end_matches('/');
    let mut tried = std::collections::HashSet::new();
    let mut matched_any_collection = false;

    for term in motion_search_terms(artist, album) {
        let cids =
            match itunes_collection_ids_at(client, &endpoints.itunes_base, &term, artist, album)
                .await
            {
                MotionLookupResult::Found(ids) => ids,
                MotionLookupResult::NotFound => continue,
                MotionLookupResult::TransientError(err) => {
                    return MotionLookupResult::TransientError(err);
                }
            };

        matched_any_collection = true;
        for cid in cids {
            if !tried.insert(cid) {
                continue;
            }
            // `buffered` conserva el orden de las tiendas.
            let requests: Vec<_> = storefronts
                .iter()
                .map(|sf| {
                    let url = format!(
                        "{}/v1/catalog/{}/albums/{}?extend=editorialVideo",
                        catalog_base, sf, cid
                    );
                    catalog_lookup(client, am_token, sf, url)
                })
                .collect();
            let mut lookups = futures::stream::iter(requests).buffered(MOTION_LOOKUP_CONCURRENCY);
            while let Some((sf, outcome)) = lookups.next().await {
                match outcome {
                    MotionLookupResult::Found(json) => {
                        let video = motion_video_url(&json["data"][0]["attributes"]);
                        if let Some(video) = video {
                            info!("[AnimatedCover] ✓ Found animated cover HLS stream via ID {} on '{}' for '{} - {}'", cid, sf, artist, album);
                            return MotionLookupResult::Found(video.to_string());
                        }
                    }
                    MotionLookupResult::NotFound => {}
                    MotionLookupResult::TransientError(err) => {
                        return MotionLookupResult::TransientError(err);
                    }
                }
            }
        }

        // We already found and checked matching iTunes album IDs cleanly across
        // storefronts; skip redundant looser search terms to avoid hammering iTunes.
        if matched_any_collection {
            break;
        }
    }

    if matched_any_collection {
        return MotionLookupResult::NotFound;
    }

    let clean_album = strip_album_edition_suffixes(album);
    let mut catalog_terms = vec![
        format!("{} {}", artist, strip_leading_punctuation(&clean_album)),
        format!("{} {}", artist, clean_album),
    ];
    catalog_terms.dedup();
    let mut requests = Vec::new();
    for sf in storefronts {
        for term in &catalog_terms {
            let url = format!(
                "{}/v1/catalog/{}/search?term={}&types=albums&extend=editorialVideo&limit=10",
                catalog_base,
                sf,
                urlencoding::encode(term)
            );
            requests.push(catalog_lookup(client, am_token, sf, url));
        }
    }
    let mut searches = futures::stream::iter(requests).buffered(MOTION_LOOKUP_CONCURRENCY);
    while let Some((sf, outcome)) = searches.next().await {
        let json = match outcome {
            MotionLookupResult::Found(json) => json,
            MotionLookupResult::NotFound => continue,
            MotionLookupResult::TransientError(err) => {
                return MotionLookupResult::TransientError(err);
            }
        };
        let Some(albums) = json["results"]["albums"]["data"].as_array() else {
            continue;
        };
        for item in albums {
            let attributes = &item["attributes"];
            if !matches_artist_and_album(
                attributes["artistName"].as_str().unwrap_or(""),
                attributes["name"].as_str().unwrap_or(""),
                artist,
                album,
            ) {
                continue;
            }
            if let Some(video) = motion_video_url(attributes) {
                info!(
                    "[AnimatedCover] ✓ Found animated cover HLS stream on '{}' for '{} - {}'",
                    sf, artist, album
                );
                return MotionLookupResult::Found(video.to_string());
            }
        }
    }
    MotionLookupResult::NotFound
}

/// Vídeos de portada en orden de preferencia: Apple Music (HLS) y Tidal (MP4,
/// fallback anónimo). `Err` si Apple Music no dio token o sufrió un error
/// transitorio (429/403/5xx/red) y Tidal tampoco encontró vídeo.
async fn motion_stream_candidates(
    client: &Client,
    artist: &str,
    album: &str,
    storefronts: &[&str],
) -> Result<Vec<String>, String> {
    let am_token = extract_apple_music_token(client).await.ok_or_else(|| {
        "Could not extract Apple Music developer token from web player".to_string()
    })?;
    motion_stream_candidates_with_token_and_endpoints(
        client,
        &MotionApiEndpoints::default(),
        &am_token,
        artist,
        album,
        storefronts,
    )
    .await
}

async fn motion_stream_candidates_with_token_and_endpoints(
    client: &Client,
    endpoints: &MotionApiEndpoints,
    am_token: &str,
    artist: &str,
    album: &str,
    storefronts: &[&str],
) -> Result<Vec<String>, String> {
    let mut candidates = Vec::new();
    let mut apple_transient_err: Option<String> = None;

    match apple_motion_stream_at(client, endpoints, am_token, artist, album, storefronts).await {
        MotionLookupResult::Found(url) => {
            info!(
                "[AnimatedCover] Found animated artwork HLS stream: {}",
                redact_stream_url(&url)
            );
            candidates.push(sufficient_hls_variant(client, url).await);
        }
        MotionLookupResult::NotFound => {}
        MotionLookupResult::TransientError(err) => {
            apple_transient_err = Some(err);
        }
    }

    match tidal_motion_cover_candidates_at(client, &endpoints.tidal_base, artist, album).await {
        MotionLookupResult::Found(urls) => candidates.extend(urls),
        MotionLookupResult::NotFound | MotionLookupResult::TransientError(_) => {}
    }

    if candidates.is_empty() {
        if let Some(err) = apple_transient_err {
            return Err(err);
        }
    }

    Ok(candidates)
}

/// Lado de la portada animada que se guarda (px).
const MOTION_COVER_SIZE: u32 = 500;

/// Variante H.264 más pequeña que cubre la portada, con el mejor bitrate de
/// ese tamaño. `None` si el manifiesto no es un máster o ninguna llega.
pub(crate) fn pick_hls_variant(master: &str, master_url: &reqwest::Url) -> Option<reqwest::Url> {
    let mut best: Option<(u32, u64, reqwest::Url)> = None;
    let mut lines = master.lines();
    while let Some(line) = lines.next() {
        let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") else {
            continue;
        };
        let Some(uri) = lines
            .by_ref()
            .map(str::trim)
            .find(|next| !next.is_empty() && !next.starts_with('#'))
        else {
            break;
        };
        if !attributes.contains("avc1") {
            continue;
        }
        let attribute = |name: &str| {
            attributes
                .split(',')
                .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
        };
        let Some((width, height)) = attribute("RESOLUTION")
            .and_then(|size| size.split_once('x'))
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        else {
            continue;
        };
        let size = width.min(height);
        let bandwidth = attribute("BANDWIDTH")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        if size < MOTION_COVER_SIZE {
            continue;
        }
        let better = best.as_ref().is_none_or(|(best_size, best_bandwidth, _)| {
            size < *best_size || (size == *best_size && bandwidth > *best_bandwidth)
        });
        if better {
            if let Ok(url) = master_url.join(uri) {
                best = Some((size, bandwidth, url));
            }
        }
    }
    best.map(|(_, _, url)| url)
}

/// Con el máster, FFmpeg abre las ~20 variantes y convierte la mayor: 25 s
/// medidos para una portada de 500 px, frente a 3 s con la variante justa.
/// Ante cualquier duda devuelve el máster, que también vale.
async fn sufficient_hls_variant(client: &Client, master: String) -> String {
    let Ok(master_url) = validate_hls_stream_url(&master) else {
        return master;
    };
    let playlist = async {
        let response = client
            .get(master_url.clone())
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await?
            .error_for_status()?;
        response.text().await
    };
    match playlist.await {
        Ok(text) => pick_hls_variant(&text, &master_url)
            .filter(|variant| validate_hls_stream_url(variant.as_str()).is_ok())
            .map_or(master, |variant| variant.to_string()),
        Err(error) => {
            debug!(
                "[AnimatedCover] Could not read the HLS master: {}",
                error.without_url()
            );
            master
        }
    }
}

/// Nombre de la portada animada en la caché de reproducción.
const PLAYBACK_COVER_FILE: &str = "cover.animated.webp";
/// Marca de «este álbum no tiene»: evita repetir la búsqueda en cada pista.
const PLAYBACK_COVER_MISS: &str = "none";
const PLAYBACK_COVER_MISS_TTL: std::time::Duration =
    std::time::Duration::from_secs(7 * 24 * 60 * 60);
/// Álbumes que conserva la caché de reproducción (~1 MB cada uno).
const PLAYBACK_COVER_MAX_ALBUMS: usize = 200;

fn playback_cover_dir(cache_root: &Path, artist: &str, album: &str) -> std::path::PathBuf {
    use sha2::Digest;
    let key = format!(
        "{}\u{0}{}",
        artist.trim().to_lowercase(),
        album.trim().to_lowercase()
    );
    cache_root.join(format!("{:x}", sha2::Sha256::digest(key.as_bytes())))
}

fn is_animated_webp_file(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| validate_animated_webp_bytes(&bytes).is_ok())
}

fn is_recent_miss(marker: &Path) -> bool {
    std::fs::metadata(marker)
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < PLAYBACK_COVER_MISS_TTL))
}

/// Deja los `PLAYBACK_COVER_MAX_ALBUMS` álbumes más recientes.
fn prune_playback_covers(cache_root: &Path) {
    let Ok(entries) = std::fs::read_dir(cache_root) else {
        return;
    };
    let mut albums: Vec<_> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(_, path)| path.is_dir())
        .collect();
    albums.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, path) in albums.into_iter().skip(PLAYBACK_COVER_MAX_ALBUMS) {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            warn!("[AnimatedCover] Could not prune {:?}: {}", path, error);
        }
    }
}

/// Portada animada del álbum que suena, para pistas sin descargar. Vive en la
/// caché de la app (`cache_root`), nunca en la biblioteca de música.
///
/// `Ok(None)`: el álbum no tiene. Los fallos de red no dejan marca, así que se
/// reintentan en la siguiente pista.
pub async fn resolve_playback_animated_cover(
    client: &Client,
    artist: &str,
    album: &str,
    cache_root: &Path,
) -> Result<Option<std::path::PathBuf>, String> {
    if artist.trim().is_empty() || album.trim().is_empty() {
        return Ok(None);
    }
    let dir = playback_cover_dir(cache_root, artist, album);
    let cover = dir.join(PLAYBACK_COVER_FILE);
    if is_animated_webp_file(&cover) {
        return Ok(Some(cover));
    }
    let miss = dir.join(PLAYBACK_COVER_MISS);
    if is_recent_miss(&miss) {
        return Ok(None);
    }
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("Failed to create the cover cache: {e}"))?;

    let candidates = motion_stream_candidates(
        client,
        artist,
        album,
        &MOTION_STOREFRONTS[..PLAYBACK_STOREFRONTS],
    )
    .await?;
    if candidates.is_empty() {
        tokio::fs::write(&miss, b"")
            .await
            .map_err(|e| format!("Failed to remember the missing cover: {e}"))?;
        return Ok(None);
    }

    let staged = crate::download::promotion::unique_temp_with_extension(&dir, "cover_part", "webp");
    let mut last_error = "no trusted motion cover stream".to_string();
    for candidate in &candidates {
        let url = match validate_hls_stream_url(candidate) {
            Ok(url) => url,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let staged_str = staged.to_string_lossy();
        let mut args = build_ffmpeg_animated_cover_args(url.as_str(), &staged_str);
        // Compresión rápida: el fichero solo vive en la caché.
        let output = args.pop().expect("la salida cierra los argumentos");
        args.extend(["-compression_level", "1", output]);
        let conversion = crate::cmd_utils::create_tokio_command("ffmpeg")
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .output();
        match tokio::time::timeout(std::time::Duration::from_secs(30), conversion).await {
            Ok(Ok(_)) if is_animated_webp_file(&staged) => {
                tokio::fs::rename(&staged, &cover)
                    .await
                    .map_err(|e| format!("Failed to store the animated cover: {e}"))?;
                prune_playback_covers(cache_root);
                return Ok(Some(cover));
            }
            Ok(Ok(output)) => {
                let detail = summarize_ffmpeg_stderr(&output.stderr);
                last_error = format!(
                    "ffmpeg produced no animation ({}): {}",
                    output.status, detail
                );
            }
            Ok(Err(error)) => last_error = format!("Failed to spawn ffmpeg: {error}"),
            Err(_) => last_error = "ffmpeg conversion timed out after 30s".to_string(),
        }
    }
    let _ = tokio::fs::remove_file(&staged).await;
    Err(last_error)
}

async fn resolve_and_download_animated_cover_uncached(
    client: &Client,
    artist: &str,
    album: &str,
    target_dir: &Path,
) -> AnimatedCoverStatus {
    if let Err(e) = tokio::fs::create_dir_all(target_dir).await {
        return AnimatedCoverStatus::Failed(format!("Failed to create target directory: {}", e));
    }

    let stream_candidates =
        match motion_stream_candidates(client, artist, album, &MOTION_STOREFRONTS).await {
            Ok(candidates) => candidates,
            Err(reason) => return AnimatedCoverStatus::SourceUnavailable(reason),
        };

    if stream_candidates.is_empty() {
        info!(
            "[AnimatedCover] No animated artwork available for '{}' - '{}' (Apple Music + Tidal)",
            artist, album
        );
        return AnimatedCoverStatus::NotFound;
    }

    first_converted_cover(&stream_candidates, artist, album, |url| async move {
        convert_stream_to_animated_cover(url.as_str(), target_dir, artist, album).await
    })
    .await
}

/// Prueba las fuentes en orden. Si ninguna se puede convertir devuelve el último
/// error, nunca `NotFound`: había portada y no se pudo traer.
async fn first_converted_cover<F, Fut>(
    stream_candidates: &[String],
    artist: &str,
    album: &str,
    convert: F,
) -> AnimatedCoverStatus
where
    F: Fn(reqwest::Url) -> Fut,
    Fut: std::future::Future<Output = AnimatedCoverStatus>,
{
    let mut last_error = "no trusted motion cover stream".to_string();
    for candidate in stream_candidates {
        // Security Gate [SEC-015 / TASK-99]: Validate URL scheme and host whitelist before invoking FFmpeg
        let validated_url = match validate_hls_stream_url(candidate) {
            Ok(u) => u,
            Err(err) => {
                warn!(
                    "[AnimatedCover] Skipping candidate rejected as untrusted stream URL '{}': {}",
                    redact_stream_url(candidate),
                    err
                );
                last_error = err;
                continue;
            }
        };

        match convert(validated_url).await {
            AnimatedCoverStatus::Failed(error) => {
                warn!(
                    "[AnimatedCover] Conversion failed for one source of '{} - {}'",
                    artist, album
                );
                last_error = error;
            }
            status => return status,
        }
    }

    AnimatedCoverStatus::Failed(last_error)
}

/// Convert a validated media URL (HLS `.m3u8` or direct MP4) into the
/// animated WebP sidecars (`cover.webp`, `cover.animated.webp`) plus the
/// Symfonium MP4. Shared by the Apple Music and Tidal sources.
async fn convert_stream_to_animated_cover(
    validated_url: &str,
    target_dir: &Path,
    artist: &str,
    album: &str,
) -> AnimatedCoverStatus {
    // Step 3: Convert stream to animated WebP using ffmpeg with 30s timeout.
    // Write to a unique temp path with `.webp` suffix so concurrent workers for
    // the same album never clobber `cover.webp` mid-encode.
    let webp_path = target_dir.join("cover.webp");
    let tmp_webp_path =
        crate::download::promotion::unique_temp_with_extension(target_dir, "cover", "webp");
    let output_str = tmp_webp_path.to_str().unwrap_or("cover.webp");
    let ffmpeg_args = build_ffmpeg_animated_cover_args(validated_url, output_str);

    let ffmpeg_child = crate::cmd_utils::create_tokio_command("ffmpeg")
        .args(&ffmpeg_args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .output();

    let webp_result =
        match tokio::time::timeout(std::time::Duration::from_secs(30), ffmpeg_child).await {
            Ok(res) => res,
            Err(_) => {
                warn!(
                    "[AnimatedCover] ffmpeg conversion timed out after 30s for '{} - {}'",
                    artist, album
                );
                let _ = tokio::fs::remove_file(&tmp_webp_path).await;
                return AnimatedCoverStatus::Failed(
                    "ffmpeg conversion timed out after 30s".to_string(),
                );
            }
        };

    match webp_result {
        Ok(r) => {
            if tmp_webp_path.exists() {
                let size = std::fs::metadata(&tmp_webp_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                if size >= 30 {
                    if let Ok(bytes) = std::fs::read(&tmp_webp_path) {
                        match validate_animated_webp_bytes(&bytes) {
                            Ok(frames) => {
                                if let Err(e) = tokio::fs::rename(&tmp_webp_path, &webp_path).await
                                {
                                    let _ = tokio::fs::remove_file(&tmp_webp_path).await;
                                    warn!(
                                        "[AnimatedCover] Failed to promote animated cover.webp: {}",
                                        e
                                    );
                                    return AnimatedCoverStatus::Failed(format!(
                                        "Failed to promote animated cover.webp: {}",
                                        e
                                    ));
                                }

                                let cover_animated_webp = target_dir.join("cover.animated.webp");
                                write_cover_or_log(&cover_animated_webp, &bytes).await;

                                // Generate Symfonium animated_cover.mp4 complementary sidecar [TASK-77]
                                let mp4_path = target_dir.join("animated_cover.mp4");
                                if let Err(e) = transcode_webp_to_animated_mp4(
                                    &webp_path, &mp4_path, false, None, None,
                                )
                                .await
                                {
                                    warn!("[AnimatedCover] Non-fatal: failed to generate animated_cover.mp4 sidecar: {}", e);
                                }

                                info!("[AnimatedCover] ✓ High-quality animated cover.webp sidecar saved ({} KB, {} frames): {:?}", size / 1024, frames, webp_path);
                                return AnimatedCoverStatus::Success(webp_path);
                            }
                            Err(e) => {
                                warn!("[AnimatedCover] Generated WebP failed animation validation: {}", e);
                                let _ = tokio::fs::remove_file(&tmp_webp_path).await;
                                return AnimatedCoverStatus::Failed(format!(
                                    "Invalid animated WebP: {}",
                                    e
                                ));
                            }
                        }
                    }
                } else {
                    warn!("[AnimatedCover] ffmpeg generated undersized file ({} bytes, < 30 bytes minimum)", size);
                    let _ = tokio::fs::remove_file(&tmp_webp_path).await;
                    return AnimatedCoverStatus::Failed(format!(
                        "ffmpeg generated undersized cover.webp ({} bytes)",
                        size
                    ));
                }
            }

            let _ = tokio::fs::remove_file(&tmp_webp_path).await;
            if r.status.success() {
                warn!("[AnimatedCover] ffmpeg completed successfully but cover.webp not found at {:?}", webp_path);
                AnimatedCoverStatus::Failed(
                    "ffmpeg completed successfully but cover.webp not found on disk".to_string(),
                )
            } else {
                let err_summary = summarize_ffmpeg_stderr(&r.stderr);
                warn!(
                    status = %r.status,
                    artist,
                    album,
                    "[AnimatedCover] ffmpeg animated WebP conversion failed: {}",
                    err_summary
                );
                AnimatedCoverStatus::Failed(format!("ffmpeg exit error: {}", err_summary))
            }
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp_webp_path).await;
            warn!("[AnimatedCover] Failed to launch ffmpeg: {}", e);
            AnimatedCoverStatus::Failed(format!("Failed to spawn ffmpeg: {}", e))
        }
    }
}

/// Carpetas cuya portada vale para un fichero de `album_dir`: la suya y, en un
/// disco («CD1», «Disc 2»), la del álbum.
fn cover_dirs(album_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![album_dir.to_path_buf()];
    if let Some(name) = album_dir.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("disc") || lower.starts_with("cd") {
            if let Some(parent) = album_dir.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    dirs
}

/// Lo que la carpeta del álbum puede aportar o guardar. En una carpeta compartida
/// por varios álbumes está vacío: su `cover.jpg` puede ser de cualquiera.
#[derive(Debug, Default)]
struct FolderCovers {
    sidecars: Vec<PathBuf>,
    /// Dónde se puede crear un `cover.jpg` nuevo; `None` con `dl_generate_cover_art`
    /// apagado o en una carpeta compartida.
    write_dir: Option<PathBuf>,
}

impl FolderCovers {
    fn of(album_dir: &Path, generate_cover_art: bool) -> Self {
        let sidecars = cover_dirs(album_dir)
            .iter()
            .flat_map(|dir| {
                [
                    "cover.jpg",
                    "cover.jpeg",
                    "cover.png",
                    "folder.jpg",
                    "folder.png",
                ]
                .map(|name| dir.join(name))
            })
            .filter(|path| crate::services::flac_picture::is_valid_sidecar(path))
            .collect();
        Self {
            sidecars,
            write_dir: generate_cover_art.then(|| album_dir.to_path_buf()),
        }
    }

    fn holds(&self, data: &[u8]) -> bool {
        self.sidecars
            .iter()
            .any(|path| std::fs::read(path).is_ok_and(|bytes| bytes == data))
    }

    /// Guarda `pic` byte a byte como `cover.jpg`/`cover.png` si no hay ya otro
    /// fichero con ese nombre. Uno distinto no se pisa.
    fn save(&mut self, pic: &metaflac::block::Picture) -> bool {
        let Some(dir) = self.write_dir.as_ref() else {
            return false;
        };
        let name = match pic.mime_type.to_ascii_lowercase().as_str() {
            "image/jpeg" | "image/jpg" => "cover.jpg",
            "image/png" => "cover.png",
            _ => return false,
        };
        let target = dir.join(name);
        if target.metadata().is_ok_and(|m| !m.is_file() || m.len() > 0) {
            return false;
        }
        if let Err(error) =
            crate::download::promotion::write_bytes_atomic_blocking(&target, &pic.data)
        {
            warn!(path = %target.display(), %error, "[AnimatedCover] Failed to write the static cover sidecar");
            return false;
        }
        self.sidecars.push(target);
        true
    }
}

fn is_static_picture(pic: &metaflac::block::Picture) -> bool {
    !syncify_flac_writer::is_embedded_animated_webp(&pic.data)
}

fn is_canonical_secondary(pic: &metaflac::block::Picture) -> bool {
    pic.picture_type == metaflac::block::PictureType::Other
        && pic.description == syncify_flac_writer::SECONDARY_STATIC_COVER_DESCRIPTION
}

/// Apply the user's animated/static cover coexistence policy (ADR-0032) to an
/// existing FLAC file:
/// - `AnimatedInStaticOut`: `CoverFront` is the animated WebP and no static
///   picture stays inside (Symfonium invariant).
/// - `BothEmbedded`: `CoverFront` is the animated WebP and the file's own static
///   cover (or the folder's) is kept as `PictureType::Other`.
///
/// A static picture is never removed unless the same bytes are saved inside or
/// next to the file; otherwise the file is left as it is. The new file is built
/// on a copy, checked to carry the same audio and renamed over the original.
fn apply_animated_cover_to_flac_blocking(
    flac_path: &Path,
    webp_bytes: &[u8],
    coexistence: crate::download::cover_embed::AnimatedCoverCoexistence,
    fallback_static: Option<&[u8]>,
    folder: &mut FolderCovers,
) -> Result<Option<crate::services::enriched_file_tags::FileFingerprint>, String> {
    use crate::download::cover_embed::AnimatedCoverCoexistence;
    use metaflac::block::PictureType;

    if webp_bytes.len() > syncify_flac_writer::MAX_EMBEDDED_ANIMATED_WEBP_BYTES {
        warn!(
            path = %flac_path.display(),
            size = webp_bytes.len(),
            limit = syncify_flac_writer::MAX_EMBEDDED_ANIMATED_WEBP_BYTES,
            "[AnimatedCover] Skipping FLAC embed: animated WebP exceeds 8 MB limit"
        );
        return Ok(None);
    }

    let tag = metaflac::Tag::read_from_path(flac_path)
        .map_err(|e| format!("Failed to read FLAC tags from {:?}: {}", flac_path, e))?;
    let desired_front = syncify_flac_writer::prepare_flac_picture_with_options(webp_bytes, true)?;
    let pictures: Vec<metaflac::block::Picture> = tag.pictures().cloned().collect();
    let has_valid_front = pictures.iter().any(|pic| {
        pic.picture_type == PictureType::CoverFront
            && pic.mime_type.eq_ignore_ascii_case("image/webp")
            && pic.width == desired_front.width
            && pic.height == desired_front.height
            && pic.data == webp_bytes
    });

    let mut kept = Vec::with_capacity(pictures.len() + 2);
    kept.push(desired_front);
    match coexistence {
        AnimatedCoverCoexistence::AnimatedInStaticOut => {
            let has_secondary_static = pictures
                .iter()
                .any(syncify_flac_writer::is_secondary_static_picture);
            if has_valid_front && !has_secondary_static {
                return Ok(None);
            }
            // Primero las que no se pueden guardar fuera (contraportada, libreto):
            // si una no tiene copia, no se escribe nada.
            let (fronts, others): (Vec<_>, Vec<_>) = pictures
                .iter()
                .filter(|pic| is_static_picture(pic))
                .partition(|pic| {
                    pic.picture_type == PictureType::CoverFront || is_canonical_secondary(pic)
                });
            if !others.iter().all(|pic| folder.holds(&pic.data))
                || !fronts
                    .iter()
                    .all(|pic| folder.holds(&pic.data) || folder.save(pic))
            {
                warn!(
                    path = %flac_path.display(),
                    "[AnimatedCover] Kept as is: its static artwork has no identical copy outside the file"
                );
                return Ok(None);
            }
            kept.extend(pictures.into_iter().filter(|pic| {
                pic.picture_type != PictureType::CoverFront && !is_static_picture(pic)
            }));
        }
        AnimatedCoverCoexistence::BothEmbedded => {
            let has_canonical = pictures.iter().any(is_canonical_secondary);
            let has_static_front = pictures
                .iter()
                .any(|pic| pic.picture_type == PictureType::CoverFront && is_static_picture(pic));
            if has_valid_front
                && (has_canonical || (!has_static_front && fallback_static.is_none()))
            {
                return Ok(None);
            }
            let mut canonical = has_canonical;
            for mut pic in pictures {
                if pic.picture_type == PictureType::CoverFront {
                    if !is_static_picture(&pic) {
                        continue;
                    }
                    // La portada propia del fichero pasa a secundaria sin recomprimir.
                    pic.picture_type = PictureType::Other;
                    if !canonical {
                        pic.description =
                            syncify_flac_writer::SECONDARY_STATIC_COVER_DESCRIPTION.to_string();
                        canonical = true;
                    }
                }
                kept.push(pic);
            }
            if !canonical {
                if let Some(static_bytes) = fallback_static {
                    kept.push(syncify_flac_writer::prepare_secondary_static_picture(
                        static_bytes,
                    )?);
                }
            }
        }
    }

    crate::services::enriched_file_tags::replace_atomically_checking(
        flac_path,
        crate::services::repair_guardrail::extract_audio_content_hash_from_bytes,
        |copy| {
            let failed = |e: metaflac::Error| format!("Failed to embed the animated cover: {e}");
            let mut tag = metaflac::Tag::read_from_path(copy).map_err(failed)?;
            tag.remove_blocks(metaflac::BlockType::Picture);
            for pic in kept {
                tag.push_block(metaflac::Block::Picture(pic));
            }
            tag.write_to_path(copy).map_err(failed)
        },
    )
    .map(Some)
}

/// Fichero que `downloads` anota para un álbum: la lista exacta de lo que la
/// portada animada puede tocar.
#[derive(Debug, Clone)]
pub struct AlbumDownload {
    pub download_id: i64,
    pub track_id: i64,
    pub album_id: i64,
    pub path: PathBuf,
    /// Importado por el usuario (`effective_service = 'local'`).
    pub external: bool,
}

/// Condición SQL de «álbum `al` de este artista», para pista `t`.
/// Parámetros: álbum, artista, artista.
const ALBUM_OF_ARTIST: &str = "LOWER(TRIM(al.title)) = LOWER(TRIM(?))
    AND (EXISTS (SELECT 1 FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                 WHERE ta.track_id = t.id AND ta.role IN ('primary', 'main')
                   AND LOWER(TRIM(a.name)) = LOWER(TRIM(?)))
         OR EXISTS (SELECT 1 FROM album_artists aa JOIN artists a ON a.id = aa.artist_id
                    WHERE aa.album_id = al.id AND LOWER(TRIM(a.name)) = LOWER(TRIM(?))))";

pub async fn album_downloads(
    db: &sqlx::SqlitePool,
    artist: &str,
    album: &str,
) -> Result<Vec<AlbumDownload>, String> {
    let sql = format!(
        "SELECT d.id, t.id, al.id, d.file_path, d.effective_service
         FROM downloads d
         JOIN tracks t ON t.id = d.track_id
         JOIN albums al ON al.id = t.album_id
         WHERE {ALBUM_OF_ARTIST}
         ORDER BY d.id"
    );
    let rows: Vec<(i64, i64, i64, String, Option<String>)> = sqlx::query_as(&sql)
        .bind(album)
        .bind(artist)
        .bind(artist)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to list the downloads of '{artist}' - '{album}': {e}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(download_id, track_id, album_id, path, service)| AlbumDownload {
                download_id,
                track_id,
                album_id,
                path: PathBuf::from(path),
                external: service.is_some_and(|s| s.trim().eq_ignore_ascii_case("local")),
            },
        )
        .collect())
}

/// Hay una pista del álbum descargándose: llegará después de este pase.
pub async fn album_has_download_in_flight(
    db: &sqlx::SqlitePool,
    artist: &str,
    album: &str,
) -> Result<bool, String> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM download_queue q
             JOIN tracks t ON t.id = q.track_id
             JOIN albums al ON al.id = t.album_id
             WHERE q.status = 'downloading' AND {ALBUM_OF_ARTIST})"
    );
    sqlx::query_scalar(&sql)
        .bind(album)
        .bind(artist)
        .bind(artist)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to check the downloads in flight: {e}"))
}

/// Carpetas que existen con ficheros de `downloads`, sin repetir.
pub fn download_dirs(downloads: &[AlbumDownload]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for download in downloads {
        if let Some(parent) = download.path.parent() {
            if parent.is_dir() && !dirs.iter().any(|dir| dir == parent) {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    dirs
}

fn flac_album_tag(path: &Path) -> Option<String> {
    let tag = metaflac::Tag::read_from_path(path).ok()?;
    let value = tag.vorbis_comments()?.get("ALBUM")?.first()?.trim();
    (!value.is_empty()).then(|| value.to_lowercase())
}

/// La carpeta guarda también música de otros álbumes (biblioteca plana, carpeta
/// propia del usuario): un sidecar ahí valdría para todos.
pub async fn album_dir_is_shared(
    db: &sqlx::SqlitePool,
    dir: &Path,
    downloads: &[AlbumDownload],
) -> Result<bool, String> {
    let prefix = format!("{}{}", dir.display(), std::path::MAIN_SEPARATOR);
    let rows: Vec<(String, Option<i64>)> = sqlx::query_as(
        "SELECT d.file_path, t.album_id FROM downloads d
         LEFT JOIN tracks t ON t.id = d.track_id
         WHERE instr(d.file_path, ?) = 1",
    )
    .bind(prefix)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to check who else uses {:?}: {e}", dir))?;

    let albums: std::collections::HashSet<i64> = downloads.iter().map(|d| d.album_id).collect();
    let mut known = std::collections::HashSet::new();
    for (path, album_id) in rows {
        let path = PathBuf::from(path);
        if path.parent() != Some(dir) {
            continue;
        }
        if path.is_file() && !album_id.is_some_and(|id| albums.contains(&id)) {
            return Ok(true);
        }
        known.insert(path);
    }

    let dir = dir.to_path_buf();
    let own: Vec<PathBuf> = downloads.iter().map(|d| d.path.clone()).collect();
    tokio::task::spawn_blocking(move || {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("Failed to read album directory {:?}: {}", dir, e))?;
        let titles: std::collections::HashSet<String> =
            own.iter().filter_map(|path| flac_album_tag(path)).collect();
        // Ficheros que `downloads` no conoce: los delata su etiqueta ALBUM.
        Ok(entries.flatten().map(|entry| entry.path()).any(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
                && !known.contains(&path)
                && flac_album_tag(&path).is_some_and(|title| !titles.contains(&title))
        }))
    })
    .await
    .map_err(|e| format!("Album directory scan failed: {e}"))?
}

/// Complete the animated cover sidecars in `album_dir` and associate
/// `animated_cover.mp4` in SQLite (neither when the folder is shared by several
/// albums), and when `embed_animated_cover` is enabled apply the user's
/// [`AnimatedCoverCoexistence`] policy (ADR-0032) to the files of `downloads`
/// that live in `album_dir`. Imported files are only rewritten with
/// `write_enriched_tags_to_external`. Returns the number of FLAC files updated;
/// `Err` when any of them could not be written.
pub async fn apply_animated_cover_to_album_dir(
    db: &sqlx::SqlitePool,
    album_dir: &Path,
    webp_path: &Path,
    embed_animated_cover: bool,
    downloads: &[AlbumDownload],
) -> Result<usize, String> {
    use crate::download::cover_embed::AnimatedCoverCoexistence;

    let here: Vec<&AlbumDownload> = downloads
        .iter()
        .filter(|d| d.path.parent() == Some(album_dir) && d.path.is_file())
        .collect();
    if here.is_empty() {
        return Ok(0);
    }

    let webp_bytes = tokio::fs::read(webp_path)
        .await
        .map_err(|e| format!("Failed to read animated WebP {:?}: {}", webp_path, e))?;
    validate_animated_webp_bytes(&webp_bytes)
        .map_err(|e| format!("Invalid animated WebP {:?}: {}", webp_path, e))?;

    let shared = album_dir_is_shared(db, album_dir, downloads).await?;
    if !shared {
        for sidecar in [
            "cover.webp",
            "cover.animated.webp",
            "folder.webp",
            "animated.webp",
        ] {
            let dest = album_dir.join(sidecar);
            let valid = dest.exists() && dest.metadata().map(|m| m.len() > 0).unwrap_or(false);
            if !valid {
                write_cover_or_log(&dest, &webp_bytes).await;
            }
        }

        // Associate animated_cover.mp4 with the matching album row(s) in DB when present.
        let mp4_path = album_dir.join("animated_cover.mp4");
        if mp4_path.metadata().is_ok_and(|m| m.len() > 0) {
            let albums: std::collections::BTreeSet<i64> = here.iter().map(|d| d.album_id).collect();
            for album_id in albums {
                if let Err(error) = associate_animated_cover_in_db(db, album_id, &mp4_path).await {
                    warn!(album_id, %error, "[AnimatedCover] Could not associate animated_cover.mp4");
                }
            }
        }
    }

    if !embed_animated_cover {
        return Ok(0);
    }

    let coexistence = AnimatedCoverCoexistence::load_from_db(db).await;
    let generate_cover_art: bool = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key = 'dl_generate_cover_art'",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read dl_generate_cover_art: {e}"))?
    .map(|v| v == "true" || v == "1")
    .unwrap_or(true);
    let write_external = crate::services::tag_writer::load_tag_policy(db)
        .await
        .write_enriched_tags_to_external;

    let mut targets: Vec<&AlbumDownload> = here
        .into_iter()
        .filter(|d| write_external || !d.external)
        .filter(|d| {
            d.path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
        })
        .collect();
    targets.sort_by(|a, b| a.path.cmp(&b.path));
    if targets.is_empty() {
        return Ok(0);
    }

    // La portada estática para `both_embedded` cuando un fichero no trae la suya:
    // la de la carpeta (si es solo de este álbum) o la de otra pista del álbum.
    let dir_buf = album_dir.to_path_buf();
    let paths: Vec<PathBuf> = targets.iter().map(|d| d.path.clone()).collect();
    let fallback_static = tokio::task::spawn_blocking(move || {
        let from_folder = (!shared)
            .then(|| FolderCovers::of(&dir_buf, false))
            .and_then(|folder| folder.sidecars.iter().find_map(|p| std::fs::read(p).ok()));
        from_folder.or_else(|| {
            paths.iter().find_map(|path| {
                crate::services::flac_picture::extract_static_cover_picture(path)
                    .map(|pic| pic.data)
            })
        })
    })
    .await
    .map_err(|e| format!("Static cover lookup failed: {e}"))?;
    let fallback_static = std::sync::Arc::new(fallback_static);
    let webp_bytes = std::sync::Arc::new(webp_bytes);

    let mut updated = 0usize;
    let mut failures = Vec::new();
    for target in targets {
        let written = async {
            // Los mismos guards que letras y enriquecimiento: un escritor a la vez.
            let _guard = crate::commands::lyrics::acquire_lyrics_file_guard(
                Some(target.track_id),
                Some(&target.path),
                "animated_cover_embed",
            )
            .await?;
            let path = target.path.clone();
            let dir = album_dir.to_path_buf();
            let webp = std::sync::Arc::clone(&webp_bytes);
            let fallback = std::sync::Arc::clone(&fallback_static);
            let fingerprint = crate::download::file_io::run_flac_write_blocking(move || {
                let mut folder = if shared {
                    FolderCovers::default()
                } else {
                    FolderCovers::of(&dir, generate_cover_art)
                };
                apply_animated_cover_to_flac_blocking(
                    &path,
                    &webp,
                    coexistence,
                    fallback.as_deref(),
                    &mut folder,
                )
            })
            .await?;
            if let Some(fingerprint) = &fingerprint {
                crate::services::enriched_file_tags::persist_file_fingerprint(
                    db,
                    target.download_id,
                    fingerprint,
                )
                .await;
            }
            Ok::<bool, String>(fingerprint.is_some())
        }
        .await;
        match written {
            Ok(changed) => updated += usize::from(changed),
            Err(error) => {
                warn!(path = %target.path.display(), %error, "[AnimatedCover] Failed to apply animated cover coexistence to FLAC");
                failures.push(format!("{}: {error}", target.path.display()));
            }
        }
    }

    if failures.is_empty() {
        Ok(updated)
    } else {
        Err(failures.join("; "))
    }
}

/// Pospone el pendiente sin gastar un reintento: aún no hay nada que reprochar.
async fn defer_pending_cover(db: &sqlx::SqlitePool, pending_id: i64, seconds: i64) {
    crate::db::write_or_log(
        "animated_cover_pending",
        sqlx::query(
            "UPDATE animated_cover_pending
             SET next_retry_at = datetime('now', '+' || ? || ' seconds')
             WHERE id = ?",
        )
        .bind(seconds)
        .bind(pending_id)
        .execute(db),
    )
    .await;
}

/// Un fallo gasta un reintento y espera más la siguiente vez.
async fn retry_pending_cover(
    db: &sqlx::SqlitePool,
    pending_id: i64,
    retry_count: i64,
    reason: &str,
) {
    let next_retry_count = retry_count + 1;
    let backoff_minutes: i64 = match next_retry_count {
        1 => 2,
        2 => 5,
        3 => 15,
        4 => 30,
        5 => 60,
        _ => 120,
    };
    crate::db::write_or_log(
        "animated_cover_pending",
        sqlx::query(
            "UPDATE animated_cover_pending
             SET retry_count = ?, last_error = ?,
                 next_retry_at = datetime('now', '+' || ? || ' minutes')
             WHERE id = ?",
        )
        .bind(next_retry_count)
        .bind(reason)
        .bind(backoff_minutes)
        .bind(pending_id)
        .execute(db),
    )
    .await;
}

/// Process a single due entry from `animated_cover_pending`. Returns `Ok(true)`
/// if a pending row was processed or deferred, `Ok(false)` when nothing is due.
pub async fn process_one_pending_animated_cover(
    db: &sqlx::SqlitePool,
    client: &Client,
) -> Result<bool, String> {
    let enabled: bool = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key = 'dl_generate_animated_cover'",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(|v| v == "true" || v == "1")
    .unwrap_or(false);
    if !enabled {
        return Ok(false);
    }

    let cooldown = motion_gate().cooldown_remaining(Instant::now());
    if let Some(remaining) = cooldown {
        tokio::time::sleep(remaining.min(Duration::from_secs(60))).await;
        return Ok(true);
    }

    let pending: Option<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT id, artist, album, retry_count
         FROM animated_cover_pending
         WHERE retry_count < 6 AND next_retry_at <= datetime('now')
         ORDER BY next_retry_at ASC, id ASC
         LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read animated_cover_pending: {e}"))?;

    let Some((pending_id, artist, album, retry_count)) = pending else {
        return Ok(false);
    };

    // Antes de listar: una pista que termine entre medias no se queda fuera.
    let in_flight = album_has_download_in_flight(db, &artist, &album).await?;
    let downloads = album_downloads(db, &artist, &album).await?;
    let album_dirs = download_dirs(&downloads);
    if album_dirs.is_empty() {
        // Track may still be in staging / download queue; defer gently without
        // consuming retries until either promoted or retried a few times.
        let backoff_secs = 120i64 * (retry_count + 1);
        crate::db::write_or_log(
            "animated_cover_pending",
            sqlx::query(
                "UPDATE animated_cover_pending
             SET retry_count = retry_count + 1,
                 next_retry_at = datetime('now', '+' || ? || ' seconds')
             WHERE id = ?",
            )
            .bind(backoff_secs)
            .bind(pending_id)
            .execute(db),
        )
        .await;
        return Ok(true);
    }

    let embed_animated_cover: bool = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key = 'dl_embed_animated_cover'",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read dl_embed_animated_cover: {e}"))?
    .map(|v| v == "true" || v == "1")
    .unwrap_or(false);

    let target = CoverTarget::of(db, &album_dirs, &downloads).await?;
    match resolve_and_download_animated_cover_with_options(
        client,
        &artist,
        &album,
        target.path(),
        true,
    )
    .await
    {
        AnimatedCoverStatus::Success(webp_path) => {
            let mut errors = Vec::new();
            for dir in &album_dirs {
                if let Err(err) = apply_animated_cover_to_album_dir(
                    db,
                    dir,
                    &webp_path,
                    embed_animated_cover,
                    &downloads,
                )
                .await
                {
                    warn!(
                        artist,
                        album,
                        dir = %dir.display(),
                        error = %err,
                        "[AnimatedCover] Pending retry failed applying sidecars/embed"
                    );
                    errors.push(err);
                }
            }
            if !errors.is_empty() {
                retry_pending_cover(db, pending_id, retry_count, &errors.join("; ")).await;
            } else if in_flight {
                defer_pending_cover(db, pending_id, 120).await;
            } else {
                crate::db::write_or_log(
                    "animated_cover_pending",
                    sqlx::query("DELETE FROM animated_cover_pending WHERE id = ?")
                        .bind(pending_id)
                        .execute(db),
                )
                .await;
                info!(
                    artist,
                    album,
                    embed = embed_animated_cover,
                    "[AnimatedCover] ✓ Completed deferred animated cover for album"
                );
            }
        }
        AnimatedCoverStatus::NotFound => {
            crate::db::write_or_log(
                "animated_cover_pending",
                sqlx::query("DELETE FROM animated_cover_pending WHERE id = ?")
                    .bind(pending_id)
                    .execute(db),
            )
            .await;
        }
        AnimatedCoverStatus::SourceUnavailable(reason) | AnimatedCoverStatus::Failed(reason) => {
            retry_pending_cover(db, pending_id, retry_count, &reason).await;
        }
    }

    Ok(true)
}

/// Dónde descargar la portada animada: la primera carpeta que sea solo de este
/// álbum o, si todas son compartidas, una temporal que se borra al soltarla.
pub enum CoverTarget {
    AlbumDir(PathBuf),
    Scratch(PathBuf),
}

impl CoverTarget {
    pub async fn of(
        db: &sqlx::SqlitePool,
        dirs: &[PathBuf],
        downloads: &[AlbumDownload],
    ) -> Result<Self, String> {
        for dir in dirs {
            if !album_dir_is_shared(db, dir, downloads).await? {
                return Ok(Self::AlbumDir(dir.clone()));
            }
        }
        Ok(Self::Scratch(
            std::env::temp_dir().join(format!("syncify-cover-{}", uuid::Uuid::new_v4())),
        ))
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::AlbumDir(dir) | Self::Scratch(dir) => dir,
        }
    }
}

impl Drop for CoverTarget {
    fn drop(&mut self) {
        if let Self::Scratch(dir) = self {
            if let Err(error) = std::fs::remove_dir_all(&*dir) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    warn!(path = %dir.display(), %error, "[AnimatedCover] Could not remove the scratch folder");
                }
            }
        }
    }
}

/// Spawn the background worker that retries albums whose animated cover lookup
/// hit a transient error (e.g. HTTP 429/5xx) during downloads.
pub fn spawn_pending_animated_cover_worker(db: sqlx::SqlitePool) {
    tauri::async_runtime::spawn(async move {
        let client = crate::download::http_client::shared_http_client();
        // Give startup a brief breather before touching the network.
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            match process_one_pending_animated_cover(&db, client).await {
                Ok(true) => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Ok(false) => {
                    tokio::select! {
                        _ = PENDING_COVER_WAKE.notified() => {}
                        _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    }
                }
                Err(err) => {
                    warn!(error = %err, "[AnimatedCover] Pending retry worker error");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod motion_resilience_tests {
    use super::*;

    fn synthetic_animated_webp() -> Vec<u8> {
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\xf3\x01\0\xf3\x01\0".to_vec();
        webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        for _ in 0..2 {
            webp.extend_from_slice(b"ANMF\x18\0\0\0");
            webp.extend_from_slice(&[0u8; 16]);
            webp.extend_from_slice(b"VP8L\0\0\0\0");
        }
        let riff = (webp.len() as u32 - 8).to_le_bytes();
        webp[4..8].copy_from_slice(&riff);
        assert!(validate_animated_webp_bytes(&webp).is_ok());
        webp
    }

    /// Minimal valid FLAC file (magic + STREAMINFO block marked last).
    fn synthetic_minimal_flac() -> Vec<u8> {
        let mut flac = Vec::new();
        flac.extend_from_slice(b"fLaC");
        // Last metadata block flag (0x80) | STREAMINFO (0x00), length 34 bytes
        flac.push(0x80);
        flac.extend_from_slice(&[0x00, 0x00, 0x22]);
        // 34-byte STREAMINFO: min/max block size 4096, 44100 Hz, 2ch, 16-bit
        let mut si = [0u8; 34];
        si[0] = 0x10;
        si[1] = 0x00;
        si[2] = 0x10;
        si[3] = 0x00;
        // sample rate 44100 (0x0AC44) << 4 | channels-1 (1) << 1 | bps-1 (15)
        si[10] = 0x0A;
        si[11] = 0xC4;
        si[12] = 0x42;
        si[13] = 0xF0;
        flac.extend_from_slice(&si);
        flac
    }

    #[test]
    fn motion_gate_honors_retry_after_and_paces_globally() {
        let t0 = Instant::now();
        let mut gate = MotionCoverGate::new(t0);
        assert_eq!(gate.reserve(t0), Ok(Duration::ZERO));
        assert_eq!(gate.reserve(t0), Ok(MOTION_MIN_INTERVAL));

        gate.observe(true, Some(Duration::from_secs(7)), t0);
        assert_eq!(gate.reserve(t0), Err(Duration::from_secs(7)));
        assert_eq!(gate.take_cooldown_warning(t0), Some(Duration::from_secs(7)));
        assert_eq!(gate.take_cooldown_warning(t0), None);

        // After cooldown expires, reserve succeeds cleanly.
        let t1 = t0 + Duration::from_secs(8);
        assert_eq!(gate.reserve(t1), Ok(Duration::ZERO));
    }

    #[tokio::test]
    async fn itunes_429_is_transient_error_not_cached_as_not_found() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        motion_gate().reset_for_tests(Instant::now(), Duration::ZERO);
        clear_animated_cover_cache();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            // Return 429 with Retry-After > MOTION_MAX_INLINE_WAIT so lookup
            // fails fast as TransientError instead of converting to NotFound.
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 10\r\n\r\nrate limit";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let endpoints = MotionApiEndpoints {
            itunes_base: format!("http://{addr}"),
            apple_catalog_base: format!("http://{addr}"),
            tidal_base: "http://127.0.0.1:9".to_string(),
        };
        let client = Client::new();
        let res = motion_stream_candidates_with_token_and_endpoints(
            &client,
            &endpoints,
            "fake-token",
            "Rate Limited Artist",
            "Rate Limited Album",
            &["us"],
        )
        .await;

        motion_gate().reset_for_tests(Instant::now(), MOTION_MIN_INTERVAL);

        let err =
            res.expect_err("HTTP 429 must propagate as Err (SourceUnavailable), never Ok([])");
        assert!(
            err.contains("429"),
            "HTTP status must be preserved in error: {err}"
        );

        // Must NOT be stored in ANIMATED_COVER_ALBUM_CACHE as NotFound!
        let cached = ANIMATED_COVER_ALBUM_CACHE.read().ok().and_then(|g| {
            g.as_ref().and_then(|m| {
                m.get(&album_cache_key(
                    "Rate Limited Artist",
                    "Rate Limited Album",
                ))
                .cloned()
            })
        });
        assert!(
            cached.is_none(),
            "transient 429 must never be cached as NotFound"
        );
    }

    #[tokio::test]
    async fn apple_catalog_429_retries_after_retry_after_and_recovers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        motion_gate().reset_for_tests(Instant::now(), Duration::ZERO);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for attempt in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let resp = if attempt == 0 {
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 4\r\n\r\nbusy".to_string()
                } else {
                    let body = r#"{"data":[{"attributes":{"editorialVideo":{"motionDetailSquare":{"video":"https://mvod.itunes.apple.com/ok.m3u8"}}}}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = Client::new();
        let outcome = apple_catalog_json(
            &client,
            "fake-token",
            format!("http://{addr}/v1/catalog/us/albums/123?extend=editorialVideo"),
        )
        .await;
        motion_gate().reset_for_tests(Instant::now(), MOTION_MIN_INTERVAL);

        match outcome {
            MotionLookupResult::Found(json) => {
                assert_eq!(
                    motion_video_url(&json["data"][0]["attributes"]),
                    Some("https://mvod.itunes.apple.com/ok.m3u8")
                );
            }
            other => panic!("expected Found after 429 retry, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn bypass_negative_cache_allows_sweep_to_skip_stale_not_found() {
        clear_animated_cover_cache();
        let key = album_cache_key("Cached Artist", "Cached Album");
        if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
            guard
                .get_or_insert_with(HashMap::new)
                .insert(key, CachedAlbumCover::NotFound);
        }

        let offline = Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:9").unwrap())
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();

        // Without bypass, cached NotFound is returned without touching network.
        let cached_res = resolve_and_download_animated_cover_with_options(
            &offline,
            "Cached Artist",
            "Cached Album",
            dir.path(),
            false,
        )
        .await;
        assert_eq!(cached_res, AnimatedCoverStatus::NotFound);

        // With bypass (sweep/retry mode), it ignores the cached NotFound and
        // attempts resolution (failing with SourceUnavailable on the closed proxy).
        clear_apple_music_token_cache();
        let bypassed_res = resolve_and_download_animated_cover_with_options(
            &offline,
            "Cached Artist",
            "Cached Album",
            dir.path(),
            true,
        )
        .await;
        assert!(
            matches!(bypassed_res, AnimatedCoverStatus::SourceUnavailable(_)),
            "bypass_negative_cache=true must skip cached NotFound, got {bypassed_res:?}"
        );
    }

    #[tokio::test]
    async fn pending_animated_cover_completes_sidecars_and_embeds_into_flac() {
        clear_animated_cover_cache();
        motion_gate().reset_for_tests(Instant::now(), Duration::ZERO);

        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('dl_generate_animated_cover', 'true'), ('dl_embed_animated_cover', 'true')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .execute(&pool)
        .await
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("01 - Song.flac");
        std::fs::write(&flac_path, synthetic_minimal_flac()).unwrap();

        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Pending Artist') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        let album_id: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Pending Album') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(album_id)
            .bind(artist_id)
            .execute(&pool)
            .await
            .unwrap();
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id) VALUES ('Pending Song', ?) RETURNING id",
        )
        .bind(album_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(flac_path.to_string_lossy().as_ref())
        .execute(&pool)
        .await
        .unwrap();

        // Enqueue a due pending row (simulating a previous 429 during download).
        sqlx::query(
            "INSERT INTO animated_cover_pending (artist, album, retry_count, last_error, next_retry_at)
             VALUES ('Pending Artist', 'Pending Album', 0, 'HTTP 429', datetime('now', '-5 seconds'))",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Populate animated WebP bytes in cache so the retry resolves offline.
        let webp = synthetic_animated_webp();
        set_cached_animated_cover_bytes("Pending Artist", "Pending Album", webp.clone());

        let processed = process_one_pending_animated_cover(&pool, &Client::new())
            .await
            .unwrap();
        assert!(processed);

        // Pending row must be cleared once completed.
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM animated_cover_pending")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(remaining, 0);

        // All sidecars must exist and match the animated WebP bytes.
        for sidecar in [
            "cover.webp",
            "cover.animated.webp",
            "folder.webp",
            "animated.webp",
        ] {
            assert_eq!(std::fs::read(dir.path().join(sidecar)).unwrap(), webp);
        }

        // The FLAC file must now carry the animated WebP as CoverFront!
        let pic = crate::services::flac_picture::extract_cover_picture(&flac_path)
            .expect("FLAC must have embedded CoverFront after pending completion");
        assert_eq!(pic.mime_type, "image/webp");
        assert_eq!(pic.data, webp);
        assert_eq!(
            pic.cover_type,
            syncify_core_domain::cover_rules::CoverType::AnimatedWebp
        );
    }

    #[tokio::test]
    async fn apply_animated_cover_switches_coexistence_modes_and_respects_folder_cover_setting() {
        let pool = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("01 - Track.flac");
        std::fs::write(&flac_path, synthetic_minimal_flac()).unwrap();

        // Start with a static JPEG embedded inside the FLAC (typical pre-existing download).
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08];
        jpg.extend_from_slice(&24u16.to_be_bytes());
        jpg.extend_from_slice(&24u16.to_be_bytes());
        jpg.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        let mut tag = metaflac::Tag::read_from_path(&flac_path).unwrap();
        tag.push_block(metaflac::Block::Picture(
            syncify_flac_writer::prepare_flac_picture(&jpg).unwrap(),
        ));
        tag.save().unwrap();
        seed_download(&pool, "Album", "Track", &flac_path, None).await;
        let files = album_downloads(&pool, "Artist", "Album").await.unwrap();

        let webp = synthetic_animated_webp();
        let webp_path = dir.path().join("cover.webp");
        std::fs::write(&webp_path, &webp).unwrap();

        // 1. Default mode (`animated_in_static_out`) with `dl_generate_cover_art = true`:
        //    FLAC has ONLY animated WebP CoverFront; static JPEG is rescued into cover.jpg.
        let updated =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
                .await
                .unwrap();
        assert_eq!(updated, 1);
        let tag = metaflac::Tag::read_from_path(&flac_path).unwrap();
        assert_eq!(tag.pictures().count(), 1);
        let front = tag.pictures().next().unwrap();
        assert_eq!(front.picture_type, metaflac::block::PictureType::CoverFront);
        assert_eq!(front.mime_type, "image/webp");
        assert!(dir.path().join("cover.jpg").is_file());

        // 2. Switch to `both_embedded`: FLAC now holds animated CoverFront + secondary static JPEG.
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('dl_animated_cover_coexistence', 'both_embedded')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .execute(&pool)
        .await
        .unwrap();
        let updated =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
                .await
                .unwrap();
        assert_eq!(updated, 1);
        let tag = metaflac::Tag::read_from_path(&flac_path).unwrap();
        assert_eq!(tag.pictures().count(), 2);
        let static_pic = crate::services::flac_picture::extract_static_cover_picture(&flac_path)
            .expect("secondary static picture must be embedded");
        assert_eq!(static_pic.picture_type, metaflac::block::PictureType::Other);
        assert_eq!(static_pic.mime_type, "image/jpeg");

        // 3. Remove cover.jpg and disable dl_generate_cover_art: the only copy of
        //    the static cover is inside the FLAC, so it stays there and no
        //    cover.jpg is created.
        std::fs::remove_file(dir.path().join("cover.jpg")).unwrap();
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES
               ('dl_animated_cover_coexistence', 'animated_in_static_out'),
               ('dl_generate_cover_art', 'false')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .execute(&pool)
        .await
        .unwrap();
        let before = std::fs::read(&flac_path).unwrap();
        let updated =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
                .await
                .unwrap();
        assert_eq!(updated, 0);
        assert_eq!(std::fs::read(&flac_path).unwrap(), before);
        assert!(
            !dir.path().join("cover.jpg").exists(),
            "dl_generate_cover_art=false must be respected"
        );
    }

    fn synthetic_jpeg(side: u16) -> Vec<u8> {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08];
        jpg.extend_from_slice(&side.to_be_bytes());
        jpg.extend_from_slice(&side.to_be_bytes());
        jpg.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        jpg
    }

    /// FLAC sintético con «audio», etiqueta ALBUM y, si se piden, imágenes.
    fn write_flac(path: &Path, album: &str, pictures: &[(metaflac::block::PictureType, u16)]) {
        let mut bytes = synthetic_minimal_flac();
        bytes.extend_from_slice(format!("audio of {}", path.display()).as_bytes());
        std::fs::write(path, bytes).unwrap();
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        tag.vorbis_comments_mut()
            .set("ALBUM", vec![album.to_string()]);
        for (kind, side) in pictures {
            let mut pic =
                syncify_flac_writer::prepare_flac_picture(&synthetic_jpeg(*side)).unwrap();
            pic.picture_type = *kind;
            tag.push_block(metaflac::Block::Picture(pic));
        }
        tag.write_to_path(path).unwrap();
    }

    async fn seed_download(
        pool: &sqlx::SqlitePool,
        album: &str,
        title: &str,
        path: &Path,
        service: Option<&str>,
    ) -> i64 {
        sqlx::query("INSERT OR IGNORE INTO artists (id, name) VALUES (900, 'Artist')")
            .execute(pool)
            .await
            .unwrap();
        let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE title = ?")
            .bind(album)
            .fetch_optional(pool)
            .await
            .unwrap();
        let album_id = match existing {
            Some(id) => id,
            None => {
                let id: i64 =
                    sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
                        .bind(album)
                        .fetch_one(pool)
                        .await
                        .unwrap();
                sqlx::query(
                    "INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, 900, 1)",
                )
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
                id
            }
        };
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, album_id) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(album_id)
                .fetch_one(pool)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, effective_service, file_hash, file_size_bytes)
             VALUES (?, ?, 'FLAC', ?, 'old-hash', 1)",
        )
        .bind(track_id)
        .bind(path.to_string_lossy().as_ref())
        .bind(service)
        .execute(pool)
        .await
        .unwrap();
        track_id
    }

    fn animated_front(path: &Path) -> bool {
        metaflac::Tag::read_from_path(path)
            .unwrap()
            .pictures()
            .any(|pic| pic.mime_type == "image/webp")
    }

    #[tokio::test]
    async fn animated_cover_only_rewrites_the_album_downloads_in_a_shared_folder() {
        use metaflac::block::PictureType::CoverFront;
        let pool = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let [own, own_with_art, other, imported, loose] = [
            "a1.flac",
            "a2.flac",
            "b1.flac",
            "imported.flac",
            "loose.flac",
        ]
        .map(|name| dir.path().join(name));
        write_flac(&own, "Alpha", &[]);
        write_flac(&own_with_art, "Alpha", &[(CoverFront, 24)]);
        write_flac(&other, "Beta", &[(CoverFront, 32)]);
        write_flac(&imported, "Alpha", &[]);
        write_flac(&loose, "Gamma", &[(CoverFront, 40)]);
        seed_download(&pool, "Alpha", "One", &own, Some("qobuz")).await;
        seed_download(&pool, "Alpha", "Two", &own_with_art, Some("qobuz")).await;
        seed_download(&pool, "Beta", "Other", &other, Some("qobuz")).await;
        seed_download(&pool, "Alpha", "Mine", &imported, Some("local")).await;
        let untouched: Vec<_> = [&own_with_art, &other, &imported, &loose]
            .map(|path| (path.clone(), std::fs::read(path).unwrap()))
            .into();

        let webp = synthetic_animated_webp();
        let source = tempfile::tempdir().unwrap();
        let webp_path = source.path().join("cover.webp");
        std::fs::write(&webp_path, &webp).unwrap();
        let files = album_downloads(&pool, "Artist", "Alpha").await.unwrap();
        let updated =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
                .await
                .unwrap();

        assert_eq!(updated, 1);
        assert!(animated_front(&own));
        for (path, bytes) in untouched {
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{}", path.display());
        }
        for sidecar in ["cover.webp", "folder.webp", "cover.jpg"] {
            assert!(!dir.path().join(sidecar).exists(), "{sidecar}");
        }
        let (hash, size): (String, i64) =
            sqlx::query_as("SELECT file_hash, file_size_bytes FROM downloads WHERE file_path = ?")
                .bind(own.to_string_lossy().as_ref())
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_ne!(hash, "old-hash");
        assert_eq!(size as u64, std::fs::metadata(&own).unwrap().len());

        // Con el permiso de Ajustes, lo importado entra como lo demás.
        sqlx::query("UPDATE metadata_preferences SET write_enriched_tags_to_external = 1")
            .execute(&pool)
            .await
            .unwrap();
        apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
            .await
            .unwrap();
        assert!(animated_front(&imported));
    }

    #[tokio::test]
    async fn static_artwork_without_an_identical_copy_is_never_removed() {
        use metaflac::block::PictureType::{CoverBack, CoverFront};
        let pool = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let different = dir.path().join("01.flac");
        let with_back = dir.path().join("02.flac");
        write_flac(&different, "Alpha", &[(CoverFront, 24)]);
        write_flac(&with_back, "Alpha", &[(CoverFront, 32), (CoverBack, 48)]);
        seed_download(&pool, "Alpha", "One", &different, None).await;
        seed_download(&pool, "Alpha", "Two", &with_back, None).await;
        std::fs::write(dir.path().join("cover.jpg"), synthetic_jpeg(32)).unwrap();
        let before = [
            std::fs::read(&different).unwrap(),
            std::fs::read(&with_back).unwrap(),
        ];
        let webp_path = dir.path().join("cover.webp");
        std::fs::write(&webp_path, synthetic_animated_webp()).unwrap();
        let files = album_downloads(&pool, "Artist", "Alpha").await.unwrap();

        let updated =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files)
                .await
                .unwrap();

        assert_eq!(updated, 0);
        assert_eq!(std::fs::read(&different).unwrap(), before[0]);
        assert_eq!(std::fs::read(&with_back).unwrap(), before[1]);
        assert_eq!(
            std::fs::read(dir.path().join("cover.jpg")).unwrap(),
            synthetic_jpeg(32)
        );
    }

    #[tokio::test]
    async fn a_failed_cover_write_leaves_the_original_file_intact() {
        let pool = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let flac = dir.path().join("01.flac");
        write_flac(&flac, "Alpha", &[]);
        seed_download(&pool, "Alpha", "One", &flac, None).await;
        // La copia de trabajo no se puede crear: hace de disco lleno.
        std::fs::create_dir(dir.path().join(".01.flac.syncify-retag")).unwrap();
        let before = std::fs::read(&flac).unwrap();
        let webp_path = dir.path().join("cover.webp");
        std::fs::write(&webp_path, synthetic_animated_webp()).unwrap();
        let files = album_downloads(&pool, "Artist", "Alpha").await.unwrap();

        let result =
            apply_animated_cover_to_album_dir(&pool, dir.path(), &webp_path, true, &files).await;

        assert!(result.is_err(), "{result:?}");
        assert_eq!(std::fs::read(&flac).unwrap(), before);
        let hash: String = sqlx::query_scalar("SELECT file_hash FROM downloads")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(hash, "old-hash");
    }

    #[tokio::test]
    async fn pending_cover_stays_while_a_track_of_the_album_is_still_downloading() {
        clear_animated_cover_cache();
        motion_gate().reset_for_tests(Instant::now(), Duration::ZERO);
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('dl_generate_animated_cover', 'true'), ('dl_embed_animated_cover', 'true')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .execute(&pool)
        .await
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("01.flac");
        let second = dir.path().join("02.flac");
        write_flac(&first, "Alpha", &[]);
        seed_download(&pool, "Alpha", "One", &first, None).await;
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id) SELECT 'Two', id FROM albums WHERE title = 'Alpha' RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (?, 'downloading')")
            .bind(track)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO animated_cover_pending (artist, album, retry_count, last_error, next_retry_at)
             VALUES ('Artist', 'Alpha', 0, 'HTTP 429', datetime('now', '-5 seconds'))",
        )
        .execute(&pool)
        .await
        .unwrap();
        set_cached_animated_cover_bytes("Artist", "Alpha", synthetic_animated_webp());

        process_one_pending_animated_cover(&pool, &Client::new())
            .await
            .unwrap();
        assert!(animated_front(&first));
        let (retries, waiting): (i64, i64) = sqlx::query_as(
            "SELECT retry_count, next_retry_at > datetime('now') FROM animated_cover_pending",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((retries, waiting), (0, 1));

        // La segunda pista se entrega y el siguiente pase la completa.
        write_flac(&second, "Alpha", &[]);
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')",
        )
        .bind(track)
        .bind(second.to_string_lossy().as_ref())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE download_queue SET status = 'complete'")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE animated_cover_pending SET next_retry_at = datetime('now', '-1 second')",
        )
        .execute(&pool)
        .await
        .unwrap();
        process_one_pending_animated_cover(&pool, &Client::new())
            .await
            .unwrap();
        assert!(animated_front(&second));
        let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM animated_cover_pending")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(pending, 0);
    }

    #[tokio::test]
    async fn sources_that_all_fail_to_convert_are_an_error_not_a_missing_cover() {
        let candidates = [
            "https://mvod.itunes.apple.com/one.m3u8".to_string(),
            "https://mvod.itunes.apple.com/two.m3u8".to_string(),
        ];
        for count in [1, 2] {
            let status =
                first_converted_cover(&candidates[..count], "Artist", "Alpha", |_| async {
                    AnimatedCoverStatus::Failed("ffmpeg exit error".to_string())
                })
                .await;
            assert_eq!(
                status,
                AnimatedCoverStatus::Failed("ffmpeg exit error".to_string())
            );
        }
    }
}
