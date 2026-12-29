//! Shared async `reqwest` SSRF protection wrappers.
//!
//! Feature-gated behind `reqwest-guard` so non-HTTP consumers of
//! `syncify-core-domain` (such as `syncify-flac-writer`) do not pull in
//! `reqwest`, `tokio`, or `tracing`.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::ClientBuilder;

use crate::url_guard::{
    check_ip_allowed, redact_url_queries, validate_resolved_ips, validate_url_syntax,
    OutboundUrlPolicy, UrlValidationError, ValidatedUrl, MAX_REDIRECT_HOPS,
};

/// DNS resolver that rejects any host resolving to loopback, link-local,
/// RFC 1918 private, CGNAT, IPv6 ULA, or other non-global addresses at connect
/// time, mitigating DNS rebinding between URL validation and TCP connect.
#[derive(Debug, Clone, Copy)]
pub struct SsrfSafeDnsResolver {
    policy: OutboundUrlPolicy,
}

impl SsrfSafeDnsResolver {
    /// Creates a resolver enforcing `policy`.
    pub const fn new(policy: OutboundUrlPolicy) -> Self {
        Self { policy }
    }

    /// Creates a resolver enforcing [`OutboundUrlPolicy::strict`].
    pub const fn strict() -> Self {
        Self::new(OutboundUrlPolicy::strict())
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

/// Custom redirect policy that validates every redirect target against the
/// shared SSRF URL guard and caps total redirect hops.
///
/// `log_prefix` is prepended to warning logs (for example `"[HTTP SSRF]"` or
/// `"[Tidal SSRF]"`) with query strings redacted.
pub fn ssrf_safe_redirect_policy(
    policy: OutboundUrlPolicy,
    log_prefix: &'static str,
) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECT_HOPS {
            return attempt.error(format!("too many redirects (max {})", MAX_REDIRECT_HOPS));
        }
        let target = attempt.url().as_str();
        if let Err(err) = validate_url_syntax(target, policy) {
            tracing::warn!(
                redirect_target = %redact_url_queries(target),
                error = %err,
                "{log_prefix} Blocked redirect to disallowed target"
            );
            return attempt.error(err);
        }
        attempt.follow()
    })
}

/// Attaches the shared SSRF redirect policy and DNS rebinding resolver to a
/// `reqwest::ClientBuilder`.
pub fn apply_ssrf_guards(
    builder: ClientBuilder,
    policy: OutboundUrlPolicy,
    log_prefix: &'static str,
) -> ClientBuilder {
    builder
        .redirect(ssrf_safe_redirect_policy(policy, log_prefix))
        .dns_resolver(Arc::new(SsrfSafeDnsResolver::new(policy)))
}

/// Validates an outbound URL (syntax, scheme, credentials, IP literal, and DNS
/// resolution) against the shared SSRF guard before issuing a request.
pub async fn validate_outbound_url(
    raw_url: &str,
    policy: OutboundUrlPolicy,
) -> Result<ValidatedUrl, UrlValidationError> {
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

#[cfg(test)]
mod tests {
    use std::str::FromStr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn_counting_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local_addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = hits.clone();
        let handle = tokio::spawn(async move {
            loop {
                let Ok(Ok((mut socket, _))) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
                else {
                    break;
                };
                hits_task.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            }
        });
        (format!("http://{addr}"), hits, handle)
    }

    #[tokio::test]
    async fn dns_resolver_strict_rejects_localhost_and_loopback_policy_allows_it() {
        let name = Name::from_str("localhost").expect("valid DNS name");
        let strict_resolver = SsrfSafeDnsResolver::strict();
        assert!(
            strict_resolver.resolve(name).await.is_err(),
            "strict DNS resolver must reject localhost"
        );

        let name = Name::from_str("localhost").expect("valid DNS name");
        let loopback_resolver =
            SsrfSafeDnsResolver::new(OutboundUrlPolicy::allow_loopback_for_test());
        let resolved: Vec<SocketAddr> = loopback_resolver
            .resolve(name)
            .await
            .expect("loopback DNS resolver should allow localhost")
            .collect();
        assert!(!resolved.is_empty());
        assert!(resolved.iter().all(|addr| addr.ip().is_loopback()));
    }

    #[tokio::test]
    async fn validate_outbound_url_enforces_strict_and_loopback_policies() {
        let strict = OutboundUrlPolicy::strict();
        for bad in [
            "http://127.0.0.1:8080/track.flac",
            "https://127.0.0.1/track.flac",
            "https://localhost/track.flac",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/track.flac",
            "https://user:pass@cdn.example.com/track.flac",
            "http://cdn.example.com/track.flac",
        ] {
            assert!(
                validate_outbound_url(bad, strict).await.is_err(),
                "strict policy must reject {bad}"
            );
        }

        let loopback = OutboundUrlPolicy::allow_loopback_for_test();
        let validated_ip = validate_outbound_url("http://127.0.0.1:8080/track.flac", loopback)
            .await
            .expect("loopback IP must be allowed under loopback policy");
        assert!(validated_ip.is_ip_literal());

        let validated_host = validate_outbound_url("http://localhost:8080/track.flac", loopback)
            .await
            .expect("localhost must resolve and be allowed under loopback policy");
        assert!(!validated_host.is_ip_literal());
        assert_eq!(validated_host.host(), "localhost");
    }

    #[tokio::test]
    async fn apply_ssrf_guards_blocks_disallowed_redirect_targets_with_zero_hits() {
        let (target_base, target_hits, target_server) = spawn_counting_server().await;
        let client = apply_ssrf_guards(
            reqwest::Client::builder().timeout(Duration::from_secs(5)),
            OutboundUrlPolicy::strict(),
            "[Test SSRF]",
        )
        .build()
        .expect("build guarded client");

        for redirect_target in [
            format!("{target_base}/secret?token=abc"),
            "http://169.254.169.254/latest/meta-data/".to_string(),
            "https://192.168.1.10/secret".to_string(),
            "https://user:pass@cdn.example.com/file".to_string(),
        ] {
            let hop_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind hop");
            let hop_addr = hop_listener.local_addr().expect("hop addr");
            let loc = redirect_target.clone();
            let hop_server = tokio::spawn(async move {
                if let Ok(Ok((mut socket, _))) =
                    tokio::time::timeout(Duration::from_secs(2), hop_listener.accept()).await
                {
                    let mut buf = [0u8; 1024];
                    let _ = socket.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                }
            });

            let res = client.get(format!("http://{hop_addr}/start")).send().await;
            assert!(
                res.is_err(),
                "guarded client must block redirect to {redirect_target}"
            );
            hop_server.abort();
        }

        assert_eq!(
            target_hits.load(Ordering::SeqCst),
            0,
            "disallowed redirect target must receive zero requests"
        );
        target_server.abort();
    }

    #[tokio::test]
    async fn apply_ssrf_guards_allows_loopback_redirect_under_test_policy_and_caps_hops() {
        let (target_base, target_hits, target_server) = spawn_counting_server().await;
        let client = apply_ssrf_guards(
            reqwest::Client::builder().timeout(Duration::from_secs(5)),
            OutboundUrlPolicy::allow_loopback_for_test(),
            "[Test SSRF]",
        )
        .build()
        .expect("build loopback-guarded client");

        let hop_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind hop");
        let hop_addr = hop_listener.local_addr().expect("hop addr");
        let loc = format!("{target_base}/ok");
        let hop_server = tokio::spawn(async move {
            if let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_secs(2), hop_listener.accept()).await
            {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let resp = client
            .get(format!("http://{hop_addr}/start"))
            .send()
            .await
            .expect("loopback redirect should succeed under test policy");
        assert!(resp.status().is_success());
        assert_eq!(target_hits.load(Ordering::SeqCst), 1);
        hop_server.abort();
        target_server.abort();

        // Redirect loop exceeding MAX_REDIRECT_HOPS must fail.
        let loop_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loop");
        let loop_addr = loop_listener.local_addr().expect("loop addr");
        let loop_server = tokio::spawn(async move {
            for _ in 0..=(MAX_REDIRECT_HOPS + 2) {
                let Ok(Ok((mut socket, _))) =
                    tokio::time::timeout(Duration::from_secs(2), loop_listener.accept()).await
                else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{loop_addr}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let err = client
            .get(format!("http://{loop_addr}/start"))
            .send()
            .await
            .expect_err("redirect loop exceeding MAX_REDIRECT_HOPS must fail");
        assert!(err.is_redirect(), "expected redirect error, got {err}");
        loop_server.abort();
    }
}
