//! Seam 2 (ADR-0006, decisión del spec «Adaptador de proveedor»): la interfaz
//! única de proveedor para el contrato de sincronización.
//!
//! Reglas del contrato que viven aquí:
//!
//! - Cada adaptador declara su tamaño de página y su cursor; el orquestador
//!   (el job del seam 1) no conoce offsets concretos.
//! - Los errores son tipados: `Retryable` reintenta con backoff,
//!   `AuthExpired` (401/403) detiene solo esa cuenta, `Unsupported` declara
//!   una capacidad ausente, `Permanent` es un hueco que se registra y la
//!   corrida continúa.
//! - Los ítems viajan como `serde_json::Value` crudos: el importador por
//!   servicio los decodifica con sus tipos propios, igual que haría contra la
//!   API real. Así un proveedor falso alimenta el mismo camino sin red.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Colecciones del contrato (ADR-0006, decisión 7): favoritos y playlists
/// siempre; álbumes y artistas según capacidades declaradas. Este ticket solo
/// recorre `Favorites`; el resto queda declarado para sus tickets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncScope {
    Favorites,
    Playlists,
    Albums,
    Artists,
}

impl SyncScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            SyncScope::Favorites => "favorites",
            SyncScope::Playlists => "playlists",
            SyncScope::Albums => "albums",
            SyncScope::Artists => "artists",
        }
    }

    /// Acepta el literal del contrato; cualquier otra cosa es inválida (la UI
    /// no promete colecciones que el contrato no expone).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "favorites" => Some(SyncScope::Favorites),
            "playlists" => Some(SyncScope::Playlists),
            "albums" => Some(SyncScope::Albums),
            "artists" => Some(SyncScope::Artists),
            _ => None,
        }
    }
}

/// Taxonomía de errores del adaptador (ADR-0006 «Errores tipados»).
/// `Unsupported` es la declaración de capacidad ausente (decisión 7): los
/// adaptadores de colecciones futuras la devuelven hasta sus tickets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // La taxonomía completa es contrato (ADR-0006); `Unsupported` y los constructores la consumen los tests y los tickets siguientes.
pub enum SourceErrorKind {
    /// Reintenta con backoff; si persiste, hueco registrado y la corrida
    /// continúa (decisión 17).
    Retryable,
    /// 401/403: detiene solo esa cuenta y la marca para reautenticar
    /// (decisión 20).
    AuthExpired,
    /// Capacidad ausente: el proveedor no expone la colección (decisión 7).
    Unsupported,
    /// Petición malformada o no recuperable: hueco registrado.
    Permanent,
}

/// Error del adaptador, con la taxonomía y el mensaje crudo del proveedor.
/// El mensaje conserva el texto original del cliente para que la
/// clasificación y los avisos existentes (p. ej. `is_qobuz_auth_error`)
/// sigan aplicando sobre la misma cadena.
#[derive(Debug, Clone)]
pub struct SourceError {
    pub kind: SourceErrorKind,
    pub message: String,
}

#[allow(dead_code)] // Constructores del contrato tipado; cubiertos por `tests/sync_run_job_fake_source_test.rs`.
impl SourceError {
    pub fn new(kind: SourceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn retryable(message: impl Into<String>) -> Self {
        Self::new(SourceErrorKind::Retryable, message)
    }

    pub fn auth_expired(message: impl Into<String>) -> Self {
        Self::new(SourceErrorKind::AuthExpired, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(SourceErrorKind::Unsupported, message)
    }

    pub fn permanent(message: impl Into<String>) -> Self {
        Self::new(SourceErrorKind::Permanent, message)
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for SourceError {}

/// Extrae un código de estado HTTP ASCII exacto de tres dígitos al inicio de `rest`.
fn parse_leading_http_status(rest: &str) -> Option<u16> {
    let digit_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digit_len == 3 {
        rest[..3].parse().ok()
    } else {
        None
    }
}

/// Extrae un código de estado HTTP de tres dígitos anclado a un prefijo del mensaje.
pub(crate) fn extract_http_status_with_prefix(message: &str, prefix: &str) -> Option<u16> {
    message
        .strip_prefix(prefix)
        .and_then(parse_leading_http_status)
}

/// Extrae un código de estado HTTP de tres dígitos tras cualquiera de los marcadores dados.
pub(crate) fn extract_http_status_after_markers(message: &str, markers: &[&str]) -> Option<u16> {
    markers.iter().find_map(|marker| {
        message
            .split_once(marker)
            .and_then(|(_, rest)| parse_leading_http_status(rest))
    })
}

/// Mapea un código de estado HTTP opcional a la taxonomía del contrato (`SourceErrorKind`).
pub(crate) fn classify_http_status(status: Option<u16>) -> SourceErrorKind {
    match status {
        Some(401 | 403) => SourceErrorKind::AuthExpired,
        Some(400 | 404 | 422) => SourceErrorKind::Permanent,
        _ => SourceErrorKind::Retryable,
    }
}

/// Clasifica un mensaje de error de proveedor comprobando `RequiresAuth`,
/// luego el prefijo estructurado y finalmente los marcadores de respaldo.
pub(crate) fn classify_provider_error(
    message: &str,
    prefix: &str,
    fallback_markers: &[&str],
) -> SourceErrorKind {
    if message.contains("RequiresAuth") {
        return SourceErrorKind::AuthExpired;
    }
    let status = extract_http_status_with_prefix(message, prefix)
        .or_else(|| extract_http_status_after_markers(message, fallback_markers));
    classify_http_status(status)
}

/// Construye un `SourceError` aplicando la función de clasificación sobre el mensaje.
pub(crate) fn source_error_from_message(
    message: String,
    classify: impl FnOnce(&str) -> SourceErrorKind,
) -> SourceError {
    SourceError::new(classify(&message), message)
}

/// Serializa una lista de ítems tipados a `serde_json::Value`, devolviendo un
/// error `Permanent` con el prefijo del proveedor si falla la serialización.
pub(crate) fn serialize_source_items<T: serde::Serialize>(
    provider: &str,
    items: Vec<T>,
) -> Result<Vec<serde_json::Value>, SourceError> {
    items
        .into_iter()
        .map(|item| {
            serde_json::to_value(item).map_err(|error| {
                SourceError::permanent(format!("{} item serialization failed: {}", provider, error))
            })
        })
        .collect()
}

/// Una página de favoritos: ítems crudos del proveedor y el total que este
/// reporta para la colección, si lo publica (decisión de cobertura: un total
/// ausente es «desconocido», nunca un 100 % inventado). El total se asigna
/// una vez por página, no se acumula ni se sobrescribe entre páginas.
#[derive(Debug, Clone, Default)]
pub struct FavoritesPage {
    pub items: Vec<serde_json::Value>,
    pub reported_total: Option<i64>,
}

/// Una página de una colección paginada más allá de favoritos (playlists,
/// álbumes y artistas). Los ítems viajan crudos, igual que en
/// [`FavoritesPage`]; `reported_total` es el total de la colección que publica
/// el proveedor y `fingerprints` lleva una huella por ítem cuando el
/// proveedor la expone (`snapshot_id` en Spotify; el conteo en Qobuz y Tidal).
///
/// `next_cursor` solo se usa en colecciones con cursor (Spotify `/me/following`);
/// en las de offset queda en `None`.
#[derive(Debug, Clone, Default)]
pub struct CollectionPage {
    pub items: Vec<serde_json::Value>,
    pub reported_total: Option<i64>,
    pub fingerprints: Vec<Option<String>>,
    pub next_cursor: Option<String>,
}

/// La interfaz única de proveedor (seam 2). Cada colección es una operación
/// por página; el adaptador declara el tamaño de página y el job decide el
/// recorrido y la cancelación en el límite de página.
pub trait LibrarySource: Send + Sync {
    fn service_name(&self) -> &str;

    /// Tamaño de página declarado por el adaptador.
    fn favorites_page_size(&self) -> i64 {
        50
    }

    /// Página de favoritos en el cursor pedido. El error tipado decide:
    /// `Retryable` reintenta, `AuthExpired` aborta la cuenta, `Permanent` o
    /// `Unsupported` registran el hueco.
    fn fetch_favorites_page(
        &self,
        offset: i64,
    ) -> impl std::future::Future<Output = Result<FavoritesPage, SourceError>> + Send;

    /// Id de pista del proveedor dentro de un ítem crudo de favoritos, para la
    /// conciliación del modo espejo (#413). `None` (defecto) declara que el
    /// adaptador no sabe identificar el ítem: la conciliación de ese barrido
    /// se omite en vez de arriesgar marcas sobre un conjunto incompleto.
    fn favorite_provider_track_id(&self, _item: &serde_json::Value) -> Option<String> {
        None
    }
}

/// Reintento de una página con backoff exponencial, misma cadencia que
/// `qobuz_sync_with_retry` (3 intentos, 500 ms duplicando). Solo `Retryable`
/// reintenta; los demás tipos se devuelven tal cual.
pub(crate) async fn retry_source_page<F, Fut>(mut fetch: F) -> Result<FavoritesPage, SourceError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<FavoritesPage, SourceError>>,
{
    let max_attempts = crate::services::network_settings::max_attempts(3);
    let mut attempt: u32 = 0;
    loop {
        match fetch().await {
            Ok(page) => return Ok(page),
            Err(error)
                if attempt + 1 < max_attempts && error.kind == SourceErrorKind::Retryable =>
            {
                let delay = crate::services::network_settings::delay(
                    std::time::Duration::from_millis(500 * 2u64.pow(attempt)),
                );
                tracing::warn!(
                    "library source page fetch failed (attempt {}/{}), retrying in {:?}: {}",
                    attempt + 1,
                    max_attempts,
                    delay,
                    error
                );
                tokio::time::sleep(delay).await;
                attempt += 1;
            }
            Err(error) => {
                tracing::error!(
                    "library source page fetch failed after {} attempt(s): {}",
                    attempt + 1,
                    error
                );
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serializer;

    struct FailingItem;

    impl Serialize for FailingItem {
        fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            Err(serde::ser::Error::custom("boom"))
        }
    }

    #[test]
    fn extract_http_status_validates_exact_three_digits() {
        assert_eq!(
            extract_http_status_with_prefix(
                "Deezer API error (429 Too Many Requests): slow down",
                "Deezer API error ("
            ),
            Some(429)
        );
        assert_eq!(
            extract_http_status_with_prefix("Deezer API error (40): short", "Deezer API error ("),
            None
        );
        assert_eq!(
            extract_http_status_with_prefix(
                "Deezer API error (4012): too long",
                "Deezer API error ("
            ),
            None
        );
        assert_eq!(
            extract_http_status_with_prefix("Deezer parse error: track 401", "Deezer API error ("),
            None
        );
        assert_eq!(
            extract_http_status_after_markers(
                "upstream failed (HTTP 503 Service Unavailable)",
                &["HTTP status ", "HTTP "]
            ),
            Some(503)
        );
        assert_eq!(
            extract_http_status_after_markers("upstream failed (HTTP 5030)", &["HTTP "]),
            None
        );
    }

    #[test]
    fn classify_provider_error_handles_requires_auth_status_codes_and_track_ids() {
        assert_eq!(
            classify_provider_error("RequiresAuth: session expired", "Deezer API error (", &[]),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (401 Unauthorized)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (403 Forbidden)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (400 Bad Request)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::Permanent
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (404 Not Found)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::Permanent
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (422 Unprocessable)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::Permanent
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (429 Too Many Requests)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::Retryable
        );
        assert_eq!(
            classify_provider_error(
                "Deezer API error (500 Server Error)",
                "Deezer API error (",
                &[]
            ),
            SourceErrorKind::Retryable
        );
        assert_eq!(
            classify_provider_error("Deezer parse error: track 401", "Deezer API error (", &[]),
            SourceErrorKind::Retryable
        );
        assert_eq!(
            classify_provider_error("fallback failure HTTP 403", "Tidal API error ", &["HTTP "]),
            SourceErrorKind::AuthExpired
        );
    }

    #[test]
    fn source_error_from_message_preserves_message_and_kind() {
        let error =
            source_error_from_message("Spotify API error (401 Unauthorized)".to_string(), |msg| {
                classify_provider_error(msg, "Spotify API error (", &[])
            });
        assert_eq!(error.kind, SourceErrorKind::AuthExpired);
        assert_eq!(error.message, "Spotify API error (401 Unauthorized)");
    }

    #[test]
    fn serialize_source_items_formats_provider_error_and_serializes_values() {
        let ok = serialize_source_items("Deezer", vec![serde_json::json!({"id": 1})])
            .expect("valid items serialize");
        assert_eq!(ok, vec![serde_json::json!({"id": 1})]);

        let err = serialize_source_items("Spotify", vec![FailingItem])
            .expect_err("failing serializer returns SourceError");
        assert_eq!(err.kind, SourceErrorKind::Permanent);
        assert_eq!(err.message, "Spotify item serialization failed: boom");
    }
}
