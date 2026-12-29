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

    /// Cada respuesta correcta (`body` vacío) y cada 401/403. `Some` sustituye
    /// la respuesta por ese rechazo.
    fn judge<'a>(
        &'a self,
        provider: Provider,
        token: &'a str,
        status: u16,
        headers: &'a HeaderMap,
        body: &'a [u8],
    ) -> GateFuture<'a, Option<String>>;
}

static GATE: RwLock<Option<Arc<dyn AccountGate>>> = RwLock::new(None);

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
        return request.send().await.map_err(SendError::Transport);
    };
    gate.admit(provider, token)
        .await
        .map_err(SendError::Refused)?;
    let response = request.send().await.map_err(SendError::Transport)?;
    let status = response.status();
    if status.is_success() {
        let empty = HeaderMap::new();
        if let Some(refused) = gate
            .judge(provider, token, status.as_u16(), &empty, &[])
            .await
        {
            return Err(SendError::Refused(refused));
        }
        return Ok(response);
    }
    if !matches!(status.as_u16(), 401 | 403) {
        return Ok(response);
    }
    // El veredicto necesita el cuerpo; quien llama lo sigue pudiendo leer.
    let headers = response.headers().clone();
    let body = response.bytes().await.map_err(SendError::Transport)?;
    if let Some(refused) = gate
        .judge(provider, token, status.as_u16(), &headers, &body)
        .await
    {
        return Err(SendError::Refused(refused));
    }
    let mut rebuilt = http::Response::new(body.to_vec());
    *rebuilt.status_mut() = status;
    *rebuilt.headers_mut() = headers;
    Ok(Response::from(rebuilt))
}
