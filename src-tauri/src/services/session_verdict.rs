//! Un 401 es un veredicto sobre la CUENTA, no sobre la canción.
//!
//! Se comprueba una sola vez contra el endpoint de usuario del proveedor
//! (`user/get` en Qobuz, `sessions` en Tidal). Si lo confirma, la cuenta se
//! marca para reconectar por la puerta de siempre
//! (`account_refresh::handle_credential_rejection`, ADR-0007 decisión 14) y se
//! avisa una vez. Desde ahí, y mientras el servicio no tenga ninguna cuenta
//! válida, no se le lanzan más peticiones de descarga ni de catálogo: cada
//! fila prueba otro servicio o espera a la reconexión.
//!
//! Una cuenta BLOQUEADA por el proveedor (Qobuz: `USER_BLOCKED`) es otro
//! veredicto: reconectar no lo arregla. No se le envía ninguna petición más
//! con ese token, no se rota a otra cuenta del mismo servicio y la cola del
//! servicio se para hasta que la persona pida volver a comprobarlo.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sqlx::SqlitePool;

use crate::commands::account_refresh::{
    self, CredentialRefreshTransport, RefreshOutcome, RejectionOutcome,
};

/// Servicios de descarga con sesión de usuario que se puede comprobar.
const SERVICES: [&str; 2] = ["qobuz", "tidal"];

const EXPIRED_MARKER: &str = "SessionExpired[";
const BLOCKED_MARKER: &str = "AccountBlocked[";
/// Código con el que Qobuz dice que ha bloqueado la cuenta.
const PROVIDER_BLOCK_CODE: &str = "USER_BLOCKED";
/// `accounts.invalid_reason` de una cuenta bloqueada por el proveedor.
pub const ACCOUNT_BLOCKED_REASON: &str = "account_blocked";
const BLOCKED_MESSAGE: &str = "Qobuz blocked this account. Contact Qobuz support.";

/// Tokens de Qobuz cuyo rechazo ya está confirmado (`true`: cuenta bloqueada).
/// No se vuelven a enviar, tampoco desde las descargas que ya iban en vuelo.
static REFUSED_TOKENS: LazyLock<RwLock<HashMap<String, bool>>> = LazyLock::new(Default::default);
/// Base en la que se anota un bloqueo visto por un cliente HTTP.
static STORE: LazyLock<RwLock<Option<SqlitePool>>> = LazyLock::new(Default::default);
/// Servicios cuya cuenta se está comprobando: aún no se usan.
static HELD: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);

/// Cuánto se cree una sesión que acaba de responder bien: una ráfaga de
/// 401 sueltos no repite la comprobación por canción.
const CONFIRMED_VALID_FOR: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// El proveedor rechaza la sesión: la cuenta está marcada para reconectar.
    Expired,
    /// El proveedor ha bloqueado la cuenta.
    Blocked,
    /// La sesión responde: el rechazo habla de lo que se pidió.
    Valid,
    /// No se pudo preguntar (red, 5xx): ni se marca ni se culpa a la pista.
    Unreachable,
    /// No hay nada que comprobar o el endpoint no dio un veredicto.
    NotChecked,
}

/// Comprobaciones recientes con respuesta buena, por cuenta y credencial (una
/// reconexión cambia la credencial y se vuelve a preguntar). El mutex se
/// mantiene durante la comprobación: las descargas concurrentes esperan su
/// resultado en vez de repetirla.
static CONFIRMED: LazyLock<tokio::sync::Mutex<HashMap<(i64, String), Instant>>> =
    LazyLock::new(Default::default);

fn display_name(service: &str) -> &'static str {
    if service.eq_ignore_ascii_case("tidal") {
        "Tidal"
    } else {
        "Qobuz"
    }
}

/// Error con el que una descarga dice «espera a que se reconecte `service`».
/// Sin cifras: el worker no lo puede confundir con un status HTTP.
pub fn expired_error(service: &str) -> String {
    format!(
        "{EXPIRED_MARKER}{}]: {} session expired. Reconnect the account in Accounts.",
        service.to_ascii_lowercase(),
        display_name(service)
    )
}

/// Error con el que una descarga dice que la cuenta de `service` está
/// bloqueada.
pub fn blocked_error(service: &str) -> String {
    format!(
        "{BLOCKED_MARKER}{}]: {} blocked this account. Contact {} support; \
         reconnecting will not fix it.",
        service.to_ascii_lowercase(),
        display_name(service),
        display_name(service)
    )
}

/// ¿La respuesta o el error dicen que la cuenta está bloqueada?
pub fn is_blocked_response(text: &str) -> bool {
    text.contains(PROVIDER_BLOCK_CODE) || text.contains(BLOCKED_MARKER)
}

fn marked_service(error: &str, marker: &str) -> Option<&'static str> {
    let rest = error.split_once(marker)?.1;
    let name = rest.split_once(']')?.0;
    SERVICES.into_iter().find(|service| *service == name)
}

/// El servicio de un [`expired_error`], aunque venga envuelto en otro texto.
pub fn expired_service(error: &str) -> Option<&'static str> {
    marked_service(error, EXPIRED_MARKER)
}

/// El servicio de un [`blocked_error`].
pub fn blocked_service(error: &str) -> Option<&'static str> {
    marked_service(error, BLOCKED_MARKER)
}

/// El servicio que no puede seguir: caducado o bloqueado.
pub fn stopped_service(error: &str) -> Option<&'static str> {
    expired_service(error).or_else(|| blocked_service(error))
}

/// El freno de los adaptadores de descarga: sin ninguna sesión válida del
/// servicio no se le lanza nada.
pub async fn stopped_error(db: Option<&SqlitePool>, service: &str) -> Option<String> {
    let db = db?;
    if is_stopped(db, service).await {
        Some(stop_error(db, service).await)
    } else {
        None
    }
}

/// El error que corresponde a un servicio parado.
pub async fn stop_error(db: &SqlitePool, service: &str) -> String {
    if is_provider_blocked(db, service).await {
        blocked_error(service)
    } else {
        expired_error(service)
    }
}

/// Dónde anotar los bloqueos que ven los clientes HTTP. Además recuerda los
/// tokens de las cuentas ya bloqueadas, para no enviarlos tras un reinicio.
pub async fn install(db: &SqlitePool) {
    if let Ok(mut store) = STORE.write() {
        *store = Some(db.clone());
    }
    for (_, token) in qobuz_tokens(db, true).await {
        refuse(&token, true);
    }
}

fn refuse(token: &str, blocked: bool) {
    if let Ok(mut tokens) = REFUSED_TOKENS.write() {
        let known = tokens.entry(token.to_string()).or_default();
        *known |= blocked;
    }
}

async fn refuse_account(db: &SqlitePool, account_id: i64, blocked: bool) {
    for (id, token) in qobuz_tokens(db, false).await {
        if id == account_id {
            refuse(&token, blocked);
        }
    }
}

/// El error con el que se responde, sin salir a la red, a un token ya
/// rechazado.
pub fn refusal(token: &str) -> Option<String> {
    let blocked = *REFUSED_TOKENS.read().ok()?.get(token)?;
    Some(if blocked {
        blocked_error("qobuz")
    } else {
        expired_error("qobuz")
    })
}

async fn qobuz_tokens(db: &SqlitePool, only_blocked: bool) -> Vec<(i64, String)> {
    let rows: Result<Vec<(i64, String)>, sqlx::Error> = sqlx::query_as(
        "SELECT a.id, COALESCE(a.credentials_json, '') FROM accounts a \
         JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = 'qobuz' AND (? = 0 OR a.invalid_reason = ?)",
    )
    .bind(only_blocked)
    .bind(ACCOUNT_BLOCKED_REASON)
    .fetch_all(db)
    .await;
    let rows = rows.unwrap_or_else(|error| {
        tracing::warn!(%error, "Could not read the Qobuz accounts");
        Vec::new()
    });
    rows.into_iter()
        .filter_map(|(id, encrypted)| {
            let plain = crate::crypto::decrypt(&encrypted).ok()?;
            let credentials: Value = serde_json::from_str(&plain).ok()?;
            let token = ["user_auth_token", "auth_token"]
                .iter()
                .find_map(|key| credentials[*key].as_str())?
                .to_string();
            Some((id, token))
        })
        .collect()
}

/// Un cliente HTTP ha visto el bloqueo con este token.
pub async fn report_blocked(token: &str) {
    refuse(token, true);
    let store = STORE.read().ok().and_then(|store| store.clone());
    let Some(db) = store else { return };
    for (account_id, stored) in qobuz_tokens(&db, false).await {
        if stored == token {
            mark_blocked(&db, account_id).await;
        }
    }
}

/// Marca la cuenta como bloqueada y avisa una vez.
pub async fn mark_blocked(db: &SqlitePool, account_id: i64) {
    refuse_account(db, account_id, true).await;
    let marked = crate::db::write_or_log(
        "session_mark_blocked",
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 1, invalid_reason = ?, \
             last_auth_error = ?, last_auth_error_at = ? \
             WHERE id = ? AND IFNULL(invalid_reason, '') <> ?",
        )
        .bind(ACCOUNT_BLOCKED_REASON)
        .bind(BLOCKED_MESSAGE)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(account_id)
        .bind(ACCOUNT_BLOCKED_REASON)
        .execute(db),
    )
    .await;
    if marked.is_some_and(|result| result.rows_affected() > 0) {
        tracing::warn!(
            account_id,
            "Qobuz blocked this account; nothing else is sent with it"
        );
        crate::commands::emit_auth_state_updated_for_account(
            "qobuz",
            "invalidated",
            Some(account_id),
            Some(BLOCKED_MESSAGE),
        );
        announce(
            db,
            "qobuz",
            account_id,
            "Qobuz blocked this account".to_string(),
            "Contact Qobuz support: reconnecting will not fix it. Qobuz downloads are stopped."
                .to_string(),
        )
        .await;
    }
}

/// La persona ha pedido comprobar de nuevo la cuenta: su token puede enviarse.
pub async fn forget_refusal(db: &SqlitePool, account_id: i64) {
    for (id, token) in qobuz_tokens(db, false).await {
        if id == account_id {
            if let Ok(mut tokens) = REFUSED_TOKENS.write() {
                tokens.remove(&token);
            }
        }
    }
}

/// Mientras viva, `service` cuenta como parado: su cuenta se está comprobando.
pub struct Hold(String);

pub fn hold(service: &str) -> Hold {
    let service = service.to_ascii_lowercase();
    if let Ok(mut held) = HELD.lock() {
        held.push(service.clone());
    }
    Hold(service)
}

impl Drop for Hold {
    fn drop(&mut self) {
        if let Ok(mut held) = HELD.lock() {
            if let Some(position) = held.iter().position(|service| *service == self.0) {
                held.swap_remove(position);
            }
        }
    }
}

pub fn held_services() -> Vec<String> {
    HELD.lock().map(|held| held.clone()).unwrap_or_default()
}

/// ¿El mensaje nombra un 401 como número suelto?
pub fn mentions_unauthorized(error: &str) -> bool {
    error
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|token| token.trim_start_matches(|c: char| c.is_ascii_alphabetic()))
        .any(|token| token == "401")
}

/// Servicios que no se pueden usar: sin ninguna cuenta habilitada con la
/// sesión válida, con alguna bloqueada por el proveedor o en comprobación.
pub async fn stopped_services(db: &SqlitePool) -> Vec<String> {
    let stopped: Result<Vec<String>, sqlx::Error> = sqlx::query_scalar(
        "SELECT LOWER(s.name) FROM services s \
         WHERE LOWER(s.name) IN ('qobuz', 'tidal') \
           AND EXISTS (SELECT 1 FROM accounts a WHERE a.service_id = s.id AND a.state = 'enabled') \
           AND (NOT EXISTS (SELECT 1 FROM accounts a WHERE a.service_id = s.id \
                  AND a.state = 'enabled' AND IFNULL(a.credentials_invalid, 0) = 0) \
                OR EXISTS (SELECT 1 FROM accounts a WHERE a.service_id = s.id \
                  AND a.state = 'enabled' AND a.invalid_reason = ?))",
    )
    .bind(ACCOUNT_BLOCKED_REASON)
    .fetch_all(db)
    .await;
    let mut stopped = stopped.unwrap_or_else(|error| {
        tracing::warn!(%error, "Could not read which services need attention");
        Vec::new()
    });
    for service in held_services() {
        if !stopped.contains(&service) {
            stopped.push(service);
        }
    }
    stopped
}

pub async fn is_stopped(db: &SqlitePool, service: &str) -> bool {
    stopped_services(db)
        .await
        .iter()
        .any(|stopped| stopped.eq_ignore_ascii_case(service))
}

/// ¿Alguna cuenta habilitada del servicio está bloqueada por el proveedor?
pub async fn is_provider_blocked(db: &SqlitePool, service: &str) -> bool {
    let blocked: Result<i64, sqlx::Error> = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = LOWER(?) AND a.state = 'enabled' AND a.invalid_reason = ?",
    )
    .bind(service)
    .bind(ACCOUNT_BLOCKED_REASON)
    .fetch_one(db)
    .await;
    match blocked {
        Ok(count) => count > 0,
        Err(error) => {
            tracing::warn!(%error, service, "Could not read whether an account is blocked");
            false
        }
    }
}

/// La cuenta con la que se habla con un servicio cuando nadie nombra otra.
pub(crate) async fn default_account(db: &SqlitePool, service: &str) -> Option<i64> {
    let found: Result<Option<i64>, sqlx::Error> = sqlx::query_scalar(
        "SELECT a.id FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = LOWER(?) AND a.state = 'enabled' \
         ORDER BY IFNULL(a.credentials_invalid, 0), a.is_active DESC, a.id DESC LIMIT 1",
    )
    .bind(service)
    .fetch_optional(db)
    .await;
    found.unwrap_or_else(|error| {
        tracing::warn!(%error, service, "Could not read the account to verify");
        None
    })
}

/// Comprueba la sesión de una cuenta tras un 401. Ver el módulo.
pub async fn verify(
    db: &SqlitePool,
    service: &str,
    account_id: Option<i64>,
    transport: &dyn CredentialRefreshTransport,
) -> Verdict {
    let service = service.to_ascii_lowercase();
    if !SERVICES.contains(&service.as_str()) {
        return Verdict::NotChecked;
    }
    let account_id = match account_id {
        Some(id) => id,
        None => match default_account(db, &service).await {
            Some(id) => id,
            None => return Verdict::NotChecked,
        },
    };

    let mut confirmed = CONFIRMED.lock().await;

    // Tidal publica la expiración: un token vencido se renueva antes de
    // preguntar, o el 401 marcaría una cuenta que solo había que refrescar.
    match account_refresh::refresh_account_credential(
        db,
        &service,
        account_id,
        transport,
        account_refresh::now_epoch_secs(),
    )
    .await
    {
        Ok(RefreshOutcome::NeedsReauth | RefreshOutcome::MarkedForReauth) => {
            return if is_provider_blocked(db, &service).await {
                Verdict::Blocked
            } else {
                refuse_account(db, account_id, false).await;
                Verdict::Expired
            }
        }
        Ok(RefreshOutcome::RetryLater) => return Verdict::Unreachable,
        Ok(RefreshOutcome::Refreshed | RefreshOutcome::NotNeeded) => {}
        Err(error) => {
            tracing::warn!(%error, service = %service, account_id, "Could not load the account to verify");
            return Verdict::NotChecked;
        }
    }

    let stored: Result<Option<String>, sqlx::Error> =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(db)
            .await;
    let Ok(Some(encrypted)) = stored else {
        return Verdict::NotChecked;
    };
    let key = (account_id, encrypted.clone());
    if confirmed
        .get(&key)
        .is_some_and(|at| at.elapsed() < CONFIRMED_VALID_FOR)
    {
        return Verdict::Valid;
    }
    let Some(credentials) = crate::crypto::decrypt(&encrypted)
        .ok()
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
    else {
        return Verdict::NotChecked;
    };

    let probed = match service.as_str() {
        "qobuz" => probe_qobuz(db, account_id, &credentials).await,
        _ => probe_tidal(&credentials).await,
    };
    if probed == Verdict::Blocked {
        mark_blocked(db, account_id).await;
        return Verdict::Blocked;
    }
    if probed != Verdict::Expired {
        if probed == Verdict::Valid {
            confirmed.insert(key, Instant::now());
        }
        return probed;
    }

    match account_refresh::handle_credential_rejection(
        db,
        &service,
        account_id,
        401,
        transport,
        "the provider rejected the session on its user endpoint",
    )
    .await
    {
        Ok(RejectionOutcome::MarkedForReauth) => {
            refuse_account(db, account_id, false).await;
            announce_expired(db, &service, account_id).await;
            Verdict::Expired
        }
        Ok(RejectionOutcome::AlreadyMarked) => {
            refuse_account(db, account_id, false).await;
            Verdict::Expired
        }
        // Credencial renovada o renovación que no llegó: se reintenta.
        Ok(_) => Verdict::Unreachable,
        Err(error) => {
            tracing::warn!(%error, service = %service, account_id, "Could not mark the rejected session");
            Verdict::NotChecked
        }
    }
}

async fn probe_qobuz(db: &SqlitePool, account_id: i64, credentials: &Value) -> Verdict {
    let Ok(token) =
        crate::commands::service::resolve_qobuz_user_auth_token(db, account_id, credentials).await
    else {
        return Verdict::NotChecked;
    };
    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, token);
    match client.get_user_raw().await {
        Ok(_) => Verdict::Valid,
        Err(error) if is_blocked_response(&error) => Verdict::Blocked,
        Err(error) if error.starts_with("Qobuz API error (401") => Verdict::Expired,
        Err(error) if error.starts_with("Qobuz API error (4") => Verdict::NotChecked,
        Err(_) => Verdict::Unreachable,
    }
}

async fn probe_tidal(credentials: &Value) -> Verdict {
    let Some(token) = credentials["access_token"]
        .as_str()
        .filter(|token| !token.trim().is_empty())
    else {
        return Verdict::NotChecked;
    };
    let base = std::env::var("TIDAL_API_BASE_URL")
        .ok()
        .filter(|base| !base.trim().is_empty())
        .unwrap_or_else(|| "https://api.tidal.com/v1".to_string());
    let response = crate::download::http_client::create_http_client()
        .get(format!("{}/sessions", base.trim_end_matches('/')))
        .bearer_auth(token)
        .timeout(Duration::from_secs(10))
        .send()
        .await;
    match response.map(|response| response.status()) {
        Ok(status) if status.is_success() => Verdict::Valid,
        Ok(status) if status.as_u16() == 401 => Verdict::Expired,
        Ok(status) if status.is_server_error() || status.as_u16() == 429 => Verdict::Unreachable,
        Ok(_) => Verdict::NotChecked,
        Err(_) => Verdict::Unreachable,
    }
}

/// El único aviso de una sesión caducada: sale cuando la cuenta se marca.
async fn announce_expired(db: &SqlitePool, service: &str, account_id: i64) {
    let name = display_name(service);
    announce(
        db,
        service,
        account_id,
        format!("{name} session expired"),
        format!(
            "Reconnect your {name} account in Accounts. Downloads that need it are waiting \
             and resume on their own."
        ),
    )
    .await;
}

async fn announce(db: &SqlitePool, service: &str, account_id: i64, title: String, body: String) {
    let Some(handle) = crate::commands::accounts::get_global_app_handle() else {
        return;
    };
    if !crate::tray::notification_category_enabled(db, "download", true).await {
        return;
    }
    let notification = crate::commands::AppNotification::new(
        crate::commands::NotificationKind::Error,
        title,
        body,
        crate::commands::NotificationCategory::Download,
        Some(serde_json::json!({
            "status": "requires_auth",
            "service": service,
            "account_id": account_id,
        })),
    );
    if let Err(error) = crate::commands::emit_app_notification(handle, &notification) {
        tracing::warn!(%error, "Could not show the account notice");
    }
}
