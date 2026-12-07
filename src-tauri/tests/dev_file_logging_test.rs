//! Integration Tests for S170A: Dev File Logging Sanitization
//!
//! Verifies that the secret sanitizer eliminates Bearer tokens, passwords,
//! Authorization headers, and signed URLs.

use syncify_tauri_lib::services::logging::sanitize_log_message;

#[test]
fn test_secret_and_signed_url_sanitization() {
    // 1. Bearer Token
    let bearer = "Authorization: Bearer BQDxyz1234567890abcdefghijklmnopqrstuvwxyz";
    let sanitized_bearer = sanitize_log_message(bearer);
    assert!(!sanitized_bearer.contains("BQDxyz1234567890abcdefghijklmnopqrstuvwxyz"));
    assert!(sanitized_bearer.contains("[REDACTED]"));

    // 2. Token / Password assignments
    let token_json =
        r#"{"access_token": "secret_access_token_9999", "client_secret": "my_ultra_secret_pass"}"#;
    let sanitized_token = sanitize_log_message(token_json);
    assert!(!sanitized_token.contains("secret_access_token_9999"));
    assert!(!sanitized_token.contains("my_ultra_secret_pass"));
    assert!(sanitized_token.contains("[REDACTED]"));

    // 3. Basic Authorization
    let basic = "Authorization: Basic dXNlcjpwYXNzd29yZDEyMzQ=";
    let sanitized_basic = sanitize_log_message(basic);
    assert!(!sanitized_basic.contains("dXNlcjpwYXNzd29yZDEyMzQ="));
    assert!(sanitized_basic.contains("[REDACTED]"));

    // 4. Signed URLs (CloudFront / Akamai / Tidal / Qobuz signatures)
    let signed_url = "https://sp-audio.tidal.com/track/123.flac?Signature=ABCDEF123456&Expires=1789000000&Key-Pair-Id=K99999&token=tok_live_1234";
    let sanitized_url = sanitize_log_message(signed_url);
    assert!(!sanitized_url.contains("ABCDEF123456"));
    assert!(!sanitized_url.contains("1789000000"));
    assert!(!sanitized_url.contains("K99999"));
    assert!(!sanitized_url.contains("tok_live_1234"));
    assert!(sanitized_url.contains("[REDACTED]"));
}
