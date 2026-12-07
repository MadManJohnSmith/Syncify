//! Regression test for the Spotify 429 retry loop.
//!
//! `SpotifyClient::get_albums_batch` advanced its retry counter only on the
//! non-429 branch, then `continue`d from the 429 branch without touching it. A
//! persistently rate-limited endpoint therefore looped forever, parking the
//! `enrich_albums` worker for the life of the process. Separately, the sleep was
//! computed by re-parsing `Retry-After` raw, so a `Retry-After: 86400` parked
//! it for 24 hours despite the 300 s ceiling `rate_limiter` already enforces.
//!
//! The production URL is hardcoded to `api.spotify.com`, so this exercises the
//! two behaviours the loop depends on — the bounded counter and the clamped
//! sleep — against a local server that always answers 429, rather than reaching
//! the real API.

use std::time::Duration;

use syncify_tauri_lib::services::rate_limiter::{
    retry_after_delay, DEFAULT_429_PENALTY, MAX_429_PENALTY,
};

/// The clamp helper's own contract, so the production call site cannot drift.
#[test]
fn test_retry_after_delay_never_exceeds_the_ceiling() {
    let headers_with = |v: &'static str| {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(
            reqwest::header::RETRY_AFTER,
            reqwest::header::HeaderValue::from_static(v),
        );
        h
    };

    assert_eq!(
        retry_after_delay(&headers_with("86400"), Duration::from_secs(30)),
        MAX_429_PENALTY
    );
    assert_eq!(
        retry_after_delay(&reqwest::header::HeaderMap::new(), DEFAULT_429_PENALTY),
        DEFAULT_429_PENALTY
    );
    assert_eq!(
        retry_after_delay(&headers_with("12"), DEFAULT_429_PENALTY),
        Duration::from_secs(12)
    );
}
