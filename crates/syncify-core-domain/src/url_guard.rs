//! Shared SSRF-safe outbound URL and IP validation guard.
//!
//! Enforces strict HTTPS-only, credential-free, public-network-only outbound
//! URL validation across Syncify crates (`syncify-tidal-downloader` and
//! `src-tauri`). Localhost/loopback access is rejected by default and can
//! only be enabled via an explicit test-only policy.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use url::{Host, Url};

/// Maximum number of HTTP redirect hops allowed by SSRF-safe HTTP clients.
pub const MAX_REDIRECT_HOPS: usize = 10;

/// Policy controlling whether loopback targets are permitted (for local mock
/// servers in unit/integration tests). Production code must always use
/// [`OutboundUrlPolicy::strict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboundUrlPolicy {
    allow_loopback: bool,
}

impl OutboundUrlPolicy {
    /// Production policy: strictly requires `https://`, rejects userinfo,
    /// rejects loopback, link-local, RFC 1918 private, CGNAT, IPv6 ULA, and
    /// all other non-global IP ranges.
    pub const fn strict() -> Self {
        Self {
            allow_loopback: false,
        }
    }

    /// Explicit test-only policy that permits loopback (`127.0.0.0/8`, `::1`,
    /// `localhost`) over `http://` or `https://` for local mock HTTP servers.
    /// All other private, link-local, CGNAT, ULA, userinfo, and non-loopback
    /// `http://` targets remain rejected.
    pub const fn allow_loopback_for_test() -> Self {
        Self {
            allow_loopback: true,
        }
    }

    /// Returns `true` when loopback targets are explicitly allowed.
    pub const fn allows_loopback(self) -> bool {
        self.allow_loopback
    }
}

/// Validated outbound URL whose scheme, credentials, host, and any IP literal
/// have passed SSRF policy checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedUrl {
    url: Url,
    host: String,
    port: u16,
    is_ip_literal: bool,
}

impl ValidatedUrl {
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn is_ip_literal(&self) -> bool {
        self.is_ip_literal
    }
}

/// Error returned when an outbound URL or resolved IP address violates SSRF
/// guard rules. Formatted error messages never include raw URL query or
/// fragment tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlValidationError {
    Empty,
    InvalidSyntax(String),
    DisallowedScheme { scheme: String },
    UserinfoDisallowed,
    MissingHost,
    DisallowedHost { host: String, reason: &'static str },
    BlockedIp { ip: IpAddr, reason: &'static str },
    DnsResolutionFailed { host: String, reason: String },
    NoResolvedAddresses { host: String },
}

impl std::fmt::Display for UrlValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("outbound URL cannot be empty"),
            Self::InvalidSyntax(err) => {
                write!(
                    f,
                    "invalid outbound URL syntax: {}",
                    redact_url_queries(err)
                )
            }
            Self::DisallowedScheme { scheme } => {
                write!(
                    f,
                    "disallowed URL scheme '{}': only 'https' is permitted",
                    scheme
                )
            }
            Self::UserinfoDisallowed => {
                f.write_str("outbound URL must not contain userinfo credentials")
            }
            Self::MissingHost => f.write_str("outbound URL does not contain a valid host"),
            Self::DisallowedHost { host, reason } => {
                write!(f, "disallowed outbound host '{}': {}", host, reason)
            }
            Self::BlockedIp { ip, reason } => {
                write!(f, "blocked outbound IP address '{}': {}", ip, reason)
            }
            Self::DnsResolutionFailed { host, reason } => {
                write!(
                    f,
                    "failed to resolve outbound host '{}': {}",
                    host,
                    redact_url_queries(reason)
                )
            }
            Self::NoResolvedAddresses { host } => {
                write!(f, "outbound host '{}' resolved to no IP addresses", host)
            }
        }
    }
}

impl std::error::Error for UrlValidationError {}

/// Strips query strings and fragments from any embedded `http(s)://` URL in
/// `text` so signed CDN tokens and secrets never leak into logs or errors.
pub fn redact_url_queries(text: &str) -> String {
    static URL_WITH_QUERY: OnceLock<regex::Regex> = OnceLock::new();
    let re = URL_WITH_QUERY.get_or_init(|| {
        regex::Regex::new(r#"(https?://[^\s?#)"'>]+)[?#][^\s)"'>]*"#)
            .expect("static regex is valid")
    });
    re.replace_all(text, "$1").into_owned()
}

/// Checks whether an IPv4 address is disallowed under `policy`.
fn check_ipv4_allowed(ip: Ipv4Addr, policy: OutboundUrlPolicy) -> Result<(), UrlValidationError> {
    let octets = ip.octets();
    let addr = IpAddr::V4(ip);

    if ip.is_loopback() {
        if policy.allow_loopback {
            return Ok(());
        }
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "loopback address is disallowed",
        });
    }

    if octets[0] == 0 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "unspecified/this-network address (0.0.0.0/8) is disallowed",
        });
    }

    if ip.is_private() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "RFC 1918 private network address is disallowed",
        });
    }

    if ip.is_link_local() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "link-local address (169.254.0.0/16) is disallowed",
        });
    }

    // CGNAT / Shared Address Space (RFC 6598): 100.64.0.0/10
    if octets[0] == 100 && (octets[1] & 0b1100_0000) == 64 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "CGNAT shared address space (100.64.0.0/10) is disallowed",
        });
    }

    if ip.is_broadcast() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "broadcast address is disallowed",
        });
    }

    if ip.is_multicast() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "multicast address is disallowed",
        });
    }

    if ip.is_documentation() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "documentation address is disallowed",
        });
    }

    // IETF protocol assignments (192.0.0.0/24)
    if octets[0] == 192 && octets[1] == 0 && octets[2] == 0 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IETF protocol assignment address is disallowed",
        });
    }

    // Benchmarking (198.18.0.0/15)
    if octets[0] == 198 && (octets[1] & 0xfe) == 18 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "benchmarking address (198.18.0.0/15) is disallowed",
        });
    }

    // Reserved for future use (240.0.0.0/4)
    if octets[0] >= 240 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "reserved address (240.0.0.0/4) is disallowed",
        });
    }

    Ok(())
}

/// Checks whether an IPv6 address is disallowed under `policy`.
fn check_ipv6_allowed(ip: Ipv6Addr, policy: OutboundUrlPolicy) -> Result<(), UrlValidationError> {
    let addr = IpAddr::V6(ip);
    let segments = ip.segments();

    if ip.is_loopback() {
        if policy.allow_loopback {
            return Ok(());
        }
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 loopback address is disallowed",
        });
    }

    if ip.is_unspecified() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 unspecified address is disallowed",
        });
    }

    // IPv4-mapped IPv6 (::ffff:a.b.c.d)
    if let Some(v4) = ip.to_ipv4_mapped() {
        return check_ipv4_allowed(v4, policy).map_err(|_| UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv4-mapped IPv6 address targets a disallowed IPv4 range",
        });
    }

    // Deprecated IPv4-compatible IPv6 (::a.b.c.d, excluding :: and ::1 handled above)
    if segments[0..6] == [0, 0, 0, 0, 0, 0] {
        let v4 = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0xff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0xff) as u8,
        );
        return check_ipv4_allowed(v4, policy).map_err(|_| UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv4-compatible IPv6 address targets a disallowed IPv4 range",
        });
    }

    // NAT64 well-known prefix (64:ff9b::/96)
    if segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2..6] == [0, 0, 0, 0] {
        let v4 = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0xff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0xff) as u8,
        );
        return check_ipv4_allowed(v4, policy).map_err(|_| UrlValidationError::BlockedIp {
            ip: addr,
            reason: "NAT64 IPv6 address targets a disallowed IPv4 range",
        });
    }

    // Unique Local Address (ULA, fc00::/7)
    if (segments[0] & 0xfe00) == 0xfc00 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 unique local address (fc00::/7) is disallowed",
        });
    }

    // Link-local unicast (fe80::/10)
    if (segments[0] & 0xffc0) == 0xfe80 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 link-local address (fe80::/10) is disallowed",
        });
    }

    // Deprecated site-local (fec0::/10)
    if (segments[0] & 0xffc0) == 0xfec0 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 site-local address (fec0::/10) is disallowed",
        });
    }

    if ip.is_multicast() {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 multicast address is disallowed",
        });
    }

    // Documentation (2001:db8::/32)
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return Err(UrlValidationError::BlockedIp {
            ip: addr,
            reason: "IPv6 documentation address is disallowed",
        });
    }

    Ok(())
}

/// Validates that an IP address is permitted under `policy`.
pub fn check_ip_allowed(ip: IpAddr, policy: OutboundUrlPolicy) -> Result<(), UrlValidationError> {
    match ip {
        IpAddr::V4(v4) => check_ipv4_allowed(v4, policy),
        IpAddr::V6(v6) => check_ipv6_allowed(v6, policy),
    }
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => v6.is_loopback(),
        Host::Domain(domain) => {
            let clean = domain.to_ascii_lowercase();
            let clean = clean.trim_end_matches('.');
            clean == "localhost"
        }
    }
}

/// Validates outbound URL syntax, scheme, userinfo, host, and IP literal rules
/// without performing network DNS resolution.
///
/// Use this directly inside synchronous hooks (such as
/// `reqwest::redirect::Policy::custom`) and as the first stage before async
/// DNS resolution (`tokio::net::lookup_host`).
pub fn validate_url_syntax(
    raw_url: &str,
    policy: OutboundUrlPolicy,
) -> Result<ValidatedUrl, UrlValidationError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(UrlValidationError::Empty);
    }

    let parsed =
        Url::parse(trimmed).map_err(|e| UrlValidationError::InvalidSyntax(e.to_string()))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(UrlValidationError::UserinfoDisallowed);
    }

    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(UrlValidationError::DisallowedScheme {
            scheme: scheme.to_string(),
        });
    }

    let host = parsed.host().ok_or(UrlValidationError::MissingHost)?;
    if scheme == "http" && !(policy.allow_loopback && is_loopback_host(&host)) {
        return Err(UrlValidationError::DisallowedScheme {
            scheme: scheme.to_string(),
        });
    }

    let (host_str, is_ip_literal) = match host {
        Host::Ipv4(v4) => {
            check_ipv4_allowed(v4, policy)?;
            (v4.to_string(), true)
        }
        Host::Ipv6(v6) => {
            check_ipv6_allowed(v6, policy)?;
            (v6.to_string(), true)
        }
        Host::Domain(domain) => {
            let lower = domain.to_ascii_lowercase();
            let clean = lower.trim_end_matches('.');
            if clean.is_empty() {
                return Err(UrlValidationError::MissingHost);
            }

            if let Ok(ip) = clean.parse::<IpAddr>() {
                check_ip_allowed(ip, policy)?;
                (clean.to_string(), true)
            } else {
                if clean == "localhost" || clean.ends_with(".localhost") {
                    if !(policy.allow_loopback && clean == "localhost") {
                        return Err(UrlValidationError::DisallowedHost {
                            host: clean.to_string(),
                            reason: "localhost host is disallowed",
                        });
                    }
                } else if clean == "localhost.localdomain"
                    || clean.ends_with(".local")
                    || clean.ends_with(".internal")
                {
                    return Err(UrlValidationError::DisallowedHost {
                        host: clean.to_string(),
                        reason: "local/internal hostname is disallowed",
                    });
                }
                (clean.to_string(), false)
            }
        }
    };

    let port = parsed
        .port_or_known_default()
        .ok_or(UrlValidationError::MissingHost)?;

    Ok(ValidatedUrl {
        url: parsed,
        host: host_str,
        port,
        is_ip_literal,
    })
}

/// Validates a non-empty list of resolved IP addresses for `host` against `policy`.
pub fn validate_resolved_ips(
    host: &str,
    ips: &[IpAddr],
    policy: OutboundUrlPolicy,
) -> Result<(), UrlValidationError> {
    if ips.is_empty() {
        return Err(UrlValidationError::NoResolvedAddresses {
            host: host.to_string(),
        });
    }
    for &ip in ips {
        check_ip_allowed(ip, policy)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_policy_rejects_non_https_and_userinfo() {
        let strict = OutboundUrlPolicy::strict();
        assert!(matches!(
            validate_url_syntax("http://cdn.example.com/track.flac", strict),
            Err(UrlValidationError::DisallowedScheme { .. })
        ));
        assert!(matches!(
            validate_url_syntax("file:///etc/passwd", strict),
            Err(UrlValidationError::DisallowedScheme { .. })
        ));
        assert!(matches!(
            validate_url_syntax("gopher://127.0.0.1:70/", strict),
            Err(UrlValidationError::DisallowedScheme { .. })
        ));
        assert!(matches!(
            validate_url_syntax("https://user:pass@cdn.example.com/track.flac", strict),
            Err(UrlValidationError::UserinfoDisallowed)
        ));
        assert!(matches!(
            validate_url_syntax("https://user@cdn.example.com/track.flac", strict),
            Err(UrlValidationError::UserinfoDisallowed)
        ));
    }

    #[test]
    fn strict_policy_rejects_all_non_global_ipv4_and_ipv6_ranges() {
        let strict = OutboundUrlPolicy::strict();
        let blocked_urls = [
            "https://127.0.0.1/a",
            "https://127.0.1.1/a",
            "https://0.0.0.0/a",
            "https://10.0.0.1/a",
            "https://172.16.0.1/a",
            "https://172.31.255.254/a",
            "https://192.168.1.1/a",
            "https://169.254.169.254/latest/meta-data/",
            "https://100.64.0.1/a",
            "https://100.127.255.254/a",
            "https://224.0.0.1/a",
            "https://240.0.0.1/a",
            "https://255.255.255.255/a",
            "https://[::1]/a",
            "https://[::]/a",
            "https://[fc00::1]/a",
            "https://[fd12:3456::1]/a",
            "https://[fe80::1]/a",
            "https://[ff02::1]/a",
            "https://[::ffff:127.0.0.1]/a",
            "https://[::ffff:169.254.169.254]/a",
            "https://[::ffff:10.0.0.1]/a",
            "https://[64:ff9b::169.254.169.254]/a",
            "https://localhost/a",
            "https://sub.localhost/a",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://printer.local/a",
        ];

        for raw in blocked_urls {
            assert!(
                validate_url_syntax(raw, strict).is_err(),
                "expected strict policy to reject {raw}"
            );
        }
    }

    #[test]
    fn strict_policy_accepts_public_https_urls_and_public_ips() {
        let strict = OutboundUrlPolicy::strict();
        let valid_urls = [
            "https://resources.tidal.com/images/abc/1280x1280.jpg",
            "https://static.qobuz.com/images/covers/ab/cd/123_max.jpg?token=abc",
            "https://1.1.1.1/cover.jpg",
            "https://8.8.8.8/cover.jpg",
            "https://[2606:4700:4700::1111]/cover.jpg",
        ];
        for raw in valid_urls {
            assert!(
                validate_url_syntax(raw, strict).is_ok(),
                "expected strict policy to accept {raw}"
            );
        }
    }

    #[test]
    fn test_loopback_policy_allows_only_loopback_http_and_still_blocks_private() {
        let loopback = OutboundUrlPolicy::allow_loopback_for_test();
        assert!(validate_url_syntax("http://127.0.0.1:8080/init", loopback).is_ok());
        assert!(validate_url_syntax("http://localhost:8080/init", loopback).is_ok());
        assert!(validate_url_syntax("http://[::1]:8080/init", loopback).is_ok());
        // Still rejects non-loopback http, private IPs, link-local, and userinfo
        assert!(validate_url_syntax("http://example.com/init", loopback).is_err());
        assert!(validate_url_syntax("http://169.254.169.254/latest", loopback).is_err());
        assert!(validate_url_syntax("https://10.0.0.1/init", loopback).is_err());
        assert!(validate_url_syntax("http://user:pass@127.0.0.1:8080/init", loopback).is_err());
    }

    #[test]
    fn validate_resolved_ips_rejects_any_private_ip_in_set() {
        let strict = OutboundUrlPolicy::strict();
        let mixed = [
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
        ];
        assert!(validate_resolved_ips("dual.example.com", &mixed, strict).is_err());
        assert!(validate_resolved_ips("empty.example.com", &[], strict).is_err());

        let public_only = [
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        ];
        assert!(validate_resolved_ips("public.example.com", &public_only, strict).is_ok());
    }

    #[test]
    fn redact_url_queries_strips_tokens() {
        assert_eq!(
            redact_url_queries("https://cdn.example.com/track.flac?token=secret&sig=123#frag"),
            "https://cdn.example.com/track.flac"
        );
    }
}
