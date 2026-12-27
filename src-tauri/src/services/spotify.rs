//! Spotify service - OAuth and library import
//!
//! Handles Spotify authentication and importing liked songs.

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Deserializer, Serialize};
use sqlx::SqlitePool;

/// Base de la API de Spotify (sin barra final). Producción por defecto; los
/// tests de regresión la sustituyen con [`SpotifyClient::with_api_base`].
pub const SPOTIFY_API_BASE: &str = "https://api.spotify.com/v1";

/// Base alternativa para los tests del brazo de sincronización, que construye su
/// propio cliente (mismo molde que `SYNCIFY_QOBUZ_API_BASE`).
pub const SPOTIFY_API_BASE_ENV: &str = "SYNCIFY_SPOTIFY_API_BASE";

/// Helper to deserialize null as empty Vec (Spotify sometimes returns null for arrays)
fn deserialize_null_as_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let opt: Option<Vec<T>> = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Helper to deserialize null as empty String (Spotify sometimes returns null for string fields)
fn deserialize_null_as_empty_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let opt: Option<String> = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Spotify OAuth configuration
#[derive(Debug, Clone)]
pub struct SpotifyConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

// ═══════════════════════════════════════════════════════
// SPRINT S196: CREDENTIALS RESOLUTION (DB settings > env)
// ═══════════════════════════════════════════════════════

/// Redirect URI the packaged app's OAuth WebView flow binds and expects.
/// Users must register EXACTLY this URI in their Spotify dashboard app;
/// the Accounts view shows it read-only with a copy button.
pub const SPOTIFY_DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";

/// Spotify API credentials persisted by the user from the UI (settings table).
///
/// Unlike OAuth *account* tokens (encrypted in `accounts.credentials_json`),
/// these are the developer-dashboard API credentials shared by every account.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotifyApiCredentials {
    pub client_id: String,
    pub client_secret: String,
    /// None / empty → fall back to [`SPOTIFY_DEFAULT_REDIRECT_URI`].
    pub redirect_uri: Option<String>,
}

/// Process-wide cache of the DB-stored API credentials.
///
/// Hydrated by `commands::settings` whenever the keys are saved or read, and
/// refreshed on every backend resolution. It exists so sync-free code paths
/// that only have `SpotifyConfig::from_env()` available (e.g. the auth WebView
/// command) still resolve BD-settings first without needing a pool handle.
static DB_SPOTIFY_CREDENTIALS: std::sync::RwLock<Option<SpotifyApiCredentials>> =
    std::sync::RwLock::new(None);

/// Replace the cached DB-stored API credentials (`None` clears them).
pub fn set_cached_spotify_credentials(creds: Option<SpotifyApiCredentials>) {
    if let Ok(mut guard) = DB_SPOTIFY_CREDENTIALS.write() {
        *guard = creds;
    }
}

/// Snapshot of the currently cached DB-stored API credentials, if any.
pub fn cached_spotify_credentials() -> Option<SpotifyApiCredentials> {
    DB_SPOTIFY_CREDENTIALS
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Spotify access token response
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyTokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: i64,
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Spotify user profile
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyUser {
    pub id: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
}

/// Spotify track from API
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyTrack {
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub name: String,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub external_ids: Option<SpotifyExternalIds>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    pub artists: Vec<SpotifyArtist>,
    #[serde(default)]
    pub album: Option<SpotifyAlbum>,
    #[serde(default)]
    pub popularity: Option<i32>,
    #[serde(default)]
    pub track_number: Option<i32>,
    #[serde(default)]
    pub disc_number: Option<i32>,
    #[serde(default)]
    pub preview_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyExternalIds {
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub upc: Option<String>,
    #[serde(default)]
    pub ean: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyArtist {
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyAlbum {
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub name: String,
    #[serde(default)]
    pub album_type: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub total_tracks: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    pub images: Vec<SpotifyImage>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub external_ids: Option<SpotifyExternalIds>,
    // S198: saved-album payloads (/me/albums) carry the artist list; needed to
    // link album_artists when materializing favorite albums.
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    pub artists: Vec<SpotifyArtist>,
    #[serde(default)]
    pub tracks: Option<SpotifyPaginated<SpotifyTrack>>,
}

impl SpotifyAlbum {
    /// Artista con el que se guarda un álbum favorito (#488): el artista real,
    /// y Various Artists solo para recopilaciones. Con Various Artists para
    /// todos, la búsqueda título + artista no encontraba el álbum ya importado
    /// y creaba un stub vacío.
    pub fn favorite_artist_name(&self) -> String {
        match self.artists.first() {
            Some(artist) if !self.is_compilation() && !artist.name.trim().is_empty() => {
                artist.name.clone()
            }
            _ => "Various Artists".to_string(),
        }
    }

    /// Returns true if this album represents a compilation or multi-artist release.
    /// `album_type == "compilation"` solo cuenta si el álbum no trae un único
    /// artista propio: Spotify marca así los «best of» de un solo artista, y
    /// tratarlos como Various Artists fundía todos los «The Best Of» en una
    /// fila (#488). Varios artistas sin ese tipo son una colaboración, no un
    /// recopilatorio (#890, decisión del dueño del 2026-12-25).
    pub fn is_compilation(&self) -> bool {
        let single_named_artist = self.artists.first().is_some_and(|first| {
            self.artists
                .iter()
                .all(|a| a.name.eq_ignore_ascii_case(&first.name))
        });
        (self
            .album_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("compilation"))
            .unwrap_or(false)
            && !single_named_artist)
            || self
                .artists
                .iter()
                .any(|a| syncify_core_domain::metadata::is_various_artists_variant(&a.name))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[allow(dead_code)] // Payload de la API de Spotify; se deserializa íntegra aunque el código solo lea `url`.
pub struct SpotifyImage {
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub url: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifySavedTrack {
    pub added_at: String,
    pub track: SpotifyTrack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifySavedAlbum {
    pub added_at: String,
    pub album: SpotifyAlbum,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyFollowedArtistsResponse {
    pub artists: SpotifyArtistsCursorPaginated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)] // Fila paginada de la API de Spotify; se deserializa íntegra aunque el código solo lea `items`.
pub struct SpotifyArtistsCursorPaginated {
    pub items: Vec<SpotifyArtist>,
    pub next: Option<String>,
    pub total: Option<i32>,
    pub cursors: Option<SpotifyCursor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyCursor {
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyPaginated<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
    pub total: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyAlbumsResponse {
    pub albums: Vec<Option<SpotifyAlbum>>,
}

/// Spotify playlist from API
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyPlaylist {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default)]
    pub collaborative: bool,
    #[serde(default)]
    pub owner: Option<SpotifyPlaylistOwner>,
    #[serde(default)]
    pub tracks: Option<SpotifyPlaylistTracks>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    pub images: Vec<SpotifyImage>,
    /// Huella de la playlist (A-02): Spotify la publica en cada playlist.
    #[serde(default)]
    pub snapshot_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[allow(dead_code)] // Payload de la API de Spotify; se deserializa íntegra aunque el código solo lea `display_name`.
pub struct SpotifyPlaylistOwner {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpotifyPlaylistTracks {
    #[serde(default)]
    pub total: i32,
}

/// Playlist track item from API
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyPlaylistItem {
    #[serde(default)]
    pub added_at: Option<String>,
    #[serde(default)]
    pub track: Option<SpotifyTrack>,
}

/// Default scopes for Syncify
pub const SPOTIFY_SCOPES: &[&str] = &[
    "user-library-read",
    "user-library-modify",
    "user-read-private",
    "user-read-email",
    "playlist-read-private",
    "playlist-read-collaborative",
    // S189-F2: /me/following (followed artists) requires user-follow-read;
    // tokens granted without it get 403 "Insufficient client scope" on that
    // endpoint.
    "user-follow-read",
    // Seguir o dejar de seguir artistas (corazón de artista).
    "user-follow-modify",
    // #888: enviar playlists a la cuenta. Un token emitido antes de pedirlos
    // recibe 403 y hay que volver a conectar la cuenta.
    "playlist-modify-private",
    "playlist-modify-public",
];

/// Scopes sin los que Spotify rechaza crear o cambiar una playlist.
pub const SPOTIFY_PLAYLIST_WRITE_SCOPES: &[&str] =
    &["playlist-modify-private", "playlist-modify-public"];

/// Si el `scope` guardado con la credencial permite escribir playlists. Las
/// credenciales anteriores a #888 no guardaban el scope porque Syncify no pedía
/// este permiso: la ausencia equivale a «no concedido».
pub fn spotify_can_write_playlists(credentials: &serde_json::Value) -> bool {
    let granted: Vec<&str> = credentials["scope"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    SPOTIFY_PLAYLIST_WRITE_SCOPES
        .iter()
        .all(|scope| granted.contains(scope))
}

/// Si el `scope` guardado permite seguir artistas. Sin `scope` guardado, no:
/// esas credenciales son anteriores a pedirlo.
pub fn spotify_can_follow(credentials: &serde_json::Value) -> bool {
    credentials["scope"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .any(|scope| scope == "user-follow-modify")
}

/// Scope guardado con la credencial de la cuenta (`account_id` 0: la única que
/// haya de Spotify).
async fn stored_scope(db: &SqlitePool, account_id: i64) -> Option<String> {
    let encrypted: String = sqlx::query_scalar(
        "SELECT credentials_json FROM accounts
         WHERE id = ?1
            OR (?1 <= 0 AND service_id = (SELECT id FROM services WHERE name = 'spotify'))
         LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()?;
    let credentials: serde_json::Value =
        serde_json::from_str(&crate::crypto::decrypt(&encrypted).ok()?).ok()?;
    credentials["scope"].as_str().map(str::to_string)
}

impl SpotifyConfig {
    /// Single constructor from explicit parts. `redirect_uri` that is None or
    /// blank falls back to [`SPOTIFY_DEFAULT_REDIRECT_URI`].
    pub fn from_parts(
        client_id: String,
        client_secret: String,
        redirect_uri: Option<String>,
    ) -> Self {
        let redirect_uri = redirect_uri
            .map(|uri| uri.trim().to_string())
            .filter(|uri| !uri.is_empty())
            .unwrap_or_else(|| SPOTIFY_DEFAULT_REDIRECT_URI.to_string());
        Self {
            client_id,
            client_secret,
            redirect_uri,
        }
    }

    /// Resolve the API credentials with the canonical priority:
    /// 1. DB settings (`spotify_client_id` / `spotify_client_secret` / `spotify_redirect_uri`),
    ///    via the process-wide cache hydrated by `commands::settings`;
    /// 2. environment variables (dev compatibility).
    ///
    /// Kept named `from_env` for call-site compatibility: this is the one and
    /// only place in the codebase where the SPOTIFY_*/SPOTIPY_* env vars are
    /// read, and it always prefers user-configured DB credentials so packaged
    /// builds (which never see a .env) work once configured from the UI.
    pub fn from_env() -> Result<Self, String> {
        if let Some(creds) = cached_spotify_credentials() {
            return Ok(Self::from_parts(
                creds.client_id,
                creds.client_secret,
                creds.redirect_uri,
            ));
        }

        Ok(Self::from_parts(
            std::env::var("SPOTIFY_CLIENT_ID")
                .or_else(|_| std::env::var("SPOTIPY_CLIENT_ID"))
                .map_err(|_| "SPOTIFY_CLIENT_ID not set")?,
            std::env::var("SPOTIFY_CLIENT_SECRET")
                .or_else(|_| std::env::var("SPOTIPY_CLIENT_SECRET"))
                .map_err(|_| "SPOTIFY_CLIENT_SECRET not set")?,
            std::env::var("SPOTIFY_REDIRECT_URI")
                .or_else(|_| std::env::var("SPOTIPY_REDIRECT_URI"))
                .ok(),
        ))
    }

    /// Generate the authorization URL
    pub fn auth_url(&self, scopes: &[&str]) -> String {
        let scope = scopes.join(" ");
        format!(
            "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&scope={}",
            self.client_id,
            urlencoding::encode(&self.redirect_uri),
            urlencoding::encode(&scope)
        )
    }

    /// Exchange authorization code for access token
    pub async fn exchange_code(&self, code: &str) -> Result<SpotifyTokenResponse, String> {
        let client = Client::new();

        let params = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.redirect_uri),
        ];

        let response = client
            .post("https://accounts.spotify.com/api/token")
            .basic_auth(&self.client_id, Some(&self.client_secret))
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if !response.status().is_success() {
            let error = response.text().await.unwrap_or_default();
            return Err(format!("Token exchange failed: {}", error));
        }

        response
            .json::<SpotifyTokenResponse>()
            .await
            .map_err(|e| format!("Failed to parse response: {}", e))
    }

    /// Refresh an expired access token using the refresh token
    pub async fn refresh_access_token(
        &self,
        refresh_token: &str,
    ) -> Result<SpotifyTokenResponse, String> {
        let client = Client::new();

        let params = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];

        tracing::info!("Refreshing Spotify access token...");

        let response = client
            .post("https://accounts.spotify.com/api/token")
            .basic_auth(&self.client_id, Some(&self.client_secret))
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Refresh request failed: {}", e))?;

        if !response.status().is_success() {
            let status = response.status();
            let error = response.text().await.unwrap_or_default();
            tracing::error!("Token refresh failed ({}): {}", status, error);
            return Err(format!("Token refresh failed ({}): {}", status, error));
        }

        let token_response = response
            .json::<SpotifyTokenResponse>()
            .await
            .map_err(|e| format!("Failed to parse refresh response: {}", e))?;

        tracing::info!("Spotify token refreshed successfully");
        Ok(token_response)
    }
}

use crate::services::http_retry::{HttpRetryPolicy, RetryDecision};
use crate::services::rate_limiter::RateLimiter;
use std::sync::Arc;
use std::time::SystemTime;

/// Spotify API client
pub struct SpotifyClient {
    pub client: Client,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
    pub config: Option<SpotifyConfig>,
    pub rate_limiter: Arc<RateLimiter>,
    pub retry_policy: Arc<HttpRetryPolicy>,
    /// Base de la API. Producción por defecto; los tests de regresión la
    /// apuntan a un servidor local para ejercitar paginación y 429 sin red.
    pub api_base: String,
}

impl SpotifyClient {
    pub fn new(access_token: String, refresh_token: Option<String>, expires_at: i64) -> Self {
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

        Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .default_headers(headers)
                .build()
                .unwrap_or_else(|_| Client::new()),
            access_token,
            refresh_token,
            expires_at,
            config: SpotifyConfig::from_env().ok(),
            rate_limiter: Arc::new(RateLimiter::new()),
            retry_policy: Arc::new(HttpRetryPolicy::configured()),
            api_base: std::env::var(SPOTIFY_API_BASE_ENV)
                .ok()
                .map(|base| base.trim().trim_end_matches('/').to_string())
                .filter(|base| !base.is_empty())
                .unwrap_or_else(|| SPOTIFY_API_BASE.to_string()),
        }
    }

    /// Base de la API para tests de regresión contra un servidor local.
    /// Producción nunca la llama.
    #[allow(dead_code)] // La ejercitan los tests del adaptador; el bin no la construye.
    pub fn with_api_base(mut self, api_base: String) -> Self {
        self.api_base = api_base;
        self
    }

    /// Ensure the access token is valid, refreshing if necessary
    pub async fn ensure_token_valid(
        &mut self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<(), String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        if now >= (self.expires_at - 300) {
            if let Some(rt) = &self.refresh_token {
                if let Some(config) = &self.config {
                    tracing::info!("Spotify: Token expiring soon, refreshing...");
                    match config.refresh_access_token(rt).await {
                        Ok(new_auth) => {
                            let now_new = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs() as i64;

                            self.access_token = new_auth.access_token.clone();
                            self.expires_at = now_new + new_auth.expires_in;
                            if let Some(new_rt) = new_auth.refresh_token {
                                self.refresh_token = Some(new_rt);
                            }

                            // Spotify omite `scope` si no cambió: perderlo haría creer
                            // que la cuenta no puede escribir playlists.
                            let scope = match new_auth.scope {
                                Some(scope) => Some(scope),
                                None => stored_scope(db, account_id).await,
                            };

                            // Persist new token in accounts.credentials_json
                            let updated_creds = serde_json::json!({
                                "token_type": "Bearer",
                                "access_token": self.access_token,
                                "refresh_token": self.refresh_token,
                                "expires_at": self.expires_at,
                                "scope": scope
                            });
                            let encrypted = crate::crypto::encrypt(&updated_creds.to_string())
                                .map_err(|e| format!("Encryption error: {}", e))?;

                            let _ = if account_id > 0 {
                                sqlx::query(
                                    "UPDATE accounts SET credentials_json = ?, credentials_invalid = 0, invalid_reason = NULL, last_auth_error = NULL WHERE id = ?"
                                )
                                .bind(&encrypted)
                                .bind(account_id)
                                .execute(db)
                                .await
                            } else {
                                sqlx::query(
                                    "UPDATE accounts SET credentials_json = ?, credentials_invalid = 0, invalid_reason = NULL, last_auth_error = NULL WHERE service_id = (SELECT id FROM services WHERE name = 'spotify')"
                                )
                                .bind(&encrypted)
                                .execute(db)
                                .await
                            };

                            tracing::info!("Spotify: Token refreshed successfully");
                        }
                        Err(e) => return Err(format!("Token refresh failed: {}", e)),
                    }
                } else {
                    // Sin SpotifyConfig no se puede refrescar: decirlo en voz
                    // alta en vez de devolver Ok(()) y seguir usando un token
                    // caducado hasta que la API conteste 401 (que sí marca la
                    // cuenta como inválida y obliga a re-loguear).
                    tracing::warn!(
                        "Spotify: token expired and no SpotifyConfig available to refresh it"
                    );
                    return Err(
                        "Token expired and no refresh configuration available (SPOTIFY_CLIENT_ID/SPOTIFY_CLIENT_SECRET)".to_string(),
                    );
                }
            } else {
                // Token caducado sin refresh_token: el cliente no puede
                // recuperarlo solo. Antes devolvía Ok(()) y el 401 posterior
                // invalidaba la cuenta; ahora el fallo es explícito y el
                // clasificador lo distingue de un rechazo real del proveedor.
                tracing::warn!("Spotify: token expired and no refresh_token stored");
                return Err("Token expired and no refresh_token is stored".to_string());
            }
        }
        Ok(())
    }

    /// Raw `GET /me` body. Used by the subscription reader to read the
    /// `product` (plan) field without dropping unknown fields.
    pub async fn get_me_raw(&self) -> Result<serde_json::Value, String> {
        let response = self
            .client
            .get(format!("{}/me", self.api_base))
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Spotify profile request failed: HTTP {status}"));
        }
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| format!("Failed to parse Spotify profile: {}", e))
    }

    /// Get current user profile
    pub async fn get_current_user(&self) -> Result<SpotifyUser, String> {
        let response = self
            .client
            .get(format!("{}/me", self.api_base))
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "Spotify API error ({}): failed to get user profile",
                status
            ));
        }

        response
            .json::<SpotifyUser>()
            .await
            .map_err(|e| format!("Failed to parse: {}", e))
    }

    /// Get user's liked songs (paginated) with rate limit handling
    pub async fn get_saved_tracks(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<SpotifyPaginated<SpotifySavedTrack>, String> {
        self.get_saved_tracks_with_retry(offset, limit, 3).await
    }

    /// Get user's liked songs with retry logic for rate limits
    async fn get_saved_tracks_with_retry(
        &self,
        offset: i32,
        limit: i32,
        _max_retries: u32,
    ) -> Result<SpotifyPaginated<SpotifySavedTrack>, String> {
        let url = format!(
            "{}/me/tracks?offset={}&limit={}",
            self.api_base, offset, limit
        );

        let mut retries = 0;
        loop {
            // 1. Dispatch control via RateLimiter
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            let headers = response.headers().clone();

            // 2. Response evaluation via HttpRetryPolicy
            let decision = self.retry_policy.evaluate_response(
                &reqwest::Method::GET,
                status,
                &headers,
                retries,
                false,
                false, // is_cancelled
                SystemTime::now(),
            );

            match decision {
                RetryDecision::Success => {
                    return response
                        .json()
                        .await
                        .map_err(|e| format!("Parse error: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tracing::warn!(
                        "Spotify rate limited / transient error at offset {}, retrying in {:?} (attempt {})",
                        offset,
                        delay,
                        retries + 1
                    );
                    tokio::time::sleep(delay).await;
                    retries += 1;
                    continue;
                }
                RetryDecision::DoNotRetry(msg) => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(format!(
                        "Spotify API error ({}): {} - {}",
                        status, msg, body
                    ));
                }
                RetryDecision::MaxRetriesExceeded => {
                    return Err("Spotify API: Max retries exceeded".into());
                }
            }
        }
    }

    /// Get user's saved albums (paginated)
    pub async fn get_saved_albums(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<SpotifyPaginated<SpotifySavedAlbum>, String> {
        let url = format!(
            "{}/me/albums?offset={}&limit={}",
            self.api_base, offset, limit
        );

        let mut retries = 0;
        loop {
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            let headers = response.headers().clone();

            let decision = self.retry_policy.evaluate_response(
                &reqwest::Method::GET,
                status,
                &headers,
                retries,
                false,
                false,
                SystemTime::now(),
            );

            match decision {
                RetryDecision::Success => {
                    return response
                        .json()
                        .await
                        .map_err(|e| format!("Parse error: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tokio::time::sleep(delay).await;
                    retries += 1;
                    continue;
                }
                RetryDecision::DoNotRetry(msg) => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(format!(
                        "Spotify API error ({}): {} - {}",
                        status, msg, body
                    ));
                }
                RetryDecision::MaxRetriesExceeded => {
                    return Err("Spotify API: Max retries exceeded".into());
                }
            }
        }
    }

    /// Get tracks in a Spotify album (paginated)
    pub async fn get_album_tracks(
        &self,
        album_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<SpotifyPaginated<SpotifyTrack>, String> {
        let url = format!(
            "{}/albums/{}/tracks?offset={}&limit={}",
            self.api_base,
            urlencoding::encode(album_id),
            offset,
            limit
        );

        let mut retries = 0;
        loop {
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            let headers = response.headers().clone();

            let decision = self.retry_policy.evaluate_response(
                &reqwest::Method::GET,
                status,
                &headers,
                retries,
                false,
                false,
                SystemTime::now(),
            );

            match decision {
                RetryDecision::Success => {
                    return response
                        .json()
                        .await
                        .map_err(|e| format!("Parse error: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tracing::warn!(
                        "Spotify rate limited at album {} tracks offset {}, retrying in {:?} (attempt {})",
                        album_id, offset, delay, retries + 1
                    );
                    tokio::time::sleep(delay).await;
                    retries += 1;
                    continue;
                }
                RetryDecision::DoNotRetry(msg) => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(format!(
                        "Spotify API error ({}): {} - {}",
                        status, msg, body
                    ));
                }
                RetryDecision::MaxRetriesExceeded => {
                    return Err("Spotify API: Max retries exceeded".into());
                }
            }
        }
    }

    /// Get user's followed artists (cursor paginated)
    pub async fn get_followed_artists(
        &self,
        after: Option<&str>,
        limit: i32,
    ) -> Result<SpotifyFollowedArtistsResponse, String> {
        let mut url = format!("{}/me/following?type=artist&limit={}", self.api_base, limit);
        if let Some(cursor) = after {
            url.push_str(&format!("&after={}", urlencoding::encode(cursor)));
        }

        let mut retries = 0;
        loop {
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            let headers = response.headers().clone();

            let decision = self.retry_policy.evaluate_response(
                &reqwest::Method::GET,
                status,
                &headers,
                retries,
                false,
                false,
                SystemTime::now(),
            );

            match decision {
                RetryDecision::Success => {
                    return response
                        .json()
                        .await
                        .map_err(|e| format!("Parse error: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tokio::time::sleep(delay).await;
                    retries += 1;
                    continue;
                }
                RetryDecision::DoNotRetry(msg) => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(format!(
                        "Spotify API error ({}): {} - {}",
                        status, msg, body
                    ));
                }
                RetryDecision::MaxRetriesExceeded => {
                    return Err("Spotify API: Max retries exceeded".into());
                }
            }
        }
    }

    /// Save a track to user's Spotify library (PUT /v1/me/tracks?ids=...)
    pub async fn save_track(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "https://api.spotify.com/v1/me/tracks?ids={}",
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .put(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Remove a track from user's Spotify library (DELETE /v1/me/tracks?ids=...)
    pub async fn remove_saved_track(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "https://api.spotify.com/v1/me/tracks?ids={}",
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .delete(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Save an album to user's Spotify library (PUT /v1/me/albums?ids=...)
    pub async fn save_album(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "{}/me/albums?ids={}",
            self.api_base,
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .put(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Remove an album from user's Spotify library (DELETE /v1/me/albums?ids=...)
    pub async fn remove_saved_album(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "https://api.spotify.com/v1/me/albums?ids={}",
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .delete(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Follow an artist on Spotify (PUT /v1/me/following?type=artist&ids=...)
    pub async fn follow_artist(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "{}/me/following?type=artist&ids={}",
            self.api_base,
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .put(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Unfollow an artist on Spotify (DELETE /v1/me/following?type=artist&ids=...)
    pub async fn unfollow_artist(&self, id: &str) -> Result<(), String> {
        let url = format!(
            "https://api.spotify.com/v1/me/following?type=artist&ids={}",
            urlencoding::encode(id)
        );
        self.rate_limiter.acquire("spotify").await;

        let response = self
            .client
            .delete(&url)
            .bearer_auth(&self.access_token)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(format!("Spotify API error ({}): {}", status, body))
        }
    }

    /// Get user's liked albumss playlists (paginated)
    pub async fn get_playlists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<SpotifyPaginated<SpotifyPlaylist>, String> {
        // S189-Fase-2 item 3: this was the only large reader without the
        // RateLimiter dispatch + HttpRetryPolicy resilience every other
        // reader uses; a 429 here used to fail whole playlist imports.
        let url = format!(
            "{}/me/playlists?offset={}&limit={}",
            self.api_base, offset, limit
        );

        tracing::debug!("Requesting playlists from: {}", url);

        let mut retries = 0;
        loop {
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            tracing::debug!("Spotify API response status: {}", status);
            let headers = response.headers().clone();

            let decision = self.retry_policy.evaluate_response(
                &reqwest::Method::GET,
                status,
                &headers,
                retries,
                false,
                false, // is_cancelled
                SystemTime::now(),
            );

            match decision {
                RetryDecision::Success => {
                    return response
                        .json()
                        .await
                        .map_err(|e| format!("Failed to parse playlists: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tracing::warn!(
                        "Spotify rate limited / transient error at offset {}, retrying in {:?} (attempt {})",
                        offset,
                        delay,
                        retries + 1
                    );
                    tokio::time::sleep(delay).await;
                    retries += 1;
                    continue;
                }
                RetryDecision::DoNotRetry(msg) => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(format!(
                        "Spotify API error ({}): {} - {}",
                        status,
                        msg,
                        &body[..body.len().min(200)]
                    ));
                }
                RetryDecision::MaxRetriesExceeded => {
                    return Err("Spotify API: Max retries exceeded".into());
                }
            }
        }
    }

    /// Get playlist tracks (paginated) with rate limit handling
    pub async fn get_playlist_tracks(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<SpotifyPaginated<SpotifyPlaylistItem>, String> {
        let url = format!(
            "https://api.spotify.com/v1/playlists/{}/tracks?offset={}&limit={}",
            playlist_id, offset, limit
        );

        let mut retries = 0;
        let max_retries = crate::services::network_settings::retries(3);

        loop {
            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();

            // Handle rate limiting (429)
            if status == StatusCode::TOO_MANY_REQUESTS {
                crate::services::rate_limiter::penalize_on_rate_limit(
                    "spotify",
                    status,
                    response.headers(),
                )
                .await;

                if retries >= max_retries {
                    return Err("Rate limited: max retries exceeded".into());
                }

                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1 << retries);

                tracing::warn!(
                    "Rate limited for playlist {}, waiting {} seconds",
                    playlist_id,
                    retry_after
                );
                tokio::time::sleep(crate::services::network_settings::rate_limit_delay(
                    tokio::time::Duration::from_secs(retry_after),
                ))
                .await;
                retries += 1;
                continue;
            }

            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(format!(
                    "Spotify API error ({}): {}",
                    status,
                    &body[..body.len().min(200)]
                ));
            }

            // Read body as text first for better error handling
            let body_text = response
                .text()
                .await
                .map_err(|e| format!("Failed to read response: {}", e))?;

            return serde_json::from_str(&body_text).map_err(|e| {
                // Log more details about the parse error
                tracing::error!(
                    "JSON parse error for playlist {}: {} - Response preview: {}",
                    playlist_id,
                    e,
                    &body_text[..body_text.len().min(500)]
                );
                format!("Failed to parse: {}", e)
            });
        }
    }

    /// Petición de playlists con el limitador y el tratamiento de 429 comunes.
    ///
    /// Un 429 significa que Spotify no ejecutó la petición, así que repetirla es
    /// seguro también al escribir. Cualquier otro fallo de una escritura vuelve
    /// al llamador: pudo aplicarse.
    async fn playlist_request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}{}", self.api_base, path);
        let mut attempt = 0;
        loop {
            self.rate_limiter.acquire("spotify").await;
            let mut request = self
                .client
                .request(method.clone(), &url)
                .bearer_auth(&self.access_token);
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;
            let status = response.status();
            let decision = self.retry_policy.evaluate_response(
                &method,
                status,
                response.headers(),
                attempt,
                status == StatusCode::TOO_MANY_REQUESTS,
                false,
                SystemTime::now(),
            );
            match decision {
                RetryDecision::Success => {
                    let text = response
                        .text()
                        .await
                        .map_err(|e| format!("Failed to read response: {}", e))?;
                    // `PUT /playlists/{id}` responde sin cuerpo.
                    if text.trim().is_empty() {
                        return Ok(serde_json::Value::Null);
                    }
                    return serde_json::from_str(&text)
                        .map_err(|e| format!("Failed to parse Spotify response: {}", e));
                }
                RetryDecision::RetryAfter(delay) => {
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
                RetryDecision::DoNotRetry(_) | RetryDecision::MaxRetriesExceeded => {
                    let body: String = response
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    return Err(format!("Spotify API error ({}): {}", status, body));
                }
            }
        }
    }

    /// Datos de una playlist sin su contenido (`GET /playlists/{id}`).
    pub async fn get_playlist(&self, playlist_id: &str) -> Result<SpotifyPlaylist, String> {
        let value = self
            .playlist_request(
                reqwest::Method::GET,
                &format!(
                    "/playlists/{}?fields=id,name,description,public,collaborative,owner(id,display_name)",
                    urlencoding::encode(playlist_id)
                ),
                None,
            )
            .await?;
        serde_json::from_value(value).map_err(|e| format!("Failed to parse playlist: {}", e))
    }

    /// Ids de las pistas de una página y el total de elementos
    /// (`GET /playlists/{id}/items`, que sustituye a `/tracks` desde febrero de
    /// 2026). Episodios y ficheros locales no tienen id de pista y se omiten.
    pub async fn get_playlist_item_ids(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<(Vec<String>, i32), String> {
        let page = self
            .playlist_request(
                reqwest::Method::GET,
                &format!(
                    "/playlists/{}/items?offset={}&limit={}",
                    urlencoding::encode(playlist_id),
                    offset,
                    limit
                ),
                None,
            )
            .await?;
        let ids = page["items"]
            .as_array()
            .ok_or("Failed to parse playlist items: no items")?
            .iter()
            .map(|entry| {
                // `track` es el nombre anterior del mismo campo.
                if entry["item"].is_object() {
                    &entry["item"]
                } else {
                    &entry["track"]
                }
            })
            .filter(|item| item["type"].as_str() != Some("episode"))
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect();
        Ok((ids, page["total"].as_i64().unwrap_or(0) as i32))
    }

    /// Crea una playlist privada en la cuenta (`POST /me/playlists`).
    pub async fn create_playlist(&self, name: &str, description: &str) -> Result<String, String> {
        let mut body = serde_json::json!({ "name": name, "public": false });
        // Spotify rechaza una descripción vacía.
        if !description.trim().is_empty() {
            body["description"] = description.into();
        }
        let created = self
            .playlist_request(reqwest::Method::POST, "/me/playlists", Some(&body))
            .await?;
        created["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "No playlist id in Spotify create response".to_string())
    }

    /// Añade pistas al final (`POST /playlists/{id}/items`, 100 como máximo).
    pub async fn add_playlist_items(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), String> {
        if track_ids.is_empty() {
            return Ok(());
        }
        let uris: Vec<String> = track_ids
            .iter()
            .map(|id| format!("spotify:track:{id}"))
            .collect();
        self.playlist_request(
            reqwest::Method::POST,
            &format!("/playlists/{}/items", urlencoding::encode(playlist_id)),
            Some(&serde_json::json!({ "uris": uris })),
        )
        .await
        .map(|_| ())
    }

    /// Cambia nombre y descripción (`PUT /playlists/{id}`).
    pub async fn update_playlist_details(
        &self,
        playlist_id: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<(), String> {
        let mut body = serde_json::Map::new();
        if let Some(name) = name {
            body.insert("name".into(), name.into());
        }
        if let Some(description) = description.filter(|text| !text.trim().is_empty()) {
            body.insert("description".into(), description.into());
        }
        self.playlist_request(
            reqwest::Method::PUT,
            &format!("/playlists/{}", urlencoding::encode(playlist_id)),
            Some(&serde_json::Value::Object(body)),
        )
        .await
        .map(|_| ())
    }

    /// Process a batch of Spotify tracks (public for testing)
    #[allow(dead_code)] // Cubierta por `tests/spotify_import_test.rs`.
    pub async fn process_spotify_import_batch(
        &self,
        db: &SqlitePool,
        account_id: i64,
        items: &[SpotifySavedTrack],
    ) -> Result<ImportResult, String> {
        let mut imported = 0;
        let mut skipped = 0;

        for saved in items {
            let track = &saved.track;

            // Skip tracks without albums (local files, etc.)
            let Some(ref album) = track.album else {
                skipped += 1;
                continue;
            };

            // Skip tracks with empty/invalid data
            if track.id.is_empty() || track.name.is_empty() || track.duration_ms == 0 {
                skipped += 1;
                continue;
            }

            let isrc = track
                .external_ids
                .as_ref()
                .and_then(|e| e.isrc.as_ref())
                .map(|s| s.trim().replace('-', "").to_uppercase())
                .filter(|s| !s.is_empty());

            // Get or create ALL artists
            let mut artist_ids = Vec::new();
            for (index, artist) in track.artists.iter().enumerate() {
                if artist.name.is_empty() {
                    continue;
                }

                let artist_id = self.get_or_create_artist(db, &artist.name).await?;
                let role = if index == 0 { "primary" } else { "featured" };
                artist_ids.push((artist_id, role));
            }

            // Fallback for no artists
            if artist_ids.is_empty() {
                let artist_id = self.get_or_create_artist(db, "Unknown Artist").await?;
                artist_ids.push((artist_id, "primary"));
            }

            // F4.3: Detect featured artists in track title and link with role = 'featured'
            for feat_name in syncify_core_domain::metadata::extract_featured_artists(&track.name) {
                if let Ok(feat_artist_id) = self.get_or_create_artist(db, &feat_name).await {
                    if !artist_ids.iter().any(|(aid, _)| *aid == feat_artist_id) {
                        artist_ids.push((feat_artist_id, "featured"));
                    }
                }
            }

            let is_comp = album.is_compilation();
            let primary_artist_id = if is_comp {
                crate::import_cache::get_or_create_canonical_various_artists(db).await?
            } else {
                artist_ids.first().map(|a| a.0).ok_or_else(|| {
                    "Failed to resolve primary artist for Spotify track".to_string()
                })?
            };

            // Get or create album
            let album_id = self
                .get_or_create_album(db, album, primary_artist_id)
                .await?;

            // Get or create track (by ISRC if available)
            let track_id = self
                .get_or_create_track(db, track, isrc.as_deref(), Some(album_id))
                .await?;
            // Beta #42/#43 y reglas #44: la pista se queda en su disco o pasa al
            // original; la edición que llegó se liga y no queda vacía.
            let incoming_is_original = album
                .album_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("album"))
                && !album.is_compilation();
            crate::services::orphan_albums::settle_imported_track_album(
                db,
                track_id,
                album_id,
                incoming_is_original,
            )
            .await?;

            // Link ALL artists to track (with retry for busy database)
            for (artist_id, role) in artist_ids {
                let mut retries = 0;
                loop {
                    match sqlx::query(
                        "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, ?)"
                    )
                    .bind(track_id)
                    .bind(artist_id)
                    .bind(role)
                    .execute(db)
                    .await {
                        Ok(_) => break,
                        Err(e) => {
                            retries += 1;
                            if retries >= 3 {
                                tracing::error!("Failed to link artist {} to track {} after 3 retries: {}", artist_id, track_id, e);
                                break;
                            }
                            tracing::warn!("Retry {} for track_artists insert: {}", retries, e);
                            tokio::time::sleep(std::time::Duration::from_millis(100 * retries)).await;
                        }
                    }
                }
            }

            // Add to library entry
            let result = sqlx::query(
                "INSERT OR IGNORE INTO library_entries (account_id, track_id, added_at, is_liked) VALUES (?, ?, ?, 1)"
            )
            .bind(account_id)
            .bind(track_id)
            .bind(&saved.added_at)
            .execute(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;

            if result.rows_affected() > 0 {
                imported += 1;
            }
            // Note: If track already exists in library, we don't count it as imported (or skipped), just ignored

            // Add track source
            let spotify_service_id = self.get_service_id(db, "spotify").await?;
            let _ = crate::db::write_or_log("process_spotify_import_batch", sqlx::query(
                "INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, ?, ?, 1)"
            )
            .bind(track_id)
            .bind(spotify_service_id)
            .bind(&track.id)
            .execute(db)
            )
            .await;
        }

        Ok(ImportResult { imported, skipped })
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
        let clean_name = syncify_core_domain::metadata::sanitize_artist_name(name);
        if clean_name.is_empty() {
            return Err("Cannot create artist with empty name".to_string());
        }

        // Fast path: check for existing artist case-insensitively via idx_artists_name_unique_nocase (TASK-83)
        if let Ok(Some((id,))) = sqlx::query_as::<_, (i64,)>(
            "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
        )
        .bind(&clean_name)
        .fetch_optional(db)
        .await
        {
            return Ok(id);
        }

        let id: i64 = sqlx::query_scalar(
            "INSERT INTO artists (name) VALUES (?)
             ON CONFLICT(name COLLATE NOCASE) DO UPDATE SET id=id
             RETURNING id",
        )
        .bind(&clean_name)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Artist get_or_create failed: {}", e))?;

        Ok(id)
    }

    pub async fn get_or_create_album(
        &self,
        db: &SqlitePool,
        album: &SpotifyAlbum,
        primary_artist_id: i64,
    ) -> Result<i64, String> {
        let is_comp = album.is_compilation();
        let effective_artist_id = if is_comp {
            crate::import_cache::get_or_create_canonical_various_artists(db).await?
        } else {
            primary_artist_id
        };
        let is_comp_flag: i64 = if is_comp { 1 } else { 0 };

        // Get cover art URL (largest image)
        let cover_url = album.images.first().map(|i| i.url.clone());
        let upc = album.external_ids.as_ref().and_then(|ext| ext.upc.clone());

        // If compilation, deduplicate by normalized title under Various Artists
        if is_comp {
            let clean_name = syncify_core_domain::metadata::sanitize_album_title(&album.name);
            let existing: Option<(i64,)> = sqlx::query_as(
                "SELECT a.id FROM albums a
                 JOIN album_artists aa ON aa.album_id = a.id
                 WHERE LOWER(a.title) = LOWER(?) AND (aa.artist_id = ? OR a.is_compilation = 1)
                 ORDER BY a.is_compilation DESC, a.total_tracks DESC, a.id ASC LIMIT 1",
            )
            .bind(&clean_name)
            .bind(effective_artist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;

            if let Some((existing_id,)) = existing {
                // BD-5 (0088): the API's release total is a DECLARATION, so it
                // wins over whatever count is stored (which may be a local
                // derivation) and is recorded in declared_total_tracks too —
                // the old COALESCE(total_tracks, ?) kept the derived count and
                // the declaration was never captured.
                let _ = crate::db::write_or_log("get_or_create_album", sqlx::query(
                    "UPDATE albums SET
                        is_compilation = 1,
                        spotify_id = COALESCE(spotify_id, ?),
                        cover_art_url = COALESCE(cover_art_url, ?),
                        total_tracks = COALESCE(?, total_tracks),
                        declared_total_tracks = CASE WHEN COALESCE(?, 0) > 0 THEN ? ELSE declared_total_tracks END,
                        label = COALESCE(label, ?),
                        upc = COALESCE(upc, ?)
                     WHERE id = ?",
                )
                .bind(&album.id)
                .bind(&cover_url)
                .bind(album.total_tracks)
                .bind(album.total_tracks)
                .bind(album.total_tracks)
                .bind(&album.label)
                .bind(&upc)
                .bind(existing_id)
                .execute(db)
                )
                .await;

                let _ = crate::db::write_or_log("get_or_create_album", sqlx::query(
                    "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
                )
                .bind(existing_id)
                .bind(effective_artist_id)
                .execute(db)
                )
                .await;

                return Ok(existing_id);
            }
        }

        // Create or update album by spotify_id
        // BD-5 (0088): excluded.total_tracks is the release total the API
        // declares, so on conflict it must overwrite the stored count (which
        // may be a local derivation) and land in declared_total_tracks as
        // well. COALESCE(albums.total_tracks, ...) kept the derived count and
        // the declaration was never captured.
        let album_id: (i64,) = sqlx::query_as:: <sqlx::Sqlite, (i64,)>(
            "INSERT INTO albums (title, release_date, total_tracks, cover_art_url, spotify_id, label, upc, is_compilation)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(spotify_id) WHERE spotify_id IS NOT NULL DO UPDATE SET
                cover_art_url = COALESCE(albums.cover_art_url, excluded.cover_art_url),
                total_tracks = COALESCE(excluded.total_tracks, albums.total_tracks),
                declared_total_tracks = CASE WHEN COALESCE(excluded.total_tracks, 0) > 0
                                              THEN excluded.total_tracks
                                              ELSE albums.declared_total_tracks END,
                label = COALESCE(albums.label, excluded.label),
                upc = COALESCE(albums.upc, excluded.upc),
                is_compilation = CASE WHEN excluded.is_compilation = 1 THEN 1 ELSE albums.is_compilation END
             RETURNING id"
        )
        .bind(&album.name)
        .bind(crate::services::library_values::release_date_opt(
            album.release_date.as_deref(),
        ))
        .bind(album.total_tracks)
        .bind(&cover_url)
        .bind(&album.id)
        .bind(&album.label)
        .bind(&upc)
        .bind(is_comp_flag)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Album get_or_create failed: {}", e))?;

        let album_id = album_id.0;

        // Link album to artist
        let _ = crate::db::write_or_log("get_or_create_album", sqlx::query(
            "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)"
        )
        .bind(album_id)
        .bind(effective_artist_id)
        .execute(db)
        )
        .await;

        Ok(album_id)
    }

    pub async fn get_or_create_track(
        &self,
        db: &SqlitePool,
        track: &SpotifyTrack,
        isrc: Option<&str>,
        album_id: Option<i64>,
    ) -> Result<i64, String> {
        let spotify_service_id = self.get_service_id(db, "spotify").await.unwrap_or(1);

        // 1. Check existing source mapping
        if let Ok(Some((existing_id,))) = sqlx::query_as::<_, (i64,)>(
            "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1"
        )
        .bind(spotify_service_id)
        .bind(&track.id)
        .fetch_optional(db)
        .await {
            if let Some(alb_id) = album_id {
                let _ = crate::db::write_or_log("get_or_create_track", sqlx::query("UPDATE tracks SET album_id = COALESCE(album_id, ?) WHERE id = ?")
                    .bind(alb_id).bind(existing_id).execute(db)).await;
            }
            return Ok(existing_id);
        }

        // 2. Check existing by spotify_id
        if let Ok(Some((existing_id,))) =
            sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE spotify_id = ? LIMIT 1")
                .bind(&track.id)
                .fetch_optional(db)
                .await
        {
            if let Some(alb_id) = album_id {
                let _ = crate::db::write_or_log(
                    "get_or_create_track",
                    sqlx::query("UPDATE tracks SET album_id = COALESCE(album_id, ?) WHERE id = ?")
                        .bind(alb_id)
                        .bind(existing_id)
                        .execute(db),
                )
                .await;
            }
            return Ok(existing_id);
        }

        // 3. Check existing by validated ISRC (reject numeric IDs)
        let sanitized_isrc = isrc.and_then(|c| {
            let t = c.trim().replace('-', "").to_uppercase();
            if syncify_core_domain::metadata::is_valid_isrc(&t) {
                Some(t)
            } else {
                None
            }
        });

        if let Some(ref valid_isrc) = sanitized_isrc {
            if let Ok(Some((existing_id,))) =
                sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
                    .bind(valid_isrc)
                    .fetch_optional(db)
                    .await
            {
                if let Some(alb_id) = album_id {
                    let _ = crate::db::write_or_log("get_or_create_track", sqlx::query("UPDATE tracks SET album_id = COALESCE(album_id, ?), spotify_id = COALESCE(spotify_id, ?) WHERE id = ?")
                        .bind(alb_id).bind(&track.id).bind(existing_id).execute(db)).await;
                }
                return Ok(existing_id);
            }
        }

        // 4. Create new canonical track
        let clean_track_title = syncify_core_domain::metadata::sanitize_track_title(&track.name);
        let id: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
            "INSERT INTO tracks (title, album_id, duration_ms, isrc, explicit, spotify_id, popularity, track_number, disc_number, preview_url)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             RETURNING id"
        )
        .bind(&clean_track_title)
        .bind(album_id)
        .bind(track.duration_ms)
        .bind(sanitized_isrc.as_deref())
        .bind(track.explicit)
        .bind(&track.id)
        .bind(track.popularity)
        .bind(track.track_number)
        .bind(track.disc_number)
        .bind(&track.preview_url)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Track get_or_create failed: {}", e))?;

        Ok(id.0)
    }

    /// Fetch multiple albums in a single request (max 20)
    pub async fn get_albums_batch(&self, ids: &[String]) -> Result<Vec<SpotifyAlbum>, String> {
        if ids.is_empty() {
            return Ok(vec![]);
        }

        let url = format!("https://api.spotify.com/v1/albums?ids={}", ids.join(","));

        let mut retry_count = 0;
        let max_retries = crate::services::network_settings::retries(3);

        loop {
            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                crate::services::rate_limiter::penalize_on_rate_limit(
                    "spotify",
                    response.status(),
                    response.headers(),
                )
                .await;

                // Count 429s in the same budget as the other failures. The
                // counter used to advance only on the non-429 branch below, so a
                // persistently rate-limited endpoint spun here forever: the
                // `continue` skipped the only increment. Bound it the same way
                // the other two retry loops in this file do
                // (`get_playlist_tracks`, `search`).
                if retry_count >= max_retries {
                    return Err(format!(
                        "Spotify API error: rate limited after {} retries",
                        max_retries
                    ));
                }
                retry_count += 1;

                // Reuse the shared clamp instead of re-parsing the header raw,
                // which let a `Retry-After: 86400` suspend this worker for 24
                // hours despite the 300 s ceiling the limiter already applies.
                let retry_after = crate::services::network_settings::rate_limit_delay(
                    crate::services::rate_limiter::retry_after_delay(
                        response.headers(),
                        std::time::Duration::from_secs(30),
                    ),
                );

                tracing::warn!(
                    "Spotify: Rate limited (429). Retrying after {} seconds...",
                    retry_after.as_secs()
                );
                tokio::time::sleep(retry_after).await;
                continue;
            }

            if !response.status().is_success() {
                let err_body = response.text().await.unwrap_or_default();
                if retry_count < max_retries {
                    retry_count += 1;
                    tracing::warn!("Spotify: Batch fetch failed ({}). Retrying...", err_body);
                    tokio::time::sleep(crate::services::network_settings::delay(
                        std::time::Duration::from_secs(2),
                    ))
                    .await;
                    continue;
                }
                return Err(format!("Spotify API error: {}", err_body));
            }

            let result: SpotifyAlbumsResponse = response.json().await.map_err(|e| e.to_string())?;
            // Filter out null albums (sometimes Spotify returns null for an ID)
            return Ok(result.albums.into_iter().flatten().collect());
        }
    }

    /// Enrich all albums in the database that are missing label/upc
    pub async fn enrich_albums(
        &mut self,
        db: &sqlx::SqlitePool,
        account_id: i64,
        window: Option<&tauri::Window>,
    ) -> Result<ImportResult, String> {
        // 1. Find candidate albums
        let candidates: Vec<(String,)> = sqlx::query_as(
            "SELECT spotify_id FROM albums WHERE spotify_id IS NOT NULL AND label IS NULL",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

        let total = candidates.len();
        if total == 0 {
            return Ok(super::ImportResult {
                imported: 0,
                skipped: 0,
            });
        }

        tracing::info!("Spotify: Starting enrichment for {} albums", total);
        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "spotify_enrichment",
                "started",
                0,
                total as u64,
                &format!("Enriching metadata for {} albums...", total),
            );
        }

        let mut enriched = 0;
        let mut skipped = 0;

        // 2. Process in chunks of 20 (Warp Speed Batch)
        for chunk in candidates.chunks(20) {
            // Check if token needs refresh
            self.ensure_token_valid(db, account_id).await?;

            let ids: Vec<String> = chunk.iter().map(|c| c.0.clone()).collect();

            match self.get_albums_batch(&ids).await {
                Ok(albums) => {
                    let mut tx = db
                        .begin_with("BEGIN IMMEDIATE")
                        .await
                        .map_err(|e| e.to_string())?;

                    for album in albums {
                        let upc = album.external_ids.as_ref().and_then(|ext| ext.upc.clone());

                        let _ = crate::db::write_or_log(
                            "enrich_albums",
                            sqlx::query(
                                "UPDATE albums SET label = ?, upc = ? WHERE spotify_id = ?",
                            )
                            .bind(&album.label)
                            .bind(&upc)
                            .bind(&album.id)
                            .execute(&mut *tx),
                        )
                        .await;

                        enriched += 1;
                    }

                    tx.commit().await.map_err(|e| e.to_string())?;
                }
                Err(e) => {
                    tracing::error!("Spotify: Batch enrichment failed: {}", e);
                    skipped += ids.len() as i32;
                }
            }

            if let Some(w) = window {
                crate::commands::emit_import_progress(
                    w,
                    "spotify_enrichment",
                    "progress",
                    (enriched + skipped) as u64,
                    total as u64,
                    &format!("Enriched {}/{} albums", enriched, total),
                );
            }

            // Brief pause to be polite to the API (non-429 throttle)
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        if let Some(w) = window {
            crate::commands::emit_import_complete(
                w,
                "spotify_enrichment",
                enriched as u64,
                skipped as u64,
            );
        }

        Ok(ImportResult {
            imported: enriched,
            skipped,
        })
    }
}

/// Import result
#[derive(Debug, Clone, Serialize)]
pub struct ImportResult {
    pub imported: i32,
    pub skipped: i32,
}

/// Search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct SpotifySearchResult {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
}

/// Search response from Spotify API
#[derive(Debug, Clone, Deserialize)]
pub struct SpotifySearchResponse {
    pub tracks: Option<SpotifyPaginated<SpotifyTrack>>,
}

#[derive(Debug, Clone, Deserialize)]
struct SpotifyAlbumSearchResponse {
    #[serde(default)]
    albums: Option<SpotifyPaginated<SpotifyAlbum>>,
}

#[derive(Debug, Clone, Deserialize)]
struct SpotifyArtistSearchResponse {
    #[serde(default)]
    artists: Option<SpotifyPaginated<SpotifyArtist>>,
}

/// Album candidate returned by Spotify catalogue search (`/v1/search?type=album`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyAlbumSearchResult {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub total_tracks: Option<i32>,
}

/// Artist candidate returned by Spotify catalogue search (`/v1/search?type=artist`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyArtistSearchResult {
    pub id: String,
    pub name: String,
}

impl SpotifyClient {
    async fn send_search_get_with_429_retry(&self, url: &str) -> Result<reqwest::Response, String> {
        let mut retries = 0;
        let max_retries = crate::services::network_settings::retries(3);

        loop {
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .get(url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Search request failed: {}", e))?;

            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS {
                crate::services::rate_limiter::penalize_on_rate_limit(
                    "spotify",
                    status,
                    response.headers(),
                )
                .await;

                if retries >= max_retries {
                    return Err("Rate limited: max retries exceeded".into());
                }
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1 << retries);
                tokio::time::sleep(crate::services::network_settings::rate_limit_delay(
                    tokio::time::Duration::from_secs(retry_after),
                ))
                .await;
                retries += 1;
                continue;
            }

            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(format!(
                    "Spotify search failed ({}): {}",
                    status,
                    &text[..text.len().min(200)]
                ));
            }

            return Ok(response);
        }
    }

    /// Search the Spotify catalogue for albums (`GET /v1/search?type=album`).
    pub async fn search_albums(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<SpotifyAlbumSearchResult>, String> {
        let url = format!(
            "{}/search?q={}&type=album&limit={}",
            self.api_base,
            urlencoding::encode(query),
            limit
        );
        let response = self.send_search_get_with_429_retry(&url).await?;
        let search_resp: SpotifyAlbumSearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Parse album search response: {}", e))?;

        Ok(search_resp
            .albums
            .map(|a| a.items)
            .unwrap_or_default()
            .into_iter()
            .filter(|album| !album.id.trim().is_empty())
            .map(|album| {
                let artist = album
                    .artists
                    .first()
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                let upc = album
                    .external_ids
                    .and_then(|ids| ids.upc.or(ids.ean))
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty());
                SpotifyAlbumSearchResult {
                    id: album.id,
                    title: album.name,
                    artist,
                    upc,
                    total_tracks: album.total_tracks,
                }
            })
            .collect())
    }

    /// Search the Spotify catalogue for albums by UPC (`q=upc:<upc>&type=album`).
    ///
    /// Spotify's simplified album search payloads often omit `external_ids`, so
    /// when a candidate returned for a `upc:` query has no explicit `upc` field
    /// we carry forward the queried UPC while preserving any explicit UPC the
    /// payload already reported.
    pub async fn search_albums_by_upc(
        &self,
        upc: &str,
        limit: i32,
    ) -> Result<Vec<SpotifyAlbumSearchResult>, String> {
        let clean: String = upc.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let query = format!("upc:{}", clean);
        let mut results = self.search_albums(&query, limit).await?;
        for candidate in &mut results {
            if candidate.upc.is_none() {
                candidate.upc = Some(clean.clone());
            }
        }
        Ok(results)
    }

    /// Search the Spotify catalogue for artists (`GET /v1/search?type=artist`).
    pub async fn search_artists(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<SpotifyArtistSearchResult>, String> {
        let url = format!(
            "{}/search?q={}&type=artist&limit={}",
            self.api_base,
            urlencoding::encode(query),
            limit
        );
        let response = self.send_search_get_with_429_retry(&url).await?;
        let search_resp: SpotifyArtistSearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Parse artist search response: {}", e))?;

        Ok(search_resp
            .artists
            .map(|a| a.items)
            .unwrap_or_default()
            .into_iter()
            .filter(|artist| !artist.id.trim().is_empty())
            .map(|artist| SpotifyArtistSearchResult {
                id: artist.id,
                name: artist.name,
            })
            .collect())
    }

    /// Search for tracks by query string
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<SpotifySearchResult>, String> {
        let url = format!(
            "https://api.spotify.com/v1/search?q={}&type=track&limit={}",
            urlencoding::encode(query),
            limit
        );

        let mut retries = 0;
        let max_retries = crate::services::network_settings::retries(3);

        loop {
            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await
                .map_err(|e| format!("Search request failed: {}", e))?;

            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS {
                crate::services::rate_limiter::penalize_on_rate_limit(
                    "spotify",
                    status,
                    response.headers(),
                )
                .await;

                if retries >= max_retries {
                    return Err("Rate limited: max retries exceeded".into());
                }
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1 << retries);
                tokio::time::sleep(crate::services::network_settings::rate_limit_delay(
                    tokio::time::Duration::from_secs(retry_after),
                ))
                .await;
                retries += 1;
                continue;
            }

            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(format!(
                    "Spotify search failed ({}): {}",
                    status,
                    &text[..text.len().min(200)]
                ));
            }

            let search_resp: SpotifySearchResponse = response
                .json()
                .await
                .map_err(|e| format!("Parse search response: {}", e))?;

            let results = search_resp
                .tracks
                .map(|t| t.items)
                .unwrap_or_default()
                .into_iter()
                .map(|track| SpotifySearchResult {
                    track_id: track.id.clone(),
                    title: track.name.clone(),
                    artist: track
                        .artists
                        .first()
                        .map(|a| a.name.clone())
                        .unwrap_or_default(),
                    album: track.album.map(|a| a.name),
                    isrc: track
                        .external_ids
                        .and_then(|e| e.isrc)
                        .map(|s| s.trim().replace('-', "").to_uppercase())
                        .filter(|s| !s.is_empty()),
                    duration_ms: track.duration_ms,
                })
                .collect();

            return Ok(results);
        }
    }

    /// Search for a track by ISRC code
    pub async fn search_by_isrc(&self, isrc: &str) -> Result<Option<SpotifySearchResult>, String> {
        // Spotify supports ISRC in search with isrc: prefix
        let clean = isrc.trim().replace('-', "").to_uppercase();
        let query = format!("isrc:{}", clean);
        let results = self.search_track(&query, 1).await?;
        Ok(results.into_iter().next())
    }

    /// Match a track by metadata (fallback when no ISRC)
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<SpotifySearchResult>, String> {
        let query = format!("track:{} artist:{}", title, artist);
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

    /// Save tracks to user's library (add to Liked Songs)
    /// Uses RateLimiter for dispatch and HttpRetryPolicy for resilience
    pub async fn save_tracks(&self, track_ids: &[String]) -> Result<(), String> {
        if track_ids.is_empty() {
            return Ok(());
        }

        // Spotify allows up to 50 tracks per request
        let ids = track_ids
            .iter()
            .take(50)
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let url = format!("https://api.spotify.com/v1/me/tracks?ids={}", ids);

        let mut attempt = 0;
        loop {
            // 1. Dispatch control via RateLimiter
            self.rate_limiter.acquire("spotify").await;

            let response = self
                .client
                .put(&url)
                .bearer_auth(&self.access_token)
                .send()
                .await;

            match response {
                Ok(resp) => {
                    let status = resp.status();
                    let headers = resp.headers().clone();

                    let decision = self.retry_policy.evaluate_response(
                        &reqwest::Method::PUT,
                        status,
                        &headers,
                        attempt,
                        false, // Method::PUT is inherently idempotent
                        false, // is_cancelled
                        SystemTime::now(),
                    );

                    match decision {
                        RetryDecision::Success => {
                            tracing::info!("Saved {} tracks to Spotify library", track_ids.len());
                            return Ok(());
                        }
                        RetryDecision::RetryAfter(delay) => {
                            tracing::warn!(
                                "Spotify save_tracks attempt {} failed ({}), retrying in {:?}...",
                                attempt + 1,
                                status,
                                delay
                            );
                            tokio::time::sleep(delay).await;
                            attempt += 1;
                            continue;
                        }
                        RetryDecision::DoNotRetry(msg) => {
                            let text = resp.text().await.unwrap_or_default();
                            return Err(format!(
                                "Save tracks failed ({}): {} - {}",
                                status,
                                msg,
                                &text[..text.len().min(200)]
                            ));
                        }
                        RetryDecision::MaxRetriesExceeded => {
                            return Err("Save tracks failed: max retries exceeded".into());
                        }
                    }
                }
                Err(e) => {
                    let decision = self.retry_policy.evaluate_network_error(
                        &reqwest::Method::PUT,
                        attempt,
                        false,
                        false,
                    );

                    match decision {
                        RetryDecision::RetryAfter(delay) => {
                            tracing::warn!(
                                "Spotify save_tracks network error ({}), retrying in {:?}...",
                                e,
                                delay
                            );
                            tokio::time::sleep(delay).await;
                            attempt += 1;
                            continue;
                        }
                        _ => return Err(format!("Request failed: {}", e)),
                    }
                }
            }
        }
    }

    /// Add a single track to user's library
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        self.save_tracks(&[track_id.to_string()]).await
    }
}

// ═══════════════════════════════════════════════════════
// TESTS — SPRINT S196 credential resolution
// ═══════════════════════════════════════════════════════

#[cfg(test)]
mod credentials_resolution_tests {
    use super::*;

    #[test]
    fn cached_db_credentials_take_priority_over_env() {
        // Deterministic regardless of the developer machine's env: the DB
        // cache, when hydrated, must always win over any SPOTIFY_* variable.
        let creds = SpotifyApiCredentials {
            client_id: "db_client_id".to_string(),
            client_secret: "db_client_secret".to_string(),
            redirect_uri: None,
        };
        set_cached_spotify_credentials(Some(creds.clone()));

        let resolved =
            SpotifyConfig::from_env().expect("cached credentials must resolve without env vars");
        assert_eq!(resolved.client_id, "db_client_id");
        assert_eq!(resolved.client_secret, "db_client_secret");
        assert_eq!(resolved.redirect_uri, SPOTIFY_DEFAULT_REDIRECT_URI);

        // Leave the process-wide state exactly as we found it.
        set_cached_spotify_credentials(None);
        assert!(cached_spotify_credentials().is_none());
    }
}

#[cfg(test)]
mod favorite_album_artist_tests {
    use super::SpotifyAlbum;

    fn album(album_type: &str, artists: &[&str]) -> SpotifyAlbum {
        serde_json::from_value(serde_json::json!({
            "id": "x",
            "name": "Album",
            "album_type": album_type,
            "artists": artists.iter().map(|n| serde_json::json!({"id": n, "name": n})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    #[test]
    fn a_single_artist_album_keeps_its_artist() {
        assert_eq!(
            album("album", &["Daft Punk"]).favorite_artist_name(),
            "Daft Punk"
        );
        // Un «best of» de un solo artista no es Various Artists (#488).
        assert_eq!(
            album("compilation", &["Queen"]).favorite_artist_name(),
            "Queen"
        );
    }
}

#[cfg(test)]
mod catalog_search_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn search_albums_upc_and_artists_retry_429_and_parse_candidates() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let upc_calls = Arc::new(AtomicUsize::new(0));
        let upc_calls_server = Arc::clone(&upc_calls);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let upc_calls_req = Arc::clone(&upc_calls_server);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = raw
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("");

                    let (status_line, extra_headers, body) = if target.contains("type=album")
                        && target.contains("upc%3A")
                    {
                        let attempt = upc_calls_req.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            (
                                "HTTP/1.1 429 Too Many Requests",
                                "Retry-After: 0\r\n",
                                r#"{"error":{"status":429,"message":"Rate limited"}}"#.to_string(),
                            )
                        } else {
                            // Simplified Spotify album payload omits external_ids.
                            (
                                "HTTP/1.1 200 OK",
                                "",
                                serde_json::json!({
                                    "albums": {
                                        "items": [{
                                            "id": "sp-alb-upc",
                                            "name": "Discovery (Deluxe Edition)",
                                            "total_tracks": 14,
                                            "artists": [{"id": "sp-art-1", "name": "Daft Punk"}]
                                        }],
                                        "total": 1,
                                        "limit": 10,
                                        "offset": 0,
                                        "next": null
                                    }
                                })
                                .to_string(),
                            )
                        }
                    } else if target.contains("type=album") {
                        (
                            "HTTP/1.1 200 OK",
                            "",
                            serde_json::json!({
                                "albums": {
                                    "items": [{
                                        "id": "sp-alb-text",
                                        "name": "Homework",
                                        "total_tracks": 16,
                                        "external_ids": {"upc": "0724384260927"},
                                        "artists": [{"id": "sp-art-1", "name": "Daft Punk"}]
                                    }],
                                    "total": 1,
                                    "limit": 10,
                                    "offset": 0,
                                    "next": null
                                }
                            })
                            .to_string(),
                        )
                    } else if target.contains("type=artist") {
                        (
                            "HTTP/1.1 200 OK",
                            "",
                            serde_json::json!({
                                "artists": {
                                    "items": [
                                        {"id": "sp-art-1", "name": "Daft Punk"}
                                    ],
                                    "total": 1,
                                    "limit": 10,
                                    "offset": 0,
                                    "next": null
                                }
                            })
                            .to_string(),
                        )
                    } else {
                        ("HTTP/1.1 404 Not Found", "", "{}".to_string())
                    };

                    let response = format!(
                        "{status_line}\r\n{extra_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        let client =
            SpotifyClient::new("test-token".to_string(), None, 9_999_999_999).with_api_base(base);

        let by_upc = client
            .search_albums_by_upc("072438-4960650", 10)
            .await
            .unwrap();
        assert_eq!(upc_calls.load(Ordering::SeqCst), 2, "retried once on 429");
        assert_eq!(
            by_upc,
            vec![SpotifyAlbumSearchResult {
                id: "sp-alb-upc".to_string(),
                title: "Discovery (Deluxe Edition)".to_string(),
                artist: "Daft Punk".to_string(),
                upc: Some("0724384960650".to_string()),
                total_tracks: Some(14),
            }]
        );

        let by_text = client
            .search_albums("Daft Punk Homework", 10)
            .await
            .unwrap();
        assert_eq!(
            by_text,
            vec![SpotifyAlbumSearchResult {
                id: "sp-alb-text".to_string(),
                title: "Homework".to_string(),
                artist: "Daft Punk".to_string(),
                upc: Some("0724384260927".to_string()),
                total_tracks: Some(16),
            }]
        );

        let artists = client.search_artists("Daft Punk", 10).await.unwrap();
        assert_eq!(
            artists,
            vec![SpotifyArtistSearchResult {
                id: "sp-art-1".to_string(),
                name: "Daft Punk".to_string(),
            }]
        );
    }
}
