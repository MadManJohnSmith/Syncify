//! HTTP Retry Policy and Resilience Module
//!
//! Provides deterministic evaluation of HTTP response retries,
//! server-directed `Retry-After` header parsing (seconds or HTTP-date),
//! exponential backoff with jitter, and strict idempotency scoping.

use reqwest::{header, Method, StatusCode};
use std::time::{Duration, SystemTime};

/// The single retryability criterion shared by every service client (Tidal,
/// Qobuz, Spotify, Deezer, SoundCloud and Apple Music) and by the download
/// path.
///
/// Transient = worth trying again later without the caller changing anything:
/// `429 Too Many Requests` (the service asked us to slow down), `408 Request
/// Timeout` (nothing was answered in time) and any `5xx` server error.
/// Everything else — including `401`/`403`, which only a re-authentication can
/// fix — is terminal for the current attempt loop.
///
/// Clients that hand failures around as formatted strings instead of statuses
/// must classify them with [`is_transient_error_message`].
pub fn is_transient_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::REQUEST_TIMEOUT
        || status.is_server_error()
}

/// [`is_transient_status`] for clients whose public API returns `Result<_, String>`
/// (paginators, importers): the formatted message has to carry the classification.
///
/// Authentication/authorization failures are terminal and must be surfaced to
/// the caller; rate limits and server/network hiccups are transient and worth
/// another page fetch. A terminal HTTP status is recognised only as a
/// standalone three-digit token, so an item id such as `401` in a message body
/// does not masquerade as an auth rejection.
pub fn is_transient_error_message(err: &str) -> bool {
    if err.contains("RequiresAuth")
        || mentions_terminal_status(err)
        || crate::services::session_verdict::stopped_service(err).is_some()
    {
        return false;
    }
    true
}

/// `true` when `err` mentions 401 or 403 as a standalone status code.
fn mentions_terminal_status(err: &str) -> bool {
    err.split(|c: char| !c.is_ascii_digit())
        .filter(|token| token.len() == 3)
        .any(|token| token == "401" || token == "403")
}

/// Configuration for HTTP retry policy
#[derive(Debug, Clone)]
pub struct RetryConfig {
    /// Maximum number of retry attempts
    pub max_retries: u32,
    /// Base backoff duration (default: 500ms)
    pub initial_backoff: Duration,
    /// Maximum backoff duration cap (default: 30s)
    pub max_backoff: Duration,
    /// Backoff multiplier (default: 2.0)
    pub backoff_factor: f64,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(30),
            backoff_factor: 2.0,
        }
    }
}

/// Decision returned after evaluating an HTTP response or failure
#[derive(Debug, PartialEq, Eq)]
pub enum RetryDecision {
    /// Request succeeded (2xx) or does not require retry
    Success,
    /// Do not retry (permanent client error like 401/403/404, non-idempotent operation, or cancellation)
    DoNotRetry(String),
    /// Retry after the calculated duration
    RetryAfter(Duration),
    /// Max retries exceeded
    MaxRetriesExceeded,
}

/// Evaluates HTTP responses and determines retry suitability
pub struct HttpRetryPolicy {
    config: RetryConfig,
}

impl HttpRetryPolicy {
    /// Create a new policy with default config
    pub fn new() -> Self {
        Self {
            config: RetryConfig::default(),
        }
    }

    /// La política que piden los ajustes de red (#782): reintentos y pausa
    /// fija de Ajustes → Advanced. Sin ajustes cargados, la política por
    /// defecto. Un `Retry-After` del servidor sigue siendo el suelo.
    pub fn configured() -> Self {
        let Some(settings) = crate::services::network_settings::current() else {
            return Self::new();
        };
        Self {
            config: RetryConfig {
                max_retries: settings.max_retries,
                initial_backoff: settings.retry_delay,
                max_backoff: settings.retry_delay,
                backoff_factor: 1.0,
            },
        }
    }

    /// Create a policy with custom config
    pub fn with_config(config: RetryConfig) -> Self {
        Self { config }
    }

    /// Determines if an HTTP method is considered inherently idempotent (e.g., GET, HEAD, PUT)
    pub fn is_method_idempotent(method: &Method) -> bool {
        matches!(
            *method,
            Method::GET | Method::HEAD | Method::PUT | Method::OPTIONS
        )
    }

    /// Helper to parse HTTP-date (IMF-fixdate / RFC 2822 / RFC 1123) via `chrono`
    fn parse_http_date_to_secs(date_str: &str) -> Option<i64> {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(date_str) {
            return Some(dt.timestamp());
        }

        if let Ok(naive) =
            chrono::NaiveDateTime::parse_from_str(date_str, "%a, %d %b %Y %H:%M:%S GMT")
        {
            return Some(naive.and_utc().timestamp());
        }

        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(date_str, "%d %b %Y %H:%M:%S GMT")
        {
            return Some(naive.and_utc().timestamp());
        }

        None
    }

    /// Parses a `Retry-After` header value into a `Duration`.
    /// Supports both integer seconds ("120") and HTTP-date ("Sun, 06 Nov 1994 08:49:37 GMT").
    pub fn parse_retry_after_header(header_val: &str, now: SystemTime) -> Option<Duration> {
        let trimmed = header_val.trim();

        // 1. Try parsing integer seconds
        if let Ok(seconds) = trimmed.parse::<u64>() {
            return Some(Duration::from_secs(seconds));
        }

        // 2. Try parsing HTTP-date (RFC 2822 / IMF-fixdate)
        if let Some(target_secs) = Self::parse_http_date_to_secs(trimmed) {
            let now_secs = now
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            if target_secs > now_secs {
                return Some(Duration::from_secs((target_secs - now_secs) as u64));
            } else {
                return Some(Duration::from_secs(0));
            }
        }

        None
    }

    /// Computes bounded exponential backoff for a given attempt (0-indexed)
    pub fn calculate_backoff(&self, attempt: u32) -> Duration {
        let factor = self.config.backoff_factor.powi(attempt as i32);
        let backoff_secs = self.config.initial_backoff.as_secs_f64() * factor;
        let clamped = backoff_secs.min(self.config.max_backoff.as_secs_f64());
        Duration::from_secs_f64(clamped)
    }

    /// Evaluates network-level errors (timeouts, connection drops)
    pub fn evaluate_network_error(
        &self,
        method: &Method,
        attempt: u32,
        is_idempotent_override: bool,
        is_cancelled: bool,
    ) -> RetryDecision {
        if is_cancelled {
            return RetryDecision::DoNotRetry("Request cancelled".into());
        }

        let is_safe = Self::is_method_idempotent(method) || is_idempotent_override;
        if !is_safe {
            return RetryDecision::DoNotRetry(format!(
                "Method {} is non-idempotent and retry on network error is not explicitly enabled",
                method
            ));
        }

        if attempt >= self.config.max_retries {
            return RetryDecision::MaxRetriesExceeded;
        }

        let backoff = self.calculate_backoff(attempt);
        RetryDecision::RetryAfter(backoff)
    }

    /// Evaluates a response and attempt index to determine if a retry should occur.
    /// `is_idempotent_override` allows non-GET requests to explicitly opt-in to retries if safe.
    pub fn evaluate_response(
        &self,
        method: &Method,
        status: StatusCode,
        headers: &header::HeaderMap,
        attempt: u32,
        is_idempotent_override: bool,
        is_cancelled: bool,
        now: SystemTime,
    ) -> RetryDecision {
        if is_cancelled {
            return RetryDecision::DoNotRetry("Request cancelled".into());
        }

        if status.is_success() {
            return RetryDecision::Success;
        }

        // Permanent client errors (401, 403, 404, 422) must never be retried
        if matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::UNPROCESSABLE_ENTITY
        ) {
            return RetryDecision::DoNotRetry(format!("Permanent status code {}", status));
        }

        // Idempotency Check: POST/DELETE/PATCH are not retried unless explicitly overridden
        let is_safe = Self::is_method_idempotent(method) || is_idempotent_override;
        if !is_safe {
            return RetryDecision::DoNotRetry(format!(
                "Method {} is non-idempotent and retry is not explicitly enabled",
                method
            ));
        }

        // Max retries check
        if attempt >= self.config.max_retries {
            return RetryDecision::MaxRetriesExceeded;
        }

        // Check for 429 Too Many Requests or 5xx Transient Server Errors
        let is_transient = is_transient_status(status);
        if !is_transient {
            return RetryDecision::DoNotRetry(format!("Non-transient status code {}", status));
        }

        // Calculate base backoff
        let calculated_backoff = self.calculate_backoff(attempt);

        // Check for Retry-After header
        let server_retry_after = headers
            .get(header::RETRY_AFTER)
            .and_then(|h| h.to_str().ok())
            .and_then(|val| Self::parse_retry_after_header(val, now));

        // Rule: delay = max(retry_after, calculated_backoff)
        let final_delay = match server_retry_after {
            Some(server_delay) => server_delay.max(calculated_backoff),
            None => calculated_backoff,
        };

        RetryDecision::RetryAfter(final_delay)
    }
}

impl Default for HttpRetryPolicy {
    fn default() -> Self {
        Self::new()
    }
}

/// Formatting for permanent (non-transient) HTTP error responses returned by [`send_with_retry`].
#[derive(Debug, Clone, Copy)]
pub enum NonTransientErrorFormat<'a> {
    /// `"{prefix} failed ({status}): {truncated_body}"` with body truncated to `max_bytes`.
    FailedWithStatus { prefix: &'a str, max_bytes: usize },
    /// `"{prefix} {status}: {body}"` without truncation.
    ApiError { prefix: &'a str },
}

/// Options controlling rate-limiting, logging, and error formatting for [`send_with_retry`].
#[derive(Debug, Clone, Copy)]
pub struct ClientRetryOptions<'a> {
    /// Registered profile key in `GLOBAL_RATE_LIMITER` (e.g. `"apple_music"`, `"tidal"`, `"qobuz"`).
    pub service: &'a str,
    /// Human-readable operation label used in retry warning logs.
    pub operation: &'a str,
    /// Prefix used when retries are exhausted: `"{error_prefix} failed after {max_attempts} attempts: {last_error}"`.
    pub error_prefix: &'a str,
    /// How permanent (non-transient) HTTP error responses are formatted.
    pub non_transient_format: NonTransientErrorFormat<'a>,
}

/// UTF-8-safe truncation to at most `max_bytes` bytes.
fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Shared async retry loop for streaming service clients.
///
/// Acquires `GLOBAL_RATE_LIMITER` before each attempt, penalizes on transient
/// rate-limit responses via `penalize_on_rate_limit`, retries transient HTTP
/// statuses (`is_transient_status`) and transport failures up to
/// `network_settings::max_attempts(3)` with `500 * (1 << attempt)` ms backoff
/// scaled by `network_settings::delay`, and fails fast on permanent client errors.
pub async fn send_with_retry<F, Fut, E>(
    options: &ClientRetryOptions<'_>,
    mut build_and_send: F,
) -> Result<reqwest::Response, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, E>>,
    E: syncify_core_domain::account_http::SendFailure,
{
    let max_attempts = crate::services::network_settings::max_attempts(3);
    let mut last_error = String::new();

    for attempt in 0..max_attempts {
        crate::services::rate_limiter::GLOBAL_RATE_LIMITER
            .acquire(options.service)
            .await;

        match build_and_send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    return Ok(response);
                } else if is_transient_status(status) {
                    crate::services::rate_limiter::penalize_on_rate_limit(
                        options.service,
                        status,
                        response.headers(),
                    )
                    .await;
                    let text = response.text().await.unwrap_or_default();
                    last_error = format!(
                        "API error ({}): {}",
                        status,
                        truncate_utf8_bytes(&text, 100)
                    );
                    tracing::warn!(
                        "{} attempt {} failed ({}), retrying...",
                        options.operation,
                        attempt + 1,
                        status
                    );
                } else {
                    let text = response.text().await.unwrap_or_default();
                    let err = match options.non_transient_format {
                        NonTransientErrorFormat::FailedWithStatus { prefix, max_bytes } => {
                            format!(
                                "{} failed ({}): {}",
                                prefix,
                                status,
                                truncate_utf8_bytes(&text, max_bytes)
                            )
                        }
                        NonTransientErrorFormat::ApiError { prefix } => {
                            format!("{} {}: {}", prefix, status, text)
                        }
                    };
                    return Err(err);
                }
            }
            Err(e) => {
                if let Some(reason) = e.refusal() {
                    return Err(reason.to_string());
                }
                last_error = format!("Request failed: {}", e);
                tracing::warn!(
                    "{} attempt {} failed: {}, retrying...",
                    options.operation,
                    attempt + 1,
                    e
                );
            }
        }

        if attempt + 1 < max_attempts {
            let delay_ms = 500u64.saturating_mul(1u64 << attempt.min(62));
            tokio::time::sleep(crate::services::network_settings::delay(
                Duration::from_millis(delay_ms),
            ))
            .await;
        }
    }

    Err(format!(
        "{} failed after {} attempts: {}",
        options.error_prefix, max_attempts, last_error
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_transient_error_message_matches_the_status_criterion() {
        assert!(is_transient_error_message(
            "Request failed: connection reset"
        ));
        assert!(is_transient_error_message("Deezer API error (503): busy"));
        assert!(is_transient_error_message(
            "Spotify API error (429): slow down"
        ));
        assert!(is_transient_error_message("Request timed out"));

        // Terminal auth failures must reach the caller, never be retried away.
        assert!(!is_transient_error_message(
            "RequiresAuth: Tidal API authentication failed (HTTP 401)"
        ));
        assert!(!is_transient_error_message(
            "Tidal API error (403): forbidden"
        ));
        assert!(!is_transient_error_message(
            "SoundCloud API error 401 Unauthorized"
        ));

        // Only standalone three-digit tokens count as a status, so an id that
        // merely contains 401/403 (as the previous substring match did) is not
        // mistaken for an auth rejection.
        assert!(is_transient_error_message(
            "Add to favorites failed (404): track 1401 not in library"
        ));
    }

    #[test]
    fn test_parse_retry_after_http_date() {
        let date_str = "Sun, 06 Nov 1994 08:49:37 GMT";
        let target_secs = HttpRetryPolicy::parse_http_date_to_secs(date_str).unwrap();

        let now_secs = target_secs - 30;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(now_secs as u64);

        let delay = HttpRetryPolicy::parse_retry_after_header(date_str, now);
        assert_eq!(delay, Some(Duration::from_secs(30)));

        // IMF-fixdate without weekday
        let no_weekday = "06 Nov 1994 08:49:37 GMT";
        assert_eq!(
            HttpRetryPolicy::parse_retry_after_header(no_weekday, now),
            Some(Duration::from_secs(30))
        );

        // Past HTTP-date clamps to 0s
        let after = SystemTime::UNIX_EPOCH + Duration::from_secs((target_secs + 5) as u64);
        assert_eq!(
            HttpRetryPolicy::parse_retry_after_header(date_str, after),
            Some(Duration::from_secs(0))
        );

        // Integer seconds and invalid values
        assert_eq!(
            HttpRetryPolicy::parse_retry_after_header(" 120 ", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            HttpRetryPolicy::parse_retry_after_header("not-a-date", now),
            None
        );
    }

    #[test]
    fn test_non_idempotent_post_not_retried_by_default() {
        let policy = HttpRetryPolicy::new();
        let headers = header::HeaderMap::new();
        let now = SystemTime::now();

        let decision = policy.evaluate_response(
            &Method::POST,
            StatusCode::TOO_MANY_REQUESTS,
            &headers,
            0,
            false, // no opt-in
            false,
            now,
        );

        assert!(matches!(decision, RetryDecision::DoNotRetry(_)));
    }

    #[test]
    fn test_retry_after_header_takes_priority_if_larger() {
        let policy = HttpRetryPolicy::new();
        let mut headers = header::HeaderMap::new();
        headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
        let now = SystemTime::now();

        let decision = policy.evaluate_response(
            &Method::GET,
            StatusCode::TOO_MANY_REQUESTS,
            &headers,
            0, // attempt 0 -> backoff 500ms
            false,
            false,
            now,
        );

        assert_eq!(decision, RetryDecision::RetryAfter(Duration::from_secs(60)));
    }

    #[test]
    fn test_evaluate_response_decision_table() {
        let policy = HttpRetryPolicy::new();
        let headers = header::HeaderMap::new();
        let now = SystemTime::now();

        // (nombre, método, estado, intento, cancelado, esperado)
        let cases = [
            (
                "máximo de reintentos alcanzado",
                Method::GET,
                StatusCode::INTERNAL_SERVER_ERROR,
                3, // attempt 3 >= max_retries 3
                false,
                RetryDecision::MaxRetriesExceeded,
            ),
            (
                "cancelado",
                Method::GET,
                StatusCode::TOO_MANY_REQUESTS,
                0,
                true,
                RetryDecision::DoNotRetry("Request cancelled".into()),
            ),
            (
                "429 reintentable",
                Method::GET,
                StatusCode::TOO_MANY_REQUESTS,
                0, // attempt 0 -> backoff 500ms
                false,
                RetryDecision::RetryAfter(Duration::from_millis(500)),
            ),
        ];

        for (name, method, status, attempt, is_cancelled, expected) in cases {
            let decision = policy.evaluate_response(
                &method,
                status,
                &headers,
                attempt,
                false,
                is_cancelled,
                now,
            );
            assert_eq!(decision, expected, "{name}");
        }
    }

    #[test]
    fn test_exponential_backoff_growth_and_cap() {
        let config = RetryConfig {
            max_retries: 5,
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_millis(300),
            backoff_factor: 2.0,
        };
        let policy = HttpRetryPolicy::with_config(config);

        let b0 = policy.calculate_backoff(0);
        let b1 = policy.calculate_backoff(1);
        let b2 = policy.calculate_backoff(2);
        let b3 = policy.calculate_backoff(3);

        assert_eq!(b0, Duration::from_millis(100)); // 100ms
        assert_eq!(b1, Duration::from_millis(200)); // 200ms
        assert_eq!(b2, Duration::from_millis(300)); // Capped at 300ms
        assert_eq!(b3, Duration::from_millis(300)); // Capped at 300ms
    }

    #[test]
    fn test_truncate_utf8_bytes_respects_char_boundaries() {
        assert_eq!(truncate_utf8_bytes("hello", 10), "hello");
        assert_eq!(truncate_utf8_bytes("hello world", 5), "hello");
        // "é" is 2 bytes in UTF-8; cutting at byte 2 must back off to byte 1.
        assert_eq!(truncate_utf8_bytes("aé", 2), "a");
        assert_eq!(truncate_utf8_bytes("aé", 3), "aé");
    }

    #[tokio::test]
    async fn test_send_with_retry_recovers_from_transient_error() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        tokio::spawn(async move {
            for i in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 512];
                    let _ = stream.read(&mut buf).await;
                    let resp = if i == 0 {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nbusy"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let client = reqwest::Client::new();
        let url = format!("http://{}/retry", addr);
        let options = ClientRetryOptions {
            service: "test_send_with_retry",
            operation: "Test op",
            error_prefix: "Test op",
            non_transient_format: NonTransientErrorFormat::FailedWithStatus {
                prefix: "Test op",
                max_bytes: 200,
            },
        };

        let resp = send_with_retry(&options, || client.get(&url).send())
            .await
            .expect("should recover on second attempt");
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn test_send_with_retry_fails_fast_on_non_transient_status() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf).await;
                let body = "x".repeat(250);
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = reqwest::Client::new();
        let url = format!("http://{}/auth", addr);
        let options = ClientRetryOptions {
            service: "test_send_with_retry_fast_fail",
            operation: "Test op",
            error_prefix: "Test op",
            non_transient_format: NonTransientErrorFormat::FailedWithStatus {
                prefix: "Test op",
                max_bytes: 200,
            },
        };

        let err = send_with_retry(&options, || client.get(&url).send())
            .await
            .expect_err("401 should fail fast");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(err.starts_with("Test op failed (401 Unauthorized): "));
        assert_eq!(err.len(), "Test op failed (401 Unauthorized): ".len() + 200);
    }
}
