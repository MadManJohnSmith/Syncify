use syncify_tauri_lib::services::animated_cover::redact_stream_url;

#[test]
fn test_log_redaction_hls_signed_url() {
    let signed_url = "https://cv-mr-itunes.apple.com/us/r1000/000/Purple116/v4/37/eb/8c/37eb8c6f-6821-3ce1-2d7f-2ec550a2491a/video.m3u8?token=secret_jwt_payload.signature_abc123&Expires=1755500000&Key-Pair-Id=APKAEXAMPLEKEY&Signature=secret_sig_here";

    let redacted = redact_stream_url(signed_url);

    // 1. Assert host and high-level resource type are preserved for diagnostics
    assert!(
        redacted.contains("cv-mr-itunes.apple.com"),
        "Host must be preserved in redacted output"
    );
    assert!(
        redacted.contains("HLS playlist (.m3u8)"),
        "Resource type descriptor must be preserved"
    );
    assert!(
        redacted.contains("[id_hash:"),
        "Truncated hash identifier must be present"
    );

    // 2. Assert sensitive query strings, tokens, signatures, and cookies are NOT present
    assert!(
        !redacted.contains("secret_jwt_payload"),
        "Tokens must be stripped"
    );
    assert!(
        !redacted.contains("signature_abc123"),
        "Signatures must be stripped"
    );
    assert!(
        !redacted.contains("Expires=1755500000"),
        "Expiry query params must be stripped"
    );
    assert!(
        !redacted.contains("Key-Pair-Id"),
        "Key pair credentials must be stripped"
    );
    assert!(
        !redacted.contains("secret_sig_here"),
        "Signature credentials must be stripped"
    );
    assert!(
        !redacted.contains('?'),
        "Query parameter separator '?' must not be present in output"
    );
}
