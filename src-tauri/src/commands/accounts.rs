#[allow(unused_imports)]
use super::*;

// Accounts Commands - submodule of crate::commands
//
// Account management, service connections

// ==============================================
// ACCOUNT MANAGEMENT COMMANDS
// ==============================================

use crate::crypto;
use std::sync::OnceLock;
use tauri::Emitter;

static GLOBAL_APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Store global AppHandle for auth event emission
pub fn set_global_app_handle(handle: tauri::AppHandle) {
    let _ = GLOBAL_APP_HANDLE.set(handle);
}

/// Retrieve global AppHandle if registered
pub fn get_global_app_handle() -> Option<&'static tauri::AppHandle> {
    GLOBAL_APP_HANDLE.get()
}

/// Helper to emit auth state change event across the application
pub fn emit_auth_state_updated(service: &str, action: &str, details: Option<&str>) {
    emit_auth_state_updated_for_account(service, action, None, details);
}

/// Same channel as [`emit_auth_state_updated`] but able to name the ACCOUNT the
/// transition happened on.
///
/// Multi-cuenta: `set_active_account` and `logout_service` act on one row, and
/// "conectado" is ambiguous with several accounts of the same service, so the
/// payload carries `account_id`. Kept as a separate helper (and not as an extra
/// parameter) so the dozens of existing `emit_auth_state_updated` call sites —
/// which have no account at hand — keep compiling unchanged.
pub fn emit_auth_state_updated_for_account(
    service: &str,
    action: &str,
    account_id: Option<i64>,
    details: Option<&str>,
) {
    if let Some(app) = get_global_app_handle() {
        let mut payload = serde_json::json!({
            "service": service,
            "action": action,
        });
        if let Some(id) = account_id {
            payload["account_id"] = serde_json::Value::from(id);
        }
        if let Some(d) = details {
            payload["details"] = serde_json::Value::String(d.to_string());
        }
        let _ = app.emit("auth-state-updated", &payload);
    }
}

/// Service info for frontend
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct ServiceInfo {
    pub id: i64,
    pub name: String,
    pub supports_download: i64,
    pub max_quality: Option<String>,
}

/// Account info for frontend (credentials excluded)
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountInfo {
    pub id: i64,
    pub service_id: i64,
    pub service_name: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub is_active: bool,
    /// Ciclo de vida explícito (issue #85, ADR-0007 decisión 3):
    /// `enabled` | `disabled` | `archived`. Eliminar no es un estado.
    pub state: String,
    pub last_synced: Option<String>,
    pub created_at: Option<String>,
    pub credentials_invalid: bool,
    pub invalid_reason: Option<String>,
    pub last_auth_error: Option<String>,
    /// Secret-free summary of what this account has stored (see
    /// [`summarize_stored_credentials`]). No credential value ever crosses IPC.
    pub credential_state: StoredCredentialState,
    /// Whether this account can stream: `Some(true)` confirmed,
    /// `Some(false)` authenticated without streaming, `None` unknown.
    /// Qobuz hands out a 30-second preview to accounts with `Some(false)`, so
    /// the UI can explain a short download instead of leaving it unexplained.
    pub streaming_entitled: Option<bool>,
}

/// Keys that hold a browser/provider session cookie or session id. They work
/// until the provider invalidates them; the app can never refresh them, which
/// is precisely what the UI must be able to say honestly.
const CREDENTIAL_COOKIE_KEYS: &[&str] = &[
    "arl",
    "sp_dc",
    "sp_key",
    "session_id",
    "browser_cookies",
    "cookies",
    "cookie",
    "cookie_jar",
];

/// Keys that hold a provider API token (not OAuth, not a cookie).
const CREDENTIAL_TOKEN_KEYS: &[&str] = &["user_auth_token", "auth_token", "api_token", "token"];

/// Keys that hold an OAuth access token. A companion `refresh_token` marks the
/// credential as renewable without the user.
const CREDENTIAL_OAUTH_KEYS: &[&str] = &["access_token", "oauth_token"];

/// Keys that hold a user-chosen secret.
const CREDENTIAL_PASSWORD_KEYS: &[&str] = &["password", "passwd", "user_password"];

fn credential_has_value(value: Option<&serde_json::Value>) -> bool {
    match value {
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(serde_json::Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Object(_)) | Some(serde_json::Value::Array(_)) => true,
        Some(serde_json::Value::Null) | None => false,
    }
}

/// Summarize what kind of credential an account stores — NEVER its value.
///
/// Takes the decrypted credentials object (already inside the backend, never
/// returned by this function) and answers, with booleans and an enumerated
/// kind only:
///
/// * is there a username+password, a session cookie, or a token?
/// * can it renew itself (OAuth refresh token) or does it need the user again?
///
/// The result is what lets the UI tell the truth about a cookie-only import:
/// "this account uses a browser session cookie that expires; reconnect to
/// renew it" — without ever printing the cookie, and without claiming a
/// password is recoverable when only a cookie was captured.
///
/// Two shapes must NOT read as several credentials at once, because that would
/// report a cookie-only import as `Mixed` and mislead the user:
///
/// * a cookie (Deezer ARL, Spotify `sp_dc`) is itself a token-shaped secret, so
///   `has_token` stays true for it — but it counts as ONE category.
/// * a credential whose `access_token` is byte-identical to its stored cookie is
///   a duplicated alias (the Deezer bridge saves the ARL under both keys for
///   compatibility), not a second secret — so it is not counted as OAuth. An
///   `access_token` with a companion `refresh_token`, or one that differs from
///   every stored cookie, stays a genuine OAuth access token.
///
/// SECURITY: the returned struct holds no credential material, so serializing
/// it over IPC cannot leak one. Identity metadata is not counted as a secret;
/// recognized secret keys and cookie/password-bearing names are.
pub fn summarize_stored_credentials(creds: Option<&serde_json::Value>) -> StoredCredentialState {
    let Some(obj) = creds.and_then(|c| c.as_object()) else {
        return StoredCredentialState::default();
    };

    let key_present = |keys: &[&str], keyword: Option<&str>| -> bool {
        obj.iter().any(|(name, value)| {
            (keys.contains(&name.as_str())
                || keyword.is_some_and(|word| name.to_ascii_lowercase().contains(word)))
                && credential_has_value(Some(value))
        })
    };

    let has_cookie = key_present(CREDENTIAL_COOKIE_KEYS, Some("cookie"));
    let has_password = key_present(CREDENTIAL_PASSWORD_KEYS, Some("password"));
    let has_api_token = key_present(CREDENTIAL_TOKEN_KEYS, None);
    // Deezer stores its ARL twice (as `arl` and `access_token`) for bridge
    // compatibility. Suppress only that duplicate, not a distinct OAuth token.
    let access_token_is_cookie_alias = obj
        .get("access_token")
        .filter(|value| credential_has_value(Some(value)))
        .is_some_and(|access| {
            obj.iter().any(|(name, value)| {
                (CREDENTIAL_COOKIE_KEYS.contains(&name.as_str())
                    || name.to_ascii_lowercase().contains("cookie"))
                    && value == access
            })
        });
    let has_refresh_token = credential_has_value(obj.get("refresh_token"));
    let has_oauth = CREDENTIAL_OAUTH_KEYS.iter().any(|key| {
        credential_has_value(obj.get(*key))
            && (*key != "access_token" || has_refresh_token || !access_token_is_cookie_alias)
    });
    // `has_token` describes any token-shaped secret, including cookies. Count
    // only distinct credential categories when deciding whether the kind is Mixed.
    let has_token = has_api_token || has_oauth || has_cookie;
    let categories = [has_password, has_cookie, has_oauth || has_api_token]
        .iter()
        .filter(|present| **present)
        .count();

    let kind = if categories == 0 {
        StoredCredentialKind::None
    } else if categories > 1 {
        StoredCredentialKind::Mixed
    } else if has_password {
        StoredCredentialKind::Password
    } else if has_cookie {
        StoredCredentialKind::Cookie
    } else if has_oauth {
        StoredCredentialKind::Oauth
    } else {
        StoredCredentialKind::Token
    };

    let auto_refreshable = credential_has_value(obj.get("refresh_token"))
        || credential_has_value(obj.get("device_code"));
    let has_credential = categories > 0;

    StoredCredentialState {
        kind,
        has_password,
        has_cookie,
        has_token,
        has_credential,
        auto_refreshable,
    }
}

/// Get all supported services
#[tauri::command]
pub async fn get_services(state: State<'_, AppState>) -> Result<Vec<ServiceInfo>, String> {
    let services = sqlx::query_as::<_, ServiceInfo>(
        "SELECT id, name, supports_download, max_quality FROM services ORDER BY name",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(services)
}

/// Get all connected accounts (without credentials)
///
/// `credentials_json` IS read, but only through
/// [`summarize_stored_credentials`], which turns it into the secret-free
/// `credential_state` (kind + booleans). The credential itself never leaves
/// this function, so the IPC payload cannot carry a password, cookie or token.
#[tauri::command]
pub async fn get_accounts(state: State<'_, AppState>) -> Result<Vec<AccountInfo>, String> {
    perform_get_accounts(&state.db).await
}

/// Testable core of `get_accounts`: same contract, no Tauri state needed.
pub async fn perform_get_accounts(db: &sqlx::SqlitePool) -> Result<Vec<AccountInfo>, String> {
    let rows: Vec<(
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
        i64,
        String,
        Option<String>,
        Option<String>,
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    )> = sqlx::query_as(
        r#"SELECT a.id, a.service_id, s.name, a.display_name, a.email, a.is_active, a.state, a.last_synced, a.created_at,
                  IFNULL(a.credentials_invalid, 0) as credentials_invalid, a.invalid_reason, a.last_auth_error,
                  a.credentials_json, a.streaming_entitled
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           ORDER BY s.name, a.created_at"#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let accounts = rows
        .into_iter()
        .map(
            |(
                id,
                service_id,
                service_name,
                display_name,
                email,
                is_active,
                state,
                last_synced,
                created_at,
                credentials_invalid,
                invalid_reason,
                last_auth_error,
                credentials_json,
                streaming_entitled,
            )| {
                let credential_state = credentials_json
                    .as_deref()
                    .and_then(|enc| crypto::decrypt(enc).ok())
                    .and_then(|dec| serde_json::from_str::<serde_json::Value>(&dec).ok())
                    .map(|creds| summarize_stored_credentials(Some(&creds)))
                    .unwrap_or_default();

                AccountInfo {
                    id,
                    service_id,
                    service_name,
                    display_name,
                    email,
                    is_active: is_active != 0,
                    state,
                    last_synced,
                    created_at,
                    credentials_invalid: credentials_invalid != 0,
                    invalid_reason,
                    last_auth_error,
                    credential_state,
                    streaming_entitled: match streaming_entitled {
                        1 => Some(true),
                        0 => Some(false),
                        _ => None,
                    },
                }
            },
        )
        .collect();

    Ok(accounts)
}

/// Vigencia de suscripción de todas las cuentas (90c, #445).
///
/// Superficie aditiva: `get_accounts` conserva su contrato y esta lectura
/// añade el estado, la fecha del proveedor y si la cuenta sigue enrutando
/// descargas. Devuelve también las caducadas: la ficha las muestra con aviso
/// y acción de reautenticar.
#[tauri::command]
pub async fn get_accounts_subscription_validity(
    state: State<'_, AppState>,
) -> Result<Vec<crate::services::account_subscription::SubscriptionValidity>, String> {
    perform_get_accounts_subscription_validity(&state.db).await
}

/// Testable core of `get_accounts_subscription_validity`.
pub async fn perform_get_accounts_subscription_validity(
    db: &sqlx::SqlitePool,
) -> Result<Vec<crate::services::account_subscription::SubscriptionValidity>, String> {
    crate::services::account_subscription::accounts_subscription_validity(db).await
}

/// Estado de pausa/backoff de una cuenta (87b, #449).
///
/// La ficha necesita distinguir una credencial rechazada (la cuenta está
/// pausada hasta reautenticar) de un proveedor no disponible (la cuenta sigue
/// válida y solo espera el backoff). `reason` es el literal estable que pinta
/// la vista; `failure` conserva la taxonomía de #448 para diagnóstico y
/// `retry_at` solo existe cuando hay un reintento programado.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccountPauseInfo {
    pub account_id: i64,
    pub service: String,
    /// `true` solo cuando el trabajo de la cuenta está detenido hasta
    /// reautenticar.
    pub paused: bool,
    /// `invalid_credentials` | `provider_unavailable` | `network`, o `None`.
    pub reason: Option<String>,
    /// Literal de [`syncify_core_domain::account_failure::AccountFailure`].
    pub failure: Option<String>,
    /// Próximo reintento programado, en RFC 3339 UTC.
    pub retry_at: Option<String>,
}

const PAUSE_REASON_INVALID_CREDENTIALS: &str = "invalid_credentials";
const PAUSE_REASON_PROVIDER_UNAVAILABLE: &str = "provider_unavailable";
const PAUSE_REASON_NETWORK: &str = "network";

/// Consulta aditiva de la pausa por cuenta (87b, #449).
#[tauri::command]
pub async fn get_account_pauses(
    state: State<'_, AppState>,
) -> Result<Vec<AccountPauseInfo>, String> {
    let snapshot = crate::sync_scheduler::scheduler_snapshot();
    perform_get_account_pauses(&state.db, &snapshot.accounts).await
}

/// Núcleo testeable de `get_account_pauses`: cruza la marca persistida de
/// credencial inválida con el último fallo del scheduler. La BD manda: una
/// cuenta marcada está pausada aunque el scheduler ya no la tenga en su
/// universo de participación (#448 la excluye hasta reautenticar).
pub async fn perform_get_account_pauses(
    db: &sqlx::SqlitePool,
    scheduled: &[crate::sync_scheduler::AccountScheduleState],
) -> Result<Vec<AccountPauseInfo>, String> {
    use syncify_core_domain::account_failure::AccountFailure;

    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        r#"SELECT a.id, s.name, IFNULL(a.credentials_invalid, 0)
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           ORDER BY a.id"#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read account pauses: {e}"))?;

    let schedule_by_account: std::collections::HashMap<
        i64,
        &crate::sync_scheduler::AccountScheduleState,
    > = scheduled
        .iter()
        .map(|state| (state.account_id, state))
        .collect();

    Ok(rows
        .into_iter()
        .map(|(account_id, service, credentials_invalid)| {
            if credentials_invalid != 0 {
                return AccountPauseInfo {
                    account_id,
                    service,
                    paused: true,
                    reason: Some(PAUSE_REASON_INVALID_CREDENTIALS.to_string()),
                    failure: Some(AccountFailure::AuthExpired.as_str().to_string()),
                    retry_at: None,
                };
            }

            let Some(state) = schedule_by_account.get(&account_id).copied() else {
                return AccountPauseInfo {
                    account_id,
                    service,
                    paused: false,
                    reason: None,
                    failure: None,
                    retry_at: None,
                };
            };
            let Some(failure) = state.last_failure else {
                return AccountPauseInfo {
                    account_id,
                    service,
                    paused: false,
                    reason: None,
                    failure: None,
                    retry_at: None,
                };
            };

            // Un 401 visto por el scheduler antes de que el marcado llegue a
            // la BD también es una credencial rechazada: se presenta con la
            // misma acción de reautenticar, nunca como una caída del proveedor.
            let (paused, reason) = match failure {
                AccountFailure::AuthExpired => {
                    (true, Some(PAUSE_REASON_INVALID_CREDENTIALS.to_string()))
                }
                AccountFailure::ProviderUnavailable => {
                    (false, Some(PAUSE_REASON_PROVIDER_UNAVAILABLE.to_string()))
                }
                AccountFailure::Network => (false, Some(PAUSE_REASON_NETWORK.to_string())),
                AccountFailure::Permanent => (false, None),
            };

            AccountPauseInfo {
                account_id,
                service,
                paused,
                reason,
                failure: Some(failure.as_str().to_string()),
                retry_at: if paused {
                    None
                } else {
                    state.next_run.map(rfc3339_utc)
                },
            }
        })
        .collect())
}

fn rfc3339_utc(time: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Add a new account with encrypted credentials
///
/// Multi-cuenta: la fila se inserta SIEMPRE con `is_active = 1` (import y
/// restore dependen de eso), pero dentro de una transacción que desactiva a las
/// hermanas del mismo servicio. Sin ese paso, añadir una segunda cuenta
/// dejaba dos filas activas y el backend resolvía 'la cuenta activa' de forma
/// arbitraria para el servicio.
#[tauri::command]
pub async fn add_account(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    service_id: i64,
    credentials_json: String,
    display_name: Option<String>,
    email: Option<String>,
) -> Result<i64, String> {
    // Encrypt credentials before storage
    let encrypted = crypto::encrypt(&credentials_json)?;

    let account_id = insert_account_exclusive(
        &state.db,
        service_id,
        &encrypted,
        display_name.as_deref(),
        email.as_deref(),
    )
    .await?;

    tracing::info!(
        "Added account {} for service_id={} (siblings deactivated)",
        account_id,
        service_id
    );

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "service_id": service_id,
            "action": "added",
            "account_id": account_id,
        }),
    );

    Ok(account_id)
}

/// DB half of [`add_account`]: insert the row active AND deactivate its siblings
/// in one transaction. Separate from the command so the invariant is testable
/// without a Tauri AppHandle. Returns the new account id.
pub async fn insert_account_exclusive(
    db: &sqlx::SqlitePool,
    service_id: i64,
    encrypted_credentials: &str,
    display_name: Option<&str>,
    email: Option<&str>,
) -> Result<i64, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;

    let account_id: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts (service_id, credentials_json, display_name, email, is_active, created_at)
           VALUES (?, ?, ?, ?, 1, CURRENT_TIMESTAMP) RETURNING id"#,
    )
    .bind(service_id)
    .bind(encrypted_credentials)
    .bind(display_name)
    .bind(email)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    // Exclusividad: la cuenta recién añadida es la activa del servicio.
    sqlx::query("UPDATE accounts SET is_active = 0 WHERE service_id = ? AND id != ?")
        .bind(service_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;

    Ok(account_id)
}

/// DB half of [`remove_account`]: borra la fila de la cuenta y lo que vive en
/// la KV de ajustes sin FK que lo arrastre (el override del perfil de sync,
/// issue #69). Separado del comando para probarlo sin `AppHandle`.
pub async fn perform_remove_account(db: &sqlx::SqlitePool, account_id: i64) -> Result<(), String> {
    // Eliminar borra también el perfil cifrado del webview (issue #86): el
    // archivo en disco se borra explícito, antes de que la FK CASCADE quite
    // la fila que lo señala.
    if let Err(e) =
        crate::commands::account_profiles::delete_profiles_for_account(db, account_id).await
    {
        tracing::warn!(
            "remove_account: profile of account {} no se pudo borrar: {}",
            account_id,
            e
        );
    }

    // Las dos escrituras van juntas: o se va la cuenta y su KV, o no se va
    // ninguna de las dos.
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    crate::sync::profile::delete_account_profile(&mut *tx, account_id)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;

    Ok(())
}

/// Remove an account
#[tauri::command]
pub async fn remove_account(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<(), String> {
    perform_remove_account(&state.db, account_id).await?;

    tracing::info!("Removed account id={}", account_id);

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "action": "removed",
            "account_id": account_id,
        }),
    );

    Ok(())
}

/// Summary of a per-account sync reset, safe to send over IPC.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountSyncResetSummary {
    pub account_id: i64,
    pub service: String,
    pub library_entries: i64,
    pub playlists: i64,
    pub favorites: i64,
}

/// DB half of [`reset_account_sync_data`]: remove everything a sync imported
/// for ONE account while keeping the account row (and its credentials), so the
/// next sync can re-import from scratch without a re-authentication.
///
/// Account-scoped rows (library entries, playlists, favorites and the import
/// counters) are deleted. Downloads, the queue, the shared tracks/albums/
/// artists and every other account are left untouched.
pub async fn perform_reset_account_sync_data(
    db: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<AccountSyncResetSummary, String> {
    let service_name: Option<String> = sqlx::query_scalar(
        "SELECT s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let Some(service_name) = service_name else {
        return Err("Account not found".to_string());
    };

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;

    let library_entries = sqlx::query("DELETE FROM library_entries WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected() as i64;

    // Cross-service playlist links are account-scoped; delete them explicitly
    // before the playlists they may point at.
    sqlx::query("DELETE FROM playlist_sources WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // playlist_tracks and the remaining playlist_sources rows cascade with
    // their playlist (ON DELETE CASCADE).
    let playlists = sqlx::query("DELETE FROM playlists WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected() as i64;

    let favorites = sqlx::query("DELETE FROM favorites WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected() as i64;

    sqlx::query("DELETE FROM account_import_counts WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // The favorites cache is service-scoped, not account-scoped: clearing it
    // only forces the next favorites read to refresh. It never deletes rows of
    // sibling accounts.
    sqlx::query("DELETE FROM favorites_cache WHERE service_name = ?")
        .bind(service_name.to_lowercase())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query("UPDATE accounts SET last_synced = NULL WHERE id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;

    tracing::info!(
        account_id,
        service = %service_name,
        library_entries,
        playlists,
        favorites,
        "Account sync data reset (account and credentials preserved)"
    );

    Ok(AccountSyncResetSummary {
        account_id,
        service: service_name,
        library_entries,
        playlists,
        favorites,
    })
}

/// Remove one account's imported data so the next sync re-imports from zero.
/// Keeps the account, its credentials, downloads and every other account.
#[tauri::command]
pub async fn reset_account_sync_data(
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<AccountSyncResetSummary, String> {
    perform_reset_account_sync_data(&state.db, account_id).await
}

// ==============================================
// ACCOUNT IDENTITY (email / username per account)
// ==============================================

/// Identity a provider is willing to reveal for a stored session.
///
/// Both fields are optional and always validated before reaching the database:
/// identity is shown next to the account, so a bridge artifact or an opaque id
/// here would make two accounts indistinguishable (the exact problem this
/// module exists to fix).
#[derive(Debug, Clone, Default)]
pub struct ProviderIdentity {
    pub display_name: Option<String>,
    pub email: Option<String>,
}

/// Syntactically plausible email for display as account identity.
///
/// Deliberately conservative: the goal is rejecting bridge artifacts and
/// opaque ids, not implementing RFC 5322. Shared by every service so a wrong
/// value can never collide with — or split — an account.
pub fn plausible_identity_email(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 254 || trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let (local, domain) = trimmed.split_once('@')?;
    if local.is_empty() || domain.is_empty() || !domain.contains('.') {
        return None;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return None;
    }
    // Lowercased for consistency with `upsert_service_account`: `UNIQUE
    // (service_id, email)` is case-sensitive, so the same account must never
    // land twice by casing.
    Some(trimmed.to_lowercase())
}

/// A row needs an identity refresh when it is still indistinguishable from its
/// siblings: no email and the generic fallback name ("Qobuz User") or nothing.
///
/// A real name already tells accounts apart, and a custom name is the user's
/// decision — both are left alone.
pub fn identity_needs_refresh(
    service: &str,
    display_name: Option<&str>,
    email: Option<&str>,
    custom: bool,
) -> bool {
    if custom {
        return false;
    }
    let has_email = email.map(str::trim).is_some_and(|value| !value.is_empty());
    let name = display_name.unwrap_or("").trim();
    let generic = format!("{} User", service);
    let name_is_generic = name.is_empty() || name.eq_ignore_ascii_case(&generic);
    name_is_generic && !has_email
}

/// Resolve the identity a provider reports for stored credentials.
///
/// Best effort by design: every arm may fail (provider down, token without a
/// profile scope) and the caller treats an Err as "still unknown", never as an
/// account problem. Resolved values are never logged.
pub async fn resolve_provider_identity(
    service_name: &str,
    credentials: &serde_json::Value,
) -> Result<ProviderIdentity, String> {
    match service_name.to_ascii_lowercase().as_str() {
        "soundcloud" => {
            let token = credentials
                .get("oauth_token")
                .or_else(|| credentials.get("access_token"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("missing SoundCloud OAuth token")?;
            let client = crate::services::SoundCloudClient::new(token.to_string());
            let user = client.get_current_user().await?;
            let name = user.display_name().trim();
            Ok(ProviderIdentity {
                display_name: (!name.is_empty()).then(|| name.to_string()),
                email: None,
            })
        }
        "tidal" => {
            let access_token = credentials
                .get("access_token")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("missing Tidal access token")?;
            let user_id = credentials
                .get("user_id")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty())
                .ok_or("missing Tidal user id")?;
            let country = credentials
                .get("country_code")
                .and_then(|v| v.as_str())
                .unwrap_or("US");
            let client = crate::services::TidalClient::new(access_token.to_string())
                .with_user(user_id, country.to_string());
            let profile = client.get_user_profile().await?;
            Ok(ProviderIdentity {
                display_name: profile.best_display_name(),
                email: profile.email.as_deref().and_then(plausible_identity_email),
            })
        }
        "deezer" => {
            let arl = credentials
                .get("arl")
                .or_else(|| credentials.get("access_token"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("missing Deezer ARL")?;
            let mut client = crate::services::DeezerClient::new(arl.to_string());
            client.init().await.map_err(|e| e.to_string())?;
            Ok(ProviderIdentity {
                display_name: client.user_display_name().map(str::to_string),
                email: client.user_email().and_then(plausible_identity_email),
            })
        }
        "qobuz" => {
            // 1) The bridge already captured the login-form username and, when
            //    it could, the real email from `user/get`. No network needed.
            let mut email = credentials
                .get("email")
                .and_then(|v| v.as_str())
                .and_then(plausible_identity_email);
            let mut display_name = credentials
                .get("display_name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && !s.eq_ignore_ascii_case("browser_session")
                        && plausible_identity_email(s).is_none()
                })
                .map(str::to_string);
            // 2) Best effort: ask the API with the stored token.
            let token = ["user_auth_token", "auth_token", "access_token"]
                .iter()
                .find_map(|key| credentials.get(key).and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|t| !t.is_empty());
            if let Some(token) = token {
                let client = crate::services::qobuz::QobuzClient::new_with_token(
                    crate::services::qobuz::get_qobuz_app_id(),
                    crate::services::qobuz::get_qobuz_app_secret(),
                    token.to_string(),
                );
                if let Ok(profile) = client.get_user_profile().await {
                    if email.is_none() {
                        email = profile
                            .email
                            .as_deref()
                            .and_then(plausible_identity_email)
                            .or_else(|| {
                                profile.login.as_deref().and_then(plausible_identity_email)
                            });
                    }
                    if display_name.is_none() {
                        display_name = profile
                            .display_name
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                profile
                                    .login
                                    .filter(|l| plausible_identity_email(l).is_none())
                            });
                    }
                }
            }
            Ok(ProviderIdentity {
                display_name,
                email,
            })
        }
        // Spotify's native PKCE login already stores email + display_name, and
        // Apple Music exposes no profile at all (the bridge captures the Apple
        // ID email during sign-in when it can).
        _ => Ok(ProviderIdentity::default()),
    }
}

/// Persist a resolved identity on one account, honouring two product rules:
/// a custom name is never overwritten, a real name is never replaced, and the
/// email only fills an empty slot. Returns true when the row changed.
pub async fn apply_provider_identity(
    db: &sqlx::SqlitePool,
    account_id: i64,
    identity: &ProviderIdentity,
) -> Result<bool, String> {
    let row: Option<(String, Option<String>, Option<String>, i64)> = sqlx::query_as(
        r#"SELECT s.name, a.display_name, a.email, IFNULL(a.display_name_custom, 0)
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE a.id = ?"#,
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let Some((service, display_name, email, custom)) = row else {
        return Err("Account not found".to_string());
    };

    let generic_name = format!("{} User", service);
    let current_name = display_name.unwrap_or_default();
    let name_is_generic =
        current_name.trim().is_empty() || current_name.trim().eq_ignore_ascii_case(&generic_name);

    let new_name: Option<String> = if custom != 0 || !name_is_generic {
        None
    } else {
        identity
            .display_name
            .as_deref()
            .map(|candidate| {
                crate::commands::sanitize_visible_display_name(Some(candidate), None, || {
                    generic_name.clone()
                })
            })
            .filter(|resolved| !resolved.eq_ignore_ascii_case(&generic_name))
    };

    let has_email = email
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    let new_email: Option<String> = if has_email {
        None
    } else {
        identity.email.as_deref().and_then(plausible_identity_email)
    };

    if new_name.is_none() && new_email.is_none() {
        return Ok(false);
    }

    sqlx::query(
        r#"UPDATE accounts
           SET display_name = COALESCE(?, display_name),
               email = COALESCE(?, email)
           WHERE id = ?"#,
    )
    .bind(new_name.as_deref())
    .bind(new_email.as_deref())
    .bind(account_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    tracing::info!(
        account_id,
        "Account identity refreshed from provider (values not logged)"
    );
    Ok(true)
}

/// Result of one automatic identity pass, safe to send over IPC.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IdentityRefreshSummary {
    pub checked: i64,
    pub updated: i64,
    pub unresolved: i64,
}

/// Refresh the identity of every account that is still indistinguishable from
/// its siblings. Runs at most once per app session from the accounts view.
///
/// Only rows with viable credentials are probed; a provider that says nothing
/// leaves the account untouched and is retried on the next pass.
pub async fn perform_refresh_account_identities(
    db: &sqlx::SqlitePool,
) -> Result<IdentityRefreshSummary, String> {
    let rows: Vec<(
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    )> = sqlx::query_as(
        r#"SELECT a.id, s.name, a.display_name, a.email, a.credentials_json,
                      IFNULL(a.display_name_custom, 0)
               FROM accounts a
               JOIN services s ON s.id = a.service_id
               WHERE a.credentials_json IS NOT NULL
                 AND TRIM(a.credentials_json) != ''
                 AND IFNULL(a.credentials_invalid, 0) = 0
               ORDER BY s.name, a.id"#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let mut summary = IdentityRefreshSummary {
        checked: 0,
        updated: 0,
        unresolved: 0,
    };

    for (account_id, service, display_name, email, credentials_json, custom) in rows {
        if !identity_needs_refresh(
            &service,
            display_name.as_deref(),
            email.as_deref(),
            custom != 0,
        ) {
            continue;
        }
        summary.checked += 1;

        let credentials = credentials_json
            .as_deref()
            .and_then(|enc| crypto::decrypt(enc).ok())
            .and_then(|dec| serde_json::from_str::<serde_json::Value>(&dec).ok());
        let Some(credentials) = credentials else {
            summary.unresolved += 1;
            continue;
        };

        match resolve_provider_identity(&service, &credentials).await {
            Ok(identity) => match apply_provider_identity(db, account_id, &identity).await {
                Ok(true) => summary.updated += 1,
                Ok(false) => summary.unresolved += 1,
                Err(err) => {
                    tracing::debug!(account_id, "identity refresh write failed: {err}");
                    summary.unresolved += 1;
                }
            },
            Err(err) => {
                tracing::debug!(
                    account_id,
                    service = %service,
                    "identity refresh unresolved: {err}"
                );
                summary.unresolved += 1;
            }
        }
    }

    tracing::info!(
        checked = summary.checked,
        updated = summary.updated,
        unresolved = summary.unresolved,
        "Account identity refresh finished"
    );
    Ok(summary)
}

/// Refresh account identities from the providers (accounts view, once per
/// session). Returns counts only; the UI refetches when `updated > 0`.
#[tauri::command]
pub async fn refresh_account_identities(
    state: State<'_, AppState>,
) -> Result<IdentityRefreshSummary, String> {
    perform_refresh_account_identities(&state.db).await
}

/// DB half of [`set_account_display_name`].
pub async fn perform_set_account_display_name(
    db: &sqlx::SqlitePool,
    account_id: i64,
    name: &str,
) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Account name cannot be empty".to_string());
    }
    if trimmed.chars().count() > 128 {
        return Err("Account name is too long (max 128 characters)".to_string());
    }

    let affected =
        sqlx::query("UPDATE accounts SET display_name = ?, display_name_custom = 1 WHERE id = ?")
            .bind(trimmed)
            .bind(account_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected();

    if affected == 0 {
        return Err("Account not found".to_string());
    }
    Ok(())
}

/// Mark one account with a user-chosen name. The custom flag makes the choice
/// survive logins and the automatic identity refresh.
#[tauri::command]
pub async fn set_account_display_name(
    state: State<'_, AppState>,
    account_id: i64,
    name: String,
) -> Result<(), String> {
    perform_set_account_display_name(&state.db, account_id, &name).await
}

/// Get decrypted credentials for an account (internal Rust backend use only; not exposed via IPC)
#[allow(dead_code)] // Cubierta por `tests/account_credentials_ipc_hygiene_test.rs` (el IPC no la expone).
pub async fn get_internal_account_credentials(
    pool: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<String, String> {
    let encrypted: Option<(Option<String>,)> =
        sqlx::query_as("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;

    match encrypted {
        Some((Some(creds),)) if !creds.trim().is_empty() => match crypto::decrypt(&creds) {
            Ok(decrypted) => Ok(decrypted),
            Err(e)
                if e.contains("Decryption error")
                    || e.contains("aead")
                    || e.contains("Base64 decode error")
                    || e.contains("too short") =>
            {
                tracing::error!(
                    "Decryption error for account {}: {}. Clearing credentials.",
                    account_id,
                    e
                );
                let _ = crate::db::write_or_log(
                    "clear_corrupted_credentials",
                    sqlx::query("UPDATE accounts SET credentials_json = NULL WHERE id = ?")
                        .bind(account_id)
                        .execute(pool),
                )
                .await;
                Err("Service credentials expired. Please reconnect your account.".to_string())
            }
            Err(e) => Err(e),
        },
        Some(_) => Err("Credentials missing for account".into()),
        None => Err("Account not found".into()),
    }
}

/// Ordering weight for a stored `streaming_entitled` tri-state.
///
/// 1 = the account can stream, 0 = authenticated but without streaming, and
/// -1 = never determined (accounts predating migration 0095, or providers that
/// don't report it). `Unknown` deliberately weighs more than `NoStreaming`: an
/// account whose entitlement we don't know may still be perfectly usable, and
/// demoting it would break accounts that worked before the column existed.
fn entitlement_rank(stored: Option<i64>) -> u8 {
    match stored {
        Some(1) => 2,
        Some(0) => 0,
        _ => 1,
    }
}

/// One row of the fallback query, as `get_service_fallback_account_ids` reads it:
/// (id, is_active, credentials_invalid, streaming_entitled).
type AccountFallbackRow = (i64, i64, i64, Option<i64>);

/// Sort key: invalid credentials last, then the account that can actually
/// stream, then active, then newest. Pure, so the ordering is testable without
/// a database.
fn account_fallback_sort_key(row: &AccountFallbackRow) -> (u8, u8, i64, i64) {
    let (id, is_active, invalid, entitled) = *row;
    (invalid as u8, entitlement_rank(entitled), is_active, id)
}

/// Extract the Qobuz streaming entitlement from a login payload.
///
/// A credential-backed `user/login` response may contain `user.credential`, whose
/// `lossless_streaming` / `hires_streaming` / `hires_purchases_streaming` flags say
/// whether this specific account can stream. An account that authenticates fine
/// but has no streaming entitlement gets a valid URL for a 30-second preview from
/// `track/getFileUrl`, which is exactly the failure this guards against.
///
/// Returns `None` when the provider said nothing usable, which callers must store
/// as "unknown" (`-1`) rather than "not entitled": an absent flag is not evidence.
pub fn qobuz_streaming_entitlement(credentials: &serde_json::Value) -> Option<bool> {
    let credential = credentials.get("credential")?;
    let flags: Vec<bool> = [
        "lossless_streaming",
        "hires_streaming",
        "hires_purchases_streaming",
    ]
    .iter()
    .filter_map(|key| credential.get(key).and_then(|v| v.as_bool()))
    .collect();

    if flags.is_empty() {
        // A credential block without any of the three keys is not evidence of
        // anything: answering "no streaming" here would demote an account just
        // because the payload shape differed.
        return None;
    }
    Some(flags.iter().any(|flag| *flag))
}

#[cfg(test)]
mod entitlement_tests {
    use super::*;

    #[test]
    fn qobuz_entitlement_reads_any_streaming_flag() {
        // Sanitized login fixtures: Rust's legacy login reads user.auth_token;
        // Python's login reads top-level user_auth_token. Both carry user.credential.
        let legacy = serde_json::json!({"user": {"auth_token": "fixture-token", "credential": {"lossless_streaming": true}}});
        let python = serde_json::json!({"user_auth_token": "fixture-token", "user": {"credential": {"hires_streaming": true}}});
        assert_eq!(qobuz_streaming_entitlement(&legacy["user"]), Some(true));
        assert_eq!(qobuz_streaming_entitlement(&python["user"]), Some(true));
        let token_only = serde_json::json!({"user_auth_token": "fixture-token"});
        assert_eq!(qobuz_streaming_entitlement(&token_only["user"]), None);
        let base = |cred: serde_json::Value| serde_json::json!({ "credential": cred });

        assert_eq!(
            qobuz_streaming_entitlement(&base(serde_json::json!({
                "lossless_streaming": true
            }))),
            Some(true)
        );
        assert_eq!(
            qobuz_streaming_entitlement(&base(serde_json::json!({
                "lossless_streaming": false,
                "hires_streaming": true
            }))),
            Some(true)
        );
        assert_eq!(
            qobuz_streaming_entitlement(&base(serde_json::json!({
                "hires_purchases_streaming": true
            }))),
            Some(true)
        );
        // Authenticated but on a plan without streaming: the preview case.
        assert_eq!(
            qobuz_streaming_entitlement(&base(serde_json::json!({
                "lossless_streaming": false,
                "hires_streaming": false
            }))),
            Some(false)
        );
    }

    #[test]
    fn qobuz_entitlement_is_unknown_when_provider_is_silent() {
        // No credential block, or one without any of the three flags: the honest
        // answer is "unknown", never a guess.
        assert_eq!(qobuz_streaming_entitlement(&serde_json::json!({})), None);
        assert_eq!(
            qobuz_streaming_entitlement(&serde_json::json!({ "credential": {} })),
            None
        );
    }
}

#[cfg(test)]
mod fallback_order_tests {
    use super::*;

    fn order(mut rows: Vec<AccountFallbackRow>) -> Vec<i64> {
        rows.sort_by(|a, b| {
            let ka = account_fallback_sort_key(a);
            let kb = account_fallback_sort_key(b);
            // invalid ASC, entitlement rank DESC, active DESC, id DESC
            ka.0.cmp(&kb.0)
                .then_with(|| kb.1.cmp(&ka.1))
                .then_with(|| kb.2.cmp(&ka.2))
                .then_with(|| kb.3.cmp(&ka.3))
        });
        rows.into_iter().map(|r| r.0).collect()
    }

    #[test]
    fn ordering_prefers_entitled_then_unknown_then_not_entitled() {
        // ids chosen so that a naive `id DESC` sort would produce the reverse.
        let rows = vec![
            (10, 1, 0, Some(0)),  // no streaming, newest
            (11, 1, 0, Some(-1)), // unknown
            (12, 1, 0, Some(1)),  // entitled, oldest
        ];
        assert_eq!(order(rows), vec![12, 11, 10]);
    }

    #[test]
    fn invalid_credentials_always_sort_last() {
        // The entitled-but-invalid row must lose to the valid unknown one:
        // credentials_invalid is the primary key, entitlement only breaks ties
        // among valid accounts.
        let rows = vec![
            (20, 1, 1, Some(1)),  // invalid, entitled
            (21, 1, 0, Some(-1)), // valid, unknown
        ];
        assert_eq!(order(rows), vec![21, 20]);
    }

    #[test]
    fn active_and_id_desc_still_break_ties() {
        let rows = vec![
            (30, 0, 0, Some(1)), // entitled but inactive
            (31, 1, 0, Some(1)), // entitled and active
        ];
        assert_eq!(order(rows), vec![31, 30]);

        // Same entitlement and active flag: newest first.
        let rows = vec![(40, 1, 0, Some(1)), (41, 1, 0, Some(1))];
        assert_eq!(order(rows), vec![41, 40]);
    }

    #[test]
    fn entitlement_rank_maps_all_three_states() {
        assert_eq!(entitlement_rank(Some(1)), 2);
        assert_eq!(entitlement_rank(Some(0)), 0);
        // Unknown, and "no row value at all", are both the middle weight.
        assert_eq!(entitlement_rank(Some(-1)), 1);
        assert_eq!(entitlement_rank(None), 1);
    }
}

/// Query account IDs for a service in fallback priority order:
/// 1. The preferred account ID (if specified and exists for this service)
/// 2. Valid accounts with `credentials_invalid = 0`, ordered by streaming
///    entitlement (`Streaming` → `Unknown` → `NoStreaming`), then active
///    (`is_active = 1`), then newest (`id DESC`)
/// 3. Accounts with `credentials_invalid = 1` as last resort, same rest of order
///
/// Entitlement only reorders the list; it never removes a candidate. See
/// [`entitlement_rank`] for why `Unknown` sorts above `NoStreaming`.
///
/// This does NOT mutate `is_active` in SQLite, keeping the single-active-account
/// invariant intact (`commands/accounts.rs:225, 524`) while allowing the download pipeline
/// to fall back between multiple accounts in-memory at the request layer.
pub async fn get_service_fallback_account_ids(
    db: &sqlx::SqlitePool,
    service_name: &str,
    preferred_account_id: Option<i64>,
) -> Result<Vec<i64>, String> {
    // #443: una suscripción no vigente deja de enrutar descargas (ADR-0007
    // decisión 8); el predicado es de `account_subscription`.
    let query = format!(
        r#"
        SELECT a.id, a.is_active, IFNULL(a.credentials_invalid, 0) as credentials_invalid,
               a.streaming_entitled
        FROM accounts a
        JOIN services s ON s.id = a.service_id
        WHERE LOWER(s.name) = LOWER(?)
          -- #85 ciclo de vida: una cuenta desactivada o archivada deja de
          -- participar en sync y descargas, también en el orden de fallback
          -- que consumen los puentes de descarga.
          AND a.state = 'enabled'
          -- #91: una cuenta con la sesión cerrada no descarga hasta
          -- reautenticar (ADR-0007 decisión 9).
          -- #448: una credencial rechazada se ordena al final y el resolver la
          -- rechaza con `AccountReconnectRequired`; el claim del worker pausa
          -- el servicio entero solo cuando TODAS las cuentas están inválidas.
          AND IFNULL(a.invalid_reason, '') <> 'logged_out'
          AND {routes}
        "#,
        routes = crate::services::account_subscription::ROUTES_DOWNLOADS_SQL,
    );
    let rows: Vec<AccountFallbackRow> = sqlx::query_as(&query)
        .bind(service_name)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

    // Ordered here rather than in SQL: a single ORDER BY that has to invert a
    // -1/0/1 tri-state AND put invalid rows last reads worse than this, and the
    // list is per service, not per library.
    let mut ranked: Vec<AccountFallbackRow> = rows;
    ranked.sort_by(|a, b| {
        let ka = account_fallback_sort_key(a);
        let kb = account_fallback_sort_key(b);
        ka.0.cmp(&kb.0)
            .then_with(|| kb.1.cmp(&ka.1))
            .then_with(|| kb.2.cmp(&ka.2))
            .then_with(|| kb.3.cmp(&ka.3))
    });

    let mut account_ids = Vec::with_capacity(ranked.len());
    if let Some(pref_id) = preferred_account_id {
        if ranked.iter().any(|(id, ..)| *id == pref_id) {
            account_ids.push(pref_id);
        }
    }

    for (id, ..) in ranked {
        if !account_ids.contains(&id) {
            account_ids.push(id);
        }
    }

    Ok(account_ids)
}

/// Update account's last synced time
#[tauri::command]
pub async fn update_account_sync_time(
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
        .bind(account_id)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Resultado de la comprobación de credenciales al arrancar (ADR-0007
/// decisión 10): cuentas que quedan «sin sesión» y cuentas que recuperan la
/// sesión porque la clave volvió a estar disponible.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct CredentialHealthReport {
    /// Cuentas cuyas credenciales no descifran con la clave activa.
    pub undecryptable_account_ids: Vec<i64>,
    pub undecryptable_services: Vec<String>,
    /// Cuentas que vuelven a descifrar y recuperan la sesión. Solo se
    /// recuperan marcas de daño de clave, nunca rechazos del proveedor.
    pub recovered_account_ids: Vec<i64>,
    pub recovered_services: Vec<String>,
}

/// Detecta credenciales que no descifran con la clave activa sin borrar nada.
///
/// Es el camino único que comparten el arranque (`main.rs`) y el comando
/// [`purge_stale_credentials`]. Una clave distinta (base de datos restaurada en
/// otra máquina) o una ausente (el keychain no devuelve la clave y el arranque
/// genera una nueva) se traducen en un fallo de descifrado por cuenta: la app
/// sigue usable, la fila y su biblioteca se conservan y la cuenta queda «sin
/// sesión» (`credentials_invalid = 1`) a la espera de reautenticar. No se
/// inventan credenciales ni se borran.
///
/// La recuperación solo levanta marcas de daño de clave (`invalid_reason` y
/// `last_auth_error` nulos). Un 401/403 del proveedor también deja la cuenta
/// «sin sesión», pero su credencial SÍ descifra y ese latch no se toca aquí.
pub async fn detect_undecryptable_credentials(
    db: &sqlx::SqlitePool,
) -> Result<CredentialHealthReport, String> {
    let rows: Vec<(i64, String, String, i64, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT a.id, s.name, a.credentials_json, IFNULL(a.credentials_invalid, 0),
                  a.invalid_reason, a.last_auth_error
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE a.credentials_json IS NOT NULL AND TRIM(a.credentials_json) != ''"#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error while checking credentials: {}", e))?;

    let mut report = CredentialHealthReport::default();

    for (account_id, service_name, ciphertext, invalid, invalid_reason, last_auth_error) in rows {
        match crypto::decrypt(&ciphertext) {
            Ok(_) => {
                // Solo se recupera lo que marcó un daño de clave. Un rechazo
                // del proveedor tiene last_auth_error/invalid_reason y su
                // credencial descifra igualmente: no debe des-marcarse aquí.
                if invalid == 0 || invalid_reason.is_some() || last_auth_error.is_some() {
                    continue;
                }
                let applied = crate::db::write_or_log(
                    "detect_undecryptable_credentials::recover",
                    sqlx::query("UPDATE accounts SET credentials_invalid = 0 WHERE id = ?")
                        .bind(account_id)
                        .execute(db),
                )
                .await;
                if applied.is_some() {
                    tracing::info!(
                        "Account {} ({}) credentials decrypt again; session recovered",
                        account_id,
                        service_name
                    );
                    report.recovered_account_ids.push(account_id);
                    report.recovered_services.push(service_name);
                }
            }
            Err(e) => {
                if invalid == 0 {
                    let applied = crate::db::write_or_log(
                        "detect_undecryptable_credentials::flag",
                        sqlx::query("UPDATE accounts SET credentials_invalid = 1 WHERE id = ?")
                            .bind(account_id)
                            .execute(db),
                    )
                    .await;
                    if applied.is_none() {
                        continue;
                    }
                }
                tracing::warn!(
                    "Account {} ({}) cannot be decrypted with the active key: {}. \
                     It stays without session and can re-authenticate.",
                    account_id,
                    service_name,
                    e
                );
                report.undecryptable_account_ids.push(account_id);
                report.undecryptable_services.push(service_name);
            }
        }
    }

    Ok(report)
}

/// Purge accounts with irrecoverable credentials (aeadError).
///
/// Called at startup and available as a Tauri command.
/// When switching machines, the OS Keychain key changes, making all
/// credentials encrypted on the old machine undecryptable.
/// This function detects and flags those accounts so the UI correctly shows
/// them as «sin sesión» (reauth needed) instead of "connected" with an
/// aeadError on every import attempt. The account and its library are kept.
///
/// Returns: (purged_count, vec of purged service names)
#[tauri::command]
pub async fn purge_stale_credentials(
    state: State<'_, AppState>,
) -> Result<(u32, Vec<String>), String> {
    tracing::info!("purge_stale_credentials: checking for irrecoverable credentials");

    let report = detect_undecryptable_credentials(&state.db).await?;

    if !report.recovered_services.is_empty() {
        tracing::info!(
            "Recovered {} account(s) whose credentials decrypt again ({:?}).",
            report.recovered_services.len(),
            report.recovered_services
        );
    }

    if report.undecryptable_account_ids.is_empty() {
        tracing::info!("All account credentials are valid — no purge needed");
        return Ok((0, Vec::new()));
    }

    let purged_count = report.undecryptable_account_ids.len() as u32;
    tracing::info!(
        "Flagged {} stale account(s): {:?}. Re-authentication required.",
        purged_count,
        report.undecryptable_services
    );
    emit_auth_state_updated("all", "stale_credentials_purged", None);

    Ok((purged_count, report.undecryptable_services))
}

/// Toggle account active status
///
/// Multi-cuenta:
///   * `is_active = true` delega en [`set_active_account`]: activar una cuenta
///     es un CAMBIO DE CUENTA y, dentro de la misma transacción, desactiva a sus
///     hermanas del servicio. Activar sin ese paso es lo que dejaba servicios
///     con dos o más filas activas.
///   * `is_active = false` conserva el camino anterior y permite quedar con cero
///     cuentas activas: es la forma de "silenciar" un servicio. Si se desactiva la
///     ÚNICA cuenta activa del servicio, el servicio se queda sin cuenta que
///     usar hasta que se active alguna.
///
/// La firma no cambia: la UI existente (ServiceCard, SettingsServices) sigue
/// llamando a este comando.
#[tauri::command]
pub async fn toggle_account_active<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    account_id: i64,
    is_active: bool,
) -> Result<(), String> {
    if is_active {
        return set_active_account(app, state, account_id).await;
    }

    sqlx::query("UPDATE accounts SET is_active = ? WHERE id = ?")
        .bind(0)
        .bind(account_id)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "action": "toggled",
            "account_id": account_id,
            "is_active": is_active,
        }),
    );

    Ok(())
}

/// Make `account_id` THE active account of its service ("usar esta cuenta").
///
/// Multi-cuenta: activa la fila y desactiva a sus hermanas del mismo servicio en
/// UNA transacción, que es la forma de mantener el invariante 'exactamente una
/// activa por servicio' que asumen todos los resolvedores del backend
/// (`is_active = 1 ORDER BY id DESC LIMIT 1`). Desactivar a las hermanas antes
/// que activar la nueva dejaría una ventana en la que el servicio no tiene
/// cuenta activa.
///
/// Emite `auth-state-updated` con action "activated" y `account_id` mediante
/// `app.emit` directo (mismo canal que add_account/toggle_account_active):
/// [`emit_auth_state_updated`] tiene firma fija (service, action, details) y no
/// puede llevar la cuenta.
///
/// Nota de refresco: el ÚNICO oyente de este evento en la UI hoy es
/// `AccountsView.vue`; App.vue y StatusBar no lo escuchan, así que las demás
/// vistas verán el cambio cuando hagan su propio fetchData/polling.
#[tauri::command]
pub async fn set_active_account<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<(), String> {
    let service_id = activate_account_exclusive(&state.db, account_id).await?;

    // The payload keeps the `service` key every other emission on this channel
    // carries (see `emit_auth_state_updated`), so a future listener can filter by
    // service without having to map account_id back to it.
    let service_name: String = sqlx::query_scalar("SELECT name FROM services WHERE id = ?")
        .bind(service_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();

    tracing::info!(
        "Activated account {} (service_id={}); siblings deactivated",
        account_id,
        service_id
    );

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "service": service_name,
            "action": "activated",
            "account_id": account_id,
            "is_active": true,
        }),
    );

    Ok(())
}

/// DB half of [`set_active_account`] (and of `toggle_account_active(true)`).
///
/// Separate from the command so the exclusivity invariant is testable without a
/// Tauri AppHandle. Returns the `service_id` of the activated account.
pub async fn activate_account_exclusive(
    db: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<i64, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin account activation: {}", e))?;

    let service_id: i64 = sqlx::query_scalar("SELECT service_id FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Account {} not found", account_id))?;

    sqlx::query("UPDATE accounts SET is_active = 1 WHERE id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query("UPDATE accounts SET is_active = 0 WHERE service_id = ? AND id != ?")
        .bind(service_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit account activation: {}", e))?;

    Ok(service_id)
}

// ============================================================
// Ciclo de vida de cuenta (issue #85, ADR-0007 decisión 3)
// ============================================================

/// Estado habilitado: sincroniza, descarga y es visible.
pub const ACCOUNT_STATE_ENABLED: &str = "enabled";
/// Estado desactivado: conserva todo pero detiene sync y descargas.
pub const ACCOUNT_STATE_DISABLED: &str = "disabled";
/// Estado archivado: como desactivado y además oculto de la vista principal.
pub const ACCOUNT_STATE_ARCHIVED: &str = "archived";

/// `accounts.invalid_reason` de una cuenta cuya sesión cerró el usuario (#91,
/// ADR-0007 decisión 9). La cuenta y su biblioteca se conservan; la ficha
/// ofrece reautenticar y el gate de sync/descargas la rechaza hasta entonces.
pub const INVALID_REASON_LOGGED_OUT: &str = "logged_out";

/// Los tres estados del ciclo de vida; eliminar no es un estado, la fila desaparece.
pub fn is_valid_account_state(state: &str) -> bool {
    matches!(
        state,
        ACCOUNT_STATE_ENABLED | ACCOUNT_STATE_DISABLED | ACCOUNT_STATE_ARCHIVED
    )
}

/// Gate de sync (#85): una cuenta con ciclo de vida distinto de `enabled` no
/// sincroniza. Una cuenta inexistente NO se rechaza aquí: la validación de
/// existencia sigue en cada camino (auth-status, service_of_account) con sus
/// errores propios.
///
/// #91: una cuenta cuya sesión se cerró tampoco sincroniza hasta reautenticar
/// (ADR-0007 decisión 9). El estado de ciclo de vida sigue siendo el mismo;
/// «sin sesión» es la marca `invalid_reason = logged_out`.
///
/// #444: es la puerta por la que pasa todo sync por cuenta (`start_sync_run`
/// y el sync con cuenta explícita), así que una cuenta que la cruza refresca
/// aquí su suscripción si la última lectura tiene 24 h o más (ADR-0007
/// decisión 8). Best effort: el refresco nunca hace fallar el sync.
pub async fn ensure_account_can_sync(db: &sqlx::SqlitePool, account_id: i64) -> Result<(), String> {
    ensure_account_can_sync_with(
        db,
        account_id,
        &crate::commands::account_subscription_refresh::ProductionSubscriptionReader,
    )
    .await
}

/// [`ensure_account_can_sync`] con el lector de suscripción inyectado.
pub async fn ensure_account_can_sync_with(
    db: &sqlx::SqlitePool,
    account_id: i64,
    reader: &dyn crate::commands::account_subscription_refresh::SubscriptionReader,
) -> Result<(), String> {
    use crate::commands::account_subscription_refresh as subscription;
    // #448 (ADR-0007 decisiones 4 y 12): una credencial rechazada marca la
    // cuenta y PAUSA su sync hasta reautenticar. La comprobación vive aquí —y
    // no en cada brazo del motor— para que el camino manual y el programado
    // compartan la misma puerta y una credencial inválida no entre en bucle.
    let row: Option<(String, Option<String>, i64)> = sqlx::query_as(
        "SELECT COALESCE(state, 'enabled'), invalid_reason, IFNULL(credentials_invalid, 0) \
         FROM accounts WHERE id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    match row {
        None => Ok(()),
        Some((state, _, _)) if state != ACCOUNT_STATE_ENABLED => Err(format!(
            "AccountDisabled: account {} is '{}' and cannot sync; enable it first",
            account_id, state
        )),
        Some((_, Some(reason), _)) if reason == INVALID_REASON_LOGGED_OUT => Err(format!(
            "AccountSessionClosed: account {} has no session; reauthenticate it",
            account_id
        )),
        // `RequiresAuth:` primero: es el prefijo que reconoce la UI y el que
        // mapea los caminos del motor. El token de la taxonomía (#448) va
        // detrás para logs y diagnóstico sin romper ese contrato.
        Some((_, _, invalid)) if invalid != 0 => Err(format!(
            "RequiresAuth: AccountAuthExpired: account {} has invalid credentials and cannot sync; reauthenticate first",
            account_id
        )),
        Some(_) => {
            subscription::refresh_subscription_best_effort(
                db,
                account_id,
                subscription::RefreshTrigger::Sync,
                reader,
            )
            .await;
            Ok(())
        }
    }
}

/// Resultado de una transición de ciclo de vida, seguro para IPC.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountLifecycleChange {
    pub account_id: i64,
    pub service_id: i64,
    pub service: String,
    /// Estado previo a la transición.
    pub old_state: String,
    pub new_state: String,
    /// `is_active` tras la transición (el toggle de participación del ADR-0006
    /// y el estado `disabled` son el mismo estado; no se duplica control).
    pub is_active: bool,
    /// `false` cuando el estado pedido era el que ya tenía (transición nula).
    pub changed: bool,
}

/// DB half of [`set_account_state`]: aplica la transición de ciclo de vida y
/// el mapping a `is_active` en UNA transacción.
///
/// Contracto (ADR-0007, regla derivada): `disabled` y `archived` implican
/// deshabilitar (y archivar además oculta; la ocultación es decisión de la
/// UI). `is_active` es hoy el flag de participación que consultan los
/// resolvedores legacy (`is_active = 1`), así que desactivar/archivar lo baja
/// para que el cese sea inmediato también en esos caminos; reactivar lo
/// restaura SOLO si el servicio se quedó sin cuenta activa, para no robarle
/// el rol a una hermana que el usuario dejó activa a propósito.
pub async fn perform_set_account_state(
    db: &sqlx::SqlitePool,
    account_id: i64,
    new_state: &str,
) -> Result<AccountLifecycleChange, String> {
    if !is_valid_account_state(new_state) {
        return Err(format!(
            "InvalidAccountState: '{}' is not one of enabled|disabled|archived",
            new_state
        ));
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin account state change: {}", e))?;

    let row: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT a.service_id, COALESCE(a.state, 'enabled'), s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let (service_id, old_state, service_name) =
        row.ok_or_else(|| format!("Account {} not found", account_id))?;
    let changed = old_state != new_state;

    sqlx::query("UPDATE accounts SET state = ? WHERE id = ?")
        .bind(new_state)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    let mut is_active = old_state == ACCOUNT_STATE_ENABLED;
    if new_state != ACCOUNT_STATE_ENABLED {
        sqlx::query("UPDATE accounts SET is_active = 0 WHERE id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        is_active = false;
    } else {
        let active_siblings: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM accounts WHERE service_id = ? AND is_active = 1 AND id != ?",
        )
        .bind(service_id)
        .bind(account_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if active_siblings == 0 {
            sqlx::query("UPDATE accounts SET is_active = 1 WHERE id = ?")
                .bind(account_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            is_active = true;
        }
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit account state change: {}", e))?;

    Ok(AccountLifecycleChange {
        account_id,
        service_id,
        service: service_name,
        old_state,
        new_state: new_state.to_string(),
        is_active,
        changed,
    })
}

// ============================================================
// Cerrar sesión (issue #91, ADR-0007 decisión 9)
// ============================================================

/// Resumen de cerrar sesión en una cuenta, seguro para IPC.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountLogoutSummary {
    pub account_id: i64,
    pub service_id: i64,
    pub service: String,
    /// Ciclo de vida intacto: cerrar sesión no es desactivar ni archivar.
    pub state: String,
    /// `is_active` tras cerrar sesión: la cuenta deja de participar.
    pub is_active: bool,
    /// Cuenta hermana que hereda la participación, si la había.
    pub new_active_account_id: Option<i64>,
    /// Otras cuentas del servicio con credenciales utilizables. Decide si el
    /// puente puede soltar su archivo de sesión compartido (uno por servicio).
    pub remaining_accounts: i64,
    /// Filas de `account_profiles` borradas junto con sus archivos cifrados.
    pub profiles_deleted: u32,
}

/// DB half of [`logout_account`]: borra credenciales y perfil cifrado de ESA
/// cuenta, conserva su fila y su biblioteca, la deja «sin sesión» y detiene sus
/// descargas en cola.
///
/// Distinto de desactivar y archivar (issue #85): el estado de ciclo de vida NO
/// cambia; la marca de sesión es `invalid_reason = logged_out`. Reautenticar
/// reutiliza la misma fila (`upsert_service_account` casa por identidad) y
/// limpia la marca sin tocar `library_entries`, `tracks` ni `track_sources`.
///
/// El perfil del webview se borra ANTES de devolver: archivo y fila. El borrado
/// del fichero es explícito (la FK solo evita filas huérfanas); un fallo se
/// registra y la higiene de arranque limpia el residuo.
pub async fn perform_logout_account(
    db: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<AccountLogoutSummary, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin logout of account {}: {}", account_id, e))?;

    let row: Option<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT a.service_id, s.name, COALESCE(a.state, 'enabled'), a.is_active
         FROM accounts a JOIN services s ON s.id = a.service_id
         WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Failed to resolve account {}: {}", account_id, e))?;
    let (service_id, service_name, state, was_active) =
        row.ok_or_else(|| format!("Account {} not found", account_id))?;

    // Cerrar sesión es una acción de seguridad: la credencial y el perfil no
    // sobreviven. La fila, su estado de ciclo de vida y su biblioteca sí.
    sqlx::query(
        r#"
        UPDATE accounts
        SET credentials_json = NULL,
            credentials = NULL,
            credentials_invalid = 1,
            invalid_reason = ?,
            last_auth_error = 'Session closed by the user',
            last_auth_error_at = ?,
            is_active = 0
        WHERE id = ?
        "#,
    )
    .bind(INVALID_REASON_LOGGED_OUT)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to clear account {} credentials: {}", account_id, e))?;

    // Descargas: nada de esta cuenta sigue transfiriéndose tras cerrar sesión.
    // El comando señaliza además el registro de cancelación del worker para las
    // filas que ya están en vuelo (mismo cese que desactivar, issue #85).
    sqlx::query(
        "UPDATE download_queue SET status = 'cancelled'
         WHERE resolved_account_id = ? AND status IN ('queued', 'downloading')",
    )
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to stop account {} downloads: {}", account_id, e))?;

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ? AND id != ? AND credentials_json IS NOT NULL AND IFNULL(credentials_invalid, 0) = 0")
            .bind(service_id)
            .bind(account_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to count remaining accounts: {}", e))?;

    // Solo una cuenta activa entrega su participación; una hermana sin
    // credenciales válidas nunca sucede (misma regla que logout_service).
    let viable_successor: Option<i64> = if remaining > 0 && was_active != 0 {
        sqlx::query_scalar(
            "SELECT id FROM accounts
             WHERE service_id = ? AND id != ?
               AND credentials_json IS NOT NULL
               AND IFNULL(credentials_invalid, 0) = 0
             ORDER BY id DESC LIMIT 1",
        )
        .bind(service_id)
        .bind(account_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to pick the next {} account: {}", service_name, e))?
    } else {
        None
    };

    let new_active_account_id = if let Some(successor) = viable_successor {
        sqlx::query("UPDATE accounts SET is_active = 0 WHERE service_id = ? AND id != ?")
            .bind(service_id)
            .bind(successor)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to deactivate sibling accounts: {}", e))?;
        sqlx::query("UPDATE accounts SET is_active = 1 WHERE id = ?")
            .bind(successor)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to activate account {}: {}", successor, e))?;
        tracing::info!(
            "[Auth] {} account {} logged out; account {} is now the active one",
            service_name,
            account_id,
            successor
        );
        Some(successor)
    } else {
        None
    };

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit logout of account {}: {}", account_id, e))?;

    let profiles_deleted = match crate::commands::account_profiles::delete_profiles_for_account(
        db, account_id,
    )
    .await
    {
        Ok(deleted) => deleted,
        Err(e) => {
            tracing::warn!(
                "Failed to delete webview profile of account {}: {}",
                account_id,
                e
            );
            0
        }
    };

    Ok(AccountLogoutSummary {
        account_id,
        service_id,
        service: service_name,
        state,
        is_active: false,
        new_active_account_id,
        remaining_accounts: remaining,
        profiles_deleted,
    })
}

/// Cerrar sesión de una cuenta (issue #91).
///
/// Detiene el trabajo en vuelo de esa cuenta (corrida SyncRun viva y descargas
/// en cola), borra su credencial y su perfil cifrado y conserva la fila y la
/// biblioteca. Emite `auth-state-updated` con action "logout" (mismo canal que
/// `logout_service`), así que las vistas refrescan sin recargar.
#[tauri::command]
pub async fn logout_account<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<AccountLogoutSummary, String> {
    // Corrida viva del contrato (#65): la bandera se atiende en el límite de
    // página y la corrida queda `cancelled`.
    let running_runs: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM sync_runs WHERE account_id = ? AND status = 'running'")
            .bind(account_id)
            .fetch_all(&state.db)
            .await
            .map_err(|e| e.to_string())?;
    for (run_id,) in &running_runs {
        crate::sync::job::request_cancel(*run_id);
    }

    // Descargas en vuelo: se abortan por el registro de cancelación del
    // ADR-0022; las filas quedan 'cancelled' en la transacción del logout.
    let in_flight: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM download_queue WHERE resolved_account_id = ? AND status IN ('queued', 'downloading')",
    )
    .bind(account_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    for (queue_id,) in &in_flight {
        state.worker_state.cancellations().cancel(*queue_id);
    }

    let summary = perform_logout_account(&state.db, account_id).await?;

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "service": summary.service,
            "action": "logout",
            "account_id": summary.account_id,
            "is_active": summary.is_active,
        }),
    );

    Ok(summary)
}

/// Resumen del borrado de cuenta, seguro para IPC.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountDeletionSummary {
    pub account_id: i64,
    pub service: String,
    /// Casilla marcada por el usuario: borrar audio es explícito, nunca implícito.
    pub delete_audio: bool,
    /// Ficheros de audio realmente eliminados del disco.
    pub audio_files_deleted: u64,
}

/// DB half of [`delete_account`]: borra la cuenta y las filas que le son
/// propias, conservando pistas canónicas (`tracks`), fuentes (`track_sources`)
/// y los archivos descargados salvo casilla explícita.
///
/// Las tablas propiedad de la cuenta llevan `ON DELETE CASCADE`
/// (library_entries, playlists, playlist_sources, favorites,
/// account_import_counts, sync_runs), pero el borrado es explícito por tabla:
/// no depende del orden de cascada y deja el efecto legible en el resumen.
/// El perfil cifrado del webview (issue #86) se borra aquí abajo ANTES de
/// la fila: eliminar borra el archivo; desactivar y archivar lo conservan.
pub async fn perform_delete_account(
    db: &sqlx::SqlitePool,
    account_id: i64,
    delete_audio: bool,
) -> Result<AccountDeletionSummary, String> {
    let account: Option<(String,)> = sqlx::query_as(
        "SELECT s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let (service_name,) = account.ok_or_else(|| format!("Account {} not found", account_id))?;

    // Audio: la vinculación fichero↔cuenta vive en downloads.account_id
    // (migración 0103); se lee ANTES de borrar la fila porque la FK la pone a
    // NULL al desaparecer la cuenta.
    let audio_paths: Vec<(String,)> = if delete_audio {
        sqlx::query_as("SELECT file_path FROM downloads WHERE account_id = ?")
            .bind(account_id)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin account deletion: {}", e))?;

    // Cola: nada de esta cuenta debe seguir descargándose tras el borrado.
    sqlx::query("DELETE FROM download_queue WHERE resolved_account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // Filas propiedad de la cuenta (mismo set que reset_account_sync_data más
    // corridas y descargas). tracks y track_sources NUNCA se tocan.
    sqlx::query("DELETE FROM library_entries WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM playlist_sources WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM playlists WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM favorites WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM account_import_counts WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM sync_runs WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    // El override del perfil de sync vive en la KV de ajustes: sin FK que lo
    // arrastre, se borra en la misma transacción (issue #69).
    crate::sync::profile::delete_account_profile(&mut *tx, account_id)
        .await
        .map_err(|e| e.to_string())?;
    if delete_audio {
        sqlx::query("DELETE FROM downloads WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }

    // El perfil cifrado del webview se borra ANTES de la fila de cuenta:
    // después de la FK CASCADE no habría fila que señale el archivo en disco
    // (issue #86: eliminar borra el archivo; el borrado del fichero es
    // explícito, nunca por cascada). Va en la misma transacción: otra
    // conexión del pool esperaría al cerrojo de esta y fallaría a los 30 s.
    let profile_archives =
        crate::commands::account_profiles::delete_profile_rows_for_account(&mut tx, account_id)
            .await?;

    // La comprobación de existencia de arriba va fuera de la transacción: dos
    // borrados simultáneos la pasan los dos. Solo el que borra la fila de
    // verdad informa éxito; el otro deshace y dice que ya no existe.
    let removed = sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if removed == 0 {
        tx.rollback().await.map_err(|e| e.to_string())?;
        return Err(format!("Account {} not found", account_id));
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit account deletion: {}", e))?;
    crate::commands::account_profiles::remove_profile_archives(&profile_archives);

    // El audio se borra tras confirmar la transacción: un fallo de disco no
    // deja una cuenta borrada con audio huérfano reclamando restauración.
    let mut audio_files_deleted: u64 = 0;
    for (path,) in &audio_paths {
        match tokio::fs::remove_file(path).await {
            Ok(()) => audio_files_deleted += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                audio_files_deleted += 1;
            }
            Err(error) => {
                tracing::warn!(
                    "delete_account: audio '{}' no se pudo borrar: {}",
                    path,
                    error
                );
            }
        }
    }

    tracing::info!(
        "Deleted account {} (service {}); audio requested={} files_deleted={}",
        account_id,
        service_name,
        delete_audio,
        audio_files_deleted
    );

    Ok(AccountDeletionSummary {
        account_id,
        service: service_name,
        delete_audio,
        audio_files_deleted,
    })
}

/// Set the lifecycle state of an account (issue #85).
///
/// Además de la transición, cesa el trabajo en vuelo de esa cuenta: cancela la
/// corrida SyncRun viva (bandera del límite de página) y las filas de cola en
/// vuelo (`queued|downloading`) vía el registro de cancelación del ADR-0022.
/// Emite `account-state-changed` (nuevo canal del contrato) y
/// `auth-state-updated` (canal legacy que AccountsView ya escucha).
#[tauri::command]
pub async fn set_account_state<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    account_id: i64,
    new_state: String,
) -> Result<AccountLifecycleChange, String> {
    let change = perform_set_account_state(&state.db, account_id, &new_state).await?;

    if change.new_state != ACCOUNT_STATE_ENABLED {
        // Corrida viva del contrato (#65): la bandera se atiende en el límite
        // de página y la corrida queda `cancelled`.
        let running_runs: Vec<(i64,)> =
            sqlx::query_as("SELECT id FROM sync_runs WHERE account_id = ? AND status = 'running'")
                .bind(account_id)
                .fetch_all(&state.db)
                .await
                .map_err(|e| e.to_string())?;
        for (run_id,) in &running_runs {
            crate::sync::job::request_cancel(*run_id);
        }

        // Cola de descargas: en vuelo se aborta con el registro de
        // cancelación; lo ya reclamado deja de transferirse en el siguiente
        // punto de control del worker.
        let in_flight: Vec<(i64,)> = sqlx::query_as(
            "SELECT id FROM download_queue WHERE resolved_account_id = ? AND status IN ('queued', 'downloading')",
        )
        .bind(account_id)
        .fetch_all(&state.db)
        .await
        .map_err(|e| e.to_string())?;
        for (queue_id,) in &in_flight {
            state.worker_state.cancellations().cancel(*queue_id);
        }
        if !in_flight.is_empty() {
            sqlx::query(
                "UPDATE download_queue SET status = 'cancelled' WHERE resolved_account_id = ? AND status IN ('queued', 'downloading')",
            )
            .bind(account_id)
            .execute(&state.db)
            .await
            .map_err(|e| e.to_string())?;
        }
    }

    let _ = app.emit(
        "account-state-changed",
        serde_json::json!({
            "account_id": change.account_id,
            "service": change.service,
            "old_state": change.old_state,
            "state": change.new_state,
            "is_active": change.is_active,
        }),
    );
    // Canal legacy que AccountsView ya refresca; mismo payload que
    // toggle_account_active emite.
    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "service": change.service,
            "action": if change.new_state == ACCOUNT_STATE_ENABLED { "activated" } else { "toggled" },
            "account_id": change.account_id,
            "is_active": change.is_active,
        }),
    );

    Ok(change)
}

/// Delete an account and the rows it owns (issue #85).
///
/// Conserva pistas canónicas, fuentes y archivos descargados; el audio solo se
/// borra con la casilla explícita `delete_audio` (el diálogo de la UI la
/// presenta aparte). Emite `auth-state-updated` action "removed" como
/// remove_account para que las vistas refresquen.
#[tauri::command]
pub async fn delete_account<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    account_id: i64,
    delete_audio: bool,
) -> Result<AccountDeletionSummary, String> {
    // En vuelo: mismo cese que una desactivación antes de borrar filas.
    let in_flight: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM download_queue WHERE resolved_account_id = ? AND status IN ('queued', 'downloading')",
    )
    .bind(account_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    for (queue_id,) in &in_flight {
        state.worker_state.cancellations().cancel(*queue_id);
    }

    let running_runs: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM sync_runs WHERE account_id = ? AND status = 'running'")
            .bind(account_id)
            .fetch_all(&state.db)
            .await
            .map_err(|e| e.to_string())?;
    for (run_id,) in &running_runs {
        crate::sync::job::request_cancel(*run_id);
    }

    let summary = perform_delete_account(&state.db, account_id, delete_audio).await?;

    let _ = app.emit(
        "auth-state-updated",
        serde_json::json!({
            "action": "removed",
            "account_id": account_id,
        }),
    );

    Ok(summary)
}

/// Query real service authentication status for an account/service
pub async fn perform_get_service_auth_status(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id: Option<i64>,
) -> Result<ServiceAuthStatus, String> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let now_iso = chrono::Utc::now().to_rfc3339();

    let account_row: Option<(
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
        i64,
        Option<String>,
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = if let Some(aid) = account_id {
        // Membership check: an account_id of ANOTHER service must not answer for
        // this one. Without the `AND s.name = ?` filter the caller would get the
        // row's own `svc_name` back — a status for a service it never asked
        // about. `LOWER()` on both sides matches how every other resolver in the
        // codebase compares service names (`load_service_credentials`).
        sqlx::query_as(
            r#"SELECT a.id, a.service_id, s.name, a.display_name, a.email, a.is_active, a.credentials_json,
                      IFNULL(a.credentials_invalid, 0) as credentials_invalid, a.invalid_reason, a.last_auth_error,
                      a.last_auth_error_at
               FROM accounts a
               JOIN services s ON s.id = a.service_id
               WHERE a.id = ? AND LOWER(s.name) = LOWER(?)"#
        )
        .bind(aid)
        .bind(service_name)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
    } else {
        sqlx::query_as(
            r#"SELECT a.id, a.service_id, s.name, a.display_name, a.email, a.is_active, a.credentials_json,
                      IFNULL(a.credentials_invalid, 0) as credentials_invalid, a.invalid_reason, a.last_auth_error,
                      a.last_auth_error_at
               FROM accounts a
               JOIN services s ON s.id = a.service_id
               WHERE s.name = ? AND a.is_active = 1
               ORDER BY a.id DESC LIMIT 1"#
        )
        .bind(service_name)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
    };

    let (
        id,
        _svc_id,
        svc_name,
        display_name,
        email,
        is_active,
        creds_json,
        credentials_invalid,
        invalid_reason,
        last_auth_err,
        last_auth_err_at,
    ) = match account_row {
        Some(row) => row,
        None => {
            return Ok(ServiceAuthStatus {
                service: service_name.to_string(),
                account_id: None,
                is_active: false,
                status: "missing".to_string(),
                is_authenticated: false,
                credentials_valid: false,
                credentials_expired: false,
                credentials_invalid: false,
                sync_available: false,
                download_entitled: false,
                download_auth_failed: false,
                display_name: None,
                email: None,
                error_message: Some(format!("No account found for {}", service_name)),
                last_auth_error: None,
                last_auth_error_at: None,
                last_checked: Some(now_iso),
            });
        }
    };

    // Multi-cuenta: el corte por `is_active == 0` solo aplica al camino SIN id.
    // Ese camino solo devuelve filas activas (su consulta filtra `is_active = 1`),
    // así que el corte era dead code allí; en la rama por-id, en cambio,
    // truncaría el diagnóstico de una cuenta ELEGIDA desactivada: el usuario
    // pidió el estado de esa fila concreta y merece el estado real de sus
    // credenciales, no un "vuelve a activarla" que no explica nada.
    if account_id.is_none() && is_active == 0 {
        return Ok(ServiceAuthStatus {
            service: svc_name,
            account_id: Some(id),
            is_active: is_active != 0,
            status: "requires_auth".to_string(),
            is_authenticated: false,
            credentials_valid: false,
            credentials_expired: false,
            credentials_invalid: false,
            sync_available: false,
            download_entitled: false,
            download_auth_failed: false,
            display_name,
            email,
            error_message: Some("Account is disabled / inactive. Re-activate to use.".to_string()),
            last_auth_error: last_auth_err,
            last_auth_error_at: last_auth_err_at,
            last_checked: Some(now_iso),
        });
    }

    if credentials_invalid != 0 {
        return Ok(ServiceAuthStatus {
            service: svc_name,
            account_id: Some(id),
            is_active: is_active != 0,
            status: "requires_auth".to_string(),
            is_authenticated: false,
            credentials_valid: false,
            credentials_expired: false,
            credentials_invalid: true,
            sync_available: false,
            download_entitled: false,
            download_auth_failed: false,
            display_name,
            email,
            error_message: invalid_reason.or(Some(
                "Account credentials marked invalid. Please re-authenticate.".to_string(),
            )),
            last_auth_error: last_auth_err,
            last_auth_error_at: last_auth_err_at,
            last_checked: Some(now_iso),
        });
    }

    let ciphertext = match creds_json {
        Some(c) if !c.trim().is_empty() => c,
        _ => {
            return Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "requires_auth".to_string(),
                is_authenticated: false,
                credentials_valid: false,
                credentials_expired: false,
                credentials_invalid: false,
                sync_available: false,
                download_entitled: false,
                download_auth_failed: false,
                display_name,
                email,
                error_message: Some("Missing credentials. Please re-authenticate.".to_string()),
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            });
        }
    };

    let decrypted = match crypto::decrypt(&ciphertext) {
        Ok(dec) => dec,
        Err(e) => {
            return Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "requires_auth".to_string(),
                is_authenticated: false,
                credentials_valid: false,
                credentials_expired: false,
                credentials_invalid: true,
                sync_available: false,
                download_entitled: false,
                download_auth_failed: false,
                display_name,
                email,
                error_message: Some(format!(
                    "Decryption error: {}. Please reconnect your account.",
                    e
                )),
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            });
        }
    };

    let creds: serde_json::Value = match serde_json::from_str(&decrypted) {
        Ok(v) => v,
        Err(e) => {
            return Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "error".to_string(),
                is_authenticated: false,
                credentials_valid: false,
                credentials_expired: false,
                credentials_invalid: true,
                sync_available: false,
                download_entitled: false,
                download_auth_failed: false,
                display_name,
                email,
                error_message: Some(format!("Malformed credentials payload: {}", e)),
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            });
        }
    };

    let has_download_err = last_auth_err
        .as_ref()
        .map(|e| {
            e.contains("entitlement")
                || e.contains("paywall")
                || e.contains("quality")
                || e.contains("stream")
        })
        .unwrap_or(false);

    match svc_name.to_lowercase().as_str() {
        "qobuz" => {
            let token = creds["user_auth_token"]
                .as_str()
                .or_else(|| creds["auth_token"].as_str())
                .or_else(|| creds["access_token"].as_str());

            match token {
                Some(tok) if !tok.is_empty() && tok != "browser_cookies" => {
                    if let Some(exp) = creds["expires_at"].as_i64() {
                        if exp > 0 && now_secs >= exp {
                            return Ok(ServiceAuthStatus {
                                service: svc_name,
                                account_id: Some(id),
                                is_active: is_active != 0,
                                status: "expired".to_string(),
                                is_authenticated: false,
                                credentials_valid: false,
                                credentials_expired: true,
                                credentials_invalid: false,
                                sync_available: false,
                                download_entitled: false,
                                download_auth_failed: false,
                                display_name,
                                email,
                                error_message: Some(
                                    "Qobuz session token expired. Please log in again.".to_string(),
                                ),
                                last_auth_error: last_auth_err,
                                last_auth_error_at: last_auth_err_at,
                                last_checked: Some(now_iso),
                            });
                        }
                    }
                    Ok(ServiceAuthStatus {
                        service: svc_name,
                        account_id: Some(id),
                        is_active: is_active != 0,
                        status: "connected_valid".to_string(),
                        is_authenticated: true,
                        credentials_valid: true,
                        credentials_expired: false,
                        credentials_invalid: false,
                        sync_available: true,
                        download_entitled: true,
                        download_auth_failed: has_download_err,
                        display_name,
                        email,
                        error_message: None,
                        last_auth_error: last_auth_err,
                        last_auth_error_at: last_auth_err_at,
                        last_checked: Some(now_iso),
                    })
                }
                _ => {
                    let has_user_pass = creds["username"].as_str().is_some()
                        && creds["password"].as_str().is_some();
                    if has_user_pass {
                        Ok(ServiceAuthStatus {
                            service: svc_name,
                            account_id: Some(id),
                            is_active: is_active != 0,
                            status: "connected_valid".to_string(),
                            is_authenticated: true,
                            credentials_valid: true,
                            credentials_expired: false,
                            credentials_invalid: false,
                            sync_available: true,
                            download_entitled: true,
                            download_auth_failed: has_download_err,
                            display_name,
                            email,
                            error_message: None,
                            last_auth_error: last_auth_err,
                            last_auth_error_at: last_auth_err_at,
                            last_checked: Some(now_iso),
                        })
                    } else {
                        Ok(ServiceAuthStatus {
                            service: svc_name,
                            account_id: Some(id),
                            is_active: is_active != 0,
                            status: "requires_auth".to_string(),
                            is_authenticated: false,
                            credentials_valid: false,
                            credentials_expired: false,
                            credentials_invalid: true,
                            sync_available: false,
                            download_entitled: false,
                            download_auth_failed: false,
                            display_name,
                            email,
                            error_message: Some("RequiresAuth: Qobuz user auth token missing. Please log in to Qobuz.".to_string()),
                            last_auth_error: last_auth_err,
                            last_auth_error_at: last_auth_err_at,
                            last_checked: Some(now_iso),
                        })
                    }
                }
            }
        }
        "spotify" => {
            let access_token = creds["access_token"].as_str();
            let refresh_token = creds["refresh_token"].as_str();
            if access_token.is_none() && refresh_token.is_none() {
                return Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some(
                        "Spotify tokens missing. Please reconnect to Spotify.".to_string(),
                    ),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                });
            }
            if let Some(exp) = creds["expires_at"].as_i64() {
                if exp > 0 && now_secs >= exp && refresh_token.is_none() {
                    return Ok(ServiceAuthStatus {
                        service: svc_name,
                        account_id: Some(id),
                        is_active: is_active != 0,
                        status: "expired".to_string(),
                        is_authenticated: false,
                        credentials_valid: false,
                        credentials_expired: true,
                        credentials_invalid: false,
                        sync_available: false,
                        download_entitled: false,
                        download_auth_failed: false,
                        display_name,
                        email,
                        error_message: Some(
                            "Spotify access token expired and no refresh token available."
                                .to_string(),
                        ),
                        last_auth_error: last_auth_err,
                        last_auth_error_at: last_auth_err_at,
                        last_checked: Some(now_iso),
                    });
                }
            }
            Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "connected_valid".to_string(),
                is_authenticated: true,
                credentials_valid: true,
                credentials_expired: false,
                credentials_invalid: false,
                sync_available: true,
                download_entitled: true,
                download_auth_failed: has_download_err,
                display_name,
                email,
                error_message: None,
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            })
        }
        "tidal" => {
            let access_token = creds["access_token"].as_str();
            let refresh_token = creds["refresh_token"].as_str();
            if access_token.is_none() && refresh_token.is_none() {
                return Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some(
                        "Tidal access token missing. Please reconnect to Tidal.".to_string(),
                    ),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                });
            }
            if let Some(exp) = creds["expires_at"].as_i64() {
                if exp > 0 && now_secs >= exp && refresh_token.is_none() {
                    return Ok(ServiceAuthStatus {
                        service: svc_name,
                        account_id: Some(id),
                        is_active: is_active != 0,
                        status: "expired".to_string(),
                        is_authenticated: false,
                        credentials_valid: false,
                        credentials_expired: true,
                        credentials_invalid: false,
                        sync_available: false,
                        download_entitled: false,
                        download_auth_failed: false,
                        display_name,
                        email,
                        error_message: Some("Tidal token expired.".to_string()),
                        last_auth_error: last_auth_err,
                        last_auth_error_at: last_auth_err_at,
                        last_checked: Some(now_iso),
                    });
                }
            }
            Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "connected_valid".to_string(),
                is_authenticated: true,
                credentials_valid: true,
                credentials_expired: false,
                credentials_invalid: false,
                sync_available: true,
                download_entitled: true,
                download_auth_failed: has_download_err,
                display_name,
                email,
                error_message: None,
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            })
        }
        "deezer" => {
            let arl = creds["arl"]
                .as_str()
                .or_else(|| creds["access_token"].as_str());
            // A4: no unwrap — map_or treats absent and blank ARL identically.
            if arl.is_none_or(|a| a.trim().is_empty()) {
                return Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some(
                        "Deezer ARL missing. Please re-enter your ARL.".to_string(),
                    ),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                });
            }
            Ok(ServiceAuthStatus {
                service: svc_name,
                account_id: Some(id),
                is_active: is_active != 0,
                status: "connected_valid".to_string(),
                is_authenticated: true,
                credentials_valid: true,
                credentials_expired: false,
                credentials_invalid: false,
                sync_available: true,
                download_entitled: true,
                download_auth_failed: has_download_err,
                display_name,
                email,
                error_message: None,
                last_auth_error: last_auth_err,
                last_auth_error_at: last_auth_err_at,
                last_checked: Some(now_iso),
            })
        }
        "apple_music" => {
            let has_dev_token = creds["developer_token"]
                .as_str()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
            let has_user_token = creds["music_user_token"]
                .as_str()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
            if has_dev_token && has_user_token {
                Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "connected_valid".to_string(),
                    is_authenticated: true,
                    credentials_valid: true,
                    credentials_expired: false,
                    credentials_invalid: false,
                    sync_available: true,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: None,
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                })
            } else {
                Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some("Apple Music requires developer_token and music_user_token in credentials. Please reconnect in Settings > Accounts.".to_string()),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                })
            }
        }
        "soundcloud" => {
            // Un token guardado no prueba que siga sirviendo: se valida contra
            // la API (`GET /me`) antes de reportar la cuenta como conectada.
            let oauth_token = creds["oauth_token"]
                .as_str()
                .or_else(|| creds["access_token"].as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty());

            let token = match oauth_token {
                Some(token) => token,
                None => return Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some(
                        "SoundCloud OAuth token missing. Please reconnect in Settings > Accounts."
                            .to_string(),
                    ),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                }),
            };

            let client = crate::services::SoundCloudClient::new(token.to_string());
            match client.get_current_user().await {
                Ok(user) => Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "connected_valid".to_string(),
                    is_authenticated: true,
                    credentials_valid: true,
                    credentials_expired: false,
                    credentials_invalid: false,
                    sync_available: true,
                    download_entitled: false,
                    download_auth_failed: has_download_err,
                    display_name: display_name.or_else(|| {
                        let resolved = user.display_name().to_string();
                        (!resolved.is_empty()).then_some(resolved)
                    }),
                    email,
                    error_message: None,
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                }),
                // The API answered: 401/403 means the stored token no longer
                // works; anything else is a transport hiccup worth retrying.
                Err(err) => {
                    let rejected = err.contains("401") || err.contains("403");
                    Ok(ServiceAuthStatus {
                        service: svc_name,
                        account_id: Some(id),
                        is_active: is_active != 0,
                        status: if rejected {
                            "requires_auth".to_string()
                        } else {
                            "error".to_string()
                        },
                        is_authenticated: false,
                        credentials_valid: false,
                        credentials_expired: false,
                        credentials_invalid: rejected,
                        sync_available: false,
                        download_entitled: false,
                        download_auth_failed: false,
                        display_name,
                        email,
                        error_message: Some(if rejected {
                            format!(
                                "SoundCloud rejected the stored OAuth token ({}). Please reconnect in Settings > Accounts.",
                                err
                            )
                        } else {
                            format!("SoundCloud auth check failed: {}", err)
                        }),
                        last_auth_error: last_auth_err,
                        last_auth_error_at: last_auth_err_at,
                        last_checked: Some(now_iso),
                    })
                }
            }
        }
        _ => {
            let has_any_token = creds.as_object().map(|m| !m.is_empty()).unwrap_or(false);
            if has_any_token {
                Ok(ServiceAuthStatus {
                    service: svc_name,
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "connected_valid".to_string(),
                    is_authenticated: true,
                    credentials_valid: true,
                    credentials_expired: false,
                    credentials_invalid: false,
                    sync_available: true,
                    download_entitled: true,
                    download_auth_failed: has_download_err,
                    display_name,
                    email,
                    error_message: None,
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                })
            } else {
                Ok(ServiceAuthStatus {
                    service: svc_name.clone(),
                    account_id: Some(id),
                    is_active: is_active != 0,
                    status: "requires_auth".to_string(),
                    is_authenticated: false,
                    credentials_valid: false,
                    credentials_expired: false,
                    credentials_invalid: true,
                    sync_available: false,
                    download_entitled: false,
                    download_auth_failed: false,
                    display_name,
                    email,
                    error_message: Some(format!("No valid credentials found for {}", svc_name)),
                    last_auth_error: last_auth_err,
                    last_auth_error_at: last_auth_err_at,
                    last_checked: Some(now_iso),
                })
            }
        }
    }
}

/// Tauri command to get real service authentication status
#[tauri::command]
pub async fn get_service_auth_status(
    state: State<'_, AppState>,
    service: String,
    account_id: Option<i64>,
) -> Result<ServiceAuthStatus, String> {
    perform_get_service_auth_status(&state.db, &service, account_id).await
}

// ==============================================
// CREDENTIAL INVALIDATION HELPER (S127B)
// ==============================================

/// Sanea el texto que se va a persistir como `last_auth_error` / `invalid_reason`.
///
/// Ese texto se muestra en Settings > Accounts y en las notificaciones del
/// sistema, así que un error de proveedor que arrastre credenciales (token en
/// una URL de error, cookie de sesión, cuerpo de petición) saldría de la máquina
/// del usuario. La redacción es conservadora a propósito: sustituye el VALOR
/// por `[REDACTED]` conservando el mensaje accionable y la clave, y ante la
/// duda recorta. Nunca falla.
pub fn sanitize_auth_error_reason(raw: &str) -> String {
    const MAX_CHARS: usize = 300;

    let mut sanitized = raw.to_string();

    // 1) Pares "clave": "valor" (JSON de respuesta de proveedor).
    // 2) Pares clave=valor (query strings de URLs de error).
    for key in [
        "password",
        "passwd",
        "pwd",
        "secret",
        "client_secret",
        "api_key",
        "apikey",
        "access_token",
        "refresh_token",
        "auth_token",
        "user_auth_token",
        "user_token",
        "token",
        "session_id",
        "sessionid",
        "session",
        "sid",
        "sp_dc",
        "cookie",
        "cookies",
        "authorization",
    ] {
        let alt = format!(r#"(?i)("?{}"?\s*[:=]\s*)"[^"]*""#, regex::escape(key));
        if let Ok(re) = regex::Regex::new(&alt) {
            sanitized = re.replace_all(&sanitized, r#"$1"[REDACTED]""#).to_string();
        }
        let bare = format!(r#"(?i)(\b{}[=:]\s*)([^\s&;,"']+)"#, regex::escape(key));
        if let Ok(re) = regex::Regex::new(&bare) {
            sanitized = re.replace_all(&sanitized, "$1[REDACTED]").to_string();
        }
    }

    // 2) Tokens JWT sueltos (empiezan por eyJ: base64 de {"alg":…}).
    if let Ok(re) = regex::Regex::new(r"\beyJ[A-Za-z0-9_\-\.]{10,}") {
        sanitized = re.replace_all(&sanitized, "[REDACTED]").to_string();
    }

    if sanitized.chars().count() > MAX_CHARS {
        let truncated: String = sanitized.chars().take(MAX_CHARS).collect();
        format!("{}…", truncated)
    } else {
        sanitized
    }
}

/// Mark the active account for a service as having invalid credentials.
///
/// Called when an HTTP 401 is received mid-flight to ensure the account
/// is flagged before returning a RequiresAuth error to the caller.
/// Does NOT delete any library data or cascade.
///
/// Multi-cuenta: `account_id` acota la invalidación a la cuenta QUE FALLÓ.
/// `Some(id)` marca esa fila concreta (verificando además que pertenezca al
/// servicio); `None` conserva el comportamiento histórico —marcar las filas
/// ACTIVAS del servicio—, que es lo correcto mientras el sync va anclado a la
/// cuenta activa.
///
/// Returns the number of rows updated (0 if no account matched).
///
/// El `reason` puede venir de un error arbitrario del pipeline de descarga y es
/// texto persistido en `last_auth_error`, que la UI y las notificaciones
/// muestran tal cual. Se sanea aquí —frontera de persistencia— para que un
/// mensaje que arrastre un token, una cookie o una contraseña no salga nunca de
/// la máquina del usuario.
pub async fn mark_account_credentials_invalid(
    db: &sqlx::SqlitePool,
    service_name: &str,
    reason: &str,
    account_id: Option<i64>,
) -> Result<u64, String> {
    let reason = sanitize_auth_error_reason(reason);
    let rows_affected = match account_id {
        Some(aid) => {
            sqlx::query(
                r#"
                UPDATE accounts
                SET credentials_invalid = 1,
                    invalid_reason      = ?,
                    last_auth_error     = ?,
                    last_auth_error_at  = ?
                WHERE id = ?
                  AND service_id = (SELECT id FROM services WHERE name = ? LIMIT 1)
                "#,
            )
            .bind(&reason)
            .bind(&reason)
            // A-4: el latch se autocura por antigüedad (orchestrator.rs), y para eso
            // necesita saber CUÁNDO se marcó. Sin esta columna el veredicto no tiene
            // edad y el servicio quedaba bloqueado para siempre.
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(aid)
            .bind(service_name)
            .execute(db)
            .await
            .map_err(|e| {
                format!(
                    "Failed to mark {} account {} credentials invalid: {}",
                    service_name, aid, e
                )
            })?
            .rows_affected()
        }
        None => sqlx::query(
            r#"
            UPDATE accounts
            SET credentials_invalid = 1,
                invalid_reason      = ?,
                last_auth_error     = ?,
                last_auth_error_at  = ?
            WHERE service_id = (SELECT id FROM services WHERE name = ? LIMIT 1)
              AND is_active = 1
            "#,
        )
        .bind(&reason)
        .bind(&reason)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(service_name)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to mark {} credentials invalid: {}", service_name, e))?
        .rows_affected(),
    };

    if rows_affected > 0 {
        tracing::warn!(
            "[Auth] Marked {} account credentials invalid (account_id={:?}). Reason: {}",
            service_name,
            account_id,
            reason
        );
        emit_auth_state_updated_for_account(service_name, "invalidated", account_id, Some(&reason));
    } else {
        tracing::warn!(
            "[Auth] mark_account_credentials_invalid called for {} (account_id={:?}) but no matching account found",
            service_name,
            account_id
        );
    }

    Ok(rows_affected)
}

#[cfg(test)]
mod accounts_tests {

    use super::{
        activate_account_exclusive, get_service_fallback_account_ids, insert_account_exclusive,
        summarize_stored_credentials,
    };
    use sqlx::sqlite::SqlitePoolOptions;

    /// Create an in-memory test database with schema
    async fn setup_test_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        // Create minimal schema for testing
        sqlx::query(
            r#"
            CREATE TABLE services (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                supports_download INTEGER DEFAULT 0,
                max_quality TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create services table");

        sqlx::query(
            r#"
            CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                display_name TEXT,
                email TEXT,
                is_active INTEGER DEFAULT 1,
                credentials_invalid INTEGER DEFAULT 0,
                invalid_reason TEXT,
                last_auth_error TEXT,
                last_auth_error_at TEXT,
                credentials_json TEXT,
                last_synced TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                streaming_entitled INTEGER NOT NULL DEFAULT -1,
                -- #85: ciclo de vida de cuenta; el fixture replica la migración 0107.
                state TEXT NOT NULL DEFAULT 'enabled',
                -- #443: vigencia de suscripción; el fixture replica la migración 0127.
                subscription_status TEXT NOT NULL DEFAULT 'unknown',
                subscription_valid_until TEXT,
                subscription_checked_at TEXT,
                UNIQUE(service_id, email)
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create accounts table");

        // Seed services
        sqlx::query(
            r#"
            INSERT INTO services (name, supports_download, max_quality) VALUES
                ('spotify', 0, 'lossy'),
                ('qobuz', 1, 'hires'),
                ('tidal', 1, 'hires')
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to seed services");

        pool
    }

    #[tokio::test]
    async fn test_add_account_inserts_record() {
        let pool = setup_test_db().await;

        // Get spotify service id
        let (service_id,): (i64,) =
            sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
                .fetch_one(&pool)
                .await
                .expect("Failed to get spotify id");

        // Insert account directly (simulating add_account command)
        let encrypted_creds = "encrypted_test_data";
        let account_id: i64 = sqlx::query_scalar(
            r#"INSERT INTO accounts (service_id, credentials_json, display_name, email, is_active, created_at)
               VALUES (?, ?, ?, ?, 1, CURRENT_TIMESTAMP) RETURNING id"#
        )
        .bind(service_id)
        .bind(encrypted_creds)
        .bind("Test Account")
        .bind("test@example.com")
        .fetch_one(&pool)
        .await
        .expect("Failed to insert account");

        assert!(account_id > 0);

        // Verify account exists
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM accounts")
            .fetch_one(&pool)
            .await
            .expect("Failed to count accounts");

        assert_eq!(count.0, 1);
    }

    #[tokio::test]
    async fn test_get_accounts_returns_account_info() {
        let pool = setup_test_db().await;

        // Get qobuz service ID dynamically
        let (qobuz_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .expect("Failed to get qobuz id");

        // Insert test account with correct service_id
        sqlx::query(
            "INSERT INTO accounts (service_id, display_name, email, is_active) VALUES (?, 'My Qobuz', 'qobuz@test.com', 1)"
        )
        .bind(qobuz_id)
        .execute(&pool)
        .await
        .expect("Failed to insert account");

        // Query accounts with join (simulating get_accounts)
        let rows: Vec<(i64, i64, String, Option<String>, Option<String>, i64, Option<String>, Option<String>)> =
            sqlx::query_as(
                r#"SELECT a.id, a.service_id, s.name, a.display_name, a.email, a.is_active, a.last_synced, a.created_at
                   FROM accounts a
                   JOIN services s ON s.id = a.service_id
                   ORDER BY s.name, a.created_at"#
            )
            .fetch_all(&pool)
            .await
            .expect("Failed to fetch accounts");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "qobuz"); // service_name
        assert_eq!(rows[0].3, Some("My Qobuz".to_string())); // display_name
        assert_eq!(rows[0].4, Some("qobuz@test.com".to_string())); // email
    }

    #[tokio::test]
    async fn test_remove_account_deletes_record() {
        let pool = setup_test_db().await;

        // Insert account
        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'delete@test.com', 1)",
        )
        .execute(&pool)
        .await
        .expect("Failed to insert account");

        // Verify exists
        let count_before: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM accounts")
            .fetch_one(&pool)
            .await
            .expect("Failed to count accounts before delete");
        assert_eq!(count_before.0, 1);

        // Delete account (simulating remove_account)
        sqlx::query("DELETE FROM accounts WHERE id = 1")
            .execute(&pool)
            .await
            .expect("Failed to delete account");

        // Verify deleted
        let count_after: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM accounts")
            .fetch_one(&pool)
            .await
            .expect("Failed to count accounts after delete");
        assert_eq!(count_after.0, 0);
    }

    #[tokio::test]
    async fn test_toggle_account_active() {
        let pool = setup_test_db().await;

        // Insert active account
        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'toggle@test.com', 1)",
        )
        .execute(&pool)
        .await
        .expect("Failed to insert account");

        // Toggle to inactive
        sqlx::query("UPDATE accounts SET is_active = 0 WHERE id = 1")
            .execute(&pool)
            .await
            .expect("Failed to toggle account");

        // Verify inactive
        let (is_active,): (i64,) = sqlx::query_as("SELECT is_active FROM accounts WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("Failed to fetch account");

        assert_eq!(is_active, 0);

        // Toggle back to active
        sqlx::query("UPDATE accounts SET is_active = 1 WHERE id = 1")
            .execute(&pool)
            .await
            .expect("Failed to toggle account");

        let (is_active2,): (i64,) = sqlx::query_as("SELECT is_active FROM accounts WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("Failed to fetch account after toggle back to active");

        assert_eq!(is_active2, 1);
    }

    #[tokio::test]
    async fn test_update_account_sync_time() {
        let pool = setup_test_db().await;

        // Insert account with no sync time
        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active, last_synced) VALUES (1, 'sync@test.com', 1, NULL)"
        )
        .execute(&pool)
        .await
        .expect("Failed to insert account");

        // Update sync time
        sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = 1")
            .execute(&pool)
            .await
            .expect("Failed to update sync time");

        // Verify sync time is set
        let (last_synced,): (Option<String>,) =
            sqlx::query_as("SELECT last_synced FROM accounts WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to fetch account");

        assert!(last_synced.is_some());
    }

    #[tokio::test]
    async fn test_credentials_stored_encrypted() {
        let pool = setup_test_db().await;

        // Initialize crypto for test (OnceLock may already be set by another test — absorb)
        let key = crate::crypto::generate_random_key();
        let _ = crate::crypto::init_crypto(key);

        // Simulate encrypted credentials
        let plaintext = r#"{"access_token": "secret123"}"#;
        let encrypted = crate::crypto::encrypt(plaintext).expect("Encryption failed");

        // Insert with encrypted creds
        sqlx::query(
            "INSERT INTO accounts (service_id, email, credentials_json, is_active) VALUES (1, 'creds@test.com', ?, 1)"
        )
        .bind(&encrypted)
        .execute(&pool)
        .await
        .expect("Failed to insert account");

        // Fetch and verify encrypted value is different from plaintext
        let (stored_creds,): (String,) =
            sqlx::query_as("SELECT credentials_json FROM accounts WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to fetch credentials");

        assert_ne!(stored_creds, plaintext);

        // Decrypt and verify
        let decrypted = crate::crypto::decrypt(&stored_creds).expect("Decryption failed");
        assert_eq!(decrypted, plaintext);
    }

    #[tokio::test]
    async fn test_unique_constraint_service_email() {
        let pool = setup_test_db().await;

        // Insert first account
        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'dupe@test.com', 1)",
        )
        .execute(&pool)
        .await
        .expect("Failed to insert first account");

        // Try to insert duplicate - should fail
        let result = sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'dupe@test.com', 1)",
        )
        .execute(&pool)
        .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_multiple_accounts_per_service() {
        let pool = setup_test_db().await;

        // Insert multiple accounts for same service with different emails
        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'user1@test.com', 1)",
        )
        .execute(&pool)
        .await
        .expect("Failed to insert first account");

        sqlx::query(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'user2@test.com', 1)",
        )
        .execute(&pool)
        .await
        .expect("Failed to insert second account");

        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = 1")
            .fetch_one(&pool)
            .await
            .expect("Failed to count accounts");

        assert_eq!(count.0, 2);

        // Multi-cuenta: varias filas por servicio SÍ, pero exactamente UNA activa.
        // El seed las deja a las dos activas a propósito (el estado que el upsert,
        // add_account y set_active_account ya no producen) y se comprueba que
        // activar una de ellas deja el invariante entero.
        let (first_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 ORDER BY id LIMIT 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to read first account");
        let (second_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 ORDER BY id DESC LIMIT 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to read second account");

        let active_before: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to count active accounts");
        assert_eq!(
            active_before.0, 2,
            "el seed parte de dos activas (estado que la app ya no produce)"
        );

        activate_account_exclusive(&pool, first_id)
            .await
            .expect("set_active_account must succeed");

        let (active_after,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to count active accounts");
        assert_eq!(
            active_after, 1,
            "activar una cuenta deja exactamente UNA activa por servicio"
        );

        let (which_active,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to read the active account");
        assert_eq!(which_active, first_id);
        let (still_there,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to count accounts");
        assert_eq!(still_there, 2, "activar NO borra ninguna fila del servicio");

        // Volver a la segunda la deja activa; el servicio nunca queda con dos.
        activate_account_exclusive(&pool, second_id)
            .await
            .expect("switching back must succeed");
        let (active_after2,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .expect("Failed to count active accounts");
        assert_eq!(active_after2, 1);
    }

    /// Multi-cuenta: `add_account` inserta la fila activa y desactiva a sus
    /// hermanas en la MISMA transacción. Antes las dos quedaban activas y el
    /// resolvedor `is_active = 1 ORDER BY id DESC LIMIT 1` saltaba entre ellas.
    #[tokio::test]
    async fn test_add_account_deactivates_sibling_accounts() {
        let pool = setup_test_db().await;

        let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .expect("Failed to get qobuz id");

        let first = insert_account_exclusive(
            &pool,
            service_id,
            "enc_1",
            Some("One"),
            Some("one@test.com"),
        )
        .await
        .expect("first account insert");
        let second = insert_account_exclusive(
            &pool,
            service_id,
            "enc_2",
            Some("Two"),
            Some("two@test.com"),
        )
        .await
        .expect("second account insert");

        let (active_count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = ? AND is_active = 1")
                .bind(service_id)
                .fetch_one(&pool)
                .await
                .expect("Failed to count active accounts");
        assert_eq!(
            active_count, 1,
            "añadir una cuenta no puede dejar dos activas"
        );

        let (active_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = ? AND is_active = 1")
                .bind(service_id)
                .fetch_one(&pool)
                .await
                .expect("Failed to read active account");
        assert_eq!(active_id, second, "la cuenta recién añadida es la activa");

        let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
            .bind(service_id)
            .fetch_one(&pool)
            .await
            .expect("Failed to count accounts");
        assert_eq!(total, 2, "la cuenta previa se conserva");

        // Y la cuenta anterior se puede volver a activar.
        activate_account_exclusive(&pool, first)
            .await
            .expect("re-activate");
        let (back,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = ? AND is_active = 1")
                .bind(service_id)
                .fetch_one(&pool)
                .await
                .expect("Failed to read active account");
        assert_eq!(back, first);
    }

    #[tokio::test]
    async fn test_get_service_fallback_account_ids_priority_and_immutability() {
        let pool = setup_test_db().await;
        let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'tidal'")
            .fetch_one(&pool)
            .await
            .expect("Failed to get tidal service id");

        let acc1 = insert_account_exclusive(
            &pool,
            service_id,
            "enc_1",
            Some("Acc One"),
            Some("one@tidal.com"),
        )
        .await
        .expect("acc1");

        let acc2 = insert_account_exclusive(
            &pool,
            service_id,
            "enc_2",
            Some("Acc Two"),
            Some("two@tidal.com"),
        )
        .await
        .expect("acc2");

        // acc2 was inserted last so it is active; acc1 is inactive
        let fallback_order = get_service_fallback_account_ids(&pool, "tidal", None)
            .await
            .expect("fallback order");
        assert_eq!(
            fallback_order,
            vec![acc2, acc1],
            "Active account must come first, followed by inactive sibling"
        );

        // Requesting preferred account overrides order without modifying is_active
        let preferred_order = get_service_fallback_account_ids(&pool, "tidal", Some(acc1))
            .await
            .expect("preferred order");
        assert_eq!(
            preferred_order,
            vec![acc1, acc2],
            "Preferred account must come first when requested"
        );

        // Verify SQLite is_active is completely untouched
        let (active_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = ? AND is_active = 1")
                .bind(service_id)
                .fetch_one(&pool)
                .await
                .expect("Failed to read active account");
        assert_eq!(
            active_id, acc2,
            "is_active invariant in SQLite must not be modified by fallback resolution"
        );
    }

    #[tokio::test]
    async fn test_get_service_fallback_account_ids_orders_by_streaming_entitlement() {
        let pool = setup_test_db().await;
        let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .expect("Failed to get qobuz service id");

        // Inserted so that a plain `id DESC` sort would invert the intended
        // order: the account WITHOUT streaming is the newest on purpose.
        let acc_no_stream = insert_account_exclusive(
            &pool,
            service_id,
            "enc_no",
            Some("No Streaming"),
            Some("no@qobuz.com"),
        )
        .await
        .expect("acc_no_stream");
        let acc_unknown = insert_account_exclusive(
            &pool,
            service_id,
            "enc_unknown",
            Some("Unknown"),
            Some("unknown@qobuz.com"),
        )
        .await
        .expect("acc_unknown");
        let acc_streaming = insert_account_exclusive(
            &pool,
            service_id,
            "enc_yes",
            Some("Streaming"),
            Some("yes@qobuz.com"),
        )
        .await
        .expect("acc_streaming");

        sqlx::query("UPDATE accounts SET streaming_entitled = 0 WHERE id = ?")
            .bind(acc_no_stream)
            .execute(&pool)
            .await
            .expect("mark acc_no_stream");
        // acc_unknown keeps the migration default of -1.
        sqlx::query("UPDATE accounts SET streaming_entitled = 1 WHERE id = ?")
            .bind(acc_streaming)
            .execute(&pool)
            .await
            .expect("mark acc_streaming");

        let order = get_service_fallback_account_ids(&pool, "qobuz", None)
            .await
            .expect("fallback order");

        assert_eq!(
            order,
            vec![acc_streaming, acc_unknown, acc_no_stream],
            "An account with streaming must outrank an unknown one, which must outrank one without"
        );
    }

    // ==============================================
    // summarize_stored_credentials: secret-free kind
    // ==============================================

    use crate::commands::types::{StoredCredentialKind, StoredCredentialState};
    use serde_json::json;

    #[test]
    fn cookie_plus_cookie_alias_access_token_reports_cookie() {
        // Deezer saves its ARL twice: once as `arl`, once as `access_token`
        // (scripts/auth_bridge.py:376). The duplicate is the SAME secret, so the
        // account holds one cookie — not a cookie plus an OAuth session.
        let state = summarize_stored_credentials(Some(
            &json!({ "arl": "arlcookie", "access_token": "arlcookie" }),
        ));

        assert_eq!(state.kind, StoredCredentialKind::Cookie);
        assert!(state.has_cookie);
        assert!(
            state.has_token,
            "a cookie is a token-shaped secret, so has_token must stay true"
        );
        assert!(!state.has_password);
        assert!(!state.auto_refreshable);
        assert!(state.has_credential);
    }

    #[test]
    fn password_only_account_reports_password() {
        let state = summarize_stored_credentials(Some(&json!({
            "username": "ana@example.com",
            "password": "user-password",
        })));

        assert_eq!(state.kind, StoredCredentialKind::Password);
        assert!(state.has_password);
        assert!(!state.has_cookie);
        assert!(!state.has_token);
        assert!(!state.auto_refreshable);
        assert!(state.has_credential);
    }

    #[test]
    fn oauth_access_token_with_refresh_token_stays_oauth() {
        // A REAL OAuth access token is not a cookie alias: it differs from
        // every stored cookie and comes with a refresh token.
        let state = summarize_stored_credentials(Some(&json!({
            "access_token": "oauth-access",
            "refresh_token": "oauth-refresh",
        })));

        assert_eq!(state.kind, StoredCredentialKind::Oauth);
        assert!(state.has_token);
        assert!(state.auto_refreshable);
        assert!(!state.has_password);
        assert!(!state.has_cookie);
    }

    #[test]
    fn oauth_access_token_plus_cookie_reports_mixed_not_alias() {
        // access_token that DIFFERS from the stored cookie is a second secret:
        // a Spotify session holding both an OAuth token and an sp_dc cookie.
        let state = summarize_stored_credentials(Some(&json!({
            "sp_dc": "browsercookie",
            "access_token": "oauth-access",
            "refresh_token": "oauth-refresh",
        })));

        assert_eq!(state.kind, StoredCredentialKind::Mixed);
        assert!(state.has_cookie);
        assert!(state.has_token);
        assert!(state.auto_refreshable);
    }

    #[test]
    fn identity_metadata_alone_is_not_a_credential() {
        let state = summarize_stored_credentials(Some(&json!({ "user_id": "1234567" })));

        assert_eq!(state.kind, StoredCredentialKind::None);
        assert_eq!(state, StoredCredentialState::default());
    }

    #[test]
    fn non_object_or_missing_credentials_report_none() {
        assert_eq!(
            summarize_stored_credentials(None),
            StoredCredentialState::default()
        );
        assert_eq!(
            summarize_stored_credentials(Some(&serde_json::Value::Null)),
            StoredCredentialState::default()
        );
        assert_eq!(
            summarize_stored_credentials(Some(&json!("just-a-string"))),
            StoredCredentialState::default()
        );
    }
}
