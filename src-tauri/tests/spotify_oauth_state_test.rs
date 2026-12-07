use syncify_tauri_lib::commands::{
    process_spotify_callback_request, validate_spotify_callback, SpotifyCallbackError,
};

#[test]
fn test_valid_callback_with_matching_state_extracts_code() {
    let expected_state = "cryptosecure_state_token_123456789";
    let valid_request = format!(
        "GET /callback?code=sp_auth_code_xyz789&state={} HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n",
        expected_state
    );

    let result = validate_spotify_callback(&valid_request, expected_state);
    assert_eq!(result, Ok("sp_auth_code_xyz789".to_string()));

    let (status, processed_result, body) =
        process_spotify_callback_request(&valid_request, expected_state);
    assert_eq!(status, 200);
    assert_eq!(processed_result, Ok("sp_auth_code_xyz789".to_string()));
    assert!(body.starts_with("HTTP/1.1 200 OK"));
    assert!(body.contains("Autenticado"));
}

#[test]
fn test_callback_rejected_when_state_is_missing() {
    let expected_state = "legitimate_state_token";
    let request_without_state =
        "GET /callback?code=any_auth_code_received HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n";

    let result = validate_spotify_callback(request_without_state, expected_state);
    assert_eq!(result, Err(SpotifyCallbackError::MissingState));

    let (status, processed_result, body) =
        process_spotify_callback_request(request_without_state, expected_state);
    assert_eq!(status, 400);
    assert_eq!(processed_result, Err(SpotifyCallbackError::MissingState));
    assert!(body.starts_with("HTTP/1.1 400 Bad Request"));
    assert!(body.contains("state ausente"));
}

#[test]
fn test_callback_rejected_when_state_mismatches_csrf() {
    let expected_state = "legitimate_state_token_123";
    let attacker_state = "forged_or_stale_state_456";
    let forged_request = format!(
        "GET /callback?code=stolen_or_forged_code&state={} HTTP/1.1\r\nHost: 127.0.0.1:8888\r\n\r\n",
        attacker_state
    );

    let result = validate_spotify_callback(&forged_request, expected_state);
    assert_eq!(result, Err(SpotifyCallbackError::InvalidState));

    let (status, processed_result, body) =
        process_spotify_callback_request(&forged_request, expected_state);
    assert_eq!(status, 400);
    assert_eq!(processed_result, Err(SpotifyCallbackError::InvalidState));
    assert!(body.starts_with("HTTP/1.1 400 Bad Request"));
    assert!(body.contains("state inv"));
}
