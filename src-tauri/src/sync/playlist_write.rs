//! Gateway de escritura de playlists para Qobuz y Tidal (PL06, #159).
//!
//! El seam público es [`PlaylistWriteGateway`]: valida la petición, consulta las
//! capacidades declaradas por el proveedor y delega en [`PlaylistWriteProvider`].
//! Los ids son cadenas opacas dentro de un proveedor; el gateway no los mezcla
//! con ids locales ni con ids de otro servicio.
//!
//! ## Capacidades verificadas en el árbol
//!
//! Los clientes existentes ya escriben `playlist/create` y `playlist/addTracks`
//! en Qobuz, y `POST /users/{id}/playlists` y `POST /playlists/{id}/items` en
//! Tidal. Son las únicas operaciones que este gateway promete hoy. Los endpoints
//! de actualización, retirada de ocurrencias y reordenación no están cableados en
//! esos clientes: se declaran [`PlaylistWriteErrorKind::Unsupported`] en vez de
//! simularlos con escrituras locales.
//!
//! Tidal añade con `onDuplicateChoices=SKIP`; el adaptador no promete conservar
//! ocurrencias repetidas. El proveedor falso sí las conserva y las identifica con
//! ids de ocurrencia distintos.
//!
//! ## Errores, timeouts y reintentos
//!
//! 401, 403, 429, timeout y validación son clases distintas. Cada operación tiene
//! un presupuesto de 30 segundos, también en Tidal, cuyo cliente no fija uno.
//! Clasificar un fallo no autoriza a reintentarlo: crear y añadir no son
//! idempotentes, por lo que un timeout puede haber dejado una escritura parcial
//! en el proveedor. El ejecutor de PL07b solo reintenta los rechazos
//! inequívocos (`rate_limited`, `transient`) y se rinde con aviso en un timeout
//! de escritura, salvo en `update`, que es idempotente.
//!
//! ## Push opt-in (PL07b, #421)
//!
//! [`push_playlist`] es el ejecutor: comprueba los dos niveles de opt-in y el
//! modo de conflicto de PL07a, publica una playlist local la primera vez
//! ([`publish_local_playlist`]) y empuja el delta de ocurrencias contra la
//! huella `playlist_sources.provider_track_ids`. [`drain_push_queue`] reclama y
//! ejecuta los vencimientos de una cuenta; [`enqueue_after_local_save`] alimenta
//! la cola desde los guardados locales.
//!
//! Los adaptadores de este árbol solo declaran `create` y `add_tracks`. Por eso
//! el ejecutor empuja altas de ocurrencias y nombres (si el proveedor lo
//! declara), pero no inventa bajas, reordenaciones ni cambios de descripción:
//! la descripción solo viaja junto a un cambio de nombre.
//!
//! ## Pruebas
//!
//! `FakePlaylistWriteProvider` mantiene el estado en memoria y programa fallos
//! por operación. Las pruebas del gateway no abren sockets ni consultan servicios
//! reales.

use crate::services::playlist_canonical::PlaylistConflictMode;
use crate::services::playlist_push::{
    claim_next_push_for_account, enqueue_push, get_push_state, get_queue_entry, is_orphan_error,
    mark_push_failed, mark_push_given_up, mark_push_orphaned, mark_push_succeeded,
    push_eligibility, release_push_claim, retry_delay_seconds, PushMode,
};
use crate::services::{QobuzClient, TidalClient};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::{ready, Future};
use std::time::Duration;

/// Operaciones del contrato de escritura. `RemoveItems` y `ReorderItems` citan
/// ocurrencias remotas, no ids de pista: una pista puede aparecer varias veces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistWriteOperation {
    Create,
    AddTracks,
    Update,
    RemoveItems,
    ReorderItems,
}

impl PlaylistWriteOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::AddTracks => "add_tracks",
            Self::Update => "update",
            Self::RemoveItems => "remove_items",
            Self::ReorderItems => "reorder_items",
        }
    }
}

/// Petición serializable para que PL07 pueda encolarla sin reconstruir su
/// semántica. Los ids pertenecen al espacio del proveedor seleccionado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", content = "arguments", rename_all = "snake_case")]
pub enum PlaylistWriteRequest {
    Create {
        name: String,
        description: String,
    },
    AddTracks {
        playlist_id: String,
        track_ids: Vec<String>,
    },
    Update {
        playlist_id: String,
        name: Option<String>,
        description: Option<String>,
    },
    RemoveItems {
        playlist_id: String,
        item_ids: Vec<String>,
    },
    ReorderItems {
        playlist_id: String,
        item_ids: Vec<String>,
    },
}

impl PlaylistWriteRequest {
    pub fn operation(&self) -> PlaylistWriteOperation {
        match self {
            Self::Create { .. } => PlaylistWriteOperation::Create,
            Self::AddTracks { .. } => PlaylistWriteOperation::AddTracks,
            Self::Update { .. } => PlaylistWriteOperation::Update,
            Self::RemoveItems { .. } => PlaylistWriteOperation::RemoveItems,
            Self::ReorderItems { .. } => PlaylistWriteOperation::ReorderItems,
        }
    }

    fn validate(&self, service: &str) -> Result<(), PlaylistWriteError> {
        let operation = self.operation();
        match self {
            Self::Create { name, .. } => validate_nonempty(service, operation, "name", name)?,
            Self::AddTracks {
                playlist_id,
                track_ids,
            } => {
                validate_nonempty(service, operation, "playlist_id", playlist_id)?;
                validate_ids(service, operation, "track_ids", track_ids, true)?;
            }
            Self::Update {
                playlist_id,
                name,
                description,
            } => {
                validate_nonempty(service, operation, "playlist_id", playlist_id)?;
                if name.is_none() && description.is_none() {
                    return Err(PlaylistWriteError::validation(
                        service,
                        operation,
                        "update requires a name or a description",
                    ));
                }
                if let Some(name) = name {
                    validate_nonempty(service, operation, "name", name)?;
                }
            }
            Self::RemoveItems {
                playlist_id,
                item_ids,
            } => {
                validate_nonempty(service, operation, "playlist_id", playlist_id)?;
                validate_ids(service, operation, "item_ids", item_ids, false)?;
            }
            Self::ReorderItems {
                playlist_id,
                item_ids,
            } => {
                validate_nonempty(service, operation, "playlist_id", playlist_id)?;
                validate_ids(service, operation, "item_ids", item_ids, false)?;
            }
        }
        Ok(())
    }
}

fn validate_nonempty(
    service: &str,
    operation: PlaylistWriteOperation,
    field: &str,
    value: &str,
) -> Result<(), PlaylistWriteError> {
    if value.trim().is_empty() {
        return Err(PlaylistWriteError::validation(
            service,
            operation,
            format!("{field} must not be empty"),
        ));
    }
    Ok(())
}

fn validate_ids(
    service: &str,
    operation: PlaylistWriteOperation,
    field: &str,
    ids: &[String],
    allow_duplicates: bool,
) -> Result<(), PlaylistWriteError> {
    if ids.is_empty() {
        return Err(PlaylistWriteError::validation(
            service,
            operation,
            format!("{field} must not be empty"),
        ));
    }
    for id in ids {
        validate_nonempty(service, operation, field, id)?;
    }
    if !allow_duplicates {
        let unique: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if unique.len() != ids.len() {
            return Err(PlaylistWriteError::validation(
                service,
                operation,
                format!("{field} must not contain duplicate occurrence ids"),
            ));
        }
    }
    Ok(())
}

/// Resultado observable de una escritura. Los contadores son de ocurrencias
/// solicitadas; no inventan un estado remoto que el proveedor no haya confirmado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaylistWriteOutcome {
    Created { playlist_id: String },
    TracksAdded { count: usize },
    Updated,
    ItemsRemoved { count: usize },
    ItemsReordered { count: usize },
}

/// Capacidades que el adaptador puede ejecutar de principio a fin. Una capacidad
/// ausente se reporta antes de llamar al proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaylistWriteCapabilities {
    pub create: bool,
    pub add_tracks: bool,
    pub update: bool,
    pub remove_items: bool,
    pub reorder_items: bool,
}

impl PlaylistWriteCapabilities {
    pub const NONE: Self = Self {
        create: false,
        add_tracks: false,
        update: false,
        remove_items: false,
        reorder_items: false,
    };

    pub const ALL: Self = Self {
        create: true,
        add_tracks: true,
        update: true,
        remove_items: true,
        reorder_items: true,
    };

    /// Superficie ya cableada en los clientes Qobuz y Tidal de este árbol.
    pub const CREATE_ADD: Self = Self {
        create: true,
        add_tracks: true,
        ..Self::NONE
    };

    pub const fn supports(self, operation: PlaylistWriteOperation) -> bool {
        match operation {
            PlaylistWriteOperation::Create => self.create,
            PlaylistWriteOperation::AddTracks => self.add_tracks,
            PlaylistWriteOperation::Update => self.update,
            PlaylistWriteOperation::RemoveItems => self.remove_items,
            PlaylistWriteOperation::ReorderItems => self.reorder_items,
        }
    }
}

impl Default for PlaylistWriteCapabilities {
    fn default() -> Self {
        Self::NONE
    }
}

/// Taxonomía estable para la cola y la interfaz de PL07.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistWriteErrorKind {
    Unsupported,
    Unauthorized,
    Forbidden,
    RateLimited,
    Timeout,
    Validation,
    NotFound,
    Transient,
    Permanent,
}

impl PlaylistWriteErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::RateLimited => "rate_limited",
            Self::Timeout => "timeout",
            Self::Validation => "validation",
            Self::NotFound => "not_found",
            Self::Transient => "transient",
            Self::Permanent => "permanent",
        }
    }
}

/// Error con contexto suficiente para decidir reautenticación, espera o reparación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistWriteError {
    pub service: String,
    pub operation: PlaylistWriteOperation,
    pub kind: PlaylistWriteErrorKind,
    pub http_status: Option<u16>,
    pub message: String,
}

impl PlaylistWriteError {
    fn new(
        service: &str,
        operation: PlaylistWriteOperation,
        kind: PlaylistWriteErrorKind,
        message: impl Into<String>,
    ) -> Self {
        Self {
            service: service.to_string(),
            operation,
            kind,
            http_status: None,
            message: message.into(),
        }
    }

    pub fn validation(
        service: &str,
        operation: PlaylistWriteOperation,
        message: impl Into<String>,
    ) -> Self {
        Self::new(
            service,
            operation,
            PlaylistWriteErrorKind::Validation,
            message,
        )
    }

    pub fn unsupported(service: &str, operation: PlaylistWriteOperation) -> Self {
        Self::new(
            service,
            operation,
            PlaylistWriteErrorKind::Unsupported,
            format!(
                "{} does not support playlist {}",
                service,
                operation.as_str()
            ),
        )
    }

    /// Convierte el error textual de los clientes existentes sin buscar estados
    /// arbitrarios en el cuerpo: solo prefijos estructurados de Qobuz/Tidal/HTTP.
    pub fn from_provider_message(
        service: &str,
        operation: PlaylistWriteOperation,
        message: &str,
    ) -> Self {
        let message = crate::commands::redact_auth_payload(message);
        let (kind, http_status) = classify_provider_message(&message);
        Self {
            service: service.to_string(),
            operation,
            kind,
            http_status,
            message,
        }
    }
}

impl fmt::Display for PlaylistWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} playlist {} failed: {}",
            self.service,
            self.operation.as_str(),
            self.message
        )
    }
}

impl std::error::Error for PlaylistWriteError {}

fn classify_provider_message(message: &str) -> (PlaylistWriteErrorKind, Option<u16>) {
    if let Some(status) = provider_http_status(message) {
        let kind = match status {
            401 => PlaylistWriteErrorKind::Unauthorized,
            403 => PlaylistWriteErrorKind::Forbidden,
            429 => PlaylistWriteErrorKind::RateLimited,
            408 | 504 => PlaylistWriteErrorKind::Timeout,
            400 | 422 => PlaylistWriteErrorKind::Validation,
            404 => PlaylistWriteErrorKind::NotFound,
            (500..=599) => PlaylistWriteErrorKind::Transient,
            _ => PlaylistWriteErrorKind::Permanent,
        };
        return (kind, Some(status));
    }

    let lower = message.to_ascii_lowercase();
    let kind = if lower.contains("requiresauth")
        || lower.contains("authentication required")
        || lower.contains("user authentication is required")
        || lower.contains("login rejected")
        || lower.contains("unauthorized")
    {
        PlaylistWriteErrorKind::Unauthorized
    } else if lower.contains("forbidden") {
        PlaylistWriteErrorKind::Forbidden
    } else if lower.contains("timeout") || lower.contains("timed out") {
        PlaylistWriteErrorKind::Timeout
    } else if lower.contains("validation")
        || lower.contains("invalid request")
        || lower.contains("bad request")
        || lower.contains("unprocessable")
    {
        PlaylistWriteErrorKind::Validation
    } else if lower.contains("not found") {
        PlaylistWriteErrorKind::NotFound
    } else if lower.contains("failed to parse")
        || lower.contains("no playlist id")
        || lower.contains("user id not set")
    {
        PlaylistWriteErrorKind::Permanent
    } else {
        PlaylistWriteErrorKind::Transient
    };
    (kind, None)
}

fn provider_http_status(message: &str) -> Option<u16> {
    for marker in [
        "Qobuz API error (",
        "Tidal API error ",
        "HTTP status ",
        "HTTP ",
    ] {
        if let Some(rest) = message.split_once(marker) {
            let token: String = rest.1.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(status) = token.parse() {
                return Some(status);
            }
        }
    }
    None
}

/// Seam de proveedor. Cada adaptador envuelve un cliente ya autenticado;
/// resolver credenciales y persistirlas no es trabajo de PL06.
pub trait PlaylistWriteProvider: Send + Sync {
    fn service_name(&self) -> &'static str;
    fn capabilities(&self) -> PlaylistWriteCapabilities;

    fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> impl Future<Output = Result<String, PlaylistWriteError>> + Send;

    fn add_tracks(
        &self,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> impl Future<Output = Result<(), PlaylistWriteError>> + Send;

    fn update_playlist(
        &self,
        _playlist_id: String,
        _name: Option<String>,
        _description: Option<String>,
    ) -> impl Future<Output = Result<(), PlaylistWriteError>> + Send {
        ready(Err(PlaylistWriteError::unsupported(
            self.service_name(),
            PlaylistWriteOperation::Update,
        )))
    }

    fn remove_items(
        &self,
        _playlist_id: String,
        _item_ids: Vec<String>,
    ) -> impl Future<Output = Result<(), PlaylistWriteError>> + Send {
        ready(Err(PlaylistWriteError::unsupported(
            self.service_name(),
            PlaylistWriteOperation::RemoveItems,
        )))
    }

    fn reorder_items(
        &self,
        _playlist_id: String,
        _item_ids: Vec<String>,
    ) -> impl Future<Output = Result<(), PlaylistWriteError>> + Send {
        ready(Err(PlaylistWriteError::unsupported(
            self.service_name(),
            PlaylistWriteOperation::ReorderItems,
        )))
    }
}

/// Presupuesto por operación. Cubre también los POST de Tidal, que hoy no fijan
/// timeout en su cliente HTTP.
pub const DEFAULT_PLAYLIST_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Fachada pública: una sola operación por llamada, con validación, capacidades y
/// timeout antes de exponer el resultado a la cola de PL07.
pub struct PlaylistWriteGateway<'a, P: PlaylistWriteProvider> {
    provider: &'a P,
    timeout: Duration,
}

impl<'a, P: PlaylistWriteProvider> PlaylistWriteGateway<'a, P> {
    pub fn new(provider: &'a P) -> Self {
        Self {
            provider,
            timeout: DEFAULT_PLAYLIST_WRITE_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn service_name(&self) -> &'static str {
        self.provider.service_name()
    }

    pub fn capabilities(&self) -> PlaylistWriteCapabilities {
        self.provider.capabilities()
    }

    pub async fn execute(
        &self,
        request: PlaylistWriteRequest,
    ) -> Result<PlaylistWriteOutcome, PlaylistWriteError> {
        let operation = request.operation();
        let service = self.provider.service_name();
        request.validate(service)?;
        if !self.provider.capabilities().supports(operation) {
            return Err(PlaylistWriteError::unsupported(service, operation));
        }

        match tokio::time::timeout(self.timeout, self.dispatch(request)).await {
            Ok(result) => result,
            Err(_) => Err(PlaylistWriteError::new(
                service,
                operation,
                PlaylistWriteErrorKind::Timeout,
                format!("playlist write exceeded {:?}", self.timeout),
            )),
        }
    }

    async fn dispatch(
        &self,
        request: PlaylistWriteRequest,
    ) -> Result<PlaylistWriteOutcome, PlaylistWriteError> {
        match request {
            PlaylistWriteRequest::Create { name, description } => self
                .provider
                .create_playlist(name, description)
                .await
                .map(|playlist_id| PlaylistWriteOutcome::Created { playlist_id }),
            PlaylistWriteRequest::AddTracks {
                playlist_id,
                track_ids,
            } => {
                let count = track_ids.len();
                self.provider
                    .add_tracks(playlist_id, track_ids)
                    .await
                    .map(move |()| PlaylistWriteOutcome::TracksAdded { count })
            }
            PlaylistWriteRequest::Update {
                playlist_id,
                name,
                description,
            } => self
                .provider
                .update_playlist(playlist_id, name, description)
                .await
                .map(|()| PlaylistWriteOutcome::Updated),
            PlaylistWriteRequest::RemoveItems {
                playlist_id,
                item_ids,
            } => {
                let count = item_ids.len();
                self.provider
                    .remove_items(playlist_id, item_ids)
                    .await
                    .map(move |()| PlaylistWriteOutcome::ItemsRemoved { count })
            }
            PlaylistWriteRequest::ReorderItems {
                playlist_id,
                item_ids,
            } => {
                let count = item_ids.len();
                self.provider
                    .reorder_items(playlist_id, item_ids)
                    .await
                    .map(move |()| PlaylistWriteOutcome::ItemsReordered { count })
            }
        }
    }
}

/// Adaptador de los dos endpoints Qobuz ya cableados en `QobuzClient`.
pub struct QobuzPlaylistWriter<'a> {
    client: &'a QobuzClient,
}

impl<'a> QobuzPlaylistWriter<'a> {
    pub const CAPABILITIES: PlaylistWriteCapabilities = PlaylistWriteCapabilities::CREATE_ADD;

    pub fn new(client: &'a QobuzClient) -> Self {
        Self { client }
    }
}

impl PlaylistWriteProvider for QobuzPlaylistWriter<'_> {
    fn service_name(&self) -> &'static str {
        "qobuz"
    }

    fn capabilities(&self) -> PlaylistWriteCapabilities {
        Self::CAPABILITIES
    }

    async fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> Result<String, PlaylistWriteError> {
        let playlist_id = self
            .client
            .create_playlist(&name, &description)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    "qobuz",
                    PlaylistWriteOperation::Create,
                    &message,
                )
            })?;
        if playlist_id <= 0 {
            return Err(PlaylistWriteError::new(
                "qobuz",
                PlaylistWriteOperation::Create,
                PlaylistWriteErrorKind::Permanent,
                "Qobuz returned an invalid playlist id",
            ));
        }
        Ok(playlist_id.to_string())
    }

    async fn add_tracks(
        &self,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), PlaylistWriteError> {
        let playlist_id = parse_qobuz_id(
            "qobuz",
            PlaylistWriteOperation::AddTracks,
            "playlist_id",
            &playlist_id,
        )?;
        let track_ids = track_ids
            .iter()
            .map(|id| parse_qobuz_id("qobuz", PlaylistWriteOperation::AddTracks, "track_id", id))
            .collect::<Result<Vec<_>, _>>()?;
        self.client
            .add_playlist_tracks(playlist_id, &track_ids)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    "qobuz",
                    PlaylistWriteOperation::AddTracks,
                    &message,
                )
            })
    }
}

fn parse_qobuz_id(
    service: &str,
    operation: PlaylistWriteOperation,
    field: &str,
    raw: &str,
) -> Result<i64, PlaylistWriteError> {
    raw.parse::<i64>().ok().filter(|id| *id > 0).ok_or_else(|| {
        PlaylistWriteError::validation(
            service,
            operation,
            format!("{field} must be a positive Qobuz integer id"),
        )
    })
}

/// Adaptador de los dos endpoints Tidal ya cableados en `TidalClient`.
pub struct TidalPlaylistWriter<'a> {
    client: &'a TidalClient,
}

impl<'a> TidalPlaylistWriter<'a> {
    pub const CAPABILITIES: PlaylistWriteCapabilities = PlaylistWriteCapabilities::CREATE_ADD;

    pub fn new(client: &'a TidalClient) -> Self {
        Self { client }
    }
}

impl PlaylistWriteProvider for TidalPlaylistWriter<'_> {
    fn service_name(&self) -> &'static str {
        "tidal"
    }

    fn capabilities(&self) -> PlaylistWriteCapabilities {
        Self::CAPABILITIES
    }

    async fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> Result<String, PlaylistWriteError> {
        let playlist_id = self
            .client
            .create_playlist(&name, &description)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    "tidal",
                    PlaylistWriteOperation::Create,
                    &message,
                )
            })?;
        validate_tidal_playlist_id(playlist_id)
    }

    async fn add_tracks(
        &self,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), PlaylistWriteError> {
        self.client
            .add_playlist_tracks(&playlist_id, &track_ids)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    "tidal",
                    PlaylistWriteOperation::AddTracks,
                    &message,
                )
            })
    }
}

fn validate_tidal_playlist_id(playlist_id: String) -> Result<String, PlaylistWriteError> {
    if playlist_id.trim().is_empty() {
        return Err(PlaylistWriteError::new(
            "tidal",
            PlaylistWriteOperation::Create,
            PlaylistWriteErrorKind::Permanent,
            "Tidal returned an empty playlist id",
        ));
    }
    Ok(playlist_id)
}

// ============================================================
// PL07b (#421): push opt-in sobre la cola de PL07a
// ============================================================
//
// Este bloque convierte el gateway de PL06 en el ejecutor del push: decide si
// una playlist y una cuenta son empujables, publica una playlist local la
// primera vez, empuja el delta de ocurrencias y registra el resultado en
// `playlist_push_state` / `playlist_push_queue`.
//
// Reglas:
//
// * `gana_proveedor` no empuja ni encola; solo `editable` y `gana_local`.
// * Publicar conserva la identidad local (`account_id`, `service_playlist_id`
//   y `local_uuid` de `playlists` no cambian) y enlaza la fuente en
//   `playlist_sources`.
// * Un `NotFound` del proveedor marca la fuente como huérfana: la playlist
//   local se conserva, la cola se vacía y los guardados posteriores no la
//   vuelven a encolar. Apagar y reactivar el push borra la marca (PL07a).
// * Solo se reintentan solos los fallos que no dejan una escritura ambigua:
//   `rate_limited` y `transient`. Un timeout de `create`/`add_tracks` puede
//   haber escrito a medias y se rinde con aviso explícito.
// * El borrado remoto nunca se ejecuta sin confirmación explícita; además los
//   adaptadores Qobuz/Tidal de este árbol no exponen borrado de playlists.

/// Tamaño de lote de `addTracks`, el mismo que usa el espejo de migración.
pub const PUSH_ADD_CHUNK: usize = 100;

/// Por qué un push no llegó a escribir. Se conserva en el informe para que la
/// capa que llama (IPC/UI) pueda explicarlo sin inferirlo del estado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushSkip {
    MissingPlaylist,
    Deleted,
    UnknownAccount,
    ServiceMismatch,
    PlaylistOptOut,
    SourceOptOut,
    ProviderWins,
    NoSource,
    Orphaned,
}

impl PushSkip {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingPlaylist => "missing_playlist",
            Self::Deleted => "deleted",
            Self::UnknownAccount => "unknown_account",
            Self::ServiceMismatch => "service_mismatch",
            Self::PlaylistOptOut => "playlist_opt_out",
            Self::SourceOptOut => "source_opt_out",
            Self::ProviderWins => "provider_wins",
            Self::NoSource => "no_source",
            Self::Orphaned => "orphaned",
        }
    }
}

/// Desenlace observable de un push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushReportStatus {
    Skipped(PushSkip),
    Published {
        added: usize,
    },
    Pushed {
        added: usize,
        renamed: bool,
    },
    Retry {
        next_attempt_at: String,
        error_kind: PlaylistWriteErrorKind,
    },
    Failed {
        error_kind: PlaylistWriteErrorKind,
    },
    Orphaned,
}

/// Informe de un push para una playlist y una cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushReport {
    pub playlist_id: i64,
    pub account_id: i64,
    pub status: PushReportStatus,
}

impl PushReport {
    fn skipped(playlist_id: i64, account_id: i64, reason: PushSkip) -> Self {
        Self {
            playlist_id,
            account_id,
            status: PushReportStatus::Skipped(reason),
        }
    }
}

#[derive(Debug, Clone)]
struct PlaylistPushSnapshot {
    name: String,
    description: String,
    is_local: bool,
    push_mode: PushMode,
    conflict_mode: PlaylistConflictMode,
    deleted: bool,
}

#[derive(Debug, Clone)]
struct PlaylistPushSource {
    service_id: i64,
    service_name: String,
    remote_id: String,
    push_mode: PushMode,
    provider_name: Option<String>,
    provider_track_ids: Option<Vec<i64>>,
}

enum PushTarget {
    Publish { service_id: i64 },
    Existing { source: PlaylistPushSource },
}

/// Publica una playlist local en el proveedor y enlaza la fuente. Es la única
/// vía que crea la fila de `playlist_sources`; a partir de ahí el guardado
/// normal encola y el drain empuja el delta.
pub async fn publish_local_playlist<P: PlaylistWriteProvider>(
    db: &SqlitePool,
    provider: &P,
    playlist_id: i64,
    account_id: i64,
    now: &str,
) -> Result<PushReport, String> {
    let snapshot = load_push_snapshot(db, playlist_id)
        .await?
        .ok_or_else(|| format!("no existe la playlist {playlist_id}"))?;
    if !snapshot.is_local {
        return Err(format!(
            "la playlist {playlist_id} ya pertenece a una cuenta y no es publicable"
        ));
    }
    if load_push_source(db, playlist_id, account_id)
        .await?
        .is_some()
    {
        return Err(format!(
            "la playlist {playlist_id} ya tiene una fuente en la cuenta {account_id}"
        ));
    }
    push_playlist(db, provider, playlist_id, account_id, now).await
}

/// Ejecuta el push de una playlist y cuenta sin reclamar la cola. Devuelve un
/// informe; los fallos de base de datos son `Err`, los del proveedor se
/// registran en el estado y se devuelven como parte del informe.
pub async fn push_playlist<P: PlaylistWriteProvider>(
    db: &SqlitePool,
    provider: &P,
    playlist_id: i64,
    account_id: i64,
    now: &str,
) -> Result<PushReport, String> {
    let gateway = PlaylistWriteGateway::new(provider);
    let target =
        match resolve_push_target(db, provider.service_name(), playlist_id, account_id).await? {
            Ok(target) => target,
            Err(reason) => return Ok(PushReport::skipped(playlist_id, account_id, reason)),
        };

    let attempts = get_queue_entry(db, playlist_id, account_id)
        .await?
        .map_or(1, |entry| entry.attempts + 1);

    let status = match target {
        PushTarget::Publish { service_id } => {
            publish_local(db, &gateway, playlist_id, account_id, service_id, now).await?
        }
        PushTarget::Existing { source } => {
            push_existing(
                db,
                &gateway,
                playlist_id,
                account_id,
                &source,
                now,
                attempts,
            )
            .await?
        }
    };

    Ok(PushReport {
        playlist_id,
        account_id,
        status,
    })
}

/// Reclama y ejecuta hasta `limit` pushes vencidos de una cuenta. Un trabajo
/// que dejó de ser elegible entre el reclamo y la escritura se retira sin
/// reintento.
pub async fn drain_push_queue<P: PlaylistWriteProvider>(
    db: &SqlitePool,
    provider: &P,
    account_id: i64,
    now: &str,
    limit: usize,
) -> Result<Vec<PushReport>, String> {
    let mut reports = Vec::new();
    for _ in 0..limit {
        let Some(entry) = claim_next_push_for_account(db, account_id, now).await? else {
            break;
        };
        let report = push_playlist(db, provider, entry.playlist_id, entry.account_id, now).await?;
        if matches!(report.status, PushReportStatus::Skipped(_)) {
            release_push_claim(db, entry.playlist_id, entry.account_id).await?;
        }
        reports.push(report);
    }
    Ok(reports)
}

/// Encola el push de todas las fuentes empujables de una playlist. Lo llama el
/// guardado local (después de confirmar la transacción); con el modo `off` o
/// `gana_proveedor` no hace nada y nunca convierte un acierto en error de
/// guardado. No publica playlists locales: publicar elige cuenta y es una
/// acción explícita.
pub async fn enqueue_after_local_save(
    db: &SqlitePool,
    playlist_id: i64,
    next_attempt_at: Option<&str>,
) -> Result<Vec<i64>, String> {
    let account_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT account_id FROM playlist_sources WHERE playlist_id = ? ORDER BY account_id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to list playlist push sources: {e}"))?;

    let mut enqueued = Vec::new();
    for account_id in account_ids {
        let Some(eligibility) = push_eligibility(db, playlist_id, account_id).await? else {
            continue;
        };
        if !eligibility.allows_push() {
            continue;
        }
        let state = get_push_state(db, playlist_id, account_id).await?;
        if state
            .as_ref()
            .is_some_and(|state| is_orphan_error(state.last_error.as_deref()))
        {
            continue;
        }
        enqueue_push(db, playlist_id, account_id, next_attempt_at).await?;
        enqueued.push(account_id);
    }
    Ok(enqueued)
}

/// Borrado remoto: nunca sin confirmación explícita. Con confirmación se
/// consulta la fuente y se informa la capacidad real del adaptador; hoy
/// Qobuz/Tidal no exponen borrado, así que la copia local se conserva.
pub async fn delete_remote_playlist(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    confirmed: bool,
) -> Result<(), String> {
    if !confirmed {
        return Err(format!(
            "el borrado remoto de la playlist {playlist_id} requiere confirmación explícita"
        ));
    }
    let Some(source) = load_push_source(db, playlist_id, account_id).await? else {
        return Err(format!(
            "la playlist {playlist_id} no tiene fuente en la cuenta {account_id}"
        ));
    };
    Err(format!(
        "{} no expone borrado de playlists en este árbol; la copia local se conserva",
        source.service_name
    ))
}

async fn load_push_snapshot(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Option<PlaylistPushSnapshot>, String> {
    let row: Option<(
        String,
        Option<String>,
        Option<i64>,
        Option<String>,
        String,
        String,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT name, description, account_id, local_uuid, push_mode, conflict_mode, deleted_at
         FROM playlists WHERE id = ?",
    )
    .bind(playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist for push: {e}"))?;

    let Some((name, description, account_id, local_uuid, push_mode, conflict_mode, deleted_at)) =
        row
    else {
        return Ok(None);
    };

    Ok(Some(PlaylistPushSnapshot {
        name,
        description: description.unwrap_or_default(),
        is_local: account_id.is_none() && local_uuid.is_some(),
        push_mode: PushMode::parse(&push_mode)
            .ok_or_else(|| format!("modo de push desconocido en la playlist {playlist_id}"))?,
        conflict_mode: PlaylistConflictMode::parse(&conflict_mode).unwrap_or_default(),
        deleted: deleted_at.is_some(),
    }))
}

async fn load_push_source(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<PlaylistPushSource>, String> {
    let row: Option<(i64, String, String, String, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT ps.service_id, s.name, ps.service_playlist_id, ps.push_mode,
                ps.provider_name, ps.provider_track_ids
         FROM playlist_sources ps
         JOIN services s ON s.id = ps.service_id
         WHERE ps.playlist_id = ? AND ps.account_id = ?",
        )
        .bind(playlist_id)
        .bind(account_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to read playlist push source: {e}"))?;

    let Some((service_id, service_name, remote_id, push_mode, provider_name, provider_track_ids)) =
        row
    else {
        return Ok(None);
    };

    let provider_track_ids = match provider_track_ids {
        Some(json) => Some(
            serde_json::from_str::<Vec<i64>>(&json)
                .map_err(|e| format!("huella del proveedor ilegible: {e}"))?,
        ),
        None => None,
    };

    Ok(Some(PlaylistPushSource {
        service_id,
        service_name,
        remote_id,
        push_mode: PushMode::parse(&push_mode)
            .ok_or_else(|| format!("modo de push desconocido en la fuente {playlist_id}"))?,
        provider_name,
        provider_track_ids,
    }))
}

async fn resolve_push_target(
    db: &SqlitePool,
    provider_service: &str,
    playlist_id: i64,
    account_id: i64,
) -> Result<Result<PushTarget, PushSkip>, String> {
    let Some(snapshot) = load_push_snapshot(db, playlist_id).await? else {
        return Ok(Err(PushSkip::MissingPlaylist));
    };
    if snapshot.deleted {
        return Ok(Err(PushSkip::Deleted));
    }

    let state = get_push_state(db, playlist_id, account_id).await?;
    if state
        .as_ref()
        .is_some_and(|state| is_orphan_error(state.last_error.as_deref()))
    {
        return Ok(Err(PushSkip::Orphaned));
    }

    let account: Option<(i64, String)> = sqlx::query_as(
        "SELECT a.service_id, s.name
         FROM accounts a JOIN services s ON s.id = a.service_id
         WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read push account: {e}"))?;
    let Some((account_service_id, account_service_name)) = account else {
        return Ok(Err(PushSkip::UnknownAccount));
    };
    if account_service_name != provider_service {
        return Ok(Err(PushSkip::ServiceMismatch));
    }

    match load_push_source(db, playlist_id, account_id).await? {
        Some(source) => {
            // Los modos de #403 solo aplican a una fuente remota: una playlist
            // local que se publica no tiene verdad del proveedor que respetar.
            if !snapshot.push_mode.is_push() {
                return Ok(Err(PushSkip::PlaylistOptOut));
            }
            if snapshot.conflict_mode == PlaylistConflictMode::ProviderWins {
                return Ok(Err(PushSkip::ProviderWins));
            }
            if source.service_name != provider_service {
                return Ok(Err(PushSkip::ServiceMismatch));
            }
            if !source.push_mode.is_push() {
                return Ok(Err(PushSkip::SourceOptOut));
            }
            Ok(Ok(PushTarget::Existing { source }))
        }
        None if snapshot.is_local => Ok(Ok(PushTarget::Publish {
            service_id: account_service_id,
        })),
        None => {
            // Una playlist importada sin fuente perdió el enlace remoto; no se
            // publica sola porque eso cambiaría su identidad.
            Ok(Err(PushSkip::NoSource))
        }
    }
}

async fn publish_local<P: PlaylistWriteProvider>(
    db: &SqlitePool,
    gateway: &PlaylistWriteGateway<'_, P>,
    playlist_id: i64,
    account_id: i64,
    service_id: i64,
    now: &str,
) -> Result<PushReportStatus, String> {
    let Some(snapshot) = load_push_snapshot(db, playlist_id).await? else {
        return Ok(PushReportStatus::Skipped(PushSkip::MissingPlaylist));
    };
    let local_ids = load_local_track_ids(db, playlist_id).await?;
    let service_ids = resolve_service_track_ids(db, service_id, &local_ids).await?;
    if let Some(missing) = service_ids.iter().position(Option::is_none) {
        let error = PlaylistWriteError::validation(
            gateway.service_name(),
            PlaylistWriteOperation::AddTracks,
            format!(
                "{} pista(s) local(es) no tienen id en {} (la primera es la ocurrencia {})",
                service_ids.iter().filter(|id| id.is_none()).count(),
                gateway.service_name(),
                missing + 1
            ),
        );
        return report_push_error(db, playlist_id, account_id, &error, 1, now, false).await;
    }

    let remote_id = match gateway
        .execute(PlaylistWriteRequest::Create {
            name: snapshot.name.clone(),
            description: snapshot.description.clone(),
        })
        .await
    {
        Ok(PlaylistWriteOutcome::Created { playlist_id }) => playlist_id,
        Ok(other) => {
            return Err(format!("resultado inesperado al publicar: {other:?}"));
        }
        Err(error) => {
            return report_push_error(db, playlist_id, account_id, &error, 1, now, false).await;
        }
    };

    // Enlazar antes de añadir pistas: si el add falla, el reintento debe
    // encontrar la remota ya creada en vez de crear otra.
    link_published_source(
        db,
        playlist_id,
        account_id,
        service_id,
        &remote_id,
        &snapshot.name,
        now,
    )
    .await?;

    let Some(service_ids) = collect_service_ids(service_ids) else {
        return Err("ids de servicio inconsistentes tras la validación".to_string());
    };

    let mut pushed: Vec<i64> = Vec::new();
    let mut added = 0usize;
    for (local_chunk, service_chunk) in local_ids
        .chunks(PUSH_ADD_CHUNK)
        .zip(service_ids.chunks(PUSH_ADD_CHUNK))
    {
        match gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: remote_id.clone(),
                track_ids: service_chunk.to_vec(),
            })
            .await
        {
            Ok(_) => {
                added += local_chunk.len();
                pushed.extend_from_slice(local_chunk);
                persist_push_progress(db, playlist_id, account_id, &pushed, now).await?;
            }
            Err(error) => {
                return report_push_error(db, playlist_id, account_id, &error, 1, now, false).await;
            }
        }
    }

    mark_push_succeeded(db, playlist_id, account_id, Some(now)).await?;
    Ok(PushReportStatus::Published { added })
}

async fn push_existing<P: PlaylistWriteProvider>(
    db: &SqlitePool,
    gateway: &PlaylistWriteGateway<'_, P>,
    playlist_id: i64,
    account_id: i64,
    source: &PlaylistPushSource,
    now: &str,
    attempts: i64,
) -> Result<PushReportStatus, String> {
    let Some(snapshot) = load_push_snapshot(db, playlist_id).await? else {
        return Ok(PushReportStatus::Skipped(PushSkip::MissingPlaylist));
    };
    let Some(baseline) = source.provider_track_ids.clone() else {
        let error = PlaylistWriteError::new(
            gateway.service_name(),
            PlaylistWriteOperation::AddTracks,
            PlaylistWriteErrorKind::Unsupported,
            "la fuente no tiene huella del proveedor; no se puede calcular el delta sin duplicar pistas",
        );
        return report_push_error(db, playlist_id, account_id, &error, attempts, now, true).await;
    };

    let local_ids = load_local_track_ids(db, playlist_id).await?;
    let pending = new_occurrences(&local_ids, &baseline);
    let pending_service_ids = resolve_service_track_ids(db, source.service_id, &pending).await?;
    if let Some(missing) = pending_service_ids.iter().position(Option::is_none) {
        let error = PlaylistWriteError::validation(
            gateway.service_name(),
            PlaylistWriteOperation::AddTracks,
            format!(
                "{} ocurrencia(s) nueva(s) no tienen id en {} (la primera es la posición {})",
                pending_service_ids.iter().filter(|id| id.is_none()).count(),
                gateway.service_name(),
                missing + 1
            ),
        );
        return report_push_error(db, playlist_id, account_id, &error, attempts, now, true).await;
    }

    let mut pushed = baseline;
    let mut added = 0usize;
    for (local_chunk, service_chunk) in pending
        .chunks(PUSH_ADD_CHUNK)
        .zip(pending_service_ids.chunks(PUSH_ADD_CHUNK))
    {
        let Some(track_ids) = collect_service_ids(service_chunk.to_vec()) else {
            return Err("ids de servicio inconsistentes tras la validación".to_string());
        };
        match gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: source.remote_id.clone(),
                track_ids,
            })
            .await
        {
            Ok(_) => {
                added += local_chunk.len();
                pushed.extend_from_slice(local_chunk);
                persist_push_progress(db, playlist_id, account_id, &pushed, now).await?;
            }
            Err(error) => {
                return report_push_error(db, playlist_id, account_id, &error, attempts, now, true)
                    .await;
            }
        }
    }

    let mut renamed = false;
    if source.provider_name.as_deref() != Some(snapshot.name.as_str()) {
        match gateway
            .execute(PlaylistWriteRequest::Update {
                playlist_id: source.remote_id.clone(),
                name: Some(snapshot.name.clone()),
                description: Some(snapshot.description.clone()),
            })
            .await
        {
            Ok(_) => renamed = true,
            Err(error) => {
                // Las pistas ya se empujaron y la huella está persistida; el
                // nombre queda pendiente con su causa visible.
                return report_push_error(db, playlist_id, account_id, &error, attempts, now, true)
                    .await;
            }
        }
    }

    record_push_source_state(db, playlist_id, account_id, &pushed, &snapshot.name, now).await?;
    mark_push_succeeded(db, playlist_id, account_id, Some(now)).await?;
    Ok(PushReportStatus::Pushed { added, renamed })
}

async fn report_push_error(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    error: &PlaylistWriteError,
    attempts: i64,
    now: &str,
    orphan_on_not_found: bool,
) -> Result<PushReportStatus, String> {
    let message = error.to_string();
    if orphan_on_not_found && error.kind == PlaylistWriteErrorKind::NotFound {
        mark_push_orphaned(db, playlist_id, account_id, &message).await?;
        return Ok(PushReportStatus::Orphaned);
    }

    // Reintentar una escritura no idempotente cuyo resultado se desconoce
    // puede duplicar pistas; solo se repiten los rechazos inequívocos.
    let retryable = matches!(
        error.kind,
        PlaylistWriteErrorKind::RateLimited | PlaylistWriteErrorKind::Transient
    ) || (error.kind == PlaylistWriteErrorKind::Timeout
        && error.operation == PlaylistWriteOperation::Update);

    if retryable {
        if let Some(seconds) = retry_delay_seconds(attempts) {
            let next_attempt_at: String = sqlx::query_scalar("SELECT datetime(?, ?)")
                .bind(now)
                .bind(format!("+{seconds} seconds"))
                .fetch_one(db)
                .await
                .map_err(|e| format!("Failed to compute push backoff: {e}"))?;
            mark_push_failed(db, playlist_id, account_id, &message, &next_attempt_at).await?;
            return Ok(PushReportStatus::Retry {
                next_attempt_at,
                error_kind: error.kind,
            });
        }
    }

    let message = if error.kind == PlaylistWriteErrorKind::Timeout {
        format!("{message} (escritura ambigua: revisar el proveedor antes de repetir)")
    } else {
        message
    };
    mark_push_given_up(db, playlist_id, account_id, &message).await?;
    Ok(PushReportStatus::Failed {
        error_kind: error.kind,
    })
}

async fn load_local_track_ids(db: &SqlitePool, playlist_id: i64) -> Result<Vec<i64>, String> {
    sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks
         WHERE playlist_id = ?
         ORDER BY position, id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read local playlist tracks: {e}"))
}

async fn resolve_service_track_ids(
    db: &SqlitePool,
    service_id: i64,
    track_ids: &[i64],
) -> Result<Vec<Option<String>>, String> {
    if track_ids.is_empty() {
        return Ok(Vec::new());
    }

    // SQLite limita las variables por sentencia; una playlist grande se
    // resuelve por bloques para no depender del tamaño.
    const BIND_LIMIT: usize = 900;
    let mut by_track: HashMap<i64, String> = HashMap::new();
    for chunk in track_ids.chunks(BIND_LIMIT) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT track_id, service_track_id FROM track_sources
             WHERE service_id = ? AND track_id IN ({placeholders})"
        );
        let mut query = sqlx::query_as::<_, (i64, String)>(&sql).bind(service_id);
        for track_id in chunk {
            query = query.bind(track_id);
        }
        let rows = query
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to resolve provider track ids: {e}"))?;
        by_track.extend(rows);
    }

    Ok(track_ids
        .iter()
        .map(|track_id| by_track.get(track_id).cloned())
        .collect())
}

fn collect_service_ids(ids: Vec<Option<String>>) -> Option<Vec<String>> {
    ids.into_iter().collect()
}

/// Ocurrencias locales que no estaban en la huella, respetando repeticiones.
fn new_occurrences(local: &[i64], baseline: &[i64]) -> Vec<i64> {
    let mut remaining: HashMap<i64, usize> = HashMap::new();
    for track_id in baseline {
        *remaining.entry(*track_id).or_default() += 1;
    }
    local
        .iter()
        .filter(|track_id| match remaining.get_mut(*track_id) {
            Some(count) if *count > 0 => {
                *count -= 1;
                false
            }
            _ => true,
        })
        .copied()
        .collect()
}

async fn link_published_source(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_id: i64,
    remote_id: &str,
    name: &str,
    now: &str,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open playlist publish transaction: {e}"))?;

    sqlx::query(
        "UPDATE playlists
         SET push_mode = 'push',
             conflict_mode = CASE WHEN conflict_mode = 'gana_proveedor'
                                  THEN 'editable' ELSE conflict_mode END,
             updated_at = CURRENT_TIMESTAMP
         WHERE id = ? AND account_id IS NULL",
    )
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to opt the published playlist into push: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_sources
             (playlist_id, account_id, service_id, service_playlist_id, synced_at,
              provider_name, provider_track_ids, provider_snapshot_at, push_mode)
         VALUES (?, ?, ?, ?, NULL, ?, '[]', ?, 'push')",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(service_id)
    .bind(remote_id)
    .bind(name)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to link the published playlist source: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit the published playlist source: {e}"))?;
    Ok(())
}

async fn persist_push_progress(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    provider_track_ids: &[i64],
    now: &str,
) -> Result<(), String> {
    let json = serde_json::to_string(provider_track_ids)
        .map_err(|e| format!("Failed to serialize pushed track ids: {e}"))?;
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_track_ids = ?, provider_snapshot_at = ?
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(json)
    .bind(now)
    .bind(playlist_id)
    .bind(account_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist push progress: {e}"))?;
    Ok(())
}

async fn record_push_source_state(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    provider_track_ids: &[i64],
    name: &str,
    now: &str,
) -> Result<(), String> {
    let json = serde_json::to_string(provider_track_ids)
        .map_err(|e| format!("Failed to serialize pushed track ids: {e}"))?;
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_track_ids = ?, provider_name = ?, provider_snapshot_at = ?, synced_at = ?
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(json)
    .bind(name)
    .bind(now)
    .bind(now)
    .bind(playlist_id)
    .bind(account_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to record pushed source state: {e}"))?;
    Ok(())
}

#[path = "playlist_write_fake.rs"]
mod fake;
pub use fake::{FakePlaylistItem, FakePlaylistSnapshot, FakePlaylistWriteProvider};

#[cfg(test)]
#[path = "playlist_write_push_tests.rs"]
mod push_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn existing_clients_treat_an_empty_add_as_a_noop() {
        let qobuz = QobuzClient::new("app".into(), "secret".into());
        qobuz
            .add_playlist_tracks(7, &[])
            .await
            .expect("an empty Qobuz add must not issue HTTP");

        let tidal = TidalClient::new("token".into()).with_user("user".into(), "MX".into());
        tidal
            .add_playlist_tracks("playlist", &[])
            .await
            .expect("an empty Tidal add must not issue HTTP");
    }

    #[test]
    fn classifies_provider_failures_from_structured_status_prefixes() {
        let cases = [
            (
                "Qobuz API error (401): unauthorized",
                PlaylistWriteErrorKind::Unauthorized,
                Some(401),
            ),
            (
                "RequiresAuth: Tidal API authentication failed (HTTP 403): forbidden",
                PlaylistWriteErrorKind::Forbidden,
                Some(403),
            ),
            (
                "Tidal API error 429: slow down",
                PlaylistWriteErrorKind::RateLimited,
                Some(429),
            ),
            (
                "Request failed: operation timed out",
                PlaylistWriteErrorKind::Timeout,
                None,
            ),
            (
                "Qobuz API error (400): track 401 is invalid",
                PlaylistWriteErrorKind::Validation,
                Some(400),
            ),
            (
                "Qobuz API error (422): track 401 is invalid",
                PlaylistWriteErrorKind::Validation,
                Some(422),
            ),
            (
                "Tidal API error 408: request timeout",
                PlaylistWriteErrorKind::Timeout,
                Some(408),
            ),
            ("User ID not set", PlaylistWriteErrorKind::Permanent, None),
            (
                "Tidal API error 404: missing",
                PlaylistWriteErrorKind::NotFound,
                Some(404),
            ),
            (
                "Qobuz API error (503): busy",
                PlaylistWriteErrorKind::Transient,
                Some(503),
            ),
        ];

        for (message, expected_kind, expected_status) in cases {
            let error = PlaylistWriteError::from_provider_message(
                "qobuz",
                PlaylistWriteOperation::AddTracks,
                message,
            );
            assert_eq!(error.kind, expected_kind, "{message}");
            assert_eq!(error.http_status, expected_status, "{message}");
        }
    }

    #[test]
    fn tidal_create_rejects_an_empty_remote_id() {
        let error = validate_tidal_playlist_id("   ".into())
            .expect_err("an empty Tidal id is a malformed provider response");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Permanent);
        assert_eq!(error.operation, PlaylistWriteOperation::Create);
    }

    async fn assert_only_create_and_add<P: PlaylistWriteProvider>(provider: &P) {
        assert_eq!(
            provider.capabilities(),
            PlaylistWriteCapabilities::CREATE_ADD
        );
        let gateway = PlaylistWriteGateway::new(provider);
        for request in [
            PlaylistWriteRequest::Update {
                playlist_id: "playlist".into(),
                name: Some("Renamed".into()),
                description: None,
            },
            PlaylistWriteRequest::RemoveItems {
                playlist_id: "playlist".into(),
                item_ids: vec!["item".into()],
            },
            PlaylistWriteRequest::ReorderItems {
                playlist_id: "playlist".into(),
                item_ids: vec!["item".into()],
            },
        ] {
            let error = gateway
                .execute(request)
                .await
                .expect_err("must be unsupported");
            assert_eq!(error.kind, PlaylistWriteErrorKind::Unsupported);
            assert_eq!(error.service, provider.service_name());
        }
    }

    #[tokio::test]
    async fn real_adapters_declare_only_the_methods_already_wired() {
        let qobuz = QobuzClient::new("app".into(), "secret".into());
        assert_only_create_and_add(&QobuzPlaylistWriter::new(&qobuz)).await;

        let tidal = TidalClient::new("token".into()).with_user("user".into(), "MX".into());
        assert_only_create_and_add(&TidalPlaylistWriter::new(&tidal)).await;
    }

    #[tokio::test]
    async fn gateway_validates_before_checking_capabilities_or_opening_http() {
        let qobuz =
            QobuzClient::new("app".into(), "secret".into()).with_base_url("not-a-url".into());
        let writer = QobuzPlaylistWriter::new(&qobuz);
        let gateway = PlaylistWriteGateway::new(&writer);

        let error = gateway
            .execute(PlaylistWriteRequest::Update {
                playlist_id: "playlist".into(),
                name: None,
                description: None,
            })
            .await
            .expect_err("empty update is invalid");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Validation);

        let error = gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: "7".into(),
                track_ids: vec!["not-an-integer".into()],
            })
            .await
            .expect_err("invalid Qobuz id must fail before HTTP");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Validation);
    }

    #[tokio::test]
    async fn gateway_executes_all_five_operations_against_the_fake() {
        let provider = FakePlaylistWriteProvider::new();
        let gateway = PlaylistWriteGateway::new(&provider);

        let created = gateway
            .execute(PlaylistWriteRequest::Create {
                name: "Mix".into(),
                description: "Original".into(),
            })
            .await
            .expect("create");
        let playlist_id = match created {
            PlaylistWriteOutcome::Created { playlist_id } => playlist_id,
            other => panic!("unexpected outcome: {other:?}"),
        };

        assert_eq!(
            gateway
                .execute(PlaylistWriteRequest::AddTracks {
                    playlist_id: playlist_id.clone(),
                    track_ids: vec!["10".into(), "11".into(), "12".into()],
                })
                .await
                .expect("add"),
            PlaylistWriteOutcome::TracksAdded { count: 3 }
        );
        let initial = provider.playlist(&playlist_id).expect("fake playlist");
        let first = initial.items[0].id.clone();
        let middle = initial.items[1].id.clone();
        let last = initial.items[2].id.clone();

        assert_eq!(
            gateway
                .execute(PlaylistWriteRequest::Update {
                    playlist_id: playlist_id.clone(),
                    name: Some("Renamed".into()),
                    description: Some(String::new()),
                })
                .await
                .expect("update"),
            PlaylistWriteOutcome::Updated
        );
        assert_eq!(
            gateway
                .execute(PlaylistWriteRequest::RemoveItems {
                    playlist_id: playlist_id.clone(),
                    item_ids: vec![middle],
                })
                .await
                .expect("remove"),
            PlaylistWriteOutcome::ItemsRemoved { count: 1 }
        );
        assert_eq!(
            gateway
                .execute(PlaylistWriteRequest::ReorderItems {
                    playlist_id: playlist_id.clone(),
                    item_ids: vec![last.clone(), first.clone()],
                })
                .await
                .expect("reorder"),
            PlaylistWriteOutcome::ItemsReordered { count: 2 }
        );

        let snapshot = provider.playlist(&playlist_id).expect("fake playlist");
        assert_eq!(snapshot.name, "Renamed");
        assert_eq!(snapshot.description, "");
        assert_eq!(
            snapshot
                .items
                .iter()
                .map(|item| (item.id.as_str(), item.track_id.as_str()))
                .collect::<Vec<_>>(),
            vec![(last.as_str(), "12"), (first.as_str(), "10")]
        );
        assert_eq!(
            provider
                .calls()
                .iter()
                .map(PlaylistWriteRequest::operation)
                .collect::<Vec<_>>(),
            vec![
                PlaylistWriteOperation::Create,
                PlaylistWriteOperation::AddTracks,
                PlaylistWriteOperation::Update,
                PlaylistWriteOperation::RemoveItems,
                PlaylistWriteOperation::ReorderItems,
            ]
        );
    }

    #[tokio::test]
    async fn an_absent_capability_is_reported_without_mutating_the_fake() {
        let provider =
            FakePlaylistWriteProvider::new().with_capabilities(PlaylistWriteCapabilities {
                update: false,
                ..PlaylistWriteCapabilities::ALL
            });
        let gateway = PlaylistWriteGateway::new(&provider);

        let error = gateway
            .execute(PlaylistWriteRequest::Update {
                playlist_id: "playlist".into(),
                name: Some("Renamed".into()),
                description: None,
            })
            .await
            .expect_err("missing capability");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Unsupported);
        assert_eq!(error.operation, PlaylistWriteOperation::Update);
        assert!(provider.calls().is_empty());
        assert_eq!(provider.playlist_count(), 0);
    }

    #[tokio::test]
    async fn invalid_requests_never_reach_the_fake() {
        let provider = FakePlaylistWriteProvider::new();
        let gateway = PlaylistWriteGateway::new(&provider);
        let requests = [
            PlaylistWriteRequest::Create {
                name: "   ".into(),
                description: String::new(),
            },
            PlaylistWriteRequest::AddTracks {
                playlist_id: "playlist".into(),
                track_ids: Vec::new(),
            },
            PlaylistWriteRequest::RemoveItems {
                playlist_id: "playlist".into(),
                item_ids: vec!["item".into(), "item".into()],
            },
            PlaylistWriteRequest::ReorderItems {
                playlist_id: "playlist".into(),
                item_ids: Vec::new(),
            },
        ];

        for request in requests {
            let error = gateway.execute(request).await.expect_err("invalid request");
            assert_eq!(error.kind, PlaylistWriteErrorKind::Validation);
        }
        assert!(provider.calls().is_empty());
    }

    #[tokio::test]
    async fn a_scheduled_failure_is_classified_and_consumed_once() {
        let provider = FakePlaylistWriteProvider::new().with_failure(
            PlaylistWriteOperation::AddTracks,
            PlaylistWriteErrorKind::RateLimited,
        );
        let gateway = PlaylistWriteGateway::new(&provider);
        let playlist_id = match gateway
            .execute(PlaylistWriteRequest::Create {
                name: "Mix".into(),
                description: String::new(),
            })
            .await
            .expect("create")
        {
            PlaylistWriteOutcome::Created { playlist_id } => playlist_id,
            other => panic!("unexpected outcome: {other:?}"),
        };
        let request = PlaylistWriteRequest::AddTracks {
            playlist_id: playlist_id.clone(),
            track_ids: vec!["10".into()],
        };

        let error = gateway
            .execute(request.clone())
            .await
            .expect_err("scheduled rate limit");
        assert_eq!(error.kind, PlaylistWriteErrorKind::RateLimited);
        assert_eq!(error.http_status, Some(429));
        assert_eq!(error.operation, PlaylistWriteOperation::AddTracks);
        assert!(provider
            .playlist(&playlist_id)
            .expect("fake playlist")
            .items
            .is_empty());

        gateway
            .execute(request)
            .await
            .expect("failure was one-shot");
        assert_eq!(
            provider
                .playlist(&playlist_id)
                .expect("fake playlist")
                .items
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn gateway_timeout_can_mask_an_already_committed_fake_write() {
        let provider = FakePlaylistWriteProvider::new().with_delay(Duration::from_millis(50));
        let gateway = PlaylistWriteGateway::new(&provider).with_timeout(Duration::from_millis(1));

        let error = gateway
            .execute(PlaylistWriteRequest::Create {
                name: "Slow".into(),
                description: String::new(),
            })
            .await
            .expect_err("gateway timeout");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Timeout);
        assert_eq!(error.operation, PlaylistWriteOperation::Create);
        assert_eq!(error.service, "fake");
        assert_eq!(provider.calls().len(), 1);
        assert_eq!(provider.playlist_count(), 1);
        let committed = provider
            .playlist("fake-playlist-1")
            .expect("the fake committed before losing the response");
        assert_eq!(committed.name, "Slow");
    }

    #[tokio::test]
    async fn fake_preserves_repeated_tracks_as_distinct_occurrences() {
        let provider = FakePlaylistWriteProvider::new();
        let gateway = PlaylistWriteGateway::new(&provider);
        let playlist_id = match gateway
            .execute(PlaylistWriteRequest::Create {
                name: "Repeated".into(),
                description: String::new(),
            })
            .await
            .expect("create")
        {
            PlaylistWriteOutcome::Created { playlist_id } => playlist_id,
            other => panic!("unexpected outcome: {other:?}"),
        };
        gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: playlist_id.clone(),
                track_ids: vec!["10".into(), "10".into()],
            })
            .await
            .expect("add repeated track");

        let snapshot = provider.playlist(&playlist_id).expect("fake playlist");
        assert_eq!(snapshot.items.len(), 2);
        assert_ne!(snapshot.items[0].id, snapshot.items[1].id);
        assert_eq!(snapshot.items[0].track_id, "10");
        assert_eq!(snapshot.items[1].track_id, "10");
    }

    #[tokio::test]
    async fn fake_rejects_an_incomplete_reorder_without_changing_order() {
        let provider = FakePlaylistWriteProvider::new();
        let gateway = PlaylistWriteGateway::new(&provider);
        let playlist_id = match gateway
            .execute(PlaylistWriteRequest::Create {
                name: "Ordered".into(),
                description: String::new(),
            })
            .await
            .expect("create")
        {
            PlaylistWriteOutcome::Created { playlist_id } => playlist_id,
            other => panic!("unexpected outcome: {other:?}"),
        };
        gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: playlist_id.clone(),
                track_ids: vec!["10".into(), "11".into()],
            })
            .await
            .expect("add");
        let before = provider.playlist(&playlist_id).expect("fake playlist");

        let error = gateway
            .execute(PlaylistWriteRequest::ReorderItems {
                playlist_id: playlist_id.clone(),
                item_ids: vec![before.items[1].id.clone()],
            })
            .await
            .expect_err("incomplete permutation");
        assert_eq!(error.kind, PlaylistWriteErrorKind::Validation);
        assert_eq!(
            provider.playlist(&playlist_id).expect("fake playlist"),
            before
        );
    }

    #[test]
    fn write_requests_round_trip_through_json_for_the_future_queue() {
        let request = PlaylistWriteRequest::AddTracks {
            playlist_id: "playlist".into(),
            track_ids: vec!["10".into(), "11".into()],
        };
        let json = serde_json::to_string(&request).expect("serialize request");
        assert_eq!(
            serde_json::from_str::<PlaylistWriteRequest>(&json).expect("deserialize request"),
            request
        );
    }
}
