use super::perform_get_service_auth_status;
use crate::services::session_verdict;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;
// Auth Commands - submodule of crate::commands
//
// Python auth bridge, session validation

// ==============================================
// AUTH CONCURRENCY LOCK
// ==============================================

static AUTH_IN_PROGRESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tope del subproceso de autenticación, en segundos.
///
/// Los flujos de navegador del puente dan al usuario hasta 300 s para completar
/// el login (`scripts/services/tidal_auth.py:260`, `scripts/services/qobuz_auth.py:162`,
/// `scripts/services/deezer_auth.py:67`). Con 120 s Rust mataba el proceso a
/// mitad del login interactivo y devolvía un timeout genérico, de modo que un
/// login lento nunca llegaba a completarse y la cuenta quedaba sin guardar.
/// El margen sobre 300 deja que sea el propio Python el que emita su JSON de
/// "Authorization timed out", que sí explica qué pasó.
pub const AUTH_BRIDGE_TIMEOUT_SECS: u64 = 330;

/// Opens an isolated Deezer login window and returns cookie metadata only.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn debug_deezer_cookie_probe(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    let data_dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("debug-deezer-probe");
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let url = tauri::Url::parse("https://www.deezer.com/login").map_err(|e| e.to_string())?;
    let window = tauri::WebviewWindowBuilder::new(
        &app,
        "debug-deezer-cookie-probe",
        tauri::WebviewUrl::External(url.clone()),
    )
    .title("Deezer login diagnostic")
    .data_directory(data_dir)
    .build()
    .map_err(|e| format!("Could not open diagnostic window: {e}"))?;
    loop {
        if app
            .get_webview_window("debug-deezer-cookie-probe")
            .is_none()
        {
            return Ok("Probe closed before completion; no cookie report produced.".into());
        }
        let cookies = window
            .cookies_for_url(url.clone())
            .map_err(|e| format!("Could not read cookie metadata: {e}"))?;
        if let Some(arl) = cookies.iter().find(|cookie| cookie.name() == "arl") {
            let mut report = String::from("Deezer cookie metadata (values omitted):\n");
            for cookie in &cookies {
                use std::fmt::Write;
                let _ = writeln!(
                    report,
                    "{}; HttpOnly={}; Secure={}; SameSite={:?}",
                    cookie.name(),
                    cookie.http_only().unwrap_or(false),
                    cookie.secure().unwrap_or(false),
                    cookie.same_site()
                );
            }
            use std::fmt::Write;
            let _ = writeln!(report, "arl HttpOnly={}", arl.http_only().unwrap_or(false));
            let _ = window.close();
            return Ok(report);
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

fn try_begin_spotify_auth(lock: &std::sync::atomic::AtomicBool) -> bool {
    lock.compare_exchange(
        false,
        true,
        std::sync::atomic::Ordering::SeqCst,
        std::sync::atomic::Ordering::SeqCst,
    )
    .is_ok()
}

#[cfg(test)]
mod spotify_auth_concurrency_tests {
    use super::*;

    /// #662: el perfil del webview de un intento de Cuentas lo resuelve
    /// `finalize_attempt` (lo archiva cifrado y borra el temporal). Si el
    /// runner lo borra antes, el archivo no se crea nunca.
    #[test]
    fn el_runner_no_borra_el_perfil_de_un_intento_de_cuentas() {
        let dir = std::path::PathBuf::from("/tmp/syncify-login-profile-test");
        let attempt = SpotifyAuthWindowSpec {
            label: "login-abc".to_string(),
            title: "Connect Spotify",
            data_directory: Some(dir.clone()),
            profile_key: Some("abc".to_string()),
        };
        assert_eq!(pkce_runner_discards_profile(&attempt), None);

        let ownerless = SpotifyAuthWindowSpec {
            profile_key: None,
            ..attempt
        };
        assert_eq!(
            pkce_runner_discards_profile(&ownerless),
            Some(dir.as_path())
        );
    }

    /// #662: el PKCE escucha en el redirect URI configurado (el que la UI
    /// muestra y el usuario registra en su app de Spotify), no en uno fijo.
    #[test]
    fn el_pkce_escucha_en_el_redirect_uri_configurado() {
        assert_eq!(
            spotify_pkce_listen_address("http://127.0.0.1:8888/callback").as_deref(),
            Ok("127.0.0.1:8888")
        );
        assert_eq!(
            spotify_pkce_listen_address("http://127.0.0.1:9123/callback").as_deref(),
            Ok("127.0.0.1:9123")
        );
        assert_eq!(
            spotify_pkce_listen_address("http://[::1]:9123/callback").as_deref(),
            Ok("[::1]:9123")
        );
        for unsupported in [
            "https://127.0.0.1:9123/callback",
            "http://example.com:9123/callback",
            "http://127.0.0.1/callback",
            "http://127.0.0.1:9123/other",
            "not a uri",
        ] {
            assert!(
                spotify_pkce_listen_address(unsupported).is_err(),
                "{unsupported}"
            );
        }
    }

    #[test]
    fn simultaneous_login_attempts_admit_one_and_reject_one() {
        let lock = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let lock = lock.clone();
                std::thread::spawn(move || try_begin_spotify_auth(&lock))
            })
            .collect();
        let admitted = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .filter(|admitted| *admitted)
            .count();
        assert_eq!(admitted, 1);
    }

    /// #661: cerrar la ventana o pulsar «Cancel» resuelve la espera en el acto.
    /// Antes del arreglo el bucle de `accept` seguía hasta el timeout de 300 s,
    /// con el listener (puerto 8888) y el candado de login retenidos.
    #[tokio::test]
    async fn cancelar_libera_el_listener_el_puerto_y_el_candado() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        assert!(try_begin_spotify_auth(&AUTH_IN_PROGRESS));
        let task = tokio::spawn(async move {
            let _guard = AuthGuard;
            wait_for_spotify_callback(
                listener,
                "expected-state",
                std::time::Duration::from_secs(300),
                async move {
                    let _ = cancel_rx.await;
                },
            )
            .await
        });

        assert!(!task.is_finished(), "la espera sigue bloqueada en accept");
        cancel_tx.send(()).unwrap();

        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("la cancelación debe resolver la espera, no el timeout de 300 s")
            .expect("join")
            .expect("io");
        assert_eq!(outcome, SpotifyCallbackWait::Cancelled);
        TcpListener::bind(addr)
            .await
            .expect("el puerto del callback se libera al cancelar");
        assert!(
            try_begin_spotify_auth(&AUTH_IN_PROGRESS),
            "el candado de login en curso se libera al cancelar"
        );
    }

    /// El callback válido sigue entregando el código: la espera extraída no
    /// cambió el camino feliz.
    #[tokio::test]
    async fn un_callback_valido_sigue_entregando_el_codigo() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::{TcpListener, TcpStream};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            wait_for_spotify_callback(
                listener,
                "state-1",
                std::time::Duration::from_secs(5),
                std::future::pending::<()>(),
            )
            .await
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(
                b"GET /callback?code=abc123&state=state-1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();

        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("el callback válido resuelve la espera")
            .expect("join")
            .expect("io");
        assert_eq!(outcome, SpotifyCallbackWait::Code("abc123".into()));
    }

    /// #661: solo el cierre de la ventana cancela; el timeout es un fallo con
    /// su motivo (antes se clasificaba como cancelación y se tragaba).
    #[test]
    fn el_desenlace_distingue_cancelacion_de_fallo() {
        assert_eq!(
            spotify_callback_outcome(SpotifyCallbackWait::Code("abc".into())),
            Ok("abc".to_string())
        );
        assert_eq!(
            spotify_callback_outcome(SpotifyCallbackWait::Cancelled),
            Err(SpotifyPkceFailure::Cancelled)
        );
        assert_eq!(
            spotify_callback_outcome(SpotifyCallbackWait::TimedOut),
            Err(SpotifyPkceFailure::Failed("Authorization timed out".into()))
        );
    }
}

struct AuthGuard;

impl Drop for AuthGuard {
    fn drop(&mut self) {
        AUTH_IN_PROGRESS.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

// ==============================================
// PYTHON AUTH BRIDGE COMMANDS
// ==============================================

/// Resultado del puente de autenticación: el envelope común de los puentes.
pub type AuthResult = crate::bridges::BridgeEnvelope<serde_json::Value>;

/// Redact sensitive tokens and credentials from output strings before logging or surfacing in errors.
///
/// Delegates to the shared `LazyLock`-compiled redaction rules in `services::logging` so auth
/// error payloads, Tauri events, and log sinks enforce identical credential redaction.
pub fn redact_auth_payload(raw: &str) -> String {
    crate::services::logging::redact_sensitive_payload(raw)
}

/// Helper to run auth_bridge.py subprocess safely.
/// If `stdin_payload` is provided, it is securely piped via child stdin, preventing
/// sensitive tokens (such as Spotify sp_dc) from appearing in process arguments (/proc/<pid>/cmdline).
pub async fn run_auth_bridge_subprocess(
    service: &str,
    action: &str,
    stdin_payload: Option<&str>,
) -> Result<AuthResult, String> {
    tracing::info!(
        "run_auth_bridge_subprocess: service={} action={}",
        service,
        action
    );

    let raw = crate::bridges::BridgeClient::capture(
        "auth_bridge.py",
        &[service, action],
        crate::bridges::CallOptions {
            timeout: std::time::Duration::from_secs(AUTH_BRIDGE_TIMEOUT_SECS),
            stdin: stdin_payload.map(str::as_bytes),
        },
    )
    .await
    .map_err(map_auth_launch_error)?;

    // La salida puede llevar credenciales: se registra solo redactada.
    tracing::info!(
        "Auth subprocess execution finished (output redacted): {}",
        redact_auth_payload(&raw.stdout)
    );
    if !raw.stderr.is_empty() {
        tracing::warn!(
            "Auth stderr (redacted): {}",
            redact_auth_payload(&raw.stderr)
        );
    }

    parse_auth_bridge_output(
        service,
        &raw.stdout,
        &raw.stderr,
        raw.exit_ok(),
        raw.exit_code(),
    )
}

/// Traduce el error de lanzamiento del cliente a los mensajes históricos de auth.
fn map_auth_launch_error(error: crate::bridges::BridgeError) -> String {
    use crate::bridges::BridgeError;
    match error {
        BridgeError::Timeout { timeout, .. } => format!(
            "Authentication bridge timed out after {} seconds",
            timeout.as_secs()
        ),
        BridgeError::Spawn { source, .. } => {
            format!("Failed to spawn Python auth_bridge subprocess: {}", source)
        }
        BridgeError::StdinTimeout { .. } => {
            "Timed out writing credentials to auth_bridge stdin".to_string()
        }
        BridgeError::StdinWrite { source, .. } => format!(
            "Failed to write credentials payload to auth_bridge stdin: {}",
            source
        ),
        BridgeError::Wait { source, .. } => format!("Failed to wait for auth_bridge: {}", source),
        other => other.to_string(),
    }
}

/// Convierte la salida de `auth_bridge.py` en `AuthResult`.
///
/// `json_response` cierra con código 1 en cuanto `success` es false, de modo que
/// el payload JSON que explica el fallo ya está escrito en stdout cuando el
/// proceso termina. Se deserializa siempre que exista: descartarlo obligaba a
/// inventar un error genérico y perdía el mensaje real ("Abre esta URL para
/// conectar Tidal: …", credenciales ausentes…). Cubierto por
/// `tests/auth_bridge_json_error_preserved_test.rs`.
pub fn parse_auth_bridge_output(
    service: &str,
    stdout: &str,
    stderr: &str,
    exit_ok: bool,
    exit_code: Option<i32>,
) -> Result<AuthResult, String> {
    let redacted_stdout = redact_auth_payload(stdout);
    // El stderr acaba dentro de errores que llegan a la UI y al log.
    let stderr = redact_auth_payload(stderr);

    if stdout.trim().is_empty() {
        let err_detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            format!("Python exited with code {:?}", exit_code)
        };
        return Err(format!(
            "Auth bridge error for service '{}': {}",
            service, err_detail
        ));
    }

    // Parse JSON result - extract JSON from output (may have debug lines before it)
    // The auth result JSON always starts with {"success" - find that marker
    let json_str = stdout.trim();
    let json_result = if let Some(start) = json_str.find(r#"{"success""#) {
        // Extract from {"success" to the end
        let potential_json = &json_str[start..];
        serde_json::from_str::<AuthResult>(potential_json)
    } else {
        // Fallback: try parsing the whole string
        serde_json::from_str::<AuthResult>(json_str)
    };

    match json_result {
        Ok(mut result) => {
            result.error = result.error.map(|error| redact_auth_payload(&error));
            if !exit_ok && result.error.is_none() {
                result.error = Some(if stderr.trim().is_empty() {
                    format!("Python exited with code {:?}", exit_code)
                } else {
                    stderr.trim().to_string()
                });
            }
            Ok(result)
        }
        Err(e) if !exit_ok => {
            let err_detail = if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else {
                format!("Python exited with code {:?}", exit_code)
            };
            Err(format!(
                "Auth bridge error for service '{}': {} (unparsable output: {})",
                service, err_detail, e
            ))
        }
        Err(e) => Err(format!(
            "Failed to parse auth result: {} (raw output: {})",
            e, redacted_stdout
        )),
    }
}

/// Start auth flow for a service (spawns Python subprocess)
#[tauri::command]
pub async fn start_auth(service: String, action: String) -> Result<AuthResult, String> {
    run_auth_bridge_subprocess(&service, &action, None).await
}

/// Refresh Spotify session access token using sp_dc cookie securely transmitted via stdin (SEC-022)
#[tauri::command]
pub async fn refresh_spotify_session(sp_dc: String) -> Result<AuthResult, String> {
    if sp_dc.trim().is_empty() {
        return Err("sp_dc cookie cannot be empty".to_string());
    }

    let payload = serde_json::json!({
        "sp_dc": sp_dc.trim()
    })
    .to_string();

    run_auth_bridge_subprocess("spotify", "refresh", Some(&payload)).await
}

/// Get auth status for a service
#[tauri::command]
pub async fn get_auth_status(service: String) -> Result<AuthResult, String> {
    start_auth(service, "status".to_string()).await
}

/// Logout from a service.
///
/// Multi-cuenta: `account_id` selecciona QUÉ cuenta se cierra sesión. `None`
/// conserva el contrato histórico ("la cuenta activa del servicio"). Ninguna
/// rama borra la fila: solo `remove_account` elimina cuentas y sus datos CASCADE.
///
/// Limitación conocida del puente: `scripts/auth_bridge.py` guarda UN solo
/// archivo de sesión POR SERVICIO (p.ej. `scripts/services/tidal_auth.py`), así
/// que el logout del puente solo se ejecuta cuando no queda ninguna otra cuenta
/// del servicio en BD. Con cuentas coexistentes se limpian las credenciales de la
/// fila afectada y el archivo compartido se deja intacto.
#[tauri::command]
pub async fn logout_service(
    service: String,
    account_id: Option<i64>,
    state: State<'_, AppState>,
) -> Result<AuthResult, String> {
    // Resolve the row to act on: explicit account_id (validated to belong to this
    // service) or the active one.
    let service_id: i64 =
        sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = LOWER(?)")
            .bind(&service)
            .fetch_one(&state.db)
            .await
            .map_err(|e| format!("Failed to find {} service: {}", service, e))?;

    let target_id: Option<i64> = match account_id {
        Some(aid) => {
            let owned: Option<i64> =
                sqlx::query_scalar("SELECT id FROM accounts WHERE id = ? AND service_id = ?")
                    .bind(aid)
                    .bind(service_id)
                    .fetch_optional(&state.db)
                    .await
                    .map_err(|e| format!("Failed to resolve account: {}", e))?;
            Some(owned.ok_or_else(|| {
                format!("Account {} does not belong to the {} service", aid, service)
            })?)
        }
        None => sqlx::query_scalar(
            r#"SELECT id FROM accounts
               WHERE service_id = ? AND is_active = 1
               ORDER BY id DESC LIMIT 1"#,
        )
        .bind(service_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| format!("Failed to resolve active account: {}", e))?,
    };

    // "Desconectar" NO borra la cuenta: limpia las credenciales/flags de ESA
    // fila y conserva la fila con su biblioteca y sus playlists (eliminar la fila
    // dispara CASCADE sobre library_entries/playlists y es una acción separada,
    // `remove_account`). Antes, la rama spotify borraba TODAS las filas del
    // servicio y las demás solo llamaban al puente, dejando la fila con unas
    // credenciales que el puente ya había invalidado.
    let Some(target_id) = target_id else {
        // Retained library rows do not keep a bridge session alive. Only
        // credentialed accounts can still use the shared provider session.
        let row_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ? AND credentials_json IS NOT NULL AND IFNULL(credentials_invalid, 0) = 0")
                .bind(service_id)
                .fetch_one(&state.db)
                .await
                .map_err(|e| format!("Failed to count {} accounts: {}", service, e))?;
        if row_count > 0 {
            return Ok(AuthResult {
                success: true,
                data: Some(serde_json::json!({
                    "account_id": null,
                    "remaining_accounts": row_count,
                    "bridge_logout_skipped": true,
                })),
                error: None,
            });
        }
        if service.eq_ignore_ascii_case("spotify") {
            return Ok(AuthResult {
                success: true,
                data: Some(serde_json::json!({ "account_id": null, "remaining_accounts": 0 })),
                error: None,
            });
        }
        return bridge_logout(&service).await;
    };

    // Clearing credentials, deactivating this row, stopping its downloads and
    // handing over the active slot (if a viable sister exists) happen in ONE
    // transaction. The work lives in `perform_logout_account` so this legacy
    // entry point and `logout_account` (issue #91) cannot diverge. With no
    // credentialed successor, the service has zero active accounts after logout.
    //
    // Cerrar sesión borra también el perfil cifrado del webview (issue #86,
    // ADR-0007 decisión 9): archivo y fila, conservando la cuenta y su
    // biblioteca. Sin perfil no hay webview que reutilizar y la reautenticación
    // abre uno nuevo.
    let summary = crate::commands::accounts::perform_logout_account(&state.db, target_id).await?;
    let remaining = summary.remaining_accounts;
    let successor = summary.new_active_account_id;

    crate::commands::emit_auth_state_updated_for_account(
        &service,
        "logout",
        Some(summary.account_id),
        None,
    );

    if remaining > 0 {
        // At least one other authenticated account can still use the shared
        // bridge session. Retained but disconnected library rows do not count.
        return Ok(AuthResult {
            success: true,
            data: Some(serde_json::json!({
                "account_id": target_id,
                "remaining_accounts": remaining,
                "new_active_account_id": successor,
                "bridge_logout_skipped": true,
            })),
            error: None,
        });
    }

    if service.eq_ignore_ascii_case("spotify") {
        tracing::info!("Spotify native logout: credentials cleared, no bridge session to drop");

        return Ok(AuthResult {
            success: true,
            data: Some(serde_json::json!({
                "account_id": target_id,
                "remaining_accounts": remaining,
            })),
            error: None,
        });
    }

    let res = bridge_logout(&service).await;
    if let Ok(ref r) = res {
        if r.success {
            crate::commands::emit_auth_state_updated_for_account(
                &service,
                "logout_bridge",
                Some(target_id),
                None,
            );
        }
    }
    res
}

/// Drop the bridge session file of a service.
///
/// Only safe when no other account has usable stored credentials: the bridge
/// keeps ONE session per service (`scripts/auth_bridge.py`). Retained library
/// rows without credentials do not need that session.
async fn bridge_logout(service: &str) -> Result<AuthResult, String> {
    start_auth(service.to_string(), "logout".to_string()).await
}

/// Cached secrets may only supplement a bridge response for the SAME Qobuz user.
/// An absent username is not evidence of identity, even when just one row exists.
fn qobuz_cache_matches_login(bridge_username: Option<&str>, cached_username: Option<&str>) -> bool {
    bridge_username
        .is_some_and(|name| cached_username.is_some_and(|cached| cached.eq_ignore_ascii_case(name)))
}

/// Validate that a Qobuz auth token is usable (defensive filter against storage artifacts).
pub fn is_viable_qobuz_token_auth(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() || t == "browser_cookies" || t == "null" || t == "undefined" {
        return false;
    }
    if t.starts_with('{') || t.starts_with('[') || t.starts_with("eyJ") {
        return false;
    }
    if t.len() < 16 {
        return false;
    }
    !t.chars().any(|c| c.is_whitespace())
}

/// Check whether a service has one retained row. This alone does not prove
/// the bridge login belongs to that row: callers must compare identities before
/// inheriting authentication secrets.
pub async fn service_has_exactly_one_account(db: &sqlx::SqlitePool, service_name: &str) -> bool {
    let count: Option<i64> = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts a JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = LOWER(?)",
    )
    .bind(service_name)
    .fetch_one(db)
    .await
    .ok();

    count == Some(1)
}

/// Load Qobuz fallback auth data from the canonical encrypted SQLite database (AES-256-GCM).
/// Returns (token, username/email, password) when available from an existing active account.
///
/// Returns data only for a single active row; login callers must also check
/// that the bridge's authenticated username agrees before reusing secrets.
pub async fn load_qobuz_db_fallback_auth(
    db: &sqlx::SqlitePool,
) -> (Option<String>, Option<String>, Option<String>) {
    if !service_has_exactly_one_account(db, "qobuz").await {
        return (None, None, None);
    }

    let row: Option<(String,)> = sqlx::query_as(
        "SELECT a.credentials_json FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = 'qobuz' AND a.is_active = 1
         ORDER BY a.id DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten();

    let enc_json = match row {
        Some((enc,)) => enc,
        None => return (None, None, None),
    };

    let decrypted = match crate::crypto::decrypt(&enc_json) {
        Ok(d) => d,
        Err(_) => return (None, None, None),
    };

    let parsed: serde_json::Value = match serde_json::from_str(&decrypted) {
        Ok(v) => v,
        Err(_) => return (None, None, None),
    };

    let token = parsed
        .get("user_auth_token")
        .or_else(|| parsed.get("auth_token"))
        .or_else(|| parsed.get("access_token"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| is_viable_qobuz_token_auth(s));

    let username = parsed
        .get("username")
        .or_else(|| parsed.get("email"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| is_plausible_qobuz_credential_value(s));

    let password = parsed
        .get("password")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| is_plausible_qobuz_credential_value(s));

    (token, username, password)
}

/// Extrae el email definitivo del login. La respuesta original prevalece;
/// Qobuz puede inyectar en el payload cifrado un `username` validado como email.
pub fn login_email(
    data: &serde_json::Value,
    credentials_payload: &serde_json::Value,
) -> Option<String> {
    data.get("email")
        .and_then(|v| v.as_str())
        .or_else(|| credentials_payload.get("email").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
}

/// Nombre visible de una cuenta, garantizando que jamás sea un identificador
/// opaco ni un artefacto del puente.
///
/// El login guardaba `display_name.or(user_id)`: cuando el proveedor no daba
/// nombre, la cuenta quedaba bautizada con su id numérico o con el marcador
/// `browser_session` del puente Qobuz. Eso se mostraba en la UI ("Conectado como
/// 123456789"), volvía indistinguibles dos cuentas de la misma persona y no
/// significaba nada para el usuario. La identidad real sigue intacta en
/// `external_user_id`; el nombre pasa a ser el genérico del servicio.
pub fn sanitize_visible_display_name(
    candidate: Option<&str>,
    fallback: Option<&str>,
    generic: impl FnOnce() -> String,
) -> String {
    let usable = |value: &str| -> Option<String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Marcador del puente Qobuz para "no se pudo descubrir el usuario".
        if trimmed.eq_ignore_ascii_case("browser_session") {
            return None;
        }
        // Un id puramente numico o hexadecimal no es un nombre que nadie haya
        // escrito: es la identidad del proveedor.
        if is_opaque_identifier(trimmed) {
            return None;
        }
        if trimmed.len() > 128 {
            return None;
        }
        Some(trimmed.to_string())
    };

    candidate
        .and_then(usable)
        .or_else(|| fallback.and_then(usable))
        .unwrap_or_else(generic)
}

/// Nombre visible para una cuenta de Spotify.
///
/// El login PKCE resolvía el nombre como `profile["display_name"].or(profile
/// ["id"])`: como Spotify solo devuelve `display_name` cuando el usuario lo
/// escribió a mano, para el resto la cuenta quedaba bautizada con el id. Ese id
/// es base62 de 22 caracteres, mezcla de mayúsculas, minúsculas y dígitos, así
/// que `is_opaque_identifier` no lo detecta (ni todo-dígitos ni todo-hex), y la
/// UI acababa mostrando "Conectado como smedja...".
pub fn spotify_visible_display_name(candidate: Option<&str>, provider_id: Option<&str>) -> String {
    // El id ya viaja en `external_user_id`: solo hace falta descartarlo aquí.
    let provider_id = provider_id.map(str::trim).filter(|s| !s.is_empty());
    let candidate = candidate.filter(|name| {
        let trimmed = name.trim();
        // El id real del proveedor, servido como nombre.
        provider_id.map(|id| trimmed != id).unwrap_or(true) &&
        // Un id base62 de la longitud canónica, con o sin id en el perfil.
        !(trimmed.len() == 22 && trimmed.bytes().all(|c| c.is_ascii_alphanumeric()))
    });
    sanitize_visible_display_name(candidate, None, || "Spotify User".to_string())
}

/// Un valor es identificador opaco si es todo dígitos, o todo hexadecimal (con
/// separadores), o un UUID: formas que ningún usuario reconoce como nombre.
fn is_opaque_identifier(value: &str) -> bool {
    let compact: String = value.chars().filter(|c| *c != '-').collect();
    if compact.is_empty() {
        return true;
    }
    if value.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // UUID v4 / ids hex del proveedor (p.ej. ids de Spotify o Tidal).
    let uuid_shape = value.len() == 36
        && value.chars().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    if uuid_shape {
        return true;
    }
    compact.chars().all(|c| c.is_ascii_hexdigit()) && compact.len() >= 16
}

/// Propaga el `username` capturado por el puente Qobuz a `email` SOLO si es un
/// email plausible.
///
/// El formulario de Qobuz pide un email, pero el valor capturado puede ser otra
/// cosa: un nombre de usuario sin dominio, un error de consola pegado en el
/// input, o un artefacto del navegador. Tratarlos como email corrompería la
/// identidad de la cuenta (`UNIQUE(service_id, email)` haría fallar el login de
/// una segunda cuenta, o fusionaría en una sola fila dos usuarios distintos),
/// así que aquí se exige forma de email real y se rechaza cualquier valor que ya
/// sabemos que no es una credencial. Devuelve el email normalizado.
///
/// No se aplica a Tidal ni Deezer: sus puentes devuelven identidad propia y no
/// hay motivo para reinterpretar su `username` como email.
pub fn qobuz_plausible_email(username: Option<&str>) -> Option<String> {
    let raw = username?.trim();
    if raw.len() > 254 || !is_plausible_qobuz_credential_value(raw) {
        return None;
    }

    let (local, domain) = raw.split_once('@')?;
    if local.is_empty() || domain.is_empty() {
        return None;
    }
    if local.chars().any(|c| c.is_whitespace()) || domain.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    // El dominio necesita al menos una etiqueta con un punto: "user@localhost"
    // o "user@qobuz" no son direcciones entregables y no sirven como identidad.
    if !domain.contains('.') {
        return None;
    }
    if domain.split('.').any(|label| label.is_empty()) {
        return None;
    }
    // Cada etiqueta del dominio empieza y acaba en alfanumérico:
    // "user@-mail.com" o "user@mail-.com" no son dominios reales.
    if domain.split('.').any(|label| {
        !label.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !label.ends_with(|c: char| c.is_ascii_alphanumeric())
    }) {
        return None;
    }
    if !domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }

    Some(raw.to_lowercase())
}

/// S186: Reject console-error artifacts that were captured as credential values.
/// Forensics (syncify-dev.log:283332): the string `[Error] [Tauri] Command
/// "sync_service" failed: – "RequiresAuth: …"` was entered into the Qobuz web login
/// form's password field; the browser bridge saved it as the account password,
/// producing credentials that can never auto-login and poisoning every later
/// reconnect through the cache fallback. Real passwords never look like console
/// output; these patterns are safe to reject at both capture and save time.
pub fn is_plausible_qobuz_credential_value(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() || v.len() > 128 {
        return false;
    }
    if v.starts_with('[') {
        return false;
    }
    if v.contains("invokeCommand") || v.contains("failed:") || v.contains(r#"Command ""#) {
        return false;
    }
    true
}

/// S185: Read tidal.token_expiry (epoch seconds) from the encrypted SQLite database if available.
///
/// Multi-account: only when Tidal has exactly one row (see
/// [`service_has_exactly_one_account`]); with two or more rows the expiry would
/// belong to another user's session.
pub async fn load_tidal_db_cached_token_expiry(db: &sqlx::SqlitePool) -> Option<f64> {
    if !service_has_exactly_one_account(db, "tidal").await {
        return None;
    }

    let row: Option<(String,)> = sqlx::query_as(
        "SELECT a.credentials_json FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = 'tidal' AND a.is_active = 1
         ORDER BY a.id DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten();

    let (enc,) = row?;
    let decrypted = crate::crypto::decrypt(&enc).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&decrypted).ok()?;
    parsed.get("token_expiry").and_then(|v| v.as_f64())
}

/// S185: Ensure saved Tidal credentials always carry an expiry timestamp.
///
/// Without one, TidalGuiCredentials::is_expired() treats every freshly-logged-in
/// account as immediately expired (it has a refresh_token), forcing a network OAuth
/// refresh on the very first download. When that round-trip hit a transport error
/// the account used to be permanently invalidated — the "login ok → RequiresAuth
/// anyway" loop. Injects the real cached expiry when available; otherwise falls back
/// to a conservative +1h so a fresh login stays usable without ever trusting an
/// already-dead token. An expiry already present in the payload is preserved.
pub fn inject_tidal_expiry(
    credentials_payload: &mut serde_json::Value,
    cached_token_expiry: Option<f64>,
) {
    // FIX 2026-08-25: 1 h fabricaba expiraciones falsas cuando el caché de
    // Python no se podía leer → ciclos de re-auth percibidos. Tidal emite
    // tokens de días; 4 h es un piso conservador honesto hasta el próximo
    // refresh proactivo.
    const CONSERVATIVE_TIDAL_EXPIRY_SECS: f64 = 14400.0;

    if credentials_payload
        .get("token_expiry")
        .and_then(|v| v.as_f64())
        .is_some()
        || credentials_payload
            .get("expires_at")
            .and_then(|v| v.as_f64())
            .is_some()
    {
        return; // payload already carries an expiry — preserve it untouched
    }

    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();

    let expiry = match cached_token_expiry {
        Some(exp) if exp > now_secs => exp,
        _ => now_secs + CONSERVATIVE_TIDAL_EXPIRY_SECS,
    };
    let expires_in = (expiry - now_secs).max(0.0);

    if let Some(obj) = credentials_payload.as_object_mut() {
        obj.insert("token_expiry".to_string(), serde_json::Value::from(expiry));
        obj.insert("expires_at".to_string(), serde_json::Value::from(expiry));
        obj.insert(
            "expires_in".to_string(),
            serde_json::Value::from(expires_in),
        );
    }
}

/// Start auth flow and save credentials to database
/// This is the main command for UI-driven authentication
#[tauri::command]
pub async fn start_auth_and_save(
    service: String,
    state: State<'_, AppState>,
) -> Result<AuthResult, String> {
    tracing::info!("start_auth_and_save: {}", service);

    // FIX 2026-08-25: el rechazo temprano quedó obsoleto — el brazo
    // "apple_music" del motor unificado ahora delega al importador de
    // biblioteca (captura ISRC). Conectar vuelve a tener sentido; si faltan
    // tokens al sincronizar, el sync lo reporta con RequiresAuth.

    // Step 1: Run auth flow via Python bridge
    let auth_result = start_auth(service.clone(), "login".to_string()).await?;

    if !auth_result.success {
        return Ok(auth_result);
    }

    // Step 2: Extract user info from auth result
    let data = auth_result
        .data
        .as_ref()
        .ok_or("Auth succeeded but returned no data")?
        .clone();

    save_auth_result(&service, data, &state.db).await
}

/// Camino existente de guardado de un login (issue #84).
///
/// Todo lo que `start_auth_and_save` hacía DESPUÉS de obtener el payload del
/// proveedor — merge de fallback Qobuz, expiry de Tidal, cifrado, upsert por
/// identidad, re-encola de descargas y evento — vive aquí y es el destino
/// único del artefacto capturado en el webview (`commands/account_login.rs`):
/// el login dentro de la app no duplica ninguna de estas decisiones, solo
/// produce el mismo payload que el puente. `service` es el nombre canónico
/// del servicio en la tabla `services`; `data` es el JSON que el puente
/// habría devuelto en `AuthResult.data`.
pub async fn save_auth_result(
    service: &str,
    data: serde_json::Value,
    db: &sqlx::SqlitePool,
) -> Result<AuthResult, String> {
    save_auth_result_for(service, data, db, None).await
}

/// [`save_auth_result`] para «reconectar esta cuenta»: con `target_account_id`
/// las credenciales solo pueden ir a esa fila.
pub async fn save_auth_result_for(
    service: &str,
    data: serde_json::Value,
    db: &sqlx::SqlitePool,
    target_account_id: Option<i64>,
) -> Result<AuthResult, String> {
    session_verdict::user_check(save_auth_result_inner(
        service,
        data,
        db,
        &crate::commands::account_subscription_refresh::ProductionSubscriptionReader,
        target_account_id,
    ))
    .await
}

/// [`save_auth_result`] con el lector de suscripción inyectado (#444).
pub async fn save_auth_result_with(
    service: &str,
    data: serde_json::Value,
    db: &sqlx::SqlitePool,
    subscription_reader: &dyn crate::commands::account_subscription_refresh::SubscriptionReader,
) -> Result<AuthResult, String> {
    session_verdict::user_check(save_auth_result_inner(
        service,
        data,
        db,
        subscription_reader,
        None,
    ))
    .await
}

/// ¿La comprobación dice que la cuenta recién guardada no sirve? Devuelve el
/// motivo para la persona y deja la cuenta marcada.
async fn account_refusal(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: i64,
    error: &str,
) -> Option<String> {
    let blocked = session_verdict::is_blocked_response(error);
    if !blocked && !session_verdict::mentions_unauthorized(error) {
        return None;
    }
    let verdict = if blocked {
        session_verdict::mark_blocked(db, account_id).await;
        session_verdict::Verdict::Blocked
    } else {
        session_verdict::probe_account(db, service, account_id).await
    };
    if verdict == session_verdict::Verdict::Expired {
        session_verdict::mark_rejected(db, account_id).await;
    }
    let name = if service.eq_ignore_ascii_case("tidal") {
        "Tidal"
    } else {
        "Qobuz"
    };
    match verdict {
        session_verdict::Verdict::Blocked => Some(format!(
            "{name} blocked this account. Contact {name} support; reconnecting will not fix it."
        )),
        session_verdict::Verdict::Expired => Some(format!(
            "{name} rejected this session. Sign in to {name} again."
        )),
        _ => None,
    }
}

/// ¿Las credenciales traen con qué preguntar al proveedor?
fn has_provider_token(service: &str, credentials: &serde_json::Value) -> bool {
    let present = |key: &str| {
        credentials[key]
            .as_str()
            .is_some_and(|value| !value.trim().is_empty())
    };
    if service.eq_ignore_ascii_case("tidal") {
        present("access_token") && (present("user_id") || credentials["user_id"].as_i64().is_some())
    } else {
        ["user_auth_token", "auth_token", "access_token"]
            .into_iter()
            .any(present)
    }
}

fn still_blocked_message(service: &str) -> String {
    let name = if service.eq_ignore_ascii_case("tidal") {
        "Tidal"
    } else {
        "Qobuz"
    };
    format!(
        "Syncify could not check whether {name} lifted the block, so the account stays blocked. \
         You can try again."
    )
}

async fn save_auth_result_inner(
    service: &str,
    data: serde_json::Value,
    db: &sqlx::SqlitePool,
    subscription_reader: &dyn crate::commands::account_subscription_refresh::SubscriptionReader,
    target_account_id: Option<i64>,
) -> Result<AuthResult, String> {
    let has_session =
        service.eq_ignore_ascii_case("qobuz") || service.eq_ignore_ascii_case("tidal");
    // Hasta comprobar la cuenta, la cola no usa el servicio.
    let _verifying = has_session.then(|| session_verdict::hold(service));
    let mut credentials_payload = data.clone();

    if service.eq_ignore_ascii_case("qobuz") {
        let (cache_token, cache_username, cache_password) = load_qobuz_db_fallback_auth(db).await;
        // A single existing row is not proof of identity. Never attach its
        // token or password to a newly authenticated bridge username.
        let bridge_username = data
            .get("username")
            .or_else(|| data.get("email"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let same_identity = qobuz_cache_matches_login(bridge_username, cache_username.as_deref());
        let cache_token = if same_identity { cache_token } else { None };
        let cache_password = if same_identity { cache_password } else { None };
        let cache_username = if same_identity { cache_username } else { None };

        let token = data
            .get("user_auth_token")
            .or_else(|| data.get("auth_token"))
            .or_else(|| data.get("access_token"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| is_viable_qobuz_token_auth(s))
            .or(cache_token);

        let username = data
            .get("username")
            .or_else(|| data.get("email"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .filter(|s| is_plausible_qobuz_credential_value(s))
            .or(cache_username);

        let password = data
            .get("password")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .filter(|s| is_plausible_qobuz_credential_value(s))
            .or(cache_password);

        if let Some(obj) = credentials_payload.as_object_mut() {
            if let Some(t) = &token {
                obj.insert(
                    "user_auth_token".to_string(),
                    serde_json::Value::String(t.clone()),
                );
                obj.insert(
                    "auth_token".to_string(),
                    serde_json::Value::String(t.clone()),
                );
            }
            if let Some(u) = &username {
                obj.insert("username".to_string(), serde_json::Value::String(u.clone()));
            }
            if let Some(p) = &password {
                obj.insert("password".to_string(), serde_json::Value::String(p.clone()));
            }
        }

        let has_env_fallback = std::env::var("QOBUZ_PASSWORD").is_ok()
            && (std::env::var("QOBUZ_USERNAME").is_ok() || std::env::var("QOBUZ_EMAIL").is_ok());

        if token.is_none() && (username.is_none() || password.is_none()) && !has_env_fallback {
            return Ok(AuthResult {
                success: false,
                data: None,
                error: Some(
                    "Qobuz reconnect completed in browser but did not provide API token or fallback credentials. Please login manually in the Qobuz form (without auto-skip), or configure QOBUZ_USERNAME/QOBUZ_EMAIL + QOBUZ_PASSWORD.".to_string(),
                ),
            });
        }

        // El puente Qobuz captura el `username` del formulario (el usuario escribe
        // su email ahí) pero NO lo devuelve como `email`, así que la cuenta se
        // guardaba sin email y solo con el id numérico del proveedor. Propagar a
        // email SOLO lo que sea un email plausible: el valor pudo venir de un
        // input con nombre de usuario, de un error de consola capturado o de un
        // artefacto, y un "email" falso haría deduplicar (o dividir) cuentas de
        // forma errónea. Sin email, la identidad deduplicada sigue siendo
        // `external_user_id` (el id opaco), que jamás se muestra.
        if let Some(email_candidate) = qobuz_plausible_email(username.as_deref()) {
            if let Some(obj) = credentials_payload.as_object_mut() {
                obj.insert(
                    "email".to_string(),
                    serde_json::Value::String(email_candidate),
                );
            }
        }
    }

    // Only a credential-backed `user/login` response can establish Qobuz
    // entitlement. Browser-token-only sessions remain unknown; a token is not
    // evidence of either a subscription or its absence. Do not probe per track.
    let qobuz_entitlement: Option<bool> = if service.eq_ignore_ascii_case("qobuz") {
        // The browser bridge reports a session, not a validated `user/login`
        // response. Never infer entitlement from arbitrary bridge JSON (even if
        // it happens to contain a `credential` key).
        let username = credentials_payload.get("username").and_then(|v| v.as_str());
        let password = credentials_payload.get("password").and_then(|v| v.as_str());
        match (username, password) {
            (Some(user), Some(pass)) if !user.trim().is_empty() && !pass.trim().is_empty() => {
                let client = crate::services::qobuz::QobuzClient::new(
                    crate::services::qobuz::get_qobuz_app_id(),
                    crate::services::qobuz::get_qobuz_app_secret(),
                );
                // Only this successful, credential-backed login supplies evidence.
                // A failed login does not demote a previously known entitlement.
                session_verdict::bounded(client.login_with_streaming_entitlement(user, pass))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|(_, entitlement)| entitlement)
            }
            _ => None,
        }
    } else {
        None
    };

    // S185: Tidal device-flow payload arrives without expiry fields; inject the
    // real cached token_expiry (or a conservative fallback) so the first download
    // after login does not force an immediate OAuth refresh that could fail
    // transiently.
    if service.eq_ignore_ascii_case("tidal") {
        let cached_expiry = load_tidal_db_cached_token_expiry(db).await;
        inject_tidal_expiry(&mut credentials_payload, cached_expiry);
    }

    // Extract common fields (services return slightly different shapes)
    let display_name = data
        .get("display_name")
        .or_else(|| data.get("user"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    // `credentials_payload` puede haber recibido el email propagado desde el
    // `username` (paso Qobuz), así que la extracción definitiva mira también ahí.
    let email = login_email(&data, &credentials_payload);

    let user_id = data.get("user_id").and_then(|v| {
        v.as_str()
            .map(|s| s.to_string())
            .or_else(|| v.as_i64().map(|n| n.to_string()))
    });

    // The Qobuz bridge sometimes reports the literal "browser_session" when
    // it could not discover a real user id. That is a shared placeholder, NOT
    // an identity: treating it as external_user_id would upsert every Qobuz
    // login into the same row, even when the captured usernames differ.
    let external_user_id = login_external_user_id(service, &data, user_id.as_deref());

    // Provider identity beyond the bridge payload (SoundCloud username, Tidal
    // profile, Deezer user data, Qobuz `user/get`). Best effort: a provider
    // hiccup must never fail a login that already succeeded, and the automatic
    // identity refresh retries later.
    let lookup = session_verdict::bounded(crate::commands::accounts::resolve_provider_identity(
        service,
        &credentials_payload,
    ))
    .await
    .unwrap_or_else(|_| Err("the identity lookup timed out".to_string()));
    let provider_identity = match lookup {
        Ok(identity) => identity,
        Err(err) => {
            tracing::debug!("{} identity lookup unavailable: {}", service, err);
            Default::default()
        }
    };
    let email = email.or(provider_identity.email);
    let display_name = display_name.or(provider_identity.display_name);
    let external_user_id = if service.eq_ignore_ascii_case("soundcloud") {
        Some(set_soundcloud_user_id(
            &mut credentials_payload,
            external_user_id.or(provider_identity.external_user_id),
        )?)
    } else {
        external_user_id
    };

    // Step 3: Look up service ID
    let service_row: Option<(i64,)> = sqlx::query_as("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

    let service_id = service_row
        .ok_or_else(|| format!("Unknown service: {}", service))?
        .0;

    // Step 4: Encrypt credentials
    let credentials_json = credentials_payload.to_string();
    let encrypted = crate::crypto::encrypt(&credentials_json)?;

    // Step 5: Upsert account — resolve by identity (email and/or external_user_id)
    // and keep every other row of the service so its CASCADE-linked library data
    // survives a re-login or a second account of the same service.
    //
    // El nombre visible NUNCA es un identificador opaco: `user_id` es la
    // identidad deduplicada (`external_user_id`), y pintarlo en la UI hace
    // indistinguibles dos cuentas de la misma persona y expone un id que no
    // significa nada para el usuario. `login_external_user_id` ya rechaza el
    // marcador "browser_session", pero un id numérico real del proveedor seguía
    // llegando aquí como fallback. Sin nombre usable se usa el genérico del
    // servicio; la identidad real sigue viajando en `external_user_id`.
    let final_display_name = sanitize_visible_display_name(display_name.as_deref(), None, || {
        format!("{} User", service)
    });

    let resolved = upsert_account(
        db,
        AccountLogin {
            service_id,
            display_name: &final_display_name,
            email: email.as_deref(),
            external_user_id: external_user_id.as_deref(),
            encrypted_credentials: &encrypted,
            streaming_entitled: if service.eq_ignore_ascii_case("qobuz") {
                qobuz_entitlement
            } else {
                None
            },
            target_account_id,
        },
        has_session,
    )
    .await?;
    let account_id = resolved.account_id;

    tracing::info!(
        "Saved {} account: {} (account_id={}, outcome={})",
        service,
        final_display_name,
        account_id,
        resolved.outcome()
    );

    // #444: reautenticar refresca la suscripción de la cuenta guardada, sin
    // esperar al intervalo del sync (ADR-0007 decisión 8). Va antes del
    // re-encolado para que una cuenta que el proveedor da por caducada ya no
    // reciba las descargas que se re-encolan. Esa lectura es además la
    // comprobación de la cuenta: nada se da por reconectado sin ella.
    // La cuenta recién guardada sigue retenida; si venía bloqueada, se nota.
    let was_blocked: bool = has_session
        && (session_verdict::has_unsaved_block(account_id)
            || sqlx::query_scalar(
                "SELECT IFNULL(invalid_reason, '') = ? FROM accounts WHERE id = ?",
            )
            .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
            .bind(account_id)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Could not read the account state: {e}"))?);
    if has_session {
        session_verdict::forget_refusal(db, service, account_id).await;
    }
    let reading = session_verdict::bounded(
        crate::commands::account_subscription_refresh::refresh_account_subscription(
            db,
            account_id,
            crate::commands::account_subscription_refresh::RefreshTrigger::Reauth,
            subscription_reader,
            chrono::Utc::now(),
        ),
    )
    .await
    .unwrap_or_else(|_| Err("The account check timed out".to_string()));
    let check_error = match reading {
        Ok(crate::commands::account_subscription_refresh::SubscriptionRefresh::Unavailable(
            error,
        ))
        | Err(error) => {
            tracing::warn!(account_id, "account check after login failed: {error}");
            Some(error)
        }
        Ok(_) => None,
    };
    if has_session {
        let failed = |error: String| {
            Ok(AuthResult {
                success: false,
                data: None,
                error: Some(error),
            })
        };
        let refusal = match check_error.as_deref() {
            Some(error) => account_refusal(db, service, account_id, error).await,
            None => None,
        };
        // Sin una respuesta del proveedor con su token, la cuenta no se da por
        // comprobada.
        let unchecked = check_error.is_some() || !has_provider_token(service, &credentials_payload);
        if was_blocked && unchecked {
            // Un bloqueo solo lo levanta una comprobación con éxito, pedida
            // por la persona: nada se reintenta solo.
            return match refusal {
                Some(refusal) if refusal.contains("blocked") => failed(refusal),
                _ => failed(still_blocked_message(service)),
            };
        }
        if let Some(refusal) = refusal {
            return failed(refusal);
        }
        if unchecked {
            session_verdict::retry_check(db, service, account_id);
        } else {
            session_verdict::release_checked(db, account_id)
                .await
                .map_err(|e| format!("Could not save the account state: {e}"))?;
        }
    }
    let checked = check_error.is_none()
        && (!has_session || has_provider_token(service, &credentials_payload))
        && !session_verdict::is_provider_blocked(db, service).await;

    // Re-queue de descargas: por SERVICIO, no por cuenta — download_queue no
    // tiene dimensión de cuenta en esta iteración, así que las descargas
    // pendientes de otra cuenta del mismo servicio también vuelven a la cola.
    // Es correcto para el caso mayoritario (un 401 por servicio), pero un
    // re-login de la cuenta A puede re-encolar descargas que eran de la B.

    // Auto-retry downloads stuck in requires_auth / failed for this service
    // Sin comprobación correcta no se re-encola: las filas volverían a fallar.
    let re_queued = if checked {
        session_verdict::requeue_after_reconnect(db, service).await
    } else {
        0
    };

    if re_queued > 0 {
        tracing::info!(
            "[Auth] Automatically re-queued {} failed downloads for {}",
            re_queued,
            service
        );
    }

    crate::commands::emit_auth_state_updated(&service, "connected", Some(&final_display_name));

    // Return success with saved info
    let mut saved = serde_json::json!({
        "message": format!("Connected as {}", final_display_name),
        "display_name": final_display_name,
        "email": email,
        "user_id": external_user_id.as_deref().or(user_id.as_deref()),
        "requeued_downloads": re_queued,
    });
    merge_json_fields(&mut saved, resolved.outcome_fields());
    Ok(AuthResult {
        success: true,
        data: Some(saved),
        error: None,
    })
}

/// S185 + multi-cuenta: upsert de cuenta por IDENTIDAD, no pisacuentas.
///
/// Garantiza el invariante que la UI y el pipeline siguen esperando — exactamente
/// UNA cuenta activa por servicio, seleccionable con
/// `WHERE is_active = 1 ORDER BY id DESC LIMIT 1` — conservando TODAS las filas,
/// de modo que la biblioteca CASCADE de cada cuenta sobrevive a un re-login:
///
///   1. La fila destino se resuelve por identidad, no por fecha:
///      `LOWER(TRIM(email))` y/o `external_user_id`. Antes, un email que no
///      coincidía con ninguna fila tomaba la MÁS NUEVA del servicio y le
///      sobrescribía email y credenciales, destruyendo por CASCADE la biblioteca
///      de la cuenta anterior. Ahora, una identidad nueva (email o user_id) que
///      no casa con ninguna fila INSERTA una cuenta nueva.
///   2. Si email y user_id apuntan a filas DISTINTAS gana `user_match`: el user_id
///      es la identidad estable del proveedor y sobrevive a un cambio de email.
///      Además elimina por construcción el conflicto con el índice parcial
///      `idx_accounts_service_external_user`.
///   3. Sin ninguna identidad (login sin email ni user_id — deezer, soundcloud)
///      se conserva el comportamiento histórico: reutilizar la fila más nueva.
///   4. `ORDER BY id DESC LIMIT 1` en las dos consultas NO es cosmético: la
///      pasada de normalización de 0089 no puede fusionar parejas de email
///      case-variantes que una BD trajera ya, y ambas casan igual por
///      `LOWER(TRIM(email))`. Sin el ORDER BY, `fetch_optional` devolvería una
///      fila arbitraria y podría revivir la hermana equivocada.
///   5. La fila destino recibe credenciales limpias, `is_active = 1` y su
///      `external_user_id`. Si reescribir el email choca con
///      UNIQUE(service_id, email) (hermana case-variante) se reintenta SIN tocar
///      la columna email: la identidad ya casó case-insensitive.
///   6. Las hermanas SOLO se desactivan (`is_active = 0`). Ya no se les borran
///      `credentials_invalid`/`last_auth_error`: una cuenta desactivada
///      conserva su estado `requires_auth` histórico para cuando vuelva a
///      activarse.
///
/// Devuelve el `account_id` de la fila insertada o actualizada; quien necesite
/// saber si fue una reconexión o una cuenta nueva usa
/// [`upsert_service_account_resolved`].
pub async fn upsert_service_account(
    db: &sqlx::SqlitePool,
    service_id: i64,
    display_name: &str,
    email: Option<&str>,
    external_user_id: Option<&str>,
    encrypted_credentials: &str,
    streaming_entitled: Option<bool>,
) -> Result<i64, String> {
    upsert_service_account_resolved(
        db,
        service_id,
        display_name,
        email,
        external_user_id,
        encrypted_credentials,
        streaming_entitled,
    )
    .await
    .map(|resolved| resolved.account_id)
}

/// Guarda el id de SoundCloud como entero en las credenciales: favoritos,
/// sincronización y migración lo exigen. Sin id no se guarda nada.
fn set_soundcloud_user_id(
    credentials: &mut serde_json::Value,
    user_id: Option<String>,
) -> Result<String, String> {
    let id = user_id
        .and_then(|id| id.trim().parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or(
            "SoundCloud did not return your profile, so the account was not saved. \
             Try connecting again.",
        )?;
    credentials["user_id"] = serde_json::Value::from(id);
    Ok(id.to_string())
}

/// Por qué identidad casó un login con una cuenta ya guardada (ADR-0007,
/// decisiones 6 y 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountMatch {
    /// Mismo `external_user_id` del proveedor: la identidad estable.
    ExternalUserId,
    /// Mismo email normalizado (`LOWER(TRIM(email))`).
    Email,
    /// El login no trajo identidad y la única fila del servicio no podía ser
    /// de otra persona.
    NoIdentity,
    /// El usuario pidió reconectar esa cuenta concreta.
    SelectedAccount,
}

impl AccountMatch {
    pub fn as_str(self) -> &'static str {
        match self {
            AccountMatch::ExternalUserId => "external_user_id",
            AccountMatch::Email => "email",
            AccountMatch::NoIdentity => "no_identity",
            AccountMatch::SelectedAccount => "selected_account",
        }
    }
}

/// Resultado de guardar un login: la cuenta destino y, si ya existía, por qué
/// identidad se reconoció. `matched_by == None` es una cuenta nueva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountUpsert {
    pub account_id: i64,
    pub matched_by: Option<AccountMatch>,
    /// `false` si el proveedor no dijo de quién es el login.
    pub identified: bool,
}

impl AccountUpsert {
    /// `true` si el login actualizó una cuenta existente en vez de añadir una.
    pub fn reconnected(&self) -> bool {
        self.matched_by.is_some()
    }

    /// `reconnected` (cuenta existente actualizada) o `added` (cuenta nueva).
    pub fn outcome(&self) -> &'static str {
        if self.reconnected() {
            "reconnected"
        } else {
            "added"
        }
    }

    /// Campos que el resultado del login lleva a la UI para explicar qué pasó:
    /// `account_outcome` es `reconnected` o `added`, y `matched_by` la
    /// identidad que casó (o `null` en una cuenta nueva).
    pub fn outcome_fields(&self) -> serde_json::Value {
        serde_json::json!({
            "account_id": self.account_id,
            "account_outcome": self.outcome(),
            "matched_by": self.matched_by.map(AccountMatch::as_str),
            "identified": self.identified,
        })
    }
}

/// Igual que [`upsert_service_account`], pero informa de si la cuenta ya
/// existía y por qué identidad se reconoció.
pub async fn upsert_service_account_resolved(
    db: &sqlx::SqlitePool,
    service_id: i64,
    display_name: &str,
    email: Option<&str>,
    external_user_id: Option<&str>,
    encrypted_credentials: &str,
    streaming_entitled: Option<bool>,
) -> Result<AccountUpsert, String> {
    upsert_service_account_for(
        db,
        AccountLogin {
            service_id,
            display_name,
            email,
            external_user_id,
            encrypted_credentials,
            streaming_entitled,
            target_account_id: None,
        },
    )
    .await
}

/// Lo que trae un login para guardarse como cuenta.
#[derive(Debug, Clone, Copy)]
pub struct AccountLogin<'a> {
    pub service_id: i64,
    pub display_name: &'a str,
    pub email: Option<&'a str>,
    pub external_user_id: Option<&'a str>,
    pub encrypted_credentials: &'a str,
    pub streaming_entitled: Option<bool>,
    /// La cuenta que el usuario eligió reconectar.
    pub target_account_id: Option<i64>,
}

/// [`upsert_service_account_resolved`] con la cuenta que el usuario eligió
/// reconectar: el login va a esa fila o se rechaza, nunca a otra.
pub async fn upsert_service_account_for(
    db: &sqlx::SqlitePool,
    login: AccountLogin<'_>,
) -> Result<AccountUpsert, String> {
    upsert_account(db, login, false).await
}

/// `awaiting_check`: la cuenta aún no se ha comprobado con el proveedor y se
/// guarda retenida en la misma transacción (`check_pending`, o conservando el
/// bloqueo). Solo una comprobación con éxito la libera.
async fn upsert_account(
    db: &sqlx::SqlitePool,
    login: AccountLogin<'_>,
    awaiting_check: bool,
) -> Result<AccountUpsert, String> {
    let AccountLogin {
        service_id,
        display_name,
        email,
        external_user_id,
        encrypted_credentials,
        streaming_entitled,
        target_account_id,
    } = login;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin account upsert: {}", e))?;
    // Los bloqueos anteriores, antes de que el upsert limpie las marcas.
    let blocked_before: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM accounts WHERE service_id = ? AND invalid_reason = ?")
            .bind(service_id)
            .bind(session_verdict::ACCOUNT_BLOCKED_REASON)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to look up account: {}", e))?;
    // -1 = unknown, 1 = can stream, 0 = authenticated without streaming. A login
    // that says nothing about entitlement must NOT reset a known value, so `None`
    // writes -1 on INSERT and leaves the column untouched on UPDATE.
    // See `accounts::qobuz_streaming_entitlement` for where the value comes from.
    let entitled_value: i64 = match streaming_entitled {
        Some(true) => 1,
        Some(false) => 0,
        None => -1,
    };

    // 1) Normalize the identity coming from the login. `email` is user-typed, so
    //    'A@X.com ' and 'a@x.com' are the same account; `external_user_id` is an
    //    opaque provider id, so only whitespace is trimmed.
    let email_norm = email
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty());
    let email_ref = email_norm.as_deref();
    let user_norm = external_user_id
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());
    let user_ref = user_norm.as_deref();

    let service_name: String = sqlx::query_scalar("SELECT name FROM services WHERE id = ?")
        .bind(service_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to inspect account service: {e}"))?
        .unwrap_or_default();

    // 2) Resolve the target row by identity. Both lookups are evaluated whenever
    //    the login carries the corresponding value: an account that changed its
    //    email at the provider still has a stable user_id, and falling back to
    //    "newest row" for it would be the pisacuentas regression again.
    let email_match: Option<i64> = if email_ref.is_some() {
        sqlx::query_scalar(
            r#"
            SELECT id FROM accounts
            WHERE service_id = ? AND LOWER(TRIM(email)) = ?
            ORDER BY id DESC LIMIT 1
            "#,
        )
        .bind(service_id)
        .bind(email_ref)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to look up account by email: {}", e))?
    } else {
        None
    };

    let user_match: Option<i64> = if user_ref.is_some() {
        sqlx::query_scalar(
            r#"
            SELECT id FROM accounts
            WHERE service_id = ? AND external_user_id = ?
            ORDER BY id DESC LIMIT 1
            "#,
        )
        .bind(service_id)
        .bind(user_ref)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to look up account by user_id: {}", e))?
    } else {
        None
    };

    // 3) Reconciliation of both identities.
    //    * both hit the same row            → that row.
    //    * both hit DIFFERENT rows          → user_id wins (stable identity; the
    //      email of that row is refreshed below). This is also what makes the
    //      partial index collision impossible by construction.
    //    * only one hit                      → that row.
    //    * identity present but NOTHING matched → 0 (INSERT): un email o un
    //      user_id que no casan con ninguna fila son una cuenta NUEVA. falling
    //      back to "the newest row" here would overwrite an unrelated account
    //      (the pisacuentas regression) and, with services that return no email,
    //      would grow the table on every login.
    //    * no identity at all (no email AND no user_id) → the only row of the
    //      service, and only if it cannot be someone else: it has no identity
    //      either, or the service never gives one (Apple Music). Anything else
    //      is a new row. SoundCloud always inserts.
    let (target_id, matched_by) = if let Some(target) = target_account_id {
        let stored: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT email, external_user_id FROM accounts WHERE id = ? AND service_id = ?",
        )
        .bind(target)
        .bind(service_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to look up account: {}", e))?;
        let Some((stored_email, stored_user)) = stored else {
            return Err("The account you were reconnecting no longer exists".to_string());
        };
        let stored_email = stored_email
            .map(|e| e.trim().to_lowercase())
            .filter(|e| !e.is_empty());
        let stored_user = stored_user
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        let same_person = match (user_ref, stored_user.as_deref()) {
            (Some(login), Some(stored)) => login == stored,
            _ => match (email_ref, stored_email.as_deref()) {
                (Some(login), Some(stored)) => login == stored,
                // Nada comparable: vale si la identidad no es de otra cuenta.
                _ => user_match.or(email_match).is_none_or(|row| row == target),
            },
        };
        if !same_person {
            return Err(
                "That sign-in belongs to a different user than the account you are \
                 reconnecting. Nothing was changed; use \"Link another account\" to add it."
                    .to_string(),
            );
        }
        (target, Some(AccountMatch::SelectedAccount))
    } else {
        match (email_match, user_match) {
            // Con las dos identidades, el user_id manda (también cuando casan
            // la misma fila): es la identidad estable del proveedor.
            (_, Some(user_id)) => (user_id, Some(AccountMatch::ExternalUserId)),
            (Some(email_id), None) => (email_id, Some(AccountMatch::Email)),
            (None, None) if email_ref.is_none() && user_ref.is_none() => {
                let rows: Vec<(i64, bool)> = sqlx::query_as(
                    r#"
                    SELECT id,
                           TRIM(IFNULL(email, '')) != ''
                               OR TRIM(IFNULL(external_user_id, '')) != ''
                    FROM accounts
                    WHERE service_id = ?
                    LIMIT 2
                    "#,
                )
                .bind(service_id)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| format!("Failed to look up account: {}", e))?;
                match rows.as_slice() {
                    [(id, has_identity)]
                        if !service_name.eq_ignore_ascii_case("soundcloud")
                            && (!has_identity
                                || service_name.eq_ignore_ascii_case("apple_music")) =>
                    {
                        (*id, Some(AccountMatch::NoIdentity))
                    }
                    _ => (0, None),
                }
            }
            (None, None) => (0, None),
        }
    };

    // 0 = identity that matches nothing → a genuinely new account (multi-account).
    let resolved_id = if target_id == 0 {
        let inserted: i64 = sqlx::query_scalar(
            r#"
            INSERT INTO accounts (service_id, display_name, email, external_user_id, credentials_json, credentials_invalid, invalid_reason, last_auth_error, is_active, last_synced, created_at, streaming_entitled)
            VALUES (?, ?, ?, ?, ?, 0, NULL, NULL, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, ?)
            RETURNING id
            "#,
        )
        .bind(service_id)
        .bind(display_name)
        .bind(email_ref)
        .bind(user_ref)
        .bind(encrypted_credentials)
        .bind(entitled_value)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| {
            let msg = e.to_string();
            if msg.contains("UNIQUE constraint failed") {
                format!(
                    "Could not create the account: another row of this service already uses \
                     that email or user id ({}). Try reconnecting, or remove the duplicate account.",
                    msg
                )
            } else {
                format!("Failed to save account: {}", msg)
            }
        })?;

        tracing::info!(
            "New account row {} created for service_id={} (multi-account login)",
            inserted,
            service_id
        );
        inserted
    } else {
        // 4) Activate and clean ONLY the target row (preserves its CASCADE-linked data).
        let full_update = sqlx::query(
            r#"
            UPDATE accounts
            SET display_name = CASE
                    WHEN IFNULL(display_name_custom, 0) = 1 THEN display_name
                    ELSE ?
                END,
                -- Un login que no trae un dato no borra el guardado.
                email = COALESCE(?, email),
                external_user_id = COALESCE(?, external_user_id),
                credentials_json = ?,
                credentials_invalid = 0,
                invalid_reason = NULL,
                last_auth_error = NULL,
                is_active = 1,
                last_synced = CURRENT_TIMESTAMP,
                -- Only a login that actually reported entitlement (-1 means it
                -- stayed silent) may rewrite the stored value; a silent re-login
                -- must not demote an account we already knew could stream.
                streaming_entitled = CASE WHEN ? >= 0 THEN ? ELSE streaming_entitled END
            WHERE id = ?
            "#,
        )
        .bind(display_name)
        .bind(email_ref)
        .bind(user_ref)
        .bind(encrypted_credentials)
        .bind(entitled_value)
        .bind(entitled_value)
        .bind(target_id)
        .execute(&mut *tx)
        .await;

        match full_update {
            Ok(_) => {}
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("accounts.service_id") && msg.contains("accounts.email") {
                    // Case-variant sibling: the identity already matched
                    // case-insensitively, so rewriting the column would only
                    // collide with the binary UNIQUE of 0002. Retry keeping the
                    // stored email untouched.
                    tracing::warn!(
                        "Account {} keeps its stored email (case-variant sibling present): {}",
                        target_id,
                        msg
                    );
                    sqlx::query(
                        r#"
                        UPDATE accounts
                        SET display_name = CASE
                                WHEN IFNULL(display_name_custom, 0) = 1 THEN display_name
                                ELSE ?
                            END,
                            external_user_id = COALESCE(?, external_user_id),
                            credentials_json = ?,
                            credentials_invalid = 0,
                            invalid_reason = NULL,
                            last_auth_error = NULL,
                            is_active = 1,
                            last_synced = CURRENT_TIMESTAMP
                        WHERE id = ?
                        "#,
                    )
                    .bind(display_name)
                    .bind(user_ref)
                    .bind(encrypted_credentials)
                    .bind(target_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("Failed to update account: {}", e))?;
                } else if msg.contains("external_user_id") {
                    return Err(format!(
                        "Another account of this service already uses that provider user id. \
                         Remove it before logging in again ({})",
                        msg
                    ));
                } else {
                    return Err(format!("Failed to update account: {}", msg));
                }
            }
        }

        target_id
    };

    // 5) Exclusividad: la cuenta conectada queda como la ÚNICA activa del
    //    servicio, tanto si se reutilizó una fila como si se insertó una nueva.
    //    Los flags de las hermanas no se tocan a propósito: una cuenta
    //    desactivada conserva su estado requires_auth histórico para cuando
    //    vuelva a activarse.
    sqlx::query(
        r#"
        UPDATE accounts
        SET is_active = 0
        WHERE service_id = ? AND id != ?
        "#,
    )
    .bind(service_id)
    .bind(resolved_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to deactivate sibling accounts: {}", e))?;

    if awaiting_check {
        let reason = if blocked_before.contains(&resolved_id) {
            session_verdict::ACCOUNT_BLOCKED_REASON
        } else {
            session_verdict::ACCOUNT_PENDING_REASON
        };
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 1, invalid_reason = ?, \
             last_auth_error = 'The account has not been checked yet', last_auth_error_at = ? \
             WHERE id = ?",
        )
        .bind(reason)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(resolved_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to save the account state: {}", e))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit account upsert: {}", e))?;

    Ok(AccountUpsert {
        account_id: resolved_id,
        matched_by,
        identified: email_ref.is_some() || user_ref.is_some(),
    })
}

/// Resolve a provider identity without confusing a bridge session marker with
/// a user. The Qobuz browser bridge returns `browser_session` if its user/get
/// probe found no id; use the captured username instead when present. Keep the
/// provider's real id case-sensitive, and do not borrow a cached username from
/// another account (only the raw bridge payload is consulted here).
fn login_external_user_id(
    service: &str,
    data: &serde_json::Value,
    user_id: Option<&str>,
) -> Option<String> {
    let provider_id = user_id.map(str::trim).filter(|s| !s.is_empty());
    if service.eq_ignore_ascii_case("soundcloud") && provider_id == Some("0") {
        // The bridge uses 0 when the profile request fails, not a user ID.
        return None;
    }
    if !service.eq_ignore_ascii_case("qobuz") {
        return provider_id.map(str::to_string);
    }

    provider_id
        .filter(|id| *id != "browser_session")
        .map(str::to_string)
        .or_else(|| {
            data.get("username")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

/// Session status for a single service
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatus {
    pub service: String,
    pub connected: bool,
    pub valid: bool,
    pub message: String,
    pub user_info: Option<String>,
}

/// Traduce la respuesta del puente de autenticación a un estado de sesión.
///
/// A-3: antes esta lógica estaba en línea y solo tenía DOS salidas posibles
/// (`true` o `false`), más un `connected: true` INCONDICIONAL en
/// `validate_all_sessions` — la UI veía sesiones no válidas pintadas como
/// conectadas. Y un `Err(e)` de un subproceso caído (Python no está, el bridge
/// falló) se leía como "sesión inválida", que es una afirmación que ese error
/// no puede sostener.
///
/// Ahora se separa el caso "no se pudo comprobar" del caso "caducada":
/// - `valid: true`  → comprobada y válida.
/// - `connected: false` → el proveedor la rechazó explícitamente.
/// - `valid: false` + mensaje de comprobación → no verificable; la UI debe
///   ofrecer reintentar, no re-loguear.
///
/// Multi-cuenta: `validate_all_sessions` ya no lo usa —el veredicto por cuenta
/// sale de `perform_get_service_auth_status`, porque el probe del puente describe
/// la sesión compartida del servicio, no una fila concreta— y el flujo de login
/// (`get_auth_status`) devuelve el `AuthResult` crudo a la UI sin traducirlo.
/// Sus únicos usos restantes son sus propias pruebas unitarias, de ahí el
/// `cfg(test)` (sin él, `cargo clippy -- -D warnings` lo marcaría dead_code).
#[cfg(test)]
fn session_status_from_probe(result: Result<AuthResult, String>) -> SessionStatus {
    match result {
        Ok(res) if res.success => {
            let connected = res
                .data
                .as_ref()
                .and_then(|d| d.get("connected"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            if connected {
                SessionStatus {
                    service: String::new(),
                    connected: true,
                    valid: true,
                    message: "Session valid".to_string(),
                    user_info: None,
                }
            } else {
                SessionStatus {
                    service: String::new(),
                    connected: false,
                    valid: false,
                    message: "Session expired or invalid".to_string(),
                    user_info: None,
                }
            }
        }
        // El puente respondió, pero con error: puede ser un rechazo real del
        // proveedor o un fallo de su propio entorno. Se propaga el mensaje.
        Ok(res) => SessionStatus {
            service: String::new(),
            connected: false,
            valid: false,
            message: res.error.unwrap_or_else(|| "Unknown error".to_string()),
            user_info: None,
        },
        // El subproceso ni siquiera arrancó: NO sabemos nada de la sesión.
        Err(e) => SessionStatus {
            service: String::new(),
            connected: false,
            valid: false,
            message: format!("Could not verify session (check failed: {})", e),
            user_info: None,
        },
    }
}

/// Validate all connected service sessions.
///
/// Multi-cuenta: el veredicto sale de la BD por cuenta
/// ([`perform_get_service_auth_status`]), NO del probe del puente. El puente
/// tiene UN archivo de sesión por servicio, así que su "Session valid/invalid"
/// describe la última sesión de navegador del servicio, no la fila A o la fila B:
/// con dos cuentas conectadas ya no puede afirmar nada por cuenta. El probe del
/// puente sigue siendo la fuente del flujo de login (`get_auth_status`), donde
/// solo hay una sesión en curso.
#[tauri::command]
pub async fn validate_all_sessions(
    state: State<'_, AppState>,
) -> Result<Vec<SessionStatus>, String> {
    tracing::info!("validate_all_sessions called");

    // Get all connected accounts (active ones: an inactive account is not a
    // session the app is using).
    let accounts: Vec<(i64, String, String)> = sqlx::query_as(
        r#"
        SELECT a.id, s.name, IFNULL(a.display_name, a.email)
        FROM accounts a
        JOIN services s ON s.id = a.service_id
        WHERE a.is_active = 1
        ORDER BY s.name, a.id DESC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    let mut statuses = Vec::new();

    for (account_id, service_name, display_name) in accounts {
        let verdict =
            match perform_get_service_auth_status(&state.db, &service_name, Some(account_id)).await
            {
                Ok(status) => SessionStatus {
                    service: service_name.clone(),
                    connected: status.account_id.is_some(),
                    valid: status.is_authenticated && status.credentials_valid,
                    message: status
                        .error_message
                        .unwrap_or_else(|| format!("status: {}", status.status)),
                    user_info: Some(display_name),
                },
                Err(e) => SessionStatus {
                    service: service_name.clone(),
                    connected: true,
                    valid: false,
                    message: format!("Could not read account state (check failed: {})", e),
                    user_info: Some(display_name),
                },
            };

        statuses.push(verdict);
    }

    tracing::info!(
        "Session validation complete: {} accounts checked",
        statuses.len()
    );
    Ok(statuses)
}

// ==============================================
// SPOTIFY WEBVIEW AUTH (S65 + S66 PKCE + SEC-019 STATE CSRF)
// ==============================================

/// Error types encountered when validating a Spotify OAuth callback request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotifyCallbackError {
    NotCallback,
    MissingState,
    InvalidState,
    MissingCode,
    OAuthError(String),
}

impl std::fmt::Display for SpotifyCallbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotCallback => write!(f, "Invalid path or HTTP method"),
            Self::MissingState => write!(f, "Missing state parameter"),
            Self::InvalidState => write!(f, "State parameter mismatch (potential CSRF)"),
            Self::MissingCode => write!(f, "Missing authorization code"),
            Self::OAuthError(err) => write!(f, "Spotify returned OAuth error: {}", err),
        }
    }
}

impl std::error::Error for SpotifyCallbackError {}

fn spotify_callback_error_kind(error: &SpotifyCallbackError) -> &'static str {
    match error {
        SpotifyCallbackError::NotCallback => "not_callback",
        SpotifyCallbackError::MissingState => "missing_state",
        SpotifyCallbackError::InvalidState => "invalid_state",
        SpotifyCallbackError::MissingCode => "missing_code",
        SpotifyCallbackError::OAuthError(_) => "provider_error",
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Parse and validate Spotify OAuth callback request.
/// Returns Ok(auth_code) if both code and state are valid and match expected_state.
pub fn validate_spotify_callback(
    raw_request: &str,
    expected_state: &str,
) -> Result<String, SpotifyCallbackError> {
    let first_line = raw_request.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    if method != "GET" || !target.starts_with("/callback") {
        return Err(SpotifyCallbackError::NotCallback);
    }

    let query_str = match target.split_once('?') {
        Some((_, q)) => q,
        None => return Err(SpotifyCallbackError::MissingState),
    };

    let mut code = None;
    let mut state = None;
    let mut error = None;

    for pair in query_str.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((key, val)) => (key, val),
            None => (pair, ""),
        };
        let decoded_v = urlencoding::decode(v)
            .map(|cow| cow.into_owned())
            .unwrap_or_else(|_| v.to_string());

        match k {
            "code" => code = Some(decoded_v),
            "state" => state = Some(decoded_v),
            "error" => error = Some(decoded_v),
            _ => {}
        }
    }

    let received_state = state.ok_or(SpotifyCallbackError::MissingState)?;
    if received_state != expected_state {
        return Err(SpotifyCallbackError::InvalidState);
    }

    if let Some(err_name) = error {
        return Err(SpotifyCallbackError::OAuthError(err_name));
    }

    let auth_code = code.ok_or(SpotifyCallbackError::MissingCode)?;
    if auth_code.is_empty() {
        return Err(SpotifyCallbackError::MissingCode);
    }

    Ok(auth_code)
}

/// Build the HTTP response tuple (status_code, raw_http_response) for a Spotify callback result.
pub fn build_spotify_callback_response(
    result: &Result<String, SpotifyCallbackError>,
) -> (u16, String) {
    match result {
        Ok(_) => (
            200,
            "HTTP/1.1 200 OK\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Connection: close\r\n\
             \r\n\
             <html><body style=\"background:#121212;color:#1db954;display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;font-size:24px;font-weight:bold;\">\
             Autenticado. Puedes cerrar esta ventana.</body></html>"
                .to_string(),
        ),
        Err(SpotifyCallbackError::NotCallback) => (
            404,
            "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n".to_string(),
        ),
        Err(SpotifyCallbackError::MissingState) => (
            400,
            "HTTP/1.1 400 Bad Request\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Connection: close\r\n\
             \r\n\
             <html><body style=\"background:#121212;color:#e22134;display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;font-size:20px;font-weight:bold;\">\
             Error de autenticaci&oacute;n: Par&aacute;metro state ausente (posible ataque CSRF).</body></html>"
                .to_string(),
        ),
        Err(SpotifyCallbackError::InvalidState) => (
            400,
            "HTTP/1.1 400 Bad Request\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Connection: close\r\n\
             \r\n\
             <html><body style=\"background:#121212;color:#e22134;display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;font-size:20px;font-weight:bold;\">\
             Error de autenticaci&oacute;n: Par&aacute;metro state inv&aacute;lido (posible ataque CSRF).</body></html>"
                .to_string(),
        ),
        Err(SpotifyCallbackError::MissingCode) => (
            400,
            "HTTP/1.1 400 Bad Request\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Connection: close\r\n\
             \r\n\
             <html><body style=\"background:#121212;color:#e22134;display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;font-size:20px;font-weight:bold;\">\
             Error de autenticaci&oacute;n: C&oacute;digo de autorizaci&oacute;n ausente.</body></html>"
                .to_string(),
        ),
        Err(SpotifyCallbackError::OAuthError(e)) => (
            400,
            format!(
                "HTTP/1.1 400 Bad Request\r\n\
                 Content-Type: text/html; charset=utf-8\r\n\
                 Connection: close\r\n\
                 \r\n\
                 <html><body style=\"background:#121212;color:#e22134;display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;font-size:20px;font-weight:bold;\">\
                 Error de Spotify: {}</body></html>",
                html_escape(e)
            ),
        ),
    }
}

/// Helper to parse, validate and formulate response for incoming Spotify callback requests.
pub fn process_spotify_callback_request(
    raw_request: &str,
    expected_state: &str,
) -> (u16, Result<String, SpotifyCallbackError>, String) {
    let result = validate_spotify_callback(raw_request, expected_state);
    let (status, response) = build_spotify_callback_response(&result);
    (status, result, response)
}

/// Ventana del flujo PKCE de Spotify (issue #84).
///
/// `data_directory` es el perfil provisional del intento de login dentro de la
/// app: un directorio por intento, creado antes de abrir la ventana y borrado
/// al cerrarla. En el camino histórico (`spotify_auth_webview`) es `None` y la
/// ventana usa el perfil por defecto de la app, sin cambio de comportamiento.
pub struct SpotifyAuthWindowSpec {
    pub label: String,
    pub title: &'static str,
    pub data_directory: Option<std::path::PathBuf>,
    /// Intento de login de la app al que pertenece la ventana (#661): permite
    /// reclamar el guardado antes del canje. La vía histórica
    /// (`spotify_auth_webview`) no registra intento y pasa `None`.
    pub profile_key: Option<String>,
}

/// Authenticate Spotify using native Tauri WebView2 window and PKCE OAuth2 flow.
#[tauri::command]
pub async fn spotify_auth_webview(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthResult, String> {
    run_spotify_pkce_login(
        app,
        state.db.clone(),
        SpotifyAuthWindowSpec {
            label: "spotify-auth".to_string(),
            title: "Connect Spotify",
            data_directory: None,
            profile_key: None,
        },
    )
    .await
    .map_err(|e| e.to_string())
}

/// Directorio a auditar y purgar tras cerrar la ventana PKCE: el perfil
/// provisional del intento cuando existe; el perfil por defecto de la app en
/// el camino histórico (comportamiento previo intacto).
fn attempt_profile_dir(
    app: &tauri::AppHandle,
    window_spec: &SpotifyAuthWindowSpec,
) -> Option<std::path::PathBuf> {
    use tauri::Manager;
    window_spec
        .data_directory
        .clone()
        .or_else(|| app.path().app_local_data_dir().ok())
}

/// Fin del runner PKCE de Spotify (#661): el cierre de la ventana o «Cancel»
/// es una cancelación explícita; cualquier otra salida es un fallo con motivo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotifyPkceFailure {
    /// El usuario cerró la ventana o pulsó «Cancel»: no hay cuenta ni perfil.
    Cancelled,
    /// Canje del token, upsert en BD, timeout, socket…: se reporta con su motivo.
    Failed(String),
}

impl From<String> for SpotifyPkceFailure {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for SpotifyPkceFailure {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_string())
    }
}

impl std::fmt::Display for SpotifyPkceFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Authorization cancelled"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

/// Resultado de esperar el callback OAuth en el listener local.
#[derive(Debug, PartialEq, Eq)]
enum SpotifyCallbackWait {
    Code(String),
    Cancelled,
    TimedOut,
}

/// Traduce el desenlace de la espera al resultado del runner (#661): solo el
/// cierre de la ventana («Cancel») cancela; el timeout es un fallo con motivo.
fn spotify_callback_outcome(wait: SpotifyCallbackWait) -> Result<String, SpotifyPkceFailure> {
    match wait {
        SpotifyCallbackWait::Code(code) => Ok(code),
        SpotifyCallbackWait::Cancelled => Err(SpotifyPkceFailure::Cancelled),
        SpotifyCallbackWait::TimedOut => {
            Err(SpotifyPkceFailure::Failed("Authorization timed out".into()))
        }
    }
}

/// Espera el callback OAuth en `listener` hasta `timeout` o hasta que
/// `cancelled` resuelva (#661). El listener se consume aquí: al volver, el
/// puerto queda libre en el acto, no al vencer el plazo.
async fn wait_for_spotify_callback(
    listener: tokio::net::TcpListener,
    expected_state: &str,
    timeout: std::time::Duration,
    cancelled: impl std::future::Future<Output = ()>,
) -> std::io::Result<SpotifyCallbackWait> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    tokio::select! {
        accepted = async {
            loop {
                let (mut socket, _) = listener.accept().await?;
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).await?;
                if n == 0 {
                    continue;
                }
                let request = String::from_utf8_lossy(&buf[..n]);

                let (status, callback_result, response) =
                    process_spotify_callback_request(&request, expected_state);

                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.flush().await;

                match callback_result {
                    Ok(code) => {
                        tracing::info!(
                            "spotify_auth_webview: valid callback with matching state received"
                        );
                        return Ok(SpotifyCallbackWait::Code(code));
                    }
                    Err(e) => {
                        tracing::warn!(
                            "spotify_auth_webview: invalid callback attempt (HTTP {}, kind {})",
                            status,
                            spotify_callback_error_kind(&e)
                        );
                    }
                }
            }
        } => accepted,
        _ = cancelled => Ok(SpotifyCallbackWait::Cancelled),
        _ = tokio::time::sleep(timeout) => Ok(SpotifyCallbackWait::TimedOut),
    }
}

/// Espera a que la ventana del intento se cierre u oculte, con la misma regla
/// que la captura de los demás servicios: [`super::account_login::window_is_open`].
async fn wait_window_closed(app: tauri::AppHandle, label: String) {
    while super::account_login::window_is_open(&app, &label) {
        tokio::time::sleep(super::account_login::POLL_INTERVAL).await;
    }
}

/// Audita y purga el almacenamiento residual del webview OAuth (TASK-112).
fn purge_attempt_profile(app: &tauri::AppHandle, window_spec: &SpotifyAuthWindowSpec) {
    if let Some(profile_dir) = attempt_profile_dir(app, window_spec) {
        let _ = crate::crypto::audit_and_purge_webview_localstorage(&profile_dir);
        let _ = crate::crypto::ensure_secure_profile_permissions(&profile_dir);
    }
}

/// Perfil que el runner PKCE borra al terminar. El de un intento de Cuentas
/// no: `finalize_attempt` lo archiva cifrado y después borra el temporal; si
/// el runner lo borraba antes, el archivo no se creaba nunca (#662).
fn pkce_runner_discards_profile(window_spec: &SpotifyAuthWindowSpec) -> Option<&std::path::Path> {
    match window_spec.profile_key {
        Some(_) => None,
        None => window_spec.data_directory.as_deref(),
    }
}

/// Dirección del listener local del callback PKCE, sacada del redirect URI
/// configurado (#662): el mismo que la UI muestra y el usuario registra en su
/// app de Spotify. Solo loopback http con puerto explícito y ruta `/callback`,
/// que es lo que el listener sabe atender.
fn spotify_pkce_listen_address(redirect_uri: &str) -> Result<String, String> {
    let unsupported = || {
        format!(
            "Unsupported Spotify redirect URI '{redirect_uri}': use http://127.0.0.1:<port>/callback"
        )
    };
    let url = tauri::Url::parse(redirect_uri).map_err(|_| unsupported())?;
    let (Some(host), Some(port)) = (url.host_str(), url.port()) else {
        return Err(unsupported());
    };
    let loopback = host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if url.scheme() != "http" || !loopback || url.path() != "/callback" {
        return Err(unsupported());
    }
    Ok(format!("{host}:{port}"))
}

/// Runner del login PKCE de Spotify, reutilizado por el login dentro de la app
/// (`commands/account_login.rs`) con ventana y perfil por intento.
pub async fn run_spotify_pkce_login(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    window_spec: SpotifyAuthWindowSpec,
) -> Result<AuthResult, SpotifyPkceFailure> {
    let result = spotify_pkce_inner(app, db, &window_spec).await;
    // El perfil provisional de un intento no sobrevive a la ventana: la sesión
    // se recuerda mediante el artefacto cifrado en la BD (ADR-0007, decisión 5),
    // nunca mediante cookies en texto plano en disco.
    if let Some(dir) = pkce_runner_discards_profile(&window_spec) {
        let _ = std::fs::remove_dir_all(dir);
    }
    result
}

async fn spotify_pkce_inner(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    window_spec: &SpotifyAuthWindowSpec,
) -> Result<AuthResult, SpotifyPkceFailure> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use rand::{rngs::OsRng, RngCore};
    use sha2::{Digest, Sha256};
    use tauri::Manager;
    use tokio::net::TcpListener;

    tracing::info!("spotify_auth_webview: starting PKCE auth flow");

    if !try_begin_spotify_auth(&AUTH_IN_PROGRESS) {
        tracing::warn!(
            stage = "ipc_concurrent",
            window_present = app.get_webview_window(&window_spec.label).is_some(),
            "spotify pkce login rejected concurrent invocation"
        );
        return Err("Auth already in progress".to_string().into());
    }
    let _guard = AuthGuard;

    // Close any existing auth window to avoid label collision
    if let Some(existing) = app.get_webview_window(&window_spec.label) {
        if let Err(err) = existing.close() {
            tracing::warn!(stage = "window_close", error_kind = %std::any::type_name_of_val(&err), "Spotify auth window close failed");
            return Err("Failed to close existing Spotify auth window".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    // 1. Generate code_verifier (random 64 bytes base64url)
    let mut verifier_bytes = [0u8; 64];
    OsRng.fill_bytes(&mut verifier_bytes);
    let code_verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);

    // 2. Calculate code_challenge (SHA256 of verifier, base64url)
    let mut hasher = Sha256::new();
    hasher.update(code_verifier.as_bytes());
    let challenge_bytes = hasher.finalize();
    let code_challenge = URL_SAFE_NO_PAD.encode(challenge_bytes);

    // 3. Generate CSRF state token (random 32 bytes base64url)
    let mut state_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut state_bytes);
    let expected_state = URL_SAFE_NO_PAD.encode(state_bytes);

    let config = crate::services::spotify::SpotifyConfig::from_env()
        .map_err(|e| format!("Spotify config error: {}", e))?;
    let client_id = config.client_id;
    let redirect_uri = config.redirect_uri.as_str();
    let listen_address = spotify_pkce_listen_address(redirect_uri)?;
    // Una sola lista de permisos para todas las entradas de Spotify: la copia
    // que había aquí se quedó sin los de escritura.
    let scope = crate::services::SPOTIFY_SCOPES.join(" ");

    let auth_url = format!(
        "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={}&scope={}&state={}",
        // A4: encode client_id too — a pasted value with reserved characters
        // must never break URL parsing below.
        urlencoding::encode(&client_id),
        urlencoding::encode(redirect_uri),
        code_challenge,
        urlencoding::encode(&scope),
        urlencoding::encode(&expected_state)
    );

    // 3. Bind TcpListener on 127.0.0.1:8888
    let listener = TcpListener::bind(&listen_address)
        .await
        .map_err(|e| format!("Failed to bind {} for callback: {}", listen_address, e))?;

    // 4. Open WebView pointing to accounts.spotify.com
    // A4: no unwrap — malformed URLs return an actionable error instead of a panic.
    let parsed_url: tauri::Url = auth_url
        .parse()
        .map_err(|e| format!("Failed to build Spotify authorize URL: {}", e))?;
    let mut builder = tauri::WebviewWindowBuilder::new(
        &app,
        window_spec.label.clone(),
        tauri::WebviewUrl::External(parsed_url),
    )
    .title(window_spec.title)
    .inner_size(
        super::account_login::LOGIN_WINDOW_WIDTH,
        super::account_login::LOGIN_WINDOW_HEIGHT,
    )
    .min_inner_size(420.0, 560.0);
    // Perfil provisional del intento: cookies y almacenamiento aislados del
    // resto de la app y del resto de intentos.
    if let Some(dir) = &window_spec.data_directory {
        builder = builder.data_directory(dir.clone());
    }
    let auth_window = builder
    .resizable(true)
    .closable(true)
    .build()
    .map_err(|e| {
        tracing::warn!(stage = "window_build", error_kind = %std::any::type_name_of_val(&e), "Spotify auth window build failed");
        "Failed to create Spotify auth window".to_string()
    })?;
    super::account_login::present_login_window(&auth_window);
    tracing::info!(stage = "window_created", "Spotify auth window ready");

    let timeout_duration = std::time::Duration::from_secs(300);

    // 6. TcpListener captures the GET request. La espera también termina en el
    // acto si el usuario cierra la ventana o pulsa «Cancel» (#661): el listener
    // se suelta y el puerto 8888 deja de estar retenido.
    let wait = wait_for_spotify_callback(
        listener,
        &expected_state,
        timeout_duration,
        wait_window_closed(app.clone(), window_spec.label.clone()),
    )
    .await
    .map_err(|e| format!("Socket error: {}", e))?;
    if !matches!(wait, SpotifyCallbackWait::Code(_)) {
        let _ = auth_window.close();
        purge_attempt_profile(&app, window_spec);
    }
    let code = spotify_callback_outcome(wait)?;

    // 8. Close WebView
    let _ = auth_window.close();

    // Audit and purge residual OAuth webview localstorage (TASK-112)
    purge_attempt_profile(&app, window_spec);

    // #661: reclamar el guardado ANTES del canje del token. Si «Cancel» ganó,
    // el resultado se descarta sin guardar; reclamado el commit,
    // `cancel_account_login` ya no puede ganar y el desenlace real
    // (completed/failed) no se pierde.
    if !super::account_login::claim_spotify_commit(window_spec.profile_key.as_deref()) {
        return Err(SpotifyPkceFailure::Cancelled);
    }

    // 9. POST reqwest → accounts.spotify.com/api/token
    let http_client = reqwest::Client::new();
    let params = [
        ("client_id", client_id),
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect_uri.to_string()),
        ("code_verifier", code_verifier),
    ];

    let token_resp = http_client
        .post("https://accounts.spotify.com/api/token")
        .form(&params)
        .send()
        .await
        .map_err(|e| format!("Token request failed: {}", e))?;

    if !token_resp.status().is_success() {
        let body = token_resp.text().await.unwrap_or_default();
        return Err(format!("Token exchange failed: {}", body).into());
    }

    let token_data: serde_json::Value = token_resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse token response: {}", e))?;

    let access_token = token_data["access_token"]
        .as_str()
        .ok_or("Missing access_token")?
        .to_string();

    let refresh_token = token_data["refresh_token"]
        .as_str()
        .ok_or("Missing refresh_token")?
        .to_string();

    let expires_in = token_data["expires_in"].as_i64().unwrap_or(3600);

    // A4: no unwrap — a clock before UNIX_EPOCH degrades to 0 instead of panicking.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let expires_at = now + expires_in;

    tracing::info!(
        "Spotify PKCE auth: token obtained (expires_at={})",
        expires_at
    );

    // Get user profile via Spotify API
    let mut display_name = String::from("Spotify User");
    let mut user_id: Option<String> = None;
    let mut email: Option<String> = None;

    match http_client
        .get("https://api.spotify.com/v1/me")
        .header("Authorization", format!("Bearer {}", access_token))
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(profile) = resp.json::<serde_json::Value>().await {
                // `profile.id` se guarda aparte como `external_user_id` (la
                // identidad deduplicada); el nombre visible se resuelve solo con
                // el `display_name` del perfil, que Spotify omite cuando el
                // usuario no escribió uno a mano.
                user_id = profile["id"].as_str().map(|s| s.to_string());
                display_name = spotify_visible_display_name(
                    profile["display_name"].as_str(),
                    user_id.as_deref(),
                );
                email = profile["email"].as_str().map(|s| s.to_string());
                tracing::info!(
                    "Spotify PKCE auth: authenticated as {} ({})",
                    display_name,
                    user_id.as_deref().unwrap_or("?")
                );
            }
        }
        Ok(resp) => {
            tracing::warn!("Spotify profile fetch HTTP {}", resp.status());
        }
        Err(e) => {
            tracing::warn!("Spotify profile fetch error: {}", e);
        }
    }

    // Save credentials to database
    let service_row: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
            .fetch_optional(&db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;

    let service_id = service_row
        .ok_or("Spotify service not found in database")?
        .0;

    let credentials = serde_json::json!({
        "token_type": "Bearer",
        "access_token": access_token,
        "refresh_token": refresh_token,
        "expires_at": expires_at,
        "scope": token_data["scope"],
    });

    let encrypted = crate::crypto::encrypt(&credentials.to_string())?;

    // Multi-cuenta: mismo upsert por identidad que el resto de servicios.
    // El UPDATE masivo anterior (`WHERE service_id = ?`) escribía el email en
    // TODAS las filas spotify: con dos cuentas violaba UNIQUE(service_id, email)
    // y fallaba el login entero, y con una sola le pisaba el email.
    let final_display_name = display_name;

    let resolved = upsert_service_account_for(
        &db,
        AccountLogin {
            service_id,
            display_name: &final_display_name,
            email: email.as_deref(),
            external_user_id: user_id.as_deref(),
            encrypted_credentials: &encrypted,
            streaming_entitled: None,
            target_account_id: window_spec
                .profile_key
                .as_deref()
                .and_then(super::account_login::reauth_target),
        },
    )
    .await?;
    let account_id = resolved.account_id;

    tracing::info!(
        "Spotify PKCE auth: saved account {} for {}",
        account_id,
        final_display_name
    );

    // Auto-retry downloads stuck in requires_auth / failed for Spotify
    let re_queued = sqlx::query(&format!(
        "UPDATE download_queue SET status = 'queued', last_error = NULL, error_message = NULL, \
         retry_count = 0, started_at = NULL, completed_at = NULL WHERE {}",
        crate::download::job::retryable_rows_sql(
            "f.status IN ('requires_auth', 'failed') \
             AND (LOWER(f.service_name) = 'spotify' OR f.service_name IS NULL)"
        )
    ))
    .execute(&db)
    .await
    .map(|r| r.rows_affected())
    .unwrap_or(0);

    if re_queued > 0 {
        tracing::info!(
            "[Auth] Automatically re-queued {} failed downloads for spotify",
            re_queued
        );
    }

    crate::commands::emit_auth_state_updated("spotify", "connected", Some(&final_display_name));

    let mut saved = serde_json::json!({
        "service": "spotify",
        "display_name": final_display_name,
        "email": email,
    });
    merge_json_fields(&mut saved, resolved.outcome_fields());
    Ok(AuthResult {
        success: true,
        data: Some(saved),
        error: None,
    })
}

/// Copia las claves de `extra` (un objeto) sobre `target` (otro objeto).
fn merge_json_fields(target: &mut serde_json::Value, extra: serde_json::Value) {
    if let (Some(target), serde_json::Value::Object(extra)) = (target.as_object_mut(), extra) {
        target.extend(extra);
    }
}

#[cfg(test)]
mod auth_security_tests {
    use super::*;

    #[test]
    fn qobuz_identity_checks_are_case_insensitive_and_reject_partial_identities() {
        enum Check {
            CacheMatches(Option<&'static str>, Option<&'static str>, bool),
            ExternalUserId(
                &'static str,
                serde_json::Value,
                Option<&'static str>,
                Option<&'static str>,
            ),
        }

        let first = serde_json::json!({"username": "first@qobuz.test"});
        let second = serde_json::json!({"username": "second@qobuz.test"});

        let cases = vec![
            // El email coincide sin distinguir mayúsculas…
            Check::CacheMatches(Some("alice@example.org"), Some("ALICE@example.org"), true),
            // …pero un email distinto o ausente a un lado no casa.
            Check::CacheMatches(Some("bob@example.org"), Some("alice@example.org"), false),
            Check::CacheMatches(Some("bob@example.org"), None, false),
            Check::CacheMatches(None, Some("alice@example.org"), false),
            Check::ExternalUserId(
                "qobuz",
                first.clone(),
                Some("browser_session"),
                Some("first@qobuz.test"),
            ),
            Check::ExternalUserId(
                "qobuz",
                second,
                Some("browser_session"),
                Some("second@qobuz.test"),
            ),
            Check::ExternalUserId("qobuz", first.clone(), Some("stable-id"), Some("stable-id")),
            Check::ExternalUserId(
                "qobuz",
                serde_json::json!({}),
                Some("browser_session"),
                None,
            ),
            Check::ExternalUserId("tidal", first, Some("tidal-id"), Some("tidal-id")),
        ];

        for case in cases {
            match case {
                Check::CacheMatches(bridge, cached, expected) => {
                    assert_eq!(
                        qobuz_cache_matches_login(bridge, cached),
                        expected,
                        "{bridge:?} vs {cached:?}"
                    );
                }
                Check::ExternalUserId(service, data, provider_id, expected) => {
                    assert_eq!(
                        login_external_user_id(service, &data, provider_id),
                        expected.map(str::to_string),
                        "{service} {data}"
                    );
                }
            }
        }
    }

    #[test]
    fn soundcloud_zero_is_a_placeholder_not_an_identity() {
        assert_eq!(
            login_external_user_id("soundcloud", &serde_json::json!({}), Some("0")),
            None
        );
        assert_eq!(
            login_external_user_id("soundcloud", &serde_json::json!({}), Some("42")),
            Some("42".to_string())
        );
    }

    #[test]
    fn test_auth_response_and_logs_never_leak_tokens() {
        let sensitive_json = r#"{"success": true, "data": {"access_token": "secret_access_tok_12345", "refresh_token": "secret_refresh_tok_67890", "client_secret": "super_secret_client", "password": "my_secret_pass"}}"#;
        let redacted = redact_auth_payload(sensitive_json);

        assert!(
            !redacted.contains("secret_access_tok_12345"),
            "access_token was not redacted"
        );
        assert!(
            !redacted.contains("secret_refresh_tok_67890"),
            "refresh_token was not redacted"
        );
        assert!(
            !redacted.contains("super_secret_client"),
            "client_secret was not redacted"
        );
        assert!(
            !redacted.contains("my_secret_pass"),
            "password was not redacted"
        );
        assert!(redacted.contains(r#""access_token": "[REDACTED]""#));
        assert!(redacted.contains(r#""refresh_token": "[REDACTED]""#));
        assert!(redacted.contains(r#""client_secret": "[REDACTED]""#));
        assert!(redacted.contains(r#""password": "[REDACTED]""#));

        // #669: credenciales de Deezer, Qobuz, SoundCloud y Apple Music.
        let provider_json = r#"{"success": true, "data": {"arl": "deezer_arl_secret", "user_auth_token": "qobuz_uat_secret", "oauth_token": "sc_oauth_secret", "music_user_token": "apple_mut_secret"}}"#;
        let redacted = redact_auth_payload(provider_json);
        for (key, secret) in [
            ("arl", "deezer_arl_secret"),
            ("user_auth_token", "qobuz_uat_secret"),
            ("oauth_token", "sc_oauth_secret"),
            ("music_user_token", "apple_mut_secret"),
        ] {
            assert!(!redacted.contains(secret), "{key} was not redacted");
            assert!(redacted.contains(&format!(r#""{key}": "[REDACTED]""#)));
        }
    }

    #[test]
    fn redaction_is_by_key_pattern_not_by_a_list_of_keys() {
        let raw = concat!(
            r#"{"success": true, "data": {"auth_token": "uat_one", "developer_token": "dev_two", "#,
            r#""Client_Secret": "three\"quoted", "session_cookie": "four"}}"#,
            "\n{'auth_token': 'five'} GET /x?user_auth_token=six&limit=1 ",
            "Authorization: OAuth 2-000000-0000000-abcdefghij",
        );
        let redacted = redact_auth_payload(raw);
        for secret in [
            "uat_one",
            "dev_two",
            "three",
            "quoted",
            "four",
            "five",
            "six",
            "abcdefghij",
        ] {
            assert!(!redacted.contains(secret), "{secret}: {redacted}");
        }
        assert!(redacted.contains("limit=1"));
    }

    #[test]
    fn redact_auth_payload_covers_provider_tokens_escaped_json_dicts_and_headers() {
        let qobuz = r#"{"success": true, "data": {"user_auth_token": "DUMMY_QOBUZ_UAT_11111111", "auth_token": "DUMMY_QOBUZ_AUTH_TOKEN_22222222"}}"#;
        let apple = r#"{"success": true, "data": {"music_user_token": "DUMMY_APPLE_MUT_33333333", "developer_token": "DUMMY_APPLE_DEV_TOKEN_44444444"}}"#;
        let tidal = "[Tidal Auth] Refresh response: {'access_token': 'DUMMY_TIDAL_ACCESS_TOKEN_12345678', 'refresh_token': 'DUMMY_TIDAL_REFRESH_TOKEN_87654321'}";
        let escaped = r#"bridge error: {\"auth_token\": \"DUMMY_ESCAPED_AUTH_9999\", \"developer_token\": \"DUMMY_ESCAPED_DEV_8888\"}"#;
        let bearer = "HTTP 401 Authorization: Bearer DUMMY_BEARER_TOKEN_55555555";
        let basic = "HTTP 401 Authorization: Basic dXNlcjpwYXNzd29yZDEyMzQ=";
        let cookie = "HTTP 403 Cookie: sp_dc=DUMMY_SP_DC_6666; sp_key=DUMMY_SP_KEY_7777";
        let extras = r#"{"sp_key": "DUMMY_SP_KEY_JSON_1111", "api_key": "DUMMY_API_KEY_JSON_2222", "app_secret": "DUMMY_APP_SECRET_3333", "session_token": "DUMMY_SESSION_TOK_4444", "user_token": "DUMMY_USER_TOK_5555"}"#;

        for (input, secret) in [
            (qobuz, "DUMMY_QOBUZ_UAT_11111111"),
            (qobuz, "DUMMY_QOBUZ_AUTH_TOKEN_22222222"),
            (apple, "DUMMY_APPLE_MUT_33333333"),
            (apple, "DUMMY_APPLE_DEV_TOKEN_44444444"),
            (tidal, "DUMMY_TIDAL_ACCESS_TOKEN_12345678"),
            (tidal, "DUMMY_TIDAL_REFRESH_TOKEN_87654321"),
            (escaped, "DUMMY_ESCAPED_AUTH_9999"),
            (escaped, "DUMMY_ESCAPED_DEV_8888"),
            (bearer, "DUMMY_BEARER_TOKEN_55555555"),
            (basic, "dXNlcjpwYXNzd29yZDEyMzQ="),
            (cookie, "DUMMY_SP_DC_6666"),
            (cookie, "DUMMY_SP_KEY_7777"),
            (extras, "DUMMY_SP_KEY_JSON_1111"),
            (extras, "DUMMY_API_KEY_JSON_2222"),
            (extras, "DUMMY_APP_SECRET_3333"),
            (extras, "DUMMY_SESSION_TOK_4444"),
            (extras, "DUMMY_USER_TOK_5555"),
        ] {
            let redacted = redact_auth_payload(input);
            assert!(
                !redacted.contains(secret),
                "secret '{secret}' leaked in: {redacted}"
            );
            assert!(
                redacted.contains("[REDACTED]"),
                "missing [REDACTED] marker in: {redacted}"
            );
        }

        // Valid JSON structure is preserved after redaction.
        for json_input in [qobuz, apple, extras] {
            let redacted = redact_auth_payload(json_input);
            serde_json::from_str::<serde_json::Value>(&redacted)
                .unwrap_or_else(|e| panic!("redacted JSON must remain valid ({e}): {redacted}"));
        }
    }

    #[test]
    fn bridge_errors_built_from_stderr_are_redacted() {
        let stderr = r#"Traceback: {"auth_token": "uat_secret_value"}"#;
        let error = parse_auth_bridge_output("qobuz", "", stderr, false, Some(1))
            .expect_err("empty stdout is an error");
        assert!(!error.contains("uat_secret_value"), "{error}");

        let result = parse_auth_bridge_output(
            "qobuz",
            r#"{"success": false, "data": null}"#,
            stderr,
            false,
            Some(1),
        )
        .expect("parsable payload");
        assert!(!result
            .error
            .unwrap_or_default()
            .contains("uat_secret_value"));
    }

    #[test]
    fn soundcloud_credentials_keep_the_numeric_user_id_or_are_not_saved() {
        let mut credentials = serde_json::json!({ "oauth_token": "OAuth x" });
        let id = set_soundcloud_user_id(&mut credentials, Some("4242".into())).expect("id");
        assert_eq!(id, "4242");
        assert_eq!(credentials["user_id"].as_i64(), Some(4242));

        for missing in [None, Some("0".to_string()), Some(String::new())] {
            let mut credentials = serde_json::json!({});
            set_soundcloud_user_id(&mut credentials, missing).expect_err("no id");
            assert!(credentials.get("user_id").is_none());
        }
    }

    // ── Ruta de identidad de cuentas ─────────────────────────────────────────

    #[test]
    fn visible_display_names_never_show_a_provider_identifier() {
        const BASE62: &str = "smedjan12AB4cQ5dEfGhIj";

        #[derive(Clone, Copy)]
        enum Call {
            Generic(Option<&'static str>),
            Spotify(Option<&'static str>, Option<&'static str>),
        }
        impl Call {
            fn run(self) -> String {
                match self {
                    Call::Generic(candidate) => {
                        sanitize_visible_display_name(candidate, None, || "Qobuz User".into())
                    }
                    Call::Spotify(candidate, provider_id) => {
                        spotify_visible_display_name(candidate, provider_id)
                    }
                }
            }
        }

        #[derive(Clone, Copy)]
        enum Expected {
            Exact(&'static str),
            Fallback {
                contains: &'static str,
                differs_from: &'static str,
            },
            SameAs(Call),
        }

        // Tabla de ids opacos: numérico, marcador de sesión, hexadecimal y el
        // base62 de Spotify, más los nombres reales que sí se conservan.
        let cases = [
            (
                Call::Generic(Some("123456789")),
                Expected::Fallback {
                    contains: "Qobuz",
                    differs_from: "123456789",
                },
            ),
            (
                Call::Generic(Some("browser_session")),
                Expected::Fallback {
                    contains: "Qobuz",
                    differs_from: "browser_session",
                },
            ),
            (
                Call::Generic(Some("0123456789abcdef")),
                Expected::Fallback {
                    contains: "Qobuz",
                    differs_from: "0123456789abcdef",
                },
            ),
            (Call::Generic(Some("Ana Ruiz")), Expected::Exact("Ana Ruiz")),
            (
                Call::Spotify(None, Some(BASE62)),
                Expected::Exact("Spotify User"),
            ),
            (
                Call::Spotify(Some("  Alan Turing "), Some(BASE62)),
                Expected::Exact("Alan Turing"),
            ),
            (
                Call::Spotify(Some(BASE62), Some(BASE62)),
                Expected::Exact("Spotify User"),
            ),
            (
                Call::Spotify(Some(BASE62), Some("")),
                Expected::SameAs(Call::Spotify(Some(BASE62), None)),
            ),
        ];

        for (call, expected) in cases {
            let actual = call.run();
            match expected {
                Expected::Exact(name) => assert_eq!(actual, name),
                Expected::Fallback {
                    contains,
                    differs_from,
                } => {
                    assert_ne!(actual, differs_from);
                    assert!(actual.contains(contains), "{actual}");
                }
                Expected::SameAs(other) => assert_eq!(actual, other.run()),
            }
        }
    }

    /// El email del proveedor siempre gana, y el inyectado por el brazo Qobuz
    /// solo se lee cuando `data.email` no existe.
    #[test]
    fn login_email_extraction_prefers_the_bridge_response() {
        let data = serde_json::json!({
            "user_id": "42",
            "email": "from-bridge@example.com",
            "username": "owner@example.com",
        });
        let injected = serde_json::json!({
            "email": "injected-from-username@example.com",
        });
        assert_eq!(
            login_email(&data, &injected).as_deref(),
            Some("from-bridge@example.com"),
            "data.email debe tener prioridad sobre el email propagado"
        );

        // Sin email en la respuesta, el propagado es la única fuente de identidad.
        let data = serde_json::json!({
            "user_id": "123456789",
            "username": "Owner@Example.com",
        });
        let injected = serde_json::json!({
            "username": "Owner@Example.com",
            "email": "owner@example.com",
        });
        assert_eq!(
            login_email(&data, &injected).as_deref(),
            Some("owner@example.com"),
            "el email propagado desde el username debe llegar al alta"
        );

        // Ninguna fuente: no se inventa email.
        let data = serde_json::json!({ "user_id": "1", "username": "not-an-email" });
        let injected = data.clone();
        assert_eq!(login_email(&data, &injected), None);
    }
}

#[cfg(test)]
mod session_status_tri_state_tests {
    use super::*;

    fn ok_disconnected() -> AuthResult {
        AuthResult {
            success: true,
            data: Some(serde_json::json!({ "connected": false })),
            error: None,
        }
    }

    /// A-3: una sesión caducada NO puede aparecer como conectada. Antes
    /// `connected` era `true` incondicional, así que este aserto falla contra
    /// la versión previa.
    #[test]
    fn a_rejected_session_is_never_reported_as_connected() {
        let s = session_status_from_probe(Ok(ok_disconnected()));
        assert!(
            !s.connected,
            "una sesión rechazada no puede venir marcada como conectada"
        );
        assert!(!s.valid);
    }

    /// A-3: un subproceso que no arrancó NO prueba que la sesión esté
    /// caducada. Antes `Err(e)` producía exactamente la misma salida que un
    /// rechazo real ("Check failed: ..." con valid:false y connected:true),
    /// así que la UI mandaba al usuario a re-loguear sin motivo.
    #[test]
    fn a_failed_subprocess_is_unverified_not_rejected() {
        let s = session_status_from_probe(Err("python3: not found".to_string()));
        assert!(!s.valid, "no se pudo comprobar, luego no es 'válida'");
        assert!(
            !s.connected,
            "no se comprobó nada, luego no se afirma conexión"
        );
        assert!(
            s.message.contains("Could not verify"),
            "el mensaje debe distinguir 'no verificable' de 'caducada': {}",
            s.message
        );
        assert!(
            !s.message.contains("expired") && !s.message.contains("invalid"),
            "no debe insinuar caducidad cuando solo falló la comprobación: {}",
            s.message
        );
    }
}
