//! ListenBrainz API client for now-playing updates and scrobbling.
//!
//! Supports:
//! - `GET /1/validate-token`
//! - `POST /1/submit-listens` (`playing_now`, `single`, and `import`)

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::time::Duration;

pub const LISTENBRAINZ_API_BASE: &str = "https://api.listenbrainz.org";

/// Metadata for a track submitted to ListenBrainz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenBrainzTrackMetadata {
    pub artist_name: String,
    pub track_name: String,
    pub release_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub tracknumber: Option<u32>,
    pub isrc: Option<String>,
    pub recording_mbid: Option<String>,
}

/// A completed listen to submit to ListenBrainz (`single` or `import`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenBrainzListen {
    pub listened_at: i64,
    pub track_metadata: ListenBrainzTrackMetadata,
}

/// Result of `GET /1/validate-token`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenBrainzTokenValidation {
    pub valid: bool,
    pub user_name: Option<String>,
    pub message: Option<String>,
}

/// Classified ListenBrainz API error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListenBrainzError {
    /// HTTP 401 or invalid token — caller should pause retries until re-authenticated.
    Unauthorized(String),
    /// Transient network, 429 rate-limit, or 5xx error — safe to retry with backoff.
    Retryable(String),
    /// Non-retryable 4xx / invalid payload error.
    Permanent(String),
}

impl ListenBrainzError {
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Unauthorized(_))
    }

    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable(_))
    }
}

impl fmt::Display for ListenBrainzError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized(msg) => write!(f, "ListenBrainz unauthorized: {}", msg),
            Self::Retryable(msg) => write!(f, "ListenBrainz transient error: {}", msg),
            Self::Permanent(msg) => write!(f, "ListenBrainz error: {}", msg),
        }
    }
}

impl std::error::Error for ListenBrainzError {}

#[derive(Debug, Deserialize)]
struct RawValidateTokenResponse {
    valid: Option<bool>,
    user_name: Option<String>,
    message: Option<String>,
}

/// Build the `track_metadata` JSON object for ListenBrainz.
pub fn build_track_metadata_json(meta: &ListenBrainzTrackMetadata) -> Value {
    let mut additional_info = serde_json::Map::new();
    additional_info.insert("media_player".to_string(), json!("Syncify"));
    additional_info.insert("submission_client".to_string(), json!("Syncify"));
    if let Some(duration_ms) = meta.duration_ms.filter(|&d| d > 0) {
        additional_info.insert("duration_ms".to_string(), json!(duration_ms));
    }
    if let Some(tracknumber) = meta.tracknumber.filter(|&n| n > 0) {
        additional_info.insert("tracknumber".to_string(), json!(tracknumber));
    }
    if let Some(isrc) = meta
        .isrc
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        additional_info.insert("isrc".to_string(), json!(isrc));
    }
    if let Some(mbid) = meta
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        additional_info.insert("recording_mbid".to_string(), json!(mbid));
    }

    let mut obj = serde_json::Map::new();
    obj.insert("artist_name".to_string(), json!(meta.artist_name.trim()));
    obj.insert("track_name".to_string(), json!(meta.track_name.trim()));
    if let Some(release) = meta
        .release_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        obj.insert("release_name".to_string(), json!(release));
    }
    obj.insert(
        "additional_info".to_string(),
        Value::Object(additional_info),
    );
    Value::Object(obj)
}

/// Build a `playing_now` submission payload.
pub fn build_playing_now_payload(track: &ListenBrainzTrackMetadata) -> Value {
    json!({
        "listen_type": "playing_now",
        "payload": [
            {
                "track_metadata": build_track_metadata_json(track)
            }
        ]
    })
}

/// Build a `single` listen submission payload.
pub fn build_single_payload(listen: &ListenBrainzListen) -> Value {
    json!({
        "listen_type": "single",
        "payload": [
            {
                "listened_at": listen.listened_at,
                "track_metadata": build_track_metadata_json(&listen.track_metadata)
            }
        ]
    })
}

/// Build an `import` batch submission payload.
pub fn build_import_payload(listens: &[ListenBrainzListen]) -> Value {
    let items: Vec<Value> = listens
        .iter()
        .map(|listen| {
            json!({
                "listened_at": listen.listened_at,
                "track_metadata": build_track_metadata_json(&listen.track_metadata)
            })
        })
        .collect();
    json!({
        "listen_type": "import",
        "payload": items
    })
}

/// ListenBrainz HTTP client.
pub struct ListenBrainzClient {
    client: Client,
    user_token: String,
    base_url: String,
}

impl ListenBrainzClient {
    pub fn new(user_token: String) -> Self {
        Self {
            client: Client::builder()
                .timeout(Duration::from_secs(10))
                .user_agent("Syncify/1.0.0 (https://github.com/MadManJohnSmith/Syncify)")
                .build()
                .unwrap_or_else(|_| Client::new()),
            user_token,
            base_url: LISTENBRAINZ_API_BASE.to_string(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    fn auth_header(&self) -> String {
        format!("Token {}", self.user_token.trim())
    }

    /// `GET /1/validate-token`
    pub async fn validate_token(&self) -> Result<ListenBrainzTokenValidation, ListenBrainzError> {
        if self.user_token.trim().is_empty() {
            return Err(ListenBrainzError::Unauthorized(
                "ListenBrainz user token is empty".to_string(),
            ));
        }

        let url = format!("{}/1/validate-token", self.base_url);
        let response = self
            .client
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, self.auth_header())
            .send()
            .await
            .map_err(|e| ListenBrainzError::Retryable(format!("request failed: {}", e)))?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();

        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ListenBrainzError::Unauthorized(if body.is_empty() {
                "HTTP 401 Unauthorized".to_string()
            } else {
                body
            }));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(ListenBrainzError::Retryable(format!(
                "HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }
        if !status.is_success() {
            return Err(ListenBrainzError::Permanent(format!(
                "HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }

        let parsed: RawValidateTokenResponse = serde_json::from_str(&body).map_err(|e| {
            ListenBrainzError::Permanent(format!("invalid validate-token JSON: {}", e))
        })?;

        let valid = parsed.valid.unwrap_or(false);
        if !valid {
            return Err(ListenBrainzError::Unauthorized(
                parsed
                    .message
                    .unwrap_or_else(|| "Token is invalid".to_string()),
            ));
        }

        Ok(ListenBrainzTokenValidation {
            valid,
            user_name: parsed.user_name,
            message: parsed.message,
        })
    }

    /// `POST /1/submit-listens` with `listen_type = "playing_now"`.
    pub async fn submit_playing_now(
        &self,
        track: &ListenBrainzTrackMetadata,
    ) -> Result<(), ListenBrainzError> {
        let payload = build_playing_now_payload(track);
        self.submit_payload(&payload).await
    }

    /// `POST /1/submit-listens` with `listen_type = "single"`.
    pub async fn submit_single(
        &self,
        listen: &ListenBrainzListen,
    ) -> Result<(), ListenBrainzError> {
        let payload = build_single_payload(listen);
        self.submit_payload(&payload).await
    }

    /// `POST /1/submit-listens` with `listen_type = "import"`.
    pub async fn submit_import(
        &self,
        listens: &[ListenBrainzListen],
    ) -> Result<(), ListenBrainzError> {
        if listens.is_empty() {
            return Ok(());
        }
        let payload = build_import_payload(listens);
        self.submit_payload(&payload).await
    }

    async fn submit_payload(&self, payload: &Value) -> Result<(), ListenBrainzError> {
        if self.user_token.trim().is_empty() {
            return Err(ListenBrainzError::Unauthorized(
                "ListenBrainz user token is empty".to_string(),
            ));
        }

        let url = format!("{}/1/submit-listens", self.base_url);
        let response = self
            .client
            .post(&url)
            .header(reqwest::header::AUTHORIZATION, self.auth_header())
            .json(payload)
            .send()
            .await
            .map_err(|e| ListenBrainzError::Retryable(format!("request failed: {}", e)))?;

        let status = response.status();
        if status.is_success() {
            return Ok(());
        }

        let body = response.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ListenBrainzError::Unauthorized(if body.is_empty() {
                "HTTP 401 Unauthorized".to_string()
            } else {
                body
            }));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(ListenBrainzError::Retryable(format!(
                "HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }
        Err(ListenBrainzError::Permanent(format!(
            "HTTP {}: {}",
            status.as_u16(),
            body
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_meta() -> ListenBrainzTrackMetadata {
        ListenBrainzTrackMetadata {
            artist_name: "Radiohead".to_string(),
            track_name: "Reckoner".to_string(),
            release_name: Some("In Rainbows".to_string()),
            duration_ms: Some(290_000),
            tracknumber: Some(7),
            isrc: Some("GBAYE0701168".to_string()),
            recording_mbid: Some("11111111-2222-3333-4444-555555555555".to_string()),
        }
    }

    #[test]
    fn playing_now_payload_matches_listenbrainz_schema() {
        let payload = build_playing_now_payload(&sample_meta());
        assert_eq!(payload["listen_type"], "playing_now");
        let items = payload["payload"].as_array().expect("payload array");
        assert_eq!(items.len(), 1);
        assert!(items[0].get("listened_at").is_none());
        assert_eq!(items[0]["track_metadata"]["artist_name"], "Radiohead");
        assert_eq!(items[0]["track_metadata"]["track_name"], "Reckoner");
        assert_eq!(items[0]["track_metadata"]["release_name"], "In Rainbows");
        assert_eq!(
            items[0]["track_metadata"]["additional_info"]["duration_ms"],
            290_000
        );
        assert_eq!(
            items[0]["track_metadata"]["additional_info"]["isrc"],
            "GBAYE0701168"
        );
        assert_eq!(
            items[0]["track_metadata"]["additional_info"]["media_player"],
            "Syncify"
        );
    }

    #[test]
    fn single_and_import_payloads_include_listened_at() {
        let listen1 = ListenBrainzListen {
            listened_at: 1_700_000_100,
            track_metadata: sample_meta(),
        };
        let single = build_single_payload(&listen1);
        assert_eq!(single["listen_type"], "single");
        assert_eq!(single["payload"][0]["listened_at"], 1_700_000_100);
        assert_eq!(
            single["payload"][0]["track_metadata"]["track_name"],
            "Reckoner"
        );

        let listen2 = ListenBrainzListen {
            listened_at: 1_700_000_400,
            track_metadata: ListenBrainzTrackMetadata {
                artist_name: "Portishead".to_string(),
                track_name: "Roads".to_string(),
                release_name: None,
                duration_ms: None,
                tracknumber: None,
                isrc: None,
                recording_mbid: None,
            },
        };
        let import = build_import_payload(&[listen1, listen2]);
        assert_eq!(import["listen_type"], "import");
        let items = import["payload"].as_array().expect("payload array");
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["listened_at"], 1_700_000_400);
        assert!(items[1]["track_metadata"].get("release_name").is_none());
    }

    async fn spawn_mock_http(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 8192];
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
    async fn validate_token_sends_authorization_header_and_parses_user() {
        let (base_url, handle) = spawn_mock_http(
            "200 OK",
            r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"alice"}"#,
        )
        .await;
        let client = ListenBrainzClient::new("lb-secret-token".to_string()).with_base_url(base_url);
        let result = client.validate_token().await.expect("valid token");
        assert!(result.valid);
        assert_eq!(result.user_name.as_deref(), Some("alice"));
        let req = handle.await.expect("join");
        assert!(req.starts_with("GET /1/validate-token "));
        assert!(req
            .to_lowercase()
            .contains("authorization: token lb-secret-token"));
    }

    #[tokio::test]
    async fn submit_listens_401_maps_to_unauthorized() {
        let (base_url, handle) = spawn_mock_http(
            "401 Unauthorized",
            r#"{"code":401,"error":"Invalid token"}"#,
        )
        .await;
        let client = ListenBrainzClient::new("bad-token".to_string()).with_base_url(base_url);
        let err = client
            .submit_playing_now(&sample_meta())
            .await
            .expect_err("expected 401");
        assert!(err.is_unauthorized());
        let req = handle.await.expect("join");
        assert!(req.starts_with("POST /1/submit-listens "));
    }
}
