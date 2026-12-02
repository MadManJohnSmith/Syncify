//! Login PKCE de Tidal con el cliente Android público (#546).
//!
//! El device code (cliente `fX2J…`) tiene un tope de AAC 320k: con su token,
//! `playbackinfopostpaywall` devuelve AAC aunque se pida LOSSLESS. Con un token
//! PKCE del cliente Android el mismo endpoint entrega FLAC en DASH, hasta
//! 24-bit (sonda del 2026-12-01 en #546).
//!
//! Flujo: la ventana de login abre [`PkceAttempt::authorize_url`]; Tidal
//! redirige a `https://tidal.com/android/login/auth?code=…`, que la ventana NO
//! carga: [`authorization_code_from_redirect`] saca el código de la navegación.
//! [`exchange_code`] lo canjea y devuelve el payload que espera
//! `commands::auth::save_auth_result`, con el `client_id` PKCE dentro para que
//! el refresco (`syncify_tidal_downloader::refresh_gui_token`) use el mismo
//! cliente.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use syncify_tidal_downloader::{
    DEFAULT_TIDAL_CLIENT_ID_PKCE, DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK,
};

/// Redirect registrado para el cliente Android. Tidal no sirve nada útil ahí:
/// la ventana corta la navegación antes de cargarla.
pub const PKCE_REDIRECT_URI: &str = "https://tidal.com/android/login/auth";
pub const AUTHORIZE_URL: &str = "https://login.tidal.com/authorize";
pub const AUTH_BASE: &str = "https://auth.tidal.com/v1/oauth2";
pub const API_BASE: &str = "https://api.tidal.com/v1";
const SCOPE: &str = "r_usr+w_usr+w_sub";

/// Estado de un intento: el verificador nunca sale del proceso.
pub struct PkceAttempt {
    verifier: String,
    challenge: String,
    client_unique_key: String,
}

impl PkceAttempt {
    pub fn generate() -> Self {
        let mut verifier_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut verifier_bytes);
        let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let client_unique_key = format!("{:x}", OsRng.next_u64());
        Self {
            verifier,
            challenge,
            client_unique_key,
        }
    }

    pub fn authorize_url(&self) -> Result<tauri::Url, String> {
        tauri::Url::parse_with_params(
            AUTHORIZE_URL,
            &[
                ("response_type", "code"),
                ("redirect_uri", PKCE_REDIRECT_URI),
                ("client_id", DEFAULT_TIDAL_CLIENT_ID_PKCE),
                ("lang", "EN"),
                ("appMode", "android"),
                ("client_unique_key", self.client_unique_key.as_str()),
                ("code_challenge", self.challenge.as_str()),
                ("code_challenge_method", "S256"),
                ("restrict_signup", "true"),
            ],
        )
        .map_err(|e| format!("Failed to build Tidal authorize URL: {e}"))
    }

    fn token_form(&self, code: &str) -> [(&'static str, String); 7] {
        [
            ("code", code.to_string()),
            ("client_id", DEFAULT_TIDAL_CLIENT_ID_PKCE.to_string()),
            ("grant_type", "authorization_code".to_string()),
            ("redirect_uri", PKCE_REDIRECT_URI.to_string()),
            ("scope", SCOPE.to_string()),
            ("code_verifier", self.verifier.clone()),
            ("client_unique_key", self.client_unique_key.clone()),
        ]
    }
}

/// Qué hacer con una navegación de la ventana de login.
#[derive(Debug, PartialEq, Eq)]
pub enum RedirectOutcome {
    /// No es el redirect: la ventana sigue navegando.
    Continue,
    /// Redirect con código: cortar la navegación y canjearlo.
    Code(String),
    /// Redirect sin código (el usuario rechazó o Tidal devolvió `error`).
    Denied(String),
}

/// Clasifica una URL de navegación. Solo el redirect exacto del cliente
/// Android cuenta; cualquier otra página de Tidal sigue su curso.
pub fn authorization_code_from_redirect(url: &tauri::Url) -> RedirectOutcome {
    let is_redirect = url.scheme() == "https"
        && url.host_str() == Some("tidal.com")
        && url.path().trim_end_matches('/') == "/android/login/auth";
    if !is_redirect {
        return RedirectOutcome::Continue;
    }
    let mut code = None;
    let mut error = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" if !value.trim().is_empty() => code = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            _ => {}
        }
    }
    match code {
        Some(code) => RedirectOutcome::Code(code),
        None => RedirectOutcome::Denied(error.unwrap_or_else(|| "no authorization code".into())),
    }
}

/// Canjea el código y arma el payload de guardado. `auth_base` y `api_base`
/// son parámetros para probarlo contra un servidor falso en loopback.
pub async fn exchange_code(
    client: &reqwest::Client,
    attempt: &PkceAttempt,
    code: &str,
    auth_base: &str,
    api_base: &str,
) -> Result<Value, String> {
    let response = client
        .post(format!("{auth_base}/token"))
        .form(&attempt.token_form(code))
        .send()
        .await
        .map_err(|e| format!("Tidal token exchange failed: {e}"))?;
    let status = response.status();
    let token: Value = response
        .json()
        .await
        .map_err(|e| format!("Tidal token exchange returned an unreadable body ({status}): {e}"))?;
    if !status.is_success() {
        let reason = token
            .get("error_description")
            .or_else(|| token.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(format!(
            "Tidal token exchange rejected ({status}): {reason}"
        ));
    }

    // El país y el id de usuario vienen en `user`; si faltan, `/sessions`.
    let mut user = token.get("user").cloned().unwrap_or(Value::Null);
    let has_country = user.get("countryCode").and_then(Value::as_str).is_some();
    let has_user_id = token
        .get("user_id")
        .or_else(|| user.get("userId"))
        .and_then(provider_id)
        .is_some();
    if !has_country || !has_user_id {
        if let Some(access) = token.get("access_token").and_then(Value::as_str) {
            if let Ok(resp) = client
                .get(format!("{api_base}/sessions"))
                .bearer_auth(access)
                .send()
                .await
            {
                // Un cuerpo de error puede tener la misma forma: solo 2xx es sesión.
                let ok = resp.status().is_success();
                if let Some(session) = if ok {
                    resp.json::<Value>().await.ok()
                } else {
                    None
                } {
                    let mut merged = user.as_object().cloned().unwrap_or_default();
                    if let Some(country) = session.get("countryCode") {
                        merged.insert("countryCode".into(), country.clone());
                    }
                    if let Some(id) = session.get("userId") {
                        merged.entry("userId").or_insert(id.clone());
                    }
                    user = Value::Object(merged);
                }
            }
        }
    }
    credentials_payload(&token, &user)
}

/// Id de proveedor utilizable: número o cadena no vacía (nunca `null`).
fn provider_id(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

/// Payload con la forma que entrega el puente del device code, más el cliente
/// PKCE para que el refresco use el mismo.
fn credentials_payload(token: &Value, user: &Value) -> Result<Value, String> {
    let access_token = token
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or("Tidal token exchange returned no access token")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let expires_in = token.get("expires_in").and_then(Value::as_f64);
    let user_id = token
        .get("user_id")
        .or_else(|| user.get("userId"))
        .and_then(provider_id);
    let email = user
        .get("email")
        .and_then(Value::as_str)
        .filter(|e| e.contains('@'));
    // Sin id ni correo el upsert reutilizaría la última fila de Tidal y la
    // cuenta B pisaría las credenciales de la cuenta A: se rechaza el login.
    if user_id.is_none() && email.is_none() {
        return Err(
            "Tidal login returned no account identity (no user id or email); nothing was saved"
                .into(),
        );
    }
    let user_id = user_id.unwrap_or_default();
    let display_name = ["username", "profileName", "userName", "displayName"]
        .iter()
        .find_map(|k| user.get(*k).and_then(Value::as_str));
    Ok(json!({
        "message": "Connected to Tidal",
        "access_token": access_token,
        "refresh_token": token.get("refresh_token"),
        "token_expiry": expires_in.map(|s| now + s),
        "expires_in": expires_in,
        "user_id": user_id,
        "country_code": user.get("countryCode").and_then(Value::as_str).unwrap_or("US"),
        "email": email,
        "display_name": display_name,
        "client_id": DEFAULT_TIDAL_CLIENT_ID_PKCE,
        "client_secret": DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK,
        "auth_flow": "pkce",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> tauri::Url {
        tauri::Url::parse(s).unwrap()
    }

    #[test]
    fn authorize_url_carries_the_android_pkce_client() {
        let attempt = PkceAttempt::generate();
        let u = attempt.authorize_url().unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(u.host_str(), Some("login.tidal.com"));
        assert_eq!(q["client_id"], DEFAULT_TIDAL_CLIENT_ID_PKCE);
        assert_eq!(q["redirect_uri"], PKCE_REDIRECT_URI);
        assert_eq!(q["appMode"], "android");
        assert_eq!(q["code_challenge_method"], "S256");
        // El challenge es el SHA-256 del verificador, nunca el verificador.
        assert_ne!(q["code_challenge"], attempt.verifier);
        assert_eq!(
            q["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(attempt.verifier.as_bytes()))
        );
    }

    #[test]
    fn only_the_exact_redirect_yields_a_code() {
        assert_eq!(
            authorization_code_from_redirect(&url(
                "https://tidal.com/android/login/auth?code=abc123&lang=EN"
            )),
            RedirectOutcome::Code("abc123".into())
        );
        assert_eq!(
            authorization_code_from_redirect(&url(
                "https://tidal.com/android/login/auth?error=access_denied"
            )),
            RedirectOutcome::Denied("access_denied".into())
        );
        for other in [
            "https://login.tidal.com/authorize?code=abc",
            "https://evil.example/android/login/auth?code=abc",
            "http://tidal.com/android/login/auth?code=abc",
            "https://tidal.com/browse?code=abc",
        ] {
            assert_eq!(
                authorization_code_from_redirect(&url(other)),
                RedirectOutcome::Continue,
                "{other}"
            );
        }
    }

    #[test]
    fn payload_keeps_the_pkce_client_for_refresh() {
        let token = json!({
            "access_token": "a", "refresh_token": "r", "expires_in": 604800,
            "user_id": 42,
            "user": {"userId": 42, "countryCode": "MX", "username": "someone"}
        });
        let payload = credentials_payload(&token, &token["user"]).unwrap();
        assert_eq!(payload["client_id"], DEFAULT_TIDAL_CLIENT_ID_PKCE);
        assert_eq!(payload["country_code"], "MX");
        assert_eq!(payload["user_id"], "42");
        assert_eq!(payload["refresh_token"], "r");
        assert!(payload["token_expiry"].as_f64().unwrap() > 604800.0);
    }

    #[test]
    fn payload_without_access_token_is_an_error() {
        assert!(credentials_payload(&json!({"refresh_token": "r"}), &Value::Null).is_err());
    }

    #[test]
    fn payload_without_account_identity_is_rejected() {
        let token = json!({"access_token": "a", "user_id": null, "user": {"countryCode": "MX"}});
        assert!(credentials_payload(&token, &token["user"]).is_err());
        let with_email = json!({"access_token": "a", "user": {"email": "x@example.invalid"}});
        let payload = credentials_payload(&with_email, &with_email["user"]).unwrap();
        assert_eq!(payload["user_id"], "");
        assert_eq!(payload["email"], "x@example.invalid");
    }

    /// Canje contra un servidor falso en loopback: el formulario lleva el
    /// verificador y la clave única; sin país en `user`, se consulta `/sessions`.
    #[tokio::test]
    async fn exchange_posts_the_verifier_and_fills_country_from_sessions() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = if req.starts_with("POST /auth/token") {
                    r#"{"access_token":"tok","refresh_token":"ref","expires_in":3600,"user_id":7,"user":{"userId":7}}"#
                } else {
                    r#"{"userId":7,"countryCode":"MX"}"#
                };
                seen_srv.lock().unwrap().push(req);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        let base = format!("http://{addr}");
        let attempt = PkceAttempt::generate();
        let payload = exchange_code(
            &reqwest::Client::new(),
            &attempt,
            "the-code",
            &format!("{base}/auth"),
            &format!("{base}/api"),
        )
        .await
        .unwrap();

        assert_eq!(payload["country_code"], "MX");
        assert_eq!(payload["access_token"], "tok");
        let requests = seen.lock().unwrap();
        let token_req = requests
            .iter()
            .find(|r| r.starts_with("POST /auth/token"))
            .unwrap();
        assert!(token_req.contains("code=the-code"));
        assert!(token_req.contains(&format!("code_verifier={}", attempt.verifier)));
        assert!(token_req.contains("grant_type=authorization_code"));
        assert!(requests.iter().any(|r| r.starts_with("GET /api/sessions")));
    }
}
