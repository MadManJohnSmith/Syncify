//! Motion / Animated Cover Art Downloader & Converter for `src-tauri`
//!
//! Fuentes, en orden:
//! 1. Apple Music: token (JWT) del bundle JS del web player -> iTunes Search
//!    -> Catálogo con `editorialVideo` (HLS .m3u8) probando storefronts.
//! 2. Tidal (fallback): búsqueda anónima con `x-tidal-token` (bundle público)
//!    -> campo `videoCover` del álbum (UUID) -> MP4 en resources.tidal.com.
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
#[allow(dead_code)] // Cubierta por `tests/batch_cache_optimization_and_parity_test.rs`.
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

/// Cached album animated cover entry
#[derive(Debug, Clone)]
enum CachedAlbumCover {
    Bytes(Vec<u8>),
    NotFound,
    SourceUnavailable(String),
}

/// Album-level cache for motion covers (prevents duplicate queries for multiple tracks in the same album)
static ANIMATED_COVER_ALBUM_CACHE: RwLock<Option<HashMap<String, CachedAlbumCover>>> =
    RwLock::new(None);

/// Clear the album-level animated cover cache (useful for testing)
#[allow(dead_code)] // Cubierta por `tests/batch_cache_optimization_and_parity_test.rs`, `tests/fresh_install_adversarial_pipeline_test.rs`.
pub fn clear_animated_cover_cache() {
    if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
        *guard = Some(HashMap::new());
    }
}

/// Set an animated cover in the album-level cache directly (useful for testing)
#[allow(dead_code)] // Cubierta por `tests/fresh_install_adversarial_pipeline_test.rs`.
pub fn set_cached_animated_cover_bytes(artist: &str, album: &str, bytes: Vec<u8>) {
    let cache_key = format!(
        "{}:::{}",
        artist.to_lowercase().trim(),
        album.to_lowercase().trim()
    );
    if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
        let cache = guard.get_or_insert_with(HashMap::new);
        cache.insert(cache_key, CachedAlbumCover::Bytes(bytes));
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
#[allow(dead_code)] // Cubierta por `tests/animated_cover_security_test.rs`.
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

/// Look up motion-cover URLs for `artist - album` on Tidal's anonymous
/// catalog. Returns empty (not an error) when nothing matches or the catalog
/// is unreachable: Tidal is a fallback, never a hard dependency.
async fn tidal_motion_cover_candidates(client: &Client, artist: &str, album: &str) -> Vec<String> {
    let query = format!("{} {}", artist.trim(), album.trim());

    for country in TIDAL_CATALOG_COUNTRIES {
        let search_url = format!(
            "{}/search?query={}&limit=10&countryCode={}",
            TIDAL_CATALOG_BASE,
            urlencoding::encode(&query),
            country
        );
        let response = client
            .get(&search_url)
            .header(
                "x-tidal-token",
                syncify_tidal_downloader::DEFAULT_TIDAL_CLIENT_ID_FALLBACK,
            )
            .send()
            .await;
        let Ok(response) = response else {
            return Vec::new();
        };
        if !response.status().is_success() {
            continue;
        }
        let Ok(json) = response.json::<serde_json::Value>().await else {
            continue;
        };
        let Some(items) = json["albums"]["items"].as_array() else {
            continue;
        };

        // Search items carry `videoCover` but elide the artist, so the match
        // happens on the album endpoint (which includes artist.name).
        let lookups: Vec<&serde_json::Value> = items
            .iter()
            .filter(|item| item.get("videoCover").is_some_and(|v| !v.is_null()))
            .take(TIDAL_MAX_ALBUM_LOOKUPS)
            .collect();

        for item in lookups {
            let Some(id) = item["id"]
                .as_str()
                .map(|s| s.to_string())
                .or_else(|| item["id"].as_u64().map(|v| v.to_string()))
            else {
                continue;
            };
            let album_url = format!(
                "{}/albums/{}?countryCode={}",
                TIDAL_CATALOG_BASE, id, country
            );
            let Ok(response) = client
                .get(&album_url)
                .header(
                    "x-tidal-token",
                    syncify_tidal_downloader::DEFAULT_TIDAL_CLIENT_ID_FALLBACK,
                )
                .send()
                .await
            else {
                continue;
            };
            if !response.status().is_success() {
                continue;
            }
            let Ok(album_json) = response.json::<serde_json::Value>().await else {
                continue;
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
                return urls;
            }
        }
    }

    Vec::new()
}

/// Construct secure FFmpeg command line arguments for HLS stream conversion to animated WebP.
/// Enforces protocol whitelist before the input argument to prevent SSRF and local file leaks.
pub fn build_ffmpeg_animated_cover_args<'a>(
    m3u8_url: &'a str,
    output_path: &'a str,
) -> Vec<&'a str> {
    vec![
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
#[allow(dead_code)] // Cubierta por `tests/animated_cover_mp4_sidecar_test.rs`.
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

    let webp_str = webp_path.to_str().ok_or("Invalid UTF-8 in webp path")?;
    let output_str = output_mp4_path
        .to_str()
        .ok_or("Invalid UTF-8 in output path")?;
    let args = build_ffmpeg_webp_to_mp4_args(webp_str, output_str);

    let ffmpeg_child = crate::cmd_utils::create_tokio_command("ffmpeg")
        .args(&args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();

    let result = match tokio::time::timeout(std::time::Duration::from_secs(30), ffmpeg_child).await
    {
        Ok(res) => res,
        Err(_) => {
            let _ = tokio::fs::remove_file(output_mp4_path).await;
            return Err("FFmpeg WebP to MP4 transcode timed out after 30s".to_string());
        }
    };

    match result {
        Ok(output) => {
            if !output.status.success() {
                let _ = tokio::fs::remove_file(output_mp4_path).await;
                let err_msg = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "FFmpeg WebP to MP4 transcode failed with status {}: {}",
                    output.status,
                    err_msg.lines().next().unwrap_or("unknown error")
                ));
            }

            if output_mp4_path.exists() {
                let size = std::fs::metadata(output_mp4_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                if size >= 100 {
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

                let _ = tokio::fs::remove_file(output_mp4_path).await;
                return Err(format!("FFmpeg generated undersized MP4 ({} bytes)", size));
            }

            Err("FFmpeg reported success but did not create the MP4 output".to_string())
        }
        Err(e) => Err(format!("Failed to spawn FFmpeg: {}", e)),
    }
}

async fn write_cover_or_log(path: &Path, bytes: &[u8]) {
    if let Err(error) = tokio::fs::write(path, bytes).await {
        warn!(path = %path.display(), %error, "[AnimatedCover] Could not save an animated cover");
    }
}

/// Download animated album cover art from Apple Music with explicit status and album-level caching.
pub async fn resolve_and_download_animated_cover(
    client: &Client,
    artist: &str,
    album: &str,
    target_dir: &Path,
) -> AnimatedCoverStatus {
    if artist.trim().is_empty() || album.trim().is_empty() {
        return AnimatedCoverStatus::NotFound;
    }

    let cache_key = format!(
        "{}:::{}",
        artist.to_lowercase().trim(),
        album.to_lowercase().trim()
    );

    // Check album-level cache (lock is dropped immediately)
    let cached_entry = if let Ok(guard) = ANIMATED_COVER_ALBUM_CACHE.read() {
        guard.as_ref().and_then(|c| c.get(&cache_key).cloned())
    } else {
        None
    };

    if let Some(cached) = cached_entry {
        match cached {
            CachedAlbumCover::NotFound => {
                debug!(
                    "[AnimatedCover] Reusing cached NotFound for '{} - {}'",
                    artist, album
                );
                return AnimatedCoverStatus::NotFound;
            }
            CachedAlbumCover::SourceUnavailable(reason) => {
                return AnimatedCoverStatus::SourceUnavailable(reason);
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

    // Cache the result for this album
    let cached_to_store = match &status {
        AnimatedCoverStatus::Success(path) => {
            if let Ok(bytes) = tokio::fs::read(path).await {
                Some(CachedAlbumCover::Bytes(bytes))
            } else {
                None
            }
        }
        AnimatedCoverStatus::NotFound => Some(CachedAlbumCover::NotFound),
        AnimatedCoverStatus::SourceUnavailable(reason) => {
            Some(CachedAlbumCover::SourceUnavailable(reason.clone()))
        }
        _ => None,
    };

    if let Some(entry) = cached_to_store {
        if let Ok(mut guard) = ANIMATED_COVER_ALBUM_CACHE.write() {
            let cache = guard.get_or_insert_with(HashMap::new);
            cache.insert(cache_key, entry);
        }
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

/// GET al catálogo de Apple Music. `None` ante cualquier fallo: esa tienda no
/// aporta nada y se sigue con la siguiente.
async fn apple_catalog_json(
    client: &Client,
    am_token: &str,
    url: String,
) -> Option<serde_json::Value> {
    let response = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", am_token))
        .header("Origin", "https://music.apple.com")
        .header("Referer", "https://music.apple.com/")
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .send()
        .await
        .ok()?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
        return None;
    }
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// Consulta con dueño de sus datos: así cabe en un stream con concurrencia.
fn catalog_lookup(
    client: &Client,
    am_token: &str,
    storefront: &str,
    url: String,
) -> futures::future::BoxFuture<'static, (String, Option<serde_json::Value>)> {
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

/// Álbumes de iTunes que casan con `artist - album` para un término.
async fn itunes_collection_ids(client: &Client, term: &str, artist: &str, album: &str) -> Vec<u64> {
    let itunes_url = format!(
        "https://itunes.apple.com/search?term={}&entity=album&limit=15",
        urlencoding::encode(term)
    );
    let Ok(response) = client.get(&itunes_url).send().await else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(json) = response.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    let Some(results) = json["results"].as_array() else {
        return Vec::new();
    };
    results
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
        .collect()
}

/// Vídeo de portada en Apple Music: primero por id de álbum y, si ninguno lo
/// tiene, por búsqueda en el catálogo de cada tienda. Acaba en el primero.
async fn apple_motion_stream(
    client: &Client,
    am_token: &str,
    artist: &str,
    album: &str,
    storefronts: &[&str],
) -> Option<String> {
    let mut tried = std::collections::HashSet::new();
    for term in motion_search_terms(artist, album) {
        for cid in itunes_collection_ids(client, &term, artist, album).await {
            if !tried.insert(cid) {
                continue;
            }
            // `buffered` conserva el orden de las tiendas.
            let requests: Vec<_> = storefronts
                .iter()
                .map(|sf| {
                    let url = format!(
                        "https://amp-api.music.apple.com/v1/catalog/{}/albums/{}?extend=editorialVideo",
                        sf, cid
                    );
                    catalog_lookup(client, am_token, sf, url)
                })
                .collect();
            let mut lookups = futures::stream::iter(requests).buffered(MOTION_LOOKUP_CONCURRENCY);
            while let Some((sf, json)) = lookups.next().await {
                let video = json
                    .as_ref()
                    .and_then(|json| motion_video_url(&json["data"][0]["attributes"]));
                if let Some(video) = video {
                    info!("[AnimatedCover] ✓ Found animated cover HLS stream via ID {} on '{}' for '{} - {}'", cid, sf, artist, album);
                    return Some(video.to_string());
                }
            }
        }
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
                "https://amp-api.music.apple.com/v1/catalog/{}/search?term={}&types=albums&extend=editorialVideo&limit=10",
                sf,
                urlencoding::encode(term)
            );
            requests.push(catalog_lookup(client, am_token, sf, url));
        }
    }
    let mut searches = futures::stream::iter(requests).buffered(MOTION_LOOKUP_CONCURRENCY);
    while let Some((sf, json)) = searches.next().await {
        let Some(json) = json else { continue };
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
                return Some(video.to_string());
            }
        }
    }
    None
}

/// Vídeos de portada en orden de preferencia: Apple Music (HLS) y Tidal (MP4,
/// fallback anónimo). `Err` si Apple Music no dio token.
async fn motion_stream_candidates(
    client: &Client,
    artist: &str,
    album: &str,
    storefronts: &[&str],
) -> Result<Vec<String>, String> {
    let am_token = extract_apple_music_token(client).await.ok_or_else(|| {
        "Could not extract Apple Music developer token from web player".to_string()
    })?;
    let mut candidates = Vec::new();
    if let Some(url) = apple_motion_stream(client, &am_token, artist, album, storefronts).await {
        info!(
            "[AnimatedCover] Found animated artwork HLS stream: {}",
            redact_stream_url(&url)
        );
        candidates.push(sufficient_hls_variant(client, url).await);
    }
    candidates.extend(tidal_motion_cover_candidates(client, artist, album).await);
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

    let staged = dir.join("cover.part.webp");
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
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .status();
        match tokio::time::timeout(std::time::Duration::from_secs(30), conversion).await {
            Ok(Ok(_)) if is_animated_webp_file(&staged) => {
                tokio::fs::rename(&staged, &cover)
                    .await
                    .map_err(|e| format!("Failed to store the animated cover: {e}"))?;
                prune_playback_covers(cache_root);
                return Ok(Some(cover));
            }
            Ok(Ok(status)) => last_error = format!("ffmpeg produced no animation ({status})"),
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

    let multiple_sources = stream_candidates.len() > 1;
    for candidate in &stream_candidates {
        // Security Gate [SEC-015 / TASK-99]: Validate URL scheme and host whitelist before invoking FFmpeg
        let validated_url = match validate_hls_stream_url(candidate) {
            Ok(u) => u,
            Err(err) => {
                warn!(
                    "[AnimatedCover] Skipping candidate rejected as untrusted stream URL '{}': {}",
                    redact_stream_url(candidate),
                    err
                );
                continue;
            }
        };

        let status =
            convert_stream_to_animated_cover(validated_url.as_str(), target_dir, artist, album)
                .await;
        match &status {
            AnimatedCoverStatus::Success(_) => return status,
            AnimatedCoverStatus::Failed(_) if multiple_sources => {
                warn!(
                    "[AnimatedCover] Conversion failed for one source, trying the next for '{} - {}'",
                    artist, album
                );
            }
            _ => return status,
        }
    }

    AnimatedCoverStatus::NotFound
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
    // Step 3: Convert stream to animated WebP using ffmpeg with 30s timeout
    let webp_path = target_dir.join("cover.webp");
    let output_str = webp_path.to_str().unwrap_or("cover.webp");
    let ffmpeg_args = build_ffmpeg_animated_cover_args(validated_url, output_str);

    let ffmpeg_child = crate::cmd_utils::create_tokio_command("ffmpeg")
        .args(&ffmpeg_args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();

    let webp_result =
        match tokio::time::timeout(std::time::Duration::from_secs(30), ffmpeg_child).await {
            Ok(res) => res,
            Err(_) => {
                warn!(
                    "[AnimatedCover] ffmpeg conversion timed out after 30s for '{} - {}'",
                    artist, album
                );
                let _ = tokio::fs::remove_file(&webp_path).await;
                return AnimatedCoverStatus::Failed(
                    "ffmpeg conversion timed out after 30s".to_string(),
                );
            }
        };

    match webp_result {
        Ok(r) => {
            if webp_path.exists() {
                let size = std::fs::metadata(&webp_path).map(|m| m.len()).unwrap_or(0);
                if size >= 30 {
                    if let Ok(bytes) = std::fs::read(&webp_path) {
                        match validate_animated_webp_bytes(&bytes) {
                            Ok(frames) => {
                                let cover_animated_webp = target_dir.join("cover.animated.webp");
                                let _ = std::fs::copy(&webp_path, &cover_animated_webp);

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
                                let _ = std::fs::remove_file(&webp_path);
                                return AnimatedCoverStatus::Failed(format!(
                                    "Invalid animated WebP: {}",
                                    e
                                ));
                            }
                        }
                    }
                } else {
                    warn!("[AnimatedCover] ffmpeg generated undersized file ({} bytes, < 30 bytes minimum)", size);
                    let _ = std::fs::remove_file(&webp_path);
                    return AnimatedCoverStatus::Failed(format!(
                        "ffmpeg generated undersized cover.webp ({} bytes)",
                        size
                    ));
                }
            }

            if r.status.success() {
                warn!("[AnimatedCover] ffmpeg completed successfully but cover.webp not found at {:?}", webp_path);
                AnimatedCoverStatus::Failed(
                    "ffmpeg completed successfully but cover.webp not found on disk".to_string(),
                )
            } else {
                let err_msg = String::from_utf8_lossy(&r.stderr);
                warn!(
                    "[AnimatedCover] ffmpeg animated WebP conversion failed: {}",
                    err_msg
                );
                AnimatedCoverStatus::Failed(format!(
                    "ffmpeg exit error: {}",
                    err_msg.lines().next().unwrap_or("unknown error")
                ))
            }
        }
        Err(e) => {
            warn!("[AnimatedCover] Failed to launch ffmpeg: {}", e);
            AnimatedCoverStatus::Failed(format!("Failed to spawn ffmpeg: {}", e))
        }
    }
}
