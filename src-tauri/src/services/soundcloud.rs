//! SoundCloud service - Authentication and library import
//!
//! Handles SoundCloud API access and importing favorites.
//!
//! Contrato de sincronización (ADR-0006, #412): SoundCloud publica el total de
//! likes en el objeto de usuario (`likes_count`), no en la colección, y limita
//! el endpoint de likes a ~500 peticiones cada 24 h. El recorrido se planifica
//! con ese total ([`SoundCloudLikesPlan`]) y cada página de likes consume un
//! hueco de [`SoundCloudLikesQuota`]; no hay llamadas de contención por pista.

use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::sync::source::SourceErrorKind;

const SOUNDCLOUD_API_V2: &str = "https://api-v2.soundcloud.com";

/// Ítems por página del endpoint de likes (`/users/{id}/likes?limit=…`).
pub const SOUNDCLOUD_LIKES_PAGE_SIZE: u64 = 100;

/// Peticiones al endpoint de likes que admite SoundCloud en una ventana
/// (ADR-0006, «Límites»: ~500 peticiones/24 h).
pub const SOUNDCLOUD_LIKES_DAILY_QUOTA: u32 = 500;

/// Ventana móvil de [`SOUNDCLOUD_LIKES_DAILY_QUOTA`].
pub const SOUNDCLOUD_LIKES_QUOTA_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// Intentos por petición GET cuando SoundCloud responde 429 (T02, como Deezer).
const MAX_429_ATTEMPTS: u32 = 3;

/// Prefijo de los errores de cuota agotada: el clasificador lo reconoce y el
/// brazo lo reporta como hueco reintentable, no como sesión rechazada.
const LIKES_QUOTA_EXHAUSTED: &str = "SoundCloud likes quota exhausted";

/// Cuota de peticiones al endpoint de likes, en ventana móvil.
///
/// La cuota es de la aplicación, no de la cuenta: todas las cuentas de
/// SoundCloud comparten la instancia global ([`SoundCloudLikesQuota::shared`]),
/// igual que comparten el limitador por servicio. Vive en memoria: un reinicio
/// de la app la vacía, y por eso el plan nunca gasta más páginas de las que
/// `likes_count` justifica.
#[derive(Debug)]
pub struct SoundCloudLikesQuota {
    limit: u32,
    window: Duration,
    used: Mutex<VecDeque<Instant>>,
}

static SHARED_LIKES_QUOTA: LazyLock<Arc<SoundCloudLikesQuota>> = LazyLock::new(|| {
    Arc::new(SoundCloudLikesQuota::new(
        SOUNDCLOUD_LIKES_DAILY_QUOTA,
        SOUNDCLOUD_LIKES_QUOTA_WINDOW,
    ))
});

impl SoundCloudLikesQuota {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            used: Mutex::new(VecDeque::new()),
        }
    }

    /// Cuota de proceso que comparten todos los clientes de producción.
    pub fn shared() -> Arc<Self> {
        SHARED_LIKES_QUOTA.clone()
    }

    fn prune(&self, used: &mut VecDeque<Instant>, now: Instant) {
        while used
            .front()
            .is_some_and(|first| now.saturating_duration_since(*first) >= self.window)
        {
            used.pop_front();
        }
    }

    fn exhausted_error(&self, used: &VecDeque<Instant>, now: Instant, needed: u64) -> String {
        let next_slot = used
            .front()
            .map(|first| {
                self.window
                    .saturating_sub(now.saturating_duration_since(*first))
            })
            .unwrap_or_default();
        format!(
            "{}: {} of {} requests used in the last {} h, {} needed; next slot in {} s",
            LIKES_QUOTA_EXHAUSTED,
            used.len(),
            self.limit,
            self.window.as_secs() / 3600,
            needed,
            next_slot.as_secs()
        )
    }

    /// Peticiones que quedan en la ventana.
    pub fn remaining(&self) -> u32 {
        self.remaining_at(Instant::now())
    }

    pub fn remaining_at(&self, now: Instant) -> u32 {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut used, now);
        self.limit.saturating_sub(used.len() as u32)
    }

    /// Comprueba, sin gastar, que caben `needed` peticiones. El brazo lo usa
    /// antes de recorrer: un recorrido que no cabe entero no empieza, para no
    /// quemar la cuota en una corrida que la siguiente repetirá desde el
    /// principio (no hay reanudación a mitad, ADR-0006).
    pub fn ensure_capacity(&self, needed: u64) -> Result<(), String> {
        self.ensure_capacity_at(needed, Instant::now())
    }

    pub fn ensure_capacity_at(&self, needed: u64, now: Instant) -> Result<(), String> {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut used, now);
        let remaining = u64::from(self.limit.saturating_sub(used.len() as u32));
        if needed > remaining {
            return Err(self.exhausted_error(&used, now, needed));
        }
        Ok(())
    }

    /// Gasta un hueco o devuelve el error de cuota agotada.
    pub fn try_acquire(&self) -> Result<(), String> {
        self.try_acquire_at(Instant::now())
    }

    pub fn try_acquire_at(&self, now: Instant) -> Result<(), String> {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut used, now);
        if used.len() as u32 >= self.limit {
            return Err(self.exhausted_error(&used, now, 1));
        }
        used.push_back(now);
        Ok(())
    }
}

/// Plan del recorrido de likes, a partir del objeto de usuario (`GET /me`).
///
/// SoundCloud no publica el total en la colección: lo publica en `likes_count`.
/// Con él el brazo reporta la cobertura y acota el recorrido; sin él (el `/me`
/// falló sin rechazar la sesión) recorre por `next_href` con la cuota por
/// página como única cota y la cobertura queda desconocida.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SoundCloudLikesPlan {
    /// Total de pistas con like que declara el proveedor (cobertura).
    pub reported_track_likes: Option<i64>,
    /// Páginas que el endpoint de likes necesita para devolverlo todo. El
    /// endpoint mezcla likes de pistas y de playlists, así que cuenta ambos.
    pub planned_pages: Option<u64>,
}

impl SoundCloudLikesPlan {
    /// Sin objeto de usuario: recorrido por `next_href`, cobertura desconocida.
    pub fn unknown() -> Self {
        Self::default()
    }

    pub fn from_user(user: &SoundCloudUserSummary) -> Self {
        let Some(track_likes) = user.track_likes_total() else {
            return Self::unknown();
        };
        let endpoint_items = track_likes as u64 + user.playlist_likes_total().unwrap_or(0) as u64;
        Self {
            reported_track_likes: Some(track_likes),
            planned_pages: Some(endpoint_items.div_ceil(SOUNDCLOUD_LIKES_PAGE_SIZE)),
        }
    }

    /// Páginas máximas que el recorrido acepta: el doble de las planificadas
    /// más una. La API v2 devuelve a menudo páginas más cortas que `limit`
    /// (filtra contenido retirado o bloqueado) y la última página llena puede
    /// anunciar un `next_href` vacío; un cursor que sigue más allá de ese
    /// margen es un bucle del proveedor y no puede agotar la cuota diaria.
    pub fn page_cap(&self) -> Option<u64> {
        self.planned_pages.map(|pages| pages * 2 + 1)
    }
}

/// Taxonomía T02 (ADR-0006, decisiones 17 y 20) para los errores de
/// `SoundCloudClient`, con el mismo criterio que el adaptador Deezer:
/// `401/403` y `RequiresAuth` → `AuthExpired`; `400/404/422` → `Permanent`;
/// 429 ya reintentado, cuota agotada, `5xx` y transporte → `Retryable`.
pub fn classify_soundcloud_error(message: &str) -> SourceErrorKind {
    if message.contains("RequiresAuth") {
        return SourceErrorKind::AuthExpired;
    }
    match soundcloud_error_status(message) {
        Some(401 | 403) => SourceErrorKind::AuthExpired,
        Some(400 | 404 | 422) => SourceErrorKind::Permanent,
        _ => SourceErrorKind::Retryable,
    }
}

/// Estado HTTP embebido en los errores del cliente
/// (`SoundCloud API error 429 Too Many Requests: …`).
fn soundcloud_error_status(message: &str) -> Option<u16> {
    let rest = message.strip_prefix("SoundCloud API error ")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() == 3 {
        digits.parse().ok()
    } else {
        None
    }
}

/// Environment variable that redirects every [`SoundCloudClient`] at a local
/// mock server. Test seam only (same pattern as `SYNCIFY_S197_TIDAL_BASE_URL`):
/// unset in production, where traffic always goes to `api-v2.soundcloud.com`.
pub const SOUNDCLOUD_API_BASE_ENV: &str = "SYNCIFY_SOUNDCLOUD_API_BASE";

/// Base URL every client starts from: the mock server when the test seam is set,
/// the public API otherwise.
fn default_api_base() -> String {
    std::env::var(SOUNDCLOUD_API_BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| SOUNDCLOUD_API_V2.to_string())
}

/// SoundCloud track from API
#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudTrack {
    pub id: i64,
    pub title: String,
    pub duration: i64, // in milliseconds
    pub user: Option<SoundCloudUser>,
    pub permalink_url: Option<String>,
    /// Bloque de entrega de disco. Solo existe cuando el track se publicó a
    /// través de un distribuidora/sello; es la única fuente de artista
    /// intérprete, álbum e ISRC en SoundCloud.
    #[serde(default)]
    pub publisher_metadata: Option<SoundCloudPublisherMetadata>,
    /// Portada del track (rendición `-t500x500` en la respuesta de la API).
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudUser {
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub id: i64,
    pub username: String,
}

/// `publisher_metadata` de un track de SoundCloud: los metadatos que aporta el
/// sello al entregar la masters, no la cuenta que subió el audio.
///
/// Limitación de capacidad del servicio, no una integración pendiente: SoundCloud
/// solo rellena este bloque para material publicado por distribuidora. Los tracks
/// subidos directamente (remixes, bootlegs, sets de DJ, muestras) llegan sin él y
/// sin ISRC, de modo que para esa parte de la biblioteca la identidad canónica
/// del motor se resuelve por Check A (`track_sources` con el id de SoundCloud).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SoundCloudPublisherMetadata {
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album_title: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde): lo puebla la deserialización, no el código Rust.
    pub title: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub label_name: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde): lo puebla la deserialización, no el código Rust.
    pub contains_music: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudCollection {
    pub collection: Vec<SoundCloudLike>,
    pub next_href: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudLike {
    pub track: Option<SoundCloudTrack>,
    /// Instante en que se marcó el like ("YYYY-MM-DDTHH:MM:SSZ"): es el
    /// `added_at` que el motor de importación persiste en `library_entries`.
    #[serde(default)]
    pub created_at: Option<String>,
}

/// Colección paginada de la API v2: `next_href` es la URL completa de la
/// página siguiente (o `null` en la última), igual que en los likes.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
pub struct SoundCloudPlaylistCollection {
    pub collection: Vec<SoundCloudPlaylistItem>,
    pub next_href: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
pub struct SoundCloudPlaylistItem {
    pub playlist: Option<SoundCloudPlaylist>,
}

/// Playlist propia de una cuenta. La API v2 las expone en
/// `/me/library/playlists_without_albums`; el mismo recorrido ya lo hacía el
/// servicio Python (`scripts/services/soundcloud_service.py:454`), así que el
/// endpoint es real y no una suposición.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
pub struct SoundCloudPlaylist {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub track_count: i64,
    /// Duración acumulada en milisegundos, igual que `SoundCloudTrack::duration`.
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub user: Option<SoundCloudUser>,
}

impl SoundCloudPlaylist {
    #[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
    pub fn display_name(&self) -> &str {
        self.title.trim()
    }
}

impl SoundCloudTrack {
    /// Artista credited por el sello, si el track tiene `publisher_metadata`.
    pub fn publisher_artist(&self) -> Option<&str> {
        self.publisher_metadata
            .as_ref()?
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
    }

    /// Cuenta que subió el audio. NO es el artista intérprete: un sello, un
    /// remaster o una cuenta de_curator pueden subir el track.
    pub fn uploader_name(&self) -> Option<&str> {
        self.user
            .as_ref()
            .map(|u| u.username.as_str())
            .map(str::trim)
            .filter(|u| !u.is_empty())
    }

    /// Artista al que se atribuye el track en el catálogo: el que publica el
    /// sello cuando existe y, si no, la cuenta que lo subió.
    pub fn attributed_artist(&self) -> Option<&str> {
        self.publisher_artist().or_else(|| self.uploader_name())
    }

    /// Título del álbum de origen, cuando el sello lo aporta.
    pub fn album_title(&self) -> Option<&str> {
        self.publisher_metadata
            .as_ref()?
            .album_title
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
    }

    /// ISRC de la master entregada por el sello. `None` en los tracks subidos
    /// directamente (ver limitation de capacidad en
    /// [`SoundCloudPublisherMetadata`]).
    pub fn isrc(&self) -> Option<&str> {
        self.publisher_metadata
            .as_ref()?
            .isrc
            .as_deref()
            .map(str::trim)
            .filter(|i| !i.is_empty())
    }

    pub fn label(&self) -> Option<&str> {
        self.publisher_metadata
            .as_ref()?
            .label_name
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
    }

    pub fn release_year(&self) -> Option<i64> {
        self.publisher_metadata.as_ref()?.year
    }

    /// Portada normalizada a la rendición más grande que sirve SoundCloud. La
    /// API devuelve `-t500x500`; `-large` es la misma imagen a resolución
    /// completa y es lo que persisten el resto de brazos del motor.
    pub fn cover_art_url(&self) -> Option<String> {
        normalize_soundcloud_artwork_url(self.artwork_url.as_deref())
    }
}

/// Normaliza una URL de artwork de SoundCloud (portada de pista/álbum o avatar
/// de artista) a la rendición `-large`. La comparten el modelo de track y el
/// adaptador de búsqueda de catálogo (#144), para no tener dos reglas.
pub fn normalize_soundcloud_artwork_url(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let (stem, extension) = match raw.rsplit_once('.') {
        Some((stem, ext)) => (stem, Some(ext)),
        None => (raw, None),
    };
    for rendition in ["-t500x500", "-t67x67", "-badge", "-small"] {
        if let Some(bigger) = stem.strip_suffix(rendition) {
            return Some(match extension {
                Some(ext) => format!("{}-large.{}", bigger, ext),
                None => format!("{}-large", bigger),
            });
        }
    }
    Some(raw.to_string())
}

/// SoundCloud API client
pub struct SoundCloudClient {
    client: Client,
    oauth_token: String,
    user_id: Option<i64>,
    api_base: String,
    likes_quota: Arc<SoundCloudLikesQuota>,
}

impl SoundCloudClient {
    pub fn new(oauth_token: String) -> Self {
        Self {
            client: Client::new(),
            oauth_token,
            user_id: None,
            api_base: default_api_base(),
            likes_quota: SoundCloudLikesQuota::shared(),
        }
    }

    /// Sustituye la cuota de proceso por otra. Costura de tests: la
    /// producción comparte siempre [`SoundCloudLikesQuota::shared`].
    #[allow(dead_code)] // Cubierta por `tests/soundcloud_likes_quota_test.rs`.
    pub fn with_likes_quota(mut self, quota: Arc<SoundCloudLikesQuota>) -> Self {
        self.likes_quota = quota;
        self
    }

    /// Cuota del endpoint de likes que consume este cliente.
    pub fn likes_quota(&self) -> &SoundCloudLikesQuota {
        &self.likes_quota
    }

    pub fn with_user_id(mut self, user_id: i64) -> Self {
        self.user_id = Some(user_id);
        self
    }

    /// Redirige el cliente a otro host. La costura explícita gana sobre la
    /// variable de entorno; la producción siempre habla con la API pública de
    /// SoundCloud, igual que `DeezerClient::with_api_base`.
    #[allow(dead_code)] // Cubierta por `tests/soundcloud_unified_engine_test.rs`.
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        self.api_base = api_base.into().trim_end_matches('/').to_string();
        self
    }

    /// Convierte el `next_href` de una página en una URL absoluta.
    ///
    /// `reqwest` rechaza una ruta relativa con `builder error`, y el fallo ocurre
    /// a mitad de la paginación: aborta el resto del sync y deja un error que no
    /// dice qué pasa. Resolver la ruta contra `api_base` cubre las dos formas sin
    /// depender de cuál devuelva cada endpoint.
    fn resolve_next_href(&self, next_href: &str) -> String {
        if next_href.starts_with("http://") || next_href.starts_with("https://") {
            return next_href.to_string();
        }
        format!("{}/{}", self.api_base, next_href.trim_start_matches('/'))
    }

    /// Petición GET autenticada a la API v2 con el contrato de 429 de T02
    /// (ADR-0006, decisión 14), igual que `DeezerClient::public_get_text`:
    ///
    /// - cada intento pasa por el limitador compartido (`soundcloud`);
    /// - si `quota` está presente (endpoint de likes), cada intento gasta un
    ///   hueco de la cuota diaria antes de salir a la red, reintentos incluidos;
    /// - un 429 suspende el servicio lo que pida `Retry-After` (con el techo de
    ///   `rate_limiter::MAX_429_PENALTY`) y, si quedan intentos, se reintenta;
    /// - cualquier otro fallo conserva el estado en el mensaje
    ///   (`SoundCloud API error {status}: …`) para [`classify_soundcloud_error`].
    ///
    /// Likes, playlists, pistas de playlist y `/me` comparten este camino; la
    /// única diferencia es la URL, la cuota y el tipo que se deserializa.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        request_url: &str,
        quota: Option<&SoundCloudLikesQuota>,
    ) -> Result<T, String> {
        let mut attempt = 0u32;
        loop {
            if let Some(quota) = quota {
                quota.try_acquire()?;
            }
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("soundcloud")
                .await;

            let response = self
                .client
                .get(request_url)
                .header("Authorization", format!("OAuth {}", self.oauth_token))
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            if !status.is_success() {
                let rate_limited = crate::services::rate_limiter::penalize_on_rate_limit(
                    "soundcloud",
                    status,
                    response.headers(),
                )
                .await
                .is_some();
                if rate_limited && attempt + 1 < MAX_429_ATTEMPTS {
                    attempt += 1;
                    // No se duerme aquí: la penalización ya quedó en el
                    // limitador compartido y el siguiente `acquire` la espera.
                    tracing::warn!(
                        "[#412][soundcloud] rate limited (attempt {}/{}), waiting out Retry-After",
                        attempt,
                        MAX_429_ATTEMPTS
                    );
                    continue;
                }
                let body = response.text().await.unwrap_or_default();
                let excerpt: String = body.chars().take(200).collect();
                return Err(format!("SoundCloud API error {}: {}", status, excerpt));
            }

            return response
                .json()
                .await
                .map_err(|e| format!("Failed to parse: {}", e));
        }
    }

    /// GET a una colección paginada que no cuenta contra la cuota de likes.
    async fn get_collection<T: for<'de> Deserialize<'de>>(
        &self,
        request_url: &str,
    ) -> Result<T, String> {
        self.get_json(request_url, None).await
    }

    /// Get user's liked tracks (paginated via next_href).
    ///
    /// Cada página (y cada reintento de 429) gasta un hueco de la cuota del
    /// endpoint de likes ([`SoundCloudLikesQuota`]).
    pub async fn get_likes(&self, url: Option<&str>) -> Result<SoundCloudCollection, String> {
        let user_id = self.user_id.ok_or("User ID not set")?;

        let request_url = url.map(|s| self.resolve_next_href(s)).unwrap_or_else(|| {
            format!(
                "{}/users/{}/likes?limit={}",
                self.api_base, user_id, SOUNDCLOUD_LIKES_PAGE_SIZE
            )
        });

        self.get_json(&request_url, Some(&self.likes_quota)).await
    }

    /// Playlists propias de la cuenta (paginado vía `next_href`).
    ///
    /// El brazo del motor unificado avisaba de que SoundCloud no expone playlists
    /// de usuario; el endpoint `/me/library/playlists_without_albums` sí existe
    /// y es el que ya usaba el servicio Python para la misma cuenta.
    #[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
    pub async fn get_playlists(
        &self,
        url: Option<&str>,
    ) -> Result<SoundCloudPlaylistCollection, String> {
        let request_url = url.map(|s| self.resolve_next_href(s)).unwrap_or_else(|| {
            format!(
                "{}/me/library/playlists_without_albums?limit=50",
                self.api_base
            )
        });

        self.get_collection(&request_url).await
    }

    /// Pistas de una playlist concreta, en el orden en que las guarda el usuario.
    #[allow(dead_code)] // Cubierta por `tests/soundcloud_playlists_client_test.rs`.
    pub async fn get_playlist_tracks(
        &self,
        playlist_id: &str,
        url: Option<&str>,
    ) -> Result<SoundCloudCollection, String> {
        let request_url = url.map(|s| self.resolve_next_href(s)).unwrap_or_else(|| {
            format!(
                "{}/playlists/{}/tracks?limit=100",
                self.api_base, playlist_id
            )
        });

        self.get_collection(&request_url).await
    }

    // Helper methods for database operations
    pub async fn get_service_id(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        let result: (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = ?")
            .bind(name)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Service not found: {}", e))?;
        Ok(result.0)
    }

    /// Search for tracks by query string
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<SoundCloudSearchResult>, String> {
        let url = format!("{}/search/tracks", self.api_base);

        crate::services::rate_limiter::GLOBAL_RATE_LIMITER
            .acquire("soundcloud")
            .await;

        let response = self
            .client
            .get(&url)
            .header("Authorization", format!("OAuth {}", self.oauth_token))
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| format!("Search request failed: {}", e))?;

        let status = response.status();
        if !status.is_success() {
            crate::services::rate_limiter::penalize_on_rate_limit(
                "soundcloud",
                status,
                response.headers(),
            )
            .await;
            let text = response.text().await.unwrap_or_default();
            return Err(format!(
                "SoundCloud search failed ({}): {}",
                status,
                &text[..text.len().min(200)]
            ));
        }

        #[derive(Deserialize)]
        struct SearchResponse {
            collection: Option<Vec<SoundCloudTrack>>,
        }

        let search_resp: SearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Parse search response: {}", e))?;

        let results = search_resp
            .collection
            .unwrap_or_default()
            .into_iter()
            .map(|t| SoundCloudSearchResult {
                track_id: t.id.to_string(),
                title: t.title.clone(),
                // Mismo criterio de atribución que el import: el sello cuando
                // existe, la cuenta que subió el audio si no.
                artist: t.attributed_artist().unwrap_or_default().to_string(),
                duration_ms: t.duration,
                permalink_url: t.permalink_url,
            })
            .collect();

        Ok(results)
    }

    /// Match a track by metadata
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<SoundCloudSearchResult>, String> {
        let query = format!("{} {}", artist, title);
        let results = self.search_track(&query, 10).await?;

        let normalize = |s: &str| {
            s.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || c.is_whitespace())
                .collect::<String>()
        };
        let target_title = normalize(title);
        let target_artist = normalize(artist);

        let best_match = results.into_iter().find(|r| {
            let r_title = normalize(&r.title);
            let r_artist = normalize(&r.artist);
            r_title.contains(&target_title)
                || target_title.contains(&r_title)
                || (r_artist.contains(&target_artist) && !r_title.is_empty())
        });

        Ok(best_match)
    }

    /// Identity the stored OAuth token resolves to on the API (`GET /me`).
    ///
    /// Used by the auth-status probe: having a token is not the same as having a
    /// working one, so the account view is read back from SoundCloud itself.
    pub async fn get_current_user(&self) -> Result<SoundCloudUserSummary, String> {
        let url = format!("{}/me", self.api_base);
        self.get_json(&url, None).await
    }

    /// Like a track (add to favorites)
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        self.set_track_like(track_id, Method::PUT).await
    }

    /// Unlike a track (remove from favorites)
    pub async fn remove_from_favorites(&self, track_id: &str) -> Result<(), String> {
        self.set_track_like(track_id, Method::DELETE).await
    }

    /// Shared `PUT`/`DELETE /users/{id}/track_likes/{track}` path: same
    /// rate-limit profile, same transient criterion, same backoff for both
    /// directions of the like.
    async fn set_track_like(&self, track_id: &str, method: Method) -> Result<(), String> {
        let user_id = self.user_id.ok_or("User ID not set")?;

        let url = format!(
            "{}/users/{}/track_likes/{}",
            self.api_base, user_id, track_id
        );

        let max_retries = 3;
        let mut last_error = String::new();

        for attempt in 0..max_retries {
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("soundcloud")
                .await;

            let response = self
                .client
                .request(method.clone(), &url)
                .header("Authorization", format!("OAuth {}", self.oauth_token))
                .send()
                .await;

            match response {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        tracing::info!(
                            "{} track {} on SoundCloud likes ({} {})",
                            if method == Method::PUT {
                                "Added"
                            } else {
                                "Removed"
                            },
                            track_id,
                            method,
                            status
                        );
                        return Ok(());
                    } else if crate::services::http_retry::is_transient_status(status) {
                        crate::services::rate_limiter::penalize_on_rate_limit(
                            "soundcloud",
                            status,
                            resp.headers(),
                        )
                        .await;
                        let text = resp.text().await.unwrap_or_default();
                        last_error =
                            format!("API error ({}): {}", status, &text[..text.len().min(100)]);
                        tracing::warn!(
                            "SoundCloud track like attempt {} failed ({}), retrying...",
                            attempt + 1,
                            status
                        );
                    } else {
                        let text = resp.text().await.unwrap_or_default();
                        return Err(format!(
                            "Track like failed ({}): {}",
                            status,
                            &text[..text.len().min(200)]
                        ));
                    }
                }
                Err(e) => {
                    last_error = format!("Request failed: {}", e);
                    tracing::warn!(
                        "SoundCloud track like attempt {} failed: {}, retrying...",
                        attempt + 1,
                        e
                    );
                }
            }

            if attempt < max_retries - 1 {
                let delay = 500 * (1 << attempt);
                tokio::time::sleep(tokio::time::Duration::from_millis(delay)).await;
            }
        }

        Err(format!(
            "Track like failed after {} retries: {}",
            max_retries, last_error
        ))
    }
}

/// The account a stored SoundCloud OAuth token resolves to.
#[derive(Debug, Clone, Deserialize)]
pub struct SoundCloudUserSummary {
    #[allow(dead_code)]
    // Campo del contrato de datos (serde): lo puebla la deserialización, no el código Rust.
    pub id: i64,
    #[serde(default)]
    pub username: Option<String>,
    /// Pistas con like de la cuenta: el total de favoritos que SoundCloud no
    /// publica en la colección (ADR-0006, «Totales»).
    #[serde(default)]
    pub likes_count: Option<i64>,
    /// Nombre antiguo del mismo total; algunas respuestas solo traen este.
    #[serde(default)]
    pub public_favorites_count: Option<i64>,
    /// Playlists con like: también salen por el endpoint de likes y ocupan
    /// páginas, aunque no son pistas.
    #[serde(default)]
    pub playlist_likes_count: Option<i64>,
}

impl SoundCloudUserSummary {
    /// Total de pistas con like, si el proveedor lo declara.
    pub fn track_likes_total(&self) -> Option<i64> {
        self.likes_count
            .or(self.public_favorites_count)
            .filter(|total| *total >= 0)
    }

    /// Playlists con like que comparten el endpoint de likes.
    pub fn playlist_likes_total(&self) -> Option<i64> {
        self.playlist_likes_count.filter(|total| *total >= 0)
    }

    /// Best display name available for the account, empty when the API omits it.
    pub fn display_name(&self) -> &str {
        self.username.as_deref().unwrap_or("").trim()
    }
}

/// Search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct SoundCloudSearchResult {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    pub permalink_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(json: serde_json::Value) -> SoundCloudUserSummary {
        serde_json::from_value(json).expect("user object")
    }

    #[test]
    fn el_plan_sale_de_likes_count_y_cuenta_las_playlists_con_like() {
        let plan = SoundCloudLikesPlan::from_user(&user(serde_json::json!({
            "id": 7, "username": "dj", "likes_count": 250, "playlist_likes_count": 10
        })));
        assert_eq!(plan.reported_track_likes, Some(250));
        assert_eq!(plan.planned_pages, Some(3), "260 ítems en páginas de 100");
        assert_eq!(plan.page_cap(), Some(7), "margen para páginas cortas");
    }

    #[test]
    fn el_nombre_antiguo_del_total_tambien_planifica() {
        let plan = SoundCloudLikesPlan::from_user(&user(serde_json::json!({
            "id": 7, "public_favorites_count": 100
        })));
        assert_eq!(plan.reported_track_likes, Some(100));
        assert_eq!(plan.planned_pages, Some(1));
    }

    #[test]
    fn sin_likes_count_el_plan_es_desconocido() {
        let plan = SoundCloudLikesPlan::from_user(&user(serde_json::json!({"id": 7})));
        assert_eq!(plan, SoundCloudLikesPlan::unknown());
        assert_eq!(plan.page_cap(), None);

        let negative =
            SoundCloudLikesPlan::from_user(&user(serde_json::json!({"id": 7, "likes_count": -1})));
        assert_eq!(
            negative.reported_track_likes, None,
            "un total negativo no es un total"
        );
    }

    #[test]
    fn cero_likes_planifica_cero_paginas() {
        let plan =
            SoundCloudLikesPlan::from_user(&user(serde_json::json!({"id": 7, "likes_count": 0})));
        assert_eq!(plan.reported_track_likes, Some(0));
        assert_eq!(plan.planned_pages, Some(0));
    }

    #[test]
    fn la_cuota_se_agota_y_se_recupera_al_salir_de_la_ventana() {
        let quota = SoundCloudLikesQuota::new(2, Duration::from_secs(60));
        let t0 = Instant::now();
        quota.try_acquire_at(t0).expect("primer hueco");
        quota
            .try_acquire_at(t0 + Duration::from_secs(10))
            .expect("segundo hueco");
        let err = quota
            .try_acquire_at(t0 + Duration::from_secs(20))
            .expect_err("la ventana está llena");
        assert!(err.starts_with(LIKES_QUOTA_EXHAUSTED), "{err}");
        assert!(err.contains("next slot in 40 s"), "{err}");
        assert_eq!(quota.remaining_at(t0 + Duration::from_secs(20)), 0);

        // El primer hueco sale de la ventana a los 60 s.
        assert_eq!(quota.remaining_at(t0 + Duration::from_secs(60)), 1);
        quota
            .try_acquire_at(t0 + Duration::from_secs(60))
            .expect("hueco liberado");
    }

    #[test]
    fn ensure_capacity_no_gasta_y_rechaza_un_recorrido_que_no_cabe() {
        let quota = SoundCloudLikesQuota::new(3, Duration::from_secs(60));
        let now = Instant::now();
        quota.ensure_capacity_at(3, now).expect("cabe entero");
        assert_eq!(quota.remaining_at(now), 3, "comprobar no gasta");
        let err = quota.ensure_capacity_at(4, now).expect_err("no cabe");
        assert!(err.contains("4 needed"), "{err}");
    }

    #[test]
    fn la_cuota_de_produccion_es_compartida_y_diaria() {
        assert!(Arc::ptr_eq(
            &SoundCloudLikesQuota::shared(),
            &SoundCloudLikesQuota::shared()
        ));
        let client = SoundCloudClient::new("token".into());
        assert!(std::ptr::eq(
            client.likes_quota(),
            SoundCloudLikesQuota::shared().as_ref()
        ));
        assert_eq!(
            SoundCloudLikesQuota::shared().limit,
            SOUNDCLOUD_LIKES_DAILY_QUOTA
        );
        assert_eq!(
            SoundCloudLikesQuota::shared().window,
            SOUNDCLOUD_LIKES_QUOTA_WINDOW
        );
    }

    #[test]
    fn la_taxonomia_t02_clasifica_los_errores_del_cliente() {
        let cases = [
            (
                "SoundCloud API error 401 Unauthorized: {}",
                SourceErrorKind::AuthExpired,
            ),
            (
                "SoundCloud API error 403 Forbidden: {}",
                SourceErrorKind::AuthExpired,
            ),
            (
                "RequiresAuth: SoundCloud OAuth token missing",
                SourceErrorKind::AuthExpired,
            ),
            (
                "SoundCloud API error 404 Not Found: {}",
                SourceErrorKind::Permanent,
            ),
            (
                "SoundCloud API error 429 Too Many Requests: {}",
                SourceErrorKind::Retryable,
            ),
            (
                "SoundCloud API error 503 Service Unavailable: {}",
                SourceErrorKind::Retryable,
            ),
            (
                "SoundCloud likes quota exhausted: 500 of 500 requests used",
                SourceErrorKind::Retryable,
            ),
            (
                "Request failed: connection refused",
                SourceErrorKind::Retryable,
            ),
            // Un id de pista con "401" dentro no es un rechazo de sesión.
            (
                "SoundCloud track 4011: database is locked",
                SourceErrorKind::Retryable,
            ),
        ];
        for (message, expected) in cases {
            assert_eq!(classify_soundcloud_error(message), expected, "{message}");
        }
    }
}
