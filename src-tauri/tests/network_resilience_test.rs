//! Integration and Unit Tests for S115B & S117B:
//! Network Resilience, Central Connection Pooling, Rate Limiting, Cooperative Cancellation,
//! Worker Concurrency Control, Fast-Fail Non-Retry Policies & Credential Redaction.

use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::StatusCode;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use syncify_core_domain::quality::{QualityClass, QualityPolicy};
use syncify_tauri_lib::download::http_client::{
    create_http_client, execute_with_retry, parse_retry_after,
};
use syncify_tauri_lib::download::qobuz::{build_request_signature, QobuzDownloader};
use syncify_tidal_downloader::anonymize_identifier;

#[test]
fn test_retry_after_header_parsing_seconds_and_date() {
    let mut headers_secs = HeaderMap::new();
    headers_secs.insert(RETRY_AFTER, HeaderValue::from_static("60"));
    let parsed_secs = parse_retry_after(&headers_secs, SystemTime::now());
    assert_eq!(parsed_secs, Some(Duration::from_secs(60)));

    let mut headers_date = HeaderMap::new();
    headers_date.insert(
        RETRY_AFTER,
        HeaderValue::from_static("Sun, 06 Nov 1994 08:49:37 GMT"),
    );
    let target_timestamp = 784111777; // Sun, 06 Nov 1994 08:49:37 GMT
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(target_timestamp - 30); // 30s before target
    let parsed_date = parse_retry_after(&headers_date, now);
    assert_eq!(parsed_date, Some(Duration::from_secs(30)));
}

#[tokio::test]
async fn test_execute_with_retry_recovers_from_transient_server_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let attempt_count = Arc::new(AtomicU32::new(0));
    let srv_attempt = attempt_count.clone();

    // Mock TCP HTTP Server that serves 503, 502, then 200 OK
    tokio::spawn(async move {
        for i in 0..3 {
            if let Ok((mut socket, _)) = listener.accept().await {
                srv_attempt.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;

                let response = match i {
                    0 => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
                    1 => "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n",
                    _ => "HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nSUCCESS",
                };
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.flush().await;
            }
        }
    });

    let url = format!("http://127.0.0.1:{}/test", port);
    let client = create_http_client();

    let result = execute_with_retry("test_transient", None, || {
        let u = url.clone();
        let c = client.clone();
        async move { c.get(&u).send().await }
    })
    .await;

    assert!(
        result.is_ok(),
        "Expected recovery after transient 503 and 502 errors"
    );
    let resp = result.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = resp.text().await.unwrap();
    assert_eq!(text, "SUCCESS");
    assert_eq!(attempt_count.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn test_fast_fail_on_401_403_404_without_retries() {
    for error_code in [
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let attempt_count = Arc::new(AtomicU32::new(0));
        let srv_attempt = attempt_count.clone();

        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                srv_attempt.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;

                let status_line = match error_code {
                    StatusCode::UNAUTHORIZED => {
                        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"
                    }
                    StatusCode::FORBIDDEN => "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
                    StatusCode::NOT_FOUND => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
                    _ => unreachable!(),
                };
                let _ = socket.write_all(status_line.as_bytes()).await;
                let _ = socket.flush().await;
            }
        });

        let url = format!("http://127.0.0.1:{}/auth_check", port);
        let client = create_http_client();

        let result = execute_with_retry("test_fast_fail", None, || {
            let u = url.clone();
            let c = client.clone();
            async move { c.get(&u).send().await }
        })
        .await;

        assert!(
            result.is_ok(),
            "execute_with_retry returns permanent status for application handler"
        );
        let resp = result.unwrap();
        assert_eq!(resp.status(), error_code);
        assert_eq!(
            attempt_count.load(Ordering::SeqCst),
            1,
            "Permanent error status {} must execute exactly 1 time with zero retries",
            error_code
        );
    }
}

#[test]
fn test_quality_policy_fast_fail_downgrade_rejection() {
    // Lossless requested, but lossy (mp3) delivered when lossy fallback is disabled
    let res = QualityPolicy::evaluate_downgrade(
        QualityClass::Lossless,
        QualityClass::Lossy,
        "mp3",
        false, // allow_lossy_fallback = false
    );
    assert!(
        res.is_err(),
        "Strict quality policy must fast-fail on downgrade without allow_fallback"
    );
    let err_str = res.unwrap_err();
    assert!(err_str.contains("requested_lossless_but_received_mp3"));
}

#[test]
fn test_credential_and_token_redaction_invariants() {
    // 1. Anonymize short tokens (<= 6 chars) -> "***"
    assert_eq!(anonymize_identifier("12345"), "***");
    assert_eq!(anonymize_identifier("secret"), "***");

    // 2. Anonymize empty token -> "none"
    assert_eq!(anonymize_identifier(""), "none");
    assert_eq!(anonymize_identifier("   "), "none");

    // 3. Anonymize normal OAuth / session token -> "pre...suf"
    let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
    let redacted = anonymize_identifier(token);
    assert_eq!(redacted, "eyJ...CJ9");
    assert!(!redacted.contains("I1NiIsInR5cCI6Ikp"));

    // 4. Request signing logs only metadata (format & track_id), never app_secret
    let secret = "super_secret_app_key_998877";
    let sig = build_request_signature("27", "12345678", "1600000000", secret);
    assert_eq!(sig.len(), 32, "Signature must be pure MD5 hex digest");
    assert!(
        !sig.contains(secret),
        "Signature must never contain raw plaintext secret"
    );
}

#[tokio::test]
async fn test_qobuz_stream_body_decode_fail_3_times_network_exhausted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let attempts = Arc::new(AtomicU32::new(0));
    let attempts_clone = attempts.clone();

    tokio::spawn(async move {
        for _ in 0..3 {
            if let Ok((mut socket, _)) = listener.accept().await {
                attempts_clone.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;

                let header = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\ncut";
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.flush().await;
                drop(socket);
            }
        }
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let staging_path = temp_dir.path().join("test_stream_fail.part");

    let downloader = QobuzDownloader::new();
    let url = format!("http://127.0.0.1:{}/stream_fail", port);

    let res = downloader
        .download_to_staging(&url, &staging_path, "item_fail_3")
        .await;

    assert!(
        res.is_err(),
        "Expected NetworkExhausted after 3 failed attempts"
    );
    let err_msg = res.unwrap_err().to_string();
    assert!(
        err_msg.contains("NetworkExhausted"),
        "Error must be classified as NetworkExhausted, got: {}",
        err_msg
    );
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        3,
        "Must stop after 3 attempts"
    );
    assert!(
        !staging_path.exists(),
        "Staging .part file must be cleaned up on terminal failure"
    );
}

#[tokio::test]
async fn test_staging_part_file_cleaned_between_retries() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        // Attempt 1: 502 Bad Gateway
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let response = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
        }

        // Attempt 2: 200 OK
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nCLEAN123";
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
        }
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let staging_path = temp_dir.path().join("test_clean_retry.part");

    // Pre-create dirty partial file
    tokio::fs::write(&staging_path, b"DIRTY_STALE_BYTES")
        .await
        .unwrap();
    assert_eq!(tokio::fs::read(&staging_path).await.unwrap().len(), 17);

    let downloader = QobuzDownloader::new();
    let url = format!("http://127.0.0.1:{}/clean_retry", port);

    let res = downloader
        .download_to_staging(&url, &staging_path, "item_clean_1")
        .await;

    assert!(res.is_ok());
    let content = tokio::fs::read(&staging_path).await.unwrap();
    assert_eq!(
        content, b"CLEAN123",
        "Staging file must not contain leftover bytes from previous attempt"
    );
}
