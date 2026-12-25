//! Deezer service - Authentication and library import
//!
//! Handles Deezer API access using ARL cookie.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

const DEEZER_API_BASE: &str = "https://www.deezer.com/ajax/gw-light.php";
pub const DEEZER_PUBLIC_API: &str = "https://api.deezer.com";

/// Environment variables that redirect a [`DeezerClient`] at a local mock
/// server. Test seams only (same pattern as `SYNCIFY_S197_TIDAL_BASE_URL`):
/// unset in production, where both endpoints keep talking to Deezer.
pub const DEEZER_API_BASE_ENV: &str = "SYNCIFY_DEEZER_API_BASE";
pub const DEEZER_PUBLIC_API_BASE_ENV: &str = "SYNCIFY_DEEZER_PUBLIC_API_BASE";

/// Read a test-seam base URL, ignoring blank values so an exported-but-empty
/// variable cannot point the client at nothing.
fn base_from_env(var: &str, default: &str) -> String {
    std::env::var(var)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// Deezer track from API.
///
/// `Serialize` existe para el adaptador de sincronización: los ítems viajan
/// crudos entre páginas (`serde_json::Value`) y el importador los decodifica
/// con este mismo tipo, igual que en los demás proveedores.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DeezerTrack {
    #[serde(rename = "SNG_ID")]
    pub id: String,
    #[serde(rename = "SNG_TITLE")]
    pub title: String,
    #[serde(rename = "DURATION")]
    pub duration: String,
    #[serde(rename = "ISRC")]
    pub isrc: Option<String>,
    #[serde(rename = "ART_NAME")]
    pub artist_name: Option<String>,
    #[serde(rename = "ALB_TITLE")]
    pub album_title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeezerApiResponse {
    pub results: Option<DeezerResults>,
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub error: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeezerResults {
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub data: Option<Vec<DeezerTrack>>,
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub total: Option<i32>,
    #[serde(rename = "checkForm")]
    pub check_form: Option<String>,
    #[serde(rename = "USER")]
    pub user: Option<DeezerUser>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeezerUser {
    #[serde(rename = "USER_ID", deserialize_with = "deserialize_id")]
    pub id: String,
    /// Username Deezer shows for the account (`BLOG_NAME` in the private API).
    #[serde(rename = "BLOG_NAME")]
    pub blog_name: Option<String>,
    /// Email, when the private API includes it. Optional by design.
    #[serde(rename = "EMAIL")]
    pub email: Option<String>,
}

/// S189-Fase-1: album summary from the public API user-albums listing.
///
/// `Deserialize` cierra el viaje del adaptador (#405): la página se serializa
/// a `serde_json::Value` y el importador la decodifica con este tipo.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DeezerAlbumSummary {
    pub id: String,
    pub title: String,
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub nb_tracks: Option<i32>,
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub cover: Option<String>,
    pub artist_name: Option<String>,
}

/// S189-Fase-1: playlist summary from the public API user-playlists listing.
///
/// `Deserialize` cierra el viaje del adaptador (#405), como en
/// [`DeezerAlbumSummary`].
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DeezerPlaylistSummary {
    pub id: String,
    pub title: String,
    pub nb_tracks: Option<i32>,
    pub is_public: Option<bool>,
    pub is_collaborative: Option<bool>,
    pub description: Option<String>,
    pub cover: Option<String>,
}

/// Helper to deserialize ID as either string or integer
fn deserialize_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value: serde_json::Value = serde::Deserialize::deserialize(deserializer)?;
    match value {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        _ => Err(D::Error::custom("expected string or number")),
    }
}

/// Fallo de `init()`, tipado para que el caller pueda distinguir "el proveedor
/// rechazó la credencial" de "no se pudo comprobar".
///
/// El tipo es la restricción: antes, las cinco salidas de error de `init()`
/// eran el mismo `String` y el caller no tenía forma de distinguirlas, así que
/// trate todas como rechazo y marcaba `credentials_invalid = 1` incluso con un
/// 503 o sin red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeezerInitError {
    /// Rechazo explícito de la credencial (401/403, o 2xx sin token de
    /// sesión). SÍ invalida la cuenta.
    Rejected(String),
    /// No se pudo comprobar: sin red, timeout, 5xx, 429, body ilegible.
    /// NUNCA invalida; la sesión se deja intacta.
    Transient(String),
}

impl DeezerInitError {
    /// Clasifica un status HTTP no-2xx. Solo 401 y 403 hablan de la
    /// credencial; cualquier otro status es indisponibilidad del proveedor.
    pub fn from_status(code: u16, message: String) -> Self {
        if code == 401 || code == 403 {
            DeezerInitError::Rejected(message)
        } else {
            DeezerInitError::Transient(message)
        }
    }

    /// El mensaje para la UI / los logs.
    pub fn message(&self) -> &str {
        match self {
            DeezerInitError::Rejected(m) | DeezerInitError::Transient(m) => m,
        }
    }
}

impl std::fmt::Display for DeezerInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// Deezer API client using ARL cookie
pub struct DeezerClient {
    client: Client,
    arl: String,
    api_token: Option<String>,
    user_id: Option<String>,
    /// Identity reported by `deezer.getUserData` during `init()`, exposed for
    /// the accounts surface (never logs, never part of sync).
    user_display_name: Option<String>,
    user_email: Option<String>,
    /// Injectable endpoints (S189 tests): production always uses the consts.
    api_base: String,
    public_api_base: String,
}

impl DeezerClient {
    pub fn new(arl: String) -> Self {
        Self {
            client: Client::new(),
            arl,
            api_token: None,
            user_id: None,
            user_display_name: None,
            user_email: None,
            api_base: base_from_env(DEEZER_API_BASE_ENV, DEEZER_API_BASE),
            public_api_base: base_from_env(DEEZER_PUBLIC_API_BASE_ENV, DEEZER_PUBLIC_API),
        }
    }

    /// Username Deezer reports for the account, once `init()` succeeded.
    pub fn user_display_name(&self) -> Option<&str> {
        self.user_display_name.as_deref()
    }

    /// Email Deezer reports for the account, when it includes one.
    pub fn user_email(&self) -> Option<&str> {
        self.user_email.as_deref()
    }

    /// S189 test seam: redirect the gw-light endpoint (init/auth).
    /// Production never calls this; mirrors the S187 Tidal injectable base URL.
    #[allow(dead_code)] // Cubierta por `tests/s189_deezer_unified_engine_test.rs`.
    pub fn with_api_base(mut self, base: String) -> Self {
        self.api_base = base;
        self
    }

    /// S189 test seam: redirect the public API endpoint.
    #[allow(dead_code)] // Cubierta por `tests/s189_deezer_unified_engine_test.rs`.
    pub fn with_public_api_base(mut self, base: String) -> Self {
        self.public_api_base = base;
        self
    }

    pub fn user_id(&self) -> Option<String> {
        self.user_id.clone()
    }

    /// Initialize the client by getting user data and API token
    pub async fn init(&mut self) -> Result<(), DeezerInitError> {
        // Los fallos de TRANSPORTE (sin red, DNS, timeout) y los 5xx/429 son
        // "no se pudo comprobar", NO "el proveedor rechazó la ARL". Antes todas
        // estas salidas acababan en el mismo `Err(String)` que el caller
        // interpretaba como rechazo explícito e invalidaba la cuenta para
        // siempre: un 503 de Deezer dejaba la biblioteca bloqueada hasta
        // re-loguear a mano.
        let response = self
            .client
            .post(&self.api_base)
            .query(&[
                ("method", "deezer.getUserData"),
                ("api_version", "1.0"),
                ("api_token", ""),
            ])
            .header("Cookie", format!("arl={}", self.arl))
            .json(&serde_json::json!({})) // Empty JSON body to satisfy Content-Length
            .send()
            .await
            .map_err(|e| DeezerInitError::Transient(format!("Request failed: {}", e)))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| DeezerInitError::Transient(format!("Failed to read response: {}", e)))?;

        tracing::debug!(
            "Deezer getUserData response ({}): {}",
            status,
            &text[..text.len().min(500)]
        );

        if !status.is_success() {
            let msg = format!(
                "Deezer API error ({}): {}",
                status,
                &text[..text.len().min(200)]
            );
            // Solo 401/403 es un veredicto sobre la credencial. Un 5xx o un 429
            // dice que el servidor está ocupado, no que la ARL esté caducada.
            return Err(DeezerInitError::from_status(status.as_u16(), msg));
        }

        let data: DeezerApiResponse = serde_json::from_str(&text).map_err(|e| {
            // Un body no parseable sobre un 2xx es normalmente una respuesta
            // de borde/proxy; no dice nada de la ARL.
            DeezerInitError::Transient(format!(
                "Failed to parse Deezer response: {} (raw: {})",
                e,
                &text[..text.len().min(200)]
            ))
        })?;

        if let Some(results) = data.results {
            self.api_token = results.check_form;
            if let Some(user) = results.user {
                self.user_id = Some(user.id);
                // Identity for the accounts surface. BLOG_NAME is the username
                // Deezer shows to other users; the email is only present when
                // the provider includes it. Both stay optional.
                self.user_display_name = user
                    .blog_name
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty());
                self.user_email = user
                    .email
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty());
            }
        }

        if self.api_token.is_none() {
            // 2xx + respuesta válida pero SIN token de sesión: Deezer acepta el
            // transporte y rechaza la credencial. Este es el rechazo real, y el
            // único camino aquí que sí debe invalidar la cuenta.
            return Err(DeezerInitError::Rejected(format!(
                "Failed to get Deezer API token - ARL may be invalid (raw: {})",
                &text[..text.len().min(200)]
            )));
        }

        Ok(())
    }

    /// GET contra la API pública con el perfil de ritmo de Deezer y el
    /// contrato de 429 de T02 (ADR-0006, decisión 14):
    ///
    /// - cada intento pasa por el limitador compartido (`deezer`, 50
    ///   peticiones/5 s), así que todas las cuentas del servicio comparten cupo;
    /// - un 429 suspende el servicio lo que pida `Retry-After` (con el techo de
    ///   `rate_limiter::MAX_429_PENALTY`) y, si queda presupuesto, se reintenta;
    /// - dentro del presupuesto, un 5xx o un corte de red conservan su mensaje
    ///   y los clasifica el adaptador (`Retryable`).
    async fn public_get_text(
        &self,
        flow: &str,
        url: &str,
        index: i32,
        limit: i32,
    ) -> Result<String, String> {
        let max_attempts = crate::services::network_settings::max_attempts(3);
        let mut attempt = 0u32;
        loop {
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("deezer")
                .await;

            let response = self
                .client
                .get(url)
                .header("Cookie", format!("arl={}", self.arl))
                .query(&[("index", index.to_string()), ("limit", limit.to_string())])
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            let rate_limited = crate::services::rate_limiter::penalize_on_rate_limit(
                "deezer",
                status,
                response.headers(),
            )
            .await
            .is_some();
            if rate_limited && attempt + 1 < max_attempts {
                attempt += 1;
                // No se duerme aquí: la penalización ya quedó registrada en el
                // limitador compartido y el siguiente `acquire` la espera, de
                // modo que las demás cuentas del servicio también frenan.
                tracing::warn!(
                    "[#405][deezer] {} rate limited (attempt {}/{}), waiting out Retry-After",
                    flow,
                    attempt,
                    max_attempts
                );
                continue;
            }

            let text = response
                .text()
                .await
                .map_err(|e| format!("Failed to read: {}", e))?;
            tracing::debug!(
                "Deezer public API response {} ({}): {}",
                flow,
                status,
                &text[..text.len().min(500)]
            );
            if !status.is_success() {
                return Err(format!(
                    "Deezer API error ({}): {}",
                    status,
                    &text[..text.len().min(200)]
                ));
            }
            return Ok(text);
        }
    }

    /// Get user's favorite tracks via public API (more reliable)
    pub async fn get_favorites_public(
        &self,
        user_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<(Vec<DeezerTrack>, i32), String> {
        // Use public API: https://api.deezer.com/user/{user_id}/tracks
        let url = format!("{}/user/{}/tracks", self.public_api_base, user_id);

        tracing::debug!(
            "Deezer public API: {} (offset={}, limit={})",
            url,
            offset,
            limit
        );

        let text = self
            .public_get_text("favorite tracks", &url, offset, limit)
            .await?;

        // Parse public API response format
        #[derive(Deserialize)]
        struct PublicApiResponse {
            data: Option<Vec<PublicApiTrack>>,
            total: Option<i32>,
        }

        #[derive(Deserialize)]
        struct PublicApiTrack {
            id: i64,
            title: String,
            duration: i32,
            #[serde(default)]
            isrc: Option<String>,
            artist: Option<PublicArtist>,
            album: Option<PublicAlbum>,
        }

        #[derive(Deserialize)]
        struct PublicArtist {
            name: String,
        }

        #[derive(Deserialize)]
        struct PublicAlbum {
            title: String,
        }

        let api_resp: PublicApiResponse = serde_json::from_str(&text).map_err(|e| {
            format!(
                "Failed to parse public API: {} (raw: {})",
                e,
                &text[..text.len().min(200)]
            )
        })?;

        // Convert to internal track format
        let tracks: Vec<DeezerTrack> = api_resp
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|t| DeezerTrack {
                id: t.id.to_string(),
                title: t.title,
                duration: t.duration.to_string(),
                isrc: t.isrc,
                artist_name: t.artist.map(|a| a.name),
                album_title: t.album.map(|a| a.title),
            })
            .collect();

        tracing::info!(
            "Deezer public API returned {} tracks (total: {:?})",
            tracks.len(),
            api_resp.total
        );
        Ok((tracks, api_resp.total.unwrap_or(0)))
    }

    // ==============================================
    // S189-Fase-1: unified-engine public API coverage
    // (albums / artists / playlists / playlist-tracks)
    // ==============================================

    /// Throttled GET against the public API returning raw JSON.
    /// Every call goes through the GLOBAL_RATE_LIMITER with the deezer profile
    /// (50 requests / 5 s) — Fase-0 item: the laggard services never throttled.
    async fn public_get_json(
        &self,
        path: &str,
        index: i32,
        limit: i32,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}{}", self.public_api_base, path);
        let text = self
            .public_get_text("collection page", &url, index, limit)
            .await?;

        let json: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Deezer parse error: {}", e))?;
        if let Some(err) = json.get("error").filter(|e| !e.is_null()) {
            if err.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                return Err(format!("Deezer API error payload: {}", err));
            }
        }
        Ok(json)
    }

    /// User's saved albums (public API, paginated). Returns (albums, total).
    pub async fn get_user_albums_public(
        &self,
        user_id: &str,
        index: i32,
        limit: i32,
    ) -> Result<(Vec<DeezerAlbumSummary>, i64), String> {
        #[derive(Deserialize)]
        struct RawAlbum {
            id: i64,
            title: String,
            #[serde(default)]
            nb_tracks: Option<i32>,
            #[serde(default)]
            cover_medium: Option<String>,
            #[serde(default)]
            cover: Option<String>,
            #[serde(default)]
            artist: Option<PublicArtist>,
        }
        #[derive(Deserialize)]
        struct PublicArtist {
            // Campo del contrato de la API pública de Deezer: lo puebla la
            // deserialización de la respuesta, no el código Rust.
            #[allow(dead_code)]
            id: i64,
            name: String,
        }
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            data: Option<Vec<RawAlbum>>,
            #[serde(default)]
            total: Option<i64>,
        }

        let json = self
            .public_get_json(&format!("/user/{}/albums", user_id), index, limit)
            .await?;
        let page: Page = serde_json::from_value(json)
            .map_err(|e| format!("Deezer albums parse error: {}", e))?;
        let albums = page
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|a| DeezerAlbumSummary {
                id: a.id.to_string(),
                title: a.title,
                nb_tracks: a.nb_tracks,
                cover: a.cover_medium.or(a.cover),
                artist_name: a.artist.map(|ar| ar.name),
            })
            .collect();
        Ok((albums, page.total.unwrap_or(0)))
    }

    /// Full track list of an album (public /album/{id}; tracks embed isrc).
    pub async fn get_album_tracks_public(
        &self,
        album_id: &str,
    ) -> Result<Vec<DeezerTrack>, String> {
        #[derive(Deserialize)]
        struct RawAlbum {
            #[serde(default)]
            tracks: Option<RawTracks>,
        }
        #[derive(Deserialize)]
        struct RawTracks {
            #[serde(default)]
            data: Vec<PublicTrack>,
        }
        #[derive(Deserialize)]
        struct PublicTrack {
            id: i64,
            title: String,
            #[serde(default)]
            duration: Option<i64>,
            #[serde(default)]
            isrc: Option<String>,
            #[serde(default)]
            artist: Option<PublicArtist>,
            #[serde(default)]
            album: Option<PublicAlbumRef>,
        }
        #[derive(Deserialize)]
        struct PublicArtist {
            name: String,
        }
        #[derive(Deserialize)]
        struct PublicAlbumRef {
            #[serde(default)]
            title: Option<String>,
        }

        let json = self
            .public_get_json(&format!("/album/{}", album_id), 0, 0)
            .await?;
        let raw: RawAlbum =
            serde_json::from_value(json).map_err(|e| format!("Deezer album parse error: {}", e))?;
        Ok(raw
            .tracks
            .map(|t| t.data)
            .unwrap_or_default()
            .into_iter()
            .map(|t| DeezerTrack {
                id: t.id.to_string(),
                title: t.title,
                duration: t.duration.unwrap_or(0).to_string(),
                isrc: t.isrc,
                artist_name: t.artist.map(|a| a.name),
                album_title: t.album.and_then(|a| a.title),
            })
            .collect())
    }

    /// User's followed artists (public API, paginated). Returns ((id, name), total).
    pub async fn get_user_artists_public(
        &self,
        user_id: &str,
        index: i32,
        limit: i32,
    ) -> Result<(Vec<(String, String)>, i64), String> {
        #[derive(Deserialize)]
        struct RawArtist {
            id: i64,
            name: String,
        }
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            data: Option<Vec<RawArtist>>,
            #[serde(default)]
            total: Option<i64>,
        }

        let json = self
            .public_get_json(&format!("/user/{}/artists", user_id), index, limit)
            .await?;
        let page: Page = serde_json::from_value(json)
            .map_err(|e| format!("Deezer artists parse error: {}", e))?;
        let artists = page
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a.id.to_string(), a.name))
            .collect();
        Ok((artists, page.total.unwrap_or(0)))
    }

    /// User's playlists (public API, paginated). Returns (playlists, total).
    pub async fn get_user_playlists_public(
        &self,
        user_id: &str,
        index: i32,
        limit: i32,
    ) -> Result<(Vec<DeezerPlaylistSummary>, i64), String> {
        #[derive(Deserialize)]
        struct RawPlaylist {
            id: i64,
            title: String,
            #[serde(default)]
            nb_tracks: Option<i32>,
            #[serde(default)]
            public: Option<bool>,
            #[serde(default)]
            collaborative: Option<bool>,
            #[serde(default)]
            description: Option<String>,
            #[serde(default)]
            picture_medium: Option<String>,
            #[serde(default)]
            picture: Option<String>,
        }
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            data: Option<Vec<RawPlaylist>>,
            #[serde(default)]
            total: Option<i64>,
        }

        let json = self
            .public_get_json(&format!("/user/{}/playlists", user_id), index, limit)
            .await?;
        let page: Page = serde_json::from_value(json)
            .map_err(|e| format!("Deezer playlists parse error: {}", e))?;
        let playlists = page
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|p| DeezerPlaylistSummary {
                id: p.id.to_string(),
                title: p.title,
                nb_tracks: p.nb_tracks,
                is_public: p.public,
                is_collaborative: p.collaborative,
                description: p.description,
                cover: p.picture_medium.or(p.picture),
            })
            .collect();
        Ok((playlists, page.total.unwrap_or(0)))
    }

    /// Tracks of a playlist (public API, paginated). Returns (tracks, total).
    pub async fn get_playlist_tracks_public(
        &self,
        playlist_id: &str,
        index: i32,
        limit: i32,
    ) -> Result<(Vec<DeezerTrack>, i64), String> {
        #[derive(Deserialize)]
        struct PublicTrack {
            id: i64,
            title: String,
            #[serde(default)]
            duration: Option<i64>,
            #[serde(default)]
            isrc: Option<String>,
            #[serde(default)]
            artist: Option<PublicArtist>,
            #[serde(default)]
            album: Option<PublicAlbumRef>,
        }
        #[derive(Deserialize)]
        struct PublicArtist {
            name: String,
        }
        #[derive(Deserialize)]
        struct PublicAlbumRef {
            #[serde(default)]
            title: Option<String>,
        }
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            data: Option<Vec<PublicTrack>>,
            #[serde(default)]
            total: Option<i64>,
        }

        let json = self
            .public_get_json(&format!("/playlist/{}/tracks", playlist_id), index, limit)
            .await?;
        let page: Page = serde_json::from_value(json)
            .map_err(|e| format!("Deezer playlist tracks parse error: {}", e))?;
        let tracks = page
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|t| DeezerTrack {
                id: t.id.to_string(),
                title: t.title,
                duration: t.duration.unwrap_or(0).to_string(),
                isrc: t.isrc,
                artist_name: t.artist.map(|a| a.name),
                album_title: t.album.and_then(|a| a.title),
            })
            .collect();
        Ok((tracks, page.total.unwrap_or(0)))
    }

    /// Import all favorites to database
    pub async fn import_library(
        &mut self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<super::ImportResult, String> {
        // Initialize first to get user_id
        // El tipo de error se aplana a String como antes: esta ruta no decide
        // si la credencial está revocada, solo propaga el mensaje.
        self.init().await.map_err(|e| e.to_string())?;

        let user_id = self.user_id.clone().ok_or("User ID not available")?;

        let mut offset = 0;
        let limit = 100;
        let mut imported = 0;
        let mut skipped = 0;

        let deezer_service_id = self.get_service_id(db, "deezer").await?;

        loop {
            // Use public API instead of gw-light (more reliable)
            let (tracks, _) = self.get_favorites_public(&user_id, offset, limit).await?;

            if tracks.is_empty() {
                break;
            }

            for track in &tracks {
                // Get or create artist
                let artist_name = track.artist_name.clone().unwrap_or_default();
                let artist_id = self.get_or_create_artist(db, &artist_name).await?;

                // Get or create album (if present)
                let album_id = if let Some(ref album_title) = track.album_title {
                    Some(
                        self.get_or_create_album_by_title(db, album_title, artist_id)
                            .await?,
                    )
                } else {
                    None
                };

                // Get or create track
                let track_id = self.get_or_create_track(db, track, album_id).await?;
                // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
                // se le liga y no queda vacía (reglas #44 para el disco original).
                if let Some(album_db_id) = album_id {
                    crate::services::orphan_albums::settle_imported_track_album(
                        db,
                        track_id,
                        album_db_id,
                        false,
                    )
                    .await?;
                }

                // Link artist to track
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                )
                .bind(track_id)
                .bind(artist_id)
                .execute(db)
                )
                .await;

                // Add to library entry
                let result = sqlx::query(
                    "INSERT OR IGNORE INTO library_entries (account_id, track_id, is_liked) VALUES (?, ?, 1)"
                )
                .bind(account_id)
                .bind(track_id)
                .execute(db)
                .await
                .map_err(|e| format!("DB error: {}", e))?;

                if result.rows_affected() > 0 {
                    imported += 1;
                } else {
                    skipped += 1;
                }

                // Add track source (Deezer provides up to FLAC quality)
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    r#"
                    INSERT OR REPLACE INTO track_sources
                    (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available)
                    VALUES (?, ?, ?, 'FLAC', 16, 44100, 1)
                    "#
                )
                .bind(track_id)
                .bind(deezer_service_id)
                .bind(&track.id)
                .execute(db)
                )
                .await;
            }

            offset += limit;

            tracing::info!("Deezer import: {} imported so far...", imported);

            if tracks.len() < limit as usize {
                break;
            }
        }

        Ok(super::ImportResult { imported, skipped })
    }

    pub async fn get_service_id(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        let row: (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = ?")
            .bind(name)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Service not found: {}", e))?;
        Ok(row.0)
    }

    pub async fn get_or_create_artist(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        if let Ok(row) = sqlx::query_as::<_, (i64,)>("SELECT id FROM artists WHERE name = ?")
            .bind(name)
            .fetch_one(db)
            .await
        {
            return Ok(row.0);
        }

        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                .bind(name)
                .fetch_one(db)
                .await
                .map_err(|e| format!("Insert failed: {}", e))?;

        Ok(artist_id)
    }

    pub async fn get_or_create_album_by_title(
        &self,
        db: &SqlitePool,
        title: &str,
        primary_artist_id: i64,
    ) -> Result<i64, String> {
        // Try to find existing by title
        if let Ok(row) = sqlx::query_as::<_, (i64,)>("SELECT id FROM albums WHERE title = ?")
            .bind(title)
            .fetch_one(db)
            .await
        {
            return Ok(row.0);
        }

        // Create new album
        let album_id: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
                .bind(title)
                .fetch_one(db)
                .await
                .map_err(|e| format!("Album insert failed: {}", e))?;

        // Link album to artist
        let _ = crate::db::write_or_log("get_or_create_album_by_title", sqlx::query(
            "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)"
        )
        .bind(album_id)
        .bind(primary_artist_id)
        .execute(db)
        )
        .await;

        Ok(album_id)
    }

    pub async fn get_or_create_track(
        &self,
        db: &SqlitePool,
        track: &DeezerTrack,
        album_id: Option<i64>,
    ) -> Result<i64, String> {
        // Try to find by ISRC
        let isrc = crate::services::library_values::canonical_isrc(track.isrc.as_deref());
        if let Some(ref isrc) = isrc {
            if let Ok(row) =
                sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc IN (?, ?) LIMIT 1")
                    .bind(isrc)
                    .bind(track.isrc.as_deref())
                    .fetch_one(db)
                    .await
            {
                // Update album_id if not set
                if album_id.is_some() {
                    let _ = crate::db::write_or_log(
                        "get_or_create_track",
                        sqlx::query(
                            "UPDATE tracks SET album_id = ? WHERE id = ? AND album_id IS NULL",
                        )
                        .bind(album_id)
                        .bind(row.0)
                        .execute(db),
                    )
                    .await;
                }
                return Ok(row.0);
            }
        }

        // Parse duration
        let duration_ms: i64 = track.duration.parse::<i64>().unwrap_or(0) * 1000;

        // Create new track with album_id
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, duration_ms, isrc) VALUES (?, ?, ?, ?) RETURNING id",
        )
        .bind(&track.title)
        .bind(album_id)
        .bind(duration_ms)
        .bind(&isrc)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Insert failed: {}", e))?;

        Ok(track_id)
    }

    /// Search for tracks by query string using public API
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<DeezerSearchResult>, String> {
        let url = format!("{}/search/track", DEEZER_PUBLIC_API);

        let response = self
            .client
            .get(&url)
            .query(&[("q", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| format!("Search request failed: {}", e))?;

        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(format!(
                "Deezer search failed ({}): {}",
                status,
                &text[..text.len().min(200)]
            ));
        }

        #[derive(Deserialize)]
        struct SearchResponse {
            data: Option<Vec<SearchTrack>>,
        }

        #[derive(Deserialize)]
        struct SearchTrack {
            id: i64,
            title: String,
            duration: i32,
            #[serde(default)]
            isrc: Option<String>,
            artist: Option<SearchArtist>,
            album: Option<SearchAlbum>,
        }

        #[derive(Deserialize)]
        struct SearchArtist {
            name: String,
        }

        #[derive(Deserialize)]
        struct SearchAlbum {
            title: String,
        }

        let search_resp: SearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Parse search response: {}", e))?;

        let results = search_resp
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|t| DeezerSearchResult {
                track_id: t.id.to_string(),
                title: t.title,
                artist: t.artist.map(|a| a.name).unwrap_or_default(),
                album: t.album.map(|a| a.title),
                isrc: t.isrc,
                duration_ms: (t.duration as i64) * 1000,
            })
            .collect();

        Ok(results)
    }

    /// Search for a track by ISRC code
    pub async fn search_by_isrc(&self, isrc: &str) -> Result<Option<DeezerSearchResult>, String> {
        let results = self.search_track(isrc, 5).await?;
        let match_result = results.into_iter().find(|r| {
            r.isrc
                .as_ref()
                .map(|i| i.eq_ignore_ascii_case(isrc))
                .unwrap_or(false)
        });
        Ok(match_result)
    }

    /// Match a track by metadata
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<DeezerSearchResult>, String> {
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

    /// Add a track to user's favorites
    /// Note: Deezer requires OAuth token, not just ARL cookie for write operations
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        self.favorite_song("favorite_song.add", track_id).await
    }

    /// Remove a track from user's favorites (mirror of [`Self::add_to_favorites`])
    pub async fn remove_from_favorites(&self, track_id: &str) -> Result<(), String> {
        self.favorite_song("favorite_song.remove", track_id).await
    }

    /// Shared write path for the gw-light `favorite_song.*` endpoints: the same
    /// token/cookie handshake, the shared rate-limit profile and the shared
    /// transient-error criterion, whatever the direction of the change.
    async fn favorite_song(&self, method: &str, track_id: &str) -> Result<(), String> {
        let api_token = self.api_token.as_ref().ok_or("Not initialized")?;

        let max_attempts = crate::services::network_settings::max_attempts(3);
        let mut last_error = String::new();

        for attempt in 0..max_attempts {
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("deezer")
                .await;

            let response = self
                .client
                .post(&self.api_base)
                .query(&[
                    ("method", method),
                    ("api_version", "1.0"),
                    ("api_token", api_token.as_str()),
                ])
                .header("Cookie", format!("arl={}", self.arl))
                .json(&serde_json::json!({
                    "SNG_ID": track_id
                }))
                .send()
                .await;

            match response {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        tracing::info!("Deezer {} applied to track {}", method, track_id);
                        return Ok(());
                    } else if crate::services::http_retry::is_transient_status(status) {
                        crate::services::rate_limiter::penalize_on_rate_limit(
                            "deezer",
                            status,
                            resp.headers(),
                        )
                        .await;
                        let text = resp.text().await.unwrap_or_default();
                        last_error =
                            format!("API error ({}): {}", status, &text[..text.len().min(100)]);
                        tracing::warn!(
                            "Deezer {} attempt {} failed ({}), retrying...",
                            method,
                            attempt + 1,
                            status
                        );
                    } else {
                        let text = resp.text().await.unwrap_or_default();
                        return Err(format!(
                            "Deezer {} failed ({}): {}",
                            method,
                            status,
                            &text[..text.len().min(200)]
                        ));
                    }
                }
                Err(e) => {
                    last_error = format!("Request failed: {}", e);
                    tracing::warn!(
                        "Deezer {} attempt {} failed: {}, retrying...",
                        method,
                        attempt + 1,
                        e
                    );
                }
            }

            if attempt + 1 < max_attempts {
                let delay = 500 * (1 << attempt);
                tokio::time::sleep(crate::services::network_settings::delay(
                    tokio::time::Duration::from_millis(delay),
                ))
                .await;
            }
        }

        Err(format!(
            "Deezer {} failed after {} attempts: {}",
            method, max_attempts, last_error
        ))
    }
}

/// Search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct DeezerSearchResult {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
}
