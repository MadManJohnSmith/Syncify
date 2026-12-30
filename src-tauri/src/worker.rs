//! Background Download Worker
//!
//! Automatically processes the download queue in the background.
//! Supports pause/resume, progress events, and concurrency control.

use futures::FutureExt;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use syncify_core_domain::errors::ErrorTaxonomy;

use crate::services::operation_recovery::classify_operation_error;

use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::{Emitter, Manager};
use tokio::sync::{Notify, Semaphore};

// BPM DSP is CPU intensive; never run more than one analysis per worker process.
static BPM_ANALYSIS_SLOTS: Semaphore = Semaphore::const_new(1);

/// S222/Q6: a partir de aquí una inspección física deja `warn` (visible con
/// `RUST_LOG=info`, el nivel de `prueba-limpia.sh`). Una inspección normal va
/// por debajo de 100 ms; el elapsed incluye la espera del pool de blocking,
/// así que un pico delata saturación del pool o ficheros enormes.
const SLOW_INSPECT_WARN_MS: u64 = 500;

fn bpm_postprocess_key(queue_id: i64) -> String {
    format!("bpm_postprocess_queue_{queue_id}")
}

fn bpm_enabled(value: Option<&str>) -> bool {
    matches!(value, Some("true" | "1"))
}

/// #881: la excepción de «lanzamiento original» solo se aplica cuando la
/// entrega NO es otra compilación conocida. Si el ítem entregado es una
/// compilación distinta, el esperado conserva el álbum del catálogo para que el
/// gate la mande a revisión; un lanzamiento del artista (álbum/EP/single) o un
/// tipo desconocido mantienen la excepción anterior.
fn should_apply_catalog_exception(
    catalog_is_compilation: bool,
    delivered_release_kind: crate::download::resolver::ReleaseKind,
) -> bool {
    catalog_is_compilation
        && delivered_release_kind != crate::download::resolver::ReleaseKind::Compilation
}

/// S185: Decide whether a download error is EVIDENCE of a dead auth session and
/// therefore justifies permanently marking the service account credentials_invalid.
///
/// Only specific credential-rejection evidence qualifies (OAuth refresh refused,
/// invalid_grant, 401 during login/oauth). A generic "RequiresAuth: No active or
/// valid ..." pipeline message does NOT: it also fires when credentials are fine
/// but the network/transport was unavailable (offline, DNS, timeout). Marking
/// accounts invalid on that basis poisoned valid logins whenever the machine was
/// temporarily offline; the download itself already fails safely either way.
pub fn classify_session_auth_failure(error: &str) -> bool {
    // Envoltorio deliberado: la firma `bool` es el contrato público que usan
    // los ~12 call sites y los tests de este módulo. `true` significa
    // REVOCADA; tanto `Valid` como `UnverifiedTransient` dan `false`, que es
    // exactamente el comportamiento previo.
    matches!(classify_auth_verdict(error), AuthVerdict::Revoked)
}

/// Veredicto de tres valores sobre una sesión.
///
/// La ambigüedad "no escribir en BD = válida, escribir = muerta" es
/// precisamente la causa de los bugs de esta pista: obligaba a que CADA
/// llamador inventase su propia idea de qué es un rechazo, y por eso un 503
/// de Deezer terminaba invalidando la cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthVerdict {
    /// Evidencia explícita de rechazo de credenciales (401/403/400,
    /// `invalid_grant`, ARL inválida). SÍ invalida la cuenta.
    Revoked,
    /// Comprobación correcta y el token sirve.
    Valid,
    /// No se pudo comprobar: 5xx, 429, timeout, DNS, parseo, subproceso caído.
    /// NUNCA invalida. El token puede seguir siendo perfectamente válido.
    UnverifiedTransient(String),
}

impl AuthVerdict {
    /// Un fallo transitorio deja la sesión como estaba: no se toca la BD.
    pub fn invalidates_session(&self) -> bool {
        matches!(self, AuthVerdict::Revoked)
    }

    /// Traduce el veredicto TIPADO de Deezer al veredicto común de la app.
    ///
    /// La conversión es por tipo, nunca por texto: releer el mensaje para
    /// decidir reintroduciría la ambigüedad que este refactor elimina, y un
    /// rechazo real cuyo texto no lleva "401" (p. ej. "ARL may be invalid")
    /// acabaría clasificado como transitorio — justo el bug que se arregla.
    pub fn from_deezer_init(
        outcome: &Result<(), crate::services::deezer::DeezerInitError>,
    ) -> AuthVerdict {
        match outcome {
            Ok(()) => AuthVerdict::Valid,
            Err(crate::services::deezer::DeezerInitError::Rejected(_)) => AuthVerdict::Revoked,
            Err(crate::services::deezer::DeezerInitError::Transient(m)) => {
                AuthVerdict::UnverifiedTransient(m.clone())
            }
        }
    }
}

/// Clasificación de tres valores. `classify_session_auth_failure` es su
/// proyección a `bool` y conserva exactamente el comportamiento anterior.
///
/// Un string de error nunca produce `Valid`: por definición no es una señal de
/// éxito. `Valid` lo construyen los callers que sí comprobaron el token (Apple
/// Music con un 200, Deezer con un init exitoso); existe para que esos callers
/// puedan distinguir "caducada" / "válida" / "no comprobada" en vez de
/// suponer lo que el `bool` de dos valores no llega a expresar.
pub fn classify_auth_verdict(error: &str) -> AuthVerdict {
    // Un fallo de TRANSPORTE nunca prueba que la sesión esté muerta: el token
    // sigue siendo válido, simplemente no se pudo comprobar. Sin esta guarda,
    // un corte de wifi de cinco segundos marcaba la cuenta como caducada para
    // siempre y obligaba a re-autenticarse (el síntoma reportado por el usuario).
    // El mismo razonamiento aplica al clasificador espejo de
    // operation_recovery::classify_operation_error.
    if is_transport_failure(error) {
        return AuthVerdict::UnverifiedTransient(error.to_string());
    }
    // Un 401/403 del proveedor ES un rechazo de credenciales: el mensaje real
    // de Qobuz es "Qobuz rejected the credentials (HTTP 401)", que antes NO se
    // clasificaría aquí (exigía "login"/"oauth" junto al 401) y por tanto
    // dejaba la cuenta sin marcar pese a estar realmente revocada.
    // El guard de transporte corre ANTES para que un 503/429 no se confunda.
    // Se compara en minúsculas: los mensajes reales mezclan mayúsculas
    // ("Authentication failed for user token").
    let e = error.to_lowercase();
    // A status alone (or an English word from an edition policy) is not a
    // provider credential verdict. Require an explicit provider/auth context.
    let provider = [
        "qobuz",
        "tidal",
        "spotify",
        "deezer",
        "soundcloud",
        "apple music",
    ]
    .iter()
    .any(|name| e.contains(name));
    let auth_context = [
        "credential",
        "token",
        "oauth",
        "login",
        "session",
        "authentication",
    ]
    .iter()
    .any(|marker| e.contains(marker));
    let rejected = e.contains("http 401")
        || e.contains("http 403")
        || e.contains("status 401")
        || e.contains("status 403")
        || e.contains("401 login")
        || e.contains("401 oauth")
        || e.contains("invalid_grant")
        || e.contains("rejected the credentials")
        || (e.contains("oauth") && e.contains("token has expired"));
    let revoked = rejected
        && ((auth_context && (provider || e.contains("oauth") || e.contains("login")))
            || (provider && e.contains("invalid_grant") && e.contains("refresh")));
    if revoked {
        AuthVerdict::Revoked
    } else {
        // Sin transporte y sin rechazo: no hay evidencia de nada. Se clasifica
        // como "no verificable" para que ningún caller lo interprete como
        // "caducada"; el comportamiento bool previo también era `false`.
        AuthVerdict::UnverifiedTransient(error.to_string())
    }
}
/// Mark only the resolved candidate, and only when the caller has already
/// established an explicit provider credential rejection.
async fn invalidate_rejected_account(
    db: &SqlitePool,
    service: &str,
    account_id: i64,
    at: &str,
) -> Result<sqlx::sqlite::SqliteQueryResult, sqlx::Error> {
    sqlx::query(
        "UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'token_expired', \
         last_auth_error = 'Provider rejected credentials', last_auth_error_at = ? \
         WHERE id = ? AND service_id IN (SELECT id FROM services WHERE LOWER(name) = LOWER(?)) \
           AND IFNULL(invalid_reason, '') <> 'account_blocked'",
    )
    .bind(at)
    .bind(account_id)
    .bind(service)
    .execute(db)
    .await
}

/// S185: True when the error describes a transport/availability problem rather
/// than a rejection by the provider.
///
/// Covers the failure modes that produce these messages: DNS failure, connection
/// refused/reset, TLS errors, connect/send timeouts and every 5xx (including 429,
/// which is throttling and not a credential verdict).
pub fn is_transport_failure(error: &str) -> bool {
    let e = error.to_lowercase();
    const TRANSPORT_MARKERS: &[&str] = &[
        "networkerror",
        "network error",
        // Mensajes reales de reqwest cuando no se pudo enviar la petición.
        "error sending request",
        "error trying to connect",
        "request failed",
        "timeout",
        "timed out",
        "dns",
        "connection refused",
        "connection reset",
        "connection closed",
        "connect error",
        "temporarily unavailable",
        "service unavailable",
        "sourceunavailable",
        "temporarynetworkfailure",
        "networkexhausted",
    ];
    if TRANSPORT_MARKERS.iter().any(|m| e.contains(m)) {
        return true;
    }
    // HTTP >= 500 del proveedor (y 429) nunca es un veredicto de credenciales.
    for code in ["500", "502", "503", "504", "429"] {
        if e.contains(&format!("http {}", code)) || e.contains(&format!("http{}", code)) {
            return true;
        }
    }
    false
}

/// Journal operation type for a queue row, so the recovery ledger names the
/// download the way it actually happened instead of assuming one provider.
pub fn download_operation_type(service: Option<&str>) -> syncify_core_domain::OperationType {
    match service.map(|s| s.trim().to_lowercase()).as_deref() {
        Some("qobuz") => syncify_core_domain::OperationType::DownloadQobuz,
        Some("tidal") => syncify_core_domain::OperationType::DownloadTidal,
        Some("amazon") => syncify_core_domain::OperationType::DownloadAmazon,
        _ => syncify_core_domain::OperationType::CrossProviderFallback,
    }
}

/// Clase de fallo persistida en `download_queue.failure_class` (ADR-0022).
///
/// Es el `category` snake_case de la taxonomía compartida, no un vocabulario
/// nuevo: el verificador de reintento sigue leyendo `ErrorTaxonomy`.
fn failure_class_for(taxonomy: &ErrorTaxonomy) -> &'static str {
    match taxonomy {
        ErrorTaxonomy::AuthInvalid { .. } => "auth_invalid",
        ErrorTaxonomy::AuthRefreshable { .. } => "auth_refreshable",
        ErrorTaxonomy::EntitlementDenied { .. } => "entitlement_denied",
        ErrorTaxonomy::RejectedQuality { .. } => "rejected_quality",
        ErrorTaxonomy::RegionRestricted { .. } => "region_restricted",
        ErrorTaxonomy::UnavailableFromProvider { .. } => "unavailable_from_provider",
        ErrorTaxonomy::RateLimited { .. } => "rate_limited",
        ErrorTaxonomy::TemporaryNetworkFailure { .. } => "temporary_network_failure",
        ErrorTaxonomy::Timeout { .. } => "timeout",
        ErrorTaxonomy::MalformedProviderPayload { .. } => "malformed_provider_payload",
        ErrorTaxonomy::QobuzPreviewPayload { .. } => "qobuz_preview_payload",
        ErrorTaxonomy::IdentityConflict { .. } => "identity_conflict",
        ErrorTaxonomy::MetadataResolutionFailed { .. } => "metadata_resolution_failed",
        ErrorTaxonomy::AudioValidationFailed { .. } => "audio_validation_failed",
        ErrorTaxonomy::TaggingFailed { .. } => "tagging_failed",
        ErrorTaxonomy::FilesystemFailed { .. } => "filesystem_failed",
        ErrorTaxonomy::DatabaseFailed { .. } => "database_failed",
        ErrorTaxonomy::RepairInputChanged { .. } => "repair_input_changed",
        ErrorTaxonomy::Cancelled { .. } => "cancelled",
    }
}

/// Clase persistida cuando el worker decide que NO hay reintento automático.
///
/// La taxonomía describe el transporte (`temporary_network_failure`), pero un
/// `NetworkExhausted` ya gastó su presupuesto y una pista sin fuente no mejora
/// sola: la fila debe nombrar la decisión real, no la causa subyacente.
fn permanent_failure_class_for(error: &str, taxonomy: &ErrorTaxonomy) -> &'static str {
    if error.contains("NetworkExhausted") {
        "network_exhausted"
    } else if error.contains(crate::download::delivery_review::SENT_TO_REVIEWS) {
        // #939: la entrega quedó en Reviews con Keep/Reject; no es un fallo que
        // se arregle reintentando.
        "needs_review"
    } else if error.starts_with("NoDownloadableSource:") {
        "no_downloadable_source"
    } else if error.contains("AmbiguousSource")
        || error.contains("SourceIdentityMissing")
        || error.contains("IdentityConflict")
    {
        // Antes que las clases de verificación: un gate que manda la entrega
        // a revisión por identidad la envuelve en `DeliveryVerificationFailed`.
        "identity_conflict"
    } else if error.starts_with("DeliveryVerificationFailed:") {
        "delivery_verification_failed"
    } else if error.starts_with("FileVerificationFailed:") {
        "file_verification_failed"
    } else if error.contains("RequiresAuth") {
        "auth_invalid"
    } else if error.contains("RejectedQuality") || error.contains("Quality rejection") {
        "rejected_quality"
    } else {
        failure_class_for(taxonomy)
    }
}

/// Typed category of a structured failure detail persisted on `download_queue.failure_detail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureDetailKind {
    DeliveryVerification,
    DatabaseWrite,
    InternalError,
}

/// Structured, plain-language failure cause payload returned on queue items so
/// the UI can explain verification mismatches, database write failures, and
/// internal errors inline without parsing raw `error_message` strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureDetail {
    pub kind: FailureDetailKind,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

fn strip_verification_suffixes(raw: &str) -> &str {
    let mut text = raw.trim();
    for marker in [" (rejected file quarantined at ", " (tried "] {
        if let Some(idx) = text.find(marker) {
            text = text[..idx].trim();
        }
    }
    text
}

fn describe_verification_clause(clause: &str) -> Option<String> {
    let trimmed = strip_verification_suffixes(clause).trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("isrc mismatch") {
        Some("The track's recording code (ISRC) does not match your library entry.".to_string())
    } else if lower.starts_with("tag 'isrc' mismatch") {
        Some(
            "The recording code (ISRC) embedded in the file does not match the provider's track."
                .to_string(),
        )
    } else if lower.starts_with("duration out of tolerance") {
        if let Some(rest) = trimmed.strip_prefix("duration out of tolerance:") {
            let core = rest.split('(').next().unwrap_or(rest).trim();
            if let Some((phys, catalog)) = core.split_once(" vs ") {
                let phys = phys.trim().strip_prefix("physical ").unwrap_or(phys.trim());
                let catalog = catalog
                    .trim()
                    .strip_prefix("catalog ")
                    .unwrap_or(catalog.trim());
                if !phys.is_empty() && !catalog.is_empty() {
                    return Some(format!(
                        "Track duration mismatch (downloaded {phys} vs expected {catalog})."
                    ));
                }
            }
        }
        Some("The file length does not match the expected track duration.".to_string())
    } else if lower.starts_with("tag 'title' mismatch") || lower.contains("title mismatch") {
        Some("The title tag on the file does not match the track in your library.".to_string())
    } else if lower.starts_with("tag 'artist' mismatch") || lower.contains("artist mismatch") {
        Some("The artist tag on the file does not match the track in your library.".to_string())
    } else if lower.starts_with("tag 'album' mismatch") || lower.contains("album mismatch") {
        Some("The album tag on the file does not match the expected release.".to_string())
    } else if lower.starts_with("track number mismatch") {
        Some("The track number on the file does not match the expected album position.".to_string())
    } else if lower.starts_with("disc number mismatch") {
        Some("The disc number on the file does not match the expected album position.".to_string())
    } else if lower.starts_with("cover art missing or invalid") {
        Some("The downloaded file is missing valid embedded cover art.".to_string())
    } else if lower.starts_with("tags unreadable") {
        Some("The downloaded file's metadata tags could not be read.".to_string())
    } else if lower.starts_with("file is missing") {
        Some("The downloaded audio file was missing or empty on disk.".to_string())
    } else if lower.contains("already rejected by the delivery verification") {
        Some(
            "This provider track was already rejected by verification on an earlier attempt and was skipped."
                .to_string(),
        )
    } else if lower.contains("delivery verification task was cancelled") {
        Some("Delivery verification was cancelled before it finished.".to_string())
    } else {
        Some(
            "The delivered file did not match the expected track metadata or audio checks."
                .to_string(),
        )
    }
}

/// Builds a typed, plain-language [`FailureDetail`] for failure classes whose
/// specific cause would otherwise be buried inside raw technical error text.
pub fn failure_detail_for(failure_class: &str, error: &str) -> Option<FailureDetail> {
    match failure_class {
        "delivery_verification_failed" => {
            let body = error
                .trim()
                .strip_prefix("DeliveryVerificationFailed:")
                .unwrap_or(error)
                .trim();
            let body = body
                .strip_prefix(crate::download::delivery_review::EDITION_VARIANT_PREFIX)
                .or_else(|| {
                    body.strip_prefix(crate::download::delivery_review::NEEDS_REVIEW_PREFIX)
                })
                .unwrap_or(body);
            let body = strip_verification_suffixes(body);

            let mut reasons = Vec::new();
            for clause in body.split(';') {
                if let Some(reason) = describe_verification_clause(clause) {
                    if !reasons.contains(&reason) {
                        reasons.push(reason);
                    }
                }
            }

            if reasons.len() == 1 {
                Some(FailureDetail {
                    kind: FailureDetailKind::DeliveryVerification,
                    summary: reasons.remove(0),
                    reasons: Vec::new(),
                })
            } else if reasons.len() > 1 {
                Some(FailureDetail {
                    kind: FailureDetailKind::DeliveryVerification,
                    summary: "The downloaded file failed multiple verification checks.".to_string(),
                    reasons,
                })
            } else {
                Some(FailureDetail {
                    kind: FailureDetailKind::DeliveryVerification,
                    summary: "The downloaded file did not match the expected track, so it was not added to the library.".to_string(),
                    reasons: Vec::new(),
                })
            }
        }
        "database_failed" => {
            let lower = error.to_ascii_lowercase();
            let summary = if lower.contains("sqlite_full")
                || lower.contains("database or disk is full")
                || lower.contains("no space left")
            {
                "Syncify could not save this download to the library database because the disk is full."
            } else if lower.contains("sqlite_readonly")
                || lower.contains("readonly")
                || lower.contains("read-only")
            {
                "Syncify could not save this download because the library database is read-only."
            } else if lower.contains("sqlite_busy")
                || lower.contains("sqlite_locked")
                || lower.contains("database is locked")
            {
                "Syncify could not save this download because the library database was busy."
            } else if lower.contains("sqlite_corrupt")
                || lower.contains("malformed")
                || lower.contains("disk i/o error")
            {
                "Syncify could not save this download because the library database reported a storage error."
            } else if lower.contains("constraint")
                || lower.contains("unique")
                || lower.contains("foreign key")
            {
                "Syncify could not save this download because the library entry conflicted with existing data."
            } else {
                "The audio file finished downloading, but Syncify could not record it in the library database."
            };
            Some(FailureDetail {
                kind: FailureDetailKind::DatabaseWrite,
                summary: summary.to_string(),
                reasons: Vec::new(),
            })
        }
        "internal_error" => Some(FailureDetail {
            kind: FailureDetailKind::InternalError,
            summary: "The download worker stopped unexpectedly while processing this track."
                .to_string(),
            reasons: Vec::new(),
        }),
        _ => None,
    }
}

fn serialized_failure_detail(failure_class: &str, error: &str) -> Option<String> {
    failure_detail_for(failure_class, error).and_then(|detail| serde_json::to_string(&detail).ok())
}

/// Un fallo permanente por falta de cuenta (`RequiresAuth`, clase
/// `auth_invalid`) es un estado esperado de la cuenta, no un fallo de la app:
/// la fila queda `failed` con su motivo y el log lo cuenta como WARN. Las
/// pruebas e2e tratan cualquier ERROR del log como defecto (#843).
fn is_expected_account_state_failure(error: &str, taxonomy: &ErrorTaxonomy) -> bool {
    permanent_failure_class_for(error, taxonomy) == "auth_invalid"
}

/// #939 (punto 1): candidatos que una fila puede probar cuando el gate de
/// entrega rechaza el fichero: el primero y hasta dos más. Cada intento baja
/// el fichero completo, así que el límite acota el coste de una pista que no
/// tiene ninguna copia buena.
const MAX_DELIVERY_CANDIDATES: usize = 3;

/// #939: rechazo del gate de entrega que deja la fila a la espera de otro
/// candidato. Guarda el error y la ruta tal como se habrían persistido.
#[derive(Debug, Clone)]
struct GateRejection {
    error: String,
    route: AttemptedRoute,
    /// #939 (punto 3): la entrega rechazada era otra edición y quedó en
    /// cuarentena; si ningún candidato pasa el gate, va a Reviews.
    review: Option<Box<crate::download::delivery_review::HeldReview>>,
}

/// #939: un rechazo de `verify_then_complete` con lo que Reviews necesita
/// cuando el veredicto es una duda y el fichero quedó en cuarentena.
#[derive(Debug)]
struct GateFailure {
    reason: String,
    review: Option<Box<crate::download::delivery_review::HeldReview>>,
}

/// #939: memoria de una fila entre candidatos. Los ítems rechazados se
/// excluyen del plan (`exclusions`, por id de servicio) y de la búsqueda en
/// catálogo (`rejected`, por nombre de servicio e ítem).
#[derive(Debug, Default)]
struct DeliveryRetry {
    exclusions: crate::download::ResolutionExclusions,
    rejected: Vec<(String, String)>,
    /// Intentos rechazados: un intento puede excluir dos ítems (el pedido y el
    /// reemplazo que el adaptador bajó en su lugar), así que no es `rejected`.
    tried: usize,
    last: Option<GateRejection>,
    /// La primera entrega dudosa de la fila (la del plan, la más cercana a lo
    /// pedido), por si al final no queda otra.
    held_review: Option<Box<crate::download::delivery_review::HeldReview>>,
}

impl DeliveryRetry {
    fn was_rejected(&self, service: &str, item: &str) -> bool {
        self.rejected
            .iter()
            .any(|(s, i)| s.eq_ignore_ascii_case(service) && i == item)
    }

    /// ¿Queda presupuesto para otro candidato después del intento en curso?
    fn can_try_another(&self) -> bool {
        self.tried + 1 < MAX_DELIVERY_CANDIDATES
    }

    #[cfg(test)]
    fn record(
        &mut self,
        service_id: Option<i64>,
        service: String,
        item: String,
        rejection: GateRejection,
    ) {
        self.record_attempt(vec![(service_id, service, item)], rejection);
    }

    /// Un intento rechazado y los ítems que deja excluidos (servicio, nombre de
    /// servicio, ítem).
    fn record_attempt(
        &mut self,
        items: Vec<(Option<i64>, String, String)>,
        rejection: GateRejection,
    ) {
        for (service_id, service, item) in items {
            if let Some(service_id) = service_id {
                let identity = (service_id, item.clone());
                if !self.exclusions.excluded_identities.contains(&identity) {
                    self.exclusions.excluded_identities.push(identity);
                }
            }
            if !self.was_rejected(&service, &item) {
                self.rejected.push((service, item));
            }
        }
        self.tried += 1;
        if self.held_review.is_none() {
            self.held_review = rejection.review.clone();
        }
        self.last = Some(rejection);
    }
}

/// #939: los ítems que excluye un rechazo del gate. El entregado (lo que el
/// adaptador bajó de verdad) y, si es otro, el pedido por el enrutado: un ítem
/// fijado que el adaptador sustituyó volvería a resolver al mismo reemplazo.
/// Sin ítem entregado conocido manda el enrutado, como antes.
fn rejected_items(
    service: Option<&str>,
    routed_item: Option<&str>,
    delivered_item: Option<&str>,
) -> Vec<(String, String)> {
    let Some(service) = service.filter(|s| !s.trim().is_empty()) else {
        return Vec::new();
    };
    let mut items: Vec<(String, String)> = Vec::new();
    for item in [delivered_item, routed_item].into_iter().flatten() {
        let item = item.trim();
        if !item.is_empty() && !items.iter().any(|(_, known)| known == item) {
            items.push((service.to_string(), item.to_string()));
        }
    }
    items
}

/// Resultado de un intento de descarga de una fila.
#[derive(Debug)]
enum AttemptOutcome {
    /// La fila quedó resuelta (completa, fallida, omitida o reencolada).
    Finished,
    /// El gate rechazó la entrega y hay otro candidato que probar.
    NextCandidate {
        /// Ítems a excluir (nombre de servicio, ítem), el entregado primero.
        items: Vec<(String, String)>,
        rejection: GateRejection,
    },
}

/// #939: ¿un veredicto del gate de entrega justifica probar otro candidato?
/// Sí para lo que dice que ESE fichero no es la pista pedida (duración, ISRC,
/// tags) o que no se puede confirmar (revisión por identidad): otra edición u
/// otro servicio pueden traer la correcta, y si ninguno la trae la entrega
/// dudosa va a Reviews. No para el rechazo de calidad estricta (tiene su propia
/// evidencia de cuenta), ni para una verificación que no llegó a correr.
fn gate_rejection_tries_next_candidate(reason: &str) -> bool {
    !reason.contains("RejectedQuality")
        && !reason.contains("delivery verification task was cancelled")
}

/// #939: el error final de una fila que probó varios candidatos dice cuántos.
fn with_candidates_tried(error: &str, tried: usize, none_left: bool) -> String {
    let noun = if tried == 1 {
        "candidate"
    } else {
        "candidates"
    };
    match (tried, none_left) {
        (0 | 1, false) => error.to_string(),
        (_, false) => format!("{error} [{tried} {noun} tried]"),
        (_, true) => format!("{error} [{tried} {noun} tried; no other candidate left]"),
    }
}

/// Id de `services` para un nombre de servicio, sin distinguir mayúsculas.
async fn service_id_by_name(db: &SqlitePool, service: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = LOWER(?) LIMIT 1")
        .bind(service)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(service, %error, "[939] Could not read the service id");
            None
        })
}

/// `Instant` del veredicto a la fecha UTC que SQLite compara con `datetime('now')`.
fn sqlite_utc_timestamp(at: std::time::Instant) -> String {
    let delay = at.saturating_duration_since(std::time::Instant::now());
    let when = std::time::SystemTime::now() + delay;
    let dt: chrono::DateTime<chrono::Utc> = when.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// #871: ¿ya rechazó el gate de entrega este mismo ítem del proveedor para esta
/// pista en las últimas 24 h, en otra fila de la cola? Descargar el fichero
/// completo otra vez daría el mismo veredicto. La fila misma queda fuera: un
/// reintento manual (que limpia su error) vuelve a intentarlo, y solo cuentan
/// las filas que siguen `failed` con un veredicto real del gate (no las que
/// solo remiten a otro rechazo). Un fallo de lectura no bloquea la descarga.
async fn delivery_already_rejected_for_item(
    db: &SqlitePool,
    queue_id: i64,
    track_id: i64,
    service: &str,
    service_track_id: &str,
) -> bool {
    let found: Result<Option<i64>, sqlx::Error> = sqlx::query_scalar(
        "SELECT id FROM download_queue \
         WHERE track_id = ? AND id != ? AND status = 'failed' \
           AND error_message LIKE 'DeliveryVerificationFailed:%' \
           AND error_message NOT LIKE '%not downloaded again%' \
           AND LOWER(effective_service) = LOWER(?) AND effective_service_track_id = ? \
           AND started_at >= datetime('now', '-1 day') \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(track_id)
    .bind(queue_id)
    .bind(service)
    .bind(service_track_id)
    .fetch_optional(db)
    .await;
    match found {
        Ok(row) => row.is_some(),
        Err(error) => {
            tracing::warn!(
                queue_id,
                track_id,
                %error,
                "[Worker] Could not read earlier delivery rejections; downloading anyway"
            );
            false
        }
    }
}

/// Punto 3: ¿procede intentar una resolución viva por ISRC cuando el resolver
/// no encontró ninguna fuente descargable?
///
/// Solo cuando el fallo ES "sin fuente" (cualquier otro error del resolver no
/// se disfraza de ello), hay con qué buscar (ISRC o metadatos) y la fila permite sustituir de
/// proveedor. Con `allow_fallback=false` una fuente recién insertada de otro
/// servicio no podría usarse igualmente, así que la búsqueda viva sería trabajo
/// regalado y el fallo debe seguir siendo inmediato.
fn should_live_resolve_missing_source(
    error: &crate::download::ResolutionError,
    searchable: bool,
    allow_fallback: bool,
    smart_studio: bool,
) -> bool {
    searchable
        && (allow_fallback || smart_studio)
        && matches!(
            error,
            crate::download::ResolutionError::NoDownloadableSource { .. }
                | crate::download::ResolutionError::NoProvider { .. }
                | crate::download::ResolutionError::NoUsableAccount { .. }
        )
}

/// D16: ¿exige el gate D05 una portada válida en esta entrega?
///
/// `embed_artwork` manda siempre: apagado, no se pidió APIC y no se exige.
/// Encendido, FLAC/M4A conservan su gate de portada de siempre; MP3 solo la
/// exige cuando el adaptador aportó `cover_url`, porque sin URL el hook no
/// tiene nada que descargar y exigirla rechazaría una entrega correcta.
fn require_cover_art(embed_artwork: bool, is_mp3: bool, cover_expected: bool) -> bool {
    embed_artwork && (!is_mp3 || cover_expected)
}

/// D16: ¿el adaptador aportó una portada que el hook pueda descargar?
///
/// El hook solo pide la portada con una URL no vacía tras `trim`; el gate debe
/// exigirla exactamente en ese mismo caso. `Some("  ")` no es una portada
/// prometida: no se descarga y, en MP3, no se exige.
fn has_cover_url(cover_url: Option<&str>) -> bool {
    cover_url.is_some_and(|url| !url.trim().is_empty())
}

/// Punto 3: busca una fuente en los catálogos conectados con el core
/// verificado del preflight (S197/#739: prioridad configurada, ISRC y luego
/// metadatos, puerta de identidad obligatoria) y, si la consigue, recalcula el
/// plan UNA vez.
///
/// `None` — sin inventar fuente — cuando no hay coincidencia verificada o no se
/// pudo persistir. `Some(Err(..))` sí encontró una fuente, pero el plan
/// recalculado no la pudo enrutar: el error nuevo es el que debe ver la cola,
/// no el fallo original de «solo catálogo» (#545).
async fn resolve_plan_with_catalog_source(
    db: &SqlitePool,
    track_id: i64,
    meta: &TrackMeta,
    intent: &crate::download::DownloadIntent,
    exclusions: &crate::download::ResolutionExclusions,
    rejected: &[(String, String)],
) -> Option<Result<crate::download::DownloadPlan, crate::download::ResolutionError>> {
    let expected = crate::download::identity::IdentityCandidate::new(
        meta.title.clone().unwrap_or_default(),
        meta.artist_name.clone().unwrap_or_default(),
        meta.duration_ms.unwrap_or(0),
    )
    .with_release(meta.album_name.clone(), meta.track_number);
    // #939: los ítems que el gate ya rechazó no vuelven a salir de la búsqueda.
    let hit = crate::commands::queue::resolve_catalog_source_skipping(
        db,
        track_id,
        meta.isrc.as_deref(),
        &expected,
        None,
        rejected,
    )
    .await?;

    let mut intent = intent.clone();
    if hit.borrowed {
        intent.locked_track_source_id = crate::download::resolve_locked_track_source_id(
            db,
            track_id,
            Some(&hit.service_name),
            Some(&hit.service_track_id),
        )
        .await;
    }
    let service = hit.service_name;

    match crate::download::resolve_download_plan(db, &intent, exclusions).await {
        Ok(plan) => {
            tracing::info!(
                track_id,
                service = %service,
                "[WF-RES-01] Catalogue source found; download plan re-resolved"
            );
            Some(Ok(plan))
        }
        Err(e) => {
            tracing::warn!(
                track_id,
                service = %service,
                plan_error = ?e,
                "[WF-RES-01] Catalogue source found but the plan still has no candidate"
            );
            Some(Err(e))
        }
    }
}

/// El servicio del que depende una fila (`download_queue dq`): sin fallback,
/// el destino de su job manda sobre el de la fuente.
const USABLE_SERVICE: &str = "CASE WHEN IFNULL(dq.allow_fallback, 0) = 0 THEN COALESCE( \
    (SELECT NULLIF(TRIM(uj.destination_service), '') FROM download_jobs uj WHERE uj.id = dq.job_id), \
    dq.service_name) ELSE dq.service_name END";

/// `exclusions` más las cuentas de los servicios desconectados, para que el
/// resolver no los proponga.
async fn exclude_services(
    db: &SqlitePool,
    exclusions: &crate::download::ResolutionExclusions,
    track_id: i64,
    services: &[String],
) -> crate::download::ResolutionExclusions {
    let mut excluded = exclusions.clone();
    for service in services {
        let accounts: Result<Vec<(i64, i64)>, sqlx::Error> = sqlx::query_as(
            "SELECT s.id, a.id FROM accounts a JOIN services s ON s.id = a.service_id \
             WHERE LOWER(s.name) = LOWER(?)",
        )
        .bind(service)
        .fetch_all(db)
        .await;
        match accounts {
            Ok(accounts) => excluded.excluded_accounts.extend(
                accounts
                    .into_iter()
                    .map(|(service_id, account_id)| (track_id, service_id, account_id)),
            ),
            Err(error) => {
                tracing::warn!(%error, service, "Could not exclude a disconnected service")
            }
        }
    }
    excluded
}

/// Motivo con el que una fila se omite por no tener destino utilizable. La
/// re-resolución viva manda: si encontró la pista en un servicio pero ninguna
/// cuenta lo enruta, ese motivo dice qué arreglar; si no, vale el del plan
/// original.
/// ¿La omisión se debe a la cuenta (desactivada, suscripción vencida)? Entonces
/// la fila queda `failed` y se puede reintentar al arreglar la cuenta; una pista
/// solo de catálogo sigue cancelada.
fn skip_is_account_blocked(
    initial: &crate::download::ResolutionError,
    live: Option<&crate::download::ResolutionError>,
) -> bool {
    matches!(
        live,
        Some(crate::download::ResolutionError::NoUsableAccount { .. })
    ) || matches!(
        initial,
        crate::download::ResolutionError::NoUsableAccount { .. }
    )
}

fn skipped_track_reason<'a>(
    initial: &'a crate::download::ResolutionError,
    live: Option<&'a crate::download::ResolutionError>,
) -> Option<&'a str> {
    if let Some(crate::download::ResolutionError::NoUsableAccount { reason, .. }) = live {
        return Some(reason);
    }
    match initial {
        crate::download::ResolutionError::NoProvider { reason }
        | crate::download::ResolutionError::NoUsableAccount { reason, .. } => Some(reason),
        _ => None,
    }
}

/// Metadata needed to create a download request
#[derive(Debug, FromRow)]
struct TrackMeta {
    title: Option<String>,
    isrc: Option<String>,
    duration_ms: Option<i64>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    total_tracks: Option<i32>,
    album_name: Option<String>,
    release_date: Option<String>,
    spotify_id: Option<String>,
    artist_name: Option<String>,
    album_artist: Option<String>,
    musicbrainz_id: Option<String>,
    acoustid_fingerprint: Option<String>,
}

/// Worker state shared across commands
#[derive(Clone)]
pub struct DownloadWorkerState {
    /// Whether the worker is paused
    paused: Arc<AtomicBool>,
    /// Whether the worker should stop completely
    stopped: Arc<AtomicBool>,
    /// Number of active downloads
    active_count: Arc<AtomicUsize>,
    /// Filas reclamadas y vivas en este proceso (claim → fin de la tarea).
    /// El barrido de timeout las excluye: una transferencia legítima de más de
    /// 1 h no se mata mientras sigue escribiendo (#649).
    active_queue_ids: Arc<std::sync::Mutex<std::collections::HashMap<i64, usize>>>,
    /// Maximum concurrent downloads
    max_concurrent: Arc<AtomicUsize>,
    /// Notify when unpaused
    unpause_notify: Arc<Notify>,
    /// Notify when a download slot becomes available or item is queued
    slot_available_notify: Arc<Notify>,
    /// Tokens de cancelación de los jobs reclamados (ADR-0022).
    cancellations: crate::download::CancellationRegistry,
    /// Q4: compartido con el worker; `get_queue` explica con él la espera (D-04).
    breaker: crate::download::breaker::ProviderBreaker,
}

impl Default for DownloadWorkerState {
    fn default() -> Self {
        Self {
            paused: Arc::new(AtomicBool::new(false)),
            stopped: Arc::new(AtomicBool::new(false)),
            active_count: Arc::new(AtomicUsize::new(0)),
            active_queue_ids: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            max_concurrent: Arc::new(AtomicUsize::new(2)),
            unpause_notify: Arc::new(Notify::new()),
            slot_available_notify: Arc::new(Notify::new()),
            cancellations: crate::download::CancellationRegistry::new(),
            breaker: Default::default(),
        }
    }
}

impl DownloadWorkerState {
    pub fn new(max_concurrent: usize) -> Self {
        let state = Self::default();
        state.max_concurrent.store(max_concurrent, Ordering::SeqCst);
        state
    }

    /// Proveedores que el claim está saltando ahora mismo.
    pub fn open_providers(&self) -> Vec<String> {
        self.breaker.open_services(std::time::Instant::now())
    }

    /// Registro compartido con el comando de cancelación.
    pub fn cancellations(&self) -> &crate::download::CancellationRegistry {
        &self.cancellations
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.unpause_notify.notify_waiters();
        self.slot_available_notify.notify_waiters();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.unpause_notify.notify_waiters(); // Wake up waiting tasks
        self.slot_available_notify.notify_waiters();
    }

    pub fn active_downloads(&self) -> usize {
        self.active_count.load(Ordering::SeqCst)
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent.load(Ordering::SeqCst)
    }

    pub fn set_max_concurrent(&self, max: usize) {
        self.max_concurrent.store(max, Ordering::SeqCst);
        self.slot_available_notify.notify_waiters();
    }

    pub fn notify_available(&self) {
        self.slot_available_notify.notify_waiters();
    }

    pub async fn wait_if_paused(&self) {
        while self.is_paused() && !self.is_stopped() {
            self.unpause_notify.notified().await;
        }
    }

    pub fn increment_active(&self) {
        self.active_count.fetch_add(1, Ordering::SeqCst);
    }

    /// Registra una fila reclamada por este proceso como descarga viva.
    pub fn mark_queue_active(&self, queue_id: i64) {
        *self
            .active_queue_ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(queue_id)
            .or_insert(0) += 1;
    }

    /// La descarga de esta fila ya terminó (con éxito, fallo o cancelación).
    /// Una fila puede tener varios guards vivos tras un reclaim: el id sale del
    /// registro solo cuando cae el último.
    pub fn unmark_queue_active(&self, queue_id: i64) {
        let mut live = self
            .active_queue_ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(count) = live.get_mut(&queue_id) {
            *count -= 1;
            if *count == 0 {
                live.remove(&queue_id);
            }
        }
    }

    /// Snapshot de las filas vivas; lo consulta el barrido de timeout.
    pub fn active_queue_ids(&self) -> HashSet<i64> {
        self.active_queue_ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .keys()
            .copied()
            .collect()
    }

    pub fn decrement_active(&self) {
        // Saturating decrement via CAS: `fetch_update` is deprecated on the
        // newest stable (renamed `try_update`, absent on 1.98), so keep the
        // portable form that compiles across the toolchains CI and local use.
        let mut current = self.active_count.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_sub(1);
            match self.active_count.compare_exchange(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
        self.slot_available_notify.notify_waiters();
    }
}

/// RAII guard to ensure active download count is always decremented upon completion or error
///
/// También registra la fila como viva de este proceso: mientras el guard exista,
/// el barrido de timeout no puede marcarla `failed` (#649).
pub struct ActiveDownloadGuard(DownloadWorkerState, i64);

impl ActiveDownloadGuard {
    pub fn new(state: DownloadWorkerState, queue_id: i64) -> Self {
        state.mark_queue_active(queue_id);
        state.increment_active();
        Self(state, queue_id)
    }
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        self.0.unmark_queue_active(self.1);
        self.0.decrement_active();
    }
}

/// Progress event for download worker
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgressEvent {
    pub queue_id: i64,
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub status: String, // "started", "downloading", "complete", "failed"
    pub progress_percent: f64,
    pub message: Option<String>,
    #[serde(default)]
    pub bytes_downloaded: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub percent: Option<f64>,
    #[serde(default)]
    pub instant_kbps: f64,
    #[serde(default)]
    pub average_kbps: f64,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub terminal: bool,
    #[serde(default)]
    pub phase_timings: Option<crate::download::progress::DownloadPhaseTimings>,
}

/// The background download worker
/// Ruta que se intentó para un ítem de la cola (#664): sobrevive al fallo en la
/// fila, no solo en los logs. `None` significa «no se sabe» y conserva lo que
/// la fila ya tuviera.
#[derive(Debug, Clone, Default)]
pub struct AttemptedRoute {
    pub effective_service: Option<String>,
    pub effective_service_track_id: Option<String>,
    pub match_method: Option<String>,
    pub release_id: Option<String>,
    pub release_title: Option<String>,
}

impl AttemptedRoute {
    fn from_result(res: &crate::download::DownloadResult) -> Self {
        Self {
            effective_service: res.effective_service.clone(),
            effective_service_track_id: res.effective_service_track_id.clone(),
            match_method: res.match_method.clone(),
            release_id: res.item_release_id.clone(),
            release_title: res.item_release_id.as_ref().map(|_| res.album.clone()),
        }
    }
}

#[derive(Clone)]
pub struct DownloadWorker {
    db: SqlitePool,
    state: DownloadWorkerState,
    app_handle: Option<tauri::AppHandle>,
    storage_stats_cache: Option<crate::commands::storage::StorageStatsCache>,
    breaker: crate::download::breaker::ProviderBreaker,
    /// #891: solo lo lleva el clon que procesa un intento de descarga.
    previous: Option<Arc<crate::download::previous_delivery::PreviousDelivery>>,
    /// ADR-0030: las letras de la pista antes del intento; como `previous`.
    previous_lyrics: Arc<crate::services::lyrics_timing::PreviousTiming>,
    manifests: crate::services::manifest_writer::ManifestTurns,
}

/// #609: qué pasó al promocionar una entrega verificada. El bloqueo de SQLite
/// puede devolver la fila a la cola; en ese caso no hay entrega registrada y el
/// llamador no debe confirmar el journal como «download complete» ni ejecutar
/// la continuación de éxito.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionOutcome {
    /// La fila quedó `complete` (o una carrera previa la resolvió por otra
    /// vía): el llamador conserva su camino de éxito.
    Completed,
    /// El UPDATE de completado chocó con el bloqueo y la fila volvió a la cola,
    /// con el mensaje de usuario aplicado.
    Requeued(&'static str),
    /// El fichero llegó, pero la base de datos no aceptó el completado. La fila
    /// quedó `failed` con este mensaje (#660).
    Unrecorded(String),
}

pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| message.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown cause".to_string())
}

impl DownloadWorker {
    pub fn new(db: SqlitePool, state: DownloadWorkerState) -> Self {
        let breaker = state.breaker.clone();
        Self {
            db,
            state,
            app_handle: None,
            storage_stats_cache: None,
            breaker,
            previous: None,
            previous_lyrics: Default::default(),
            manifests: Default::default(),
        }
    }

    pub fn with_storage_stats_cache(
        mut self,
        cache: crate::commands::storage::StorageStatsCache,
    ) -> Self {
        self.storage_stats_cache = Some(cache);
        self
    }

    fn invalidate_storage_stats_cache(&self) {
        if let Some(cache) = &self.storage_stats_cache {
            cache.invalidate_all();
        } else if let Some(handle) = &self.app_handle {
            if let Some(app_state) = handle.try_state::<crate::AppState>() {
                app_state.storage_stats_cache.invalidate_all();
            }
        }
    }

    pub fn with_app_handle(mut self, handle: tauri::AppHandle) -> Self {
        self.app_handle = Some(handle.clone());
        let handle_clone = handle.clone();
        crate::download::progress::PROGRESS_TRACKER.set_emitter(move |prog| {
            let q_id = prog.item_id.parse::<i64>().unwrap_or(0);
            let status_str = match prog.status {
                crate::download::progress::DownloadStatus::Queued => "queued",
                crate::download::progress::DownloadStatus::Searching => "searching",
                crate::download::progress::DownloadStatus::Downloading => "downloading",
                crate::download::progress::DownloadStatus::Finalizing => "finalizing",
                crate::download::progress::DownloadStatus::Complete => "complete",
                crate::download::progress::DownloadStatus::Failed => "failed",
                crate::download::progress::DownloadStatus::Cancelled => "cancelled",
            };

            let evt = DownloadProgressEvent {
                queue_id: q_id,
                track_id: 0,
                title: String::new(),
                artist: String::new(),
                status: status_str.to_string(),
                progress_percent: prog.percent.unwrap_or(0.0) as f64,
                message: prog.message.clone(),
                bytes_downloaded: prog.bytes_downloaded,
                total_bytes: prog.total_bytes,
                percent: prog.percent.map(|p| p as f64),
                instant_kbps: prog.instant_kbps,
                average_kbps: prog.average_kbps,
                phase: prog.phase.clone(),
                terminal: prog.terminal,
                phase_timings: None,
            };

            let _ = handle_clone.emit("syncify:download_progress", &evt);
            let is_term = prog.terminal || status_str == "complete" || status_str == "failed";
            let norm_status = if is_term && status_str != "complete" && status_str != "cancelled" {
                "failed"
            } else {
                status_str
            };

            let _ = handle_clone.emit(
                "syncify:progress",
                serde_json::json!({
                    "item_id": prog.item_id.clone(),
                    "queue_id": q_id,
                    "status": norm_status,
                    "pipeline_status": status_str,
                    "progress_percent": prog.percent.unwrap_or(0.0) as f64,
                    "bytes_downloaded": prog.bytes_downloaded,
                    "total_bytes": prog.total_bytes,
                    "percent": prog.percent.map(|p| p as f64),
                    "instant_kbps": prog.instant_kbps,
                    "average_kbps": prog.average_kbps,
                    "phase": prog.phase.clone(),
                    "message": prog.message.clone(),
                    "terminal": is_term,
                }),
            );
        });
        self
    }

    /// Emit a download progress event to the frontend
    /// Evento terminal y aviso de un fallo que no viene del proveedor (#660).
    async fn emit_failure(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
        message: &str,
    ) {
        self.emit_progress(DownloadProgressEvent {
            queue_id,
            track_id,
            title: title.to_string(),
            artist: artist.to_string(),
            status: "failed".to_string(),
            progress_percent: 0.0,
            message: Some(message.to_string()),
            bytes_downloaded: 0,
            total_bytes: None,
            percent: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "failed".to_string(),
            terminal: true,
            phase_timings: None,
        });
        let Some(handle) = &self.app_handle else {
            return;
        };
        if !crate::tray::notification_category_enabled(&self.db, "download", true).await {
            return;
        }
        let notification = crate::commands::AppNotification::new(
            crate::commands::NotificationKind::Error,
            "Download Failed",
            format!("{artist} - {title}: {message}"),
            crate::commands::NotificationCategory::Download,
            Some(serde_json::json!({
                "queue_id": queue_id,
                "track_id": track_id,
                "status": "failed",
                "error": message,
            })),
        );
        let _ = crate::commands::emit_app_notification(handle, &notification);
    }

    fn emit_progress(&self, event: DownloadProgressEvent) {
        if let Some(handle) = &self.app_handle {
            let _ = handle.emit("syncify:download_progress", &event);

            let is_terminal = event.terminal
                || event.status == "complete"
                || event.status == "failed"
                || event.status == "requires_auth"
                || event.status == "rejected_quality"
                || event.status == "not_found"
                || event.status == "cancelled";

            let normalized_status =
                if is_terminal && event.status != "complete" && event.status != "cancelled" {
                    "failed"
                } else {
                    &event.status
                };

            let _ = handle.emit(
                "syncify:progress",
                serde_json::json!({
                    "item_id": event.queue_id.to_string(),
                    "queue_id": event.queue_id,
                    "track_id": event.track_id,
                    "title": event.title,
                    "artist": event.artist,
                    "status": normalized_status,
                    "pipeline_status": event.status,
                    "progress_percent": event.percent.unwrap_or(event.progress_percent),
                    "bytes_downloaded": event.bytes_downloaded,
                    "total_bytes": event.total_bytes,
                    "percent": event.percent,
                    "instant_kbps": event.instant_kbps,
                    "average_kbps": event.average_kbps,
                    "phase": event.phase,
                    "message": event.message,
                    "terminal": is_terminal,
                    "phase_timings": event.phase_timings,
                }),
            );
        }
    }

    /// Atomically claim the next claimable item to downloading state.
    ///
    /// Claimable = `queued` sin espera (o con la espera vencida) o `failed` con
    /// un `next_attempt_at` vencido (reintento automático programado). La misma
    /// condición se aplica al UPDATE para que una cancelación entre el SELECT y
    /// el claim gane la carrera.
    ///
    /// Q4: los proveedores con el circuito abierto (`ProviderBreaker`) no se
    /// reclaman; el resto de la cola sigue avanzando mientras el proveedor
    /// caído descansa. El breaker solo modula el ritmo: la fila abierta
    /// conserva su propio `next_attempt_at`.
    ///
    /// #448 (ADR-0007 decisiones 4 y 12): un servicio cuyas cuentas habilitadas
    /// son TODAS de credencial inválida tampoco se reclama — el 401/403 marca
    /// la cuenta y pausa sus descargas sin quemar un intento por fila; la
    /// reautenticación limpia la marca y el claim vuelve a abrir solo. Solo
    /// pausa cuando HAY cuentas habilitadas y ninguna válida: un servicio sin
    /// filas de cuenta (flujo sin accounts) se reclama como antes.
    ///
    /// #891: tampoco se reclama una pista que ya se está descargando en otra
    /// fila; las dos escribirían el mismo fichero a la vez.
    pub async fn claim_next_item(&self) -> Option<(i64, i64, String, String)> {
        let mut open = self.breaker.open_services(std::time::Instant::now());
        // Ni lo que se está comprobando ni lo que está en pausa se reclama.
        open.extend(crate::services::session_verdict::held_services());
        open.extend(crate::services::session_verdict::paused_services());
        // Una fila en espera sale cuando vuelve cualquiera de sus servicios.
        let stopped = crate::services::session_verdict::stopped_services(&self.db).await;
        let released = ["qobuz", "tidal"]
            .into_iter()
            .filter(|service| !stopped.iter().any(|s| s == service))
            .map(|service| {
                format!("instr(',' || substr(dq.failure_class, 19) || ',', ',{service},') > 0")
            })
            .collect::<Vec<_>>();
        let released = if released.is_empty() {
            "0".to_string()
        } else {
            released.join(" OR ")
        };
        let exclusion = if open.is_empty() {
            String::new()
        } else {
            let placeholders = std::iter::repeat("?")
                .take(open.len())
                .collect::<Vec<_>>()
                .join(", ");
            format!(r#" AND LOWER(COALESCE({USABLE_SERVICE}, '')) NOT IN ({placeholders})"#)
        };
        // Con `allow_fallback` la fila puede salir por otro servicio: se
        // reclama y, si ninguno la puede servir, queda marcada a la espera
        // (`waiting_reconnect:<servicios>`) hasta que uno vuelva.
        // Con una cuenta bloqueada por el proveedor la cola de ese servicio
        // se para entera: ni otra cuenta ni el otro servicio.
        let auth_paused = format!(
            r#"
            AND NOT EXISTS (
                SELECT 1 FROM accounts ba
                JOIN services bs ON bs.id = ba.service_id
                WHERE LOWER(bs.name) = LOWER(dq.service_name)
                  AND ba.state = 'enabled'
                  AND ba.invalid_reason = 'account_blocked'
            )
            AND NOT (
                IFNULL(dq.allow_fallback, 0) = 0
                AND EXISTS (
                    SELECT 1 FROM accounts pa
                    JOIN services ps ON ps.id = pa.service_id
                    WHERE LOWER(ps.name) = LOWER({USABLE_SERVICE})
                      AND pa.state = 'enabled'
                )
                AND NOT EXISTS (
                    SELECT 1 FROM accounts va
                    JOIN services vs ON vs.id = va.service_id
                    WHERE LOWER(vs.name) = LOWER({USABLE_SERVICE})
                      AND va.state = 'enabled'
                      AND IFNULL(va.credentials_invalid, 0) = 0
                )
            )"#
        );
        let sql = format!(
            r#"
            SELECT dq.id, dq.track_id,
                   COALESCE(dq.target_title, t.title) as title,
                   COALESCE(dq.target_artist, (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                    JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id)) as artist
            FROM download_queue dq
            LEFT JOIN tracks t ON t.id = dq.track_id
            WHERE (
                (dq.status = 'queued'
                 AND (dq.next_attempt_at IS NULL OR dq.next_attempt_at <= datetime('now')))
                OR (dq.status = 'failed'
                    AND dq.next_attempt_at IS NOT NULL
                    AND dq.next_attempt_at <= datetime('now'))
            )
            AND NOT EXISTS (
                SELECT 1 FROM download_queue live
                WHERE live.track_id = dq.track_id AND live.status = 'downloading'
            )
            {exclusion}{auth_paused}
            AND (COALESCE(dq.failure_class, '') NOT LIKE 'waiting_reconnect:%' OR {released})
            ORDER BY dq.priority DESC, dq.position ASC, dq.created_at ASC
            LIMIT 1
            "#
        );
        let mut query = sqlx::query_as::<_, (i64, i64, Option<String>, Option<String>)>(&sql);
        for service in &open {
            query = query.bind(service);
        }
        let item = query.fetch_optional(&self.db).await.ok()?;

        if let Some((qid, tid, title, artist)) = item {
            let res = sqlx::query(
                "UPDATE download_queue SET status = 'downloading', started_at = CURRENT_TIMESTAMP, \
                 error_message = CASE WHEN failure_class LIKE 'waiting_reconnect:%' THEN NULL ELSE error_message END, \
                 last_error = CASE WHEN failure_class LIKE 'waiting_reconnect:%' THEN NULL ELSE last_error END, \
                 failure_class = CASE WHEN failure_class LIKE 'waiting_reconnect:%' THEN NULL ELSE failure_class END \
                 WHERE id = ? AND (status = 'queued' OR status = 'failed')"
            )
            .bind(qid)
            .execute(&self.db)
            .await;

            if let Ok(r) = res {
                if r.rows_affected() > 0 {
                    return Some((
                        qid,
                        tid,
                        title.unwrap_or_default(),
                        artist.unwrap_or_default(),
                    ));
                }
            }
        }
        None
    }

    /// Mark item as downloading.
    ///
    /// El claim ya escribe `downloading`; este UPDATE condicionado a `queued`
    /// solo actúa si alguien llama al worker con un id aún encolado, y nunca
    /// pisa una fila cancelada.
    pub async fn mark_downloading(&self, queue_id: i64) {
        if let Err(e) = sqlx::query(
            "UPDATE download_queue SET status = 'downloading', started_at = CURRENT_TIMESTAMP WHERE id = ? AND status = 'queued'"
        )
        .bind(queue_id)
        .execute(&self.db)
        .await
        {
            tracing::error!("Failed to mark queue item {} as downloading: {}", queue_id, e);
        }
    }

    /// D05 (#117): gate de verificación de entrega antes de `complete`.
    ///
    /// Combina la verificación física del fichero (duración dentro de
    /// tolerancia frente al catálogo, tags releídos, portada válida cuando se
    /// pidió incrustarla) con la política de calidad estricta: una decisión
    /// `RejectedQuality` de la política compartida, o una entrega física por
    /// debajo de lo pedido bajo la política estricta, rechaza la entrega.
    ///
    /// Un `Err(motivo)` NO marca `complete` y NO escribe el ledger de
    /// `downloads`: el llamador persiste el fallo de verificación en la fila.
    /// La inspección es IO síncrona y corre en el pool de blocking (S222).
    /// Público como seam de prueba: los tests de verificación de entrega lo
    /// ejercitan sin red, igual que el registro de proveedores.
    pub async fn verify_delivery_before_complete(
        &self,
        queue_id: i64,
        res: &crate::download::DownloadResult,
        expected: crate::download::verification::ExpectedDelivery,
        require_cover: bool,
        strict_quality: bool,
        trimmed_silence_secs: f64,
    ) -> Result<crate::download::verification::VerifiedDelivery, String> {
        let file_path = std::path::PathBuf::from(&res.file_path);
        // #627: el gate contrasta la grabación con lo que el adaptador recibió
        // del ítem de la API (ISRC y release), no solo con la fila del catálogo.
        // #664: `res.isrc` puede venir de la petición; no sirve de evidencia.
        let delivered_item = crate::download::verification::DeliveredItemEvidence {
            isrc: res.item_isrc.clone(),
            album: Some(res.album.trim().to_string()).filter(|album| !album.is_empty()),
            release_kind: res.item_release_kind,
            duration_secs: res.item_duration_secs,
        };
        let gate = {
            let file_path = file_path.clone();
            let expected = expected.clone();
            let delivered_item = delivered_item.clone();
            let known_physical = res.physical_audio.clone();
            tokio::task::spawn_blocking(move || {
                crate::download::verification::verify_delivery_snapshot(
                    &file_path,
                    &expected,
                    Some(&delivered_item),
                    require_cover,
                    trimmed_silence_secs,
                    known_physical,
                )
            })
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("D05: verificación de entrega cancelada: {e}");
                Err(crate::download::verification::DeliveryFailure::Rejected(
                    vec!["delivery verification task was cancelled".to_string()],
                ))
            })
        };
        let gate = gate.map_err(|failure| match failure {
            // ED-04: una diferencia de identidad va a revisión con su
            // evidencia, no a un error genérico que se reintenta solo.
            crate::download::verification::DeliveryFailure::NeedsReview(evidence) => format!(
                "{}{}",
                crate::download::delivery_review::NEEDS_REVIEW_PREFIX,
                evidence.join("; ")
            ),
            // #939 (punto 3): otra edición de la misma grabación. Se rechaza
            // (el worker prueba otro candidato); el prefijo deja que, sin otro,
            // el fichero en cuarentena vaya a Reviews.
            crate::download::verification::DeliveryFailure::EditionVariant(failures) => format!(
                "{}{}",
                crate::download::delivery_review::EDITION_VARIANT_PREFIX,
                failures.join("; ")
            ),
            crate::download::verification::DeliveryFailure::Rejected(failures) => {
                failures.join("; ")
            }
        })?;

        // La calidad física entregada manda (issue #111: «la calidad entregada
        // manda sobre la anunciada»). Bajo política estricta, por debajo de lo
        // pedido la entrega se rechaza; con fallback permitido se completa y
        // `mark_complete` declara la caída.
        if let Some(qd) = &res.quality_decision {
            if qd.decision == syncify_core_domain::quality::QualityDecisionKind::RejectedQuality {
                return Err(qd.reason.clone().unwrap_or_else(|| qd.decision.to_string()));
            }
        }
        if strict_quality {
            // DLX-03: la calidad estricta consume la misma instantánea que el
            // gate de tags/duración; no hay segunda inspección física.
            // #338: sin evidencia física no se cae a valores anunciados.
            let Some(phys) = gate.physical.as_ref() else {
                return Err(format!(
                    "RejectedQuality: physical re-inspection failed for '{}'; \
                     strict quality policy does not trust declared values",
                    res.file_path
                ));
            };
            let (bd, sr, fmt) = (phys.bit_depth, phys.sample_rate, phys.format.clone());
            let physical_tier = syncify_core_domain::quality::classify_audio_tier(
                Some(bd),
                Some(sr),
                res.bitrate,
                Some(&fmt),
            );
            let stored_request = self.requested_quality_for_queue(queue_id).await;
            // #657: si un techo recortó la petición, la entrega se juzga contra
            // la calidad despachada (`effective_quality`). Contra la original se
            // rechazaría la entrega que el propio techo pidió (p. ej. un FLAC
            // 16-bit con petición Hi-Res bajo techo lossless). Sin recorte manda
            // la petición original.
            // #657: el intento actual manda. `quality_decision` se evaluó con la
            // etiqueta que este intento despachó (la recortada por el techo);
            // preferirla evita que un `effective_quality` viejo de la fila
            // gobierne el gate (p. ej. tras un retry con otro techo). Sin
            // decisión (proveedor sin reconciliación) se cae a la fila.
            let dispatched = match res
                .quality_decision
                .as_ref()
                .map(|qd| qd.requested_quality.clone())
            {
                Some(current) => Some(current),
                None => self.dispatched_quality_for_queue(queue_id).await,
            };
            // #698: una fila sin `requested_quality` (creada por un plan
            // resuelto) se juzga con lo despachado; «lossless» solo queda
            // cuando no hay ni petición ni intento que lo diga.
            let reference = match (stored_request, dispatched) {
                (None, Some(dispatched)) => dispatched,
                (Some(requested), Some(dispatched))
                    if syncify_core_domain::quality::QualityPolicy::is_quality_inferior(
                        Some(&requested),
                        Some(&dispatched),
                        Some(&dispatched),
                        None,
                    ) =>
                {
                    dispatched
                }
                (Some(requested), _) => requested,
                (None, None) => "lossless".to_string(),
            };
            let inferior = syncify_core_domain::quality::QualityPolicy::is_quality_inferior(
                Some(&reference),
                Some(physical_tier.as_str()),
                Some(&fmt),
                Some(bd as i64),
            );
            if inferior {
                return Err(format!(
                    "RejectedQuality: requested {} but delivered {} under strict quality policy",
                    reference, physical_tier
                ));
            }
        }
        Ok(gate)
    }

    /// #939 (puntos 3 y 4): abre la revisión de una entrega dudosa y devuelve el
    /// error final de la fila marcado para la clase `needs_review`. Si la
    /// revisión no se puede guardar, el fallo queda como estaba (el fichero
    /// sigue en la cuarentena).
    async fn send_to_reviews(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
        held: &crate::download::delivery_review::HeldReview,
        err_msg: String,
    ) -> String {
        match crate::download::delivery_review::open_review(
            &self.db, queue_id, track_id, title, artist, held,
        )
        .await
        {
            Ok(review_id) => {
                tracing::warn!(
                    queue_id,
                    review_id,
                    kind = held.kind.as_str(),
                    "[939] Delivery sent to Reviews (Keep anyway / Reject)"
                );
                format!(
                    "{}: kept in Rejected downloads for your decision in Reviews. {err_msg}",
                    crate::download::delivery_review::SENT_TO_REVIEWS
                )
            }
            Err(error) => {
                tracing::error!(queue_id, %error, "[939] Cannot open the download review");
                err_msg
            }
        }
    }

    /// Un candidato posterior puede acabar la fila sin pasar por el gate (el
    /// proveedor falla, la cuenta no autentica). La entrega dudosa que quedó en
    /// cuarentena se ofrece igual en Reviews: la fila conserva su error, y si un
    /// reintento la completa la revisión deja de mostrarse.
    async fn keep_held_delivery_reviewable(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
        held: &crate::download::delivery_review::HeldReview,
    ) {
        let row: Result<Option<(String, Option<String>)>, sqlx::Error> =
            sqlx::query_as("SELECT status, error_message FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await;
        let failed_outside_reviews = match row {
            Ok(Some((status, error))) => {
                status == "failed"
                    && !error.is_some_and(|error| {
                        error.contains(crate::download::delivery_review::SENT_TO_REVIEWS)
                    })
            }
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(queue_id, %error, "[939] Cannot read the row of a held delivery");
                false
            }
        };
        if !failed_outside_reviews {
            return;
        }
        match crate::download::delivery_review::open_review(
            &self.db, queue_id, track_id, title, artist, held,
        )
        .await
        {
            Ok(review_id) => tracing::warn!(
                queue_id,
                review_id,
                "[939] The next candidate failed; the held delivery waits in Reviews"
            ),
            Err(error) => {
                tracing::error!(queue_id, %error, "[939] Cannot open the download review");
            }
        }
    }

    /// #939: la fila probó todos los candidatos que pudo y no queda ninguno
    /// sin rechazar: falla con el último veredicto del gate y su ruta, no con
    /// «sin fuente» (que contaría la pista como no disponible).
    async fn fail_after_rejected_candidates(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
        retry: &DeliveryRetry,
    ) {
        let Some(last) = retry.last.as_ref() else {
            return;
        };
        let err_msg = with_candidates_tried(&last.error, retry.tried, true);
        let err_msg = match retry.held_review.as_deref() {
            Some(held) => {
                self.send_to_reviews(queue_id, track_id, title, artist, held, err_msg)
                    .await
            }
            None => err_msg,
        };
        tracing::error!(queue_id, "{}", err_msg);
        self.mark_permanent_failure_with_route(queue_id, "failed", &err_msg, &last.route)
            .await;
        self.emit_progress(DownloadProgressEvent {
            queue_id,
            track_id,
            title: title.to_string(),
            artist: artist.to_string(),
            status: "failed".to_string(),
            progress_percent: 0.0,
            message: Some(err_msg),
            bytes_downloaded: 0,
            total_bytes: None,
            percent: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "failed".to_string(),
            terminal: true,
            phase_timings: None,
        });
    }

    /// D05/#338: costura observable del orden gate → `mark_complete`.
    ///
    /// La producción y los tests usan esta misma llamada: si el gate rechaza,
    /// la fila NO se promociona y el fichero promovido sale de la biblioteca
    /// junto con la fila que la propia entrega hubiera escrito antes del gate
    /// (la propiedad la prueba el journal de la descarga, no el `track_id`).
    /// Antes, el orden solo se vigilaba buscando cadenas en el fuente.
    pub async fn verify_then_complete(
        &self,
        queue_id: i64,
        res: &crate::download::DownloadResult,
        expected: crate::download::verification::ExpectedDelivery,
        require_cover: bool,
        strict_quality: bool,
        trimmed_silence_secs: f64,
    ) -> Result<
        (
            crate::download::verification::VerifiedDelivery,
            CompletionOutcome,
        ),
        String,
    > {
        self.verify_then_complete_detailed(
            queue_id,
            res,
            expected,
            require_cover,
            strict_quality,
            trimmed_silence_secs,
        )
        .await
        .map_err(|failure| failure.reason)
    }

    /// [`Self::verify_then_complete`] con la ruta de cuarentena del fichero
    /// rechazado y, si el veredicto es una duda, lo que Reviews necesita.
    async fn verify_then_complete_detailed(
        &self,
        queue_id: i64,
        res: &crate::download::DownloadResult,
        expected: crate::download::verification::ExpectedDelivery,
        require_cover: bool,
        strict_quality: bool,
        trimmed_silence_secs: f64,
    ) -> Result<
        (
            crate::download::verification::VerifiedDelivery,
            CompletionOutcome,
        ),
        GateFailure,
    > {
        match self
            .verify_delivery_before_complete(
                queue_id,
                res,
                expected,
                require_cover,
                strict_quality,
                trimmed_silence_secs,
            )
            .await
        {
            Ok(verified) => {
                let outcome = self
                    .mark_complete_with_physical(queue_id, res, verified.physical.clone())
                    .await;
                Ok((verified, outcome))
            }
            Err(reason) => {
                let quarantined = self
                    .discard_rejected_delivery(queue_id, &res.file_path)
                    .await;
                if let Some(previous) = &self.previous {
                    previous.restore_ledger(&self.db).await;
                }
                // #939: solo una duda con su fichero en cuarentena puede ir a
                // Reviews; sin fichero no hay nada que conservar.
                let review = match (
                    crate::download::delivery_review::reviewable_kind(&reason),
                    &quarantined,
                ) {
                    (Some(kind), Some(path)) => {
                        Some(Box::new(crate::download::delivery_review::HeldReview {
                            kind,
                            evidence: reason.clone(),
                            quarantined_path: path.clone(),
                            result: res.clone(),
                        }))
                    }
                    _ => None,
                };
                let reason = match quarantined {
                    Some(path) => {
                        format!("{reason} (rejected file quarantined at {})", path.display())
                    }
                    None => reason,
                };
                Err(GateFailure { reason, review })
            }
        }
    }

    /// #338: un rechazo de verificación no deja en la biblioteca ni el fichero
    /// ni la fila de la propia entrega. Algunas rutas —Tidal escribe en
    /// `tidal_pipeline` §9 y hace commit— crean la fila de `downloads` ANTES
    /// del gate, así que la limpieza necesita saber si esa fila es de esta
    /// entrega: la propia se retira y el audio rechazado se mueve a cuarentena
    /// explícita. Sin prueba de propiedad, fila y fichero se conservan, y un
    /// fallo del ledger tampoco autoriza a tocar nada.
    ///
    /// Devuelve la ruta de cuarentena cuando movió el fichero, para que el
    /// motivo del fallo la nombre.
    async fn discard_rejected_delivery(&self, queue_id: i64, file_path: &str) -> Option<PathBuf> {
        let rows: Result<Vec<i64>, sqlx::Error> =
            sqlx::query_scalar("SELECT id FROM downloads WHERE file_path = ?")
                .bind(file_path)
                .fetch_all(&self.db)
                .await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                // Un fallo del ledger no autoriza a borrar: el fichero se
                // conserva y el aviso deja rastro. Borrar a ciegas podría
                // destruir una entrega que otra pista ya posee.
                tracing::warn!(
                    queue_id,
                    file_path,
                    error = %e,
                    "[Worker] Cannot confirm ledger ownership of a rejected delivery; keeping the file"
                );
                return None;
            }
        };

        if !rows.is_empty() {
            let owns_delivery = match self
                .delivery_journal_claims_output(queue_id, file_path)
                .await
            {
                Ok(owns) => owns,
                Err(e) => {
                    tracing::warn!(
                        queue_id,
                        file_path,
                        error = %e,
                        "[Worker] Cannot read the delivery journal; keeping the ledger row and the file"
                    );
                    return None;
                }
            };
            if !owns_delivery {
                tracing::warn!(
                    queue_id,
                    file_path,
                    rows = rows.len(),
                    "[Worker] Rejected delivery kept: no journal entry of this delivery claims the path"
                );
                return None;
            }

            // §9 de `tidal_pipeline` ya borró las filas ajenas de este path en
            // la misma transacción, así que la que queda —si hay alguna— es de
            // esta entrega aunque su `track_id` no coincida con el de la cola.
            if let Err(e) = sqlx::query("DELETE FROM downloads WHERE file_path = ?")
                .bind(file_path)
                .execute(&self.db)
                .await
            {
                // La fila de la entrega sigue ahí: mover el fichero dejaría una
                // fila apuntando a una ruta que ya no existe.
                tracing::warn!(
                    queue_id,
                    file_path,
                    error = %e,
                    "[Worker] Cannot withdraw the rejected delivery's ledger row; keeping the file"
                );
                return None;
            }
            tracing::warn!(
                queue_id,
                file_path,
                rows = rows.len(),
                "[Worker] Rejected delivery withdrew the ledger row written before the gate"
            );
        }

        self.quarantine_rejected_file(queue_id, file_path).await
    }

    /// #338: prueba de propiedad de la entrega que el worker fija justo antes
    /// del gate: `DownloadJournal::start` abre la entrada con
    /// `entity_id = queue_id` y `checkpoint_promoted` registra el
    /// `expected_output_path` promovido. Una entrada del journal que declara
    /// esta ruta demuestra que la escribió esta descarga, sin depender del
    /// `track_id` del ledger: `tidal_pipeline` §9 puede resolver o crear una
    /// pista canónica distinta a la de la cola.
    async fn delivery_journal_claims_output(
        &self,
        queue_id: i64,
        file_path: &str,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM operation_journal \
             WHERE entity_id = ? AND expected_output_path = ?",
        )
        .bind(queue_id.to_string())
        .bind(file_path)
        .fetch_one(&self.db)
        .await
        .map(|count| count > 0)
    }

    /// #338: aparta el fichero de una entrega rechazada sin destruir audio
    /// válido y recoge lo que dejó alrededor
    /// (`download::rejection_cleanup::quarantine_rejected_delivery`). La
    /// cuarentena está siempre excluida del escáner de biblioteca (#370).
    async fn quarantine_rejected_file(&self, queue_id: i64, file_path: &str) -> Option<PathBuf> {
        let source = PathBuf::from(file_path);
        let library_root = PathBuf::from(self.resolve_download_output_dir().await);
        let previous = self.previous.clone();
        // #586: mover, comparar y podar carpetas es IO síncrona.
        let quarantined = tokio::task::spawn_blocking(move || {
            crate::download::rejection_cleanup::quarantine_rejected_delivery(
                &source,
                queue_id,
                Some(&library_root),
                &|| {
                    if let Some(previous) = &previous {
                        previous.restore_files_blocking();
                    }
                },
            )
        })
        .await
        .unwrap_or_else(|error| {
            tracing::error!(queue_id, file_path, %error, "[Worker] The rejection cleanup did not finish");
            None
        });
        self.invalidate_storage_stats_cache();
        quarantined
    }

    /// La calidad pedida original de la fila (la misma fuente que usa
    /// `mark_complete` para declarar el shortfall).
    async fn requested_quality_for_queue(&self, queue_id: i64) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT requested_quality FROM download_queue WHERE id = ?",
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten()
        .flatten()
    }

    /// Calidad con la que se despachó la fila tras aplicar el techo.
    ///
    /// `resolve_effective_download_quality` guarda en `effective_quality` el
    /// label recortado que se entrega al proveedor y conserva `requested_quality`
    /// como petición original (procedencia y shortfall de `mark_complete`).
    /// Antes de completar, `effective_quality` es ese label; `mark_complete` lo
    /// sustituye por la calidad realmente servida.
    async fn dispatched_quality_for_queue(&self, queue_id: i64) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT COALESCE(effective_quality, requested_quality) FROM download_queue WHERE id = ?",
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten()
        .flatten()
    }

    /// Mark item as complete
    pub async fn mark_complete(
        &self,
        queue_id: i64,
        res: &crate::download::DownloadResult,
    ) -> CompletionOutcome {
        // DLX-03: una llamada directa también reutiliza la instantánea del
        // resultado. Solo el camino sin snapshot necesita inspección física.
        let inspect_start = std::time::Instant::now();
        let phys_info = if let Some(cached) = &res.physical_audio {
            Some(cached.clone())
        } else {
            let inspect_path = std::path::PathBuf::from(&res.file_path);
            tokio::task::spawn_blocking(move || {
                crate::download::audio_inspector::inspect_physical_audio_file(&inspect_path)
            })
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("S222: inspección física cancelada en mark_complete: {e}");
                None
            })
        };
        let inspect_elapsed_ms = inspect_start.elapsed().as_millis() as u64;
        tracing::debug!(
            elapsed_ms = inspect_elapsed_ms,
            reused = res.physical_audio.is_some(),
            "S222: inspección física de mark_complete"
        );
        if inspect_elapsed_ms >= SLOW_INSPECT_WARN_MS {
            tracing::warn!(
                elapsed_ms = inspect_elapsed_ms,
                "S222: inspección física lenta (mark_complete)"
            );
        }
        self.mark_complete_with_physical(queue_id, res, phys_info)
            .await
    }

    async fn mark_complete_with_physical(
        &self,
        queue_id: i64,
        res: &crate::download::DownloadResult,
        phys_info: Option<crate::download::audio_inspector::PhysicalAudioMetadata>,
    ) -> CompletionOutcome {
        // Q4: una entrega es la respuesta definitiva del proveedor; cierra el
        // circuito abierto (si lo estaba) del servicio que entregó la descarga.
        let delivered_service = res.effective_service.as_deref().unwrap_or(&res.service);
        self.breaker.record_success(delivered_service);

        let real_bit_depth = phys_info
            .as_ref()
            .map(|p| p.bit_depth)
            .unwrap_or(res.bit_depth);
        let real_sample_rate = phys_info
            .as_ref()
            .map(|p| p.sample_rate)
            .unwrap_or(res.sample_rate);
        let real_bitrate = phys_info.as_ref().and_then(|p| p.bitrate).or(res.bitrate);
        let physical_format = phys_info
            .as_ref()
            .map(|p| p.format.clone())
            .unwrap_or_else(|| {
                if res.file_path.to_lowercase().ends_with(".flac") {
                    "FLAC".to_string()
                } else if res.file_path.to_lowercase().ends_with(".mp3") {
                    "MP3".to_string()
                } else if res.file_path.to_lowercase().ends_with(".m4a")
                    || res.file_path.to_lowercase().ends_with(".aac")
                {
                    "AAC".to_string()
                } else if res.file_path.to_lowercase().ends_with(".opus") {
                    "OPUS".to_string()
                } else {
                    "FLAC".to_string()
                }
            });

        let canon_tier = crate::download::audio_inspector::classify_physical_audio_quality(
            real_bit_depth,
            real_sample_rate,
            &physical_format,
        );

        let physical_tier = syncify_core_domain::quality::classify_audio_tier(
            Some(real_bit_depth),
            Some(real_sample_rate),
            real_bitrate,
            Some(&physical_format),
        );

        let req_q_val = sqlx::query_scalar::<_, Option<String>>(
            "SELECT requested_quality FROM download_queue WHERE id = ?",
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten()
        .flatten()
        .unwrap_or_else(|| "lossless".to_string());

        // #660: `None` es «no se pudo leer», que no es «la fila no existe». Decide
        // entonces el UPDATE de abajo, condicionado a `downloading`.
        let current_status: Option<Option<String>> = match sqlx::query_scalar::<_, Option<String>>(
            "SELECT status FROM download_queue WHERE id = ?",
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await
        {
            Ok(status) => Some(status.flatten()),
            Err(e) => {
                tracing::error!(
                    "Cannot read current status for queue_id {} before completion: {}",
                    queue_id,
                    e
                );
                None
            }
        };

        let entitlement_owner: Option<(i64, Option<i64>)> =
            sqlx::query_as("SELECT track_id, resolved_account_id FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await
                .unwrap_or(None);

        // A user cancel (or any terminal transition) that landed while the
        // transfer was in flight must never be overwritten by `complete`. The
        // queue row is the authoritative state, so the promotion is dropped
        // unless this worker still owns it as `downloading`.
        match current_status.as_ref().map(Option::as_deref) {
            None | Some(Some("downloading")) => {}
            Some(Some(other)) => {
                tracing::warn!(
                    queue_id,
                    status = other,
                    "[Worker] Dropping completion: queue row is no longer downloading"
                );
                return CompletionOutcome::Completed;
            }
            Some(None) => {
                tracing::error!(
                    queue_id,
                    "[Worker] Dropping completion: queue row disappeared"
                );
                return CompletionOutcome::Completed;
            }
        }

        // D05 (#117): una decisión `RejectedQuality` de la política de calidad
        // no se promociona a `complete`: se marca el fallo y el ledger NO se
        // escribe. El gate del worker (`verify_delivery_before_complete`)
        // rechaza antes en producción; esta defensa cubre llamadas directas.
        if let Some(qd) = &res.quality_decision {
            if qd.decision == syncify_core_domain::quality::QualityDecisionKind::RejectedQuality {
                let err_msg = format!(
                    "RejectedQuality: {}",
                    qd.reason.clone().unwrap_or_else(|| qd.decision.to_string())
                );
                tracing::warn!(queue_id, "{}", err_msg);
                let route = AttemptedRoute::from_result(res);
                self.mark_permanent_failure_with_route(queue_id, "failed", &err_msg, &route)
                    .await;
                return CompletionOutcome::Completed;
            }
        }

        let prov_fb = res.origin_service.is_some()
            && res.effective_service.is_some()
            && res.origin_service.as_deref().unwrap_or("").to_lowercase()
                != res
                    .effective_service
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase();
        let is_lossy = physical_tier.is_lossy();
        let is_hires_req =
            syncify_core_domain::quality::QualityPolicy::is_hires_requested(&req_q_val);
        let is_shortfall = !is_lossy && is_hires_req && !physical_tier.is_hires();

        let (q_decision, qual_fallback, dec_reason) = if is_shortfall {
            (
                "CompletedWithQualityShortfall".to_string(),
                1i64,
                Some(format!(
                    "Quality shortfall: requested Hi-Res ({}), but verified CD quality ({}bit/{}kHz)",
                    req_q_val, real_bit_depth, (real_sample_rate as f64 / 1000.0)
                )),
            )
        } else if is_lossy && (is_hires_req || req_q_val.to_lowercase().contains("lossless")) {
            (
                "CompletedWithQualityFallback".to_string(),
                1i64,
                Some(format!(
                    "Quality fallback: requested {}, but received {} {}",
                    req_q_val,
                    physical_format,
                    real_bitrate
                        .map(|b| format!("{}kbps", b))
                        .unwrap_or_default()
                )),
            )
        } else if let Some(ref qd) = res.quality_decision {
            (
                qd.decision.to_string(),
                if qd.quality_fallback_used { 1i64 } else { 0i64 },
                qd.reason.clone(),
            )
        } else if prov_fb {
            ("CompletedWithProviderFallback".to_string(), 0i64, None)
        } else {
            ("CompletedExactQuality".to_string(), 0i64, None)
        };
        // #660: lo que falta junto al audio queda en la fila, no solo en el aviso.
        let dec_reason = dec_reason
            .into_iter()
            .chain(res.unsaved_files.iter().cloned())
            .reduce(|all, next| format!("{all}. {next}"));

        let eff_q = if let Some(ref phys) = phys_info {
            phys.quality_string()
        } else if is_lossy {
            format!("{} {}kbps", physical_format, real_bitrate.unwrap_or(320))
        } else {
            format!(
                "FLAC {}-bit / {:.1}kHz",
                real_bit_depth,
                real_sample_rate as f64 / 1000.0
            )
        };
        let req_fmt = if is_lossy && !is_hires_req && !req_q_val.to_lowercase().contains("lossless")
        {
            "MP3".to_string()
        } else {
            "FLAC".to_string()
        };
        let req_q = req_q_val;
        let eff_fmt = physical_format.clone();

        let file_size = tokio::fs::metadata(&res.file_path)
            .await
            .map(|m| m.len() as i64)
            .ok();
        let effective_srv = res.effective_service.as_deref().unwrap_or(&res.service);
        // D05 (#117): el ledger atribuye la entrega a la cuenta que la sirvió.
        // La cuenta del `ProviderDelivery` (`res.account_id`) manda; el
        // `resolved_account_id` de la fila es el fallback para rutas que no
        // pasan por el gateway.
        let delivering_account_id = res
            .account_id
            .or(entitlement_owner.as_ref().and_then(|(_, account)| *account));
        // #459: la ruta que el ledger asigna hoy a la pista. Si la mejora la
        // cambia, el fichero anterior se retira tras el upsert.
        let ledger_file_path =
            match crate::download::file_identity::current_file_for_queue_row(&self.db, queue_id)
                .await
            {
                Ok(path) => path,
                Err(error) => {
                    tracing::warn!(
                        queue_id,
                        %error,
                        "[Worker] Could not read the track's previous file; it will not be retired"
                    );
                    None
                }
            };
        // #891: Tidal ya apuntó su fichero en el ledger antes del gate; el
        // anterior lo recuerda la copia de seguridad del intento.
        let previous_file_path = self
            .previous
            .as_ref()
            .and_then(|previous| previous.audio_path())
            .or(ledger_file_path);
        // El esquema de `downloads` solo admite estas medidas. Una rara (un FLAC de
        // 20 bits) queda sin anotar; no deja el fichero fuera de la biblioteca.
        let ledger_bit_depth = Some(real_bit_depth).filter(|depth| matches!(depth, 16 | 24 | 32));
        let ledger_sample_rate = Some(real_sample_rate).filter(|rate| *rate > 0);
        // #891: la fila de la cola y la del ledger se escriben juntas. Con la cola
        // `complete` y sin ledger, el fichero no aparecía en la biblioteca y nada
        // volvía a intentarlo.
        let recorded: Result<bool, sqlx::Error> = async {
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
            let completed = sqlx::query(
                r#"
                UPDATE download_queue
                SET status = 'complete',
                    error_message = NULL,
                    last_error = NULL,
                    completed_at = CURRENT_TIMESTAMP,
                    progress_percent = 100.0,
                    origin_service = COALESCE(origin_service, ?),
                    origin_service_track_id = COALESCE(origin_service_track_id, ?),
                    effective_service = ?,
                    effective_service_track_id = ?,
                    fallback_reason = ?,
                    match_method = ?,
                    match_confidence = ?,
                    effective_release_id = ?,
                    effective_release_title = ?,
                    requested_quality = COALESCE(requested_quality, ?),
                    effective_quality = ?,
                    requested_format = COALESCE(requested_format, ?),
                    effective_format = ?,
                    quality_decision = ?,
                    provider_fallback_used = ?,
                    quality_fallback_used = ?,
                    decision_reason = ?
                WHERE id = ? AND status = 'downloading'
                "#,
            )
            .bind(&res.origin_service)
            .bind(&res.origin_service_track_id)
            .bind(&res.effective_service)
            .bind(&res.effective_service_track_id)
            .bind(&res.fallback_reason)
            .bind(&res.match_method)
            .bind(res.match_confidence)
            .bind(&res.item_release_id)
            .bind(res.item_release_id.as_ref().map(|_| &res.album))
            .bind(&req_q)
            .bind(&eff_q)
            .bind(&req_fmt)
            .bind(&eff_fmt)
            .bind(&q_decision)
            .bind(if prov_fb { 1i64 } else { 0i64 })
            .bind(qual_fallback)
            .bind(&dec_reason)
            .bind(queue_id)
            .execute(&mut *tx)
            .await?;
            if completed.rows_affected() == 0 {
                return Ok(false);
            }
            // Si otra pista tenía apuntada esta ruta, su fichero ya no es el que hay.
            sqlx::query(
                "DELETE FROM downloads WHERE file_path = ? \
                 AND track_id != (SELECT track_id FROM download_queue WHERE id = ?)",
            )
            .bind(&res.file_path)
            .bind(queue_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                r#"
                INSERT INTO downloads (
                    track_id, source_service_id, file_path, file_format, bit_depth, sample_rate, file_size_bytes, downloaded_at,
                    origin_service, origin_service_track_id, effective_service, effective_service_track_id, fallback_reason, match_method, match_confidence,
                    requested_quality, effective_quality, requested_format, effective_format, quality_decision, provider_fallback_used, quality_fallback_used, decision_reason,
                    account_id, trimmed_start_ms, trimmed_end_ms
                )
                SELECT track_id, (SELECT id FROM services WHERE LOWER(name) = LOWER(?)), ?, ?, ?, ?, ?, CURRENT_TIMESTAMP,
                       ?, ?, ?, ?, ?, ?, ?,
                       ?, ?, ?, ?, ?, ?, ?, ?,
                       ?, ?, ?
                FROM download_queue WHERE id = ?
                ON CONFLICT(track_id) DO UPDATE SET
                    source_service_id = excluded.source_service_id,
                    file_path = excluded.file_path,
                    file_format = excluded.file_format,
                    bit_depth = excluded.bit_depth,
                    sample_rate = excluded.sample_rate,
                    file_size_bytes = excluded.file_size_bytes,
                    origin_service = excluded.origin_service,
                    origin_service_track_id = excluded.origin_service_track_id,
                    effective_service = excluded.effective_service,
                    effective_service_track_id = excluded.effective_service_track_id,
                    fallback_reason = excluded.fallback_reason,
                    match_method = excluded.match_method,
                    match_confidence = excluded.match_confidence,
                    requested_quality = excluded.requested_quality,
                    effective_quality = excluded.effective_quality,
                    requested_format = excluded.requested_format,
                    effective_format = excluded.effective_format,
                    quality_decision = excluded.quality_decision,
                    provider_fallback_used = excluded.provider_fallback_used,
                    quality_fallback_used = excluded.quality_fallback_used,
                    decision_reason = excluded.decision_reason,
                    account_id = excluded.account_id,
                    trimmed_start_ms = excluded.trimmed_start_ms,
                    trimmed_end_ms = excluded.trimmed_end_ms,
                    downloaded_at = CURRENT_TIMESTAMP
                "#,
            )
            .bind(effective_srv)
            .bind(&res.file_path)
            .bind(&physical_format)
            .bind(ledger_bit_depth)
            .bind(ledger_sample_rate)
            .bind(file_size)
            .bind(&res.origin_service)
            .bind(&res.origin_service_track_id)
            .bind(&res.effective_service)
            .bind(&res.effective_service_track_id)
            .bind(&res.fallback_reason)
            .bind(&res.match_method)
            .bind(res.match_confidence)
            .bind(&req_q)
            .bind(&eff_q)
            .bind(&req_fmt)
            .bind(&eff_fmt)
            .bind(&q_decision)
            .bind(if prov_fb { 1i64 } else { 0i64 })
            .bind(qual_fallback)
            .bind(&dec_reason)
            .bind(delivering_account_id)
            .bind(res.edge_trim.map(|trim| trim.start_ms))
            .bind(res.edge_trim.map(|trim| trim.end_ms))
            .bind(queue_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(true)
        }
        .await;
        match recorded {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(
                    queue_id,
                    "[Worker] Completion lost the state race; queue row no longer downloading"
                );
                // Carrera de estado previa: no hay reencolado que propagar y
                // el llamador conserva el tratamiento anterior.
                return CompletionOutcome::Completed;
            }
            Err(e) => {
                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                    // #604/#609: la entrega no se pudo registrar por contención
                    // con el sync; la fila vuelve a la cola en vez de quedar
                    // colgada en `downloading` para siempre. El resultado se
                    // propaga para que el llamador no confirme el journal como
                    // completo ni corra la continuación de éxito.
                    return match self.requeue_row_for_db_lock(queue_id).await {
                        Some(message) => CompletionOutcome::Requeued(message),
                        None => CompletionOutcome::Completed,
                    };
                }
                // El fichero está en la biblioteca aunque no conste en ella.
                self.invalidate_storage_stats_cache();
                tracing::error!(
                    "Failed to record the completed download for queue_id {}: {}",
                    queue_id,
                    e
                );
                let message = format!(
                    "The file was downloaded but could not be recorded in the library: {e}"
                );
                self.mark_local_failure(queue_id, &message, "database_failed")
                    .await;
                return CompletionOutcome::Unrecorded(message);
            }
        };

        if let Some(previous) = previous_file_path.as_deref() {
            match crate::download::file_identity::retire_replaced_file(
                &self.db,
                previous,
                &res.file_path,
            )
            .await
            {
                Ok(true) => tracing::info!(
                    queue_id,
                    previous = %previous,
                    current = %res.file_path,
                    "[Worker] Retired the file replaced by this download"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    queue_id,
                    previous = %previous,
                    %error,
                    "[Worker] Could not retire the replaced file"
                ),
            }
        }

        // Non-blocking invalidation so subsequent storage stats reads reflect the new file.
        self.invalidate_storage_stats_cache();

        // D04: una entrega correcta es evidencia reutilizable durante 30 días,
        // con la calidad FÍSICA verificada en este mismo método.
        if !effective_srv.trim().is_empty() {
            if let Some((track_id, Some(account_id))) = entitlement_owner {
                if let Err(error) = crate::download::entitlements::record_granted(
                    &self.db,
                    track_id,
                    effective_srv,
                    account_id,
                    &eff_q,
                )
                .await
                {
                    tracing::warn!(
                        queue_id,
                        track_id,
                        account_id,
                        service = %effective_srv,
                        error = %error,
                        "[Worker] Could not persist granted entitlement evidence"
                    );
                }
            }
        }

        // Synchronize tracks.audio_quality based on actual physical audio on disk
        let track_id_opt: Option<i64> =
            sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await
                .unwrap_or(None);

        if let Some(tid) = track_id_opt {
            if let Err(e) = sqlx::query("UPDATE tracks SET audio_quality = ? WHERE id = ?")
                .bind(canon_tier)
                .bind(tid)
                .execute(&self.db)
                .await
            {
                tracing::error!(
                    "Failed to update tracks.audio_quality to '{}' for track {}: {}",
                    canon_tier,
                    tid,
                    e
                );
            } else {
                tracing::info!("Synchronized track {} audio_quality to '{}' based on physical audio ({}bit/{}Hz)", tid, canon_tier, real_bit_depth, real_sample_rate);
            }

            // Also update track_sources with real physical metrics
            let ts_result = sqlx::query(
                r#"UPDATE track_sources
                   SET bit_depth = ?, sample_rate = ?, bitrate = ?, format = ?
                   WHERE track_id = ? AND service_id = (SELECT id FROM services WHERE LOWER(name) = LOWER(?))"#
            )
            .bind(real_bit_depth as i64)
            .bind(real_sample_rate as f64)
            .bind(real_bitrate)
            .bind(&physical_format)
            .bind(tid)
            .bind(effective_srv)
            .execute(&self.db)
            .await;

            if let Err(e) = ts_result {
                tracing::error!(
                    "Failed to sync track_sources physical audio ({} {}bit/{}Hz {}) for track {} on {}: {}",
                    physical_format,
                    real_bit_depth,
                    real_sample_rate,
                    canon_tier,
                    tid,
                    effective_srv,
                    e
                );
            }

            // Fase C (ADR-0024): la descarga registrada en `downloads`
            // invalida la caché de streaming de la pista. La siguiente
            // reproducción usa el fichero local o re-streamea; una entrada de
            // caché de otra calidad no debe sobrevivir a la descarga.
            if let Some(handle) = &self.app_handle {
                crate::services::stream_cache::invalidate_track(handle, tid);
            }
        }

        // ADR-0030: las letras van a los tiempos del fichero que queda.
        if let Some(tid) = track_id_opt {
            if let Err(error) = crate::services::lyrics_timing::follow_delivered_file(
                &self.db,
                tid,
                std::path::Path::new(&res.file_path),
                &self.previous_lyrics,
                res.edge_trim.unwrap_or_default().start_ms,
            )
            .await
            {
                tracing::warn!(track_id = tid, %error, "The lyrics may be out of step with the trimmed file");
            }
        }

        // F5.3: Ensure .lrc sidecar is registered in lyrics ledger upon download completion (mitiga A11)
        let lrc_path = std::path::Path::new(&res.file_path).with_extension("lrc");
        if lrc_path.is_file() {
            if let Ok(content) = tokio::fs::read_to_string(&lrc_path).await {
                if !content.trim().is_empty() {
                    let track_id_opt: Option<i64> =
                        sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
                            .bind(queue_id)
                            .fetch_optional(&self.db)
                            .await
                            .unwrap_or(None);
                    if let Some(tid) = track_id_opt {
                        let is_embedded = physical_format.to_uppercase() == "FLAC";
                        let _ = crate::db::write_or_log(
                            "worker_mark_complete_sidecar_lyrics",
                            sqlx::query(
                                r#"INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file)
                                   VALUES (?, 'lrc', 'line', 'sidecar', ?, NULL, ?)
                                   ON CONFLICT(track_id, format) DO UPDATE SET
                                       content = excluded.content,
                                       sync_level = COALESCE(lyrics.sync_level, excluded.sync_level),
                                       source = COALESCE(lyrics.source, excluded.source),
                                       embedded_in_file = excluded.embedded_in_file"#
                            )
                            .bind(tid)
                            .bind(&content)
                            .bind(if is_embedded { 1i64 } else { 0i64 })
                            .execute(&self.db),
                        )
                        .await;
                        if let Err(error) =
                            crate::services::lyrics_versions::record_legacy_observation(
                                &self.db,
                                tid,
                                "sidecar",
                                None,
                                "lrc",
                                Some("line"),
                                &content,
                                is_embedded,
                            )
                            .await
                        {
                            tracing::warn!(track_id = tid, error = %error, "Non-fatal: failed to record lyrics version");
                        }
                    }
                }
            }
        }

        // La descarga trae la letra del proveedor; la que el usuario editó o
        // fijó sigue siendo la suya, también en el fichero.
        if let Some(tid) = track_id_opt {
            let embed = matches!(self.resolve_embed_preferences().await, Ok((true, _)));
            crate::commands::lyrics::keep_user_lyrics_in_file(&self.db, tid, embed).await;
        }

        // TASK-84: Retro-propagate MusicBrainz ID from physical FLAC Vorbis comments to tracks table
        if physical_format.to_uppercase() == "FLAC"
            || res.file_path.to_lowercase().ends_with(".flac")
        {
            let track_id_opt: Option<i64> =
                sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
                    .bind(queue_id)
                    .fetch_optional(&self.db)
                    .await
                    .unwrap_or(None);
            if let Some(tid) = track_id_opt {
                let _ = crate::services::musicbrainz::sync_flac_musicbrainz_id_to_track(
                    &self.db,
                    tid,
                    std::path::Path::new(&res.file_path),
                )
                .await;
            }
        }

        CompletionOutcome::Completed
    }

    /// #604: devolver una fila reclamada a la cola cuando la base de datos
    /// está bloqueada por la sincronización de la biblioteca. `queued` con
    /// `next_attempt_at` futuro: el claim existente la retoma cuando llegue la
    /// hora (el mecanismo de reintento de la cola), sin marcarla `failed` y
    /// sin exponer el código SQLite. Devuelve el mensaje de usuario aplicado;
    /// `None` si la fila ya no era `downloading` o no se pudo reencolar.
    pub async fn requeue_row_for_db_lock(&self, queue_id: i64) -> Option<&'static str> {
        let sync_active = crate::sync::runs::has_any_running_run(&self.db)
            .await
            .unwrap_or(false);
        let message = crate::db::locked_db_user_message(sync_active);
        match sqlx::query(
            "UPDATE download_queue SET status = 'queued', started_at = NULL, \
             error_message = ?, next_attempt_at = datetime('now', '+30 seconds') \
             WHERE id = ? AND status = 'downloading'",
        )
        .bind(message)
        .bind(queue_id)
        .execute(&self.db)
        .await
        {
            Ok(result) if result.rows_affected() > 0 => {
                tracing::warn!(
                    queue_id,
                    sync_active,
                    "[604] descarga devuelta a la cola por bloqueo de la base de datos; se reanudará sola"
                );
                Some(message)
            }
            Ok(_) => {
                tracing::debug!(
                    queue_id,
                    "[604] la fila ya no está descargándose; no se reencola por bloqueo"
                );
                None
            }
            Err(error) => {
                tracing::error!(
                    queue_id,
                    error = %error,
                    "[604] no se pudo devolver la fila a la cola tras el bloqueo; la recuperación de arranque la reencolará"
                );
                None
            }
        }
    }

    /// #828: el lock de descarga de la pista seguía tomado cuando venció la
    /// espera. La fila vuelve a `queued` con una espera corta, sin sumar un
    /// intento ni marcar el job como fallido: el claim la retoma cuando el
    /// otro titular del lock termine. Devuelve si la fila se reencoló.
    pub async fn requeue_row_for_lock_timeout(&self, queue_id: i64, reason: &str) -> bool {
        match sqlx::query(
            "UPDATE download_queue SET status = 'queued', started_at = NULL, \
             error_message = ?, next_attempt_at = datetime('now', '+10 seconds') \
             WHERE id = ? AND status = 'downloading'",
        )
        .bind(reason)
        .bind(queue_id)
        .execute(&self.db)
        .await
        {
            Ok(result) => result.rows_affected() > 0,
            Err(error) => {
                tracing::error!(
                    queue_id,
                    error = %error,
                    "[828] no se pudo devolver la fila a la cola tras el timeout del lock; la recuperación de arranque la reencolará"
                );
                false
            }
        }
    }

    async fn refresh_album_gain_for_queue_row(&self, queue_id: i64) {
        let track_id: Option<i64> =
            sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await
                .ok()
                .flatten();
        if let Some(track_id) = track_id {
            crate::services::download_replaygain::refresh_album_gain(&self.db, track_id).await;
        }
    }

    /// Mark item as failed (transient, retryable) and persist the retry verdict.
    ///
    /// El UPDATE está condicionado a `status = 'downloading'`: una cancelación
    /// ocurrida durante la transferencia no se pisa. El veredicto sale de la
    /// máquina pura, así que el siguiente claim puede reprogramar la fila sin
    /// volver a clasificar el mensaje.
    pub async fn mark_failed(&self, queue_id: i64, error: &str) {
        let row: Result<Option<(i64, Option<String>)>, sqlx::Error> = sqlx::query_as(
            "SELECT retry_count, service_name FROM download_queue WHERE id = ? AND status = 'downloading'",
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await;

        let (retry_count_prev, service_name) = match row {
            Ok(Some(row)) => row,
            Ok(None) => {
                tracing::debug!(
                    queue_id,
                    "Queue row is no longer downloading; failure not persisted"
                );
                return;
            }
            Err(read_error) => {
                // #660: la fila sigue `downloading` y nadie más la va a cerrar.
                tracing::error!(queue_id, error = %read_error, "Could not read the failed queue row");
                if crate::db::is_sqlite_locked_error(&read_error.to_string()) {
                    self.requeue_row_for_db_lock(queue_id).await;
                } else {
                    // Sin saber cuántos intentos lleva no se reintenta sola.
                    self.mark_permanent_failure(queue_id, "failed", error).await;
                }
                return;
            }
        };

        let taxonomy = classify_operation_error(
            download_operation_type(service_name.as_deref()),
            service_name.as_deref().unwrap_or("unknown"),
            error,
        );
        let failure_class = failure_class_for(&taxonomy);
        let attempts = u32::try_from(retry_count_prev.max(0)).unwrap_or(u32::MAX);
        let now = std::time::Instant::now();
        // Q4: señal para el breaker por proveedor. La fila guarda su propio
        // reintento (con jitter por semilla para que la tormenta no vuelva
        // sincronizada); el breaker añade la pausa compartida del proveedor.
        if let Some(service) = service_name.as_deref() {
            if self.breaker.record_failure(service, &taxonomy, now) {
                tracing::warn!(
                    service,
                    "Q4: circuito abierto por tormenta de transporte; el claim saltará este proveedor"
                );
            }
        }
        // #782: «Retries» de Ajustes fija cuántas veces se reintenta solo.
        let budget = crate::services::network_settings::retries(
            syncify_core_domain::job_state::MAX_AUTOMATIC_ATTEMPTS,
        );
        let next_attempt_at = match syncify_core_domain::job_state::JobState::Failed
            .retry_verdict_within(
                &taxonomy,
                attempts,
                budget,
                now,
                u64::try_from(queue_id.max(0)).unwrap_or(u64::MAX),
            ) {
            syncify_core_domain::job_state::RetryVerdict::RetryAt(at) => {
                Some(sqlite_utc_timestamp(at))
            }
            syncify_core_domain::job_state::RetryVerdict::Permanent => None,
        };
        // #862: con el presupuesto gastado, la fila nombra la decisión real
        // (`network_exhausted`), igual que en el cierre permanente.
        let failure_class = if next_attempt_at.is_none() && error.contains("NetworkExhausted") {
            permanent_failure_class_for(error, &taxonomy)
        } else {
            failure_class
        };

        let failure_detail = serialized_failure_detail(failure_class, error);

        match sqlx::query(
            "UPDATE download_queue SET status = 'failed', error_message = ?, last_error = ?, decision_reason = COALESCE(?, decision_reason), retry_count = retry_count + 1, failure_class = ?, failure_detail = ?, next_attempt_at = ? WHERE id = ? AND status = 'downloading'"
        )
        .bind(error)
        .bind(error)
        .bind(error)
        .bind(failure_class)
        .bind(&failure_detail)
        .bind(&next_attempt_at)
        .bind(queue_id)
        .execute(&self.db)
        .await
        {
            Ok(result) => {
                if result.rows_affected() > 0 && next_attempt_at.is_none() {
                    self.refresh_album_gain_for_queue_row(queue_id).await;
                }
            }
            Err(e) => {
                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                    // #604: no se pudo persistir el fallo por contención con el
                    // sync; la fila vuelve a la cola en vez de quedar colgada.
                    self.requeue_row_for_db_lock(queue_id).await;
                } else {
                    tracing::error!("Failed to mark queue item {} as failed: {}", queue_id, e);
                }
            }
        }
    }

    /// Cierra una fila sin destino con adaptador como omitida, no como fallo.
    /// La pista queda fuera del trabajo pendiente y el job suma `skipped_count`
    /// con el motivo `no_provider`.
    async fn mark_no_provider(&self, queue_id: i64, job_id: Option<i64>, reason: &str) {
        let updated = crate::db::write_or_log(
            "worker_mark_no_provider",
            sqlx::query(
                "UPDATE download_queue SET status = 'cancelled', error_message = ?, \
                 last_error = ?, failure_class = 'no_provider', next_attempt_at = NULL, \
                 decision_reason = COALESCE(?, decision_reason) \
                 WHERE id = ? AND status = 'downloading'",
            )
            .bind(reason)
            .bind(reason)
            .bind(reason)
            .bind(queue_id)
            .execute(&self.db),
        )
        .await;
        if updated
            .as_ref()
            .is_some_and(|result| result.rows_affected() == 0)
        {
            tracing::debug!(
                queue_id,
                "No-provider row was no longer downloading; skip not counted"
            );
            return;
        }
        if let Some(job_id) = job_id {
            let recorded =
                crate::download::jobs::record_skipped(&self.db, job_id, "no_provider", 1).await;
            if let Err(error) = recorded {
                tracing::warn!(
                    queue_id,
                    job_id,
                    error = %error,
                    "[Worker] Could not count no-provider skip on the job"
                );
            }
        }
        if updated.is_some_and(|result| result.rows_affected() > 0) {
            self.refresh_album_gain_for_queue_row(queue_id).await;
        }
    }

    /// La fila no puede salir sin reconectar una cuenta: vuelve a la cola sin
    /// gastar un intento ni quedar como fallo, y el claim la suelta sola en
    /// cuanto alguno de `services` vuelva a tener una sesión válida.
    async fn wait_for_reconnect(&self, queue_id: i64, track_id: i64, services: &[String]) {
        // Si la fila admite otro servicio, también espera a los demás parados.
        let allow_fallback: Option<i64> =
            sqlx::query_scalar("SELECT allow_fallback FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await
                .unwrap_or_default();
        let mut services = services.to_vec();
        if allow_fallback == Some(1) {
            for stopped in crate::services::session_verdict::stopped_services(&self.db).await {
                if !services.contains(&stopped) {
                    services.push(stopped);
                }
            }
        }
        let services = &services[..];
        let names: Vec<&str> = services
            .iter()
            .map(|service| {
                if service.eq_ignore_ascii_case("tidal") {
                    "Tidal"
                } else {
                    "Qobuz"
                }
            })
            .collect();
        let mut blocked = false;
        for service in services {
            blocked |=
                crate::services::session_verdict::is_provider_blocked(&self.db, service).await;
        }
        let paused = services
            .iter()
            .all(|service| crate::services::session_verdict::is_paused(service));
        let message = if paused {
            format!(
                "Waiting: {} is not answering. Retries on its own",
                names.join(" or ")
            )
        } else if blocked {
            format!(
                "Stopped: {} blocked your account. Contact their support",
                names.join(" or ")
            )
        } else {
            format!(
                "Waiting for you to reconnect your {} account in Accounts",
                names.join(" or ")
            )
        };
        let marker = format!("waiting_reconnect:{}", services.join(",").to_lowercase());
        let updated = crate::db::write_or_log(
            "worker_wait_for_reconnect",
            sqlx::query(
                "UPDATE download_queue SET status = 'queued', started_at = NULL, progress_percent = 0, \
                 failure_class = ?, failure_detail = NULL, error_message = ?, last_error = ?, \
                 next_attempt_at = NULL WHERE id = ? AND status = 'downloading'",
            )
            .bind(&marker)
            .bind(&message)
            .bind(&message)
            .bind(queue_id)
            .execute(&self.db),
        )
        .await;
        let Some(updated) = updated else {
            // Sin escribir la fila se quedaría `downloading` sin nadie.
            self.requeue_row_for_db_lock(queue_id).await;
            return;
        };
        // Cero filas: la cancelaron mientras tanto.
        if updated.rows_affected() == 0 {
            return;
        }
        let (title, artist) = (String::new(), String::new());
        self.emit_progress(DownloadProgressEvent {
            queue_id,
            track_id,
            title,
            artist,
            status: "queued".to_string(),
            progress_percent: 0.0,
            message: Some(message),
            bytes_downloaded: 0,
            total_bytes: None,
            percent: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "queued".to_string(),
            terminal: false,
            phase_timings: None,
        });
    }

    /// Mark item as permanently failed (non-retryable: requires auth, rejected quality, ambiguous source, identity conflict)
    pub async fn mark_permanent_failure(&self, queue_id: i64, status: &str, error: &str) {
        self.persist_permanent_failure(queue_id, status, error, &Default::default(), None)
            .await;
    }

    /// [`Self::mark_permanent_failure`] que además deja en la fila la ruta
    /// intentada (#664).
    pub async fn mark_permanent_failure_with_route(
        &self,
        queue_id: i64,
        status: &str,
        error: &str,
        route: &AttemptedRoute,
    ) {
        self.persist_permanent_failure(queue_id, status, error, route, None)
            .await;
    }

    /// La pista tiene fuente, pero ninguna cuenta puede enrutarla (#545). El
    /// motivo es una frase para la persona; la clase la fija quien lo sabe.
    async fn mark_account_unavailable(&self, queue_id: i64, reason: &str) {
        self.persist_permanent_failure(
            queue_id,
            "failed",
            reason,
            &Default::default(),
            Some("account_unavailable"),
        )
        .await;
    }

    /// Un fallo de la app, no del proveedor (#660): la clase no se deduce del
    /// texto, que acabaría culpando a la red o al servicio.
    async fn mark_local_failure(&self, queue_id: i64, reason: &str, class: &'static str) {
        self.persist_permanent_failure(
            queue_id,
            "failed",
            reason,
            &Default::default(),
            Some(class),
        )
        .await;
    }

    async fn persist_permanent_failure(
        &self,
        queue_id: i64,
        status: &str,
        error: &str,
        route: &AttemptedRoute,
        class_override: Option<&'static str>,
    ) {
        let is_rejected_q = status == "rejected_quality"
            || error.contains("RejectedQuality")
            || error.contains("Quality rejection");
        let is_ambiguous = error.contains("AmbiguousSource")
            || error.contains("SourceIdentityMissing")
            || error.contains("IdentityConflict");
        // #891: el veredicto del gate cita títulos y rutas, donde un «401» no es
        // una respuesta del servicio.
        let cites_file = error.starts_with("DeliveryVerificationFailed")
            || error.starts_with("FileVerificationFailed");
        let is_auth = error.contains("RequiresAuth")
            || (!cites_file && crate::download::resolver::mentions_auth_status(error))
            || error.contains("desconectada")
            || error.contains("disconnected")
            || error.contains("not connected");
        let q_decision = if is_rejected_q {
            Some("RejectedQuality")
        } else if is_ambiguous {
            Some("AmbiguousSource")
        } else if is_auth {
            Some("RequiresAuth")
        } else {
            None
        };
        let dec_reason = Some(error);

        let taxonomy = classify_operation_error(download_operation_type(None), "unknown", error);
        let failure_class =
            class_override.unwrap_or_else(|| permanent_failure_class_for(error, &taxonomy));

        // D04: un 401/403 o un rechazo de calidad es evidencia `denied` durante
        // una hora para esa pista y cuenta. El resolver la lee y no vuelve a
        // ofrecer esa cuenta; el fallo de la escritura no cambia el veredicto.
        let evidence_error_class = if is_rejected_q {
            Some("rejected_quality")
        } else if is_auth {
            Some("auth")
        } else {
            None
        };
        if let Some(error_class) = evidence_error_class {
            let row: Option<(i64, Option<String>, Option<i64>)> = sqlx::query_as(
                "SELECT track_id, service_name, resolved_account_id \
                 FROM download_queue WHERE id = ? AND status = 'downloading'",
            )
            .bind(queue_id)
            .fetch_optional(&self.db)
            .await
            .unwrap_or(None);
            if let Some((track_id, Some(service_name), Some(account_id))) = row {
                if let Err(record_error) = crate::download::entitlements::record_denied(
                    &self.db,
                    track_id,
                    &service_name,
                    account_id,
                    error_class,
                )
                .await
                {
                    tracing::warn!(
                        queue_id,
                        track_id,
                        account_id,
                        error = %record_error,
                        "[Worker] Could not persist denied entitlement evidence"
                    );
                }
            }
        }

        let failure_detail = serialized_failure_detail(failure_class, error);

        match sqlx::query(
            "UPDATE download_queue SET status = ?, error_message = ?, last_error = ?, retry_count = retry_count + 1, failure_class = ?, failure_detail = ?, next_attempt_at = NULL, quality_decision = COALESCE(?, quality_decision), decision_reason = COALESCE(?, decision_reason), effective_service = COALESCE(?, effective_service), effective_service_track_id = COALESCE(?, effective_service_track_id), match_method = COALESCE(?, match_method), effective_release_id = COALESCE(?, effective_release_id), effective_release_title = COALESCE(?, effective_release_title) WHERE id = ? AND status = 'downloading'"
        )
        .bind(status)
        .bind(error)
        .bind(error)
        .bind(failure_class)
        .bind(&failure_detail)
        .bind(q_decision)
        .bind(dec_reason)
        .bind(&route.effective_service)
        .bind(&route.effective_service_track_id)
        .bind(&route.match_method)
        .bind(&route.release_id)
        .bind(&route.release_title)
        .bind(queue_id)
        .execute(&self.db)
        .await
        {
            Ok(result) => {
                if result.rows_affected() > 0 {
                    self.refresh_album_gain_for_queue_row(queue_id).await;
                }
            }
            Err(e) => {
                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                    // #604: contención con el sync; la fila vuelve a la cola en
                    // vez de quedar colgada.
                    self.requeue_row_for_db_lock(queue_id).await;
                } else {
                    tracing::error!(
                        "Failed to mark queue item {} as permanent failure (status: {}): {}",
                        queue_id,
                        status,
                        e
                    );
                }
            }
        }
    }

    /// S203: Effective download quality under the global ceiling + per-service preference.
    ///
    /// 1. Reads the `global_max_quality` settings KV (canonical 'any'|'hires'|'lossless'|
    ///    'high'; missing/unknown → 'any' = no ceiling, byte-compatible with the old
    ///    behaviour).
    /// 2. If the queue item declares a service AND a `quality_preferences.max_quality`
    ///    row exists for it (migration 0009), that row becomes an additional cap
    ///    ('normal'→high, 'master'→hires; unknown vocabulary → warn + ignore).
    /// 3. effective_ceiling = min(global_rank, service_rank) with any<high<lossless<hires.
    /// 4. The requested label (queue CHECK vocabulary or API-style string; absent →
    ///    historical HI_RES_LOSSLESS default) is clamped to that ceiling.
    ///
    /// The decision is logged and persisted honestly on the queue row reusing the 0060
    /// provenance columns: requested_quality keeps the ORIGINAL ask (COALESCE),
    /// effective_quality records the clamped label actually handed downstream, and
    /// decision_reason documents the ceiling sources. mark_complete later overwrites
    /// effective_quality with what the provider really served.
    async fn resolve_effective_download_quality(
        &self,
        queue_id: i64,
        service_name: Option<&str>,
        requested_pref: Option<&str>,
    ) -> String {
        const DEFAULT_REQUEST: &str = "HI_RES_LOSSLESS";

        // 1. Global ceiling from the settings KV.
        let global_raw: Option<(String,)> =
            sqlx::query_as("SELECT value FROM settings WHERE key = ? LIMIT 1")
                .bind(crate::commands::GLOBAL_MAX_QUALITY_KEY)
                .fetch_optional(&self.db)
                .await
                .ok()
                .flatten();
        let global_canonical =
            crate::commands::canonical_global_max_quality(global_raw.map(|(v,)| v).as_deref());
        let global_rank = crate::commands::global_ceiling_rank(global_canonical);

        // 2. Per-service cap from quality_preferences (S203: this read is what makes
        //    the per-service quality menu functional on the download path).
        let mut service_rank: Option<u8> = None;
        let mut service_raw_for_log: Option<String> = None;
        if let Some(svc) = service_name.map(str::trim).filter(|s| !s.is_empty()) {
            let svc_row: Option<(String,)> = sqlx::query_as(
                "SELECT max_quality FROM quality_preferences WHERE service_name = ? LIMIT 1",
            )
            .bind(svc)
            .fetch_optional(&self.db)
            .await
            .ok()
            .flatten();
            if let Some((mq,)) = svc_row {
                if crate::commands::is_service_quality_inherited(Some(&mq)) {
                    tracing::info!(
                        queue_id,
                        service = %svc,
                        raw_max_quality = %mq,
                        "Service inherits global quality ceiling"
                    );
                    service_raw_for_log = Some(mq);
                } else {
                    match crate::commands::service_max_quality_rank(Some(&mq)) {
                        Some(rank) => {
                            service_rank = Some(rank);
                            service_raw_for_log = Some(mq);
                        }
                        None => {
                            tracing::warn!(
                                queue_id,
                                service = %svc,
                                raw_max_quality = %mq,
                                "Unknown quality_preferences.max_quality vocabulary; ignoring service cap"
                            );
                        }
                    }
                }
            }
        }

        let ceiling_rank = service_rank.unwrap_or(3).min(global_rank);
        let clamped = crate::commands::clamp_quality_request(requested_pref, ceiling_rank);
        let requested_label = requested_pref
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_REQUEST)
            .to_string();

        if clamped != requested_label || ceiling_rank < 3 {
            tracing::info!(
                queue_id,
                requested = %requested_label,
                clamped = %clamped,
                global_ceiling = %global_canonical,
                service_cap = ?service_raw_for_log,
                "[S203] Quality ceiling applied to download request"
            );
        }

        // Persist honest provenance on the queue row (migration 0060 columns).
        let reason = format!(
            "quality_ceiling: requested={} → clamped={} (global={}, service={})",
            requested_label,
            clamped,
            global_canonical,
            service_raw_for_log.as_deref().unwrap_or("none")
        );
        let persisted = sqlx::query(
            r#"
            UPDATE download_queue
            SET requested_quality = COALESCE(requested_quality, ?),
                effective_quality = ?,
                decision_reason = COALESCE(decision_reason, ?)
            WHERE id = ?
            "#,
        )
        .bind(&requested_label)
        .bind(&clamped)
        .bind(&reason)
        .bind(queue_id)
        .execute(&self.db)
        .await;

        if let Err(e) = persisted {
            tracing::error!(
                queue_id,
                requested = %requested_label,
                clamped = %clamped,
                "Failed to persist quality provenance on the queue row: {}",
                e
            );
        }

        clamped
    }

    /// #891: la fila declara el `.part` que esta descarga va a escribir. Nadie
    /// rellenaba la columna, así que cancelar y la recuperación nunca sabían
    /// qué fichero limpiar.
    async fn record_staging_path(&self, queue_id: i64, output_dir: &str) {
        let staging_path =
            crate::services::operation_recovery::download_staging_path(output_dir, queue_id);
        let _ = crate::db::write_or_log(
            "worker_record_staging_path",
            sqlx::query("UPDATE download_queue SET staging_path = ? WHERE id = ?")
                .bind(staging_path)
                .bind(queue_id)
                .execute(&self.db),
        )
        .await;
    }

    /// Dynamically resolve output directory from folder_settings / settings or fallback
    async fn resolve_download_output_dir(&self) -> String {
        // 1. Check folder_settings.base_folder
        if let Ok(Some((base_folder,))) = sqlx::query_as::<_, (String,)>(
            "SELECT base_folder FROM folder_settings WHERE id = 1 AND base_folder IS NOT NULL AND TRIM(base_folder) != ''"
        )
        .fetch_optional(&self.db)
        .await
        {
            let trimmed = base_folder.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }

        // 2. Check settings table dl_download_path or download_path
        if let Ok(Some((path_str,))) = sqlx::query_as::<_, (String,)>(
            "SELECT value FROM settings WHERE key IN ('dl_download_path', 'download_path') AND value IS NOT NULL AND TRIM(value) != '' ORDER BY CASE key WHEN 'dl_download_path' THEN 1 ELSE 2 END LIMIT 1"
        )
        .fetch_optional(&self.db)
        .await
        {
            let trimmed = path_str.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }

        // 3. Fallback to Audio/Syncify
        dirs::audio_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("C:\\Music"))
            .join("Syncify")
            .to_string_lossy()
            .to_string()
    }

    /// Process a claimed download task where status is already marked downloading
    pub async fn process_download_claimed(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
    ) {
        Box::pin(self.process_download_internal(queue_id, track_id, title, artist)).await;
    }

    async fn resolve_embed_preferences(&self) -> Result<(bool, bool), String> {
        let row: Option<(i64, i64)> = sqlx::query_as(
            "SELECT embed_lyrics, embed_artwork FROM audio_processing_settings WHERE id = 1",
        )
        .fetch_optional(&self.db)
        .await
        .map_err(|e| format!("Cannot read audio processing settings: {e}"))?;

        Ok(match row {
            Some((lyrics, artwork)) => (lyrics != 0, artwork != 0),
            None => (true, true),
        })
    }

    async fn resolve_artifact_policy(
        &self,
    ) -> Result<crate::download::progress::ArtifactPolicy, String> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT key, value FROM settings WHERE key LIKE 'dl_generate_%' \
             OR key IN ('dl_embed_animated_cover', 'dl_animated_cover_coexistence', 'dl_skip_lrc_when_embedded', 'dl_skip_cover_when_embedded')",
        )
        .fetch_all(&self.db)
        .await
        .map_err(|e| format!("Cannot read artifact settings: {e}"))?;
        let mut policy = crate::download::progress::ArtifactPolicy::default();
        for (key, value) in rows {
            let enabled = value == "true" || value == "1";
            match key.as_str() {
                "dl_generate_lyrics_lrc" => policy.lyrics_lrc = enabled,
                "dl_generate_cover_art" => policy.cover_art = enabled,
                "dl_generate_animated_cover" => policy.animated_cover = enabled,
                "dl_embed_animated_cover" => policy.embed_animated_cover = enabled,
                "dl_animated_cover_coexistence" => {
                    policy.animated_cover_coexistence =
                        crate::download::cover_embed::AnimatedCoverCoexistence::parse(&value);
                }
                "dl_generate_booklet" => policy.booklet = enabled,
                "dl_generate_artist_sidecars" => policy.artist_sidecars = enabled,
                "dl_skip_lrc_when_embedded" => policy.skip_lrc_when_lyrics_embedded = enabled,
                "dl_skip_cover_when_embedded" => policy.skip_cover_when_embedded = enabled,
                _ => {}
            }
        }
        Ok(policy)
    }

    async fn process_download_internal(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
    ) {
        // #939 (punto 1): un rechazo del gate de entrega ya no termina la fila
        // si queda otro candidato. Cada intento vuelve a reclamar el lock y la
        // cancelación, y resuelve el plan sin los ítems ya rechazados.
        let mut retry = DeliveryRetry::default();
        loop {
            let outcome =
                Box::pin(self.process_download_attempt(queue_id, track_id, title, artist, &retry))
                    .await;
            match outcome {
                AttemptOutcome::Finished => {
                    if let Some(held) = retry.held_review.as_deref() {
                        self.keep_held_delivery_reviewable(queue_id, track_id, title, artist, held)
                            .await;
                    }
                    return;
                }
                AttemptOutcome::NextCandidate { items, rejection } => {
                    let mut excluded = Vec::with_capacity(items.len());
                    for (service, item) in items {
                        let service_id = service_id_by_name(&self.db, &service).await;
                        excluded.push((service_id, service, item));
                    }
                    retry.record_attempt(excluded, rejection);
                }
            }
        }
    }

    /// Un intento de descarga de la fila: resolución, transferencia y gate.
    async fn process_download_attempt(
        &self,
        queue_id: i64,
        track_id: i64,
        title: &str,
        artist: &str,
        retry: &DeliveryRetry,
    ) -> AttemptOutcome {
        // ADR-0022: reclamar el job registra su token de cancelación. El guard
        // lo libera también si el procesamiento termina por error o pánico.
        let cancel_token = self.state.cancellations().register(queue_id);
        let _cancel_guard =
            crate::download::CancellationGuard::new(self.state.cancellations().clone(), queue_id);

        // Ventana claim → register: si el usuario canceló en ese hueco, la fila
        // ya no está `downloading` y no debe iniciarse ninguna transferencia.
        let row_status: Option<String> =
            sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_optional(&self.db)
                .await
                .unwrap_or(None);
        if row_status.as_deref() != Some("downloading") {
            tracing::debug!(
                queue_id,
                status = row_status.as_deref().unwrap_or("<missing>"),
                "Skipping claimed job that is no longer downloading"
            );
            if row_status.as_deref() == Some("cancelled") {
                crate::services::download_replaygain::refresh_album_gain(&self.db, track_id).await;
            }
            return AttemptOutcome::Finished;
        }

        let (embed_lyrics, embed_artwork) = match self.resolve_embed_preferences().await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::error!(queue_id, "{error}");
                self.mark_permanent_failure(queue_id, "failed", &error)
                    .await;
                return AttemptOutcome::Finished;
            }
        };

        let artifact_policy = match self.resolve_artifact_policy().await {
            Ok(policy) => policy,
            Err(error) => {
                tracing::error!(queue_id, "{error}");
                self.mark_permanent_failure(queue_id, "failed", &error)
                    .await;
                return AttemptOutcome::Finished;
            }
        };

        // 1. Query full source identity from download_queue row
        let queue_meta: Option<(
            Option<String>, // service_name
            Option<String>, // service_track_id
            Option<String>, // service_album_id
            Option<String>, // target_title
            Option<String>, // target_artist
            Option<String>, // target_album
            Option<String>, // target_isrc
            Option<String>, // quality_preference
            Option<i64>,    // smart_studio_origin
            Option<i64>,    // allow_fallback
            Option<i64>,    // job_id
            Option<String>, // destination_service (preferencia del job)
            Option<i64>,    // preferred_account_id (override del job)
        )> = sqlx::query_as(
            r#"
            SELECT dq.service_name, dq.service_track_id, dq.service_album_id,
                   dq.target_title, dq.target_artist, dq.target_album, dq.target_isrc,
                   dq.quality_preference, dq.smart_studio_origin, dq.allow_fallback,
                   dq.job_id, j.destination_service, j.preferred_account_id
            FROM download_queue dq
            LEFT JOIN download_jobs j ON j.id = dq.job_id
            WHERE dq.id = ?
            "#,
        )
        .bind(queue_id)
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten();

        let (
            s_name,
            s_track_id,
            s_album_id,
            t_title,
            t_artist,
            t_album,
            t_isrc,
            q_pref,
            smart_studio,
            allow_fb,
            job_id,
            destination_service,
            preferred_account_id,
        ) = queue_meta.unwrap_or((
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(0),
            Some(0),
            None,
            None,
            None,
        ));

        let effective_title = t_title.unwrap_or_else(|| title.to_string());
        let effective_artist = t_artist.unwrap_or_else(|| artist.to_string());

        // S168: Acquire exclusive Download lock on track_id (mutually exclusive with Repair)
        let _download_lock = match crate::services::get_global_concurrency_manager()
            .acquire(
                syncify_core_domain::LockScope::Download(track_id),
                Some(&format!("dl-q{}", queue_id)),
                None,
            )
            .await
        {
            Ok(g) => g,
            Err(e) => {
                // #828: otra operación sobre la misma pista (otra descarga,
                // una reparación) aún tiene el lock. No es un fallo de la
                // descarga: la fila vuelve a la cola y se reintenta sola.
                let err_msg = format!("ConcurrencyTimeout: Failed to acquire download lock: {}", e);
                tracing::warn!("[Worker] Queue item {}: {}", queue_id, err_msg);
                self.requeue_row_for_lock_timeout(queue_id, &err_msg).await;
                return AttemptOutcome::Finished;
            }
        };

        // Emit started event
        self.emit_progress(DownloadProgressEvent {
            queue_id,
            track_id,
            title: effective_title.clone(),
            artist: effective_artist.clone(),
            status: "started".to_string(),
            progress_percent: 0.0,
            message: Some(format!(
                "Starting download{}...",
                s_name
                    .as_deref()
                    .map(|s| format!(" via {}", s))
                    .unwrap_or_default()
            )),
            bytes_downloaded: 0,
            total_bytes: None,
            percent: Some(0.0),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "started".to_string(),
            terminal: false,
            phase_timings: None,
        });

        self.mark_downloading(queue_id).await;

        let is_allowed_fallback = allow_fb.unwrap_or(0) != 0;
        let is_smart_studio = smart_studio.unwrap_or(0) != 0;

        // D05 (#117): `fallback_action` de Ajustes manda de verdad en el
        // worker, que hoy lo ignoraba. 'skip' = estricto: la calidad pedida
        // no disponible falla; 'try_next' (default) degrada con aviso
        // declarado. El job sin `allow_fallback` es estricto por sí mismo:
        // la política efectiva es la conjunción de ambos.
        let fallback_action_raw: Option<(String,)> =
            sqlx::query_as("SELECT fallback_action FROM folder_settings WHERE id = 1")
                .fetch_optional(&self.db)
                .await
                .ok()
                .flatten();
        let strict_from_settings = fallback_action_raw
            .as_ref()
            .is_some_and(|(v,)| v.trim().eq_ignore_ascii_case("skip"));
        let strict_quality = strict_from_settings || !is_allowed_fallback;

        // Solo es un lock roto si la fila nombra un proveedor sin identidad en
        // él. Las filas de job no fijan fuente: el resolver la elige.
        let names_provider = s_name.as_deref().is_some_and(|s| !s.trim().is_empty());
        if !is_allowed_fallback
            && !is_smart_studio
            && names_provider
            && s_track_id.as_deref().unwrap_or("").trim().is_empty()
        {
            let err_msg =
                "SourceIdentityMissing: No locked service_track_id and allow_fallback=false"
                    .to_string();
            tracing::warn!("[Worker] Rejecting queue item {}: {}", queue_id, err_msg);
            self.mark_permanent_failure(queue_id, "failed", &err_msg)
                .await;
            self.emit_progress(DownloadProgressEvent {
                queue_id,
                track_id,
                title: effective_title.clone(),
                artist: effective_artist.clone(),
                status: "failed".to_string(),
                progress_percent: 0.0,
                message: Some(err_msg.clone()),
                bytes_downloaded: 0,
                total_bytes: None,
                percent: None,
                instant_kbps: 0.0,
                average_kbps: 0.0,
                phase: "failed".to_string(),
                terminal: true,
                phase_timings: None,
            });
            return AttemptOutcome::Finished;
        }

        // Get full track metadata for fallback / enrichment
        let query_result = sqlx::query_as::<_, TrackMeta>(
            r#"
            SELECT
                t.title, t.isrc, t.duration_ms,
                t.track_number, t.disc_number, NULL as total_tracks,
                a.title as album_name, a.release_date,
                ts.service_track_id as spotify_id,
                (SELECT GROUP_CONCAT(ar.name, ', ') FROM track_artists ta
                 JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = t.id) as artist_name,
                (SELECT ar.name FROM track_artists ta
                 JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = t.id LIMIT 1) as album_artist,
                t.musicbrainz_id,
                t.acoustid_fingerprint
            FROM tracks t
            LEFT JOIN albums a ON a.id = t.album_id
            LEFT JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (
                SELECT id FROM services WHERE name = 'spotify' LIMIT 1
            )
            WHERE t.id = ?
            "#
        )
        .bind(track_id)
        .fetch_optional(&self.db)
        .await;

        let track_meta = match query_result {
            Ok(meta) => meta,
            Err(e) => {
                tracing::error!("Failed to fetch track metadata for {}: {}", track_id, e);
                None
            }
        };

        // WF-RES-01: la decisión se resuelve AQUÍ, justo antes de la red, desde
        // el resolver único. El preflight solo presenta su resolución como
        // propuesta; esta llamada es la selección real que corre. Por eso unas
        // preferencias que cambiaron entre encolar y ejecutar se recogen aquí en
        // vez de ignorarse en silencio.
        //
        // El resolver devuelve el plan completo (primaria + alternativas
        // ordenadas). Solo la primaria entra en esta petición; las alternativas
        // viajan en el plan y las consume el orquestador en su re-resolución
        // explícita tras un fallo clasificado.
        let locked_track_source_id = crate::download::resolve_locked_track_source_id(
            &self.db,
            track_id,
            s_name.as_deref(),
            s_track_id.as_deref(),
        )
        .await;

        let resolver_intent = crate::download::DownloadIntent {
            canonical_track_id: track_id,
            // Fuente y destino son selectores distintos (D04): la fila de cola
            // aporta la identidad de la fuente; el destino preferido y la cuenta
            // vienen del job. El lock histórico solo se aplica sin fallback.
            requested_service: if is_allowed_fallback {
                None
            } else {
                s_name.clone()
            },
            destination_service: destination_service.clone(),
            source_service: s_name.clone(),
            requested_quality: q_pref.clone(),
            strict_quality,
            allow_fallback: is_allowed_fallback,
            locked_track_source_id,
            preferred_account_id,
        };
        // #860: la fuente es el lanzamiento original de una pista de compilación;
        // la verificación de la entrega la juzga contra ese ítem.
        let mut refined_original: Option<(String, String)> = None;
        // Un servicio sin ninguna sesión válida no entra en el plan.
        let disconnected = crate::services::session_verdict::stopped_services(&self.db).await;
        let exclusions =
            exclude_services(&self.db, &retry.exclusions, track_id, &disconnected).await;
        let (quality, resolution_plan, live_dispatch_identity) =
            match crate::download::resolve_download_plan(&self.db, &resolver_intent, &exclusions)
                .await
            {
                Ok(plan) => {
                    // #829/#830: el plan lee solo `track_sources`. Salvo que el
                    // usuario fijara la fuente de forma explícita (destino del
                    // job, o un proveedor con el fallback prohibido), se
                    // pregunta a los catálogos por un proveedor de mayor
                    // prioridad y por el lanzamiento original del artista.
                    let source_pinned = destination_service
                        .as_deref()
                        .is_some_and(|service| !service.trim().is_empty())
                        || (!is_allowed_fallback && names_provider);
                    // #939: tras un rechazo del gate no se refina otra vez: el
                    // refinamiento ya eligió en el primer intento y su búsqueda
                    // no conoce los ítems rechazados. Manda el plan sin ellos.
                    let refined = match track_meta.as_ref() {
                        Some(meta) if !source_pinned && retry.last.is_none() => {
                            crate::download::source_refinement::refine_plan_source(
                                &self.db,
                                &crate::download::source_refinement::RefineTrack {
                                    title: effective_title.clone(),
                                    artist: effective_artist.clone(),
                                    album: meta.album_name.clone(),
                                    isrc: meta.isrc.clone().or_else(|| t_isrc.clone()),
                                    duration_ms: meta.duration_ms.unwrap_or(0),
                                    track_number: meta.track_number,
                                },
                                &resolver_intent,
                                &plan,
                            )
                            .await
                        }
                        _ => None,
                    };
                    let (plan, refined_identity) = match refined {
                        Some(refined) => {
                            if refined.original_release {
                                refined_original = Some((
                                    refined.service_name.clone(),
                                    refined.service_track_id.clone(),
                                ));
                            }
                            (
                                refined.plan,
                                Some((refined.service_name, refined.service_track_id)),
                            )
                        }
                        None => (plan, None),
                    };
                    let quality = plan.quality.effective.clone();
                    // Registro libre de credenciales: pista, cuenta cuando se
                    // resolvió, calidad e identidad. Sin token ni payloads.
                    if let Some(log) = plan.log(0) {
                        if let Some(account_id) = log.account_id {
                            tracing::info!(
                                queue_id,
                                canonical_track_id = log.canonical_track_id,
                                service = %log.service_name,
                                service_track_id = %log.service_track_id,
                                account_id,
                                effective_quality = %log.effective_quality,
                                candidate_tier = %log.candidate_tier,
                                alternatives = plan.candidates.len().saturating_sub(1),
                                "[WF-RES-01] Resolved download plan (single decision)"
                            );
                        } else {
                            tracing::info!(
                                queue_id,
                                canonical_track_id = log.canonical_track_id,
                                service = %log.service_name,
                                service_track_id = %log.service_track_id,
                                effective_quality = %log.effective_quality,
                                candidate_tier = %log.candidate_tier,
                                "[WF-RES-01] Resolved download plan (no account bound)"
                            );
                        }
                    }
                    (quality, Some(plan), refined_identity)
                }
                Err(resolution_error) => {
                    // Punto 3 — resolución viva verificada: el resolver solo lee
                    // `track_sources`. Una pista catálogo-solo (Spotify) puede
                    // existir en Qobuz/Tidal sin fila local, y eso NO es "no hay
                    // fuente" hasta comprobarlo. Antes de marcar el ítem como
                    // fallo permanente se busca UNA vez en los catálogos (el
                    // mismo core verificado del preflight S197, por ISRC y luego
                    // por metadatos) y, si encuentra una fuente, se vuelve a
                    // resolver el plan. Sin coincidencia verificada no se
                    // inventa nada: el fallo sigue siendo el del resolver.
                    // #939: tras un rechazo del gate, una fila con un ítem fijado
                    // y el fallback apagado no sustituye ese ítem por búsqueda,
                    // tampoco desde Smart Studio: la fila falla con el veredicto.
                    let pinned_item_after_rejection = retry.last.is_some()
                        && !is_allowed_fallback
                        && s_track_id
                            .as_deref()
                            .is_some_and(|id| !id.trim().is_empty());
                    let live_resolution = if !pinned_item_after_rejection
                        && should_live_resolve_missing_source(
                            &resolution_error,
                            track_meta.as_ref().is_some_and(|meta| {
                                meta.isrc
                                    .as_deref()
                                    .is_some_and(|isrc| !isrc.trim().is_empty())
                                    || (meta.artist_name.is_some() && meta.duration_ms.is_some())
                            }),
                            // Sin proveedor pedido, buscar la fuente no es un
                            // fallback: no hay nada que sustituir.
                            is_allowed_fallback || resolver_intent.requested_service.is_none(),
                            is_smart_studio,
                        ) {
                        match track_meta.as_ref() {
                            Some(meta) => {
                                resolve_plan_with_catalog_source(
                                    &self.db,
                                    track_id,
                                    meta,
                                    &resolver_intent,
                                    &exclusions,
                                    &retry.rejected,
                                )
                                .await
                            }
                            None => None,
                        }
                    } else {
                        None
                    };
                    let (live_plan, live_error) = match live_resolution {
                        Some(Ok(plan)) => (Some(plan), None),
                        Some(Err(error)) => (None, Some(error)),
                        None => (None, None),
                    };

                    // #939: tras un rechazo del gate, sin otro candidato la fila
                    // falla con el veredicto del gate, no con «sin fuente».
                    if live_plan.is_none() && retry.last.is_some() {
                        self.fail_after_rejected_candidates(
                            queue_id,
                            track_id,
                            &effective_title,
                            &effective_artist,
                            retry,
                        )
                        .await;
                        return AttemptOutcome::Finished;
                    }

                    // Sin destino entre lo consultado, pero hay un servicio que
                    // no se pudo consultar: la fila espera, no se da por
                    // perdida.
                    // Cuentan los que estaban parados al resolver, aunque ya se
                    // hayan recuperado (la fila vuelve a resolverse entera), y
                    // los que se hayan parado mientras se buscaba.
                    let mut unasked = disconnected.clone();
                    for service in
                        crate::services::session_verdict::stopped_services(&self.db).await
                    {
                        if !unasked.contains(&service) {
                            unasked.push(service);
                        }
                    }
                    // Sin fallback el trabajo solo puede usar un servicio: el
                    // destino del job manda sobre el de la fuente.
                    let only = destination_service
                        .as_deref()
                        .filter(|service| !is_allowed_fallback && !service.trim().is_empty())
                        .or(resolver_intent.requested_service.as_deref())
                        .filter(|service| !service.trim().is_empty());
                    unasked.retain(|service| {
                        only.is_none_or(|only| only.eq_ignore_ascii_case(service))
                    });
                    if live_plan.is_none() && !unasked.is_empty() {
                        self.wait_for_reconnect(queue_id, track_id, &unasked).await;
                        return AttemptOutcome::Finished;
                    }

                    if let Some(plan) = live_plan {
                        let quality = plan.quality.effective.clone();
                        let dispatch_identity = plan
                            .primary()
                            .map(|c| (c.service_name.clone(), c.service_track_id.clone()));
                        if let Some(log) = plan.log(0) {
                            if let Some(account_id) = log.account_id {
                                tracing::info!(
                                    queue_id,
                                    canonical_track_id = log.canonical_track_id,
                                    service = %log.service_name,
                                    service_track_id = %log.service_track_id,
                                    account_id,
                                    effective_quality = %log.effective_quality,
                                    candidate_tier = %log.candidate_tier,
                                    alternatives = plan.candidates.len().saturating_sub(1),
                                    "[WF-RES-01] Resolved download plan (live ISRC resolution)"
                                );
                            } else {
                                tracing::info!(
                                    queue_id,
                                    canonical_track_id = log.canonical_track_id,
                                    service = %log.service_name,
                                    service_track_id = %log.service_track_id,
                                    effective_quality = %log.effective_quality,
                                    candidate_tier = %log.candidate_tier,
                                    alternatives = plan.candidates.len().saturating_sub(1),
                                    "[WF-RES-01] Resolved download plan (live ISRC resolution, no account bound)"
                                );
                            }
                        }
                        (quality, Some(plan), dispatch_identity)
                    } else if let Some(reason) =
                        skipped_track_reason(&resolution_error, live_error.as_ref())
                    {
                        // Una pista sin destino utilizable se omite: no es un
                        // fallo de descarga. Si la resolución viva encontró una
                        // fuente pero ninguna cuenta la enruta, el motivo nombra
                        // el servicio y la causa (#545), no «solo catálogo».
                        // Bloqueada por la cuenta (suscripción vencida, cuenta
                        // desactivada) queda `failed`, no cancelada: al arreglar
                        // la cuenta, «Retry» la vuelve a encolar.
                        let account_blocked =
                            skip_is_account_blocked(&resolution_error, live_error.as_ref());
                        if account_blocked {
                            self.mark_account_unavailable(queue_id, reason).await;
                        } else {
                            self.mark_no_provider(queue_id, job_id, reason).await;
                        }
                        self.emit_progress(DownloadProgressEvent {
                            queue_id,
                            track_id,
                            title: effective_title.clone(),
                            artist: effective_artist.clone(),
                            status: if account_blocked { "failed" } else { "skipped" }.to_string(),
                            progress_percent: 0.0,
                            message: Some(reason.to_string()),
                            bytes_downloaded: 0,
                            total_bytes: None,
                            percent: None,
                            instant_kbps: 0.0,
                            average_kbps: 0.0,
                            phase: if account_blocked { "failed" } else { "skipped" }.to_string(),
                            terminal: true,
                            phase_timings: None,
                        });
                        return AttemptOutcome::Finished;
                    } else if s_track_id
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty())
                    {
                        // A queued item with an explicit provider identity must never
                        // bypass failed identity/account/quality resolution and search
                        // for a different edition through the legacy ad-hoc path.
                        let reason = format!("{:?}", resolution_error);
                        self.mark_permanent_failure(queue_id, "failed", &reason)
                            .await;
                        return AttemptOutcome::Finished;
                    } else {
                        // Only a genuinely ad-hoc item without an identity can use
                        // the legacy resolver until every ED-04 boundary is verified.
                        let legacy = self
                            .resolve_effective_download_quality(
                                queue_id,
                                s_name.as_deref(),
                                q_pref.as_deref(),
                            )
                            .await;
                        tracing::debug!(
                            queue_id,
                            canonical_track_id = track_id,
                            reason = %format!("{:?}", resolution_error),
                            "[WF-RES-01] Resolver produced no plan; falling back to legacy quality resolution"
                        );
                        (legacy, None, None)
                    }
                }
            };

        // D04: la cuenta elegida por el resolver se persiste en la fila para que
        // la entrega y la evidencia (`download_entitlements`) sean atribuibles.
        if let Some(account_id) = resolution_plan
            .as_ref()
            .and_then(|plan| plan.primary())
            .and_then(|candidate| candidate.account.as_ref())
            .map(|account| account.account_id)
        {
            let _ = crate::db::write_or_log(
                "worker_persist_resolved_account",
                sqlx::query(
                    "UPDATE download_queue SET resolved_account_id = ? \
                     WHERE id = ? AND status = 'downloading'",
                )
                .bind(account_id)
                .bind(queue_id)
                .execute(&self.db),
            )
            .await;
        }

        // Punto 3: la petición viaja con la identidad del candidato primario.
        // Cubre la resolución viva por ISRC y también el destino preferido del
        // job: el orquestador despacha por `service_name` y los adaptadores
        // exigen que petición y plan coincidan.
        let plan_dispatch_identity = resolution_plan
            .as_ref()
            .and_then(|plan| plan.primary())
            .map(|candidate| {
                (
                    candidate.service_name.clone(),
                    candidate.service_track_id.clone(),
                )
            });
        let dispatch_method = if live_dispatch_identity.is_some() {
            "catalog_search"
        } else {
            "exact_locked_source"
        };
        let (s_name, s_track_id) = match live_dispatch_identity.or(plan_dispatch_identity) {
            Some((service_name, service_track_id)) => (Some(service_name), Some(service_track_id)),
            None => (s_name, s_track_id),
        };

        // #664: la ruta que se va a intentar, por si el proveedor falla.
        let dispatched_route = AttemptedRoute {
            effective_service: s_name.clone(),
            effective_service_track_id: s_track_id.clone(),
            match_method: s_track_id.as_ref().map(|_| dispatch_method.to_string()),
            release_id: s_album_id.clone(),
            release_title: None,
        };

        // #939: el ítem ya lo rechazó el gate en un intento anterior de esta
        // misma fila (p. ej. la edición fijada vuelve a ser la primaria): no se
        // baja otra vez; la fila falla con el veredicto que ya tiene.
        if let (Some(service), Some(item_id)) = (s_name.as_deref(), s_track_id.as_deref()) {
            if retry.was_rejected(service, item_id) {
                self.fail_after_rejected_candidates(
                    queue_id,
                    track_id,
                    &effective_title,
                    &effective_artist,
                    retry,
                )
                .await;
                return AttemptOutcome::Finished;
            }
        }

        // #871: el gate de entrega ya rechazó este mismo ítem para esta pista en
        // otra fila: no se baja el fichero completo otra vez para el mismo
        // veredicto. El fallo es terminal y remite a la fila anterior.
        if let (Some(service), Some(item_id)) = (s_name.as_deref(), s_track_id.as_deref()) {
            if delivery_already_rejected_for_item(&self.db, queue_id, track_id, service, item_id)
                .await
            {
                let err_msg = "DeliveryVerificationFailed: this item was already rejected by the delivery verification on an earlier queue row for the same track; not downloaded again".to_string();
                tracing::warn!(queue_id, "{}", err_msg);
                self.mark_permanent_failure_with_route(
                    queue_id,
                    "failed",
                    &err_msg,
                    &dispatched_route,
                )
                .await;
                self.emit_progress(DownloadProgressEvent {
                    queue_id,
                    track_id,
                    title: effective_title.clone(),
                    artist: effective_artist.clone(),
                    status: "failed".to_string(),
                    progress_percent: 0.0,
                    message: Some(err_msg),
                    bytes_downloaded: 0,
                    total_bytes: None,
                    percent: None,
                    instant_kbps: 0.0,
                    average_kbps: 0.0,
                    phase: "failed".to_string(),
                    terminal: true,
                    phase_timings: None,
                });
                return AttemptOutcome::Finished;
            }
        }

        let output_dir = self.resolve_download_output_dir().await;
        let operation_id = format!("op-{}", uuid::Uuid::new_v4());
        self.record_staging_path(queue_id, &output_dir).await;

        // BD-9: open the persistent recovery journal for this download BEFORE any
        // bytes move. If the process dies mid-transfer, startup reconciliation
        // finds this entry, purges the `.part` file and re-queues the item.
        let journal = crate::services::operation_recovery::DownloadJournal::start(
            &self.db,
            &crate::services::operation_recovery::DownloadJournalParams {
                operation_id: operation_id.clone(),
                queue_id,
                track_id,
                provider: s_name.clone(),
                input_identity: s_track_id
                    .clone()
                    .map(|id| format!("service_track_id={}", id))
                    .or_else(|| t_isrc.clone().map(|isrc| format!("isrc={}", isrc))),
                output_dir: output_dir.clone(),
                allow_fallback: is_allowed_fallback,
            },
        )
        .await;
        if let Some(ref j) = journal {
            j.checkpoint_transfer(Some("transfer started")).await;
        }

        // La descarga escribe la letra del proveedor sobre la fila antigua.
        if let Err(error) =
            crate::services::lyrics_versions::archive_user_lyrics(&self.db, track_id).await
        {
            tracing::warn!(track_id, %error, "The user's lyrics could not be set aside before the download");
        }

        // #891: volver a descargar una pista escribe encima de su fichero; si la
        // entrega nueva no vale, el anterior vuelve a su sitio.
        let this = Self {
            previous: crate::download::previous_delivery::PreviousDelivery::protect(
                &self.db,
                std::path::Path::new(&output_dir),
                track_id,
            )
            .await
            .map(Arc::new),
            previous_lyrics: Arc::new(
                crate::services::lyrics_timing::PreviousTiming::of_track(&self.db, track_id)
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!(track_id, %error, "The times of the current lyrics could not be read");
                        Default::default()
                    }),
            ),
            ..self.clone()
        };

        // A multi-candidate failure cannot identify its rejecting account.
        let attributable_account_id = resolution_plan.as_ref().and_then(|plan| {
            if plan.candidates.len() == 1 {
                plan.candidates
                    .first()
                    .and_then(|candidate| candidate.account.as_ref().map(|a| a.account_id))
            } else {
                None
            }
        });
        // D05: lo que el catálogo promete para el gate de verificación se
        // captura antes de que `track_meta` se mueva a la rama primaria.
        let expected_delivery = crate::download::verification::ExpectedDelivery {
            title: effective_title.clone(),
            artist: effective_artist.clone(),
            album: track_meta
                .as_ref()
                .and_then(|meta| meta.album_name.clone())
                .filter(|album| !album.trim().is_empty()),
            track_number: track_meta
                .as_ref()
                .and_then(|meta| meta.track_number)
                .map(i64::from),
            disc_number: track_meta
                .as_ref()
                .and_then(|meta| meta.disc_number)
                .map(i64::from),
            isrc: t_isrc
                .clone()
                .or_else(|| track_meta.as_ref().and_then(|meta| meta.isrc.clone())),
            catalog_duration_ms: track_meta.as_ref().and_then(|meta| meta.duration_ms),
        };
        let mut cover_expected = false;
        let result: Result<crate::download::DownloadResult, String> = if let Some(meta) = track_meta
        {
            // Create download request with locked source identity
            let request = crate::download::DownloadRequest {
                item_id: queue_id.to_string(),
                canonical_track_id: Some(track_id),
                queue_id: Some(queue_id),
                operation_id: Some(operation_id.clone()),
                isrc: t_isrc.or_else(|| meta.isrc.clone()),
                musicbrainz_recording_id: meta.musicbrainz_id.clone(),
                acoustid_fingerprint: meta.acoustid_fingerprint.clone(),
                spotify_id: meta.spotify_id.clone(),
                service_name: s_name.clone(),
                service_track_id: s_track_id.clone(),
                service_album_id: s_album_id.clone(),
                track_name: effective_title.clone(),
                artist_name: effective_artist.clone(),
                album_name: t_album.or(meta.album_name).unwrap_or_default(),
                album_artist: meta.album_artist.clone(),
                duration_ms: meta.duration_ms.unwrap_or(0),
                track_number: meta.track_number.unwrap_or(1),
                disc_number: meta.disc_number.unwrap_or(1),
                total_tracks: meta.total_tracks.unwrap_or(1),
                release_date: meta.release_date.clone(),
                cover_url: None,
                output_dir: output_dir.clone(),
                quality: quality.clone(),
                embed_lyrics,
                embed_artwork,
                artifact_policy,
                smart_studio_origin: is_smart_studio,
                allow_fallback: is_allowed_fallback,
                strict_quality,
                resolution_plan,
            };

            cover_expected = has_cover_url(request.cover_url.as_deref());

            tracing::info!(
                operation_id = %operation_id,
                canonical_track_id = track_id,
                provider = ?request.service_name,
                "[Worker] Processing item {} (album='{}', allow_fallback={})",
                queue_id, request.album_name, request.allow_fallback
            );

            // Use the Rust download orchestrator with SQLite active account resolution
            let orchestrator =
                crate::download::DownloadOrchestrator::new().with_db(self.db.clone());

            Box::pin(orchestrator.download_track_cancellable(&request, Some(&cancel_token)))
                .await
                .map_err(|e| e.to_string())
        } else if !effective_title.is_empty() {
            let request = crate::download::DownloadRequest {
                item_id: queue_id.to_string(),
                canonical_track_id: Some(track_id),
                queue_id: Some(queue_id),
                operation_id: Some(operation_id.clone()),
                isrc: t_isrc,
                musicbrainz_recording_id: None,
                acoustid_fingerprint: None,
                spotify_id: None,
                service_name: s_name.clone(),
                service_track_id: s_track_id.clone(),
                service_album_id: s_album_id.clone(),
                track_name: effective_title.clone(),
                artist_name: effective_artist.clone(),
                album_name: t_album.unwrap_or_default(),
                album_artist: None,
                duration_ms: 0,
                track_number: 1,
                disc_number: 1,
                total_tracks: 1,
                release_date: None,
                cover_url: None,
                output_dir: output_dir.clone(),
                quality,
                embed_lyrics,
                embed_artwork,
                artifact_policy,
                smart_studio_origin: smart_studio.unwrap_or(0) != 0,
                allow_fallback: allow_fb.unwrap_or(0) != 0,
                strict_quality,
                // Mismo plan que la rama primaria: esta rama solo se alcanza
                // cuando la fila de pista no tiene metadatos (`track_meta` fue
                // None), así que el resolutor no tenía nada que resolver.
                resolution_plan,
            };

            cover_expected = has_cover_url(request.cover_url.as_deref());

            tracing::info!(
                operation_id = %operation_id,
                canonical_track_id = track_id,
                provider = ?request.service_name,
                "[Worker] Processing ad-hoc item {} (album='{}', allow_fallback={})",
                queue_id, request.album_name, request.allow_fallback
            );

            let orchestrator =
                crate::download::DownloadOrchestrator::new().with_db(self.db.clone());

            Box::pin(orchestrator.download_track_cancellable(&request, Some(&cancel_token)))
                .await
                .map_err(|e| e.to_string())
        } else {
            Err("Track metadata not found in database".to_string())
        };

        // Update status based on result
        match result {
            Ok(mut download_result) => {
                let file_path = download_result.file_path.clone();
                let service = download_result.service.clone();
                let bit_depth = download_result.bit_depth;
                let sample_rate = download_result.sample_rate;

                // La duración que mandó el proveedor, antes de que el recorte o
                // las etiquetas de ReplayGain invaliden la instantánea.
                if download_result.physical_audio.is_none() {
                    download_result.physical_audio =
                        crate::download::file_io::inspect_audio(std::path::Path::new(&file_path))
                            .await;
                }
                let delivered_duration_secs = download_result
                    .physical_audio
                    .as_ref()
                    .and_then(|physical| physical.duration_secs);
                // ADR-0030: solo si el usuario lo pidió. Con las etiquetas ya
                // escritas y antes del gate y del ledger, que miden el fichero
                // que se queda.
                let edge_trim = crate::services::silence_trimmer::trim_new_download(
                    &self.db,
                    std::path::Path::new(&file_path),
                )
                .await;
                download_result.edge_trim = Some(edge_trim);
                // D05: el silencio recortado es una diferencia legítima frente
                // a la duración del catálogo; el gate lo descuenta en vez de
                // fallar un fichero correcto.
                let trimmed_silence_secs = (edge_trim.start_ms + edge_trim.end_ms) as f64 / 1000.0;
                if trimmed_silence_secs > 0.0 {
                    download_result.physical_audio = None;
                }

                // ReplayGain de descargas: antes del gate, para que verifique
                // el fichero definitivo. Nunca falla la descarga.
                if crate::services::download_replaygain::apply_to_new_download(
                    &self.db,
                    track_id,
                    std::path::Path::new(&file_path),
                )
                .await
                {
                    download_result.physical_audio = None;
                }

                // BD-9: the physical file is now at its final library path. Record it
                // as the expected output so a crash before/inside mark_complete is
                // repaired by reconciliation as ReconcileDbOnly, not as a lost transfer.
                if let Some(ref j) = journal {
                    j.checkpoint_promoted(&file_path, Some(&format!("promoted via {}", service)))
                        .await;
                    j.checkpoint_persist(Some("writing downloads ledger")).await;
                }

                // Physical file verification before marking complete: never mark a track as downloaded if not on disk
                let file_exists_and_valid = match tokio::fs::metadata(&file_path).await {
                    Ok(m) => m.is_file() && m.len() > 0,
                    Err(_) => false,
                };
                if !file_exists_and_valid {
                    let err_msg = format!(
                        "FileVerificationFailed: Downloaded audio file not found on disk or empty at '{}'",
                        file_path
                    );
                    tracing::error!(queue_id, "{}", err_msg);
                    let route = AttemptedRoute::from_result(&download_result);
                    self.mark_permanent_failure_with_route(queue_id, "failed", &err_msg, &route)
                        .await;
                    self.emit_progress(DownloadProgressEvent {
                        queue_id,
                        track_id,
                        title: effective_title.clone(),
                        artist: effective_artist.clone(),
                        status: "failed".to_string(),
                        progress_percent: 0.0,
                        message: Some(err_msg.clone()),
                        bytes_downloaded: 0,
                        total_bytes: None,
                        percent: None,
                        instant_kbps: 0.0,
                        average_kbps: 0.0,
                        phase: "failed".to_string(),
                        terminal: true,
                        phase_timings: None,
                    });
                    if let Some(ref j) = journal {
                        j.fail(&err_msg, true).await;
                    }
                    return AttemptOutcome::Finished;
                }

                // D05 (#117): gate de verificación de entrega ANTES de
                // `complete`. Duración física dentro de tolerancia frente al
                // catálogo, tags releídos y portada válida (cuando se pidió
                // incrustarla); la política de calidad estricta rechaza aquí
                // la entrega por debajo de lo pedido. Si falla: fallo de
                // verificación y el ledger de `downloads` NO se escribe.
                // D16: el hook decide por cabecera (`is_mp3_file`), no por
                // extensión; el gate usa la misma señal. Hoy este worker no
                // recibe portada (`cover_url: None` en sus dos ramas): exigir
                // APIC aquí rechazaría una entrega correcta. El escritor sí
                // soporta APIC y el hook lo incrusta si un adaptador
                // (D11/D12) aporta la URL.
                let is_mp3 = crate::download::id3_writer::is_mp3_file(std::path::Path::new(
                    &download_result.file_path,
                ));
                let require_cover = require_cover_art(embed_artwork, is_mp3, cover_expected);
                // #860/#871: la fila del catálogo es de una compilación o de un
                // «Various Artists» y la entrega vino del álbum original del
                // artista, por el refinamiento, por la resolución viva por ISRC o
                // por la fuente bloqueada: álbum, pista e ISRC se comprueban
                // contra el ítem entregado, y la identidad de la grabación (ISRC
                // o título y duración) sigue siendo gate.
                let catalog_is_compilation = refined_original.is_some()
                    || crate::download::source_refinement::library_album_is_compilation(
                        &self.db, track_id,
                    )
                    .await;
                let expected_delivery = if should_apply_catalog_exception(
                    catalog_is_compilation,
                    download_result.item_release_kind,
                ) {
                    crate::download::verification::expected_for_compilation_catalog(
                        &expected_delivery,
                        &crate::download::verification::ChosenOriginal {
                            title: download_result.title.clone(),
                            album: download_result.album.clone(),
                            track_number: Some(i64::from(download_result.track_number)),
                            isrc: download_result.item_isrc.clone(),
                            artist: Some(download_result.artist.clone()),
                            duration_secs: delivered_duration_secs,
                        },
                    )
                } else {
                    expected_delivery
                };
                let delivery_gate = this
                    .verify_then_complete_detailed(
                        queue_id,
                        &download_result,
                        expected_delivery,
                        require_cover,
                        strict_quality,
                        trimmed_silence_secs,
                    )
                    .await;
                let delivery_outcome = match delivery_gate {
                    Ok((_, outcome)) => outcome,
                    Err(GateFailure { reason, review }) => {
                        let err_msg = format!("DeliveryVerificationFailed: {}", reason);
                        let route = AttemptedRoute::from_result(&download_result);
                        // #939 (punto 1): si el veredicto dice que ESTE fichero
                        // no es la pista y queda presupuesto, se excluye el ítem
                        // y se prueba el siguiente candidato antes de fallar.
                        let items = rejected_items(
                            route.effective_service.as_deref(),
                            route.effective_service_track_id.as_deref(),
                            download_result.item_service_track_id.as_deref(),
                        );
                        // El entregado (primero de la lista) ya rechazado en
                        // otro intento: el mismo fichero, sin nada nuevo que probar.
                        let next_candidate = items.first().is_some_and(|(service, item)| {
                            gate_rejection_tries_next_candidate(&reason)
                                && retry.can_try_another()
                                && !retry.was_rejected(service, item)
                        });
                        if next_candidate {
                            tracing::warn!(
                                queue_id,
                                excluded = ?items,
                                "[939] {}; trying the next candidate",
                                err_msg
                            );
                            self.emit_progress(DownloadProgressEvent {
                                queue_id,
                                track_id,
                                title: effective_title.clone(),
                                artist: effective_artist.clone(),
                                status: "started".to_string(),
                                progress_percent: 0.0,
                                message: Some(format!(
                                    "Delivery rejected ({reason}); trying the next candidate"
                                )),
                                bytes_downloaded: 0,
                                total_bytes: None,
                                percent: Some(0.0),
                                instant_kbps: 0.0,
                                average_kbps: 0.0,
                                phase: "started".to_string(),
                                terminal: false,
                                phase_timings: None,
                            });
                            if let Some(ref j) = journal {
                                j.fail(&err_msg, true).await;
                            }
                            return AttemptOutcome::NextCandidate {
                                items,
                                rejection: GateRejection {
                                    error: err_msg,
                                    route,
                                    review,
                                },
                            };
                        }
                        let err_msg = with_candidates_tried(&err_msg, retry.tried + 1, false);
                        // #939 (puntos 3 y 4): sin otro candidato, una entrega
                        // dudosa en cuarentena va a Reviews. Manda la primera
                        // (la del plan) sobre la de este intento.
                        let err_msg = match retry.held_review.as_deref().or(review.as_deref()) {
                            Some(held) => {
                                self.send_to_reviews(
                                    queue_id, track_id, title, artist, held, err_msg,
                                )
                                .await
                            }
                            None => err_msg,
                        };
                        tracing::error!(queue_id, "{}", err_msg);
                        self.mark_permanent_failure_with_route(
                            queue_id, "failed", &err_msg, &route,
                        )
                        .await;
                        self.emit_progress(DownloadProgressEvent {
                            queue_id,
                            track_id,
                            title: effective_title.clone(),
                            artist: effective_artist.clone(),
                            status: "failed".to_string(),
                            progress_percent: 0.0,
                            message: Some(err_msg.clone()),
                            bytes_downloaded: 0,
                            total_bytes: None,
                            percent: None,
                            instant_kbps: 0.0,
                            average_kbps: 0.0,
                            phase: "failed".to_string(),
                            terminal: true,
                            phase_timings: None,
                        });
                        if let Some(ref j) = journal {
                            j.fail(&err_msg, true).await;
                        }
                        return AttemptOutcome::Finished;
                    }
                };

                if let CompletionOutcome::Requeued(message) = delivery_outcome {
                    // #609: la fila volvió a la cola por el bloqueo de SQLite;
                    // no hay entrega registrada, así que el journal no se cierra
                    // como «download complete» y la continuación de éxito no
                    // corre. El claim existente retoma la fila con el reintento.
                    tracing::warn!(
                        queue_id,
                        "[609] completion requeued after a SQLite lock; success continuation skipped"
                    );
                    self.emit_progress(DownloadProgressEvent {
                        queue_id,
                        track_id,
                        title: title.to_string(),
                        artist: artist.to_string(),
                        status: "queued".to_string(),
                        progress_percent: 0.0,
                        message: Some(message.to_string()),
                        bytes_downloaded: 0,
                        total_bytes: None,
                        percent: None,
                        instant_kbps: 0.0,
                        average_kbps: 0.0,
                        phase: "queued".to_string(),
                        terminal: false,
                        phase_timings: None,
                    });
                    if let Some(ref j) = journal {
                        j.fail(message, false).await;
                    }
                    return AttemptOutcome::Finished;
                }
                if let CompletionOutcome::Unrecorded(message) = delivery_outcome {
                    self.emit_failure(queue_id, track_id, title, artist, &message)
                        .await;
                    if let Some(ref j) = journal {
                        j.fail(&message, true).await;
                    }
                    return AttemptOutcome::Finished;
                }

                // #872: entregado el lanzamiento original de una pista de compilación,
                // la pista de la biblioteca pasa al álbum original del artista y deja
                // de contar bajo «Various Artists».
                if let Some((_, original_id)) = &refined_original {
                    if download_result
                        .effective_service_track_id
                        .as_deref()
                        .is_none_or(|delivered| delivered == original_id.as_str())
                    {
                        if let Err(e) =
                            crate::download::source_refinement::reassociate_to_original_album(
                                &self.db,
                                track_id,
                                &download_result.album,
                                Some(download_result.track_number),
                                Some(download_result.disc_number),
                            )
                            .await
                        {
                            tracing::warn!(
                                queue_id,
                                track_id,
                                error = %e,
                                "[872] Could not re-associate the track to the original album"
                            );
                        }
                    }
                }

                // La ganancia de álbum necesita la pista ya en el ledger.
                crate::services::download_replaygain::refresh_album_gain(&self.db, track_id).await;

                self.schedule_bpm_postprocess(queue_id, track_id).await;

                // BD-9: cerrar la entrada del journal. Sin esto la operación
                // quedaba 'persisting' para siempre y el reconcilador la trataba
                // como interrumpida en el siguiente arranque.
                if let Some(ref j) = journal {
                    j.commit(Some("download complete")).await;
                }

                let file_size = tokio::fs::metadata(&file_path).await.map(|m| m.len()).ok();
                self.schedule_manifest(output_dir.clone());
                let is_shortfall = download_result.quality_decision.as_ref()
                    .is_some_and(|qd| qd.decision == syncify_core_domain::quality::QualityDecisionKind::CompletedWithQualityShortfall);
                let is_fallback = download_result.quality_decision.as_ref()
                    .is_some_and(|qd| qd.decision == syncify_core_domain::quality::QualityDecisionKind::CompletedWithQualityFallback);

                let progress_msg = if is_shortfall {
                    format!("Download complete via {} ({}bit/{}kHz) [Quality Shortfall: requested Hi-Res]", service, bit_depth, (sample_rate as f64 / 1000.0))
                } else if is_fallback {
                    format!(
                        "Download complete via {} ({}bit/{}kHz) [Quality Fallback]",
                        service,
                        bit_depth,
                        (sample_rate as f64 / 1000.0)
                    )
                } else {
                    format!(
                        "Download complete via {} ({}bit/{}kHz)",
                        service,
                        bit_depth,
                        (sample_rate as f64 / 1000.0)
                    )
                };

                self.emit_progress(DownloadProgressEvent {
                    queue_id,
                    track_id,
                    title: title.to_string(),
                    artist: artist.to_string(),
                    status: "complete".to_string(),
                    progress_percent: 100.0,
                    message: Some(progress_msg),
                    bytes_downloaded: file_size.unwrap_or(0),
                    total_bytes: file_size,
                    percent: Some(100.0),
                    instant_kbps: 0.0,
                    average_kbps: 0.0,
                    phase: "complete".to_string(),
                    terminal: true,
                    phase_timings: download_result.phase_timings.clone(),
                });

                let unsaved_files = &download_result.unsaved_files;
                let notif_kind = if is_shortfall || is_fallback || !unsaved_files.is_empty() {
                    crate::commands::NotificationKind::Warning
                } else {
                    crate::commands::NotificationKind::Success
                };

                let notif_title = if is_shortfall {
                    "Download Complete (Quality Shortfall)"
                } else if is_fallback {
                    "Download Complete (Quality Fallback)"
                } else if !unsaved_files.is_empty() {
                    "Download Complete (Missing Files)"
                } else {
                    "Download Complete"
                };

                let notif_msg = if is_shortfall {
                    format!("{} - {} (via {}) - Note: Delivered CD quality ({}bit/{}kHz) instead of requested Hi-Res", artist, title, service, bit_depth, (sample_rate as f64 / 1000.0))
                } else if is_fallback {
                    format!("{} - {} (via {}) - Note: Delivered quality fallback instead of requested format", artist, title, service)
                } else {
                    format!("{} - {} (via {})", artist, title, service)
                };
                let notif_msg = std::iter::once(notif_msg)
                    .chain(unsaved_files.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(". ");

                if is_shortfall {
                    tracing::warn!("Download completed with Quality Shortfall for queue_id {}: delivered {}bit/{}kHz instead of requested Hi-Res", queue_id, bit_depth, (sample_rate as f64 / 1000.0));
                } else if is_fallback {
                    tracing::warn!("Download completed with Quality Fallback for queue_id {}: delivered fallback quality", queue_id);
                }

                if let Some(handle) = &self.app_handle {
                    // Un fichero que falta es un error aunque el audio llegara.
                    if crate::tray::notification_category_enabled(
                        &self.db,
                        "download",
                        !unsaved_files.is_empty(),
                    )
                    .await
                    {
                        let notif = crate::commands::AppNotification::new(
                            notif_kind,
                            notif_title,
                            notif_msg,
                            crate::commands::NotificationCategory::Download,
                            Some(serde_json::json!({
                                "queue_id": queue_id,
                                "track_id": track_id,
                                "file_path": file_path,
                                "service": service,
                                "bit_depth": bit_depth,
                                "sample_rate": sample_rate,
                                "quality_shortfall": is_shortfall,
                                "quality_fallback": is_fallback,
                                "unsaved_files": unsaved_files,
                            })),
                        );
                        let _ = crate::commands::emit_app_notification(handle, &notif);
                    }
                }
            }
            Err(error) => {
                if let Some(previous) = this.previous.clone() {
                    previous.restore(&self.db).await;
                }
                if let Err(error) = this.previous_lyrics.restore(&self.db, track_id).await {
                    tracing::warn!(track_id, %error, "The lyrics may be out of step with the previous file");
                }
                // Ensure staging artifact is cleaned up upon error. The path comes from
                // the journal helper so the reconciler and this cleanup always agree.
                let staging_file = std::path::PathBuf::from(
                    crate::services::operation_recovery::download_staging_path(
                        &output_dir,
                        queue_id,
                    ),
                );
                if staging_file.exists() {
                    let _ = tokio::fs::remove_file(staging_file).await;
                }

                // ADR-0022: una cancelación del usuario no es un fallo. La fila
                // ya está `cancelled` (lo hizo el comando), así que no se
                // clasifica, no se notifica y no se reprograma un reintento.
                if cancel_token.is_cancelled() || error.contains("Download cancelled by user") {
                    tracing::info!(queue_id, "Download cancelled by user");
                    self.emit_progress(DownloadProgressEvent {
                        queue_id,
                        track_id,
                        title: title.to_string(),
                        artist: artist.to_string(),
                        status: "cancelled".to_string(),
                        progress_percent: 0.0,
                        message: Some("Download cancelled by user".to_string()),
                        bytes_downloaded: 0,
                        total_bytes: None,
                        percent: None,
                        instant_kbps: 0.0,
                        average_kbps: 0.0,
                        phase: "cancelled".to_string(),
                        terminal: true,
                        phase_timings: None,
                    });
                    if let Some(ref j) = journal {
                        j.fail(&error, true).await;
                    }
                    crate::services::download_replaygain::refresh_album_gain(&self.db, track_id)
                        .await;
                    return AttemptOutcome::Finished;
                }

                // #604: un bloqueo de la base de datos (contención con el sync
                // de la biblioteca) no es un fallo de la descarga. La fila
                // vuelve a la cola con un retardo y se reanuda sola cuando el
                // sync libera la BD; nunca acaba `failed` con el error crudo
                // «(code: 5) database is locked».
                if crate::db::is_sqlite_locked_error(&error) {
                    if let Some(message) = self.requeue_row_for_db_lock(queue_id).await {
                        self.emit_progress(DownloadProgressEvent {
                            queue_id,
                            track_id,
                            title: title.to_string(),
                            artist: artist.to_string(),
                            status: "queued".to_string(),
                            progress_percent: 0.0,
                            message: Some(message.to_string()),
                            bytes_downloaded: 0,
                            total_bytes: None,
                            percent: None,
                            instant_kbps: 0.0,
                            average_kbps: 0.0,
                            phase: "queued".to_string(),
                            terminal: false,
                            phase_timings: None,
                        });
                    }
                    if let Some(ref j) = journal {
                        j.fail(&error, false).await;
                    }
                    return AttemptOutcome::Finished;
                }

                if let Some(service) = crate::services::session_verdict::stopped_service(&error) {
                    self.wait_for_reconnect(queue_id, track_id, &[service.to_string()])
                        .await;
                    if let Some(ref j) = journal {
                        j.fail(&error, false).await;
                    }
                    return AttemptOutcome::Finished;
                }

                let is_session_auth_invalid = classify_session_auth_failure(&error);

                let is_stream_entitlement_error = error.contains("PlaybackUnauthorized")
                    || error.contains("Tidal stream entitlement")
                    || error.contains("playback authentication or entitlement");

                let is_auth_error = is_session_auth_invalid || is_stream_entitlement_error;

                let is_ambiguous = error.contains("AmbiguousSource")
                    || error.contains("SourceIdentityMissing")
                    || error.contains("IdentityConflict");

                // Retry policy comes from the shared taxonomy: `is_terminal()`
                // already covers credentials, entitlement, identity conflicts,
                // rejected quality and provider-unavailable. `NetworkExhausted`
                // (#862) agotó los reintentos en línea del stream, pero la fila
                // sigue el mismo camino que el resto de fallos transitorios:
                // `mark_failed` la reprograma con `next_attempt_at` dentro del
                // presupuesto de reintentos y solo entonces la deja definitiva.
                let taxonomy = classify_operation_error(
                    download_operation_type(s_name.as_deref()),
                    s_name.as_deref().unwrap_or("unknown"),
                    &error,
                );
                let is_permanent = taxonomy.is_terminal()
                    || taxonomy.requires_user_action()
                    || is_auth_error
                    || is_ambiguous
                    || error.starts_with("NoDownloadableSource:");

                if is_permanent && is_expected_account_state_failure(&error, &taxonomy) {
                    tracing::warn!(
                        queue_id,
                        service = s_name.as_deref().unwrap_or("unknown"),
                        track_id,
                        error = %error,
                        permanent = is_permanent,
                        "Download failed"
                    );
                } else {
                    tracing::error!(
                        queue_id,
                        service = s_name.as_deref().unwrap_or("unknown"),
                        track_id,
                        error = %error,
                        permanent = is_permanent,
                        "Download failed"
                    );
                }

                if is_permanent {
                    self.mark_permanent_failure_with_route(
                        queue_id,
                        "failed",
                        &error,
                        &dispatched_route,
                    )
                    .await;
                } else {
                    self.mark_failed(queue_id, &error).await;
                }

                // BD-9: close the journal entry with the same retry/terminal verdict
                // that was applied to the queue row, so startup reconciliation makes
                // a consistent decision if the process dies before the next attempt.
                if let Some(ref j) = journal {
                    j.fail(&error, is_permanent).await;
                }

                let target_service = s_name.as_deref().map(|s| s.to_lowercase()).or_else(|| {
                    let err_lower = error.to_lowercase();
                    if err_lower.contains("qobuz") {
                        Some("qobuz".to_string())
                    } else if err_lower.contains("tidal") {
                        Some("tidal".to_string())
                    } else if err_lower.contains("spotify") {
                        Some("spotify".to_string())
                    } else if err_lower.contains("deezer") {
                        Some("deezer".to_string())
                    } else if err_lower.contains("soundcloud") {
                        Some("soundcloud".to_string())
                    } else {
                        None
                    }
                });

                let now_iso = chrono::Utc::now().to_rfc3339();

                // The orchestrator can try alternatives; its string error does not
                // identify which account failed. Only a single bound candidate is
                // attributable. Otherwise leave every account unchanged.
                if is_session_auth_invalid {
                    if let (Some(ref srv), Some(account_id)) =
                        (&target_service, attributable_account_id)
                    {
                        let update_res =
                            invalidate_rejected_account(&self.db, srv, account_id, &now_iso).await;

                        let affected = match update_res {
                            Ok(result) if result.rows_affected() == 1 => {
                                tracing::info!(account_id, service = %srv, "[Worker] Invalidated rejected account");
                                true
                            }
                            Ok(_) => false,
                            Err(ref err) => {
                                tracing::warn!(service = %srv, error = %err, "[Worker] Account invalidation failed");
                                false
                            }
                        };

                        if affected {
                            if let Some(handle) = &self.app_handle {
                                use tauri::Emitter;
                                let _ = handle.emit(
                                    "auth-session-expired",
                                    serde_json::json!({
                                        "service": srv,
                                        "account_id": account_id,
                                        "error": "Provider rejected credentials",
                                        "reason": "token_expired",
                                    }),
                                );
                                let _ = handle.emit(
                                    "auth-state-updated",
                                    serde_json::json!({
                                        "service": srv,
                                        "status": "expired",
                                        "account_id": account_id,
                                        "error": "Provider rejected credentials",
                                        "reason": "token_expired",
                                    }),
                                );
                            }
                        }
                    }
                } else if is_stream_entitlement_error {
                    if let (Some(ref srv), Some(account_id)) =
                        (&target_service, attributable_account_id)
                    {
                        let _ = crate::db::write_or_log(
                            "worker_record_entitlement_error",
                            sqlx::query(
                                r#"
                                UPDATE accounts
                                SET last_auth_error = ?,
                                    last_auth_error_at = ?
                                WHERE id = ? AND service_id IN (SELECT id FROM services WHERE LOWER(name) = LOWER(?))
                                "#
                            )
                            .bind("Playback entitlement unavailable")
                            .bind(&now_iso)
                            .bind(account_id)
                            .bind(srv)
                            .execute(&self.db),
                        )
                        .await;
                    }
                }

                // Queue status mirrors the taxonomy variant, so the UI shows the same
                // classification the retry decision was made from.
                let status_str = match &taxonomy {
                    ErrorTaxonomy::AuthInvalid { .. } => "requires_auth",
                    ErrorTaxonomy::RejectedQuality { .. } => "rejected_quality",
                    ErrorTaxonomy::UnavailableFromProvider { .. } => "not_found",
                    _ => "failed",
                };

                // User-facing wording comes from the taxonomy (`ui_message`), which
                // already embeds the provider's own error as the reason.
                let user_message = taxonomy.ui_message();

                self.emit_progress(DownloadProgressEvent {
                    queue_id,
                    track_id,
                    title: title.to_string(),
                    artist: artist.to_string(),
                    status: status_str.to_string(),
                    progress_percent: 0.0,
                    message: Some(error.clone()),
                    bytes_downloaded: 0,
                    total_bytes: None,
                    percent: None,
                    instant_kbps: 0.0,
                    average_kbps: 0.0,
                    phase: status_str.to_string(),
                    terminal: true,
                    phase_timings: None,
                });
                if let Some(handle) = &self.app_handle {
                    if crate::tray::notification_category_enabled(&self.db, "download", true).await
                    {
                        let notif = crate::commands::AppNotification::new(
                            crate::commands::NotificationKind::Error,
                            "Download Failed",
                            format!("{} - {}: {}", artist, title, user_message),
                            crate::commands::NotificationCategory::Download,
                            Some(
                                serde_json::json!({ "queue_id": queue_id, "track_id": track_id, "status": status_str, "error": error }),
                            ),
                        );
                        let _ = crate::commands::emit_app_notification(handle, &notif);
                    }
                    let service_kind = if is_auth_error {
                        "auth"
                    } else if is_ambiguous {
                        "expansion"
                    } else {
                        "network"
                    };
                    // El evento estructurado mantiene el contrato de servicio para
                    // consumidores externos; el frontend presenta un solo aviso
                    // accionable por pista, no dos toasts del mismo fallo.
                    let service_notif = crate::services::notification::create_service_notification(
                        s_name.as_deref().unwrap_or("unknown"),
                        None,
                        "download",
                        service_kind,
                        if is_permanent { "error" } else { "warning" },
                        &format!("Failed {} - {}: {}", artist, title, user_message),
                    );
                    crate::services::notification::emit_service_notification(handle, service_notif);
                }
                tracing::warn!(
                    "Download error [{}]: {} - {} - {}",
                    status_str,
                    artist,
                    title,
                    error
                );
            }
        }
        AttemptOutcome::Finished
    }

    /// Persist post-download work independently from the successful download state.
    /// The settings key is per queue item, so a restart can recover an interrupted analysis.
    async fn schedule_bpm_postprocess(&self, queue_id: i64, track_id: i64) {
        let enabled: Result<Option<String>, _> = sqlx::query_scalar(
            "SELECT value FROM settings WHERE key = 'dl_analyze_bpm_on_download'",
        )
        .fetch_optional(&self.db)
        .await;
        let enabled = match enabled {
            Ok(value) => bpm_enabled(value.as_deref()),
            Err(error) => {
                tracing::warn!(queue_id, %error, "Unable to read BPM download preference");
                return;
            }
        };
        if !enabled {
            return;
        }
        let key = bpm_postprocess_key(queue_id);
        let inserted = sqlx::query(
            "INSERT INTO settings (key, value) SELECT ?, 'pending' WHERE EXISTS (SELECT 1 FROM download_queue q JOIN downloads d ON d.track_id = q.track_id WHERE q.id = ? AND q.track_id = ? AND q.status = 'complete') ON CONFLICT(key) DO NOTHING",
        )
        .bind(&key)
        .bind(queue_id)
        .bind(track_id)
        .execute(&self.db)
        .await;
        match inserted {
            Ok(result) if result.rows_affected() == 1 => {
                self.spawn_bpm_postprocess(queue_id, track_id)
            }
            Ok(_) => {} // Already scheduled, or ledger/queue was not persisted.
            Err(error) => tracing::warn!(queue_id, %error, "Unable to schedule BPM analysis"),
        }
    }

    fn spawn_bpm_postprocess(&self, queue_id: i64, track_id: i64) {
        let db = self.db.clone();
        tokio::spawn(async move {
            let key = bpm_postprocess_key(queue_id);
            let Ok(permit) = BPM_ANALYSIS_SLOTS.acquire().await else {
                return;
            };
            let claimed = sqlx::query(
                "UPDATE settings SET value = 'running' WHERE key = ? AND value IN ('pending', 'retry')",
            )
            .bind(&key)
            .execute(&db)
            .await;
            if !matches!(claimed, Ok(ref result) if result.rows_affected() == 1) {
                return;
            }
            let result = crate::services::tempo_analyzer::TempoAnalyzer::analyze_and_retag_track(
                &db, track_id, 0.35, false,
            )
            .await;
            let (state, message) = match result {
                Ok(_) => ("complete", None),
                Err(error) => {
                    tracing::warn!(queue_id, %error, "BPM analysis failed after download completed");
                    ("failed", Some("BPM analysis failed; retry on next startup"))
                }
            };
            // Publish the queue detail before the terminal state: readers that observe
            // 'failed' must also see the corresponding postprocess error.
            if let Some(message) = message {
                // The queue remains complete; expose the postprocess error separately.
                let _ = crate::db::write_or_log(
                    "worker_publish_postprocess_error",
                    sqlx::query("UPDATE download_queue SET error_message = ? WHERE id = ? AND status = 'complete'")
                        .bind(message).bind(queue_id).execute(&db),
                )
                .await;
            } else {
                let _ = crate::db::write_or_log(
                    "worker_publish_postprocess_error",
                    sqlx::query("UPDATE download_queue SET error_message = NULL WHERE id = ? AND status = 'complete'")
                        .bind(queue_id).execute(&db),
                )
                .await;
            }
            if let Err(error) =
                sqlx::query("UPDATE settings SET value = ? WHERE key = ? AND value = 'running'")
                    .bind(state)
                    .bind(&key)
                    .execute(&db)
                    .await
            {
                tracing::warn!(queue_id, %error, "Unable to persist BPM analysis result");
            }
            drop(permit);
        });
    }

    async fn recover_bpm_postprocess(&self) {
        // Bounded restart scan; failed/interrupted tasks are retried without downloading again.
        let rows: Result<Vec<(String, i64, i64)>, _> = sqlx::query_as(
            "SELECT s.key, q.id, q.track_id FROM settings s JOIN download_queue q ON s.key = 'bpm_postprocess_queue_' || q.id JOIN downloads d ON d.track_id = q.track_id WHERE s.value IN ('pending', 'running', 'failed') AND q.status = 'complete' LIMIT 100",
        )
        .fetch_all(&self.db)
        .await;
        match rows {
            Ok(rows) => {
                for (key, queue_id, track_id) in rows {
                    let result = sqlx::query("UPDATE settings SET value = 'retry' WHERE key = ? AND value IN ('pending', 'running', 'failed')")
                    .bind(&key).execute(&self.db).await;
                    if matches!(result, Ok(ref result) if result.rows_affected() == 1) {
                        self.spawn_bpm_postprocess(queue_id, track_id);
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "Unable to recover BPM postprocessing"),
        }
    }

    /// Run the background worker loop
    pub async fn run(&self) {
        tracing::info!("Download worker started");
        self.state.active_count.store(0, Ordering::SeqCst);

        // #649: al arrancar no se sanea por antigüedad. Toda fila `downloading`
        // es de un proceso anterior y la recuperación la devuelve a `queued`;
        // el timeout de 1 h (barrido periódico) solo aplica a filas que este
        // proceso reclamó y dejó de avanzar.

        // The post-crash reconciliation is also spawned as a detached task at startup.
        // Running it here too, under the same process-wide lock, means the queue is
        // already settled by the time the reset below runs — otherwise the reset could
        // re-queue rows the reconciliation had just resolved, and the download would be
        // retried twice or the row would end up in two states at once.
        crate::services::operation_recovery::reconcile_downloads_on_startup(&self.db).await;
        self.recover_bpm_postprocess().await;

        // Reset remaining interrupted downloads on startup back to queued so worker resumes them
        let reset_count = crate::download::recover_interrupted_jobs(&self.db).await;

        if reset_count > 0 {
            tracing::info!(
                "Reset {} interrupted downloads on startup back to queued",
                reset_count
            );
        }

        // Repair legacy queue rows with missing service_track_id
        Self::repair_unresolved_queue_sources(&self.db).await;

        self.restore_persisted_concurrency().await;

        self.run_dispatch_loop(|worker, queue_id, track_id, title, artist| async move {
            Box::pin(worker.process_download_claimed(queue_id, track_id, &title, &artist)).await;
        })
        .await;
    }

    /// FS-07: restaura el límite de concurrencia persistido al arrancar el
    /// worker. SB01 (#199): `sync_settings` es la superficie canónica (la que
    /// escribe la UI); la clave KV `dl_concurrent_downloads` solo es lectura
    /// tolerante de restos legacy, y `advanced_settings.max_concurrent_downloads`
    /// no se lee nunca (#827).
    pub async fn restore_persisted_concurrency(&self) {
        let restored_concurrency: Option<i64> = sqlx::query_scalar(
            "SELECT COALESCE(
                (SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1),
                (SELECT CAST(value AS INTEGER) FROM settings
                 WHERE key = 'dl_concurrent_downloads' AND value IS NOT NULL AND TRIM(value) != '')
            )",
        )
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten();
        if let Some(threads) = restored_concurrency {
            let threads = threads.max(0) as usize;
            if (1..=10).contains(&threads) {
                self.state.set_max_concurrent(threads);
                tracing::info!("[Worker] Restored max_concurrent = {} on startup", threads);
            }
        }
    }

    /// Bucle de reparto: reclama filas de la cola y lanza una tarea por fila
    /// mientras `active_downloads < max_concurrent`. Un hueco que se libera se
    /// repone en cuanto la tarea termina (el guard avisa a este bucle), no por
    /// tandas (#827). `process` es la costura de prueba: en producción es
    /// `process_download_claimed`.
    pub async fn run_dispatch_loop<F, Fut>(&self, process: F)
    where
        F: Fn(DownloadWorker, i64, i64, String, String) -> Fut + Send,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut last_timeout_check = tokio::time::Instant::now();
        let mut last_start: Option<tokio::time::Instant> = None;

        loop {
            // TASK-84: Periodic sweep for rows this process claimed and left
            // stuck for > 1 hour. Never runs before the startup recovery, so
            // rows from a previous process are requeued instead of failed (#649).
            if last_timeout_check.elapsed() >= tokio::time::Duration::from_secs(60) {
                last_timeout_check = tokio::time::Instant::now();
                let live_queue_ids = self.state.active_queue_ids();
                let _ = Self::sanitize_stuck_downloads(&self.db, None, &live_queue_ids).await;
            }

            // Check if stopped
            if self.state.is_stopped() {
                tracing::info!("Download worker stopped");
                break;
            }

            // Wait if paused
            self.state.wait_if_paused().await;

            // Check again after unpause
            if self.state.is_stopped() {
                break;
            }

            // #827: el aviso se registra ANTES de mirar el estado. `notify_waiters`
            // no guarda permisos: un hueco liberado (o una fila encolada) entre
            // la comprobación y la espera se perdía hasta el siguiente sondeo.
            let slot_notified = self.state.slot_available_notify.notified();
            tokio::pin!(slot_notified);
            let _ = slot_notified.as_mut().enable();

            // Check concurrency limit
            if self.state.active_downloads() >= self.state.max_concurrent() {
                tokio::select! {
                    _ = slot_notified.as_mut() => {},
                    _ = tokio::time::sleep(tokio::time::Duration::from_millis(50)) => {},
                }
                continue;
            }

            // «Delay between downloads (ms)»: separa el arranque de una descarga
            // del de la siguiente. La espera va a trozos para que parar o
            // pausar no tengan que agotarla.
            let wait = self.remaining_start_delay(last_start).await;
            if !wait.is_zero() {
                tokio::time::sleep(wait.min(tokio::time::Duration::from_millis(500))).await;
                continue;
            }

            // Claim next item and spawn concurrent execution
            if let Some((queue_id, track_id, title, artist)) = self.claim_next_item().await {
                last_start = Some(tokio::time::Instant::now());
                let worker = self.clone();
                let supervisor = self.clone();
                let track = (track_id, title.clone(), artist.clone());
                // El guard se crea antes del spawn: registra la fila como viva
                // (el barrido no la puede matar) y cuenta el slot desde ya.
                let guard = ActiveDownloadGuard::new(worker.state.clone(), queue_id);
                let task = process(worker, queue_id, track_id, title, artist);
                tokio::spawn(async move {
                    let _guard = guard;
                    let panicked = AssertUnwindSafe(task)
                        .catch_unwind()
                        .await
                        .map_err(|payload| panic_message(payload.as_ref()));
                    if let Err(cause) = panicked {
                        supervisor.close_after_panic(queue_id, track, &cause).await;
                    }
                });
            } else {
                // No items in queue, wait before checking again or until notified of newly queued items
                tokio::select! {
                    _ = slot_notified.as_mut() => {},
                    _ = tokio::time::sleep(tokio::time::Duration::from_millis(500)) => {},
                }
            }
        }
    }

    /// Pone al día el `manifest.json` de la carpeta sin hacer esperar a la
    /// descarga. #891: cada escritura recorre todas las filas, así que las que
    /// llegan mientras se escribe o se descansa se juntan en una sola.
    fn schedule_manifest(&self, output_dir: String) {
        let Some(mut turn) = self.manifests.request(&output_dir) else {
            return;
        };
        let worker = self.clone();
        tokio::spawn(async move {
            loop {
                let started = std::time::Instant::now();
                if let Err(error) = crate::services::ManifestWriter::generate_and_save_manifest(
                    &worker.db,
                    std::path::Path::new(&output_dir),
                )
                .await
                {
                    worker.report_manifest_failure(&output_dir, &error).await;
                }
                tokio::time::sleep(crate::services::manifest_writer::rest_after(
                    started.elapsed(),
                ))
                .await;
                match turn.again() {
                    Some(next) => turn = next,
                    None => break,
                }
            }
        });
    }

    /// The manifest is the artifact that lets the user audit or move the batch; a
    /// silent failure here leaves the downloads with no record of what landed on disk.
    async fn report_manifest_failure(&self, output_dir: &str, error: &anyhow::Error) {
        tracing::error!(output_dir, %error, "Failed to write the downloads manifest");
        let Some(handle) = &self.app_handle else {
            return;
        };
        if !crate::tray::notification_category_enabled(&self.db, "download", true).await {
            return;
        }
        let notif = crate::commands::AppNotification::new(
            crate::commands::NotificationKind::Warning,
            "Download Manifest Not Written",
            format!("Your downloads finished, but manifest.json could not be written to {output_dir}: {error}"),
            crate::commands::NotificationCategory::Download,
            Some(serde_json::json!({
                "output_dir": output_dir,
                "error": error.to_string(),
            })),
        );
        let _ = crate::commands::emit_app_notification(handle, &notif);
    }

    /// #660 (F12): una descarga que entró en pánico deja la fila `failed` con su
    /// causa en vez de `downloading` para siempre.
    async fn close_after_panic(
        &self,
        queue_id: i64,
        (track_id, title, artist): (i64, String, String),
        cause: &str,
    ) {
        let message = format!("The download stopped because of an internal error: {cause}");
        tracing::error!(queue_id, track_id, "{message}");
        self.mark_local_failure(queue_id, &message, "internal_error")
            .await;
        // Si ya estaba entregada o cancelada, la fila conserva su estado.
        let closed_here: Result<bool, sqlx::Error> = sqlx::query_scalar(
            "SELECT status = 'failed' AND last_error = ? FROM download_queue WHERE id = ?",
        )
        .bind(&message)
        .bind(queue_id)
        .fetch_one(&self.db)
        .await;
        match closed_here {
            Ok(false) => return,
            Ok(true) => {}
            Err(error) => {
                tracing::error!(queue_id, %error, "Could not confirm that the queue row was closed");
            }
        }
        // Una operación abierta devolvería la fila a la cola en el próximo
        // arranque y el mismo pánico se repetiría solo.
        crate::services::operation_recovery::close_open_download_operations(
            &self.db, queue_id, track_id, &message,
        )
        .await;
        self.emit_failure(queue_id, track_id, &title, &artist, &message)
            .await;
    }

    /// Lo que falta para poder arrancar otra descarga según
    /// `sync_settings.rate_limit_delay_ms`. Se lee en cada vuelta: un cambio en
    /// Ajustes vale desde la siguiente.
    async fn remaining_start_delay(
        &self,
        last_start: Option<tokio::time::Instant>,
    ) -> tokio::time::Duration {
        let Some(last_start) = last_start else {
            return tokio::time::Duration::ZERO;
        };
        let configured: Option<i64> =
            sqlx::query_scalar("SELECT rate_limit_delay_ms FROM sync_settings WHERE id = 1")
                .fetch_optional(&self.db)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!("[Worker] Could not read the delay between downloads: {}", e);
                    None
                });
        let delay_ms = u64::try_from(configured.unwrap_or(0)).unwrap_or(0);
        tokio::time::Duration::from_millis(delay_ms).saturating_sub(last_start.elapsed())
    }

    /// Quarantine any legacy queue rows that have NULL or empty service_track_id
    pub async fn repair_unresolved_queue_sources(db: &sqlx::SqlitePool) {
        // Find queued items that lock a provider without its service_track_id and
        // do not allow fallback. Job rows name no provider and are resolved later.
        let unresolved_items: Vec<(i64, i64, Option<String>, Option<i64>)> = sqlx::query_as(
            "SELECT id, track_id, service_name, allow_fallback FROM download_queue WHERE status = 'queued' AND (service_track_id IS NULL OR TRIM(service_track_id) = '') AND TRIM(COALESCE(service_name, '')) != ''"
        )
        .fetch_all(db)
        .await
        .unwrap_or_default();

        let count = unresolved_items.len();
        if count == 0 {
            return;
        }

        tracing::info!("[Worker] Found {} legacy unresolved queue rows. Quarantining as SourceIdentityMissing...", count);
        let mut quarantined = 0;

        for (qid, tid, _s_name_opt, allow_fb) in unresolved_items {
            if allow_fb.unwrap_or(0) == 0 {
                let reason =
                    "SourceIdentityMissing: Legacy queue row without locked source identity";
                let updated = crate::db::write_or_log(
                    "worker_quarantine_unresolved_row",
                    sqlx::query(
                        "UPDATE download_queue SET status = 'failed', error_message = ?, last_error = ?, decision_reason = COALESCE(?, decision_reason), retry_count = retry_count + 1, failure_class = 'identity_conflict', next_attempt_at = NULL WHERE id = ? AND status = 'queued'"
                    )
                    .bind(reason)
                    .bind(reason)
                    .bind(reason)
                    .bind(qid)
                    .execute(db),
                )
                .await;
                if updated.is_some_and(|result| result.rows_affected() > 0) {
                    crate::services::download_replaygain::refresh_album_gain(db, tid).await;
                }
                quarantined += 1;
            }
        }

        tracing::info!("[Worker] Queue quarantine complete: {} legacy rows marked failed (SourceIdentityMissing)", quarantined);
    }

    /// Sanitize downloads stuck in 'downloading' for more than 1 hour (TASK-84).
    ///
    /// `live_queue_ids` son las descargas que este proceso sigue ejecutando; no
    /// se tocan aunque superen la hora (#649).
    pub async fn sanitize_stuck_downloads(
        db: &sqlx::SqlitePool,
        staging_dir: Option<&std::path::Path>,
        live_queue_ids: &HashSet<i64>,
    ) -> Result<usize, String> {
        crate::services::operation_recovery::sanitize_timed_out_downloads(
            db,
            staging_dir,
            live_queue_ids,
        )
        .await
    }
}

/// Worker status for frontend
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerStatus {
    pub running: bool,
    pub paused: bool,
    pub active_downloads: usize,
    pub max_concurrent: usize,
    pub is_running: bool,
    pub is_paused: bool,
}

impl DownloadWorkerState {
    pub fn status(&self) -> WorkerStatus {
        let running = !self.is_stopped();
        let paused = self.is_paused();
        WorkerStatus {
            running,
            paused,
            active_downloads: self.active_downloads(),
            max_concurrent: self.max_concurrent(),
            is_running: running,
            is_paused: paused,
        }
    }
}

#[cfg(test)]
mod catalog_delivery_exception_tests {
    use super::should_apply_catalog_exception;
    use crate::download::resolver::ReleaseKind;

    /// #881: una compilación entregada distinta de la del catálogo no activa la
    /// excepción; el gate conserva el álbum del catálogo y no la da por buena.
    #[test]
    fn a_different_compilation_does_not_apply_the_original_release_exception() {
        assert!(!should_apply_catalog_exception(
            true,
            ReleaseKind::Compilation
        ));
    }

    /// La excepción del lanzamiento del artista sigue aplicando cuando el ítem
    /// entregado es álbum/EP/single, no una compilación.
    #[test]
    fn an_artist_release_keeps_the_original_release_exception() {
        assert!(should_apply_catalog_exception(true, ReleaseKind::Album));
        assert!(should_apply_catalog_exception(true, ReleaseKind::Ep));
        assert!(should_apply_catalog_exception(true, ReleaseKind::Single));
    }
}

#[cfg(test)]
mod expected_account_state_tests {
    use super::*;

    fn taxonomy_for(error: &str) -> ErrorTaxonomy {
        classify_operation_error(download_operation_type(None), "unknown", error)
    }

    /// #843: una fila recuperada sin cuenta termina `failed` por `RequiresAuth`;
    /// eso es un estado de la cuenta y no debe registrarse como ERROR.
    #[test]
    fn requires_auth_is_an_expected_account_state() {
        let error =
            "RequiresAuth: Qobuz account authentication required. Automatic fallback aborted.";
        let taxonomy = taxonomy_for(error);
        assert!(is_expected_account_state_failure(error, &taxonomy));
        assert_eq!(
            permanent_failure_class_for(error, &taxonomy),
            "auth_invalid"
        );
    }

    #[test]
    fn real_failures_stay_errors() {
        for error in [
            "FileVerificationFailed: truncated flac",
            "DeliveryVerificationFailed: identity mismatch",
            "NoDownloadableSource: nothing to download",
            "NetworkExhausted: retries spent",
            "disk full while writing staging file",
        ] {
            let taxonomy = taxonomy_for(error);
            assert!(
                !is_expected_account_state_failure(error, &taxonomy),
                "{error:?} es un fallo real y debe seguir en ERROR"
            );
        }
    }
}

#[cfg(test)]
mod session_auth_tests {
    use super::*;

    /// Regresión del bug reportado: un corte de red dejaba la cuenta marcada
    /// como "expirada para siempre" y obligaba a re-autenticarse aunque el
    /// token siguiera siendo válido. Estos tests FALLAN sin el guard de
    /// transporte en classify_session_auth_failure.
    #[test]
    fn transport_failure_never_marks_session_dead() {
        let transport_errors = [
            "OAuth token refresh failed: error sending request for url (https://api.spotify.com/token)",
            "OAuth token refresh failed: timeout",
            "OAuth token refresh failed: dns error",
            "NetworkError: connection refused",
            "Pipeline error: NetworkExhausted",
            "SourceUnavailable: qobuz",
            "Qobuz returned HTTP 503",
            "Qobuz returned HTTP 429",
            "Qobuz returned HTTP 500",
            "TemporaryNetworkFailure: connection reset",
            "request timed out after 30s",
        ];
        for err in transport_errors {
            assert!(
                !classify_session_auth_failure(err),
                "un fallo de TRANSPORTE no puede invalidar la cuenta: {:?}",
                err
            );
        }
    }

    #[test]
    fn edition_policy_and_bare_status_do_not_revoke_accounts() {
        for error in [
            "AmbiguousSource: Automatic download forbidden",
            "SourceIdentityMissing: unauthorized edition",
            "IdentityConflict: forbidden fallback",
            "Service said HTTP 403",
            "401",
            "Forbidden",
            "PlaybackUnauthorized: Tidal stream entitlement",
        ] {
            assert!(
                !classify_session_auth_failure(error),
                "policy/status is not provider auth: {error}"
            );
        }
    }

    #[tokio::test]
    async fn four_accounts_only_rejected_candidate_is_invalidated() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE services (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE accounts (id INTEGER PRIMARY KEY, service_id INTEGER NOT NULL, credentials_invalid INTEGER NOT NULL DEFAULT 0, invalid_reason TEXT, last_auth_error TEXT, last_auth_error_at TEXT)").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO services VALUES (1, 'tidal'), (2, 'qobuz')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO accounts (id, service_id) VALUES (1,1), (2,1), (3,1), (4,2)")
            .execute(&db)
            .await
            .unwrap();
        assert!(!super::classify_session_auth_failure(
            "AmbiguousSource: Automatic download forbidden"
        ));
        let affected = super::invalidate_rejected_account(&db, "tidal", 2, "synthetic-time")
            .await
            .unwrap();
        assert_eq!(affected.rows_affected(), 1);
        let states: Vec<(i64, i64)> =
            sqlx::query_as("SELECT id, credentials_invalid FROM accounts ORDER BY id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(states, vec![(1, 0), (2, 1), (3, 0), (4, 0)]);
        assert_eq!(
            super::invalidate_rejected_account(&db, "tidal", 4, "synthetic-time")
                .await
                .unwrap()
                .rows_affected(),
            0
        );
    }

    /// La otra mitad del contrato: un rechazo REAL del proveedor SIGUE
    /// invalidando. Si esto pasara, el usuario no podría recuperar la cuenta.
    #[test]
    fn real_credential_rejection_still_marks_session_dead() {
        let auth_errors = [
            "OAuth token refresh failed: invalid_grant",
            "OAuth token rejected: invalid_grant",
            "401 login required",
            "401 oauth token rejected",
            "Qobuz rejected the credentials (HTTP 401)",
            "Spotify authentication failed for user token (HTTP 401)",
        ];
        for err in auth_errors {
            assert!(
                classify_session_auth_failure(err),
                "un rechazo REAL de credenciales debe seguir invalidando: {:?}",
                err
            );
        }
    }

    /// El matiz importante: "invalid_grant" ES un veredicto del proveedor
    /// aunque la cadena "OAuth token refresh failed" lo acompañe. El guard de
    /// transporte no debe tragarse esta señal.
    #[test]
    fn invalid_grant_survives_transport_guard() {
        let err = "OAuth token refresh failed: the refresh token was rejected (invalid_grant)";
        assert!(classify_session_auth_failure(err));
    }

    /// La conversión de Deezer es por TIPO, no por texto. Este test fija el
    /// caso que importaría: un rechazo real cuyo mensaje NO contiene "401"
    /// ("ARL may be invalid") debe seguir siendo `Revoked`. Si alguien
    /// reintentara decidir por texto, este aserto fallaría.
    #[test]
    fn deezer_rejection_is_classified_by_type_not_by_message_text() {
        let rejected: Result<(), crate::services::deezer::DeezerInitError> =
            Err(crate::services::deezer::DeezerInitError::Rejected(
                "Failed to get Deezer API token - ARL may be invalid (raw: {})".into(),
            ));
        let v = AuthVerdict::from_deezer_init(&rejected);
        assert_eq!(v, AuthVerdict::Revoked);
        assert!(v.invalidates_session());
        // Y, para que quede claro por qué importa: ese texto, pasado por el
        // clasificador genérico de mensajes, NO es un rechazo.
        assert!(
            !classify_session_auth_failure("Failed to get Deezer API token - ARL may be invalid"),
            "el clasificador por texto no reconoce este rechazo; por eso la traducción es tipada"
        );
    }

    #[test]
    fn deezer_transient_and_success_map_to_the_right_verdict() {
        let transient: Result<(), crate::services::deezer::DeezerInitError> = Err(
            crate::services::deezer::DeezerInitError::Transient("Request failed: dns".into()),
        );
        assert!(matches!(
            AuthVerdict::from_deezer_init(&transient),
            AuthVerdict::UnverifiedTransient(_)
        ));
        assert!(!AuthVerdict::from_deezer_init(&transient).invalidates_session());

        let ok: Result<(), crate::services::deezer::DeezerInitError> = Ok(());
        assert_eq!(AuthVerdict::from_deezer_init(&ok), AuthVerdict::Valid);
    }

    /// A-0: el `bool` de dos valores colapsa "sé que funciona" y "no sé" en el
    /// mismo `false`. Estos casos NO eran distinguibles antes del fix, así que
    /// el test falla contra la versión de dos estados.
    #[test]
    fn auth_verdict_separates_verified_valid_from_unverified() {
        // Rechazo explícito: revoca, y el bool legacy lo refleja igual que antes.
        for e in [
            "401 login required",
            "OAuth token rejected: invalid_grant",
            "Qobuz rejected the credentials (HTTP 403)",
        ] {
            assert_eq!(classify_auth_verdict(e), AuthVerdict::Revoked, "{}", e);
            assert!(classify_session_auth_failure(e), "bool legacy: {}", e);
        }
        assert!(AuthVerdict::Revoked.invalidates_session());

        // No verificable: conserva el motivo para que la UI pueda decir
        // "no se pudo comprobar" en vez de "caducado", y NO invalida.
        let v = classify_auth_verdict("HTTP 503 service unavailable");
        assert!(
            matches!(v, AuthVerdict::UnverifiedTransient(ref m) if m.contains("503")),
            "esperaba transitorio con motivo, {:?}",
            v
        );
        assert!(!v.invalidates_session());
        assert!(!classify_session_auth_failure(
            "HTTP 503 service unavailable"
        ));

        // `Valid` es lo que un caller que SÍ comprobó construye (Apple Music
        // 200, Deezer init ok). Antes de este fix ese estado no existía: el
        // `bool` decía `false` igual que un 503, y por eso los callers
        // acababan tratando "no comprobable" como "caducada".
        let ok = AuthVerdict::Valid;
        assert!(!ok.invalidates_session());
        assert!(!classify_session_auth_failure("Deezer session OK"));
    }

    /// Un string de error jamás puede producir `Valid`: no es una señal de
    /// éxito. Un 200 sin comprobar que el token sirva no se marca `Valid`.
    #[test]
    fn a_bare_error_string_is_never_verified_valid() {
        for e in [
            "Deezer session OK",
            "Token valid (storefront: 1234)",
            "algo que no encaja con ningún marcador",
        ] {
            assert_ne!(
                classify_auth_verdict(e),
                AuthVerdict::Valid,
                "un error no puede certificar la sesión: {:?}",
                e
            );
            assert!(matches!(
                classify_auth_verdict(e),
                AuthVerdict::UnverifiedTransient(_)
            ));
        }
    }

    /// A-0: el wrapper bool NO puede cambiar de veredicto a ningún mensaje
    /// existente. Fijado contra los marcadores reales de los servicios.
    #[test]
    fn auth_verdict_projection_to_bool_is_identical_to_legacy() {
        let casos = [
            "OAuth token refresh failed: invalid_grant",
            "Qobuz rejected the credentials (HTTP 401)",
            "Service said HTTP 403",
            "Spotify authentication failed for user token (HTTP 401)",
            "Unauthorized",
            "Forbidden",
            "NetworkError: request failed",
            "connect error: dns",
            "HTTP 500 internal",
            "HTTP 502",
            "HTTP 503 service unavailable",
            "HTTP 429 too many requests",
            "timed out",
            "connection refused",
            "Deezer session OK",
            "algo que no encaja con ningún marcador",
        ];
        for e in casos {
            let legacy_bool = matches!(classify_auth_verdict(e), AuthVerdict::Revoked);
            assert_eq!(
                legacy_bool,
                classify_session_auth_failure(e),
                "discrepancia para {:?}",
                e
            );
        }
    }
}

#[cfg(test)]
mod bpm_postprocess_tests {
    use super::{bpm_enabled, bpm_postprocess_key, DownloadWorker, DownloadWorkerState};
    use sqlx::SqlitePool;

    async fn fixture() -> (SqlitePool, DownloadWorker) {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        for ddl in [
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            "CREATE TABLE download_queue (id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL, status TEXT, error_message TEXT)",
            "CREATE TABLE downloads (track_id INTEGER PRIMARY KEY, file_path TEXT NOT NULL)",
        ] {
            sqlx::query(ddl).execute(&db).await.unwrap();
        }
        sqlx::query("INSERT INTO download_queue VALUES (42, 5, 'complete', NULL)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO downloads VALUES (5, '/nonexistent/bpm-postprocess-test.flac')")
            .execute(&db)
            .await
            .unwrap();
        let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));
        (db, worker)
    }

    async fn status(db: &SqlitePool) -> Option<String> {
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(bpm_postprocess_key(42))
            .fetch_optional(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn disabled_setting_does_not_schedule_or_change_success() {
        let (db, worker) = fixture().await;
        worker.schedule_bpm_postprocess(42, 5).await;
        assert_eq!(status(&db).await, None);
        sqlx::query("INSERT INTO settings VALUES ('dl_analyze_bpm_on_download', 'false')")
            .execute(&db)
            .await
            .unwrap();
        worker.schedule_bpm_postprocess(42, 5).await;
        assert_eq!(status(&db).await, None);
        assert!(!bpm_enabled(Some("FALSE")));
        assert!(bpm_enabled(Some("true")));
        assert!(bpm_enabled(Some("1")));
    }

    #[tokio::test]
    async fn enabled_failure_preserves_download_and_does_not_duplicate() {
        let (db, worker) = fixture().await;
        sqlx::query("INSERT INTO settings VALUES ('dl_analyze_bpm_on_download', 'true')")
            .execute(&db)
            .await
            .unwrap();
        worker.schedule_bpm_postprocess(42, 5).await;
        worker.schedule_bpm_postprocess(42, 5).await;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while status(&db).await.as_deref() != Some("failed") {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let row: (String, Option<String>) =
            sqlx::query_as("SELECT status, error_message FROM download_queue WHERE id = 42")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(row.0, "complete");
        assert!(row.1.is_some());
        worker.schedule_bpm_postprocess(42, 5).await;
        assert_eq!(status(&db).await.as_deref(), Some("failed"));
    }

    #[tokio::test]
    async fn failed_analysis_keeps_existing_audio_bytes() {
        let (db, worker) = fixture().await;
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("untouched.flac");
        let original = b"not a valid audio container";
        tokio::fs::write(&audio, original).await.unwrap();
        sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = 5")
            .bind(audio.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO settings VALUES ('dl_analyze_bpm_on_download', 'true')")
            .execute(&db)
            .await
            .unwrap();
        worker.schedule_bpm_postprocess(42, 5).await;
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            while !matches!(status(&db).await.as_deref(), Some("failed" | "complete")) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(&audio).await.unwrap(), original);
    }

    #[tokio::test]
    async fn cancelled_or_missing_ledger_never_schedules_analysis() {
        let (db, worker) = fixture().await;
        sqlx::query("INSERT INTO settings VALUES ('dl_analyze_bpm_on_download', 'true')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE download_queue SET status = 'failed' WHERE id = 42")
            .execute(&db)
            .await
            .unwrap();
        worker.schedule_bpm_postprocess(42, 5).await;
        assert_eq!(status(&db).await, None);
        sqlx::query("UPDATE download_queue SET status = 'complete' WHERE id = 42")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM downloads WHERE track_id = 5")
            .execute(&db)
            .await
            .unwrap();
        worker.schedule_bpm_postprocess(42, 5).await;
        assert_eq!(status(&db).await, None);
    }

    #[tokio::test]
    async fn interrupted_postprocess_recovers_after_restart_without_redownload() {
        let (db, worker) = fixture().await;
        sqlx::query("INSERT INTO settings VALUES (?, 'running')")
            .bind(bpm_postprocess_key(42))
            .execute(&db)
            .await
            .unwrap();
        worker.recover_bpm_postprocess().await;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while status(&db).await.as_deref() != Some("failed") {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let state: String = sqlx::query_scalar("SELECT status FROM download_queue WHERE id = 42")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(state, "complete");
    }
}

#[cfg(test)]
mod embed_preferences_tests {
    #[tokio::test]
    async fn catalog_only_terminal_queue_does_not_rearm_on_restart() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE download_queue (id INTEGER PRIMARY KEY, status TEXT, error_message TEXT, last_error TEXT, retry_count INTEGER NOT NULL DEFAULT 0, quality_decision TEXT, decision_reason TEXT, started_at TEXT, failure_class TEXT, failure_detail TEXT, next_attempt_at TEXT, effective_service TEXT, effective_service_track_id TEXT, match_method TEXT, effective_release_id TEXT, effective_release_title TEXT)")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO download_queue (id, status) VALUES (7, 'downloading')")
            .execute(&pool)
            .await
            .unwrap();
        let worker = super::DownloadWorker::new(pool.clone(), super::DownloadWorkerState::new(1));
        worker
            .mark_permanent_failure(7, "failed", "NoDownloadableSource: deezer is catalog-only")
            .await;
        // The startup recovery deliberately targets only downloading rows.
        let recovered = crate::download::recover_interrupted_jobs(&pool).await;
        assert_eq!(recovered, 0);
        let state: (String, i64) =
            sqlx::query_as("SELECT status, retry_count FROM download_queue WHERE id = 7")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(state, ("failed".to_string(), 1));
    }

    #[tokio::test]
    async fn persisted_sidecar_flags_reach_worker_policy() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        let worker = super::DownloadWorker::new(pool.clone(), super::DownloadWorkerState::new(1));
        let defaults = worker.resolve_artifact_policy().await.unwrap();
        assert!(
            defaults.lyrics_lrc
                && defaults.cover_art
                && defaults.animated_cover
                && defaults.booklet
                && defaults.artist_sidecars
        );
        assert!(
            !defaults.embed_animated_cover,
            "#623: embedding the animated FLAC cover is opt-in"
        );
        for key in [
            "dl_generate_lyrics_lrc",
            "dl_generate_cover_art",
            "dl_generate_animated_cover",
            "dl_generate_booklet",
            "dl_generate_artist_sidecars",
        ] {
            sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'false')")
                .bind(key)
                .execute(&pool)
                .await
                .unwrap();
        }
        let disabled = worker.resolve_artifact_policy().await.unwrap();
        for name in [
            "track.lrc",
            "cover.jpg",
            "cover.webp",
            "booklet.pdf",
            "artist.jpg",
        ] {
            assert!(!disabled.permits_sidecar(name), "{name}");
        }

        sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_embed_animated_cover', 'true')")
            .execute(&pool)
            .await
            .unwrap();
        let opted_in = worker.resolve_artifact_policy().await.unwrap();
        assert!(
            opted_in.embed_animated_cover,
            "#623: dl_embed_animated_cover=true must reach ArtifactPolicy"
        );

        // #760: los dos ajustes de «no duplicar lo incrustado» son opt-in y
        // llegan a la política persistidos.
        assert!(
            !defaults.skip_lrc_when_lyrics_embedded && !defaults.skip_cover_when_embedded,
            "#760: skipping redundant sidecars is opt-in"
        );
        for key in ["dl_skip_lrc_when_embedded", "dl_skip_cover_when_embedded"] {
            sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'true')")
                .bind(key)
                .execute(&pool)
                .await
                .unwrap();
        }
        let skipping = worker.resolve_artifact_policy().await.unwrap();
        assert!(
            skipping.skip_lrc_when_lyrics_embedded && skipping.skip_cover_when_embedded,
            "#760: the persisted flags must reach ArtifactPolicy"
        );
    }

    /// La lectura de ajustes alimenta los flags de incrustación de ambos caminos
    /// de descarga; una fila ausente usa los defaults del esquema.
    #[tokio::test]
    async fn embed_preferences_come_from_settings_not_hardcoded() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE audio_processing_settings (
                id INTEGER PRIMARY KEY,
                replay_gain_mode TEXT NOT NULL DEFAULT 'off',
                target_loudness_lufs REAL NOT NULL DEFAULT -14.0,
                transcode_enabled INTEGER NOT NULL DEFAULT 0,
                transcode_format TEXT,
                transcode_bitrate INTEGER,
                keep_original_after_transcode INTEGER NOT NULL DEFAULT 0,
                embed_lyrics INTEGER NOT NULL DEFAULT 1,
                embed_artwork INTEGER NOT NULL DEFAULT 1,
                artwork_max_size INTEGER,
                created_at TEXT,
                updated_at TEXT
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        let worker = super::DownloadWorker::new(pool.clone(), super::DownloadWorkerState::new(1));
        assert_eq!(
            worker.resolve_embed_preferences().await.unwrap(),
            (true, true)
        );

        // Sin fila: default del esquema.
        let sin_fila: Option<(i64, i64)> = sqlx::query_as(
            "SELECT embed_lyrics, embed_artwork FROM audio_processing_settings WHERE id = 1",
        )
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert!(sin_fila.is_none(), "no debe existir fila todavia");

        // Usuario apaga ambas.
        sqlx::query(
            "INSERT INTO audio_processing_settings (id, embed_lyrics, embed_artwork) VALUES (1, 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let row: (i64, i64) = sqlx::query_as(
            "SELECT embed_lyrics, embed_artwork FROM audio_processing_settings WHERE id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            row,
            (0, 0),
            "las preferencias del usuario deben leerse tal cual"
        );

        assert_eq!((row.0 != 0, row.1 != 0), (false, false));
        assert_eq!(
            worker.resolve_embed_preferences().await.unwrap(),
            (false, false)
        );

        sqlx::query("DROP TABLE audio_processing_settings")
            .execute(&pool)
            .await
            .unwrap();
        assert!(worker.resolve_embed_preferences().await.is_err());
    }
}

#[cfg(test)]
mod cover_gate_tests {
    use super::{has_cover_url, require_cover_art};

    /// D16 (#376): fija la matriz del gate de portada. MP3 sin URL no la exige
    /// (el hook no tiene de dónde descargar el APIC); MP3 con URL sí; FLAC/M4A
    /// conservan el comportamiento previo; apagar `embed_artwork` la retira en
    /// todos los formatos.
    #[test]
    fn require_cover_follows_embed_artwork_and_mp3_cover_url() {
        assert!(!require_cover_art(true, true, false));
        assert!(require_cover_art(true, true, true));
        assert!(require_cover_art(true, false, false));
        assert!(require_cover_art(true, false, true));
        assert!(!require_cover_art(false, true, false));
        assert!(!require_cover_art(false, true, true));
        assert!(!require_cover_art(false, false, false));
        assert!(!require_cover_art(false, false, true));
    }

    /// D16 (#376): `cover_expected` usa el mismo filtro que el hook. Una URL
    /// ausente, vacía o en blanco no promete portada y no la exige en MP3.
    #[test]
    fn blank_cover_url_does_not_promise_cover() {
        assert!(!has_cover_url(None));
        assert!(!has_cover_url(Some("")));
        assert!(!has_cover_url(Some("   ")));
        assert!(has_cover_url(Some(" https://cdn.example/cover.jpg ")));
        assert!(!require_cover_art(true, true, has_cover_url(Some("  "))));
    }
}

#[cfg(test)]
mod live_isrc_resolution_tests {
    use super::*;

    /// Punto 3: la resolución viva solo corre para el fallo "sin fuente", con
    /// ISRC buscable y sustitución de proveedor permitida. Cualquier otra
    /// combinación conserva el comportamiento previo (fallo honesto).
    #[test]
    fn live_resolution_requires_missing_source_isrc_and_fallback_permission() {
        let missing = crate::download::ResolutionError::NoDownloadableSource {
            reason: "No available source with a usable account for this track".to_string(),
        };
        assert!(should_live_resolve_missing_source(
            &missing, true, true, false
        ));
        assert!(should_live_resolve_missing_source(
            &missing, true, false, true
        ));
        // Sin ISRC no hay nada que buscar en el catálogo: no se inventa fuente.
        assert!(!should_live_resolve_missing_source(
            &missing, false, true, true
        ));
        // Sin sustitución permitida, una fuente de otro servicio no se usaría.
        assert!(!should_live_resolve_missing_source(
            &missing, true, false, false
        ));

        // Una fuente descargable sin cuenta que la enrute también puede tener
        // otra edición en un servicio con cuenta utilizable.
        let no_account = crate::download::ResolutionError::NoUsableAccount {
            service_name: "qobuz".to_string(),
            reason: "Qobuz has this track, but no Qobuz account has a valid subscription"
                .to_string(),
        };
        assert!(should_live_resolve_missing_source(
            &no_account,
            true,
            true,
            false
        ));
    }

    /// #545: si la resolución viva encontró la pista pero ninguna cuenta la
    /// enruta, la cola ve ese motivo y no el «solo catálogo» original.
    #[test]
    fn live_no_usable_account_reason_wins_over_catalogue_only() {
        let original = crate::download::ResolutionError::NoProvider {
            reason:
                "Track only has catalogue sources (Spotify/Apple Music); no adapter destination"
                    .to_string(),
        };
        let live = crate::download::ResolutionError::NoUsableAccount {
            service_name: "qobuz".to_string(),
            reason: "Qobuz has this track, but no Qobuz account has a valid subscription"
                .to_string(),
        };
        assert_eq!(
            skipped_track_reason(&original, Some(&live)),
            Some("Qobuz has this track, but no Qobuz account has a valid subscription")
        );
        assert_eq!(
            skipped_track_reason(&original, None),
            Some("Track only has catalogue sources (Spotify/Apple Music); no adapter destination")
        );
    }

    #[test]
    fn account_blocked_skips_stay_retryable_and_catalogue_only_do_not() {
        let blocked = crate::download::ResolutionError::NoUsableAccount {
            service_name: "qobuz".into(),
            reason: "Qobuz has this track, but no Qobuz account has a valid subscription".into(),
        };
        let catalogue = crate::download::ResolutionError::NoProvider {
            reason: "Track only has catalogue sources".into(),
        };
        assert!(skip_is_account_blocked(&catalogue, Some(&blocked)));
        assert!(skip_is_account_blocked(&blocked, None));
        assert!(!skip_is_account_blocked(&catalogue, None));
    }

    /// Otros fallos del resolver (DB, ambigüedad, cuentas...) no se disfrazan de
    /// "sin fuente": la búsqueda viva no es un comodín para todo error.
    #[test]
    fn live_resolution_does_not_cover_other_resolution_errors() {
        let db_error = crate::download::ResolutionError::DatabaseError {
            reason: "reading track_sources: database is locked".to_string(),
        };
        assert!(!should_live_resolve_missing_source(
            &db_error, true, true, true
        ));
    }
}

#[cfg(test)]
mod active_queue_registry_tests {
    use super::*;

    /// #649 (revisión): tras un reclaim, la misma fila puede tener dos guards.
    /// El id sigue vivo hasta que cae el último.
    #[test]
    fn queue_id_stays_live_until_the_last_guard_drops() {
        let state = DownloadWorkerState::default();
        let first = ActiveDownloadGuard::new(state.clone(), 7);
        let second = ActiveDownloadGuard::new(state.clone(), 7);
        assert!(state.active_queue_ids().contains(&7));

        drop(first);
        assert!(
            state.active_queue_ids().contains(&7),
            "el segundo guard sigue vivo: el barrido de 1 h no puede matarlo"
        );

        drop(second);
        assert!(state.active_queue_ids().is_empty());
    }
}

#[cfg(test)]
mod network_exhausted_retry_tests {
    async fn worker_with_downloading_row(
        retry_count: i64,
    ) -> (super::DownloadWorker, sqlx::SqlitePool) {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE download_queue (id INTEGER PRIMARY KEY, status TEXT, service_name TEXT, error_message TEXT, last_error TEXT, retry_count INTEGER NOT NULL DEFAULT 0, decision_reason TEXT, failure_class TEXT, failure_detail TEXT, next_attempt_at TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO download_queue (id, status, service_name, retry_count) VALUES (9, 'downloading', 'qobuz', ?)",
        )
        .bind(retry_count)
        .execute(&pool)
        .await
        .unwrap();
        let worker = super::DownloadWorker::new(pool.clone(), super::DownloadWorkerState::new(1));
        (worker, pool)
    }

    const STREAM_ERROR: &str = "NetworkExhausted: Qobuz network stream exhausted retries: error sending request for url (https://stream.example.test/file) after 4 attempts";

    /// #862: el agotamiento de red del stream ya no cierra la fila como
    /// definitiva en el primer intento: queda `failed` con `next_attempt_at`
    /// para que el claim la retome.
    #[tokio::test]
    async fn network_exhausted_is_rescheduled_with_backoff() {
        let (worker, pool) = worker_with_downloading_row(0).await;
        worker.mark_failed(9, STREAM_ERROR).await;
        let row: (String, i64, Option<String>) = sqlx::query_as(
            "SELECT status, retry_count, next_attempt_at FROM download_queue WHERE id = 9",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.0, "failed");
        assert_eq!(row.1, 1);
        assert!(
            row.2.is_some(),
            "un fallo de red transitorio debe programar next_attempt_at"
        );
    }

    /// El reintento es acotado: con el presupuesto gastado la fila queda
    /// definitiva y conserva la clase `network_exhausted`.
    #[tokio::test]
    async fn network_exhausted_is_bounded_by_retry_budget() {
        let spent = i64::from(syncify_core_domain::job_state::MAX_AUTOMATIC_ATTEMPTS);
        let (worker, pool) = worker_with_downloading_row(spent).await;
        worker.mark_failed(9, STREAM_ERROR).await;
        let row: (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT status, next_attempt_at, failure_class FROM download_queue WHERE id = 9",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.0, "failed");
        assert!(row.1.is_none(), "sin presupuesto no hay más reintentos");
        assert_eq!(row.2.as_deref(), Some("network_exhausted"));
    }
}

#[cfg(test)]
mod repeat_delivery_rejection_tests {
    use super::delivery_already_rejected_for_item;

    async fn pool_with_rows(rows: &[(i64, &str, &str, &str, &str)]) -> sqlx::SqlitePool {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE download_queue (id INTEGER PRIMARY KEY, track_id INTEGER, status TEXT, error_message TEXT, effective_service TEXT, effective_service_track_id TEXT, started_at TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        for (id, status, error, service, item) in rows {
            sqlx::query(
                "INSERT INTO download_queue (id, track_id, status, error_message, effective_service, effective_service_track_id, started_at) \
                 VALUES (?, 1, ?, ?, ?, ?, datetime('now', '-1 hour'))",
            )
            .bind(*id)
            .bind(*status)
            .bind(*error)
            .bind(*service)
            .bind(*item)
            .execute(&pool)
            .await
            .unwrap();
        }
        pool
    }

    const REJECTION: &str = "DeliveryVerificationFailed: isrc mismatch";

    /// #871: el mismo ítem ya rechazado por el gate en otra fila no se baja otra vez.
    #[tokio::test]
    async fn an_item_rejected_by_the_gate_is_not_downloaded_again() {
        let pool = pool_with_rows(&[(1, "failed", REJECTION, "qobuz", "item-a")]).await;
        assert!(delivery_already_rejected_for_item(&pool, 2, 1, "Qobuz", "item-a").await);
    }

    /// #871: otro ítem, otra pista, la propia fila, una fila que ya no está
    /// `failed` o un fallo que no es del gate no bloquean la descarga.
    #[tokio::test]
    async fn only_the_same_item_rejected_by_the_gate_blocks_the_download() {
        let pool = pool_with_rows(&[
            (1, "failed", REJECTION, "qobuz", "item-a"),
            (3, "queued", REJECTION, "qobuz", "item-c"),
            (4, "failed", "NetworkExhausted: stream", "qobuz", "item-d"),
            (
                5,
                "failed",
                "DeliveryVerificationFailed: this item was not downloaded again",
                "qobuz",
                "item-e",
            ),
        ])
        .await;
        for (queue_id, track_id, service, item, case) in [
            (2, 1, "qobuz", "item-b", "otro ítem"),
            (2, 9, "qobuz", "item-a", "otra pista"),
            (1, 1, "qobuz", "item-a", "la propia fila"),
            (2, 1, "tidal", "item-a", "otro proveedor"),
            (2, 1, "qobuz", "item-c", "la fila ya está en cola"),
            (2, 1, "qobuz", "item-d", "fallo de red"),
            (2, 1, "qobuz", "item-e", "fila que solo remite a otra"),
        ] {
            assert!(
                !delivery_already_rejected_for_item(&pool, queue_id, track_id, service, item).await,
                "{case}"
            );
        }
    }

    /// #871: un rechazo de hace más de un día ya no cuenta (el catálogo o las
    /// reglas pudieron cambiar).
    #[tokio::test]
    async fn an_old_rejection_does_not_block_the_download() {
        let pool = pool_with_rows(&[(1, "failed", REJECTION, "qobuz", "item-a")]).await;
        sqlx::query("UPDATE download_queue SET started_at = datetime('now', '-3 days')")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!delivery_already_rejected_for_item(&pool, 2, 1, "qobuz", "item-a").await);
    }
}

#[cfg(test)]
mod delivery_next_candidate_tests {
    use super::{
        gate_rejection_tries_next_candidate, rejected_items, with_candidates_tried, AttemptedRoute,
        DeliveryRetry, GateRejection, MAX_DELIVERY_CANDIDATES,
    };

    /// #939 (revisión): si el adaptador bajó un reemplazo del ítem fijado, el
    /// rechazo excluye el entregado (primero) y también el pedido, en un solo
    /// intento; sin entregado conocido manda el enrutado.
    #[test]
    fn a_rejected_replacement_excludes_the_delivered_and_the_routed_item() {
        assert_eq!(
            rejected_items(Some("qobuz"), Some("111"), Some("999")),
            vec![
                ("qobuz".to_string(), "999".to_string()),
                ("qobuz".to_string(), "111".to_string())
            ]
        );
        assert_eq!(
            rejected_items(Some("qobuz"), Some("111"), Some("111")),
            vec![("qobuz".to_string(), "111".to_string())]
        );
        assert_eq!(
            rejected_items(Some("tidal"), Some("111"), None),
            vec![("tidal".to_string(), "111".to_string())]
        );
        assert!(rejected_items(None, Some("111"), Some("999")).is_empty());

        let mut retry = DeliveryRetry::default();
        retry.record_attempt(
            vec![
                (Some(7), "qobuz".to_string(), "999".to_string()),
                (Some(7), "qobuz".to_string(), "111".to_string()),
            ],
            rejection("DeliveryVerificationFailed: isrc mismatch"),
        );
        assert!(retry.exclusions.excludes_identity(7, "999"));
        assert!(retry.exclusions.excludes_identity(7, "111"));
        assert_eq!(retry.tried, 1, "dos ítems, un solo intento del presupuesto");
        assert!(retry.can_try_another());
    }

    fn rejection(error: &str) -> GateRejection {
        GateRejection {
            error: error.to_string(),
            route: AttemptedRoute::default(),
            review: None,
        }
    }

    /// #939: los veredictos que dicen que ESE fichero no es la pista, o que no se
    /// puede confirmar, prueban otro candidato; la calidad estricta no.
    #[test]
    fn only_wrong_file_verdicts_try_the_next_candidate() {
        assert!(gate_rejection_tries_next_candidate(
            "duration out of tolerance: physical 181.8s vs catalog 177.1s (±4.0s)"
        ));
        assert!(gate_rejection_tries_next_candidate(
            "isrc mismatch: delivered item 'USA560790989' vs catalog 'ES64E2403644'"
        ));
        assert!(gate_rejection_tries_next_candidate(
            "IdentityConflict: delivery needs manual review: title differs"
        ));
        assert!(!gate_rejection_tries_next_candidate(
            "RejectedQuality: requested hires but delivered lossless under strict quality policy"
        ));
        assert!(!gate_rejection_tries_next_candidate(
            "delivery verification task was cancelled"
        ));
    }

    /// Cada ítem rechazado se excluye del plan y de la búsqueda, una sola vez,
    /// y el presupuesto acota los intentos.
    #[test]
    fn rejected_items_are_excluded_once_and_the_budget_is_bounded() {
        let mut retry = DeliveryRetry::default();
        assert!(retry.can_try_another());
        retry.record(
            Some(7),
            "Qobuz".to_string(),
            "111".to_string(),
            rejection("DeliveryVerificationFailed: isrc mismatch"),
        );
        retry.record(
            Some(7),
            "qobuz".to_string(),
            "111".to_string(),
            rejection("DeliveryVerificationFailed: isrc mismatch"),
        );
        assert!(retry.was_rejected("QOBUZ", "111"));
        assert!(!retry.was_rejected("qobuz", "222"));
        assert_eq!(retry.rejected.len(), 1);
        assert!(retry.exclusions.excludes_identity(7, "111"));
        assert_eq!(retry.exclusions.excluded_identities.len(), 1);

        // El intento en curso es el `tried + 1`: el último que cabe en el
        // presupuesto ya no pide otro candidato.
        while retry.can_try_another() {
            let item = format!("item-{}", retry.rejected.len());
            retry.record(
                None,
                "tidal".to_string(),
                item,
                rejection("DeliveryVerificationFailed: duration out of tolerance"),
            );
        }
        assert_eq!(retry.tried + 1, MAX_DELIVERY_CANDIDATES);
    }

    #[test]
    fn the_final_error_says_how_many_candidates_were_tried() {
        let error = "DeliveryVerificationFailed: isrc mismatch";
        assert_eq!(with_candidates_tried(error, 1, false), error);
        assert_eq!(
            with_candidates_tried(error, 2, false),
            format!("{error} [2 candidates tried]")
        );
        assert_eq!(
            with_candidates_tried(error, 1, true),
            format!("{error} [1 candidate tried; no other candidate left]")
        );
    }
}

#[cfg(test)]
mod replaced_file_tests {
    use super::*;

    /// #891: Tidal apunta el fichero nuevo en el ledger antes del gate. Si la
    /// extensión cambia, el anterior se quedaba en la biblioteca sin dueño.
    #[tokio::test]
    async fn a_new_extension_retires_the_previous_file() {
        let db = crate::db::test_migrated_memory_pool().await;
        let library = tempfile::tempdir().unwrap();
        let old = library.path().join("song.m4a");
        let new = library.path().join("song.flac");
        std::fs::write(&old, b"aac").unwrap();
        sqlx::query("INSERT INTO tracks (id, title) VALUES (5, 'Song')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO download_queue (id, track_id, status) VALUES (9, 5, 'downloading')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (5, ?)")
            .bind(old.to_str())
            .execute(&db)
            .await
            .unwrap();
        let previous =
            crate::download::previous_delivery::PreviousDelivery::protect(&db, library.path(), 5)
                .await
                .expect("the track has a file");
        let worker = DownloadWorker {
            previous: Some(Arc::new(previous)),
            previous_lyrics: Default::default(),
            ..DownloadWorker::new(db.clone(), DownloadWorkerState::new(1))
        };
        std::fs::write(&new, b"flac").unwrap();
        sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = 5")
            .bind(new.to_str())
            .execute(&db)
            .await
            .unwrap();

        let outcome = worker
            .mark_complete(
                9,
                &crate::download::DownloadResult {
                    file_path: new.to_string_lossy().into_owned(),
                    service: "tidal".to_string(),
                    ..Default::default()
                },
            )
            .await;

        assert_eq!(outcome, CompletionOutcome::Completed);
        assert!(new.exists());
        assert!(!old.exists());
    }
}

#[cfg(test)]
mod failure_detail_tests {
    use super::{failure_detail_for, FailureDetail, FailureDetailKind};

    #[test]
    fn delivery_verification_single_isrc_mismatch_strips_quarantine_path() {
        let err = "DeliveryVerificationFailed: isrc mismatch: delivered item 'USRC17607839' vs catalog 'GBAYE0601498' (rejected file quarantined at /home/user/Music/.quarantine/song.flac)";
        let detail = failure_detail_for("delivery_verification_failed", err).expect("detail");
        assert_eq!(detail.kind, FailureDetailKind::DeliveryVerification);
        assert!(detail.summary.contains("ISRC"));
        assert!(!detail.summary.contains("/home/user"));
        assert!(detail.reasons.is_empty());
    }

    #[test]
    fn delivery_verification_multiple_mismatches_returns_summary_and_reasons() {
        let err = "DeliveryVerificationFailed: isrc mismatch: delivered item 'A' vs catalog 'B'; duration out of tolerance: physical 180.0s vs catalog 215.5s (allowed ±2.0s); tag 'album' mismatch: file 'Live' vs catalog 'Studio'";
        let detail = failure_detail_for("delivery_verification_failed", err).expect("detail");
        assert_eq!(detail.kind, FailureDetailKind::DeliveryVerification);
        assert_eq!(detail.reasons.len(), 3);
        assert!(detail.reasons[0].contains("ISRC"));
        assert!(detail.reasons[1].contains("180.0s"));
        assert!(detail.reasons[1].contains("215.5s"));
        assert!(detail.reasons[2].contains("album"));
    }

    #[test]
    fn database_write_and_internal_errors_produce_plain_language_details() {
        let db_full = failure_detail_for(
            "database_failed",
            "The file was downloaded but could not be recorded in the library: SQLITE_FULL: database or disk is full",
        )
        .expect("db detail");
        assert_eq!(db_full.kind, FailureDetailKind::DatabaseWrite);
        assert!(db_full.summary.contains("disk is full"));
        assert!(!db_full.summary.contains("SQLITE_FULL"));

        let internal = failure_detail_for(
            "internal_error",
            "The download stopped because of an internal error: panicked at src/worker.rs:123",
        )
        .expect("internal detail");
        assert_eq!(internal.kind, FailureDetailKind::InternalError);
        assert!(!internal.summary.contains("worker.rs"));

        assert!(failure_detail_for("timeout", "timed out").is_none());
    }

    #[tokio::test]
    async fn queue_query_hydrates_structured_detail_and_preserves_legacy_null_rows() {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query(
            "INSERT INTO tracks (id, title) VALUES (10, 'Modern Track'), (11, 'Legacy Track')",
        )
        .execute(&db)
        .await
        .unwrap();
        let detail = FailureDetail {
            kind: FailureDetailKind::DeliveryVerification,
            summary: "Track duration mismatch (downloaded 30.0s vs expected 210.0s).".to_string(),
            reasons: Vec::new(),
        };
        let detail_json = serde_json::to_string(&detail).unwrap();
        sqlx::query(
            "INSERT INTO download_queue (id, track_id, status, failure_class, failure_detail, error_message) \
             VALUES (100, 10, 'failed', 'delivery_verification_failed', ?, 'DeliveryVerificationFailed: duration out of tolerance'), \
                    (101, 11, 'failed', 'delivery_verification_failed', NULL, 'DeliveryVerificationFailed: legacy row')",
        )
        .bind(&detail_json)
        .execute(&db)
        .await
        .unwrap();

        let rows = crate::commands::queue::perform_get_queue(
            &db,
            Some("failed".into()),
            None,
            None,
            Some(true),
        )
        .await
        .unwrap();
        let modern = rows.iter().find(|r| r.id == 100).expect("modern row");
        assert_eq!(modern.failure_detail.as_ref(), Some(&detail));

        let legacy = rows.iter().find(|r| r.id == 101).expect("legacy row");
        assert_eq!(legacy.failure_detail, None);
    }
}

#[cfg(test)]
mod album_replaygain_settlement_tests {
    use super::*;

    async fn seed_two_track_album(
        db: &sqlx::SqlitePool,
        dir: &std::path::Path,
        album_id: i64,
        retry_count_t2: i64,
    ) -> (i64, i64, std::path::PathBuf) {
        sqlx::query(
            "UPDATE audio_processing_settings SET replay_gain_mode = 'album', target_loudness_lufs = -18.0 WHERE id = 1",
        )
        .execute(db)
        .await
        .unwrap();

        sqlx::query("INSERT INTO albums (id, title) VALUES (?, 'Test Album')")
            .bind(album_id)
            .execute(db)
            .await
            .unwrap();

        let t1 = album_id * 10 + 1;
        let t2 = album_id * 10 + 2;
        sqlx::query(
            "INSERT INTO tracks (id, title, album_id) VALUES (?, 'Track 1', ?), (?, 'Track 2', ?)",
        )
        .bind(t1)
        .bind(album_id)
        .bind(t2)
        .bind(album_id)
        .execute(db)
        .await
        .unwrap();

        let path1 = dir.join(format!("album_{album_id}_t1.mp3"));
        std::fs::write(&path1, [0xFFu8, 0xFB, 0x90, 0x00, 1, 2, 3, 4]).unwrap();
        crate::services::download_replaygain::seed_measurement_for_test(&path1, -12.0, 0.85);

        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, effective_service, file_size_bytes, file_hash)
             VALUES (?, ?, 'qobuz', 8, 'initial_hash')",
        )
        .bind(t1)
        .bind(path1.to_string_lossy().to_string())
        .execute(db)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO download_queue (id, track_id, status, service_name, retry_count)
             VALUES (?, ?, 'complete', 'qobuz', 0), (?, ?, 'downloading', 'qobuz', ?)",
        )
        .bind(t1)
        .bind(t1)
        .bind(t2)
        .bind(t2)
        .bind(retry_count_t2)
        .execute(db)
        .await
        .unwrap();

        (t1, t2, path1)
    }

    #[tokio::test]
    async fn permanent_failure_on_final_track_triggers_album_replaygain_for_siblings() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let (t1, q2, _path1) = seed_two_track_album(&db, dir.path(), 50_001, 0).await;

        let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));
        worker
            .mark_permanent_failure(q2, "failed", "RejectedQuality: Track not found on provider")
            .await;

        let (gain, peak): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT replaygain_album_gain, replaygain_album_peak FROM tracks WHERE id = ?",
        )
        .bind(t1)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(gain.as_deref(), Some("-6.00 dB"));
        assert_eq!(peak.as_deref(), Some("0.850000"));
    }

    #[tokio::test]
    async fn cancelled_no_provider_final_track_triggers_album_replaygain_for_siblings() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let (t1, q2, _path1) = seed_two_track_album(&db, dir.path(), 50_003, 0).await;

        let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));
        worker
            .mark_no_provider(q2, None, "No provider adapter available")
            .await;

        let (gain, peak): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT replaygain_album_gain, replaygain_album_peak FROM tracks WHERE id = ?",
        )
        .bind(t1)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(gain.as_deref(), Some("-6.00 dB"));
        assert_eq!(peak.as_deref(), Some("0.850000"));
    }

    #[tokio::test]
    async fn retryable_failure_defers_while_exhausted_failure_triggers_album_replaygain() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let (t1, q2, _path1) = seed_two_track_album(&db, dir.path(), 50_002, 0).await;

        let worker = DownloadWorker::new(db.clone(), DownloadWorkerState::new(1));
        // Transient network error with retries remaining -> next_attempt_at IS NOT NULL.
        worker.mark_failed(q2, "HTTP 503 service unavailable").await;

        let (next_attempt,): (Option<String>,) =
            sqlx::query_as("SELECT next_attempt_at FROM download_queue WHERE id = ?")
                .bind(q2)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            next_attempt.is_some(),
            "transient failure should schedule retry"
        );

        let gain_after_retryable: Option<String> =
            sqlx::query_scalar("SELECT replaygain_album_gain FROM tracks WHERE id = ?")
                .bind(t1)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            gain_after_retryable.is_none(),
            "retryable failure must not trigger album ReplayGain prematurely"
        );

        // Now simulate retry budget exhausted on next attempt.
        sqlx::query(
            "UPDATE download_queue SET status = 'downloading', retry_count = 100 WHERE id = ?",
        )
        .bind(q2)
        .execute(&db)
        .await
        .unwrap();

        worker.mark_failed(q2, "HTTP 503 service unavailable").await;

        let (next_attempt_final,): (Option<String>,) =
            sqlx::query_as("SELECT next_attempt_at FROM download_queue WHERE id = ?")
                .bind(q2)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            next_attempt_final.is_none(),
            "exhausted retry budget must leave next_attempt_at NULL"
        );

        let gain_after_exhausted: Option<String> =
            sqlx::query_scalar("SELECT replaygain_album_gain FROM tracks WHERE id = ?")
                .bind(t1)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(gain_after_exhausted.as_deref(), Some("-6.00 dB"));
    }
}
