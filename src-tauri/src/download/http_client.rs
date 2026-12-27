// Shared HTTP client with centralized connection pooling, exponential backoff with jitter,
// strict Retry-After / 429 detection, and cooperative cancellation.

use anyhow::{anyhow, Result};
use rand::Rng;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{header, Client, ClientBuilder, Response, StatusCode};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};
use syncify_core_domain::url_guard::{
    check_ip_allowed, redact_url_queries, validate_resolved_ips, validate_url_syntax,
    OutboundUrlPolicy, UrlValidationError, ValidatedUrl, MAX_REDIRECT_HOPS,
};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use crate::download::progress::{ByteStreamTracker, DownloadProgress, PROGRESS_TRACKER};
use crate::services::rate_limiter::GLOBAL_RATE_LIMITER;

/// Default timeout for HTTP requests (60 seconds)
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Default connect timeout (15 seconds)
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum retry attempts for transient HTTP / network errors
// Presupuesto de reintentos de `execute_with_retry`/`download_stream_to_file`, ambas
// cubiertas por `tests/network_resilience_test.rs`; el binario no las invoca.
#[allow(dead_code)]
pub const MAX_RETRIES: u32 = 3;

/// User agents to rotate through
static USER_AGENTS: &[&str] = &[
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.2 Safari/605.1.15",
];

static UA_INDEX: AtomicUsize = AtomicUsize::new(0);

/// Get a rotating User-Agent string
pub fn get_user_agent() -> &'static str {
    let index = UA_INDEX.fetch_add(1, Ordering::Relaxed) % USER_AGENTS.len();
    USER_AGENTS[index]
}

// Centralized Global HTTP Client Singleton
pub static SHARED_HTTP_CLIENT: LazyLock<Client> =
    LazyLock::new(|| build_central_http_client(DEFAULT_TIMEOUT));

/// DNS resolver that rejects any host resolving to loopback, link-local,
/// RFC 1918 private, CGNAT, IPv6 ULA, or other non-global addresses at connect
/// time, mitigating DNS rebinding between URL validation and TCP connect.
struct SsrfSafeDnsResolver {
    policy: OutboundUrlPolicy,
}

impl SsrfSafeDnsResolver {
    fn strict() -> Self {
        Self {
            policy: OutboundUrlPolicy::strict(),
        }
    }
}

impl Resolve for SsrfSafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let policy = self.policy;
        Box::pin(async move {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
                .collect();
            let ips: Vec<IpAddr> = resolved.iter().map(SocketAddr::ip).collect();
            validate_resolved_ips(&host, &ips, policy)
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?;
            let addrs: Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

/// Attach the shared strict SSRF redirect policy and DNS rebinding resolver.
pub(crate) fn apply_ssrf_guards(builder: ClientBuilder) -> ClientBuilder {
    builder
        .redirect(ssrf_safe_redirect_policy(OutboundUrlPolicy::strict()))
        .dns_resolver(Arc::new(SsrfSafeDnsResolver::strict()))
}

/// Custom redirect policy that validates every redirect target against the
/// shared SSRF URL guard and caps total redirect hops.
fn ssrf_safe_redirect_policy(policy: OutboundUrlPolicy) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECT_HOPS {
            return attempt.error(format!("too many redirects (max {})", MAX_REDIRECT_HOPS));
        }
        let target = attempt.url().as_str();
        if let Err(err) = validate_url_syntax(target, policy) {
            tracing::warn!(
                redirect_target = %redact_url_queries(target),
                error = %err,
                "[HTTP SSRF] Blocked redirect to disallowed target"
            );
            return attempt.error(err);
        }
        attempt.follow()
    })
}

/// Validate an outbound URL (syntax, scheme, credentials, IP literal, and DNS
/// resolution) against the shared SSRF guard before issuing a request.
pub async fn validate_outbound_url(
    raw_url: &str,
    policy: OutboundUrlPolicy,
) -> std::result::Result<ValidatedUrl, UrlValidationError> {
    let validated = validate_url_syntax(raw_url, policy)?;
    if validated.is_ip_literal() {
        return Ok(validated);
    }

    let addrs = tokio::net::lookup_host((validated.host(), validated.port()))
        .await
        .map_err(|e| UrlValidationError::DnsResolutionFailed {
            host: validated.host().to_string(),
            reason: e.to_string(),
        })?;
    let ips: Vec<IpAddr> = addrs.map(|addr| addr.ip()).collect();
    for &ip in &ips {
        check_ip_allowed(ip, policy)?;
    }
    validate_resolved_ips(validated.host(), &ips, policy)?;
    Ok(validated)
}

/// Helper to build a centralized `reqwest::Client` with HTTP/2 keep-alive, TCP keepalive (30s),
/// SSRF-safe redirect and DNS policies, and optimized per-host connection pooling.
pub fn build_central_http_client(timeout: Duration) -> Client {
    let mut headers = header::HeaderMap::new();
    headers.insert(
        header::USER_AGENT,
        header::HeaderValue::from_static(USER_AGENTS[0]),
    );

    let primary_builder = ClientBuilder::new()
        .timeout(timeout)
        .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
        .tcp_nodelay(true)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_adaptive_window(true)
        .pool_max_idle_per_host(25)
        .pool_idle_timeout(Some(Duration::from_secs(90)))
        .redirect(ssrf_safe_redirect_policy(OutboundUrlPolicy::strict()))
        .dns_resolver(Arc::new(SsrfSafeDnsResolver::strict()))
        .default_headers(headers);

    match primary_builder.build() {
        Ok(client) => client,
        Err(err) => {
            tracing::warn!(
                "Failed to initialize optimized central HTTP client: {}. Attempting fallback builder without advanced connection pooling.",
                err
            );
            Client::builder()
                .timeout(timeout)
                .redirect(ssrf_safe_redirect_policy(OutboundUrlPolicy::strict()))
                .dns_resolver(Arc::new(SsrfSafeDnsResolver::strict()))
                .build()
                .expect("failed to initialize fallback SSRF-safe HTTP client")
        }
    }
}

/// Obtain a reference to the global shared HTTP client
pub fn shared_http_client() -> &'static Client {
    &SHARED_HTTP_CLIENT
}

/// Create or clone an HTTP client sharing the centralized connection pool
pub fn create_http_client() -> Client {
    SHARED_HTTP_CLIENT.clone()
}

/// Create a new HTTP client with custom timeout (retaining pooled transport settings)
// Cubierta por `tests/http_client_resilience_test.rs`.
#[allow(dead_code)]
pub fn create_http_client_with_timeout(timeout: Duration) -> Client {
    if timeout == DEFAULT_TIMEOUT {
        SHARED_HTTP_CLIENT.clone()
    } else {
        build_central_http_client(timeout)
    }
}

/// Helper to parse HTTP-date (IMF-fixdate / RFC 2822 / RFC 1123)
fn parse_http_date_to_secs(date_str: &str) -> Option<i64> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(date_str) {
        return Some(dt.timestamp());
    }

    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(date_str, "%a, %d %b %Y %H:%M:%S GMT")
    {
        return Some(naive.and_utc().timestamp());
    }

    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(date_str, "%d %b %Y %H:%M:%S GMT") {
        return Some(naive.and_utc().timestamp());
    }

    None
}

/// Parses a `Retry-After` header value into a `Duration`.
/// Supports integer seconds ("120") and HTTP-date ("Sun, 06 Nov 1994 08:49:37 GMT").
pub fn parse_retry_after(headers: &header::HeaderMap, now: SystemTime) -> Option<Duration> {
    let val_str = headers.get(header::RETRY_AFTER)?.to_str().ok()?;
    let trimmed = val_str.trim();

    // 1. Try parsing integer seconds
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }

    // 2. Try parsing HTTP-date
    if let Some(target_secs) = parse_http_date_to_secs(trimmed) {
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

/// Calculate exponential backoff with full jitter
pub fn calculate_backoff_with_jitter(
    attempt: u32,
    initial_backoff: Duration,
    max_backoff: Duration,
) -> Duration {
    let factor = 2.0_f64.powi(attempt as i32);
    let base_secs = initial_backoff.as_secs_f64() * factor;
    let clamped = base_secs.min(max_backoff.as_secs_f64());

    // Full Jitter: randomize between [0.5 * clamped, 1.5 * clamped]
    let mut rng = rand::thread_rng();
    let jitter_multiplier: f64 = rng.gen_range(0.5..=1.5);
    let jittered = (clamped * jitter_multiplier).min(max_backoff.as_secs_f64());
    Duration::from_secs_f64(jittered.max(0.05))
}

/// Determines if an HTTP status code is considered transient and retriable.
///
/// One criterion, shared with the six service clients: see
/// [`crate::services::http_retry::is_transient_status`].
// Cubierta por `tests/network_resilience_test.rs`.
#[allow(dead_code)]
pub fn is_transient_status(status: StatusCode) -> bool {
    crate::services::http_retry::is_transient_status(status)
}

/// Execute an HTTP request with intelligent retry, exponential backoff with jitter,
/// 429 rate limit penalty feedback, and cooperative cancellation.
// Cubierta por `tests/network_resilience_test.rs`.
#[allow(dead_code)]
pub async fn execute_with_retry<F, Fut>(
    service: &str,
    cancel_token: Option<&CancellationToken>,
    mut make_request: F,
) -> Result<Response>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Response, reqwest::Error>>,
{
    let mut attempt = 0;
    let initial_backoff = Duration::from_millis(500);
    let max_backoff = Duration::from_secs(30);

    loop {
        if let Some(token) = cancel_token {
            if token.is_cancelled() {
                return Err(anyhow!("Request cancelled for service {}", service));
            }
        }

        // Acquire rate limiter permission before dispatching
        GLOBAL_RATE_LIMITER
            .acquire_cancellable(service, cancel_token)
            .await?;

        let result = make_request().await;

        match result {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp);
                }

                // If non-transient error (e.g. 401, 403, 404), fail fast
                if !is_transient_status(status) {
                    return Ok(resp);
                }

                if attempt >= MAX_RETRIES {
                    tracing::warn!(
                        "[HTTP Retry] Service '{}' max retries ({}) exceeded with status {}",
                        service,
                        MAX_RETRIES,
                        status
                    );
                    return Ok(resp);
                }

                // Handle 429 Too Many Requests specifically
                let server_retry_after = if status == StatusCode::TOO_MANY_REQUESTS {
                    let delay_opt = parse_retry_after(resp.headers(), SystemTime::now());
                    if let Some(delay) = delay_opt {
                        GLOBAL_RATE_LIMITER.penalize_service(service, delay).await;
                        Some(delay)
                    } else {
                        let fallback_penalty = Duration::from_secs(5);
                        GLOBAL_RATE_LIMITER
                            .penalize_service(service, fallback_penalty)
                            .await;
                        Some(fallback_penalty)
                    }
                } else {
                    parse_retry_after(resp.headers(), SystemTime::now())
                };

                let calculated_backoff =
                    calculate_backoff_with_jitter(attempt, initial_backoff, max_backoff);
                let final_wait = match server_retry_after {
                    Some(server_delay) => server_delay.max(calculated_backoff),
                    None => calculated_backoff,
                };

                tracing::warn!(
                    "[HTTP Retry] Transient status {} from '{}'. Retrying in {:?} (attempt {}/{})",
                    status,
                    service,
                    final_wait,
                    attempt + 1,
                    MAX_RETRIES
                );

                attempt += 1;
                if let Some(token) = cancel_token {
                    tokio::select! {
                        _ = token.cancelled() => {
                            return Err(anyhow!("Request cancelled for service {}", service));
                        }
                        _ = sleep(final_wait) => {}
                    }
                } else {
                    sleep(final_wait).await;
                }
            }
            Err(err) => {
                if let Some(token) = cancel_token {
                    if token.is_cancelled() {
                        return Err(anyhow!("Request cancelled for service {}", service));
                    }
                }

                if attempt >= MAX_RETRIES {
                    return Err(anyhow!(
                        "Network request failed for '{}' after {} retries: {}",
                        service,
                        MAX_RETRIES,
                        err
                    ));
                }

                let final_wait =
                    calculate_backoff_with_jitter(attempt, initial_backoff, max_backoff);
                tracing::warn!(
                    "[HTTP Retry] Network error from '{}': {}. Retrying in {:?} (attempt {}/{})",
                    service,
                    err,
                    final_wait,
                    attempt + 1,
                    MAX_RETRIES
                );

                attempt += 1;
                if let Some(token) = cancel_token {
                    tokio::select! {
                        _ = token.cancelled() => {
                            return Err(anyhow!("Request cancelled for service {}", service));
                        }
                        _ = sleep(final_wait) => {}
                    }
                } else {
                    sleep(final_wait).await;
                }
            }
        }
    }
}

/// Download a streaming HTTP payload to a file on disk with cooperative cancellation,
/// real-time byte telemetry with max 4 updates/sec (250ms) throttling, and atomic cleanup.
// Cubierta por `tests/network_resilience_test.rs` y `tests/download_progress_stream_test.rs`.
#[allow(dead_code)]
pub async fn download_stream_to_file<F>(
    response: Response,
    target_path: &Path,
    item_id: &str,
    service: &str,
    cancel_token: Option<&CancellationToken>,
    mut progress_cb: F,
) -> Result<u64>
where
    F: FnMut(u64, u64) + Send,
{
    if let Some(parent) = target_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let total_size_opt = response.content_length();
    let total_size_for_cb = total_size_opt.unwrap_or(0);
    progress_cb(0, total_size_for_cb);

    let mut tracker = ByteStreamTracker::new(item_id, service, total_size_opt);
    PROGRESS_TRACKER.update(DownloadProgress::downloading_bytes(
        item_id,
        service,
        0,
        total_size_opt,
        0.0,
        0.0,
    ));

    let raw_file = File::create(target_path).await?;
    let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, raw_file);
    let mut downloaded: u64 = 0;
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;

    loop {
        if let Some(token) = cancel_token {
            if token.is_cancelled() {
                let _ = tokio::fs::remove_file(target_path).await;
                PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                return Err(anyhow!("Download cancelled by user"));
            }
        }

        let next_chunk = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    let _ = tokio::fs::remove_file(target_path).await;
                    PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                    return Err(anyhow!("Download cancelled by user"));
                }
                chunk_opt = stream.next() => chunk_opt
            }
        } else {
            stream.next().await
        };

        match next_chunk {
            Some(Ok(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    let _ = tokio::fs::remove_file(target_path).await;
                    PROGRESS_TRACKER.update(DownloadProgress::failed(item_id, &e.to_string()));
                    return Err(e.into());
                }
                downloaded += chunk.len() as u64;

                if let Some(progress) = tracker.on_bytes(downloaded, false) {
                    progress_cb(downloaded, total_size_for_cb);
                    PROGRESS_TRACKER.update(progress);
                }
            }
            Some(Err(err)) => {
                let _ = tokio::fs::remove_file(target_path).await;
                let err_msg = format!("Stream read error from '{}': {}", service, err);
                PROGRESS_TRACKER.update(DownloadProgress::failed(item_id, &err_msg));
                return Err(anyhow!(err_msg));
            }
            None => break,
        }
    }

    file.flush().await?;
    if let Some(progress) = tracker.on_bytes(downloaded, true) {
        PROGRESS_TRACKER.update(progress);
    }
    progress_cb(downloaded, total_size_for_cb);
    Ok(downloaded)
}

/// Rate limiter for API calls (Backward compatible wrapper delegating to GLOBAL_RATE_LIMITER)
pub struct RateLimiter;

impl RateLimiter {
    /// El nombre decoraba un campo que nunca se leía: el limitador efectivo es
    /// `GLOBAL_RATE_LIMITER`, que se consulta por servicio en `wait`.
    pub fn with_service_name(_name: &str) -> Self {
        RateLimiter
    }

    /// Wait if needed to respect rate limits
    pub async fn wait(&self, service: &str) {
        GLOBAL_RATE_LIMITER.acquire(service).await;
    }
}

// Default rate limiters for each service
pub static QOBUZ_LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::with_service_name("qobuz"));
pub static TIDAL_LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::with_service_name("tidal"));
pub static AMAZON_LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::with_service_name("amazon"));
pub static SONGLINK_LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::with_service_name("songlink"));
pub static LRCLIB_LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::with_service_name("lrclib"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_retry_after_http_date() {
        // (valor de Retry-After, segundos respecto a la fecha, retardo esperado)
        let cases = [
            ("Sun, 06 Nov 1994 08:49:37 GMT", -30i64, 30u64),
            // Formato sin día de la semana: rama distinta del parser.
            ("06 Nov 1994 08:49:37 GMT", -30, 30),
            // Fecha ya pasada: no se espera nada.
            ("Sun, 06 Nov 1994 08:49:37 GMT", 3, 0),
        ];

        for (value, now_offset, expected) in cases {
            let mut headers = header::HeaderMap::new();
            headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static(value));

            let date_secs = parse_http_date_to_secs(value).unwrap();
            let now = SystemTime::UNIX_EPOCH + Duration::from_secs((date_secs + now_offset) as u64);

            assert_eq!(
                parse_retry_after(&headers, now),
                Some(Duration::from_secs(expected)),
                "{value}"
            );
        }
    }
}
