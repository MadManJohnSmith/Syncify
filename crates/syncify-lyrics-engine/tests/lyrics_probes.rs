//! Tests offline de las sondas de Fuente de letras (LY04a, #418).
//!
//! Un servidor falso local cubre los tres desenlaces tipados (`ok`,
//! `missing_credential`, `source_unavailable`) sin tocar red. El sondeo real
//! contra las Fuentes vive al final y queda marcado como ignorado.

use std::sync::Arc;
use std::time::Duration;

use syncify_lyrics_engine::{
    resolve_probe_credential, LyricsClient, LyricsProbeEndpoints, LyricsSourceProbeSpec,
    LyricsSourceProbeStatus, NoopHooks,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn test_client() -> LyricsClient {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("test HTTP client");
    LyricsClient::with_parts(http, Arc::new(NoopHooks))
}

/// Sirve una única petición HTTP con el estado y cuerpo indicados y devuelve la
/// URL local a la que apuntar el endpoint de la sonda.
async fn serve_once(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake lyrics probe server");
    let addr = listener.local_addr().expect("fake server address");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept probe request");
        let mut request = [0u8; 4096];
        let _ = socket.read(&mut request).await;
        let response = format!(
            "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status,
            body.len(),
            body
        );
        let _ = socket.write_all(response.as_bytes()).await;
    });
    format!("http://{}/probe", addr)
}

fn endpoints(
    spotify: &str,
    musixmatch_token: &str,
    musixmatch_search: &str,
) -> LyricsProbeEndpoints {
    LyricsProbeEndpoints {
        spotify_access_token: spotify.to_string(),
        musixmatch_token: musixmatch_token.to_string(),
        musixmatch_search: musixmatch_search.to_string(),
    }
}

/// Endpoints inalcanzables para los casos que no deben salir a la red.
fn unreachable_endpoints() -> LyricsProbeEndpoints {
    endpoints(
        "http://127.0.0.1:1/get_access_token",
        "http://127.0.0.1:1/token.get",
        "http://127.0.0.1:1/track.search",
    )
}

#[tokio::test]
async fn spotify_without_credential_is_missing_credential_not_source_down() {
    let probe = test_client()
        .probe_source_with_credential("spotify_color", None, &unreachable_endpoints())
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::MissingCredential);
    let detail = probe.detail.expect("missing credential detail");
    assert!(detail.contains("SPOTIFY_SP_DC"), "{detail}");
    assert!(detail.contains("lyrics_source_spotify_sp_dc"), "{detail}");
}

#[tokio::test]
async fn spotify_ok_when_access_token_endpoint_answers() {
    let endpoint = serve_once("200 OK", r#"{"accessToken":"fake-web-token"}"#).await;
    let probe = test_client()
        .probe_source_with_credential(
            "spotify_color",
            Some("fake-sp-dc"),
            &endpoints(
                &endpoint,
                "http://127.0.0.1:1/token.get",
                "http://127.0.0.1:1/track.search",
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::Ok);
    assert_eq!(probe.detail, None);
}

#[tokio::test]
async fn spotify_http_error_is_source_down() {
    let endpoint = serve_once("503 Service Unavailable", "{}").await;
    let probe = test_client()
        .probe_source_with_credential(
            "spotify_color",
            Some("fake-sp-dc"),
            &endpoints(
                &endpoint,
                "http://127.0.0.1:1/token.get",
                "http://127.0.0.1:1/track.search",
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::SourceUnavailable);
    assert!(probe.detail.expect("detail").contains("503"));
}

#[tokio::test]
async fn spotify_rejected_credential_is_source_down() {
    let endpoint = serve_once("200 OK", "{}").await;
    let probe = test_client()
        .probe_source_with_credential(
            "spotify_color",
            Some("expired-sp-dc"),
            &endpoints(
                &endpoint,
                "http://127.0.0.1:1/token.get",
                "http://127.0.0.1:1/track.search",
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::SourceUnavailable);
    assert!(probe.detail.expect("detail").contains("no accessToken"));
}

#[tokio::test]
async fn musixmatch_ok_with_configured_usertoken() {
    let search = serve_once(
        "200 OK",
        r#"{"message":{"header":{"status_code":200},"body":{"track_list":[]}}}"#,
    )
    .await;
    let probe = test_client()
        .probe_source_with_credential(
            "musixmatch_richsync",
            Some("configured-usertoken"),
            &endpoints(
                "http://127.0.0.1:1/get_access_token",
                "http://127.0.0.1:1/token.get",
                &search,
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::Ok);
}

#[tokio::test]
async fn musixmatch_without_credential_uses_automatic_token() {
    let token = serve_once(
        "200 OK",
        r#"{"message":{"header":{"status_code":200},"body":{"user_token":"automatic-token"}}}"#,
    )
    .await;
    let probe = test_client()
        .probe_source_with_credential(
            "musixmatch_plain",
            None,
            &endpoints(
                "http://127.0.0.1:1/get_access_token",
                &token,
                "http://127.0.0.1:1/track.search",
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(
        probe.status,
        LyricsSourceProbeStatus::Ok,
        "the optional usertoken must not turn a working automatic path into missing_credential"
    );
}

#[tokio::test]
async fn musixmatch_http_error_is_source_down() {
    let search = serve_once("500 Internal Server Error", "{}").await;
    let probe = test_client()
        .probe_source_with_credential(
            "musixmatch_plain",
            Some("configured-usertoken"),
            &endpoints(
                "http://127.0.0.1:1/get_access_token",
                "http://127.0.0.1:1/token.get",
                &search,
            ),
        )
        .await
        .expect("declared probe");
    assert_eq!(probe.status, LyricsSourceProbeStatus::SourceUnavailable);
    assert!(probe.detail.expect("detail").contains("500"));
}

#[tokio::test]
async fn unknown_source_declares_no_probe() {
    let error = test_client()
        .probe_source_with_credential("lrclib_synced", None, &unreachable_endpoints())
        .await
        .expect_err("sources without credential declare no probe");
    assert!(error.to_string().contains("lrclib_synced"), "{error}");
}

#[test]
fn stored_credential_wins_and_environment_is_the_fallback() {
    const ENV_VAR: &str = "SYNCIFY_TEST_LYRICS_PROBE_FALLBACK";
    let spec = LyricsSourceProbeSpec {
        provider_id: "test_source",
        env_var: ENV_VAR,
        setting_key: "test_setting",
        credential_required: true,
    };

    std::env::remove_var(ENV_VAR);
    assert_eq!(resolve_probe_credential(&spec, None), None);
    assert_eq!(resolve_probe_credential(&spec, Some("   ")), None);

    std::env::set_var(ENV_VAR, "env-value");
    assert_eq!(
        resolve_probe_credential(&spec, None).as_deref(),
        Some("env-value")
    );
    assert_eq!(
        resolve_probe_credential(&spec, Some("stored-value")).as_deref(),
        Some("stored-value"),
        "the saved credential takes precedence over the environment"
    );
    assert_eq!(
        resolve_probe_credential(&spec, Some("  ")).as_deref(),
        Some("env-value"),
        "a blank saved value must not shadow the environment fallback"
    );

    std::env::remove_var(ENV_VAR);
}

#[tokio::test]
#[ignore = "needs real network (and SPOTIFY_SP_DC for the Spotify leg)"]
async fn real_sources_answer_the_probe() {
    let client = test_client();

    let spotify = client
        .probe_source("spotify_color", None)
        .await
        .expect("declared probe");
    if std::env::var("SPOTIFY_SP_DC").is_err() {
        assert_eq!(
            spotify.status,
            LyricsSourceProbeStatus::MissingCredential,
            "without SPOTIFY_SP_DC the probe must not blame the source"
        );
    } else {
        assert_eq!(
            spotify.status,
            LyricsSourceProbeStatus::Ok,
            "{:?}",
            spotify.detail
        );
    }

    let musixmatch = client
        .probe_source("musixmatch_plain", None)
        .await
        .expect("declared probe");
    assert_eq!(
        musixmatch.status,
        LyricsSourceProbeStatus::Ok,
        "{:?}",
        musixmatch.detail
    );
}
