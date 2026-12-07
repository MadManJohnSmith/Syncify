use syncify_tauri_lib::commands::{
    process_spotify_callback_request, validate_spotify_callback, SpotifyCallbackError,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[test]
fn test_spotify_callback_state_matrix() {
    // (etiqueta, petición, state esperado, resultado esperado, status,
    //  prefijo del cuerpo, texto que debe aparecer en el cuerpo)
    let cases = [
        (
            "válido",
            format!(
                "GET /callback?code=sp_auth_code_xyz789&state={} HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n",
                "cryptosecure_state_token_123456789"
            ),
            "cryptosecure_state_token_123456789",
            Ok("sp_auth_code_xyz789".to_string()),
            200u16,
            "HTTP/1.1 200 OK",
            "Autenticado",
        ),
        (
            "ausente",
            "GET /callback?code=any_auth_code_received HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n"
                .to_string(),
            "legitimate_state_token",
            Err(SpotifyCallbackError::MissingState),
            400,
            "HTTP/1.1 400 Bad Request",
            "state ausente",
        ),
        (
            "inválido",
            format!(
                "GET /callback?code=stolen_or_forged_code&state={} HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n",
                "forged_or_stale_state_456"
            ),
            "legitimate_state_token_123",
            Err(SpotifyCallbackError::InvalidState),
            400,
            "HTTP/1.1 400 Bad Request",
            "state inv",
        ),
    ];

    for (
        label,
        request,
        expected_state,
        expected_result,
        expected_status,
        body_prefix,
        body_text,
    ) in cases
    {
        let result = validate_spotify_callback(&request, expected_state);
        assert_eq!(
            &result, &expected_result,
            "validate_spotify_callback: {label}"
        );

        let (status, processed_result, body) =
            process_spotify_callback_request(&request, expected_state);
        assert_eq!(status, expected_status, "status: {label}");
        assert_eq!(
            &processed_result, &expected_result,
            "process_spotify_callback_request: {label}"
        );
        assert!(body.starts_with(body_prefix), "{label}: {body}");
        assert!(body.contains(body_text), "{label}: {body}");
    }
}

#[tokio::test]
async fn test_tcp_listener_end_to_end_state_enforcement() {
    // Spin up dynamic TCP listener
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("Failed to bind ephemeral TCP port");
    let local_addr = listener.local_addr().expect("Failed to get local addr");
    let expected_state = "session_bound_cryptographic_state_999";

    // Server loop task replicating spotify_auth_webview logic
    let expected_state_clone = expected_state.to_string();
    let server_handle = tokio::spawn(async move {
        let captured = loop {
            let (mut socket, _) = listener.accept().await.expect("Accept failed");
            let mut buf = [0u8; 1024];
            let n = socket.read(&mut buf).await.expect("Read failed");
            if n == 0 {
                continue;
            }
            let request = String::from_utf8_lossy(&buf[..n]);
            let (_status, callback_res, response) =
                process_spotify_callback_request(&request, &expected_state_clone);

            socket
                .write_all(response.as_bytes())
                .await
                .expect("Write failed");
            socket.flush().await.expect("Flush failed");

            if let Ok(code) = callback_res {
                break code;
            }
        };
        Some(captured)
    });

    // 1. Client sends request with MISSING state -> must receive HTTP 400
    {
        let mut stream = TcpStream::connect(local_addr)
            .await
            .expect("Connect failed");
        let req = "GET /callback?code=unverified_code_001 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
        stream
            .write_all(req.as_bytes())
            .await
            .expect("Write failed");

        let mut res = String::new();
        stream.read_to_string(&mut res).await.expect("Read failed");
        assert!(
            res.starts_with("HTTP/1.1 400 Bad Request"),
            "Expected 400 for missing state, got: {}",
            res
        );
    }

    // 2. Client sends request with DIVERGENT state -> must receive HTTP 400
    {
        let mut stream = TcpStream::connect(local_addr)
            .await
            .expect("Connect failed");
        let req = "GET /callback?code=unverified_code_002&state=tampered_or_divergent_state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
        stream
            .write_all(req.as_bytes())
            .await
            .expect("Write failed");

        let mut res = String::new();
        stream.read_to_string(&mut res).await.expect("Read failed");
        assert!(
            res.starts_with("HTTP/1.1 400 Bad Request"),
            "Expected 400 for divergent state, got: {}",
            res
        );
    }

    // 3. Client sends request with MATCHING expected state -> must receive HTTP 200 and complete server loop
    {
        let mut stream = TcpStream::connect(local_addr)
            .await
            .expect("Connect failed");
        let req = format!(
            "GET /callback?code=legitimate_auth_code_777&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            expected_state
        );
        stream
            .write_all(req.as_bytes())
            .await
            .expect("Write failed");

        let mut res = String::new();
        stream.read_to_string(&mut res).await.expect("Read failed");
        assert!(
            res.starts_with("HTTP/1.1 200 OK"),
            "Expected 200 for matching state, got: {}",
            res
        );
    }

    // Verify server successfully terminated and extracted the legitimate code
    let captured_code = server_handle
        .await
        .expect("Server task panicked")
        .expect("Server did not capture code");
    assert_eq!(captured_code, "legitimate_auth_code_777");
}
