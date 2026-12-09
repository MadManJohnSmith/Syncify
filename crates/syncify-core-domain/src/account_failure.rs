//! Taxonomía de fallos por cuenta y política de pausa/backoff (#448, ADR-0007
//! decisiones 4 y 12).
//!
//! [`ErrorTaxonomy`](crate::errors::ErrorTaxonomy) clasifica una operación
//! (una pista, un fichero). Esta taxonomía clasifica el estado de la CUENTA
//! frente al proveedor y decide qué hace el orquestador con ella:
//!
//! - [`AccountFailure::AuthExpired`]: 401/403. Solo esa cuenta se marca; su
//!   sync y sus descargas quedan pausados hasta reautenticar. No reintenta:
//!   reintentar contra una credencial rechazada es un bucle.
//! - [`AccountFailure::ProviderUnavailable`]: 5xx y 429. Se muestra como
//!   proveedor no disponible y se reintenta con backoff; la cuenta sigue
//!   válida y habilitada.
//! - [`AccountFailure::Network`]: timeout, DNS o conexión. Igual que el
//!   anterior para la cuenta, pero el aviso nombra la red, no al proveedor.
//! - [`AccountFailure::Permanent`]: 4xx no recuperable o error no
//!   clasificable. Se registra el hueco y no se reintenta; no pausa la cuenta.
//!
//! La política es pura: ni red ni BD. `src-tauri` la aplica a las puertas de
//! sync y descargas (marca `credentials_invalid`, filtro de participación y
//! claim de la cola) y el scheduler la usa para programar el reintento.

use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::errors::ErrorTaxonomy;

/// Base del backoff de un fallo reintentable; se duplica por fallo consecutivo.
pub const BACKOFF_BASE_SECS: u64 = 5 * 60;

/// Techo del backoff calculado.
pub const BACKOFF_MAX_SECS: u64 = 6 * 60 * 60;

/// Quién falló y qué se puede hacer con la cuenta afectada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountFailure {
    /// La credencial fue rechazada (401/403): reautenticar y no reintentar.
    AuthExpired,
    /// El proveedor respondió con error de servicio (5xx/429): reintentar.
    ProviderUnavailable,
    /// No hubo respuesta (timeout, DNS, conexión): reintentar.
    Network,
    /// Fallo no recuperable del ítem o de la petición: registrar y seguir.
    Permanent,
}

/// Acción que la política dicta para una cuenta tras clasificar su fallo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountDisposition {
    /// Marcar la cuenta para reautenticar y pausar su sync y descargas.
    PauseForReauth,
    /// Mantener la cuenta y reprogramar el siguiente intento tras el backoff.
    RetryAfter(Duration),
    /// Registrar el hueco y no reintentar automáticamente.
    RecordGap,
}

impl AccountFailure {
    /// Clasificación por el status HTTP de la respuesta.
    ///
    /// Un 401/403 es un veredicto sobre la credencial; un 5xx o un 429 es un
    /// veredicto sobre la disponibilidad del proveedor; el resto de 4xx es del
    /// ítem o de la petición y no se arregla reintentando.
    pub fn from_http_status(status: u16) -> Self {
        match status {
            401 | 403 => AccountFailure::AuthExpired,
            408 | 425 => AccountFailure::Network,
            429 | 500..=599 => AccountFailure::ProviderUnavailable,
            _ => AccountFailure::Permanent,
        }
    }

    /// Clasificación de un mensaje de error ya construido.
    ///
    /// El prefijo `RequiresAuth` es contrato de la app y manda sobre cualquier
    /// heurística posterior: si el orquestador ya decidió que la credencial
    /// está rechazada, un `timeout` añadido al mensaje no lo convierte en red.
    pub fn classify(message: &str) -> Self {
        let lower = message.to_lowercase();

        if has_auth_marker(&lower) {
            return AccountFailure::AuthExpired;
        }
        if let Some(status) = http_status(&lower) {
            return AccountFailure::from_http_status(status);
        }
        if has_provider_marker(&lower) {
            return AccountFailure::ProviderUnavailable;
        }
        if has_network_marker(&lower) {
            return AccountFailure::Network;
        }
        AccountFailure::Permanent
    }

    /// Traducción de la taxonomía por operación a la taxonomía por cuenta.
    ///
    /// `AuthRefreshable` es un refresco en curso, no un rechazo probado: se
    /// trata como reintentable para no pausar una cuenta sana. `Cancelled` no
    /// es un fallo y no vuelve a intentarse.
    pub fn from_taxonomy(taxonomy: &ErrorTaxonomy) -> Self {
        match taxonomy {
            ErrorTaxonomy::AuthInvalid { .. } => AccountFailure::AuthExpired,
            ErrorTaxonomy::AuthRefreshable { .. } => AccountFailure::Network,
            ErrorTaxonomy::RateLimited { .. } => AccountFailure::ProviderUnavailable,
            ErrorTaxonomy::TemporaryNetworkFailure { message, .. } => {
                match AccountFailure::classify(message) {
                    AccountFailure::AuthExpired | AccountFailure::Permanent => {
                        AccountFailure::Network
                    }
                    other => other,
                }
            }
            ErrorTaxonomy::Timeout { .. } => AccountFailure::Network,
            // El proveedor respondió: el ítem o el payload fallaron, pero el
            // transporte está vivo. No es una caída del servicio ni una
            // credencial rechazada, así que tampoco se reintenta solo.
            ErrorTaxonomy::UnavailableFromProvider { .. }
            | ErrorTaxonomy::MalformedProviderPayload { .. } => AccountFailure::Permanent,
            _ => AccountFailure::Permanent,
        }
    }

    /// `true` solo para los fallos que el orquestador debe reintentar.
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            AccountFailure::ProviderUnavailable | AccountFailure::Network
        )
    }

    /// `true` solo cuando hay que marcar la cuenta y detener su trabajo.
    pub fn pauses_account(self) -> bool {
        self == AccountFailure::AuthExpired
    }

    /// Literal estable para logs, persistencia y diagnóstico.
    pub fn as_str(self) -> &'static str {
        match self {
            AccountFailure::AuthExpired => "auth_expired",
            AccountFailure::ProviderUnavailable => "provider_unavailable",
            AccountFailure::Network => "network",
            AccountFailure::Permanent => "permanent",
        }
    }

    /// Texto de aviso que ve el usuario.
    pub fn notice(self) -> &'static str {
        match self {
            AccountFailure::AuthExpired => "Reconnect required",
            AccountFailure::ProviderUnavailable => "Provider unavailable",
            AccountFailure::Network => "Network unavailable",
            AccountFailure::Permanent => "Could not complete the operation",
        }
    }

    /// Decisión completa para la cuenta tras `consecutive_failures` fallos.
    pub fn disposition(self, consecutive_failures: u32) -> AccountDisposition {
        if self.pauses_account() {
            return AccountDisposition::PauseForReauth;
        }
        match self.retry_delay(consecutive_failures) {
            Some(delay) => AccountDisposition::RetryAfter(delay),
            None => AccountDisposition::RecordGap,
        }
    }

    /// Backoff exponencial para un fallo reintentable.
    ///
    /// `consecutive_failures` es 1-based; un 0 se trata como el primer fallo.
    /// Nunca devuelve `Some` para `AuthExpired` ni `Permanent`: esas clases no
    /// entran en bucle de reintentos.
    pub fn retry_delay(self, consecutive_failures: u32) -> Option<Duration> {
        if !self.is_retryable() {
            return None;
        }
        let failures = consecutive_failures.max(1);
        let exponent = (failures - 1).min(20);
        let secs = BACKOFF_BASE_SECS
            .saturating_mul(1u64 << exponent)
            .min(BACKOFF_MAX_SECS);
        Some(Duration::from_secs(secs))
    }
}

/// Frases que solo aparecen cuando el proveedor rechazó la credencial.
fn has_auth_marker(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "requiresauth",
        "requires auth",
        "unauthorized",
        "forbidden",
        "authentication failed",
        "auth failed",
        "invalid_grant",
        "invalid token",
        "token expired",
        "session expired",
        "credentials rejected",
        "reconnect required",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Frases que atribuyen el fallo al servicio, no a la red local.
fn has_provider_marker(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "rate limit",
        "rate-limit",
        "ratelimit",
        "too many requests",
        "internal server error",
        "bad gateway",
        "gateway timeout",
        "service unavailable",
        "server error",
        "sourceunavailable",
        "source unavailable",
        "temporarily unavailable",
        "upstream",
        "5xx",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Frases de transporte: no hubo respuesta del proveedor.
fn has_network_marker(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "networkerror",
        "network error",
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
        "networkexhausted",
        "broken pipe",
        "unreachable",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Extrae el status HTTP de los formatos que usan los clientes del árbol
/// (`HTTP 401`, `HTTP/1.1 503`, `status 403`, `(500)`, `: 404`).
fn http_status(lower: &str) -> Option<u16> {
    const PREFIXES: &[&str] = &[
        "http/1.1 ",
        "http/2.0 ",
        "http/2 ",
        "http ",
        "status code ",
        "status ",
        "error ",
        "code ",
        ": ",
        "(",
    ];
    for prefix in PREFIXES {
        let mut rest = lower;
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
            if digits.len() == 3 {
                if let Ok(code) = digits.parse::<u16>() {
                    if (100..=599).contains(&code) {
                        return Some(code);
                    }
                }
            }
            rest = after;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_401_o_403_solo_es_credencial_vencida() {
        for message in [
            "HTTP 401 Unauthorized",
            "HTTP/1.1 403 Forbidden",
            "status 401",
            "(403)",
            "Qobuz session rejected (401) while fetching favorites",
            "RequiresAuth: Spotify authentication failed: 401",
            "invalid_grant: token expired",
            "authentication failed",
        ] {
            assert_eq!(
                AccountFailure::classify(message),
                AccountFailure::AuthExpired,
                "{message}"
            );
        }
        assert_eq!(
            AccountFailure::from_http_status(401),
            AccountFailure::AuthExpired
        );
        assert_eq!(
            AccountFailure::from_http_status(403),
            AccountFailure::AuthExpired
        );
        assert!(AccountFailure::AuthExpired.pauses_account());
        assert!(!AccountFailure::AuthExpired.is_retryable());
        assert_eq!(
            AccountFailure::AuthExpired.disposition(3),
            AccountDisposition::PauseForReauth
        );
        assert_eq!(AccountFailure::AuthExpired.retry_delay(3), None);
    }

    #[test]
    fn un_5xx_es_proveedor_no_disponible_y_reintenta() {
        for message in [
            "HTTP 500 Internal Server Error",
            "HTTP 502 Bad Gateway",
            "HTTP/1.1 503 Service Unavailable",
            "HTTP 504 Gateway Timeout",
            "429 Too Many Requests",
            "rate limit exceeded",
        ] {
            assert_eq!(
                AccountFailure::classify(message),
                AccountFailure::ProviderUnavailable,
                "{message}"
            );
        }
        assert_eq!(
            AccountFailure::from_http_status(503),
            AccountFailure::ProviderUnavailable
        );
        assert_eq!(
            AccountFailure::from_http_status(429),
            AccountFailure::ProviderUnavailable
        );
        assert!(AccountFailure::ProviderUnavailable.is_retryable());
        assert!(!AccountFailure::ProviderUnavailable.pauses_account());
        assert_eq!(
            AccountFailure::ProviderUnavailable.notice(),
            "Provider unavailable"
        );
    }

    #[test]
    fn un_fallo_de_red_es_network_y_reintenta() {
        for message in [
            "error sending request for url",
            "error trying to connect: dns error",
            "connection reset by peer",
            "timed out after 30s",
            "NetworkExhausted: stream failed",
            "HTTP 408 Request Timeout",
        ] {
            assert_eq!(
                AccountFailure::classify(message),
                AccountFailure::Network,
                "{message}"
            );
        }
        assert_eq!(
            AccountFailure::from_http_status(408),
            AccountFailure::Network
        );
        assert!(AccountFailure::Network.is_retryable());
        assert!(!AccountFailure::Network.pauses_account());
        assert_eq!(AccountFailure::Network.notice(), "Network unavailable");
    }

    #[test]
    fn un_4xx_o_un_error_ilegible_es_permanente() {
        for message in [
            "HTTP 404 Not Found",
            "HTTP 422 Unprocessable Entity",
            "unexpected JSON payload",
            "malformed provider response",
        ] {
            assert_eq!(
                AccountFailure::classify(message),
                AccountFailure::Permanent,
                "{message}"
            );
        }
        assert_eq!(
            AccountFailure::from_http_status(400),
            AccountFailure::Permanent
        );
        assert!(!AccountFailure::Permanent.is_retryable());
        assert!(!AccountFailure::Permanent.pauses_account());
        assert_eq!(
            AccountFailure::Permanent.disposition(1),
            AccountDisposition::RecordGap
        );
    }

    #[test]
    fn el_backoff_crece_y_tiene_techo() {
        assert_eq!(
            AccountFailure::ProviderUnavailable.retry_delay(0),
            Some(Duration::from_secs(BACKOFF_BASE_SECS)),
            "un contador en cero equivale al primer fallo"
        );
        assert_eq!(
            AccountFailure::ProviderUnavailable.retry_delay(1),
            Some(Duration::from_secs(BACKOFF_BASE_SECS))
        );
        assert_eq!(
            AccountFailure::Network.retry_delay(2),
            Some(Duration::from_secs(BACKOFF_BASE_SECS * 2))
        );
        assert_eq!(
            AccountFailure::Network.retry_delay(3),
            Some(Duration::from_secs(BACKOFF_BASE_SECS * 4))
        );
        assert_eq!(
            AccountFailure::ProviderUnavailable.retry_delay(99),
            Some(Duration::from_secs(BACKOFF_MAX_SECS))
        );
        assert_eq!(AccountFailure::Permanent.retry_delay(1), None);
    }

    #[test]
    fn la_taxonomia_por_operacion_se_traduce_sin_pausar_cuentas_sanas() {
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::AuthInvalid {
                message: "401".into()
            }),
            AccountFailure::AuthExpired
        );
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::AuthRefreshable {
                message: "refreshing".into()
            }),
            AccountFailure::Network
        );
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::RateLimited {
                provider: "qobuz".into(),
                retry_after_sec: Some(30)
            }),
            AccountFailure::ProviderUnavailable
        );
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::Timeout {
                endpoint: "qobuz".into(),
                elapsed_ms: 30_000
            }),
            AccountFailure::Network
        );
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::UnavailableFromProvider {
                provider: "qobuz".into(),
                item_id: "1".into(),
                reason: "503".into()
            }),
            AccountFailure::Permanent,
            "el ítem no disponible no es una caída del proveedor"
        );
        assert_eq!(
            AccountFailure::from_taxonomy(&ErrorTaxonomy::RejectedQuality {
                requested: "FLAC".into(),
                obtained: "MP3".into(),
                reason: "short".into()
            }),
            AccountFailure::Permanent
        );
    }

    /// En segundos, no en función de las constantes: el primer reintento de
    /// una cuenta espera cinco minutos y el techo son seis horas (el
    /// scheduler reutiliza ambas como `BACKOFF_BASE` y `BACKOFF_MAX`).
    #[test]
    fn el_backoff_empieza_en_cinco_minutos_y_se_corta_en_seis_horas() {
        let secs = |n| AccountFailure::Network.retry_delay(n).map(|d| d.as_secs());
        assert_eq!(secs(1), Some(300));
        assert_eq!(secs(2), Some(600));
        assert_eq!(secs(7), Some(19_200), "64 × 5 min aún no llega al techo");
        assert_eq!(secs(8), Some(21_600), "128 × 5 min se corta en 6 h");
        assert_eq!(
            AccountFailure::ProviderUnavailable.disposition(1),
            AccountDisposition::RetryAfter(Duration::from_secs(300))
        );
    }

    /// Un fallo de transporte no es un veredicto sobre la credencial ni
    /// sobre el ítem: aunque el mensaje cite un 401 o no diga nada útil, la
    /// cuenta se reintenta. Un 5xx citado sí apunta al proveedor.
    #[test]
    fn un_fallo_de_red_temporal_se_reintenta_aunque_el_mensaje_cite_un_401() {
        let temporary = |message: &str| {
            AccountFailure::from_taxonomy(&ErrorTaxonomy::TemporaryNetworkFailure {
                endpoint: "qobuz".into(),
                message: message.into(),
            })
        };
        assert_eq!(
            temporary("connection reset by peer"),
            AccountFailure::Network
        );
        assert_eq!(
            temporary("HTTP 503 Service Unavailable"),
            AccountFailure::ProviderUnavailable
        );
        assert_eq!(temporary("HTTP 401 Unauthorized"), AccountFailure::Network);
        assert_eq!(temporary("algo ilegible"), AccountFailure::Network);
    }

    /// `as_str` va a los logs del scheduler y la forma serializada al
    /// snapshot que lee la vista de cuentas: tienen que decir lo mismo.
    #[test]
    fn el_literal_estable_coincide_con_el_nombre_serializado() {
        for (failure, literal) in [
            (AccountFailure::AuthExpired, "auth_expired"),
            (AccountFailure::ProviderUnavailable, "provider_unavailable"),
            (AccountFailure::Network, "network"),
            (AccountFailure::Permanent, "permanent"),
        ] {
            assert_eq!(failure.as_str(), literal);
            assert_eq!(
                serde_json::to_string(&failure).unwrap(),
                format!("\"{literal}\"")
            );
        }
    }
}
