//! Last.fm API client for genre/tag enrichment and scrobbling
//!
//! Uses Last.fm's `track.getTopTags` API for genre tags and signed Web Services
//! 2.0 methods (`auth.getToken`, `auth.getSession`, `track.updateNowPlaying`,
//! `track.scrobble`) for user scrobbling.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::sleep;

pub const LASTFM_API_BASE: &str = "https://ws.audioscrobbler.com/2.0";
pub const LASTFM_AUTH_URL_BASE: &str = "https://www.last.fm/api/auth/";
/// Last.fm `track.scrobble` accepts at most 50 scrobbles per request.
pub const LASTFM_MAX_BATCH_SIZE: usize = 50;

/// Last.fm tag response
#[derive(Debug, Clone, Deserialize)]
pub struct LastFmTagResponse {
    pub toptags: Option<TopTags>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TopTags {
    pub tag: Option<Vec<LastFmTag>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LastFmTag {
    pub name: String,
    pub count: i32,
}

/// Authenticated Last.fm user session returned by `auth.getSession`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastFmSession {
    pub name: String,
    pub key: String,
}

/// Track metadata for `track.updateNowPlaying`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastFmNowPlayingTrack {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub duration_sec: Option<u32>,
    pub track_number: Option<u32>,
}

/// Scrobble entry for `track.scrobble`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastFmScrobbleItem {
    pub artist: String,
    pub track: String,
    pub timestamp: i64,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub duration_sec: Option<u32>,
    pub track_number: Option<u32>,
}

/// Summary returned by `track.scrobble`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastFmScrobbleResponse {
    pub accepted: usize,
    pub ignored: usize,
}

/// Classified Last.fm API error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastFmError {
    /// Error code 9: Invalid session key — caller must pause retries until re-authenticated.
    InvalidSession(String),
    /// Missing local configuration (API key, secret, or session key) or auth failure (code 4/10/26).
    AuthError { code: Option<i32>, message: String },
    /// Transient network, 5xx, rate-limit (29), or temporary unavailability (11/16).
    Retryable(String),
    /// Non-retryable protocol or client error.
    Permanent { code: Option<i32>, message: String },
}

impl LastFmError {
    pub fn is_invalid_session(&self) -> bool {
        matches!(self, Self::InvalidSession(_))
    }

    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable(_))
    }
}

impl fmt::Display for LastFmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSession(msg) => write!(f, "Last.fm invalid session (code 9): {}", msg),
            Self::AuthError {
                code: Some(code),
                message,
            } => write!(f, "Last.fm auth error (code {}): {}", code, message),
            Self::AuthError {
                code: None,
                message,
            } => write!(f, "Last.fm auth error: {}", message),
            Self::Retryable(msg) => write!(f, "Last.fm transient error: {}", msg),
            Self::Permanent {
                code: Some(code),
                message,
            } => write!(f, "Last.fm error (code {}): {}", code, message),
            Self::Permanent {
                code: None,
                message,
            } => write!(f, "Last.fm error: {}", message),
        }
    }
}

impl std::error::Error for LastFmError {}

#[derive(Debug, Deserialize)]
struct RawLastFmError {
    error: Option<i32>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawGetTokenResponse {
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawGetSessionResponse {
    session: Option<RawSession>,
}

#[derive(Debug, Deserialize)]
struct RawSession {
    name: String,
    key: String,
}

#[derive(Debug, Deserialize)]
struct RawScrobbleResponse {
    scrobbles: Option<RawScrobblesContainer>,
}

#[derive(Debug, Deserialize)]
struct RawScrobblesContainer {
    #[serde(rename = "@attr")]
    attr: Option<RawScrobblesAttr>,
}

#[derive(Debug, Deserialize)]
struct RawScrobblesAttr {
    accepted: Option<usize>,
    ignored: Option<usize>,
}

/// Compute the Last.fm MD5 `api_sig` for a set of request parameters.
///
/// Per Last.fm Web Services auth spec:
/// 1. Exclude `format` and `callback` parameters.
/// 2. Sort remaining parameters alphabetically by parameter name (UTF-8 byte order).
/// 3. Concatenate `<name><value>` with raw (unencoded) values.
/// 4. Append `api_secret` and compute the lowercase MD5 hex digest.
pub fn compute_api_sig(params: &[(&str, &str)], api_secret: &str) -> String {
    let mut filtered: Vec<(&str, &str)> = params
        .iter()
        .copied()
        .filter(|(k, _)| *k != "format" && *k != "callback")
        .collect();
    filtered.sort_by_key(|(a, _)| *a);

    let mut raw = String::new();
    for (k, v) in filtered {
        raw.push_str(k);
        raw.push_str(v);
    }
    raw.push_str(api_secret);

    format!("{:x}", md5::compute(raw.as_bytes()))
}

fn classify_lastfm_error(code: i32, message: String) -> LastFmError {
    match code {
        9 => LastFmError::InvalidSession(message),
        4 | 10 | 26 => LastFmError::AuthError {
            code: Some(code),
            message,
        },
        11 | 16 | 29 => LastFmError::Retryable(format!("code {}: {}", code, message)),
        _ => LastFmError::Permanent {
            code: Some(code),
            message,
        },
    }
}

fn check_lastfm_body_error(body: &str) -> Result<(), LastFmError> {
    if let Ok(parsed) = serde_json::from_str::<RawLastFmError>(body) {
        if let Some(code) = parsed.error {
            let msg = parsed
                .message
                .unwrap_or_else(|| format!("Last.fm API error {}", code));
            return Err(classify_lastfm_error(code, msg));
        }
    }
    Ok(())
}

/// Last.fm API client with rate limiting
pub struct LastFmClient {
    client: Client,
    api_key: String,
    api_secret: Option<String>,
    session_key: Option<String>,
    base_url: String,
    last_request: AtomicU64,
}

impl LastFmClient {
    pub fn new(api_key: String) -> Self {
        Self::with_credentials(api_key, None, None)
    }

    pub fn with_credentials(
        api_key: String,
        api_secret: Option<String>,
        session_key: Option<String>,
    ) -> Self {
        Self {
            client: Client::builder()
                .timeout(Duration::from_secs(10))
                .user_agent("Syncify/1.0.0 (https://github.com/syncify/syncify)")
                .build()
                .unwrap_or_else(|_| Client::new()),
            api_key,
            api_secret,
            session_key,
            base_url: LASTFM_API_BASE.to_string(),
            last_request: AtomicU64::new(0),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Build the browser authorization URL for a token obtained via `auth.getToken`.
    pub fn auth_url(&self, token: &str) -> String {
        format!(
            "{}?api_key={}&token={}",
            LASTFM_AUTH_URL_BASE,
            urlencoding::encode(self.api_key.trim()),
            urlencoding::encode(token.trim())
        )
    }

    /// Enforce rate limit (5 requests per second max)
    async fn rate_limit(&self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        let last = self.last_request.load(Ordering::SeqCst);
        let min_interval_ms = 200; // 5 req/sec

        if now < last + min_interval_ms {
            let wait = last + min_interval_ms - now;
            sleep(Duration::from_millis(wait)).await;
        }

        self.last_request.store(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            Ordering::SeqCst,
        );
    }

    fn require_api_key_and_secret(&self) -> Result<(&str, &str), LastFmError> {
        let api_key = self.api_key.trim();
        if api_key.is_empty() {
            return Err(LastFmError::AuthError {
                code: None,
                message: "Last.fm API key is not configured".to_string(),
            });
        }
        let api_secret = self
            .api_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LastFmError::AuthError {
                code: None,
                message: "Last.fm API secret is not configured".to_string(),
            })?;
        Ok((api_key, api_secret))
    }

    fn require_session_credentials(&self) -> Result<(&str, &str, &str), LastFmError> {
        let (api_key, api_secret) = self.require_api_key_and_secret()?;
        let session_key = self
            .session_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LastFmError::AuthError {
                code: None,
                message: "Last.fm session key is not configured".to_string(),
            })?;
        Ok((api_key, api_secret, session_key))
    }

    async fn signed_get(&self, params: Vec<(String, String)>) -> Result<String, LastFmError> {
        let (_, api_secret) = self.require_api_key_and_secret()?;
        let borrowed: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let api_sig = compute_api_sig(&borrowed, api_secret);

        let mut query = params;
        query.push(("api_sig".to_string(), api_sig));
        query.push(("format".to_string(), "json".to_string()));

        self.rate_limit().await;

        let url = format!("{}/", self.base_url);
        let response = self
            .client
            .get(&url)
            .query(&query)
            .send()
            .await
            .map_err(|e| LastFmError::Retryable(format!("Last.fm request failed: {}", e)))?;

        self.handle_response(response).await
    }

    async fn signed_post(&self, params: Vec<(String, String)>) -> Result<String, LastFmError> {
        let (_, api_secret) = self.require_api_key_and_secret()?;
        let borrowed: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let api_sig = compute_api_sig(&borrowed, api_secret);

        let mut form = params;
        form.push(("api_sig".to_string(), api_sig));
        form.push(("format".to_string(), "json".to_string()));

        self.rate_limit().await;

        let url = format!("{}/", self.base_url);
        let response = self
            .client
            .post(&url)
            .form(&form)
            .send()
            .await
            .map_err(|e| LastFmError::Retryable(format!("Last.fm request failed: {}", e)))?;

        self.handle_response(response).await
    }

    async fn handle_response(&self, response: reqwest::Response) -> Result<String, LastFmError> {
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|e| LastFmError::Retryable(format!("Failed to read Last.fm body: {}", e)))?;

        check_lastfm_body_error(&body)?;

        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(LastFmError::Retryable(format!(
                "HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }
        if !status.is_success() {
            return Err(LastFmError::Permanent {
                code: None,
                message: format!("HTTP {}: {}", status.as_u16(), body),
            });
        }
        Ok(body)
    }

    /// `auth.getToken` — request a temporary authentication token.
    pub async fn auth_get_token(&self) -> Result<String, LastFmError> {
        let (api_key, _) = self.require_api_key_and_secret()?;
        let params = vec![
            ("method".to_string(), "auth.getToken".to_string()),
            ("api_key".to_string(), api_key.to_string()),
        ];
        let body = self.signed_get(params).await?;
        let parsed: RawGetTokenResponse =
            serde_json::from_str(&body).map_err(|e| LastFmError::Permanent {
                code: None,
                message: format!("Failed to parse auth.getToken response: {}", e),
            })?;
        parsed
            .token
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| LastFmError::Permanent {
                code: None,
                message: "Last.fm auth.getToken response did not include a token".to_string(),
            })
    }

    /// `auth.getSession` — exchange an authorized token for a permanent session key.
    pub async fn auth_get_session(&self, token: &str) -> Result<LastFmSession, LastFmError> {
        let (api_key, _) = self.require_api_key_and_secret()?;
        let token = token.trim();
        if token.is_empty() {
            return Err(LastFmError::Permanent {
                code: None,
                message: "Last.fm auth token is empty".to_string(),
            });
        }
        let params = vec![
            ("method".to_string(), "auth.getSession".to_string()),
            ("api_key".to_string(), api_key.to_string()),
            ("token".to_string(), token.to_string()),
        ];
        let body = self.signed_get(params).await?;
        let parsed: RawGetSessionResponse =
            serde_json::from_str(&body).map_err(|e| LastFmError::Permanent {
                code: None,
                message: format!("Failed to parse auth.getSession response: {}", e),
            })?;
        let session = parsed.session.ok_or_else(|| LastFmError::Permanent {
            code: None,
            message: "Last.fm auth.getSession response did not include a session".to_string(),
        })?;
        Ok(LastFmSession {
            name: session.name,
            key: session.key,
        })
    }

    /// `track.updateNowPlaying` — notify Last.fm that a track has started playing.
    pub async fn update_now_playing(
        &self,
        track: &LastFmNowPlayingTrack,
    ) -> Result<(), LastFmError> {
        let (api_key, _, sk) = self.require_session_credentials()?;
        let mut params = vec![
            ("method".to_string(), "track.updateNowPlaying".to_string()),
            ("api_key".to_string(), api_key.to_string()),
            ("sk".to_string(), sk.to_string()),
            ("artist".to_string(), track.artist.trim().to_string()),
            ("track".to_string(), track.track.trim().to_string()),
        ];
        if let Some(album) = track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            params.push(("album".to_string(), album.to_string()));
        }
        if let Some(album_artist) = track
            .album_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            params.push(("albumArtist".to_string(), album_artist.to_string()));
        }
        if let Some(duration) = track.duration_sec.filter(|&d| d > 0) {
            params.push(("duration".to_string(), duration.to_string()));
        }
        if let Some(track_number) = track.track_number.filter(|&n| n > 0) {
            params.push(("trackNumber".to_string(), track_number.to_string()));
        }
        let _ = self.signed_post(params).await?;
        Ok(())
    }

    /// `track.scrobble` — submit up to 50 scrobbles in a single batch request.
    pub async fn scrobble(
        &self,
        items: &[LastFmScrobbleItem],
    ) -> Result<LastFmScrobbleResponse, LastFmError> {
        if items.is_empty() {
            return Ok(LastFmScrobbleResponse {
                accepted: 0,
                ignored: 0,
            });
        }
        if items.len() > LASTFM_MAX_BATCH_SIZE {
            return Err(LastFmError::Permanent {
                code: None,
                message: format!(
                    "Last.fm track.scrobble supports at most {} items per request (got {})",
                    LASTFM_MAX_BATCH_SIZE,
                    items.len()
                ),
            });
        }
        let (api_key, _, sk) = self.require_session_credentials()?;
        let mut params = vec![
            ("method".to_string(), "track.scrobble".to_string()),
            ("api_key".to_string(), api_key.to_string()),
            ("sk".to_string(), sk.to_string()),
        ];
        for (idx, item) in items.iter().enumerate() {
            params.push((format!("artist[{}]", idx), item.artist.trim().to_string()));
            params.push((format!("track[{}]", idx), item.track.trim().to_string()));
            params.push((format!("timestamp[{}]", idx), item.timestamp.to_string()));
            if let Some(album) = item
                .album
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                params.push((format!("album[{}]", idx), album.to_string()));
            }
            if let Some(album_artist) = item
                .album_artist
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                params.push((format!("albumArtist[{}]", idx), album_artist.to_string()));
            }
            if let Some(duration) = item.duration_sec.filter(|&d| d > 0) {
                params.push((format!("duration[{}]", idx), duration.to_string()));
            }
            if let Some(track_number) = item.track_number.filter(|&n| n > 0) {
                params.push((format!("trackNumber[{}]", idx), track_number.to_string()));
            }
        }
        let body = self.signed_post(params).await?;
        let parsed: RawScrobbleResponse = serde_json::from_str(&body).map_err(|e| {
            LastFmError::Retryable(format!(
                "Invalid Last.fm scrobble acknowledgement JSON: {e}"
            ))
        })?;
        let attr = parsed.scrobbles.and_then(|s| s.attr).ok_or_else(|| {
            LastFmError::Retryable(
                "Last.fm scrobble response missing required @attr acknowledgement".to_string(),
            )
        })?;
        let (Some(accepted), Some(ignored)) = (attr.accepted, attr.ignored) else {
            return Err(LastFmError::Retryable(
                "Last.fm scrobble response missing accepted/ignored counts".to_string(),
            ));
        };
        Ok(LastFmScrobbleResponse { accepted, ignored })
    }

    /// Get top tags for a track
    pub async fn get_track_tags(
        &self,
        artist: &str,
        track: &str,
    ) -> Result<Vec<LastFmTag>, String> {
        if artist.is_empty() || track.is_empty() {
            return Ok(vec![]);
        }

        self.rate_limit().await;

        let url = format!(
            "{}/?method=track.gettoptags&artist={}&track={}&api_key={}&format=json",
            self.base_url,
            urlencoding::encode(artist),
            urlencoding::encode(track),
            self.api_key
        );

        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Last.fm request failed: {}", e))?;

        if !response.status().is_success() {
            return Ok(vec![]); // Return empty on error, don't fail
        }

        let data: LastFmTagResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse Last.fm response: {}", e))?;

        Ok(data.toptags.and_then(|t| t.tag).unwrap_or_default())
    }

    /// Extract genre from tags (first tag above threshold count)
    pub fn extract_genre(tags: &[LastFmTag]) -> Option<String> {
        // Common genre mappings from Last.fm tags
        let genre_map: HashMap<&str, &str> = [
            ("rock", "Rock"),
            ("pop", "Pop"),
            ("electronic", "Electronic"),
            ("hip-hop", "Hip-Hop"),
            ("hip hop", "Hip-Hop"),
            ("rap", "Hip-Hop"),
            ("jazz", "Jazz"),
            ("classical", "Classical"),
            ("metal", "Metal"),
            ("alternative", "Alternative"),
            ("indie", "Indie"),
            ("r&b", "R&B"),
            ("rnb", "R&B"),
            ("soul", "Soul"),
            ("country", "Country"),
            ("folk", "Folk"),
            ("blues", "Blues"),
            ("punk", "Punk"),
            ("reggae", "Reggae"),
            ("latin", "Latin"),
            ("dance", "Dance"),
            ("house", "House"),
            ("techno", "Techno"),
            ("ambient", "Ambient"),
            ("k-pop", "K-Pop"),
            ("kpop", "K-Pop"),
            ("j-pop", "J-Pop"),
            ("jpop", "J-Pop"),
        ]
        .into_iter()
        .collect();

        // Find first tag that matches a known genre
        for tag in tags.iter().take(10) {
            let tag_lower = tag.name.to_lowercase();
            if let Some(genre) = genre_map.get(tag_lower.as_str()) {
                return Some(genre.to_string());
            }

            // Check for partial matches
            for (pattern, genre) in &genre_map {
                if tag_lower.contains(pattern) {
                    return Some(genre.to_string());
                }
            }
        }

        // Fallback: use first tag if count is high enough
        tags.first()
            .filter(|t| t.count >= 50)
            .map(|t| t.name.clone())
    }

    /// Extract subgenre from tags (second distinct genre tag)
    pub fn extract_subgenre(tags: &[LastFmTag], primary_genre: Option<&str>) -> Option<String> {
        let primary_lower = primary_genre.map(|g| g.to_lowercase());

        tags.iter()
            .take(5)
            .filter(|t| t.count >= 20)
            .map(|t| t.name.clone())
            .find(|name| {
                let name_lower = name.to_lowercase();
                primary_lower
                    .as_ref()
                    .map(|p| !name_lower.contains(p))
                    .unwrap_or(true)
            })
    }
}

impl Default for LastFmClient {
    fn default() -> Self {
        Self::new(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn api_sig_sorts_alphabetically_excludes_format_and_callback_and_hashes_md5() {
        let params = [
            ("track", "Reckoner"),
            ("format", "json"),
            ("method", "track.scrobble"),
            ("callback", "cb"),
            ("artist", "Radiohead"),
            ("api_key", "mykey123"),
        ];
        // Sorted excluding format/callback:
        // api_keymykey123artistRadioheadmethodtrack.scrobbletrackReckoner + secret
        let expected_raw =
            "api_keymykey123artistRadioheadmethodtrack.scrobbletrackReckonermysecret";
        let expected = format!("{:x}", md5::compute(expected_raw.as_bytes()));

        let sig = compute_api_sig(&params, "mysecret");
        assert_eq!(sig, expected);
        assert_eq!(sig.len(), 32);
    }

    #[test]
    fn api_sig_handles_utf8_characters_without_url_encoding() {
        let params = [
            ("artist", "Sigur Rós"),
            ("track", "Hoppípolla"),
            ("method", "track.updateNowPlaying"),
            ("api_key", "k1"),
        ];
        let expected_raw = "api_keyk1artistSigur Rósmethodtrack.updateNowPlayingtrackHoppípollasec";
        let expected = format!("{:x}", md5::compute(expected_raw.as_bytes()));
        assert_eq!(compute_api_sig(&params, "sec"), expected);
    }

    async fn spawn_mock_http(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 16384];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status_line,
                body.len(),
                body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            req
        });
        (format!("http://{}", addr), handle)
    }

    #[tokio::test]
    async fn auth_get_token_and_get_session_sign_and_parse() {
        let (base_url, handle) = spawn_mock_http("200 OK", r#"{"token":"tok_abc"}"#).await;
        let client =
            LastFmClient::with_credentials("key1".to_string(), Some("sec1".to_string()), None)
                .with_base_url(base_url);
        let token = client.auth_get_token().await.expect("token");
        assert_eq!(token, "tok_abc");
        let req = handle.await.expect("join");
        assert!(req.contains("method=auth.getToken"));
        assert!(req.contains("api_sig="));
        assert!(req.contains("format=json"));

        let (base_url2, handle2) = spawn_mock_http(
            "200 OK",
            r#"{"session":{"name":"jdoe","key":"sk_xyz","subscriber":0}}"#,
        )
        .await;
        let client2 =
            LastFmClient::with_credentials("key1".to_string(), Some("sec1".to_string()), None)
                .with_base_url(base_url2);
        let session = client2.auth_get_session("tok_abc").await.expect("session");
        assert_eq!(session.name, "jdoe");
        assert_eq!(session.key, "sk_xyz");
        let req2 = handle2.await.expect("join");
        assert!(req2.contains("method=auth.getSession"));
        assert!(req2.contains("token=tok_abc"));
        assert!(req2.contains("api_sig="));
    }

    #[tokio::test]
    async fn scrobble_error_code_9_maps_to_invalid_session() {
        let (base_url, _handle) = spawn_mock_http(
            "200 OK",
            r#"{"error":9,"message":"Invalid session key - Please re-authenticate"}"#,
        )
        .await;
        let client = LastFmClient::with_credentials(
            "key1".to_string(),
            Some("sec1".to_string()),
            Some("expired_sk".to_string()),
        )
        .with_base_url(base_url);

        let err = client
            .scrobble(&[LastFmScrobbleItem {
                artist: "Radiohead".to_string(),
                track: "Reckoner".to_string(),
                timestamp: 1_700_000_000,
                album: Some("In Rainbows".to_string()),
                album_artist: None,
                duration_sec: Some(290),
                track_number: Some(7),
            }])
            .await
            .expect_err("expected code 9 error");
        assert!(err.is_invalid_session());
    }

    #[tokio::test]
    async fn scrobble_rejects_batches_above_50() {
        let client = LastFmClient::with_credentials(
            "key1".to_string(),
            Some("sec1".to_string()),
            Some("sk1".to_string()),
        );
        let items: Vec<LastFmScrobbleItem> = (0..51)
            .map(|i| LastFmScrobbleItem {
                artist: "Artist".to_string(),
                track: format!("Track {}", i),
                timestamp: 1_700_000_000 + i,
                album: None,
                album_artist: None,
                duration_sec: None,
                track_number: None,
            })
            .collect();
        let err = client
            .scrobble(&items)
            .await
            .expect_err("expected cap error");
        assert!(matches!(err, LastFmError::Permanent { .. }));
    }
}
