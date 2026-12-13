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

// ============================================================
// #808: reanudación dentro de la misma llamada con HTTP Range
// ============================================================

fn resume_payload() -> Vec<u8> {
    (0..96u32)
        .map(|index| (index.wrapping_mul(37) % 251) as u8)
        .collect()
}

async fn read_request_head(socket: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                buf.extend_from_slice(&chunk[..read]);
                if buf.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn request_range(request: &str) -> Option<String> {
    request.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("range")
            .then(|| value.trim().to_string())
    })
}

fn response_head(status: &str, content_length: usize, extra: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {content_length}\r\n{extra}Connection: close\r\n\r\n"
    )
}

#[tokio::test]
async fn test_qobuz_truncated_body_resumes_with_range_and_partial_content() {
    let payload = resume_payload();
    let half = payload.len() / 2;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ranges = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));

    let server_ranges = ranges.clone();
    let server_payload = payload.clone();
    let server = tokio::spawn(async move {
        // Intento 1: declara el cuerpo completo, entrega solo la mitad y corta.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = response_head("200 OK", server_payload.len(), "");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload[..half]).await.unwrap();
        socket.flush().await.unwrap();
        drop(socket);

        // Intento 2: debe pedir exactamente el sufijo que falta.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let content_range = format!(
            "Content-Range: bytes {}-{}/{}\r\n",
            half,
            server_payload.len() - 1,
            server_payload.len()
        );
        let head = response_head(
            "206 Partial Content",
            server_payload.len() - half,
            &content_range,
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload[half..]).await.unwrap();
        socket.flush().await.unwrap();
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let staging_path = temp_dir.path().join("resume.part");
    let downloader = QobuzDownloader::new();
    let url = format!("http://127.0.0.1:{}/stream", port);

    let bytes = downloader
        .download_to_staging(&url, &staging_path, "item_resume")
        .await
        .expect("el 206 completa la descarga");
    server.await.unwrap();

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        tokio::fs::read(&staging_path).await.unwrap(),
        payload,
        "El fichero reanudado debe contener el cuerpo completo una sola vez"
    );
    assert_eq!(
        ranges.lock().unwrap().clone(),
        vec![None, Some(format!("bytes={}-", half))],
        "El primer intento va sin Range; el reintento pide el sufijo exacto"
    );
}

#[tokio::test]
async fn test_qobuz_retry_200_ignoring_range_restarts_from_zero() {
    let payload = resume_payload();
    let half = payload.len() / 2;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ranges = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));

    let server_ranges = ranges.clone();
    let server_payload = payload.clone();
    let server = tokio::spawn(async move {
        // Intento 1: corta el cuerpo a la mitad.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = response_head("200 OK", server_payload.len(), "");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload[..half]).await.unwrap();
        socket.flush().await.unwrap();
        drop(socket);

        // Intento 2: ignora el Range y responde 200 con el cuerpo completo.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = response_head("200 OK", server_payload.len(), "");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload).await.unwrap();
        socket.flush().await.unwrap();
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let staging_path = temp_dir.path().join("ignored_range.part");
    let downloader = QobuzDownloader::new();
    let url = format!("http://127.0.0.1:{}/stream", port);

    let bytes = downloader
        .download_to_staging(&url, &staging_path, "item_ignored_range")
        .await
        .expect("el 200 completo termina la descarga");
    server.await.unwrap();

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        tokio::fs::read(&staging_path).await.unwrap(),
        payload,
        "Un 200 que ignora el Range debe truncar, no duplicar el prefijo"
    );
    assert_eq!(
        ranges.lock().unwrap().clone(),
        vec![None, Some(format!("bytes={}-", half))],
        "El reintento sí pidió el sufijo antes de que el servidor lo ignorara"
    );
}

#[tokio::test]
async fn test_qobuz_stale_partial_file_discards_offset_and_restarts() {
    let payload = resume_payload();
    let half = payload.len() / 2;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ranges = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let temp_dir = tempfile::tempdir().unwrap();
    let staging_path = temp_dir.path().join("stale_partial.part");

    let server_ranges = ranges.clone();
    let server_payload = payload.clone();
    let server_staging = staging_path.clone();
    let server = tokio::spawn(async move {
        // Intento 1: corta el cuerpo a la mitad.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = response_head("200 OK", server_payload.len(), "");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload[..half]).await.unwrap();
        socket.flush().await.unwrap();
        drop(socket);

        // Intento 2: responde 429 con Retry-After largo y, durante la espera,
        // sustituye el parcial por otro de tamaño distinto. El cliente ya
        // reconcilió su offset antes de esta petición, así que el cambio es
        // exactamente el estado obsoleto que la comprobación de disco debe
        // descartar.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.flush().await.unwrap();
        drop(socket);

        tokio::fs::remove_file(&server_staging).await.unwrap();
        tokio::fs::write(&server_staging, b"STALE").await.unwrap();

        // Intento 3: sin Range, desde cero.
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request_head(&mut socket).await;
        server_ranges.lock().unwrap().push(request_range(&request));
        let head = response_head("200 OK", server_payload.len(), "");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&server_payload).await.unwrap();
        socket.flush().await.unwrap();
    });

    let downloader = QobuzDownloader::new();
    let url = format!("http://127.0.0.1:{}/stream", port);

    let bytes = downloader
        .download_to_staging(&url, &staging_path, "item_stale_partial")
        .await
        .expect("el tercer intento completa la descarga");
    server.await.unwrap();

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        tokio::fs::read(&staging_path).await.unwrap(),
        payload,
        "El parcial obsoleto no debe superponerse al cuerpo nuevo"
    );
    assert_eq!(
        ranges.lock().unwrap().clone(),
        vec![None, Some(format!("bytes={}-", half)), None],
        "Con el parcial en disco distinto del offset se reinicia sin Range"
    );
}
