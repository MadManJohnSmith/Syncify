//! El único punto por el que sale a la red una petición con la credencial de
//! una cuenta de Qobuz o Tidal.
//!
//! La cabecera la escribe [`send`], así que quien llama no puede saltarse el
//! portero instalado por la aplicación: antes de enviar puede negarse (cuenta
//! marcada, caducada, bloqueada o servicio en pausa) y al recibir lee los
//! rechazos y emite el veredicto.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use reqwest::{header::HeaderMap, RequestBuilder, Response};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Qobuz,
    Tidal,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Qobuz => "qobuz",
            Self::Tidal => "tidal",
        }
    }
}

pub type GateFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// La política. La instala la aplicación, que es quien conoce las cuentas.
pub trait AccountGate: Send + Sync {
    /// `Err` = la petición no sale.
    fn admit<'a>(
        &'a self,
        provider: Provider,
        token: &'a str,
    ) -> GateFuture<'a, Result<(), String>>;

    /// Antes de renovar un token, que no lleva la cabecera de la cuenta.
    fn admit_refresh<'a>(&'a self, provider: Provider) -> GateFuture<'a, Result<(), String>>;

    /// Cada respuesta: las correctas con `body` vacío, las demás con su cuerpo.
    /// `Some` sustituye la respuesta por ese rechazo.
    fn judge<'a>(&'a self, response: Judged<'a>) -> GateFuture<'a, Option<String>>;
}

/// Lo que el portero ve de una respuesta.
pub struct Judged<'a> {
    pub provider: Provider,
    pub token: &'a str,
    pub status: u16,
    pub path: &'a str,
    pub query: &'a str,
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
}

/// Lo que se lee del cuerpo de un error: sobra para un veredicto y no deja que
/// un servidor llene la memoria.
const ERROR_BODY_LIMIT: usize = 64 * 1024;

static GATE: RwLock<Option<Arc<dyn AccountGate>>> = RwLock::new(None);

/// Sin portero no sale nada. La única excepción es la costura de las pruebas,
/// que solo activan las `dev-dependencies`.
static REQUIRE_GATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Para probar el comportamiento de producción dentro de las pruebas.
#[cfg(feature = "ungated-test-seam")]
pub fn require_gate_for_test(required: bool) {
    REQUIRE_GATE.store(required, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(feature = "ungated-test-seam")]
pub fn uninstall_for_test() {
    if let Ok(mut slot) = GATE.write() {
        *slot = None;
    }
}

const NOT_INSTALLED: &str = "Syncify cannot check this account yet; nothing was sent.";

fn may_send_ungated() -> bool {
    cfg!(feature = "ungated-test-seam") && !REQUIRE_GATE.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn install(gate: Arc<dyn AccountGate>) {
    if let Ok(mut slot) = GATE.write() {
        *slot = Some(gate);
    }
}

fn gate() -> Option<Arc<dyn AccountGate>> {
    GATE.read().ok().and_then(|slot| slot.clone())
}

#[derive(Debug)]
pub enum SendError {
    /// El portero no deja usar la cuenta. No se reintenta.
    Refused(String),
    Transport(reqwest::Error),
}

/// Lo que un bucle de reintentos necesita saber de un envío fallido.
pub trait SendFailure: std::fmt::Display {
    /// `Some`: el portero lo negó; no se reintenta.
    fn refusal(&self) -> Option<&str> {
        None
    }
}

impl SendFailure for reqwest::Error {}

impl SendFailure for SendError {
    fn refusal(&self) -> Option<&str> {
        match self {
            Self::Refused(reason) => Some(reason),
            Self::Transport(_) => None,
        }
    }
}

impl SendError {
    /// El texto para quien devuelve errores como `String`: el rechazo del
    /// portero va tal cual y el de transporte con su contexto.
    pub fn into_message(self, context: &str) -> String {
        match self {
            Self::Refused(reason) => reason,
            Self::Transport(error) => format!("{context}: {error}"),
        }
    }
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) => f.write_str(reason),
            Self::Transport(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Refused(_) => None,
            Self::Transport(error) => error.source(),
        }
    }
}

/// Envía `request` con la credencial de una cuenta: `X-User-Auth-Token` en
/// Qobuz, `Authorization: Bearer` en Tidal.
pub async fn send(
    provider: Provider,
    token: &str,
    request: RequestBuilder,
) -> Result<Response, SendError> {
    let request = match provider {
        Provider::Qobuz => request.header("X-User-Auth-Token", token),
        Provider::Tidal => request.bearer_auth(token),
    };
    let Some(gate) = gate() else {
        return ungated(request).await;
    };
    gate.admit(provider, token)
        .await
        .map_err(SendError::Refused)?;
    judged(gate.as_ref(), provider, token, request).await
}

/// La renovación de un token: sin cabecera de cuenta, pero sujeta a las mismas
/// pausas y bloqueos.
pub async fn send_refresh(
    provider: Provider,
    request: RequestBuilder,
) -> Result<Response, SendError> {
    let Some(gate) = gate() else {
        return ungated(request).await;
    };
    gate.admit_refresh(provider)
        .await
        .map_err(SendError::Refused)?;
    judged(gate.as_ref(), provider, "", request).await
}

async fn ungated(request: RequestBuilder) -> Result<Response, SendError> {
    if !may_send_ungated() {
        return Err(SendError::Refused(NOT_INSTALLED.to_string()));
    }
    request.send().await.map_err(SendError::Transport)
}

async fn judged(
    gate: &dyn AccountGate,
    provider: Provider,
    token: &str,
    request: RequestBuilder,
) -> Result<Response, SendError> {
    let mut response = request.send().await.map_err(SendError::Transport)?;
    let status = response.status();
    let path = response.url().path().to_string();
    let query = response.url().query().unwrap_or_default().to_string();
    let headers = response.headers().clone();
    // El veredicto puede estar en el cuerpo de cualquier error.
    let mut body = Vec::new();
    if !status.is_success() {
        while body.len() < ERROR_BODY_LIMIT {
            match response.chunk().await {
                Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                Ok(None) => break,
                // El estado ya llegó: se juzga con él y con lo leído.
                Err(error) => {
                    tracing::warn!(%error, status = status.as_u16(), "Could not read the error body");
                    break;
                }
            }
        }
        body.truncate(ERROR_BODY_LIMIT);
    }
    let verdict = gate
        .judge(Judged {
            provider,
            token,
            status: status.as_u16(),
            path: &path,
            query: &query,
            headers: &headers,
            body: &body,
        })
        .await;
    if let Some(refused) = verdict {
        return Err(SendError::Refused(refused));
    }
    if status.is_success() {
        return Ok(response);
    }
    // Quien llama sigue pudiendo leer el cuerpo del error.
    let mut rebuilt = http::Response::new(body);
    *rebuilt.status_mut() = status;
    *rebuilt.headers_mut() = headers;
    Ok(Response::from(rebuilt))
}
