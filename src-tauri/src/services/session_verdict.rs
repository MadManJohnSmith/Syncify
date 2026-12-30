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
//!
//! ## Máquina de estados de una cuenta
//!
//! `tests/session_expiry_test.rs` tiene un caso por celda
//! (`TRANSITIONS`, `RECONNECT_OUTCOMES`). «—» = no sale ninguna petición y no
//! cambia nada.
//!
//! | evento \ estado | sana | caducada | bloqueada | pendiente | pausada |
//! |---|---|---|---|---|---|
//! | éxito | sana | — | — | sana | sana |
//! | 401 | caducada | — | — | caducada | pausada |
//! | 403 | sana | — | — | pendiente | sana |
//! | `USER_BLOCKED` | bloqueada | — | — | bloqueada | bloqueada |
//! | 5xx | sana | — | — | pendiente | sana |
//! | red | sana | — | — | pendiente | sana |
//! | reinicio | sana | caducada | bloqueada | se comprueba | sana |
//! | reconexión buena | sana | sana | sana | sana | sana |
//!
//! En pendiente el evento es lo que recibe su comprobación; en pausada, la
//! primera petición al vencer la pausa (ese 401 es uno que `user/get` no
//! confirma). Mientras dura la pausa no sale nada.
//!
//! Sana: un 401 que `user/get` no confirma no cambia la cuenta; tres canciones
//! distintas rechazadas en un mismo endpoint pausan el servicio. Una
//! comprobación no concluyente (red, 5xx, 429, 403) también lo pausa.
//!
//! Reconexión que no sale bien: 401 → caducada; `USER_BLOCKED` → bloqueada;
//! 403, 5xx o red → pendiente. Desde bloqueada, ninguna de ellas la libera:
//! sigue bloqueada, sin comprobaciones automáticas, hasta que una comprobación
//! pedida por la persona salga bien.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sqlx::SqlitePool;
use syncify_core_domain::account_http::{self, AccountGate, GateFuture, Judged, Provider};

use crate::commands::account_refresh::{
    self, CredentialRefreshTransport, RefreshOutcome, RejectionOutcome,
};

/// Los errores de cuenta se escriben una sola vez y en inglés llano, tal cual
/// los ve la persona; el resto del código los reconoce por la misma frase.
const EXPIRED_SENTENCE: &str = "session expired. Reconnect the account in Accounts.";
const BLOCKED_SENTENCE: &str = "blocked this account.";
const PAUSED_SENTENCE: &str = "is not accepting requests. Syncify retries on its own.";
/// Error temporal: no se pudo leer la cuenta. No dice nada de ella.
const UNREADABLE: &str =
    "Network error: Syncify could not read the account, so nothing was sent. It will retry.";

/// Servicios de descarga con sesión de usuario que se puede comprobar.
const SERVICES: [&str; 2] = ["qobuz", "tidal"];

/// Código con el que Qobuz dice que ha bloqueado la cuenta.
const PROVIDER_BLOCK_CODE: &str = "USER_BLOCKED";
/// `accounts.invalid_reason` de una cuenta bloqueada por el proveedor.
pub const ACCOUNT_BLOCKED_REASON: &str = "account_blocked";
/// `accounts.invalid_reason` de una cuenta recién guardada que aún no se ha
/// podido comprobar.
pub const ACCOUNT_PENDING_REASON: &str = "check_pending";
const BLOCKED_MESSAGE: &str = "Qobuz blocked this account. Contact Qobuz support.";

/// Tokens cuyo rechazo ya está confirmado (`true`: cuenta bloqueada). Cubre
/// los que no están guardados tal cual en la cuenta.
static REFUSED_TOKENS: LazyLock<RwLock<HashMap<String, bool>>> = LazyLock::new(Default::default);
/// Base que consulta el portero.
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
/// reconexión cambia la credencial y se vuelve a preguntar).
static CONFIRMED: LazyLock<Mutex<HashMap<(i64, String), Instant>>> =
    LazyLock::new(Default::default);

/// Una comprobación a la vez por cuenta: las descargas concurrentes esperan su
/// resultado en vez de repetirla, y una colgada no detiene a las demás cuentas.
static VERIFYING: LazyLock<Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);
/// Límite de una comprobación, renovación de token incluida.
static VERIFY_TIMEOUT_MS: AtomicU64 = AtomicU64::new(30_000);

#[cfg(any(test, feature = "test-helpers"))]
pub fn set_verify_timeout_for_test(limit: Duration) {
    VERIFY_TIMEOUT_MS.store(limit.as_millis() as u64, Ordering::Relaxed);
}

/// Ninguna espera al proveedor con un servicio retenido, un cerrojo o una
/// comprobación en marcha pasa de este límite.
pub async fn bounded<F: std::future::Future>(
    work: F,
) -> Result<F::Output, tokio::time::error::Elapsed> {
    let limit = Duration::from_millis(VERIFY_TIMEOUT_MS.load(Ordering::Relaxed));
    tokio::time::timeout(limit, work).await
}

/// Rechazos de credencial seguidos que pausan un servicio aunque el endpoint
/// de usuario responda bien.
const REJECTIONS_BEFORE_PAUSE: u32 = 3;
const PAUSE_CAP: Duration = Duration::from_secs(15 * 60);
static PAUSE_BASE_MS: AtomicU64 = AtomicU64::new(30_000);

#[derive(Default)]
struct Breaker {
    /// Por endpoint, las canciones (u otros ítems) rechazadas desde su último
    /// éxito.
    rejected: HashMap<String, HashSet<String>>,
    level: u32,
    until: Option<Instant>,
}

impl Breaker {
    fn paused(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() < until)
    }
}

/// (endpoint, ítem) de una petición: los ids de la ruta se sustituyen y, con
/// los de la consulta, identifican lo pedido.
fn endpoint_and_item(path: &str, query: &str) -> (String, String) {
    let is_id = |segment: &str| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
    let endpoint = path
        .split('/')
        .map(|segment| if is_id(segment) { "{}" } else { segment })
        .collect::<Vec<_>>()
        .join("/");
    let mut item: Vec<&str> = path.split('/').filter(|segment| is_id(segment)).collect();
    item.extend(
        query
            .split('&')
            .filter(|pair| pair.starts_with("track_id=") || pair.starts_with("album_id=")),
    );
    (endpoint, item.join(" "))
}

/// Los endpoints heredados de Tidal responden 401 con sesiones sanas cuando no
/// sirven la calidad pedida: no dicen nada de la cuenta.
fn is_legacy_tidal_playback(endpoint: &str) -> bool {
    endpoint.ends_with("/tracks/{}/streamUrl") || endpoint.ends_with("/tracks/{}/url")
}

static BREAKERS: LazyLock<Mutex<HashMap<&'static str, Breaker>>> = LazyLock::new(Default::default);

/// Espera creciente con tope.
fn backoff(level: u32) -> Duration {
    Duration::from_millis(PAUSE_BASE_MS.load(Ordering::Relaxed))
        .saturating_mul(1 << level.min(16))
        .min(PAUSE_CAP)
}

#[cfg(any(test, feature = "test-helpers"))]
pub fn set_backoff_base_for_test(base: Duration) {
    PAUSE_BASE_MS.store(base.as_millis() as u64, Ordering::Relaxed);
}

fn service_key(service: &str) -> Option<&'static str> {
    SERVICES
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(service))
}

fn with_breaker<T>(service: &str, change: impl FnOnce(&mut Breaker) -> T) -> Option<T> {
    let key = service_key(service)?;
    let mut breakers = BREAKERS.lock().ok()?;
    Some(change(breakers.entry(key).or_default()))
}

fn open_pause(breaker: &mut Breaker) {
    // Las respuestas que ya iban en vuelo no alargan la misma pausa.
    if !breaker.paused() {
        breaker.until = Some(Instant::now() + backoff(breaker.level));
        breaker.level += 1;
    }
}

/// Detiene las peticiones al servicio un rato; se reanuda solo.
pub fn pause(service: &str) {
    with_breaker(service, open_pause);
    if let Ok(mut confirmed) = CONFIRMED.lock() {
        confirmed.clear();
    }
    tracing::warn!(service, "Requests to the service are paused for a while");
}

/// Anota un rechazo de credencial. `true`: ya son demasiados en ese endpoint.
fn count_rejection(service: &str, endpoint: &str, item: String) -> bool {
    with_breaker(service, |breaker| {
        let items = breaker.rejected.entry(endpoint.to_string()).or_default();
        // Sin ítem que distinguir, cada rechazo cuenta.
        let item = if item.is_empty() {
            format!("#{}", items.len())
        } else {
            item
        };
        items.insert(item);
        items.len() >= REJECTIONS_BEFORE_PAUSE as usize
    })
    .unwrap_or(false)
}

/// Ese endpoint ha respondido bien.
fn endpoint_succeeded(service: &str, endpoint: &str) {
    with_breaker(service, |breaker| {
        if breaker.rejected.remove(endpoint).is_some() && breaker.rejected.is_empty() {
            breaker.level = 0;
            breaker.until = None;
        }
    });
}

/// Una canción entregada entera: la sesión sirve para todo lo que hizo falta.
/// Una pausa ya abierta no la levanta una descarga que venía de antes.
pub fn delivered(service: &str) {
    with_breaker(service, |breaker| {
        breaker.rejected.clear();
        if !breaker.paused() {
            breaker.level = 0;
        }
    });
}

/// Un login nuevo: se empieza de cero.
pub fn reset_breaker(service: &str) {
    with_breaker(service, |breaker| *breaker = Breaker::default());
}

pub fn is_paused(service: &str) -> bool {
    with_breaker(service, |breaker| breaker.paused()).unwrap_or(false)
}

pub fn paused_services() -> Vec<String> {
    SERVICES
        .into_iter()
        .filter(|service| is_paused(service))
        .map(str::to_string)
        .collect()
}

tokio::task_local! {
    static PURPOSE: Purpose;
}

/// Para qué se está enviando. Lo normal es usar la cuenta; la comprobación y el
/// login que pide la persona se marcan por ámbito de tarea.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Use,
    Probe,
    UserCheck,
}

fn purpose() -> Purpose {
    PURPOSE.try_with(|purpose| *purpose).unwrap_or(Purpose::Use)
}

/// Lo que la persona ha pedido comprobar (login, reconexión) sale aunque la
/// cuenta esté marcada.
pub async fn user_check<F: std::future::Future>(work: F) -> F::Output {
    PURPOSE.scope(Purpose::UserCheck, work).await
}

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
    format!("{} {EXPIRED_SENTENCE}", display_name(service))
}

/// Error con el que una descarga dice que la cuenta de `service` está
/// bloqueada.
pub fn blocked_error(service: &str) -> String {
    format!(
        "{name} {BLOCKED_SENTENCE} Contact {name} support; reconnecting will not fix it.",
        name = display_name(service)
    )
}

/// Error con el que se responde mientras el servicio está en pausa.
pub fn paused_error(service: &str) -> String {
    format!("{} {PAUSED_SENTENCE}", display_name(service))
}

/// El servicio de un [`paused_error`].
pub fn paused_service(error: &str) -> Option<&'static str> {
    named_service(error, PAUSED_SENTENCE)
}

/// ¿La respuesta o el error dicen que la cuenta está bloqueada?
pub fn is_blocked_response(text: &str) -> bool {
    text.contains(PROVIDER_BLOCK_CODE) || blocked_service(text).is_some()
}

fn named_service(error: &str, sentence: &str) -> Option<&'static str> {
    SERVICES
        .into_iter()
        .find(|service| error.contains(&format!("{} {sentence}", display_name(service))))
}

/// El servicio de un [`expired_error`], aunque venga envuelto en otro texto.
pub fn expired_service(error: &str) -> Option<&'static str> {
    named_service(error, EXPIRED_SENTENCE)
}

/// El servicio de un [`blocked_error`].
pub fn blocked_service(error: &str) -> Option<&'static str> {
    named_service(error, BLOCKED_SENTENCE)
}

/// Lo que dice un error del portero. Cada caso se reconoce por su frase: nada
/// se deduce por descarte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Expired(&'static str),
    Blocked(&'static str),
    Paused(&'static str),
    /// No se pudo leer la cuenta: temporal, no dice nada de ella.
    Unreadable,
}

pub fn refusal_of(error: &str) -> Option<Refusal> {
    blocked_service(error)
        .map(Refusal::Blocked)
        .or_else(|| expired_service(error).map(Refusal::Expired))
        .or_else(|| paused_service(error).map(Refusal::Paused))
        .or_else(|| error.contains(UNREADABLE).then_some(Refusal::Unreadable))
}

/// El servicio que no puede seguir: caducado, bloqueado o en pausa.
pub fn stopped_service(error: &str) -> Option<&'static str> {
    match refusal_of(error)? {
        Refusal::Expired(service) | Refusal::Blocked(service) | Refusal::Paused(service) => {
            Some(service)
        }
        Refusal::Unreadable => None,
    }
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
    } else if is_paused(service)
        || held_services()
            .iter()
            .any(|held| held.eq_ignore_ascii_case(service))
    {
        // En comprobación todavía no se sabe nada de la sesión.
        paused_error(service)
    } else {
        expired_error(service)
    }
}

/// El login con usuario y contraseña no lleva token: con la cuenta bloqueada
/// solo sale si la persona lo pide.
pub async fn admit_login() -> Result<(), String> {
    match store() {
        Some(db) if purpose() != Purpose::UserCheck && is_provider_blocked(&db, "qobuz").await => {
            Err(blocked_error("qobuz"))
        }
        _ => Ok(()),
    }
}

/// Instala el portero de [`account_http::send`] sobre esta base y retoma las
/// comprobaciones que quedaron pendientes.
pub async fn install(db: &SqlitePool) {
    if let Ok(mut store) = STORE.write() {
        *store = Some(db.clone());
    }
    account_http::install(Arc::new(Gate));
    // Como tras un reinicio: de los bloqueos queda lo guardado.
    if let Ok(mut unsaved) = UNSAVED_BLOCKS.lock() {
        unsaved.clear();
    }
    // Lo ya rechazado no se envía aunque luego la base no se pueda leer.
    for service in SERVICES {
        for account in accounts_of(db, service).await.unwrap_or_default() {
            // Una marca sin motivo es la clave local dañada, no un rechazo:
            // se recupera sola y no puede quedar recordada.
            if let (true, Some(token)) = (account.rejected, account.token) {
                let blocked = account.reason.as_deref() == Some(ACCOUNT_BLOCKED_REASON);
                refuse(&token, blocked);
            }
        }
    }
    let pending: Result<Vec<(i64, String)>, sqlx::Error> = sqlx::query_as(
        "SELECT a.id, LOWER(s.name) FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE a.invalid_reason = ?",
    )
    .bind(ACCOUNT_PENDING_REASON)
    .fetch_all(db)
    .await;
    match pending {
        Ok(pending) => {
            for (account_id, service) in pending {
                schedule_check(db.clone(), service, account_id);
            }
        }
        Err(error) => tracing::warn!(%error, "Could not read the pending account checks"),
    }
}

fn store() -> Option<SqlitePool> {
    STORE.read().ok().and_then(|store| store.clone())
}

fn refuse(token: &str, blocked: bool) {
    if let Ok(mut tokens) = REFUSED_TOKENS.write() {
        let known = tokens.entry(token.to_string()).or_default();
        *known |= blocked;
    }
}

struct AccountToken {
    id: i64,
    token: Option<String>,
    enabled: bool,
    invalid: bool,
    /// Marcada por un rechazo del proveedor.
    rejected: bool,
    reason: Option<String>,
}

impl AccountToken {
    fn blocks_the_service(&self) -> bool {
        self.enabled
            && (self.reason.as_deref() == Some(ACCOUNT_BLOCKED_REASON)
                || has_unsaved_block(self.id))
    }
}

/// Cuentas que el proveedor ha bloqueado y cuya marca aún no se ha podido
/// guardar. Valen igual que las guardadas.
static UNSAVED_BLOCKS: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);

pub fn has_unsaved_block(account_id: i64) -> bool {
    UNSAVED_BLOCKS
        .lock()
        .is_ok_and(|unsaved| unsaved.contains(&account_id))
}

fn forget_unsaved_block(account_id: i64) {
    if let Ok(mut unsaved) = UNSAVED_BLOCKS.lock() {
        unsaved.remove(&account_id);
    }
}

/// Descifrar en cada petición sería caro; la clave es el texto cifrado, que
/// cambia con la credencial.
static DECRYPTED: LazyLock<Mutex<HashMap<String, Option<String>>>> =
    LazyLock::new(Default::default);

fn token_of(service: &str, credentials: &Value) -> Option<String> {
    let keys: &[&str] = if service == "tidal" {
        &["access_token"]
    } else {
        &["user_auth_token", "auth_token", "access_token"]
    };
    keys.iter()
        .find_map(|key| credentials[*key].as_str())
        .map(str::to_string)
}

fn stored_token(service: &str, encrypted: &str) -> Option<String> {
    if let Some(known) = DECRYPTED.lock().ok()?.get(encrypted) {
        return known.clone();
    }
    let token = crate::crypto::decrypt(encrypted)
        .ok()
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
        .and_then(|credentials| token_of(service, &credentials));
    DECRYPTED
        .lock()
        .ok()?
        .insert(encrypted.to_string(), token.clone());
    token
}

async fn accounts_of(db: &SqlitePool, service: &str) -> Result<Vec<AccountToken>, sqlx::Error> {
    type Row = (
        i64,
        Option<String>,
        Option<i64>,
        Option<String>,
        String,
        Option<String>,
    );
    let rows: Result<Vec<Row>, sqlx::Error> = sqlx::query_as(
        "SELECT a.id, a.credentials_json, a.credentials_invalid, a.invalid_reason, a.state, \
         a.last_auth_error \
         FROM accounts a JOIN services s ON s.id = a.service_id WHERE LOWER(s.name) = ?",
    )
    .bind(service)
    .fetch_all(db)
    .await;
    let rows = rows.inspect_err(|error| {
        tracing::warn!(%error, service, "Could not read the accounts");
    })?;
    Ok(rows
        .into_iter()
        .map(
            |(id, encrypted, invalid, reason, state, last_error)| AccountToken {
                id,
                token: encrypted.and_then(|encrypted| stored_token(service, &encrypted)),
                enabled: state == "enabled",
                invalid: invalid.unwrap_or(0) != 0,
                rejected: invalid.unwrap_or(0) != 0 && (reason.is_some() || last_error.is_some()),
                reason,
            },
        )
        .collect())
}

async fn refuse_account(db: &SqlitePool, service: &str, account_id: i64, blocked: bool) {
    for account in accounts_of(db, service).await.unwrap_or_default() {
        if account.id == account_id {
            if let Some(token) = account.token {
                refuse(&token, blocked);
            }
        }
    }
}

/// El error con el que se responde, sin salir a la red, a un token ya
/// rechazado.
fn refusal(service: &str, token: &str) -> Option<String> {
    let blocked = *REFUSED_TOKENS.read().ok()?.get(token)?;
    Some(if blocked {
        blocked_error(service)
    } else {
        expired_error(service)
    })
}

struct Gate;

impl AccountGate for Gate {
    fn admit<'a>(
        &'a self,
        provider: Provider,
        token: &'a str,
    ) -> GateFuture<'a, Result<(), String>> {
        let purpose = purpose();
        Box::pin(admit(provider.name(), token, purpose))
    }

    fn admit_refresh<'a>(&'a self, provider: Provider) -> GateFuture<'a, Result<(), String>> {
        let purpose = purpose();
        Box::pin(admit_refresh(provider.name(), purpose))
    }

    fn judge<'a>(&'a self, response: Judged<'a>) -> GateFuture<'a, Option<String>> {
        let purpose = purpose();
        let text = |name| {
            response
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        let body = if response.body.is_empty() {
            String::new()
        } else {
            // Entero: el recorte para mostrarlo se comería el código.
            crate::services::qobuz::decode_qobuz_response_text(
                response.body,
                text(reqwest::header::CONTENT_ENCODING),
            )
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "Could not decode the error body");
                String::new()
            })
        };
        Box::pin(judge(response, body, purpose))
    }
}

async fn admit_refresh(service: &'static str, purpose: Purpose) -> Result<(), String> {
    if purpose == Purpose::UserCheck {
        return Ok(());
    }
    if purpose == Purpose::Use && is_paused(service) {
        return Err(paused_error(service));
    }
    let db = store().ok_or(UNREADABLE)?;
    let accounts = accounts_of(&db, service).await.map_err(|_| UNREADABLE)?;
    if accounts.iter().any(AccountToken::blocks_the_service) {
        return Err(blocked_error(service));
    }
    Ok(())
}

async fn admit(service: &'static str, token: &str, purpose: Purpose) -> Result<(), String> {
    if purpose == Purpose::UserCheck {
        return Ok(());
    }
    if let Some(refused) = refusal(service, token) {
        return Err(refused);
    }
    if purpose == Purpose::Use && is_paused(service) {
        return Err(paused_error(service));
    }
    // Sin poder leer la cuenta no se envía.
    let db = store().ok_or(UNREADABLE)?;
    let accounts = accounts_of(&db, service).await.map_err(|_| UNREADABLE)?;
    // Con una cuenta bloqueada no se envía nada del servicio: usar otra sería
    // rotar para esquivar el bloqueo (ADR-0027).
    if accounts.iter().any(AccountToken::blocks_the_service) {
        return Err(blocked_error(service));
    }
    let same: Vec<&AccountToken> = accounts
        .iter()
        .filter(|a| a.token.as_deref() == Some(token))
        .collect();
    let refused = if same.is_empty() {
        // Un token que no es el guardado: vale mientras quede una cuenta sana.
        accounts.iter().any(|a| a.enabled) && !accounts.iter().any(|a| a.enabled && !a.invalid)
    } else {
        same.iter().all(|a| a.invalid)
    };
    if refused {
        Err(expired_error(service))
    } else {
        Ok(())
    }
}

async fn judge(response: Judged<'_>, body: String, purpose: Purpose) -> Option<String> {
    let service = response.provider.name();
    let token = response.token;
    let status = response.status;
    let (endpoint, item) = endpoint_and_item(response.path, response.query);
    if (200..300).contains(&status) {
        if purpose == Purpose::Use {
            endpoint_succeeded(service, &endpoint);
        }
        return None;
    }
    if is_blocked_response(&body) {
        if !token.is_empty() {
            refuse(token, true);
            if let Some(db) = store() {
                for account in accounts_of(&db, service).await.unwrap_or_default() {
                    if account.token.as_deref() == Some(token) {
                        mark_blocked(&db, account.id).await;
                    }
                }
            }
        }
        return Some(blocked_error(service));
    }
    // Un 403 es ambiguo (cuenta, región o derechos), el `subStatus` 4005 de
    // Tidal habla de la pista y la renovación la juzga quien la pide.
    if purpose != Purpose::Use
        || status != 401
        || token.is_empty()
        || (service == "tidal"
            && (tidal_asset_not_ready(&body) || is_legacy_tidal_playback(&endpoint)))
    {
        return None;
    }
    let tripped = count_rejection(service, &endpoint, item);
    let db = store()?;
    let account = accounts_of(&db, service)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|a| a.token.as_deref() == Some(token));
    let verdict = match account {
        Some(account) => {
            let transport = account_refresh::ProductionRefreshTransport::default();
            verify(&db, service, Some(account.id), &transport).await
        }
        None => Verdict::Valid,
    };
    match verdict {
        Verdict::Expired => {
            refuse(token, false);
            Some(expired_error(service))
        }
        Verdict::Blocked => Some(blocked_error(service)),
        Verdict::Unreachable | Verdict::NotChecked => {
            pause(service);
            Some(paused_error(service))
        }
        Verdict::Valid if tripped => {
            pause(service);
            Some(paused_error(service))
        }
        Verdict::Valid => None,
    }
}

fn tidal_asset_not_ready(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|json| json.get("subStatus")?.as_i64())
        == Some(4005)
}

/// Marca la cuenta como bloqueada y avisa una vez.
pub async fn mark_blocked(db: &SqlitePool, account_id: i64) {
    if let Err(error) = try_mark_blocked(db, account_id).await {
        tracing::warn!(%error, account_id, "Could not record the blocked account");
    }
}

/// [`mark_blocked`] que dice cuántas filas cambió.
pub async fn try_mark_blocked(db: &SqlitePool, account_id: i64) -> Result<u64, sqlx::Error> {
    // En memoria antes de escribir: el bloqueo vale aunque la escritura falle.
    if let Ok(mut unsaved) = UNSAVED_BLOCKS.lock() {
        unsaved.insert(account_id);
    }
    refuse_account(db, "qobuz", account_id, true).await;
    let written = write_block(db, account_id).await;
    match written {
        Ok(_) => forget_unsaved_block(account_id),
        Err(_) => keep_saving_block(db.clone(), account_id),
    }
    written
}

fn keep_saving_block(db: SqlitePool, account_id: i64) {
    static SAVING: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);
    if !SAVING
        .lock()
        .is_ok_and(|mut saving| saving.insert(account_id))
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut attempt = 0;
        while has_unsaved_block(account_id) {
            tokio::time::sleep(backoff(attempt)).await;
            attempt += 1;
            if !has_unsaved_block(account_id) {
                break;
            }
            match write_block(&db, account_id).await {
                Ok(_) => forget_unsaved_block(account_id),
                Err(error) => {
                    tracing::warn!(%error, account_id, "Still could not record the blocked account")
                }
            }
        }
        if let Ok(mut saving) = SAVING.lock() {
            saving.remove(&account_id);
        }
    });
}

async fn write_block(db: &SqlitePool, account_id: i64) -> Result<u64, sqlx::Error> {
    let marked = sqlx::query(
        "UPDATE accounts SET credentials_invalid = 1, invalid_reason = ?, \
         last_auth_error = ?, last_auth_error_at = ? \
         WHERE id = ? AND IFNULL(invalid_reason, '') <> ? \
           AND service_id IN (SELECT id FROM services WHERE LOWER(name) = 'qobuz')",
    )
    .bind(ACCOUNT_BLOCKED_REASON)
    .bind(BLOCKED_MESSAGE)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(account_id)
    .bind(ACCOUNT_BLOCKED_REASON)
    .execute(db)
    .await?
    .rows_affected();
    if marked > 0 {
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
    Ok(marked)
}

/// La persona ha pedido comprobar de nuevo la cuenta: su token puede enviarse.
pub async fn forget_refusal(db: &SqlitePool, service: &str, account_id: i64) {
    reset_breaker(service);
    for account in accounts_of(db, &service.to_ascii_lowercase())
        .await
        .unwrap_or_default()
    {
        if account.id == account_id {
            if let (Some(token), Ok(mut tokens)) = (account.token, REFUSED_TOKENS.write()) {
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
/// sesión válida, con alguna bloqueada por el proveedor, en comprobación o en
/// pausa.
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
    let unsaved = UNSAVED_BLOCKS
        .lock()
        .is_ok_and(|unsaved| !unsaved.is_empty());
    let blocked = (unsaved && is_provider_blocked(db, "qobuz").await).then(|| "qobuz".to_string());
    for service in held_services()
        .into_iter()
        .chain(paused_services())
        .chain(blocked)
    {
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

/// ¿Un lote que escribe en esta cuenta tiene que parar? El servicio está
/// parado o la cuenta elegida está marcada.
pub async fn destination_unusable(db: &SqlitePool, service: &str, account_id: Option<i64>) -> bool {
    let Some(service) = service_key(service) else {
        return false;
    };
    if is_stopped(db, service).await {
        return true;
    }
    let Some(account_id) = account_id else {
        return false;
    };
    accounts_of(db, service).await.map_or(true, |accounts| {
        accounts
            .iter()
            .any(|account| account.id == account_id && account.invalid)
    })
}

/// ¿Alguna cuenta habilitada del servicio está bloqueada por el proveedor?
pub async fn is_provider_blocked(db: &SqlitePool, service: &str) -> bool {
    let enabled: Result<Vec<(i64, Option<String>)>, sqlx::Error> = sqlx::query_as(
        "SELECT a.id, a.invalid_reason FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = LOWER(?) AND a.state = 'enabled'",
    )
    .bind(service)
    .fetch_all(db)
    .await;
    match enabled {
        Ok(accounts) => accounts.into_iter().any(|(id, reason)| {
            reason.as_deref() == Some(ACCOUNT_BLOCKED_REASON) || has_unsaved_block(id)
        }),
        Err(error) => {
            tracing::warn!(%error, service, "Could not read whether an account is blocked");
            service.eq_ignore_ascii_case("qobuz")
                && UNSAVED_BLOCKS
                    .lock()
                    .is_ok_and(|unsaved| !unsaved.is_empty())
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

    let turn = VERIFYING
        .lock()
        .map(|mut turns| turns.entry(account_id).or_default().clone())
        .unwrap_or_default();
    let limit = Duration::from_millis(VERIFY_TIMEOUT_MS.load(Ordering::Relaxed));
    let checked = tokio::time::timeout(limit, async {
        let _one_at_a_time = turn.lock().await;
        verify_account(db, &service, account_id, transport).await
    })
    .await;
    checked.unwrap_or(Verdict::Unreachable)
}

async fn verify_account(
    db: &SqlitePool,
    service: &str,
    account_id: i64,
    transport: &dyn CredentialRefreshTransport,
) -> Verdict {
    let service = service.to_string();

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
                refuse_account(db, &service, account_id, false).await;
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
    let probed_credential = encrypted.clone();
    let recently_valid = CONFIRMED.lock().ok().is_some_and(|confirmed| {
        confirmed
            .get(&key)
            .is_some_and(|at| at.elapsed() < CONFIRMED_VALID_FOR)
    });
    if recently_valid {
        return Verdict::Valid;
    }
    let Some(credentials) = crate::crypto::decrypt(&encrypted)
        .ok()
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
    else {
        return Verdict::NotChecked;
    };

    let probed = PURPOSE
        .scope(
            Purpose::Probe,
            probe(db, &service, account_id, &credentials),
        )
        .await;
    if probed == Verdict::Blocked {
        mark_blocked(db, account_id).await;
        return Verdict::Blocked;
    }
    if probed != Verdict::Expired {
        if let (Verdict::Valid, Ok(mut confirmed)) = (probed, CONFIRMED.lock()) {
            confirmed.insert(key, Instant::now());
        }
        return probed;
    }

    let rejection = account_refresh::handle_probed_rejection(
        db,
        &service,
        account_id,
        &probed_credential,
        transport,
        "the provider rejected the session on its user endpoint",
    )
    .await;
    // Una reconexión dejó otra credencial: el 401 no habla de ella.
    if !matches!(rejection, Ok(RejectionOutcome::Refreshed))
        && !account_refresh::still_stored(db, account_id, &probed_credential).await
    {
        return Verdict::Valid;
    }
    match rejection {
        Ok(RejectionOutcome::MarkedForReauth) => {
            refuse_account(db, &service, account_id, false).await;
            announce_expired(db, &service, account_id).await;
            Verdict::Expired
        }
        Ok(RejectionOutcome::AlreadyMarked) => {
            refuse_account(db, &service, account_id, false).await;
            Verdict::Expired
        }
        // Token renovado: el siguiente intento ya va con el nuevo.
        Ok(RejectionOutcome::Refreshed) => Verdict::Valid,
        // La renovación no llegó.
        Ok(_) => Verdict::Unreachable,
        Err(error) => {
            tracing::warn!(%error, service = %service, account_id, "Could not mark the rejected session");
            Verdict::NotChecked
        }
    }
}

async fn probe(db: &SqlitePool, service: &str, account_id: i64, credentials: &Value) -> Verdict {
    bounded(async {
        if service == "qobuz" {
            probe_qobuz(db, account_id, credentials).await
        } else {
            probe_tidal(credentials).await
        }
    })
    .await
    .unwrap_or(Verdict::Unreachable)
}

async fn probe_qobuz(db: &SqlitePool, account_id: i64, credentials: &Value) -> Verdict {
    let token =
        match crate::commands::service::resolve_qobuz_user_auth_token(db, account_id, credentials)
            .await
        {
            Ok(token) => token,
            Err(_) => return Verdict::NotChecked,
        };
    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, token);
    match client.get_user_raw().await {
        Ok(_) => Verdict::Valid,
        Err(error) if is_blocked_response(&error) => Verdict::Blocked,
        Err(error)
            if expired_service(&error).is_some() || error.starts_with("Qobuz API error (401") =>
        {
            Verdict::Expired
        }
        Err(error) if error.starts_with("Qobuz API error (4") => Verdict::NotChecked,
        Err(_) => Verdict::Unreachable,
    }
}

/// La sonda de Tidal tal cual, para probar cómo lee una negativa del portero.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn probe_tidal_for_test(credentials: &Value) -> Verdict {
    PURPOSE
        .scope(Purpose::Probe, probe_tidal(credentials))
        .await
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
    let request = crate::download::http_client::create_http_client()
        .get(format!("{}/sessions", base.trim_end_matches('/')))
        .timeout(Duration::from_secs(10));
    let response = account_http::send(Provider::Tidal, token, request).await;
    match response.map(|response| response.status()) {
        Ok(status) if status.is_success() => Verdict::Valid,
        Ok(status) if status.as_u16() == 401 => Verdict::Expired,
        Ok(status) if status.is_server_error() || status.as_u16() == 429 => Verdict::Unreachable,
        Ok(_) => Verdict::NotChecked,
        Err(account_http::SendError::Refused(reason)) => match refusal_of(&reason) {
            Some(Refusal::Blocked(_)) => Verdict::Blocked,
            Some(Refusal::Expired(_)) => Verdict::Expired,
            // Pausa o cuenta ilegible: no dice nada de la sesión.
            Some(Refusal::Paused(_) | Refusal::Unreadable) | None => Verdict::Unreachable,
        },
        Err(account_http::SendError::Transport(_)) => Verdict::Unreachable,
    }
}

/// Las descargas que un fallo de cuenta dejó fallidas vuelven a la cola. Solo
/// tras comprobar que la cuenta sirve.
pub async fn requeue_after_reconnect(db: &SqlitePool, service: &str) -> u64 {
    let requeued = sqlx::query(&format!(
        "UPDATE download_queue SET status = 'queued', last_error = NULL, error_message = NULL, \
         retry_count = 0, started_at = NULL, completed_at = NULL WHERE {}",
        crate::download::job::retryable_rows_sql(
            "f.status IN ('requires_auth', 'failed') \
             AND (LOWER(f.service_name) = LOWER(?) OR f.service_name IS NULL)"
        )
    ))
    .bind(service)
    .execute(db)
    .await;
    match requeued {
        Ok(result) => result.rows_affected(),
        Err(error) => {
            tracing::warn!(%error, service, "Could not re-queue the failed downloads");
            0
        }
    }
}

/// Una cuenta `check_pending` se vuelve a preguntar sola, con espera
/// creciente.
pub fn retry_check(db: &SqlitePool, service: &str, account_id: i64) {
    schedule_check(db.clone(), service.to_ascii_lowercase(), account_id);
}

/// La comprobación que pidió la persona salió bien: la cuenta vuelve a servir,
/// también si venía bloqueada.
pub async fn release_checked(db: &SqlitePool, account_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL, \
         last_auth_error = NULL WHERE id = ?",
    )
    .bind(account_id)
    .execute(db)
    .await?;
    forget_unsaved_block(account_id);
    Ok(())
}

/// El proveedor rechazó la sesión recién guardada. No levanta un bloqueo.
pub async fn mark_rejected(db: &SqlitePool, account_id: i64) {
    crate::db::write_or_log(
        "session_mark_rejected",
        sqlx::query(
            "UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'token_expired', \
             last_auth_error = 'Provider rejected credentials', last_auth_error_at = ? \
             WHERE id = ? AND IFNULL(invalid_reason, '') <> ?",
        )
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(account_id)
        .bind(ACCOUNT_BLOCKED_REASON)
        .execute(db),
    )
    .await;
}

/// Pregunta al endpoint de usuario por una cuenta que la persona está
/// reconectando.
pub async fn probe_account(db: &SqlitePool, service: &str, account_id: i64) -> Verdict {
    let stored: Result<Option<String>, sqlx::Error> =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(db)
            .await;
    let credentials = stored
        .ok()
        .flatten()
        .and_then(|encrypted| crate::crypto::decrypt(&encrypted).ok())
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok());
    match credentials {
        Some(credentials) => {
            let service = service.to_ascii_lowercase();
            user_check(probe(db, &service, account_id, &credentials)).await
        }
        None => Verdict::NotChecked,
    }
}

static CHECKING: LazyLock<Mutex<Vec<i64>>> = LazyLock::new(Default::default);

fn schedule_check(db: SqlitePool, service: String, account_id: i64) {
    let Ok(mut checking) = CHECKING.lock() else {
        return;
    };
    if checking.contains(&account_id) {
        return;
    }
    checking.push(account_id);
    drop(checking);
    // En el runtime de la app: el de `setup` se destruye al arrancar.
    let claim = Checking(account_id);
    tauri::async_runtime::spawn(async move {
        let _claim = claim;
        let mut attempt = 0;
        loop {
            tokio::time::sleep(backoff(attempt)).await;
            if check_pending_account(&db, &service, account_id).await {
                break;
            }
            attempt += 1;
        }
    });
}

/// Libera la cuenta aunque la tarea se cancele.
struct Checking(i64);

impl Drop for Checking {
    fn drop(&mut self) {
        if let Ok(mut checking) = CHECKING.lock() {
            checking.retain(|id| *id != self.0);
        }
    }
}

/// `true`: ya no queda nada que comprobar.
async fn check_pending_account(db: &SqlitePool, service: &str, account_id: i64) -> bool {
    let transport = account_refresh::ProductionRefreshTransport::default();
    check_pending_with(db, service, account_id, &transport).await
}

async fn check_pending_with(
    db: &SqlitePool,
    service: &str,
    account_id: i64,
    transport: &dyn CredentialRefreshTransport,
) -> bool {
    let row: Result<Option<(Option<String>, Option<String>)>, sqlx::Error> =
        sqlx::query_as("SELECT credentials_json, invalid_reason FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(db)
            .await;
    let mut encrypted = match row {
        Ok(Some((Some(encrypted), Some(reason)))) if reason == ACCOUNT_PENDING_REASON => encrypted,
        Ok(_) => return true,
        Err(_) => return false,
    };
    let Some(mut credentials) = crate::crypto::decrypt(&encrypted)
        .ok()
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
    else {
        return true;
    };
    // Es un camino automático: ni con una cuenta bloqueada del mismo servicio
    // (sería probar otra) ni durante una pausa.
    if is_provider_blocked(db, service).await || is_paused(service) {
        return false;
    }
    // Un access token vencido con refresh token válido se renueva antes de
    // preguntar, o el 401 daría por caducada una cuenta sana.
    let expired = account_refresh::published_expiry_secs(Some(&credentials))
        .is_some_and(|at| (account_refresh::now_epoch_secs() as f64) >= at);
    let renewable = credentials["refresh_token"]
        .as_str()
        .is_some_and(|token| !token.is_empty());
    let mut refresh_rejected = false;
    if expired && renewable {
        let renewal = user_check(transport.refresh(db, service, account_id, &credentials));
        let Ok(renewal) = bounded(renewal).await else {
            return false;
        };
        match renewal {
            Ok(renewed) => {
                let Ok(sealed) = crate::crypto::encrypt(&renewed.to_string()) else {
                    return false;
                };
                let stored = crate::db::write_or_log(
                    "session_pending_renewed",
                    sqlx::query(
                        "UPDATE accounts SET credentials_json = ? WHERE id = ? \
                         AND invalid_reason = ? AND credentials_json = ?",
                    )
                    .bind(&sealed)
                    .bind(account_id)
                    .bind(ACCOUNT_PENDING_REASON)
                    .bind(&encrypted)
                    .execute(db),
                )
                .await;
                if stored.is_none_or(|result| result.rows_affected() == 0) {
                    return false;
                }
                encrypted = sealed;
                credentials = renewed;
            }
            Err(account_refresh::RefreshError::Transient(_)) => return false,
            Err(_) => refresh_rejected = true,
        }
    }
    let verdict = if refresh_rejected {
        Verdict::Expired
    } else {
        user_check(probe(db, service, account_id, &credentials)).await
    };
    // El resultado solo vale para la credencial que se preguntó: una
    // reconexión mientras tanto deja otra, y esa se vuelve a mirar.
    match verdict {
        Verdict::Valid => {
            let cleared = crate::db::write_or_log(
                "session_pending_checked",
                sqlx::query(
                    "UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL, \
                     last_auth_error = NULL WHERE id = ? AND invalid_reason = ? \
                     AND credentials_json = ?",
                )
                .bind(account_id)
                .bind(ACCOUNT_PENDING_REASON)
                .bind(&encrypted)
                .execute(db),
            )
            .await;
            if cleared.is_none_or(|result| result.rows_affected() == 0) {
                return false;
            }
            // Con el token que se acaba de preguntar: releerlo podría fallar.
            reset_breaker(service);
            if let (Some(token), Ok(mut tokens)) =
                (token_of(service, &credentials), REFUSED_TOKENS.write())
            {
                tokens.remove(&token);
            }
            if !is_provider_blocked(db, service).await {
                requeue_after_reconnect(db, service).await;
            }
            crate::commands::emit_auth_state_updated_for_account(
                service,
                "connected",
                Some(account_id),
                None,
            );
            true
        }
        Verdict::Blocked => {
            mark_blocked(db, account_id).await;
            true
        }
        Verdict::Expired => {
            let rejected = crate::db::write_or_log(
                "session_pending_rejected",
                sqlx::query(
                    "UPDATE accounts SET invalid_reason = 'token_expired', \
                     last_auth_error = 'Provider rejected credentials' \
                     WHERE id = ? AND invalid_reason = ? AND credentials_json = ?",
                )
                .bind(account_id)
                .bind(ACCOUNT_PENDING_REASON)
                .bind(&encrypted)
                .execute(db),
            )
            .await;
            if rejected.is_none_or(|result| result.rows_affected() == 0) {
                return false;
            }
            announce_expired(db, service, account_id).await;
            true
        }
        Verdict::Unreachable | Verdict::NotChecked => false,
    }
}

/// Una pasada de la comprobación pendiente con el transporte que se indique.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn check_pending_for_test(
    db: &SqlitePool,
    service: &str,
    account_id: i64,
    transport: &dyn CredentialRefreshTransport,
) -> bool {
    check_pending_with(db, service, account_id, transport).await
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
