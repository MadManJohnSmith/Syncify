//! P10a (#402): gateway de búsqueda de catálogo y adaptadores Qobuz y Spotify.
//!
//! Este módulo es solo servicio: no registra comandos IPC ni conoce la UI. La
//! interfaz [`CatalogSearchProvider`] cubre los tres tipos de entidad que la
//! búsqueda expone (pistas, álbumes y artistas) y el
//! [`CatalogSearchGateway`] mantiene el registro de proveedores, resuelve la
//! cuenta preferida por servicio (#121) y reparte los fallos para que el
//! proveedor caído no oculte a los demás.
//!
//! El adaptador Qobuz reutiliza los tipos de respuesta de
//! [`crate::services::qobuz`] y la política compartida de límites
//! ([`crate::services::rate_limiter`]) y errores transitorios
//! ([`crate::services::http_retry`]). La clasificación de fallos sigue el
//! contrato de T02 (#66): `401/403` es credencial inválida y no se reintenta;
//! `429` respeta `Retry-After` y reintenta con backoff; un `5xx`, un `408` o un
//! fallo de transporte también reintenta, y cualquier otro `4xx` es permanente.
//!
//! El adaptador Spotify (#146) añade la búsqueda de listas que el servicio no
//! tenía (solo existía `search_track`) con los mismos tres tipos, paginación y
//! política de errores. Declara `supports_stream = false`: Spotify es catálogo
//! puro, no entrega stream, y la UI usa esa capacidad para no ofrecer
//! reproducir ni encolar.
//!
//! El adaptador Tidal (#142) cubre los tres tipos con los endpoints
//! `/search/tracks`, `/search/albums` y `/search/artists`, resuelve el token de
//! la cuenta preferida con el mismo cargador/renovador que la reproducción y
//! declara `supports_stream = true`: sus resultados se pueden reproducir y
//! encolar como entradas efímeras.
//!
//! El adaptador Deezer (#143) usa la API pública
//! (`/search/track`, `/search/album`, `/search/artist`) y resuelve la misma
//! cuenta preferida/activa que el resto. Declara `supports_stream = false` y
//! `supports_download = false`: en esta beta Deezer solo cataloga, así que la
//! UI no ofrece reproducir, encolar ni descargar sus resultados.
//!
//! El adaptador SoundCloud (#144) usa el token OAuth de la cuenta resuelta y
//! los endpoints `/search/tracks`, `/search/albums` y `/search/users` (las
//! «artistas» de SoundCloud son cuentas de usuario). Reutiliza el track del
//! cliente [`crate::services::soundcloud`], que ya conoce la atribución de
//! sello/subidor y el ISRC de `publisher_metadata`. Declara
//! `supports_stream = false` (no hay motor de reproducción) y
//! `supports_download = true`: el adaptador nativo (D12, #124) baja originales
//! permitidos por el autor y streams sin cifrar.
//!
//! El adaptador Apple Music (#145) cubre los tres tipos con el endpoint
//! `/catalog/{storefront}/search?types=songs|albums|artists`, la cuenta
//! preferida/activa y las credenciales `developer_token` +
//! `music_user_token` que ya usa el importador. Declara
//! `supports_stream = false` y `supports_download = false`: la beta no tiene
//! motor de stream ni adaptador nativo de descarga de Apple Music (ADR-0009),
//! así que la UI muestra sus resultados como catálogo y no ofrece reproducir,
//! encolar ni descargar.
//!
//! La costura `SYNCIFY_QOBUZ_API_BASE` (la misma que usan el resto de brazos
//! Qobuz) permite apuntar el adaptador a un proveedor simulado en los tests.
//! Tidal usa `TIDAL_API_BASE_URL`, la misma variable que los demás brazos del
//! servicio, Deezer `SYNCIFY_DEEZER_PUBLIC_API_BASE`, SoundCloud
//! `SYNCIFY_SOUNDCLOUD_API_BASE` (la del cliente del servicio) y Apple Music
//! `SYNCIFY_APPLE_MUSIC_BASE_URL` (la de `AppleMusicClient`). Los fixtures
//! viven en este fichero: ninguna prueba sale a la red.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use super::apple_music::{
    base_url_from_env as apple_music_base_url_from_env,
    resolve_storefront as resolve_apple_music_storefront, AppleMusicMeta, AppleMusicTrack,
};
use super::deezer::{DEEZER_PUBLIC_API, DEEZER_PUBLIC_API_BASE_ENV};
use super::http_retry::is_transient_status;
use super::qobuz::{
    deserialize_artist, deserialize_id, deserialize_id_i64, deserialize_opt_id_i64,
    get_qobuz_app_id, QobuzArtist, QobuzImage, QobuzTrack, QOBUZ_API_BASE, QOBUZ_API_BASE_ENV,
};
use super::rate_limiter::{penalize_on_rate_limit, DEFAULT_429_PENALTY, GLOBAL_RATE_LIMITER};
use super::soundcloud::{
    normalize_soundcloud_artwork_url, SoundCloudTrack, SoundCloudUser, SOUNDCLOUD_API_BASE_ENV,
};
use super::spotify::{SpotifyAlbum, SpotifyImage, SpotifyTrack, SPOTIFY_API_BASE};
use super::tidal::{get_tidal_cover_url, TidalAlbum, TidalTrack};
use super::tidal_pipeline::TidalGuiCredentials;

/// Tamaño de página que se usa cuando el llamador no fija uno.
pub const DEFAULT_CATALOG_PAGE_SIZE: u32 = 20;

/// Techo de página del gateway. Un límite mayor se recorta: el proveedor no
/// tiene que defenderse de un llamador que pida una página de 10.000 ítems.
pub const MAX_CATALOG_PAGE_SIZE: u32 = 100;

/// Número máximo de intentos de una petición de búsqueda (T02: 3 intentos).
const MAX_SEARCH_ATTEMPTS: u32 = 3;

/// Intentos de una búsqueda: los de Ajustes → Network si están cargados.
fn search_attempts() -> u32 {
    crate::services::network_settings::max_attempts(MAX_SEARCH_ATTEMPTS)
}

/// Petición de página, independiente del proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CatalogPageRequest {
    pub offset: u32,
    pub limit: u32,
}

impl CatalogPageRequest {
    pub fn new(offset: u32, limit: u32) -> Self {
        Self {
            offset,
            limit: limit.clamp(1, MAX_CATALOG_PAGE_SIZE),
        }
    }
}

impl Default for CatalogPageRequest {
    fn default() -> Self {
        Self::new(0, DEFAULT_CATALOG_PAGE_SIZE)
    }
}

/// Una página ya normalizada. `total` es `None` cuando el proveedor no publica
/// un total; nunca se inventa (misma regla que la cobertura de ADR-0006).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogPage<T> {
    pub items: Vec<T>,
    pub total: Option<u64>,
    pub offset: u32,
    pub limit: u32,
}

impl<T> CatalogPage<T> {
    /// `true` si el proveedor declara más resultados después de esta página.
    /// Sin total reportado solo puede responderse por la página: una página con
    /// ítems puede tener continuación, una vacía no.
    pub fn has_more(&self) -> bool {
        match self.total {
            Some(total) => (self.offset as u64 + self.items.len() as u64) < total,
            None => !self.items.is_empty(),
        }
    }
}

/// Pista de catálogo normalizada para la búsqueda.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<f64>,
}

/// Pista de la lista completa de un álbum del catálogo, con su posición.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogAlbumTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
    pub duration_ms: i64,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    /// Marca de contenido explícito del proveedor; `None` si no la publica.
    pub explicit: Option<bool>,
}

/// Álbum de catálogo normalizado para la búsqueda.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogAlbum {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub track_count: Option<i64>,
    /// Marca temporal Unix que publica el proveedor; `None` si no la trae.
    pub released_at: Option<i64>,
    pub cover_url: Option<String>,
    /// Código de barras de la edición; `None` si la búsqueda no lo trae.
    pub upc: Option<String>,
    /// Marca de contenido explícito de la edición.
    pub explicit: Option<bool>,
}

/// Artista de catálogo normalizado para la búsqueda.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogArtist {
    pub id: String,
    pub name: String,
    pub image_url: Option<String>,
    pub album_count: Option<i64>,
}

/// Taxonomía de fallo de búsqueda. Los cuatro primeros valores siguen el
/// contrato de T02 (#66); `RateLimited` conserva el `Retry-After` aplicado para
/// que el llamador pueda esperar sin volver a consultar al proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSearchErrorKind {
    /// 401/403: solo esa cuenta queda detenida; las demás siguen.
    AuthExpired,
    /// 429 persistente tras los reintentos acotados.
    RateLimited,
    /// 5xx, timeout o fallo de transporte persistente.
    Retryable,
    /// Petición malformada o respuesta ilegible.
    Permanent,
    /// El proveedor no expone la búsqueda pedida.
    Unsupported,
    /// El servicio no tiene cuenta preferida ni activa utilizables.
    NoAccount,
}

impl CatalogSearchErrorKind {
    pub fn is_retryable(self) -> bool {
        matches!(self, Self::RateLimited | Self::Retryable)
    }
}

/// Fallo de una búsqueda, con la clasificación que decide si se reintenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSearchError {
    pub kind: CatalogSearchErrorKind,
    pub message: String,
    pub retry_after_sec: Option<u64>,
}

impl CatalogSearchError {
    pub fn new(kind: CatalogSearchErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after_sec: None,
        }
    }

    pub fn auth_expired(message: impl Into<String>) -> Self {
        Self::new(CatalogSearchErrorKind::AuthExpired, message)
    }

    pub fn retryable(message: impl Into<String>) -> Self {
        Self::new(CatalogSearchErrorKind::Retryable, message)
    }

    pub fn permanent(message: impl Into<String>) -> Self {
        Self::new(CatalogSearchErrorKind::Permanent, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(CatalogSearchErrorKind::Unsupported, message)
    }

    pub fn no_account(service: &str) -> Self {
        Self::new(
            CatalogSearchErrorKind::NoAccount,
            format!(
                "No preferred or active account is available for {}",
                service
            ),
        )
    }

    pub fn rate_limited(message: impl Into<String>, retry_after: Duration) -> Self {
        Self {
            kind: CatalogSearchErrorKind::RateLimited,
            message: message.into(),
            retry_after_sec: Some(retry_after.as_secs()),
        }
    }
}

impl std::fmt::Display for CatalogSearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CatalogSearchError {}

/// Fallo ya atribuido a un proveedor concreto dentro de una respuesta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogSearchFailure {
    pub provider: String,
    pub kind: CatalogSearchErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_sec: Option<u64>,
}

impl CatalogSearchFailure {
    fn from_error(provider: &str, error: CatalogSearchError) -> Self {
        Self {
            provider: provider.to_string(),
            kind: error.kind,
            message: error.message,
            retry_after_sec: error.retry_after_sec,
        }
    }
}

/// Resultado de una de las tres secciones. Un proveedor puede devolver pistas
/// y fallar en álbumes: esa mezcla es un fallo parcial visible, no un `Err`
/// que esconda lo que sí llegó.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogSection<T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<CatalogPage<T>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CatalogSearchFailure>,
}

impl<T> CatalogSection<T> {
    pub fn ok(page: CatalogPage<T>) -> Self {
        Self {
            page: Some(page),
            error: None,
        }
    }

    pub fn failed(error: CatalogSearchFailure) -> Self {
        Self {
            page: None,
            error: Some(error),
        }
    }

    pub fn is_ok(&self) -> bool {
        self.page.is_some()
    }
}

/// Resultado de un proveedor para una búsqueda: las tres secciones, cada una
/// con su página o su fallo, y la cuenta que el gateway eligió.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogProviderResponse {
    pub provider: String,
    pub account_id: Option<i64>,
    /// Capacidad declarada por el adaptador. Spotify, Deezer, SoundCloud y
    /// Apple Music son catálogo puro: no entregan stream, así que la UI no
    /// debe ofrecer reproducir ni encolar.
    pub supports_stream: bool,
    /// `true` solo si el adaptador puede entregar una descarga. Spotify,
    /// Deezer, SoundCloud y Apple Music la desactivan aunque su fila de
    /// `services` diga lo contrario: sin adaptador nativo no hay descarga.
    pub supports_download: bool,
    pub tracks: CatalogSection<CatalogTrack>,
    pub albums: CatalogSection<CatalogAlbum>,
    pub artists: CatalogSection<CatalogArtist>,
}

impl CatalogProviderResponse {
    pub fn has_failures(&self) -> bool {
        self.tracks.error.is_some() || self.albums.error.is_some() || self.artists.error.is_some()
    }
}

/// Respuesta completa de una búsqueda: todos los proveedores registrados,
/// incluso los que fallaron.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogSearchResponse {
    pub query: String,
    pub page: CatalogPageRequest,
    pub providers: Vec<CatalogProviderResponse>,
}

/// Petición validada. El constructor rechaza una consulta vacía antes de que
/// ningún proveedor abra red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSearchRequest {
    pub query: String,
    pub page: CatalogPageRequest,
}

impl CatalogSearchRequest {
    pub fn new(
        query: impl Into<String>,
        page: CatalogPageRequest,
    ) -> Result<Self, CatalogSearchError> {
        let query = query.into().trim().to_string();
        if query.is_empty() {
            return Err(CatalogSearchError::permanent(
                "Catalog search query cannot be empty",
            ));
        }
        Ok(Self { query, page })
    }
}

/// Futuro boxeado del contrato de búsqueda. El trait es object-safe para que
/// el registro guarde `Arc<dyn CatalogSearchProvider>` y añadir un proveedor
/// no obligue a tocar el gateway ni la UI.
pub type CatalogSearchFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CatalogSearchError>> + Send + 'a>>;

/// Contrato de un proveedor de búsqueda de catálogo.
pub trait CatalogSearchProvider: Send + Sync {
    /// Nombre canónico del servicio (minúsculas, el mismo de `services.name`).
    fn service_name(&self) -> &'static str;

    /// `true` si el adaptador puede entregar una entrada efímera reproducible.
    /// Un proveedor de catálogo puro (Spotify, Deezer, SoundCloud o Apple
    /// Music) devuelve `false`: sus resultados se pueden ver, pero no suenan
    /// porque no hay stream. Por defecto se asume que el proveedor sí suena.
    fn supports_stream(&self) -> bool {
        true
    }

    /// `true` si el adaptador puede entregar una descarga. La fila de
    /// `services` dice si el servicio es destino de descarga en abstracto; este
    /// método es la capacidad que el adaptador de catálogo ya puede ejecutar
    /// hoy. Deezer, SoundCloud y Apple Music todavía no tienen motor nativo en
    /// esta beta, así que lo declaran falso aunque su fila sembrada los marque
    /// como destinos.
    fn supports_download(&self) -> bool {
        true
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>>;

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>>;

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>>;

    /// Lista completa de un álbum del proveedor, en su orden. Por defecto el
    /// proveedor no la expone; Qobuz y Tidal la implementan.
    fn album_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        _album_id: &'a str,
    ) -> CatalogSearchFuture<'a, Vec<CatalogAlbumTrack>> {
        let service = self.service_name();
        Box::pin(async move {
            Err(CatalogSearchError::unsupported(format!(
                "{service} does not expose album tracklists"
            )))
        })
    }
}

/// Registro de proveedores y reparto de la búsqueda.
///
/// La cuenta se resuelve aquí, una vez por servicio: la preferida de
/// `service_preferred_accounts` (#121) y, si no hay, la activa más reciente.
/// El proveedor solo ve el id; cada adaptador resuelve sus credenciales.
pub struct CatalogSearchGateway {
    db: Option<SqlitePool>,
    providers: BTreeMap<String, Arc<dyn CatalogSearchProvider>>,
}

impl CatalogSearchGateway {
    /// Gateway de producción: Qobuz, Spotify, Tidal, Deezer, SoundCloud y
    /// Apple Music registrados de fábrica. Los adaptadores resuelven su cuenta
    /// y sus credenciales por servicio, así que un proveedor sin cuenta
    /// aparece como fallo visible en su entrada, nunca se omite.
    pub fn new(db: SqlitePool) -> Self {
        let mut gateway = Self {
            db: Some(db.clone()),
            providers: BTreeMap::new(),
        };
        gateway.register_provider(Arc::new(QobuzCatalogProvider::new(db.clone())));
        gateway.register_provider(Arc::new(SpotifyCatalogProvider::new(db.clone())));
        gateway.register_provider(Arc::new(TidalCatalogProvider::new(db.clone())));
        gateway.register_provider(Arc::new(DeezerCatalogProvider::new(db.clone())));
        gateway.register_provider(Arc::new(SoundCloudCatalogProvider::new(db.clone())));
        gateway.register_provider(Arc::new(AppleMusicCatalogProvider::new(db.clone())));
        gateway
    }

    /// Gateway sin proveedores de fábrica. Las pruebas de contrato registran
    /// solo sus dobles; producción usa [`Self::new`].
    pub fn without_providers(db: SqlitePool) -> Self {
        Self {
            db: Some(db),
            providers: BTreeMap::new(),
        }
    }

    /// Añade o sustituye un proveedor por su `service_name`. Es el punto de
    /// extensión para Tidal, Deezer, SoundCloud o un proveedor falso de test.
    pub fn register_provider(&mut self, provider: Arc<dyn CatalogSearchProvider>) {
        self.providers
            .insert(provider.service_name().to_ascii_lowercase(), provider);
    }

    /// Busca en todos los proveedores registrados. Un fallo de un proveedor
    /// viaja dentro de su entrada; nunca elimina las entradas de los demás.
    pub async fn search(&self, request: &CatalogSearchRequest) -> CatalogSearchResponse {
        let mut jobs = Vec::with_capacity(self.providers.len());
        for (service, provider) in &self.providers {
            let account = self.resolve_account_id(service).await;
            jobs.push(search_provider(provider.as_ref(), account, request));
        }
        let providers = futures::future::join_all(jobs).await;
        CatalogSearchResponse {
            query: request.query.clone(),
            page: request.page,
            providers,
        }
    }

    /// Busca solo en el proveedor indicado. Las fichas de álbum/artista ya
    /// saben de qué proveedor vienen; esperar a los demás convierte un 429 de
    /// otro servicio en minutos de carga para una tarjeta que ya tiene datos.
    pub async fn search_one(
        &self,
        service: &str,
        request: &CatalogSearchRequest,
    ) -> Option<CatalogProviderResponse> {
        let provider = self.providers.get(&service.to_ascii_lowercase())?;
        let account = self.resolve_account_id(provider.service_name()).await;
        Some(search_provider(provider.as_ref(), account, request).await)
    }

    /// Lista completa de un álbum en un proveedor, con la cuenta de búsqueda.
    pub async fn album_tracks(
        &self,
        service: &str,
        album_id: &str,
    ) -> Result<Vec<CatalogAlbumTrack>, CatalogSearchError> {
        let provider = self
            .providers
            .get(&service.to_ascii_lowercase())
            .ok_or_else(|| {
                CatalogSearchError::unsupported(format!("{service} is not registered"))
            })?;
        let account = self.resolve_account_id(provider.service_name()).await?;
        provider.album_tracks(account, album_id).await
    }

    /// Cuenta de búsqueda para un servicio:
    /// 1. la preferida (#121) si sigue existiendo, pertenece al servicio y está
    ///    habilitada;
    /// 2. la primera activa (la más reciente, mismo orden que el resto de
    ///    resoluciones de cuenta del repo).
    ///
    /// No se excluyen las cuentas con `credentials_invalid`: el adaptador las
    /// convierte en `AuthExpired`, que es un fallo visible de esa cuenta y no
    /// una razón para ocultar el servicio.
    pub(crate) async fn resolve_account_id(
        &self,
        service: &str,
    ) -> Result<Option<i64>, CatalogSearchError> {
        let Some(db) = &self.db else {
            return Ok(None);
        };

        let preferred: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT a.id
            FROM service_preferred_accounts p
            JOIN accounts a ON a.id = p.account_id
            JOIN services s ON s.id = a.service_id
            WHERE LOWER(p.service_name) = LOWER(?)
              AND LOWER(s.name) = LOWER(?)
              AND a.state = 'enabled'
              AND IFNULL(a.invalid_reason, '') <> 'logged_out'
            LIMIT 1
            "#,
        )
        .bind(service)
        .bind(service)
        .fetch_optional(db)
        .await
        .map_err(|e| {
            CatalogSearchError::permanent(format!(
                "Failed to read the preferred account for {}: {}",
                service, e
            ))
        })?;

        if preferred.is_some() {
            return Ok(preferred);
        }

        sqlx::query_scalar(
            r#"
            SELECT a.id
            FROM accounts a
            JOIN services s ON s.id = a.service_id
            WHERE LOWER(s.name) = LOWER(?)
              AND a.is_active = 1
              AND a.state = 'enabled'
              AND IFNULL(a.invalid_reason, '') <> 'logged_out'
            ORDER BY a.id DESC
            LIMIT 1
            "#,
        )
        .bind(service)
        .fetch_optional(db)
        .await
        .map_err(|e| {
            CatalogSearchError::permanent(format!(
                "Failed to read the active account for {}: {}",
                service, e
            ))
        })
    }
}

/// Ejecuta las tres búsquedas de un proveedor en paralelo y convierte cada
/// resultado en una sección. Un fallo de cuenta se replica en las tres
/// secciones para que la respuesta tenga siempre la misma forma.
async fn search_provider(
    provider: &dyn CatalogSearchProvider,
    account: Result<Option<i64>, CatalogSearchError>,
    request: &CatalogSearchRequest,
) -> CatalogProviderResponse {
    let provider_name = provider.service_name().to_string();

    let account_id = match account {
        Ok(account_id) => account_id,
        Err(error) => {
            let failure = CatalogSearchFailure::from_error(&provider_name, error);
            return CatalogProviderResponse {
                provider: provider_name,
                account_id: None,
                supports_stream: provider.supports_stream(),
                supports_download: provider.supports_download(),
                tracks: CatalogSection::failed(failure.clone()),
                albums: CatalogSection::failed(failure.clone()),
                artists: CatalogSection::failed(failure),
            };
        }
    };

    let (tracks, albums, artists) = tokio::join!(
        provider.search_tracks(account_id, &request.query, request.page),
        provider.search_albums(account_id, &request.query, request.page),
        provider.search_artists(account_id, &request.query, request.page),
    );

    CatalogProviderResponse {
        provider: provider_name.clone(),
        account_id,
        supports_stream: provider.supports_stream(),
        supports_download: provider.supports_download(),
        tracks: to_section(&provider_name, tracks),
        albums: to_section(&provider_name, albums),
        artists: to_section(&provider_name, artists),
    }
}

fn to_section<T>(
    provider: &str,
    result: Result<CatalogPage<T>, CatalogSearchError>,
) -> CatalogSection<T> {
    match result {
        Ok(page) => CatalogSection::ok(page),
        Err(error) => CatalogSection::failed(CatalogSearchFailure::from_error(provider, error)),
    }
}

/// Credenciales de una cuenta Qobuz. Se inyecta para que el adaptador se pueda
/// probar con un token fijo y sin base de datos.
trait QobuzAccountTokenSource: Send + Sync {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String>;
}

struct DbQobuzAccountTokenSource {
    db: SqlitePool,
}

impl QobuzAccountTokenSource for DbQobuzAccountTokenSource {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
        Box::pin(async move {
            // Reutiliza el cargador multi-cuenta y el resolutor S186: token
            // guardado primero, login con usuario/contraseña como fallback.
            let (_, credentials) = crate::commands::service::load_service_credentials_for_account(
                &self.db, "qobuz", account_id,
            )
            .await
            .map_err(classify_token_error)?;

            crate::commands::service::resolve_qobuz_user_auth_token(
                &self.db,
                account_id,
                &credentials,
            )
            .await
            .map_err(classify_token_error)
        })
    }
}

/// Un fallo de credenciales es terminal para esa cuenta; el resto de fallos al
/// leer/descifrar la fila también se comunican como permanentes para no
/// reintentar una petición que nunca podrá autenticarse.
fn classify_token_error(message: String) -> CatalogSearchError {
    if message.contains("RequiresAuth")
        || message.contains("401")
        || message.contains("403")
        || message.contains("login rejected")
        || message.contains("Login rejected")
        || message.contains("reauthentication required")
    {
        CatalogSearchError::auth_expired(message)
    } else if message.contains("transient") || message.contains("retry later") {
        CatalogSearchError::retryable(message)
    } else {
        CatalogSearchError::permanent(message)
    }
}

/// Adaptador Qobuz de búsqueda: tres endpoints (`track`, `album`, `artist`),
/// paginación por `offset`/`limit` y total por página.
pub struct QobuzCatalogProvider {
    client: Client,
    base_url: String,
    app_id: String,
    tokens: Arc<dyn QobuzAccountTokenSource>,
    /// Último token resuelto. Las tres búsquedas de una misma consulta corren
    /// en paralelo, así que sin esta caché cada una pediría credenciales y un
    /// login podría repetirse tres veces. Un 401 la invalida.
    cached_token: tokio::sync::Mutex<Option<(i64, String)>>,
    retry_base_delay: Duration,
}

impl QobuzCatalogProvider {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            client: Self::build_client(),
            base_url: qobuz_base_from_env(),
            app_id: get_qobuz_app_id(),
            tokens: Arc::new(DbQobuzAccountTokenSource { db }),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    async fn token_for(&self, account_id: Option<i64>) -> Result<String, CatalogSearchError> {
        let account_id =
            account_id.ok_or_else(|| CatalogSearchError::no_account(self.service_name()))?;

        let mut cached = self.cached_token.lock().await;
        if let Some((cached_account, token)) = cached.as_ref() {
            if *cached_account == account_id {
                return Ok(token.clone());
            }
        }

        let token = self.tokens.token_for_account(account_id).await?;
        *cached = Some((account_id, token.clone()));
        Ok(token)
    }

    /// Tras un 401/403 el token cacheado ya no sirve: la siguiente búsqueda
    /// vuelve a resolver credenciales (y puede refrescar el login).
    async fn forget_token(&self) {
        *self.cached_token.lock().await = None;
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// Petición GET con la política de T02: límite compartido, reintento
    /// acotado para 5xx/timeout/transporte, `Retry-After` para 429 y sin
    /// reintento para 401/403.
    async fn fetch_search_page(
        &self,
        endpoint: &str,
        token: &str,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        self.fetch_get(
            endpoint,
            token,
            &[
                ("query", query),
                ("limit", limit.as_str()),
                ("offset", offset.as_str()),
            ],
        )
        .await
    }

    /// GET autenticado con la misma política de reintentos que la búsqueda;
    /// la lista de un álbum (`album/get`) la reutiliza con sus parámetros.
    async fn fetch_get(
        &self,
        endpoint: &str,
        token: &str,
        params: &[(&str, &str)],
    ) -> Result<String, CatalogSearchError> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), endpoint);
        let mut attempt = 0u32;

        // `track/search`, `album/search` y `artist/search` se autentican con
        // `X-App-Id` + `X-User-Auth-Token`, igual que `QobuzClient::search_track`;
        // no llevan `request_sig`. El adaptador no reescribe el cliente: solo
        // añade la paginación y la clasificación de estados que ese método no
        // expone.
        loop {
            GLOBAL_RATE_LIMITER.acquire("qobuz").await;

            let response = self
                .client
                .get(&url)
                .header("X-App-Id", &self.app_id)
                .header("X-User-Auth-Token", token)
                .header("User-Agent", crate::download::http_client::get_user_agent())
                .query(params)
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Qobuz {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            endpoint,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Qobuz {} request failed after {} attempts: {}",
                        endpoint,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("qobuz", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    // La penalización del limitador compartido se respeta en
                    // el siguiente `acquire`; no se duerme dos veces.
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Qobuz {} rate limited (attempt {}/{}), retry after {:?}",
                        endpoint,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "Qobuz {} stayed rate limited after {} attempts",
                        endpoint,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            let body = response.text().await.map_err(|error| {
                CatalogSearchError::retryable(format!(
                    "Failed to read the Qobuz {} response: {}",
                    endpoint, error
                ))
            })?;

            if status.is_success() {
                return Ok(body);
            }

            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.forget_token().await;
                // El cuerpo de un 401 puede repetir el token; solo se
                // propaga el estado.
                return Err(CatalogSearchError::auth_expired(format!(
                    "Qobuz {} rejected the account credentials (HTTP {})",
                    endpoint, status
                )));
            }

            if is_transient_status(status) && attempt + 1 < search_attempts() {
                let delay = self.retry_delay(attempt);
                attempt += 1;
                tracing::warn!(
                    "[catalog_search] Qobuz {} transient status {} (attempt {}/{}), retrying in {:?}",
                    endpoint,
                    status,
                    attempt + 1,
                    search_attempts(),
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            if is_transient_status(status) {
                return Err(CatalogSearchError::retryable(format!(
                    "Qobuz {} failed with HTTP {} after {} attempts",
                    endpoint,
                    status,
                    search_attempts()
                )));
            }

            return Err(CatalogSearchError::permanent(format!(
                "Qobuz {} failed with HTTP {}: {}",
                endpoint,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        endpoint: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let token = self.token_for(account_id).await?;
        self.fetch_search_page(endpoint, &token, query, page).await
    }
}

impl CatalogSearchProvider for QobuzCatalogProvider {
    fn service_name(&self) -> &'static str {
        "qobuz"
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let body = self
                .search_page("track/search", account_id, query, page)
                .await?;
            parse_track_page(&body, page)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let body = self
                .search_page("album/search", account_id, query, page)
                .await?;
            parse_album_page(&body, page)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let body = self
                .search_page("artist/search", account_id, query, page)
                .await?;
            parse_artist_page(&body, page)
        })
    }

    fn album_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        album_id: &'a str,
    ) -> CatalogSearchFuture<'a, Vec<CatalogAlbumTrack>> {
        Box::pin(async move {
            let token = self.token_for(account_id).await?;
            let limit = QOBUZ_ALBUM_PAGE.to_string();
            let mut tracks = Vec::new();
            for _ in 0..MAX_ALBUM_TRACK_PAGES {
                let offset = tracks.len().to_string();
                let body = self
                    .fetch_get(
                        "album/get",
                        &token,
                        &[
                            ("album_id", album_id),
                            ("limit", &limit),
                            ("offset", &offset),
                        ],
                    )
                    .await?;
                let (page, total) = parse_qobuz_album_tracks(&body)?;
                // Sin total, lo devuelto es el álbum entero.
                if !append_album_tracks(&mut tracks, page)
                    || total.is_none_or(|total| tracks.len() >= total)
                {
                    break;
                }
            }
            Ok(tracks)
        })
    }
}

/// Credenciales de una cuenta Spotify. Se inyecta para que el adaptador se
/// pueda probar con un token fijo y sin base de datos.
trait SpotifyAccountTokenSource: Send + Sync {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String>;
}

struct DbSpotifyAccountTokenSource {
    db: SqlitePool,
}

impl SpotifyAccountTokenSource for DbSpotifyAccountTokenSource {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
        Box::pin(async move {
            // La misma puerta de refresco que el resto de brazos Spotify:
            // credencial cifrada de la cuenta concreta y renovación A03-ter.
            let (_, credentials) = crate::commands::service::load_service_credentials_for_account(
                &self.db, "spotify", account_id,
            )
            .await
            .map_err(classify_token_error)?;

            crate::commands::service::get_or_refresh_spotify_token(
                &self.db,
                account_id,
                &credentials,
            )
            .await
            .map_err(classify_token_error)
        })
    }
}

/// Tope de `limit` del endpoint `/search` de Spotify. El gateway admite
/// páginas de hasta [`MAX_CATALOG_PAGE_SIZE`]; aquí se recorta al máximo real
/// de la API para no recibir un 400.
const SPOTIFY_MAX_SEARCH_LIMIT: u32 = 50;

/// Adaptador Spotify de búsqueda de catálogo (#146).
///
/// Reutiliza los tipos de respuesta de [`crate::services::spotify`] y la misma
/// política de límites y errores transitorios que el adaptador Qobuz. Spotify
/// no entrega stream a la app, así que `supports_stream` es `false`; el
/// adaptador no inventa URLs de reproducción ni campos de calidad.
pub struct SpotifyCatalogProvider {
    client: Client,
    base_url: String,
    tokens: Arc<dyn SpotifyAccountTokenSource>,
    /// Una búsqueda abre tres peticiones en paralelo; sin esta caché cada una
    /// volvería a leer credenciales y podría disparar tres refrescos.
    cached_token: tokio::sync::Mutex<Option<(i64, String)>>,
    retry_base_delay: Duration,
}

impl SpotifyCatalogProvider {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            client: Self::build_client(),
            base_url: SPOTIFY_API_BASE.to_string(),
            tokens: Arc::new(DbSpotifyAccountTokenSource { db }),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::USER_AGENT,
            reqwest::header::HeaderValue::from_static(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36",
            ),
        );
        headers.insert(
            "App-Platform",
            reqwest::header::HeaderValue::from_static("WebPlayer"),
        );
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .default_headers(headers)
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    async fn token_for(&self, account_id: Option<i64>) -> Result<String, CatalogSearchError> {
        let account_id =
            account_id.ok_or_else(|| CatalogSearchError::no_account(self.service_name()))?;

        let mut cached = self.cached_token.lock().await;
        if let Some((cached_account, token)) = cached.as_ref() {
            if *cached_account == account_id {
                return Ok(token.clone());
            }
        }

        let token = self.tokens.token_for_account(account_id).await?;
        *cached = Some((account_id, token.clone()));
        Ok(token)
    }

    async fn forget_token(&self) {
        *self.cached_token.lock().await = None;
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// `GET /search?type=…`: reintento acotado para 429/5xx/timeout, sin
    /// reintento para 401/403 (solo un re-login los arregla).
    async fn fetch_search_page(
        &self,
        entity: &str,
        token: &str,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let url = format!("{}/search", self.base_url.trim_end_matches('/'));
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        let mut attempt = 0u32;

        loop {
            GLOBAL_RATE_LIMITER.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(token)
                .query(&[
                    ("q", query),
                    ("type", entity),
                    ("limit", limit.as_str()),
                    ("offset", offset.as_str()),
                ])
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Spotify {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            entity,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Spotify {} request failed after {} attempts: {}",
                        entity,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("spotify", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Spotify {} rate limited (attempt {}/{}), retry after {:?}",
                        entity,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "Spotify {} stayed rate limited after {} attempts",
                        entity,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            let body = response.text().await.map_err(|error| {
                CatalogSearchError::retryable(format!(
                    "Failed to read the Spotify {} response: {}",
                    entity, error
                ))
            })?;

            if status.is_success() {
                return Ok(body);
            }

            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.forget_token().await;
                return Err(CatalogSearchError::auth_expired(format!(
                    "Spotify {} rejected the account credentials (HTTP {})",
                    entity, status
                )));
            }

            if is_transient_status(status) && attempt + 1 < search_attempts() {
                let delay = self.retry_delay(attempt);
                attempt += 1;
                tracing::warn!(
                    "[catalog_search] Spotify {} transient status {} (attempt {}/{}), retrying in {:?}",
                    entity,
                    status,
                    attempt + 1,
                    search_attempts(),
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            if is_transient_status(status) {
                return Err(CatalogSearchError::retryable(format!(
                    "Spotify {} failed with HTTP {} after {} attempts",
                    entity,
                    status,
                    search_attempts()
                )));
            }

            return Err(CatalogSearchError::permanent(format!(
                "Spotify {} failed with HTTP {}: {}",
                entity,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        entity: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let token = self.token_for(account_id).await?;
        // El recorte se hace antes de abrir red y la página devuelta refleja el
        // límite efectivo, no el pedido.
        let effective = CatalogPageRequest {
            offset: page.offset,
            limit: page.limit.min(SPOTIFY_MAX_SEARCH_LIMIT),
        };
        self.fetch_search_page(entity, &token, query, effective)
            .await
    }
}

impl CatalogSearchProvider for SpotifyCatalogProvider {
    fn service_name(&self) -> &'static str {
        "spotify"
    }

    fn supports_stream(&self) -> bool {
        false
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let effective = CatalogPageRequest {
                offset: page.offset,
                limit: page.limit.min(SPOTIFY_MAX_SEARCH_LIMIT),
            };
            let body = self.search_page("track", account_id, query, page).await?;
            parse_spotify_track_page(&body, effective)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let effective = CatalogPageRequest {
                offset: page.offset,
                limit: page.limit.min(SPOTIFY_MAX_SEARCH_LIMIT),
            };
            let body = self.search_page("album", account_id, query, page).await?;
            parse_spotify_album_page(&body, effective)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let effective = CatalogPageRequest {
                offset: page.offset,
                limit: page.limit.min(SPOTIFY_MAX_SEARCH_LIMIT),
            };
            let body = self.search_page("artist", account_id, query, page).await?;
            parse_spotify_artist_page(&body, effective)
        })
    }
}

#[derive(Debug, Deserialize, Default)]
struct SpotifySearchContainer<T> {
    #[serde(default)]
    items: Vec<T>,
    #[serde(default)]
    total: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
struct SpotifyTrackSearchEnvelope {
    #[serde(default)]
    tracks: Option<SpotifySearchContainer<SpotifyTrack>>,
}

#[derive(Debug, Deserialize, Default)]
struct SpotifyAlbumSearchEnvelope {
    #[serde(default)]
    albums: Option<SpotifySearchContainer<SpotifyAlbum>>,
}

/// El artista de `/search` incluye imágenes; el `SpotifyArtist` compartido
/// describe el artista acreditado de una pista y no las trae.
#[derive(Debug, Deserialize, Default)]
struct SpotifyArtistSearchItem {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    images: Vec<SpotifyImage>,
}

#[derive(Debug, Deserialize, Default)]
struct SpotifyArtistSearchEnvelope {
    #[serde(default)]
    artists: Option<SpotifySearchContainer<SpotifyArtistSearchItem>>,
}

fn parse_spotify_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let envelope: SpotifyTrackSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!(
            "Spotify track search payload is invalid: {}",
            error
        ))
    })?;
    let container = envelope.tracks.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|track| CatalogTrack {
            id: track.id,
            title: track.name,
            artist: track
                .artists
                .first()
                .map(|artist| artist.name.clone())
                .unwrap_or_default(),
            album: track.album.map(|album| album.name),
            isrc: track
                .external_ids
                .and_then(|external| external.isrc)
                .map(|isrc| crate::services::track_identity::normalize_isrc(&isrc))
                .filter(|isrc| !isrc.is_empty()),
            duration_ms: track.duration_ms,
            // Spotify no publica profundidad de bits ni frecuencia: no se
            // inventan. La calidad real de una descarga la decide el proveedor
            // que finalmente entregue el audio.
            bit_depth: None,
            sample_rate: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_spotify_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let envelope: SpotifyAlbumSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!(
            "Spotify album search payload is invalid: {}",
            error
        ))
    })?;
    let container = envelope.albums.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|album| CatalogAlbum {
            id: album.id,
            title: album.name,
            artist: album
                .artists
                .first()
                .map(|artist| artist.name.clone())
                .filter(|name| !name.is_empty()),
            track_count: album.total_tracks.map(i64::from),
            released_at: album
                .release_date
                .as_deref()
                .and_then(spotify_release_timestamp),
            cover_url: album
                .images
                .into_iter()
                .map(|image| image.url)
                .find(|url| !url.trim().is_empty()),
            upc: None,
            explicit: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_spotify_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let envelope: SpotifyArtistSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!(
            "Spotify artist search payload is invalid: {}",
            error
        ))
    })?;
    let container = envelope.artists.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|artist| CatalogArtist {
            id: artist.id.unwrap_or_default(),
            name: artist.name.unwrap_or_default(),
            image_url: artist
                .images
                .into_iter()
                .map(|image| image.url)
                .find(|url| !url.trim().is_empty()),
            // El buscador de Spotify no publica el número de álbumes.
            album_count: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

/// `release_date` de Spotify llega como `YYYY`, `YYYY-MM` o `YYYY-MM-DD`.
/// Se normaliza a la medianoche UTC de la fecha conocida; los tramos que el
/// proveedor no publica no se rellenan con datos inventados.
fn spotify_release_timestamp(release_date: &str) -> Option<i64> {
    release_date_timestamp(release_date)
}

/// Fecha ISO `YYYY[-MM[-DD]]` del proveedor normalizada a medianoche UTC.
fn release_date_timestamp(release_date: &str) -> Option<i64> {
    use chrono::{NaiveDate, TimeZone, Utc};

    // SoundCloud publica algunas fechas como `YYYY-MM-DDTHH:MM:SSZ`; el
    // catálogo solo conserva el día, igual que con las fechas de Spotify y
    // Deezer.
    let date_part = release_date.trim().split('T').next().unwrap_or_default();
    let mut parts = date_part.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(1);
    let day: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(1);
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    Some(
        Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0)?)
            .timestamp(),
    )
}

/// Base de la API de Tidal: el mismo endpoint que usan el resto de brazos.
const TIDAL_API_BASE: &str = "https://api.tidal.com/v1";

/// Costura de tests que ya usan los demás brazos Tidal. Producción no la
/// define y el adaptador consulta la API real.
const TIDAL_API_BASE_ENV: &str = "TIDAL_API_BASE_URL";

/// País con el que se consulta si la cuenta no declara uno propio.
const TIDAL_DEFAULT_COUNTRY_CODE: &str = "US";

/// Credenciales mínimas para una búsqueda Tidal: token de usuario y país del
/// catálogo. El país cambia los resultados (disponibilidad regional), así que
/// se toma de la cuenta y solo cae al valor por defecto si no está.
#[derive(Debug, Clone)]
struct TidalSearchCredentials {
    access_token: String,
    country_code: String,
}

impl TidalSearchCredentials {
    fn from_gui(credentials: TidalGuiCredentials) -> Self {
        let country_code = credentials
            .country_code
            .map(|country| country.trim().to_string())
            .filter(|country| !country.is_empty())
            .unwrap_or_else(|| TIDAL_DEFAULT_COUNTRY_CODE.to_string());
        Self {
            access_token: credentials.access_token,
            country_code,
        }
    }
}

/// Credenciales de una cuenta Tidal inyectables, para que el adaptador se
/// pueda probar con un token fijo y sin base de datos.
trait TidalAccountTokenSource: Send + Sync {
    fn credentials_for_account<'a>(
        &'a self,
        account_id: i64,
    ) -> CatalogSearchFuture<'a, TidalSearchCredentials>;
}

struct DbTidalAccountTokenSource {
    db: SqlitePool,
    client: Client,
}

impl TidalAccountTokenSource for DbTidalAccountTokenSource {
    fn credentials_for_account<'a>(
        &'a self,
        account_id: i64,
    ) -> CatalogSearchFuture<'a, TidalSearchCredentials> {
        Box::pin(async move {
            // La misma puerta que la reproducción y las descargas: cargador
            // multi-cuenta, descifrado y refresco de sesión si está caducada.
            let (credentials, name) =
                crate::services::tidal_pipeline::resolve_and_refresh_gui_credentials_for_account(
                    &self.db,
                    &self.client,
                    Some(account_id),
                    false,
                )
                .await;
            let credentials = credentials.ok_or_else(|| match name {
                Some(_) => CatalogSearchError::auth_expired(format!(
                    "Tidal account {account_id} has no usable credentials; reconnect it"
                )),
                None => CatalogSearchError::no_account("tidal"),
            })?;
            let credentials = TidalSearchCredentials::from_gui(credentials);
            if credentials.access_token.trim().is_empty() {
                return Err(CatalogSearchError::auth_expired(format!(
                    "Tidal account {account_id} has an empty access token; reconnect it"
                )));
            }
            Ok(credentials)
        })
    }
}

/// Adaptador Tidal de búsqueda de catálogo (#142): tres endpoints
/// (`/search/tracks`, `/search/albums`, `/search/artists`) con paginación
/// `offset`/`limit`, el `countryCode` de la cuenta y la misma política de
/// errores que Qobuz y Spotify. Tidal sí entrega stream, así que conserva la
/// capacidad por defecto (`supports_stream = true`): sus resultados se pueden
/// reproducir y encolar como entradas efímeras.
pub struct TidalCatalogProvider {
    client: Client,
    base_url: String,
    tokens: Arc<dyn TidalAccountTokenSource>,
    /// Una búsqueda abre tres peticiones en paralelo; sin esta caché cada una
    /// volvería a leer credenciales y podría disparar tres refrescos.
    cached_credentials: tokio::sync::Mutex<Option<(i64, TidalSearchCredentials)>>,
    retry_base_delay: Duration,
}

impl TidalCatalogProvider {
    pub fn new(db: SqlitePool) -> Self {
        let client = Self::build_client();
        Self {
            tokens: Arc::new(DbTidalAccountTokenSource {
                db,
                client: client.clone(),
            }),
            client,
            base_url: std::env::var(TIDAL_API_BASE_ENV)
                .ok()
                .map(|base| base.trim().trim_end_matches('/').to_string())
                .filter(|base| !base.is_empty())
                .unwrap_or_else(|| TIDAL_API_BASE.to_string()),
            cached_credentials: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    async fn credentials_for(
        &self,
        account_id: Option<i64>,
    ) -> Result<TidalSearchCredentials, CatalogSearchError> {
        let account_id =
            account_id.ok_or_else(|| CatalogSearchError::no_account(self.service_name()))?;

        let mut cached = self.cached_credentials.lock().await;
        if let Some((cached_account, credentials)) = cached.as_ref() {
            if *cached_account == account_id {
                return Ok(credentials.clone());
            }
        }

        let credentials = self.tokens.credentials_for_account(account_id).await?;
        *cached = Some((account_id, credentials.clone()));
        Ok(credentials)
    }

    /// Tras un 401/403 las credenciales cacheadas ya no sirven: la siguiente
    /// búsqueda vuelve a resolverlas (y puede refrescar la sesión).
    async fn forget_credentials(&self) {
        *self.cached_credentials.lock().await = None;
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// Petición GET con la política de T02: límite compartido, reintento
    /// acotado para 5xx/timeout/transporte, `Retry-After` para 429 y sin
    /// reintento para 401/403.
    async fn fetch_search_page(
        &self,
        entity: &str,
        credentials: &TidalSearchCredentials,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        self.fetch_get(
            &format!("search/{entity}"),
            entity,
            credentials,
            &[
                ("query", query),
                ("limit", limit.as_str()),
                ("offset", offset.as_str()),
            ],
        )
        .await
    }

    /// GET autenticado con la política de la búsqueda; `countryCode` se añade
    /// siempre. La lista de un álbum (`albums/{id}/tracks`) lo reutiliza.
    async fn fetch_get(
        &self,
        path: &str,
        entity: &str,
        credentials: &TidalSearchCredentials,
        params: &[(&str, &str)],
    ) -> Result<String, CatalogSearchError> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), path);
        let mut query: Vec<(&str, &str)> = params.to_vec();
        query.push(("countryCode", credentials.country_code.as_str()));
        let mut attempt = 0u32;

        loop {
            GLOBAL_RATE_LIMITER.acquire("tidal").await;

            // Los endpoints de búsqueda de Tidal se autentican con el bearer
            // del usuario, igual que `TidalClient::search_track`; el país es
            // obligatorio para que el catálogo no mezcle regiones.
            let response = self
                .client
                .get(&url)
                .bearer_auth(&credentials.access_token)
                .query(&query)
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Tidal {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            entity,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Tidal {} request failed after {} attempts: {}",
                        entity,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("tidal", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    // La penalización del limitador compartido se respeta en
                    // el siguiente `acquire`; no se duerme dos veces.
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Tidal {} rate limited (attempt {}/{}), retry after {:?}",
                        entity,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "Tidal {} stayed rate limited after {} attempts",
                        entity,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            let body = response.text().await.map_err(|error| {
                CatalogSearchError::retryable(format!(
                    "Failed to read the Tidal {} response: {}",
                    entity, error
                ))
            })?;

            if status.is_success() {
                return Ok(body);
            }

            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.forget_credentials().await;
                // El cuerpo de un 401 puede repetir el token; solo se
                // propaga el estado.
                return Err(CatalogSearchError::auth_expired(format!(
                    "Tidal {} rejected the account credentials (HTTP {})",
                    entity, status
                )));
            }

            if is_transient_status(status) && attempt + 1 < search_attempts() {
                let delay = self.retry_delay(attempt);
                attempt += 1;
                tracing::warn!(
                    "[catalog_search] Tidal {} transient status {} (attempt {}/{}), retrying in {:?}",
                    entity,
                    status,
                    attempt + 1,
                    search_attempts(),
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            if is_transient_status(status) {
                return Err(CatalogSearchError::retryable(format!(
                    "Tidal {} failed with HTTP {} after {} attempts",
                    entity,
                    status,
                    search_attempts()
                )));
            }

            return Err(CatalogSearchError::permanent(format!(
                "Tidal {} failed with HTTP {}: {}",
                entity,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        entity: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let credentials = self.credentials_for(account_id).await?;
        self.fetch_search_page(entity, &credentials, query, page)
            .await
    }
}

impl CatalogSearchProvider for TidalCatalogProvider {
    fn service_name(&self) -> &'static str {
        "tidal"
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let body = self.search_page("tracks", account_id, query, page).await?;
            parse_tidal_track_page(&body, page)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let body = self.search_page("albums", account_id, query, page).await?;
            parse_tidal_album_page(&body, page)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let body = self.search_page("artists", account_id, query, page).await?;
            parse_tidal_artist_page(&body, page)
        })
    }

    fn album_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        album_id: &'a str,
    ) -> CatalogSearchFuture<'a, Vec<CatalogAlbumTrack>> {
        Box::pin(async move {
            let credentials = self.credentials_for(account_id).await?;
            let path = format!("albums/{album_id}/tracks");
            let limit = TIDAL_ALBUM_PAGE.to_string();
            let mut tracks = Vec::new();
            for _ in 0..MAX_ALBUM_TRACK_PAGES {
                let offset = tracks.len().to_string();
                let body = self
                    .fetch_get(
                        &path,
                        "album tracks",
                        &credentials,
                        &[("limit", &limit), ("offset", &offset)],
                    )
                    .await?;
                let (page, total) = parse_tidal_album_tracks(&body)?;
                let short = page.len() < TIDAL_ALBUM_PAGE;
                if !append_album_tracks(&mut tracks, page)
                    || short
                    || total.is_some_and(|total| tracks.len() >= total)
                {
                    break;
                }
            }
            Ok(tracks)
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct TidalSearchContainer<T> {
    #[serde(default)]
    items: Vec<T>,
    #[serde(rename = "totalNumberOfItems", default)]
    total: Option<i64>,
}

impl<T> TidalSearchContainer<T> {
    fn empty() -> Self {
        Self {
            items: Vec::new(),
            total: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct TidalTrackSearchEnvelope {
    #[serde(default)]
    tracks: Option<TidalSearchContainer<TidalTrack>>,
}

#[derive(Debug, Deserialize)]
struct TidalAlbumSearchEnvelope {
    #[serde(default)]
    albums: Option<TidalSearchContainer<TidalAlbumSearchItem>>,
}

#[derive(Debug, Deserialize)]
struct TidalAlbumSearchItem {
    #[serde(flatten)]
    album: TidalAlbum,
    #[serde(default)]
    explicit: Option<bool>,
}

/// El artista de `/search/artists` trae `picture`; el `TidalArtist` compartido
/// describe el artista acreditado de una pista y no la incluye.
#[derive(Debug, Deserialize)]
struct TidalArtistSearchItem {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    picture: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TidalArtistSearchEnvelope {
    #[serde(default)]
    artists: Option<TidalSearchContainer<TidalArtistSearchItem>>,
}

/// Tamaño de página de las pistas de un álbum y tope de páginas, por si un
/// servidor ignorara `offset`.
const TIDAL_ALBUM_PAGE: usize = 100;
const QOBUZ_ALBUM_PAGE: usize = 500;
const MAX_ALBUM_TRACK_PAGES: usize = 30;

/// Añade la página sin repetir pistas; `false` si no trajo ninguna nueva.
fn append_album_tracks(tracks: &mut Vec<CatalogAlbumTrack>, page: Vec<CatalogAlbumTrack>) -> bool {
    let before = tracks.len();
    let mut seen: std::collections::HashSet<String> =
        tracks.iter().map(|track| track.id.clone()).collect();
    tracks.extend(
        page.into_iter()
            .filter(|track| seen.insert(track.id.clone())),
    );
    tracks.len() > before
}

/// El título con su versión («Live», «2015 Remaster») si no la dice ya.
fn title_with_version(title: String, version: Option<&str>) -> String {
    match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(version) if !names_version(&title, version) => format!("{title} ({version})"),
        _ => title,
    }
}

/// La versión está dicha como «(v)», «[v]» o « - v» al final; que la palabra
/// salga en el nombre («Alive», «Live and Let Die») no cuenta.
fn names_version(title: &str, version: &str) -> bool {
    let title = title.trim().to_lowercase();
    let version = version.to_lowercase();
    title.contains(&format!("({version})"))
        || title.contains(&format!("[{version}]"))
        || title.ends_with(&format!("- {version}"))
}

type AlbumTrackPage = (Vec<CatalogAlbumTrack>, Option<usize>);

fn parse_tidal_album_tracks(body: &str) -> Result<AlbumTrackPage, CatalogSearchError> {
    let container: TidalSearchContainer<TidalTrack> =
        serde_json::from_str(body).map_err(|error| {
            CatalogSearchError::permanent(format!("Tidal album tracks payload is invalid: {error}"))
        })?;
    let total = container
        .total
        .and_then(|total| usize::try_from(total).ok());
    let tracks = container
        .items
        .into_iter()
        .map(|track| CatalogAlbumTrack {
            id: track.id.to_string(),
            title: title_with_version(track.title, track.version.as_deref()),
            artist: track.artist.map(|artist| artist.name).unwrap_or_default(),
            isrc: track
                .isrc
                .map(|isrc| crate::services::track_identity::normalize_isrc(&isrc))
                .filter(|isrc| !isrc.is_empty()),
            duration_ms: track.duration.saturating_mul(1000),
            track_number: track.track_number,
            disc_number: track.disc_number,
            explicit: track.explicit,
        })
        .collect();
    Ok((tracks, total))
}

fn parse_tidal_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let envelope: TidalTrackSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Tidal track search payload is invalid: {}", error))
    })?;
    let container = envelope.tracks.unwrap_or_else(TidalSearchContainer::empty);

    let items = container
        .items
        .into_iter()
        .map(|track| {
            let artist = track
                .artist
                .as_ref()
                .map(|artist| artist.name.clone())
                .or_else(|| {
                    track
                        .album
                        .as_ref()
                        .and_then(|album| album.artist.as_ref())
                        .map(|artist| artist.name.clone())
                })
                .unwrap_or_default();
            let album = track.album.as_ref().map(|album| album.title.clone());
            let (bit_depth, sample_rate) = tidal_quality(&track.audio_quality);
            CatalogTrack {
                id: track.id.to_string(),
                title: track.title,
                artist,
                album,
                isrc: track
                    .isrc
                    .map(|isrc| crate::services::track_identity::normalize_isrc(&isrc))
                    .filter(|isrc| !isrc.is_empty()),
                duration_ms: track.duration.saturating_mul(1000),
                bit_depth,
                sample_rate,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_tidal_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let envelope: TidalAlbumSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Tidal album search payload is invalid: {}", error))
    })?;
    let container = envelope.albums.unwrap_or_else(TidalSearchContainer::empty);

    let items = container
        .items
        .into_iter()
        .map(|TidalAlbumSearchItem { album, explicit }| {
            let artist = album
                .artist
                .as_ref()
                .map(|artist| artist.name.clone())
                .or_else(|| {
                    album
                        .artists
                        .as_ref()
                        .and_then(|artists| artists.first())
                        .map(|artist| artist.name.clone())
                });
            let released_at = album
                .release_date
                .as_deref()
                .and_then(release_date_timestamp);
            let cover_url = album.cover_url_with_dimensions(640, 640);
            CatalogAlbum {
                id: album.tidal_id.to_string(),
                title: album.title,
                artist,
                track_count: album.total_tracks.map(i64::from),
                released_at,
                cover_url,
                upc: album.upc.filter(|upc| !upc.trim().is_empty()),
                explicit,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_tidal_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let envelope: TidalArtistSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Tidal artist search payload is invalid: {}", error))
    })?;
    let container = envelope.artists.unwrap_or_else(TidalSearchContainer::empty);

    let items = container
        .items
        .into_iter()
        .map(|artist| CatalogArtist {
            id: artist.id.to_string(),
            name: artist.name.unwrap_or_default(),
            image_url: artist
                .picture
                .as_deref()
                .map(|picture| get_tidal_cover_url(picture, 640, 640)),
            // El buscador de Tidal no publica el número de álbumes.
            album_count: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

/// Tidal declara la calidad de la pista, no sus parámetros físicos. Se mapean
/// las etiquetas conocidas y lo desconocido queda en `None`, sin inventar.
fn tidal_quality(quality: &Option<String>) -> (Option<i32>, Option<f64>) {
    match quality.as_deref() {
        Some("HI_RES") | Some("HI_RES_LOSSLESS") => (Some(24), Some(96_000.0)),
        Some("LOSSLESS") | Some("HIGH") => (Some(16), Some(44_100.0)),
        _ => (None, None),
    }
}

/// Base pública de Deezer: el mismo endpoint que `DeezerClient::search_track`.
/// La costura `SYNCIFY_DEEZER_PUBLIC_API_BASE` permite apuntar el adaptador a
/// un servidor simulado en los tests; producción no la define.
fn deezer_base_from_env() -> String {
    std::env::var(DEEZER_PUBLIC_API_BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| DEEZER_PUBLIC_API.to_string())
}

/// Adaptador Deezer de búsqueda de catálogo (#143): los tres endpoints
/// públicos (`/search/track`, `/search/album`, `/search/artist`), paginación
/// por `limit`/`offset` y la misma política de errores que los demás
/// adaptadores.
///
/// La búsqueda pública no consume el ARL de la cuenta, pero sí exige una
/// cuenta preferida/activa: el gateway la resuelve y sin ella el adaptador
/// devuelve `NoAccount`, igual que el resto de proveedores. Deezer no entrega
/// stream ni descarga en esta beta, así que declara ambas capacidades falsas.
pub struct DeezerCatalogProvider {
    client: Client,
    base_url: String,
    retry_base_delay: Duration,
}

impl DeezerCatalogProvider {
    pub fn new(_db: SqlitePool) -> Self {
        Self {
            client: Self::build_client(),
            base_url: deezer_base_from_env(),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// Petición GET con la política de T02: límite compartido, reintento
    /// acotado para 5xx/timeout/transporte, `Retry-After` para 429 y sin
    /// reintento para 401/403.
    async fn fetch_search_page(
        &self,
        entity: &str,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let url = format!("{}/search/{}", self.base_url.trim_end_matches('/'), entity);
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        let mut attempt = 0u32;

        loop {
            GLOBAL_RATE_LIMITER.acquire("deezer").await;

            let response = self
                .client
                .get(&url)
                .query(&[
                    ("q", query),
                    ("limit", limit.as_str()),
                    ("offset", offset.as_str()),
                ])
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Deezer {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            entity,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Deezer {} request failed after {} attempts: {}",
                        entity,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("deezer", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Deezer {} rate limited (attempt {}/{}), retry after {:?}",
                        entity,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "Deezer {} stayed rate limited after {} attempts",
                        entity,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            let body = response.text().await.map_err(|error| {
                CatalogSearchError::retryable(format!(
                    "Failed to read the Deezer {} response: {}",
                    entity, error
                ))
            })?;

            if status.is_success() {
                return Ok(body);
            }

            // La búsqueda pública no manda token, pero un 401/403 sigue siendo
            // un rechazo de credenciales: se muestra como sesión y no se
            // reintenta.
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                return Err(CatalogSearchError::auth_expired(format!(
                    "Deezer {} search rejected the request (HTTP {})",
                    entity, status
                )));
            }

            if is_transient_status(status) && attempt + 1 < search_attempts() {
                let delay = self.retry_delay(attempt);
                attempt += 1;
                tracing::warn!(
                    "[catalog_search] Deezer {} transient status {} (attempt {}/{}), retrying in {:?}",
                    entity,
                    status,
                    attempt + 1,
                    search_attempts(),
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            if is_transient_status(status) {
                return Err(CatalogSearchError::retryable(format!(
                    "Deezer {} search failed with HTTP {} after {} attempts",
                    entity,
                    status,
                    search_attempts()
                )));
            }

            return Err(CatalogSearchError::permanent(format!(
                "Deezer {} search failed with HTTP {}: {}",
                entity,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        entity: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        if account_id.is_none() {
            return Err(CatalogSearchError::no_account(self.service_name()));
        }
        self.fetch_search_page(entity, query, page).await
    }
}

impl CatalogSearchProvider for DeezerCatalogProvider {
    fn service_name(&self) -> &'static str {
        "deezer"
    }

    fn supports_stream(&self) -> bool {
        false
    }

    fn supports_download(&self) -> bool {
        false
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let body = self.search_page("track", account_id, query, page).await?;
            parse_deezer_track_page(&body, page)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let body = self.search_page("album", account_id, query, page).await?;
            parse_deezer_album_page(&body, page)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let body = self.search_page("artist", account_id, query, page).await?;
            parse_deezer_artist_page(&body, page)
        })
    }
}

/// Sobre común de la API pública de Deezer: página de datos y, cuando el
/// proveedor rechaza la consulta, un objeto `error` que no se debe confundir
/// con «sin resultados».
#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct DeezerSearchEnvelope<T> {
    #[serde(default)]
    data: Vec<T>,
    #[serde(default)]
    total: Option<i64>,
    #[serde(default)]
    error: Option<DeezerApiError>,
}

#[derive(Debug, Deserialize)]
struct DeezerApiError {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    message: Option<String>,
}

impl<T> DeezerSearchEnvelope<T> {
    fn into_page(self, entity: &str) -> Result<Vec<T>, CatalogSearchError> {
        if let Some(error) = self.error {
            return Err(deezer_api_error(entity, error));
        }
        Ok(self.data)
    }
}

fn deezer_api_error(entity: &str, error: DeezerApiError) -> CatalogSearchError {
    let message = error
        .message
        .unwrap_or_else(|| "unknown Deezer error".to_string());
    // Código 4 es el agotamiento de cuota documentado por la API pública.
    let quota = error.code == Some(4) || message.to_ascii_lowercase().contains("quota");
    if quota {
        CatalogSearchError::rate_limited(
            format!("Deezer {entity} search was rate limited: {message}"),
            DEFAULT_429_PENALTY,
        )
    } else {
        CatalogSearchError::permanent(format!(
            "Deezer {entity} search rejected the request: {message}"
        ))
    }
}

#[derive(Debug, Deserialize, Default)]
struct DeezerArtistRef {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct DeezerAlbumRef {
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DeezerTrackItem {
    #[serde(deserialize_with = "deserialize_id_i64")]
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    duration: i64,
    #[serde(default)]
    isrc: Option<String>,
    #[serde(default)]
    artist: Option<DeezerArtistRef>,
    #[serde(default)]
    album: Option<DeezerAlbumRef>,
}

#[derive(Debug, Deserialize)]
struct DeezerAlbumItem {
    #[serde(deserialize_with = "deserialize_id_i64")]
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    nb_tracks: Option<i64>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    cover_xl: Option<String>,
    #[serde(default)]
    cover_big: Option<String>,
    #[serde(default)]
    cover_medium: Option<String>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    artist: Option<DeezerArtistRef>,
}

#[derive(Debug, Deserialize)]
struct DeezerArtistItem {
    #[serde(deserialize_with = "deserialize_id_i64")]
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    nb_album: Option<i64>,
    #[serde(default)]
    picture_xl: Option<String>,
    #[serde(default)]
    picture_big: Option<String>,
    #[serde(default)]
    picture_medium: Option<String>,
    #[serde(default)]
    picture: Option<String>,
}

fn deezer_cover_url(album: &DeezerAlbumItem) -> Option<String> {
    album
        .cover_xl
        .as_deref()
        .or(album.cover_big.as_deref())
        .or(album.cover_medium.as_deref())
        .or(album.cover.as_deref())
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
}

fn deezer_artist_image(artist: &DeezerArtistItem) -> Option<String> {
    artist
        .picture_xl
        .as_deref()
        .or(artist.picture_big.as_deref())
        .or(artist.picture_medium.as_deref())
        .or(artist.picture.as_deref())
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
}

fn parse_deezer_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let envelope: DeezerSearchEnvelope<DeezerTrackItem> =
        serde_json::from_str(body).map_err(|error| {
            CatalogSearchError::permanent(format!(
                "Deezer track search payload is invalid: {}",
                error
            ))
        })?;
    let total = envelope.total.map(|total| total.max(0) as u64);
    let items = envelope
        .into_page("track")?
        .into_iter()
        .map(|track| CatalogTrack {
            id: track.id.to_string(),
            title: track.title.unwrap_or_default(),
            artist: track
                .artist
                .and_then(|artist| artist.name)
                .unwrap_or_default(),
            album: track.album.and_then(|album| album.title),
            isrc: track
                .isrc
                .map(|isrc| crate::services::track_identity::normalize_isrc(&isrc))
                .filter(|isrc| !isrc.is_empty()),
            duration_ms: track.duration.saturating_mul(1000),
            // La API pública de Deezer no publica parámetros físicos por
            // pista; no se inventan.
            bit_depth: None,
            sample_rate: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_deezer_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let envelope: DeezerSearchEnvelope<DeezerAlbumItem> =
        serde_json::from_str(body).map_err(|error| {
            CatalogSearchError::permanent(format!(
                "Deezer album search payload is invalid: {}",
                error
            ))
        })?;
    let total = envelope.total.map(|total| total.max(0) as u64);
    let items = envelope
        .into_page("album")?
        .into_iter()
        .map(|album| {
            let cover_url = deezer_cover_url(&album);
            CatalogAlbum {
                id: album.id.to_string(),
                title: album.title.unwrap_or_default(),
                artist: album.artist.and_then(|artist| artist.name),
                track_count: album.nb_tracks,
                released_at: album
                    .release_date
                    .as_deref()
                    .and_then(release_date_timestamp),
                cover_url,
                upc: None,
                explicit: None,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_deezer_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let envelope: DeezerSearchEnvelope<DeezerArtistItem> =
        serde_json::from_str(body).map_err(|error| {
            CatalogSearchError::permanent(format!(
                "Deezer artist search payload is invalid: {}",
                error
            ))
        })?;
    let total = envelope.total.map(|total| total.max(0) as u64);
    let items = envelope
        .into_page("artist")?
        .into_iter()
        .map(|artist| {
            let image_url = deezer_artist_image(&artist);
            CatalogArtist {
                id: artist.id.to_string(),
                name: artist.name.unwrap_or_default(),
                image_url,
                album_count: artist.nb_album,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    })
}

/// Base de la API pública de SoundCloud. Es la misma que usa
/// [`crate::services::soundcloud::SoundCloudClient`]; se declara aquí para no
/// exponer constantes privadas del servicio.
const SOUNDCLOUD_CATALOG_API_BASE: &str = "https://api-v2.soundcloud.com";

fn soundcloud_catalog_base_from_env() -> String {
    std::env::var(SOUNDCLOUD_API_BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| SOUNDCLOUD_CATALOG_API_BASE.to_string())
}

/// Token OAuth de SoundCloud que ya valida el resto de brazos: `oauth_token`
/// y, en credenciales antiguas, `access_token`.
fn soundcloud_oauth_token(credentials: &serde_json::Value) -> Result<String, String> {
    let oauth = credentials["oauth_token"]
        .as_str()
        .map(str::trim)
        .filter(|token| !token.is_empty());
    let access = credentials["access_token"]
        .as_str()
        .map(str::trim)
        .filter(|token| !token.is_empty());
    oauth
        .or(access)
        .map(crate::services::soundcloud::normalize_oauth_token)
        .ok_or_else(|| {
            "RequiresAuth: SoundCloud OAuth token missing from stored credentials".to_string()
        })
}

/// Credenciales de una cuenta SoundCloud. Se inyecta para que el adaptador se
/// pueda probar con un token fijo y sin base de datos.
trait SoundCloudAccountTokenSource: Send + Sync {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String>;
}

struct DbSoundCloudAccountTokenSource {
    db: SqlitePool,
}

impl SoundCloudAccountTokenSource for DbSoundCloudAccountTokenSource {
    fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
        Box::pin(async move {
            // `load_service_credentials_for_account` ya valida pertenencia al
            // servicio y el flag `credentials_invalid`; el token no se renueva
            // aquí porque SoundCloud no publica refresh token en este flujo.
            let (_, credentials) = crate::commands::service::load_service_credentials_for_account(
                &self.db,
                "soundcloud",
                account_id,
            )
            .await
            .map_err(classify_token_error)?;

            soundcloud_oauth_token(&credentials).map_err(classify_token_error)
        })
    }
}

/// Adaptador SoundCloud de búsqueda de catálogo (#144).
///
/// Los tres tipos del catálogo se resuelven con los endpoints de búsqueda del
/// servicio: `/search/tracks`, `/search/albums` y `/search/users` (SoundCloud
/// llama «people» a lo que el catálogo llama artistas). La paginación es
/// `limit`/`offset` y la política de fallos es la misma que la del resto:
/// `401/403` cierra la sesión sin reintento, `429` respeta `Retry-After`,
/// `5xx`/`408`/transporte reintentan y el resto es permanente.
///
/// El motor nativo de stream y descarga de SoundCloud todavía no existe (D12,
/// #124), así que declara ambas capacidades falsas: la UI muestra los
/// resultados como catálogo y no ofrece reproducir, encolar ni descargar.
pub struct SoundCloudCatalogProvider {
    client: Client,
    base_url: String,
    tokens: Arc<dyn SoundCloudAccountTokenSource>,
    /// Una búsqueda abre tres peticiones en paralelo; sin esta caché cada una
    /// volvería a leer y descifrar credenciales.
    cached_token: tokio::sync::Mutex<Option<(i64, String)>>,
    retry_base_delay: Duration,
}

impl SoundCloudCatalogProvider {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            client: Self::build_client(),
            base_url: soundcloud_catalog_base_from_env(),
            tokens: Arc::new(DbSoundCloudAccountTokenSource { db }),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    async fn token_for(&self, account_id: Option<i64>) -> Result<String, CatalogSearchError> {
        let account_id =
            account_id.ok_or_else(|| CatalogSearchError::no_account(self.service_name()))?;

        let mut cached = self.cached_token.lock().await;
        if let Some((cached_account, token)) = cached.as_ref() {
            if *cached_account == account_id {
                return Ok(token.clone());
            }
        }

        let token = self.tokens.token_for_account(account_id).await?;
        *cached = Some((account_id, token.clone()));
        Ok(token)
    }

    async fn forget_token(&self) {
        *self.cached_token.lock().await = None;
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// `GET /search/{entity}` con el token OAuth de la cuenta y la misma
    /// política de T02 que el resto de adaptadores.
    async fn fetch_search_page(
        &self,
        endpoint: &str,
        token: &str,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), endpoint);
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        let mut attempt = 0u32;

        loop {
            GLOBAL_RATE_LIMITER.acquire("soundcloud").await;

            let response = self
                .client
                .get(&url)
                .header("Authorization", format!("OAuth {}", token))
                .query(&[
                    ("q", query),
                    ("limit", limit.as_str()),
                    ("offset", offset.as_str()),
                ])
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] SoundCloud {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            endpoint,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "SoundCloud {} request failed after {} attempts: {}",
                        endpoint,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("soundcloud", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] SoundCloud {} rate limited (attempt {}/{}), retry after {:?}",
                        endpoint,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "SoundCloud {} stayed rate limited after {} attempts",
                        endpoint,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            // Auth primero: un 401/403 con el cuerpo ilegible sigue siendo
            // sesión caducada, no un fallo reintentable.
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.forget_token().await;
                return Err(CatalogSearchError::auth_expired(format!(
                    "SoundCloud {} rejected the account credentials (HTTP {})",
                    endpoint, status
                )));
            }

            if is_transient_status(status) {
                if attempt + 1 < search_attempts() {
                    let delay = self.retry_delay(attempt);
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] SoundCloud {} transient status {} (attempt {}/{}), retrying in {:?}",
                        endpoint,
                        status,
                        attempt + 1,
                        search_attempts(),
                        delay
                    );
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(CatalogSearchError::retryable(format!(
                    "SoundCloud {} search failed with HTTP {} after {} attempts",
                    endpoint,
                    status,
                    search_attempts()
                )));
            }

            // Un 200 con el cuerpo truncado es un fallo de transporte: se
            // reintenta en vez de devolver la respuesta a medias.
            let body = match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] SoundCloud {} body read failed (attempt {}/{}), retrying in {:?}: {}",
                            endpoint,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "SoundCloud {} response body failed after {} attempts: {}",
                        endpoint,
                        search_attempts(),
                        error
                    )));
                }
            };

            if status.is_success() {
                return Ok(body);
            }

            return Err(CatalogSearchError::permanent(format!(
                "SoundCloud {} search failed with HTTP {}: {}",
                endpoint,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        endpoint: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let token = self.token_for(account_id).await?;
        self.fetch_search_page(endpoint, &token, query, page).await
    }
}

impl CatalogSearchProvider for SoundCloudCatalogProvider {
    fn service_name(&self) -> &'static str {
        "soundcloud"
    }

    fn supports_stream(&self) -> bool {
        false
    }

    fn supports_download(&self) -> bool {
        true
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let body = self
                .search_page("search/tracks", account_id, query, page)
                .await?;
            parse_soundcloud_track_page(&body, page)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let body = self
                .search_page("search/albums", account_id, query, page)
                .await?;
            parse_soundcloud_album_page(&body, page)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let body = self
                .search_page("search/users", account_id, query, page)
                .await?;
            parse_soundcloud_artist_page(&body, page)
        })
    }
}

/// Sobre común de los endpoints de búsqueda de SoundCloud. El servicio pagina
/// con `next_href`, pero el catálogo pide `offset`/`limit` explícitos, así que
/// no se sigue la URL opaca.
#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct SoundCloudSearchEnvelope<T> {
    #[serde(default)]
    collection: Vec<T>,
    #[serde(default)]
    total_results: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct SoundCloudAlbumItem {
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    track_count: Option<i64>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    artwork_url: Option<String>,
    #[serde(default)]
    user: Option<SoundCloudUser>,
}

#[derive(Debug, Deserialize)]
struct SoundCloudArtistItem {
    id: i64,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    avatar_url: Option<String>,
}

fn parse_soundcloud_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let envelope: SoundCloudSearchEnvelope<SoundCloudTrack> =
        serde_json::from_str(body).map_err(|error| {
            CatalogSearchError::permanent(format!(
                "SoundCloud track search payload is invalid: {}",
                error
            ))
        })?;

    let items = envelope
        .collection
        .into_iter()
        .map(|track| {
            let id = track.id.to_string();
            let artist = track.attributed_artist().unwrap_or_default().to_string();
            let album = track.album_title().map(str::to_string);
            let isrc = track
                .isrc()
                .map(crate::services::track_identity::normalize_isrc)
                .filter(|isrc| !isrc.is_empty());
            CatalogTrack {
                id,
                title: track.title,
                artist,
                album,
                isrc,
                // `SoundCloudTrack::duration` ya viene en milisegundos.
                duration_ms: track.duration.max(0),
                // SoundCloud solo entrega audio con pérdida y no publica
                // parámetros físicos por pista; no se inventan.
                bit_depth: None,
                sample_rate: None,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: envelope.total_results.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_soundcloud_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let envelope: SoundCloudSearchEnvelope<SoundCloudAlbumItem> = serde_json::from_str(body)
        .map_err(|error| {
            CatalogSearchError::permanent(format!(
                "SoundCloud album search payload is invalid: {}",
                error
            ))
        })?;

    let items = envelope
        .collection
        .into_iter()
        .map(|album| {
            let artist = album
                .user
                .map(|user| user.username.trim().to_string())
                .filter(|name| !name.is_empty());
            CatalogAlbum {
                id: album.id.to_string(),
                title: album.title.unwrap_or_default(),
                artist,
                track_count: album.track_count.filter(|count| *count >= 0),
                released_at: album
                    .release_date
                    .as_deref()
                    .and_then(release_date_timestamp),
                cover_url: normalize_soundcloud_artwork_url(album.artwork_url.as_deref()),
                upc: None,
                explicit: None,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: envelope.total_results.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_soundcloud_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let envelope: SoundCloudSearchEnvelope<SoundCloudArtistItem> = serde_json::from_str(body)
        .map_err(|error| {
            CatalogSearchError::permanent(format!(
                "SoundCloud artist search payload is invalid: {}",
                error
            ))
        })?;

    let items = envelope
        .collection
        .into_iter()
        .map(|artist| CatalogArtist {
            id: artist.id.to_string(),
            name: artist.username.unwrap_or_default().trim().to_string(),
            image_url: normalize_soundcloud_artwork_url(artist.avatar_url.as_deref()),
            // SoundCloud publica playlists y tracks por cuenta, no un número de
            // álbumes; no se rellena con un contador que signifique otra cosa.
            album_count: None,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: envelope.total_results.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

/// Tope real de `limit` del endpoint de búsqueda de Apple Music. El gateway
/// admite páginas de hasta [`MAX_CATALOG_PAGE_SIZE`]; aquí se recorta al
/// máximo de la API para no recibir un 400.
const APPLE_MUSIC_MAX_SEARCH_LIMIT: u32 = 25;

/// Credenciales mínimas para buscar en el catálogo de Apple Music. El
/// `storefront` decide el catálogo regional y sale de las credenciales de la
/// cuenta (o de `APPLE_MUSIC_STOREFRONT` como respaldo).
#[derive(Debug, Clone, PartialEq, Eq)]
struct AppleMusicSearchCredentials {
    developer_token: String,
    music_user_token: String,
    storefront: String,
}

/// Valida las dos credenciales que exige MusicKit y resuelve el storefront con
/// la misma normalización que el importador.
fn apple_music_search_credentials(
    credentials: &serde_json::Value,
) -> Result<AppleMusicSearchCredentials, String> {
    let developer_token = credentials["developer_token"]
        .as_str()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            "RequiresAuth: Apple Music developer_token missing from stored credentials".to_string()
        })?;
    let music_user_token = credentials["music_user_token"]
        .as_str()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            "RequiresAuth: Apple Music music_user_token missing from stored credentials".to_string()
        })?;

    Ok(AppleMusicSearchCredentials {
        developer_token: developer_token.to_string(),
        music_user_token: music_user_token.to_string(),
        storefront: resolve_apple_music_storefront(
            credentials
                .get("storefront")
                .and_then(serde_json::Value::as_str),
        ),
    })
}

/// Credenciales de una cuenta Apple Music. Se inyecta para que el adaptador se
/// pueda probar con tokens fijos y sin base de datos.
trait AppleMusicAccountCredentialsSource: Send + Sync {
    fn credentials_for_account<'a>(
        &'a self,
        account_id: i64,
    ) -> CatalogSearchFuture<'a, AppleMusicSearchCredentials>;
}

struct DbAppleMusicAccountCredentialsSource {
    db: SqlitePool,
}

impl AppleMusicAccountCredentialsSource for DbAppleMusicAccountCredentialsSource {
    fn credentials_for_account<'a>(
        &'a self,
        account_id: i64,
    ) -> CatalogSearchFuture<'a, AppleMusicSearchCredentials> {
        Box::pin(async move {
            let (_, credentials) = crate::commands::service::load_service_credentials_for_account(
                &self.db,
                "apple_music",
                account_id,
            )
            .await
            .map_err(classify_token_error)?;

            apple_music_search_credentials(&credentials).map_err(classify_token_error)
        })
    }
}

/// Adaptador Apple Music de búsqueda de catálogo (#145).
///
/// MusicKit expone los tres tipos con una sola ruta
/// (`/catalog/{storefront}/search`) y el parámetro `types`. Cada sección pide
/// su tipo (`songs`, `albums`, `artists`) con `term`, `limit` y `offset`, y
/// hereda la política de T02 del resto de adaptadores: `401/403` es
/// credenciales caducadas sin reintento, `429` respeta `Retry-After`,
/// `5xx`/`408`/transporte reintentan y el resto es permanente.
///
/// La beta no tiene stream ni adaptador nativo de descarga de Apple Music
/// (ADR-0009), así que declara ambas capacidades falsas: la UI muestra los
/// resultados como catálogo y no ofrece reproducir, encolar ni descargar.
pub struct AppleMusicCatalogProvider {
    client: Client,
    base_url: String,
    credentials: Arc<dyn AppleMusicAccountCredentialsSource>,
    /// Una búsqueda abre tres peticiones en paralelo; sin esta caché cada una
    /// volvería a leer y descifrar credenciales.
    cached_credentials: tokio::sync::Mutex<Option<(i64, AppleMusicSearchCredentials)>>,
    retry_base_delay: Duration,
}

impl AppleMusicCatalogProvider {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            client: Self::build_client(),
            base_url: apple_music_base_url_from_env(),
            credentials: Arc::new(DbAppleMusicAccountCredentialsSource { db }),
            cached_credentials: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(500),
        }
    }

    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| {
                Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .unwrap_or_else(|_| Client::new())
            })
    }

    async fn credentials_for(
        &self,
        account_id: Option<i64>,
    ) -> Result<AppleMusicSearchCredentials, CatalogSearchError> {
        let account_id =
            account_id.ok_or_else(|| CatalogSearchError::no_account(self.service_name()))?;

        let mut cached = self.cached_credentials.lock().await;
        if let Some((cached_account, credentials)) = cached.as_ref() {
            if *cached_account == account_id {
                return Ok(credentials.clone());
            }
        }

        let credentials = self.credentials.credentials_for_account(account_id).await?;
        *cached = Some((account_id, credentials.clone()));
        Ok(credentials)
    }

    async fn forget_credentials(&self) {
        *self.cached_credentials.lock().await = None;
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        crate::services::network_settings::delay(self.retry_base_delay * 2u32.pow(attempt))
    }

    /// La página normalizada declara el límite realmente pedido a MusicKit, no
    /// el que el gateway aceptó: si se pidió 100 y la API solo sirve 25, la
    /// página se describe con 25.
    fn effective_page(page: CatalogPageRequest) -> CatalogPageRequest {
        CatalogPageRequest {
            offset: page.offset,
            limit: page.limit.min(APPLE_MUSIC_MAX_SEARCH_LIMIT),
        }
    }

    /// `GET /catalog/{storefront}/search` con las cabeceras de MusicKit y la
    /// misma política de T02 que el resto de adaptadores.
    async fn fetch_search_page(
        &self,
        entity: &str,
        credentials: &AppleMusicSearchCredentials,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let url = format!(
            "{}/catalog/{}/search",
            self.base_url.trim_end_matches('/'),
            credentials.storefront
        );
        let limit = page.limit.to_string();
        let offset = page.offset.to_string();
        let mut attempt = 0u32;

        // `AppleMusicClient` solo expone `search_track` y devuelve `String` en
        // los fallos; el gateway necesita los tres tipos y la clasificación de
        // estados. Igual que el adaptador Qobuz, este brazo reutiliza la
        // costura y los tipos del servicio sin reescribir su cliente.
        loop {
            GLOBAL_RATE_LIMITER.acquire("apple_music").await;

            let response = self
                .client
                .get(&url)
                .header(
                    "Authorization",
                    format!("Bearer {}", credentials.developer_token),
                )
                .header("media-user-token", &credentials.music_user_token)
                .header("Origin", "https://music.apple.com")
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                )
                .query(&[
                    ("term", query),
                    ("types", entity),
                    ("limit", limit.as_str()),
                    ("offset", offset.as_str()),
                ])
                .send()
                .await;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Apple Music {} transport failure (attempt {}/{}), retrying in {:?}: {}",
                            entity,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Apple Music {} request failed after {} attempts: {}",
                        entity,
                        search_attempts(),
                        error
                    )));
                }
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = penalize_on_rate_limit("apple_music", status, &headers)
                    .await
                    .unwrap_or(DEFAULT_429_PENALTY);
                if attempt + 1 < search_attempts() {
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Apple Music {} rate limited (attempt {}/{}), retry after {:?}",
                        entity,
                        attempt,
                        search_attempts(),
                        retry_after
                    );
                    continue;
                }
                return Err(CatalogSearchError::rate_limited(
                    format!(
                        "Apple Music {} stayed rate limited after {} attempts",
                        entity,
                        search_attempts()
                    ),
                    retry_after,
                ));
            }

            // Auth primero: un 401/403 con el cuerpo ilegible sigue siendo
            // sesión caducada, no un fallo reintentable.
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.forget_credentials().await;
                return Err(CatalogSearchError::auth_expired(format!(
                    "Apple Music {} rejected the account credentials (HTTP {})",
                    entity, status
                )));
            }

            if is_transient_status(status) {
                if attempt + 1 < search_attempts() {
                    let delay = self.retry_delay(attempt);
                    attempt += 1;
                    tracing::warn!(
                        "[catalog_search] Apple Music {} transient status {} (attempt {}/{}), retrying in {:?}",
                        entity,
                        status,
                        attempt + 1,
                        search_attempts(),
                        delay
                    );
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(CatalogSearchError::retryable(format!(
                    "Apple Music {} failed with HTTP {} after {} attempts",
                    entity,
                    status,
                    search_attempts()
                )));
            }

            // Un 200 con el cuerpo truncado es un fallo de transporte: se
            // reintenta en vez de devolver la respuesta a medias.
            let body = match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    if attempt + 1 < search_attempts() {
                        let delay = self.retry_delay(attempt);
                        attempt += 1;
                        tracing::warn!(
                            "[catalog_search] Apple Music {} body read failed (attempt {}/{}), retrying in {:?}: {}",
                            entity,
                            attempt + 1,
                            search_attempts(),
                            delay,
                            error
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    return Err(CatalogSearchError::retryable(format!(
                        "Apple Music {} response body failed after {} attempts: {}",
                        entity,
                        search_attempts(),
                        error
                    )));
                }
            };

            if status.is_success() {
                return Ok(body);
            }

            return Err(CatalogSearchError::permanent(format!(
                "Apple Music {} failed with HTTP {}: {}",
                entity,
                status,
                truncate_for_error(&body)
            )));
        }
    }

    async fn search_page(
        &self,
        entity: &str,
        account_id: Option<i64>,
        query: &str,
        page: CatalogPageRequest,
    ) -> Result<String, CatalogSearchError> {
        let credentials = self.credentials_for(account_id).await?;
        self.fetch_search_page(entity, &credentials, query, page)
            .await
    }
}

impl CatalogSearchProvider for AppleMusicCatalogProvider {
    fn service_name(&self) -> &'static str {
        "apple_music"
    }

    fn supports_stream(&self) -> bool {
        false
    }

    fn supports_download(&self) -> bool {
        false
    }

    fn search_tracks<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move {
            let effective = AppleMusicCatalogProvider::effective_page(page);
            let body = self
                .search_page("songs", account_id, query, effective)
                .await?;
            parse_apple_music_track_page(&body, effective)
        })
    }

    fn search_albums<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let effective = AppleMusicCatalogProvider::effective_page(page);
            let body = self
                .search_page("albums", account_id, query, effective)
                .await?;
            parse_apple_music_album_page(&body, effective)
        })
    }

    fn search_artists<'a>(
        &'a self,
        account_id: Option<i64>,
        query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move {
            let effective = AppleMusicCatalogProvider::effective_page(page);
            let body = self
                .search_page("artists", account_id, query, effective)
                .await?;
            parse_apple_music_artist_page(&body, effective)
        })
    }
}

/// Sobre común de `/catalog/{storefront}/search`. Cada petición pide un solo
/// tipo, pero el parser tolera que falte la colección (sin resultados).
#[derive(Debug, Deserialize, Default)]
struct AppleMusicSearchEnvelope {
    #[serde(default)]
    results: Option<AppleMusicSearchResults>,
}

#[derive(Debug, Deserialize, Default)]
struct AppleMusicSearchResults {
    #[serde(default)]
    songs: Option<AppleMusicSearchContainer<AppleMusicTrack>>,
    #[serde(default)]
    albums: Option<AppleMusicSearchContainer<AppleMusicSearchAlbum>>,
    #[serde(default)]
    artists: Option<AppleMusicSearchContainer<AppleMusicSearchArtist>>,
}

#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct AppleMusicSearchContainer<T> {
    data: Vec<T>,
    #[serde(default)]
    meta: Option<AppleMusicMeta>,
}

#[derive(Debug, Deserialize)]
struct AppleMusicSearchAlbum {
    id: String,
    #[serde(default)]
    attributes: Option<AppleMusicSearchAlbumAttributes>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AppleMusicSearchAlbumAttributes {
    #[serde(default)]
    name: String,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    track_count: Option<i64>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    artwork: Option<AppleMusicSearchArtwork>,
}

#[derive(Debug, Deserialize)]
struct AppleMusicSearchArtist {
    id: String,
    #[serde(default)]
    attributes: Option<AppleMusicSearchArtistAttributes>,
}

#[derive(Debug, Deserialize, Default)]
struct AppleMusicSearchArtistAttributes {
    #[serde(default)]
    name: String,
    #[serde(default)]
    artwork: Option<AppleMusicSearchArtwork>,
}

#[derive(Debug, Deserialize, Default)]
struct AppleMusicSearchArtwork {
    #[serde(default)]
    url: Option<String>,
}

/// Apple publica la portada con marcadores `{w}`/`{h}`; se pide un cuadrado de
/// 300 px para las fichas y se deja la URL original si no trae marcadores.
fn apple_music_artwork_url(artwork: Option<&AppleMusicSearchArtwork>) -> Option<String> {
    let raw = artwork?.url.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(raw.replace("{w}", "300").replace("{h}", "300"))
}

fn parse_apple_music_envelope(
    body: &str,
    entity: &str,
) -> Result<AppleMusicSearchResults, CatalogSearchError> {
    let envelope: AppleMusicSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!(
            "Apple Music {} search payload is invalid: {}",
            entity, error
        ))
    })?;
    Ok(envelope.results.unwrap_or_default())
}

fn apple_music_total(meta: Option<AppleMusicMeta>) -> Option<u64> {
    meta.and_then(|meta| meta.total)
        .map(|total| total.max(0) as u64)
}

fn parse_apple_music_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let results = parse_apple_music_envelope(body, "track")?;
    let (data, meta) = match results.songs {
        Some(container) => (container.data, container.meta),
        None => (Vec::new(), None),
    };

    let items = data
        .into_iter()
        .filter_map(|track| {
            let attrs = track.attributes?;
            Some(CatalogTrack {
                id: track.id,
                title: attrs.name,
                artist: attrs.artist_name,
                album: attrs.album_name,
                isrc: attrs
                    .isrc
                    .map(|isrc| crate::services::track_identity::normalize_isrc(&isrc))
                    .filter(|isrc| !isrc.is_empty()),
                // MusicKit no publica la profundidad ni la frecuencia reales en
                // la búsqueda: se dejan vacías en vez de inventarlas.
                duration_ms: attrs.duration_in_millis.unwrap_or(0).max(0),
                bit_depth: None,
                sample_rate: None,
            })
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: apple_music_total(meta),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_apple_music_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let results = parse_apple_music_envelope(body, "album")?;
    let (data, meta) = match results.albums {
        Some(container) => (container.data, container.meta),
        None => (Vec::new(), None),
    };

    let items = data
        .into_iter()
        .filter_map(|album| {
            let attrs = album.attributes?;
            Some(CatalogAlbum {
                id: album.id,
                title: attrs.name,
                artist: attrs
                    .artist_name
                    .map(|artist| artist.trim().to_string())
                    .filter(|artist| !artist.is_empty()),
                track_count: attrs.track_count.filter(|count| *count >= 0),
                released_at: attrs
                    .release_date
                    .as_deref()
                    .and_then(release_date_timestamp),
                cover_url: apple_music_artwork_url(attrs.artwork.as_ref()),
                upc: None,
                explicit: None,
            })
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: apple_music_total(meta),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_apple_music_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let results = parse_apple_music_envelope(body, "artist")?;
    let (data, meta) = match results.artists {
        Some(container) => (container.data, container.meta),
        None => (Vec::new(), None),
    };

    let items = data
        .into_iter()
        .filter_map(|artist| {
            let attrs = artist.attributes?;
            Some(CatalogArtist {
                id: artist.id,
                name: attrs.name.trim().to_string(),
                image_url: apple_music_artwork_url(attrs.artwork.as_ref()),
                // La búsqueda de artistas de MusicKit no publica el número de
                // álbumes; no se rellena con un contador de otro significado.
                album_count: None,
            })
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: apple_music_total(meta),
        offset: page.offset,
        limit: page.limit,
    })
}

fn qobuz_base_from_env() -> String {
    // Mismo contrato que el helper privado de `services/qobuz.rs`; este módulo
    // solo puede añadir su propio fichero, así que replica las cuatro líneas
    // en vez de tocar aquel.
    std::env::var(QOBUZ_API_BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| QOBUZ_API_BASE.to_string())
}

#[derive(Debug, Deserialize, Default)]
struct QobuzTrackSearchContainer {
    #[serde(default)]
    items: Vec<QobuzTrack>,
    #[serde(default)]
    total: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzTrackSearchEnvelope {
    #[serde(default)]
    tracks: Option<QobuzTrackSearchContainer>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzAlbumSearchItem {
    #[serde(deserialize_with = "deserialize_id")]
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    artist: Option<QobuzArtist>,
    #[serde(default)]
    tracks_count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    released_at: Option<i64>,
    #[serde(default)]
    image: Option<QobuzImage>,
    #[serde(default)]
    upc: Option<String>,
    #[serde(default)]
    parental_warning: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzAlbumSearchContainer {
    #[serde(default)]
    items: Vec<QobuzAlbumSearchItem>,
    #[serde(default)]
    total: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzAlbumSearchEnvelope {
    #[serde(default)]
    albums: Option<QobuzAlbumSearchContainer>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzArtistSearchItem {
    #[serde(deserialize_with = "deserialize_id_i64")]
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    image: Option<QobuzImage>,
    #[serde(default)]
    albums_count: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzArtistSearchContainer {
    #[serde(default)]
    items: Vec<QobuzArtistSearchItem>,
    #[serde(default)]
    total: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzArtistSearchEnvelope {
    #[serde(default)]
    artists: Option<QobuzArtistSearchContainer>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzAlbumGetEnvelope {
    #[serde(default)]
    tracks: Option<QobuzAlbumGetTracks>,
}

#[derive(Debug, Deserialize, Default)]
struct QobuzAlbumGetTracks {
    #[serde(default)]
    items: Vec<QobuzAlbumGetTrack>,
    #[serde(default)]
    total: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct QobuzAlbumGetTrack {
    #[serde(flatten)]
    track: QobuzTrack,
    #[serde(default)]
    parental_warning: Option<bool>,
}

fn parse_qobuz_album_tracks(body: &str) -> Result<AlbumTrackPage, CatalogSearchError> {
    let envelope: QobuzAlbumGetEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Qobuz album payload is invalid: {error}"))
    })?;
    let container = envelope.tracks.unwrap_or_default();
    let tracks = container
        .items
        .into_iter()
        .map(
            |QobuzAlbumGetTrack {
                 track,
                 parental_warning,
             }| {
                let artist = track
                    .performer
                    .as_ref()
                    .and_then(|performer| performer.name.clone())
                    .or_else(|| track.performers.clone())
                    .unwrap_or_default();
                let title =
                    title_with_version(track.title.unwrap_or_default(), track.version.as_deref());
                CatalogAlbumTrack {
                    id: track.id.to_string(),
                    title,
                    artist,
                    isrc: track.isrc,
                    duration_ms: track.duration.saturating_mul(1000),
                    track_number: track.track_number,
                    disc_number: track.media_number,
                    explicit: parental_warning,
                }
            },
        )
        .collect();
    Ok((tracks, container.total))
}

fn parse_track_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogTrack>, CatalogSearchError> {
    let envelope: QobuzTrackSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Qobuz track search payload is invalid: {}", error))
    })?;
    let container = envelope.tracks.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|track| {
            let artist = track
                .performer
                .as_ref()
                .and_then(|performer| performer.name.clone())
                .or_else(|| track.performers.clone())
                .unwrap_or_default();
            let album = track.album.as_ref().and_then(|album| album.title.clone());
            CatalogTrack {
                id: track.id.to_string(),
                title: track.title.unwrap_or_default(),
                artist,
                album,
                isrc: track.isrc,
                duration_ms: track.duration.saturating_mul(1000),
                bit_depth: track.maximum_bit_depth,
                sample_rate: track.maximum_sampling_rate,
            }
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_album_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogAlbum>, CatalogSearchError> {
    let envelope: QobuzAlbumSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Qobuz album search payload is invalid: {}", error))
    })?;
    let container = envelope.albums.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|album| CatalogAlbum {
            id: album.id,
            title: album.title.unwrap_or_default(),
            artist: album.artist.and_then(|artist| artist.name),
            track_count: album.tracks_count,
            released_at: album.released_at,
            cover_url: album.image.and_then(|image| image.large.or(image.small)),
            upc: album.upc.filter(|upc| !upc.trim().is_empty()),
            explicit: album.parental_warning,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn parse_artist_page(
    body: &str,
    page: CatalogPageRequest,
) -> Result<CatalogPage<CatalogArtist>, CatalogSearchError> {
    let envelope: QobuzArtistSearchEnvelope = serde_json::from_str(body).map_err(|error| {
        CatalogSearchError::permanent(format!("Qobuz artist search payload is invalid: {}", error))
    })?;
    let container = envelope.artists.unwrap_or_default();

    let items = container
        .items
        .into_iter()
        .map(|artist| CatalogArtist {
            id: artist.id.to_string(),
            name: artist.name.unwrap_or_default(),
            image_url: artist.image.and_then(|image| image.large.or(image.small)),
            album_count: artist.albums_count,
        })
        .collect();

    Ok(CatalogPage {
        items,
        total: container.total.map(|total| total.max(0) as u64),
        offset: page.offset,
        limit: page.limit,
    })
}

fn truncate_for_error(body: &str) -> String {
    body.chars().take(200).collect()
}

// ============================================================
// Tests
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const TRACKS_FIXTURE: &str = r#"
    {
      "tracks": {
        "total": 57,
        "items": [
          {
            "id": 4001,
            "title": "One More Time",
            "duration": 320,
            "isrc": "GBDUW0000059",
            "maximum_bit_depth": 24,
            "maximum_sampling_rate": 96.0,
            "performer": { "id": 501, "name": "Daft Punk" },
            "album": { "id": "q-alb-1", "title": "Discovery" }
          },
          {
            "id": 4002,
            "title": "Aerodynamic",
            "duration": 212,
            "isrc": "GBDUW0000060",
            "performers": "Daft Punk",
            "maximum_bit_depth": 16,
            "maximum_sampling_rate": 44.1
          }
        ]
      }
    }"#;

    const ALBUMS_FIXTURE: &str = r#"
    {
      "albums": {
        "total": 12,
        "items": [
          {
            "id": "q-alb-1",
            "title": "Discovery",
            "artist": { "id": 501, "name": "Daft Punk" },
            "tracks_count": 14,
            "released_at": 981158400,
            "image": {
              "small": "https://example.invalid/discovery-s.jpg",
              "large": "https://example.invalid/discovery-l.jpg"
            }
          }
        ]
      }
    }"#;

    const ARTISTS_FIXTURE: &str = r#"
    {
      "artists": {
        "total": 3,
        "items": [
          {
            "id": 501,
            "name": "Daft Punk",
            "albums_count": 8,
            "image": {
              "small": "https://example.invalid/daft-s.jpg",
              "large": "https://example.invalid/daft-l.jpg"
            }
          }
        ]
      }
    }"#;

    const SPOTIFY_TRACKS_FIXTURE: &str = r#"
    {
      "tracks": {
        "total": 41,
        "items": [
          {
            "id": "sp-track-1",
            "name": "One More Time",
            "duration_ms": 320000,
            "external_ids": { "isrc": "GB-DUW-00-00059" },
            "artists": [{ "id": "sp-art-1", "name": "Daft Punk" }],
            "album": { "id": "sp-alb-1", "name": "Discovery" }
          },
          {
            "id": "sp-track-2",
            "name": "Aerodynamic",
            "duration_ms": 212000,
            "artists": [{ "id": "sp-art-1", "name": "Daft Punk" }]
          }
        ]
      }
    }"#;

    const SPOTIFY_ALBUMS_FIXTURE: &str = r#"
    {
      "albums": {
        "total": 7,
        "items": [
          {
            "id": "sp-alb-1",
            "name": "Discovery",
            "release_date": "2001-03-12",
            "total_tracks": 14,
            "album_type": "album",
            "artists": [{ "id": "sp-art-1", "name": "Daft Punk" }],
            "images": [
              { "url": "https://example.invalid/discovery-l.jpg", "width": 640, "height": 640 },
              { "url": "https://example.invalid/discovery-s.jpg", "width": 64, "height": 64 }
            ]
          }
        ]
      }
    }"#;

    const SPOTIFY_ARTISTS_FIXTURE: &str = r#"
    {
      "artists": {
        "total": 2,
        "items": [
          {
            "id": "sp-art-1",
            "name": "Daft Punk",
            "images": [
              { "url": "https://example.invalid/daft-l.jpg", "width": 640, "height": 640 }
            ]
          }
        ]
      }
    }"#;

    const TIDAL_TRACKS_FIXTURE: &str = r#"
    {
      "tracks": {
        "totalNumberOfItems": 57,
        "items": [
          {
            "id": 4001,
            "title": "One More Time",
            "duration": 320,
            "isrc": "GB-DUW-00-00059",
            "audioQuality": "LOSSLESS",
            "artist": { "id": 501, "name": "Daft Punk" },
            "album": {
              "id": 3001,
              "title": "Discovery",
              "cover": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
              "releaseDate": "2001-03-12",
              "numberOfTracks": 14
            }
          },
          {
            "id": 4002,
            "title": "Aerodynamic",
            "duration": 212,
            "audioQuality": "HI_RES",
            "album": {
              "id": 3001,
              "title": "Discovery",
              "artist": { "id": 501, "name": "Daft Punk" }
            }
          }
        ]
      }
    }"#;

    const TIDAL_ALBUMS_FIXTURE: &str = r#"
    {
      "albums": {
        "totalNumberOfItems": 12,
        "items": [
          {
            "id": 3001,
            "title": "Discovery",
            "cover": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
            "releaseDate": "2001-03-12",
            "numberOfTracks": 14,
            "artist": { "id": 501, "name": "Daft Punk" }
          }
        ]
      }
    }"#;

    const TIDAL_ARTISTS_FIXTURE: &str = r#"
    {
      "artists": {
        "totalNumberOfItems": 3,
        "items": [
          {
            "id": 501,
            "name": "Daft Punk",
            "picture": "e5f6a7b8-c9d0-1234-5678-90abcdef1234"
          }
        ]
      }
    }"#;

    const DEEZER_TRACKS_FIXTURE: &str = r#"
    {
      "data": [
        {
          "id": 3135556,
          "title": "One More Time",
          "duration": 320,
          "isrc": "GB-DUW-00-00059",
          "artist": { "id": 27, "name": "Daft Punk" },
          "album": { "id": 302127, "title": "Discovery" }
        },
        {
          "id": 3135557,
          "title": "Aerodynamic",
          "duration": 212
        }
      ],
      "total": 57
    }"#;

    const DEEZER_ALBUMS_FIXTURE: &str = r#"
    {
      "data": [
        {
          "id": 302127,
          "title": "Discovery",
          "nb_tracks": 14,
          "release_date": "2001-03-12",
          "cover_medium": "https://example.invalid/discovery-m.jpg",
          "cover_xl": "https://example.invalid/discovery-xl.jpg",
          "artist": { "id": 27, "name": "Daft Punk" }
        }
      ],
      "total": 12
    }"#;

    const DEEZER_ARTISTS_FIXTURE: &str = r#"
    {
      "data": [
        {
          "id": 27,
          "name": "Daft Punk",
          "nb_album": 8,
          "picture_medium": "https://example.invalid/daft-m.jpg",
          "picture_xl": "https://example.invalid/daft-xl.jpg"
        }
      ],
      "total": 3
    }"#;

    const SOUNDCLOUD_TRACKS_FIXTURE: &str = r#"
    {
      "collection": [
        {
          "id": 4001,
          "title": "One More Time",
          "duration": 320000,
          "user": { "id": 501, "username": "daftpunk" },
          "publisher_metadata": {
            "artist": "Daft Punk",
            "album_title": "Discovery",
            "isrc": "GB-DUW-00-00059",
            "label_name": "Virgin",
            "year": 2001
          },
          "artwork_url": "https://i1.sndcdn.com/artworks-discovery-t500x500.jpg"
        },
        {
          "id": 4002,
          "title": "Aerodynamic (Remix)",
          "duration": 212000,
          "user": { "id": 502, "username": "remixer" }
        }
      ],
      "total_results": 57
    }"#;

    const SOUNDCLOUD_ALBUMS_FIXTURE: &str = r#"
    {
      "collection": [
        {
          "id": 3001,
          "title": "Discovery",
          "track_count": 14,
          "release_date": "2001-03-12T00:00:00Z",
          "artwork_url": "https://i1.sndcdn.com/artworks-discovery-t500x500.jpg",
          "user": { "id": 501, "username": "Daft Punk" }
        }
      ],
      "total_results": 12
    }"#;

    const SOUNDCLOUD_USERS_FIXTURE: &str = r#"
    {
      "collection": [
        {
          "id": 501,
          "username": "Daft Punk",
          "avatar_url": "https://i1.sndcdn.com/avatars-daftpunk-t500x500.jpg"
        }
      ],
      "total_results": 3
    }"#;

    const APPLE_MUSIC_TRACKS_FIXTURE: &str = r#"
    {
      "results": {
        "songs": {
          "href": "/v1/catalog/us/search?term=daft&types=songs",
          "data": [
            {
              "id": "1440857781",
              "type": "songs",
              "attributes": {
                "name": "One More Time",
                "artistName": "Daft Punk",
                "albumName": "Discovery",
                "durationInMillis": 320000,
                "isrc": "GBDUW0000059",
                "playParams": { "id": "1440857781", "kind": "song" }
              }
            },
            {
              "id": "1440857782",
              "type": "songs",
              "attributes": {
                "name": "Aerodynamic",
                "artistName": "Daft Punk",
                "albumName": "Discovery",
                "durationInMillis": 212000
              }
            }
          ]
        }
      }
    }"#;

    const APPLE_MUSIC_ALBUMS_FIXTURE: &str = r#"
    {
      "results": {
        "albums": {
          "href": "/v1/catalog/us/search?term=daft&types=albums",
          "data": [
            {
              "id": "1440857780",
              "type": "albums",
              "attributes": {
                "name": "Discovery",
                "artistName": "Daft Punk",
                "trackCount": 14,
                "releaseDate": "2001-03-12",
                "upc": "724384960625",
                "artwork": {
                  "width": 3000,
                  "height": 3000,
                  "url": "https://is1-ssl.mzstatic.com/image/thumb/Music124/v4/abc/def/{w}x{h}bb.jpg"
                }
              }
            }
          ]
        }
      }
    }"#;

    const APPLE_MUSIC_ARTISTS_FIXTURE: &str = r#"
    {
      "results": {
        "artists": {
          "href": "/v1/catalog/us/search?term=daft&types=artists",
          "data": [
            {
              "id": "938278290",
              "type": "artists",
              "attributes": {
                "name": "Daft Punk",
                "genreNames": ["Electronic"],
                "artwork": {
                  "width": 1080,
                  "height": 1080,
                  "url": "https://is1-ssl.mzstatic.com/image/thumb/Music124/v4/xyz/{w}x{h}bb.jpg"
                }
              }
            }
          ]
        }
      }
    }"#;

    type Seen = Arc<Mutex<Vec<String>>>;
    type Responder = Arc<dyn Fn(&str) -> (u16, &'static str) + Send + Sync>;

    struct MockServer {
        base: String,
        seen: Seen,
        authorizations: Seen,
        media_user_tokens: Seen,
    }

    impl MockServer {
        fn targets(&self) -> Vec<String> {
            self.seen.lock().expect("mock recorder").clone()
        }

        fn authorizations(&self) -> Vec<String> {
            self.authorizations
                .lock()
                .expect("mock authorization recorder")
                .clone()
        }

        fn media_user_tokens(&self) -> Vec<String> {
            self.media_user_tokens
                .lock()
                .expect("mock media-user-token recorder")
                .clone()
        }
    }

    async fn serve_one(
        mut socket: tokio::net::TcpStream,
        responder: Responder,
        seen: Seen,
        authorizations: Seen,
        media_user_tokens: Seen,
    ) {
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap_or(0);
        let raw = String::from_utf8_lossy(&buf[..n]).to_string();
        let request_line = raw.lines().next().unwrap_or("");
        let target = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .to_string();
        seen.lock().expect("mock recorder").push(target.clone());
        let authorization = raw
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
            .and_then(|line| line.split_once(':'))
            .map(|(_, value)| value.trim().to_string())
            .unwrap_or_default();
        authorizations
            .lock()
            .expect("mock authorization recorder")
            .push(authorization);
        let media_user_token = raw
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("media-user-token:"))
            .and_then(|line| line.split_once(':'))
            .map(|(_, value)| value.trim().to_string())
            .unwrap_or_default();
        media_user_tokens
            .lock()
            .expect("mock media-user-token recorder")
            .push(media_user_token);

        let (status, body) = responder(&target);
        let retry_after = if status == 429 {
            "Retry-After: 0\r\n"
        } else {
            ""
        };
        let response = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
            status,
            if (200..300).contains(&status) { "OK" } else { "Error" },
            body.len(),
            retry_after,
            body
        );
        let _ = socket.write_all(response.as_bytes()).await;
        let _ = socket.flush().await;
    }

    async fn spawn_mock(responder: Responder) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let addr = listener.local_addr().expect("mock address");
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let authorizations: Seen = Arc::new(Mutex::new(Vec::new()));
        let media_user_tokens: Seen = Arc::new(Mutex::new(Vec::new()));
        let seen_for_accept = seen.clone();
        let authorizations_for_accept = authorizations.clone();
        let media_user_tokens_for_accept = media_user_tokens.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let responder = responder.clone();
                let seen = seen_for_accept.clone();
                let authorizations = authorizations_for_accept.clone();
                let media_user_tokens = media_user_tokens_for_accept.clone();
                tokio::spawn(serve_one(
                    socket,
                    responder,
                    seen,
                    authorizations,
                    media_user_tokens,
                ));
            }
        });
        MockServer {
            base: format!("http://{}", addr),
            seen,
            authorizations,
            media_user_tokens,
        }
    }

    fn fixed_token_provider(base: String) -> QobuzCatalogProvider {
        struct FixedToken(String);

        impl QobuzAccountTokenSource for FixedToken {
            fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
                Box::pin(async move {
                    assert_eq!(account_id, 7, "fixture account");
                    Ok(self.0.clone())
                })
            }
        }

        QobuzCatalogProvider {
            client: QobuzCatalogProvider::build_client(),
            base_url: base,
            app_id: "test-app".to_string(),
            tokens: Arc::new(FixedToken("fixed-token".to_string())),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn fixed_spotify_provider(base: String) -> SpotifyCatalogProvider {
        struct FixedToken(String);

        impl SpotifyAccountTokenSource for FixedToken {
            fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
                Box::pin(async move {
                    assert_eq!(account_id, 7, "fixture account");
                    Ok(self.0.clone())
                })
            }
        }

        SpotifyCatalogProvider {
            client: SpotifyCatalogProvider::build_client(),
            base_url: base,
            tokens: Arc::new(FixedToken("fixed-token".to_string())),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn fixed_tidal_provider(base: String) -> TidalCatalogProvider {
        struct FixedCredentials(TidalSearchCredentials);

        impl TidalAccountTokenSource for FixedCredentials {
            fn credentials_for_account<'a>(
                &'a self,
                account_id: i64,
            ) -> CatalogSearchFuture<'a, TidalSearchCredentials> {
                Box::pin(async move {
                    assert_eq!(account_id, 7, "fixture account");
                    Ok(self.0.clone())
                })
            }
        }

        TidalCatalogProvider {
            client: TidalCatalogProvider::build_client(),
            base_url: base,
            tokens: Arc::new(FixedCredentials(TidalSearchCredentials {
                access_token: "fixed-token".to_string(),
                country_code: "MX".to_string(),
            })),
            cached_credentials: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn fixed_deezer_provider(base: String) -> DeezerCatalogProvider {
        DeezerCatalogProvider {
            client: DeezerCatalogProvider::build_client(),
            base_url: base,
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn fixed_soundcloud_provider(base: String) -> SoundCloudCatalogProvider {
        struct FixedToken(String);

        impl SoundCloudAccountTokenSource for FixedToken {
            fn token_for_account<'a>(&'a self, account_id: i64) -> CatalogSearchFuture<'a, String> {
                Box::pin(async move {
                    assert_eq!(account_id, 7, "fixture account");
                    Ok(self.0.clone())
                })
            }
        }

        SoundCloudCatalogProvider {
            client: SoundCloudCatalogProvider::build_client(),
            base_url: base,
            tokens: Arc::new(FixedToken("fixed-token".to_string())),
            cached_token: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn fixed_apple_music_provider(base: String) -> AppleMusicCatalogProvider {
        struct FixedCredentials(AppleMusicSearchCredentials);

        impl AppleMusicAccountCredentialsSource for FixedCredentials {
            fn credentials_for_account<'a>(
                &'a self,
                account_id: i64,
            ) -> CatalogSearchFuture<'a, AppleMusicSearchCredentials> {
                Box::pin(async move {
                    assert_eq!(account_id, 7, "fixture account");
                    Ok(self.0.clone())
                })
            }
        }

        AppleMusicCatalogProvider {
            client: AppleMusicCatalogProvider::build_client(),
            // Producción usa `https://amp-api.music.apple.com/v1`; el mock
            // reproduce la misma forma para que el path sea el real.
            base_url: format!("{}/v1", base.trim_end_matches('/')),
            credentials: Arc::new(FixedCredentials(AppleMusicSearchCredentials {
                developer_token: "fixed-dev-token".to_string(),
                music_user_token: "fixed-user-token".to_string(),
                storefront: "us".to_string(),
            })),
            cached_credentials: tokio::sync::Mutex::new(None),
            retry_base_delay: Duration::from_millis(1),
        }
    }

    fn page() -> CatalogPageRequest {
        CatalogPageRequest::new(20, 10)
    }

    #[tokio::test]
    async fn qobuz_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| match target {
            t if t.starts_with("/track/search") => (200, TRACKS_FIXTURE),
            t if t.starts_with("/album/search") => (200, ALBUMS_FIXTURE),
            t if t.starts_with("/artist/search") => (200, ARTISTS_FIXTURE),
            _ => (404, "{}"),
        }))
        .await;
        let provider = fixed_token_provider(mock.base.clone());

        let tracks = provider
            .search_tracks(Some(7), "daftpunk", page())
            .await
            .expect("track page");
        assert_eq!(tracks.total, Some(57));
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "4001");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(tracks.items[0].bit_depth, Some(24));
        // `performers` es el fallback cuando no hay objeto `performer`.
        assert_eq!(tracks.items[1].artist, "Daft Punk");
        assert_eq!(tracks.items[1].album, None);

        let albums = provider
            .search_albums(Some(7), "daftpunk", page())
            .await
            .expect("album page");
        assert_eq!(albums.total, Some(12));
        assert_eq!(albums.items[0].id, "q-alb-1");
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://example.invalid/discovery-l.jpg")
        );

        let artists = provider
            .search_artists(Some(7), "daftpunk", page())
            .await
            .expect("artist page");
        assert_eq!(artists.total, Some(3));
        assert_eq!(artists.items[0].name, "Daft Punk");
        assert_eq!(artists.items[0].album_count, Some(8));

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.starts_with("/track/search")));
        assert!(targets.iter().any(|t| t.starts_with("/album/search")));
        assert!(targets.iter().any(|t| t.starts_with("/artist/search")));
        for target in targets {
            assert!(target.contains("query=daftpunk"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
        }
    }

    #[tokio::test]
    async fn maps_401_to_auth_expired_without_retrying() {
        let mock = spawn_mock(Arc::new(|_| (401, r#"{"error":"unauthorized"}"#))).await;
        let provider = fixed_token_provider(mock.base.clone());

        let error = provider
            .search_tracks(Some(7), "daftpunk", page())
            .await
            .expect_err("401 must fail");
        assert_eq!(error.kind, CatalogSearchErrorKind::AuthExpired);
        assert_eq!(mock.targets().len(), 1, "401 must not be retried");
    }

    #[tokio::test]
    async fn persistent_429_surfaces_rate_limited_after_three_attempts() {
        let mock = spawn_mock(Arc::new(|_| (429, r#"{"error":"rate limited"}"#))).await;
        let provider = fixed_token_provider(mock.base.clone());

        let error = provider
            .search_tracks(Some(7), "daftpunk", page())
            .await
            .expect_err("persistent 429 must fail");
        assert_eq!(error.kind, CatalogSearchErrorKind::RateLimited);
        assert_eq!(error.retry_after_sec, Some(0));
        assert_eq!(mock.targets().len(), MAX_SEARCH_ATTEMPTS as usize);
    }

    #[tokio::test]
    async fn retries_transient_5xx_then_succeeds() {
        let calls = Arc::new(AtomicUsize::new(0));
        let responder_calls = calls.clone();
        let mock = spawn_mock(Arc::new(move |_| {
            let call = responder_calls.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                (503, r#"{"error":"busy"}"#)
            } else {
                (200, ALBUMS_FIXTURE)
            }
        }))
        .await;
        let provider = fixed_token_provider(mock.base.clone());

        let page_result = provider
            .search_albums(Some(7), "daftpunk", page())
            .await
            .expect("503 then 200");
        assert_eq!(page_result.total, Some(12));
        assert_eq!(mock.targets().len(), 2);
    }

    #[tokio::test]
    async fn spotify_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| {
            if target.contains("type=track") {
                (200, SPOTIFY_TRACKS_FIXTURE)
            } else if target.contains("type=album") {
                (200, SPOTIFY_ALBUMS_FIXTURE)
            } else if target.contains("type=artist") {
                (200, SPOTIFY_ARTISTS_FIXTURE)
            } else {
                (404, "{}")
            }
        }))
        .await;
        let provider = fixed_spotify_provider(mock.base.clone());

        assert!(
            !provider.supports_stream(),
            "Spotify es catálogo puro: no hay stream que reproducir"
        );

        let tracks = provider
            .search_tracks(Some(7), "daft punk", page())
            .await
            .expect("spotify track page");
        assert_eq!(tracks.total, Some(41));
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "sp-track-1");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(tracks.items[0].isrc.as_deref(), Some("GBDUW0000059"));
        // Spotify no publica calidad física; el adaptador no la inventa.
        assert_eq!(tracks.items[0].bit_depth, None);
        assert_eq!(tracks.items[0].sample_rate, None);
        assert_eq!(tracks.items[1].album, None);

        let albums = provider
            .search_albums(Some(7), "daft punk", page())
            .await
            .expect("spotify album page");
        assert_eq!(albums.total, Some(7));
        assert_eq!(albums.items[0].id, "sp-alb-1");
        assert_eq!(albums.items[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://example.invalid/discovery-l.jpg")
        );
        assert_eq!(albums.items[0].released_at, Some(984_355_200));

        let artists = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect("spotify artist page");
        assert_eq!(artists.total, Some(2));
        assert_eq!(artists.items[0].name, "Daft Punk");
        assert_eq!(
            artists.items[0].image_url.as_deref(),
            Some("https://example.invalid/daft-l.jpg")
        );
        // El buscador no publica el número de álbumes.
        assert_eq!(artists.items[0].album_count, None);

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        for target in targets {
            assert!(target.starts_with("/search?"), "target: {target}");
            assert!(target.contains("q=daft"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
        }
    }

    #[tokio::test]
    async fn album_tracks_follow_the_pages_past_one_hundred() {
        fn page(from: usize, to: usize, total: usize) -> String {
            let items: Vec<String> = (from..to)
                .map(|n| {
                    let version = if n == 0 { r#","version":"Live""# } else { "" };
                    format!(r#"{{"id":{n},"title":"T{n}","duration":200{version}}}"#)
                })
                .collect();
            format!(
                r#"{{"items":[{}],"totalNumberOfItems":{total}}}"#,
                items.join(",")
            )
        }
        static FIRST: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| page(0, 100, 130));
        static SECOND: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| page(100, 130, 130));
        let mock = spawn_mock(Arc::new(|target| {
            if target.contains("offset=100") {
                (200, SECOND.as_str())
            } else {
                (200, FIRST.as_str())
            }
        }))
        .await;
        let tracks = fixed_tidal_provider(mock.base.clone())
            .album_tracks(Some(7), "9")
            .await
            .expect("tidal album tracks");
        assert_eq!(tracks.len(), 130);
        assert_eq!(tracks[0].title, "T0 (Live)");
        assert_eq!(tracks[129].id, "129");
        assert_eq!(mock.targets().len(), 2);

        static QOBUZ_FIRST: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| format!(r#"{{"tracks":{}}}"#, qobuz_items(0, 50, 120)));
        static QOBUZ_REST: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| format!(r#"{{"tracks":{}}}"#, qobuz_items(50, 120, 120)));
        fn qobuz_items(from: usize, to: usize, total: usize) -> String {
            let items: Vec<String> = (from..to)
                .map(|n| format!(r#"{{"id":{n},"title":"T{n}","duration":200}}"#))
                .collect();
            format!(r#"{{"items":[{}],"total":{total}}}"#, items.join(","))
        }
        let mock = spawn_mock(Arc::new(|target| {
            if target.contains("offset=50") {
                (200, QOBUZ_REST.as_str())
            } else {
                (200, QOBUZ_FIRST.as_str())
            }
        }))
        .await;
        let tracks = fixed_token_provider(mock.base.clone())
            .album_tracks(Some(7), "q")
            .await
            .expect("qobuz album tracks");
        assert_eq!(tracks.len(), 120);
        assert_eq!(mock.targets().len(), 2);
    }

    #[test]
    fn a_version_already_in_the_title_is_not_repeated() {
        assert_eq!(
            title_with_version("Song (Live)".into(), Some("Live")),
            "Song (Live)"
        );
        assert_eq!(title_with_version("Song".into(), Some(" ")), "Song");
        for title in ["Song [LIVE]", "Song - Live"] {
            assert_eq!(title_with_version(title.into(), Some("Live")), title);
        }
        assert_eq!(
            title_with_version("Alive".into(), Some("Live")),
            "Alive (Live)"
        );
        assert_eq!(
            title_with_version("Live and Let Die".into(), Some("Live")),
            "Live and Let Die (Live)"
        );
    }

    #[tokio::test]
    async fn tidal_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| {
            if target.starts_with("/search/tracks") {
                (200, TIDAL_TRACKS_FIXTURE)
            } else if target.starts_with("/search/albums") {
                (200, TIDAL_ALBUMS_FIXTURE)
            } else if target.starts_with("/search/artists") {
                (200, TIDAL_ARTISTS_FIXTURE)
            } else {
                (404, "{}")
            }
        }))
        .await;
        let provider = fixed_tidal_provider(mock.base.clone());

        assert!(
            provider.supports_stream(),
            "Tidal entrega stream: sus resultados se pueden reproducir y encolar"
        );

        let tracks = provider
            .search_tracks(Some(7), "daft punk", page())
            .await
            .expect("tidal track page");
        assert_eq!(tracks.total, Some(57));
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "4001");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(
            tracks.items[0].isrc.as_deref(),
            Some("GBDUW0000059"),
            "el ISRC se normaliza como en el resto del catálogo"
        );
        assert_eq!(tracks.items[0].bit_depth, Some(16));
        assert_eq!(tracks.items[0].sample_rate, Some(44_100.0));
        // Sin `artist` de pista, el artista del álbum es el fallback honesto.
        assert_eq!(tracks.items[1].artist, "Daft Punk");
        assert_eq!(tracks.items[1].bit_depth, Some(24));
        assert_eq!(tracks.items[1].sample_rate, Some(96_000.0));

        let albums = provider
            .search_albums(Some(7), "daft punk", page())
            .await
            .expect("tidal album page");
        assert_eq!(albums.total, Some(12));
        assert_eq!(albums.items[0].id, "3001");
        assert_eq!(albums.items[0].title, "Discovery");
        assert_eq!(albums.items[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(albums.items[0].released_at, Some(984_355_200));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://resources.tidal.com/images/a1b2c3d4/e5f6/7890/abcd/ef1234567890/640x640.jpg")
        );

        let artists = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect("tidal artist page");
        assert_eq!(artists.total, Some(3));
        assert_eq!(artists.items[0].id, "501");
        assert_eq!(artists.items[0].name, "Daft Punk");
        assert_eq!(
            artists.items[0].image_url.as_deref(),
            Some("https://resources.tidal.com/images/e5f6a7b8/c9d0/1234/5678/90abcdef1234/640x640.jpg")
        );
        // El buscador no publica el número de álbumes.
        assert_eq!(artists.items[0].album_count, None);

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.starts_with("/search/tracks")));
        assert!(targets.iter().any(|t| t.starts_with("/search/albums")));
        assert!(targets.iter().any(|t| t.starts_with("/search/artists")));
        for target in targets {
            assert!(target.contains("query=daft"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
            assert!(target.contains("countryCode=MX"), "target: {target}");
        }
    }

    #[tokio::test]
    async fn deezer_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| {
            if target.starts_with("/search/track") {
                (200, DEEZER_TRACKS_FIXTURE)
            } else if target.starts_with("/search/album") {
                (200, DEEZER_ALBUMS_FIXTURE)
            } else if target.starts_with("/search/artist") {
                (200, DEEZER_ARTISTS_FIXTURE)
            } else {
                (404, "{}")
            }
        }))
        .await;
        let provider = fixed_deezer_provider(mock.base.clone());

        assert!(
            !provider.supports_stream(),
            "Deezer no entrega stream en esta beta"
        );
        assert!(
            !provider.supports_download(),
            "Deezer no tiene motor nativo de descarga todavía"
        );

        let tracks = provider
            .search_tracks(Some(7), "daft punk", page())
            .await
            .expect("deezer track page");
        assert_eq!(tracks.total, Some(57));
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "3135556");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(
            tracks.items[0].isrc.as_deref(),
            Some("GBDUW0000059"),
            "el ISRC se normaliza como en el resto del catálogo"
        );
        // La API pública no publica calidad física por pista: no se inventa.
        assert_eq!(tracks.items[0].bit_depth, None);
        assert_eq!(tracks.items[0].sample_rate, None);
        // Sin artista/álbum, los campos quedan vacíos en vez de inventados.
        assert_eq!(tracks.items[1].artist, "");
        assert_eq!(tracks.items[1].album, None);

        let albums = provider
            .search_albums(Some(7), "daft punk", page())
            .await
            .expect("deezer album page");
        assert_eq!(albums.total, Some(12));
        assert_eq!(albums.items[0].id, "302127");
        assert_eq!(albums.items[0].title, "Discovery");
        assert_eq!(albums.items[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(albums.items[0].released_at, Some(984_355_200));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://example.invalid/discovery-xl.jpg")
        );

        let artists = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect("deezer artist page");
        assert_eq!(artists.total, Some(3));
        assert_eq!(artists.items[0].id, "27");
        assert_eq!(artists.items[0].name, "Daft Punk");
        assert_eq!(artists.items[0].album_count, Some(8));
        assert_eq!(
            artists.items[0].image_url.as_deref(),
            Some("https://example.invalid/daft-xl.jpg")
        );

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.starts_with("/search/track")));
        assert!(targets.iter().any(|t| t.starts_with("/search/album")));
        assert!(targets.iter().any(|t| t.starts_with("/search/artist")));
        for target in targets {
            assert!(target.contains("q=daft"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
        }
    }

    #[tokio::test]
    async fn deezer_quota_error_is_rate_limited_instead_of_empty_results() {
        let mock = spawn_mock(Arc::new(|_| {
            (
                200,
                r#"{"error":{"type":"Exception","message":"Quota limit exceeded","code":4}}"#,
            )
        }))
        .await;
        let provider = fixed_deezer_provider(mock.base.clone());

        let error = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect_err("quota error must fail");
        assert_eq!(error.kind, CatalogSearchErrorKind::RateLimited);
        assert_eq!(error.retry_after_sec, Some(5));
    }

    #[tokio::test]
    async fn soundcloud_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| {
            if target.starts_with("/search/tracks") {
                (200, SOUNDCLOUD_TRACKS_FIXTURE)
            } else if target.starts_with("/search/albums") {
                (200, SOUNDCLOUD_ALBUMS_FIXTURE)
            } else if target.starts_with("/search/users") {
                (200, SOUNDCLOUD_USERS_FIXTURE)
            } else {
                (404, "{}")
            }
        }))
        .await;
        let provider = fixed_soundcloud_provider(mock.base.clone());

        assert!(
            !provider.supports_stream(),
            "SoundCloud todavía no tiene motor nativo de stream (D12)"
        );
        assert!(
            provider.supports_download(),
            "SoundCloud tiene adaptador nativo de descarga (D12)"
        );

        let tracks = provider
            .search_tracks(Some(7), "daft punk", page())
            .await
            .expect("soundcloud track page");
        assert_eq!(tracks.total, Some(57));
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "4001");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(
            tracks.items[0].isrc.as_deref(),
            Some("GBDUW0000059"),
            "el ISRC del sello se normaliza como en el resto del catálogo"
        );
        assert_eq!(tracks.items[0].bit_depth, None);
        assert_eq!(tracks.items[0].sample_rate, None);
        // Sin publisher_metadata, la atribución cae a la cuenta que subió el
        // audio y no se inventa álbum ni ISRC.
        assert_eq!(tracks.items[1].artist, "remixer");
        assert_eq!(tracks.items[1].album, None);
        assert_eq!(tracks.items[1].isrc, None);

        let albums = provider
            .search_albums(Some(7), "daft punk", page())
            .await
            .expect("soundcloud album page");
        assert_eq!(albums.total, Some(12));
        assert_eq!(albums.items[0].id, "3001");
        assert_eq!(albums.items[0].title, "Discovery");
        assert_eq!(albums.items[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(albums.items[0].released_at, Some(984_355_200));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://i1.sndcdn.com/artworks-discovery-large.jpg")
        );

        let artists = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect("soundcloud artist page");
        assert_eq!(artists.total, Some(3));
        assert_eq!(artists.items[0].id, "501");
        assert_eq!(artists.items[0].name, "Daft Punk");
        // SoundCloud publica playlists por cuenta, no un número de álbumes.
        assert_eq!(artists.items[0].album_count, None);
        assert_eq!(
            artists.items[0].image_url.as_deref(),
            Some("https://i1.sndcdn.com/avatars-daftpunk-large.jpg")
        );

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.starts_with("/search/tracks")));
        assert!(targets.iter().any(|t| t.starts_with("/search/albums")));
        assert!(targets.iter().any(|t| t.starts_with("/search/users")));
        for target in targets {
            assert!(target.contains("q=daft"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
        }

        let authorizations = mock.authorizations();
        assert_eq!(authorizations.len(), 3);
        assert!(
            authorizations
                .iter()
                .all(|value| value == "OAuth fixed-token"),
            "cada búsqueda usa el token OAuth de la cuenta: {authorizations:?}"
        );
    }

    #[tokio::test]
    async fn apple_music_parses_the_three_kinds_and_forwards_pagination() {
        let mock = spawn_mock(Arc::new(|target| {
            if !target.starts_with("/v1/catalog/us/search?") {
                return (404, "{}");
            }
            if target.contains("types=songs") {
                (200, APPLE_MUSIC_TRACKS_FIXTURE)
            } else if target.contains("types=albums") {
                (200, APPLE_MUSIC_ALBUMS_FIXTURE)
            } else if target.contains("types=artists") {
                (200, APPLE_MUSIC_ARTISTS_FIXTURE)
            } else {
                (404, "{}")
            }
        }))
        .await;
        let provider = fixed_apple_music_provider(mock.base.clone());

        assert!(
            !provider.supports_stream(),
            "Apple Music no entrega stream al motor nativo"
        );
        assert!(
            !provider.supports_download(),
            "Apple Music no es destino de descarga en esta beta (ADR-0009)"
        );

        let tracks = provider
            .search_tracks(Some(7), "daft punk", page())
            .await
            .expect("apple music track page");
        assert_eq!(
            tracks.total, None,
            "MusicKit no publica un total por tipo en la búsqueda"
        );
        assert_eq!(tracks.offset, 20);
        assert_eq!(tracks.limit, 10);
        assert_eq!(tracks.items.len(), 2);
        assert_eq!(tracks.items[0].id, "1440857781");
        assert_eq!(tracks.items[0].title, "One More Time");
        assert_eq!(tracks.items[0].artist, "Daft Punk");
        assert_eq!(tracks.items[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks.items[0].duration_ms, 320_000);
        assert_eq!(tracks.items[0].isrc.as_deref(), Some("GBDUW0000059"));
        assert_eq!(tracks.items[0].bit_depth, None);
        assert_eq!(tracks.items[0].sample_rate, None);
        assert_eq!(tracks.items[1].isrc, None);

        let albums = provider
            .search_albums(Some(7), "daft punk", page())
            .await
            .expect("apple music album page");
        assert_eq!(albums.total, None);
        assert_eq!(albums.items[0].id, "1440857780");
        assert_eq!(albums.items[0].title, "Discovery");
        assert_eq!(albums.items[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(albums.items[0].track_count, Some(14));
        assert_eq!(albums.items[0].released_at, Some(984_355_200));
        assert_eq!(
            albums.items[0].cover_url.as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/Music124/v4/abc/def/300x300bb.jpg")
        );

        let artists = provider
            .search_artists(Some(7), "daft punk", page())
            .await
            .expect("apple music artist page");
        assert_eq!(artists.total, None);
        assert_eq!(artists.items[0].id, "938278290");
        assert_eq!(artists.items[0].name, "Daft Punk");
        assert_eq!(artists.items[0].album_count, None);
        assert_eq!(
            artists.items[0].image_url.as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/Music124/v4/xyz/300x300bb.jpg")
        );

        let targets = mock.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.contains("types=songs")));
        assert!(targets.iter().any(|t| t.contains("types=albums")));
        assert!(targets.iter().any(|t| t.contains("types=artists")));
        for target in targets {
            assert!(
                target.starts_with("/v1/catalog/us/search?"),
                "target: {target}"
            );
            assert!(target.contains("term=daft"), "target: {target}");
            assert!(target.contains("limit=10"), "target: {target}");
            assert!(target.contains("offset=20"), "target: {target}");
        }

        let authorizations = mock.authorizations();
        assert_eq!(authorizations.len(), 3);
        assert!(
            authorizations
                .iter()
                .all(|value| value == "Bearer fixed-dev-token"),
            "cada búsqueda usa el developer token de la cuenta: {authorizations:?}"
        );
        let media_user_tokens = mock.media_user_tokens();
        assert_eq!(media_user_tokens.len(), 3);
        assert!(
            media_user_tokens
                .iter()
                .all(|value| value == "fixed-user-token"),
            "cada búsqueda usa el music-user-token de la cuenta: {media_user_tokens:?}"
        );
    }

    #[tokio::test]
    async fn production_gateway_registers_every_provider_with_its_capabilities() {
        // `new` solo construye clientes y adaptadores; no consulta la base ni
        // abre red, así que un pool sin migraciones basta para el contrato.
        let db = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory pool");
        let gateway = CatalogSearchGateway::new(db);

        let providers: Vec<&str> = gateway.providers.keys().map(String::as_str).collect();
        assert_eq!(
            providers,
            vec![
                "apple_music",
                "deezer",
                "qobuz",
                "soundcloud",
                "spotify",
                "tidal"
            ]
        );
        assert!(
            gateway
                .providers
                .get("tidal")
                .is_some_and(|provider| provider.supports_stream()),
            "Tidal debe conservar la reproducción por entrada efímera"
        );
        assert!(
            gateway.providers.get("deezer").is_some_and(
                |provider| !provider.supports_stream() && !provider.supports_download()
            ),
            "Deezer solo cataloga: ni stream ni descarga"
        );
        assert!(
            gateway.providers.get("soundcloud").is_some_and(
                |provider| !provider.supports_stream() && provider.supports_download()
            ),
            "SoundCloud descarga (D12) pero no tiene motor de stream"
        );
        assert!(
            gateway
                .providers
                .get("apple_music")
                .is_some_and(
                    |provider| !provider.supports_stream() && !provider.supports_download()
                ),
            "Apple Music solo cataloga: sin stream ni adaptador de descarga (ADR-0009)"
        );
    }

    #[tokio::test]
    async fn missing_account_fails_before_opening_network() {
        let provider = fixed_token_provider("http://127.0.0.1:9".to_string());

        let error = provider
            .search_tracks(None, "daftpunk", page())
            .await
            .expect_err("no account must fail");
        assert_eq!(error.kind, CatalogSearchErrorKind::NoAccount);
    }
}
