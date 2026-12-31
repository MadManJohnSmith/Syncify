//! Tidal service - Authentication and library import
//!
//! Handles Tidal API access and importing favorites.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

const TIDAL_API_BASE: &str = "https://api.tidal.com/v1";

/// Default TTL for unavailable / unlisted album expansion cache (7 days)
pub const DEFAULT_UNAVAILABLE_ALBUM_TTL_SECS: i64 = 7 * 86400;

/// Tidal Album Expansion Classification Status (S145)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TidalAlbumExpansionStatus {
    Available,
    UnavailableFromProvider,
    RegionRestricted,
    TemporarilyFailed,
    AuthFailed,
    RateLimited,
    MalformedResponse,
}

impl TidalAlbumExpansionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::UnavailableFromProvider => "UnavailableFromProvider",
            Self::RegionRestricted => "RegionRestricted",
            Self::TemporarilyFailed => "TemporarilyFailed",
            Self::AuthFailed => "AuthFailed",
            Self::RateLimited => "RateLimited",
            Self::MalformedResponse => "MalformedResponse",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s {
            "UnavailableFromProvider" => Self::UnavailableFromProvider,
            "RegionRestricted" => Self::RegionRestricted,
            "TemporarilyFailed" => Self::TemporarilyFailed,
            "AuthFailed" => Self::AuthFailed,
            "RateLimited" => Self::RateLimited,
            "MalformedResponse" => Self::MalformedResponse,
            _ => Self::Available,
        }
    }
}

pub use syncify_core_domain::metadata::{
    get_tidal_cover_url, TidalAlbum, TidalArtist, TidalMediaMetadata, TidalSearchResponse,
    TidalSearchTracks, TidalTrack,
};

/// Los modelos compartidos admiten álbumes y artistas sin id porque el
/// descargador los construye así. En la biblioteca ese id es la clave: una
/// respuesta sin él falla al decodificar en vez de guardarse sin identificar.
pub(crate) trait ProviderIds {
    fn lacks_id(&self) -> bool;
}

impl ProviderIds for TidalArtist {
    fn lacks_id(&self) -> bool {
        self.id.is_none()
    }
}

impl ProviderIds for TidalAlbum {
    fn lacks_id(&self) -> bool {
        self.id.is_none() || self.artist.lacks_id() || self.artists.lacks_id()
    }
}

impl ProviderIds for TidalTrack {
    fn lacks_id(&self) -> bool {
        self.artist.lacks_id() || self.album.lacks_id()
    }
}

impl<T: ProviderIds> ProviderIds for Option<T> {
    fn lacks_id(&self) -> bool {
        self.as_ref().is_some_and(T::lacks_id)
    }
}

impl<T: ProviderIds> ProviderIds for Vec<T> {
    fn lacks_id(&self) -> bool {
        self.iter().any(T::lacks_id)
    }
}

impl ProviderIds for TidalSearchResponse {
    fn lacks_id(&self) -> bool {
        self.items.lacks_id() || self.tracks.as_ref().is_some_and(|t| t.items.lacks_id())
    }
}

pub(crate) fn with_provider_ids<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + ProviderIds,
{
    let value = T::deserialize(deserializer)?;
    if value.lacks_id() {
        return Err(serde::de::Error::custom(
            "missing field `id` in a Tidal album or artist",
        ));
    }
    Ok(value)
}

/// Lo que distingue esta edición de un homónimo.
fn release_identity(album: &TidalAlbum) -> crate::services::catalog_upsert::ReleaseIdentity<'_> {
    crate::services::catalog_upsert::ReleaseIdentity {
        tidal_id: album.id,
        upc: album.upc.as_deref(),
        release_date: album.release_date.as_deref(),
        total_tracks: album.number_of_tracks.and_then(|n| i32::try_from(n).ok()),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TidalAlbumTrackItem {
    Wrapped {
        #[serde(deserialize_with = "with_provider_ids")]
        item: TidalTrack,
    },
    Direct(#[serde(deserialize_with = "with_provider_ids")] TidalTrack),
}

impl TidalAlbumTrackItem {
    pub fn track(&self) -> &TidalTrack {
        match self {
            Self::Wrapped { item } => item,
            Self::Direct(t) => t,
        }
    }
}

/// Detailed Tidal Album Expansion Result (S145)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalAlbumExpansionResult {
    pub status: TidalAlbumExpansionStatus,
    pub http_status: Option<u16>,
    pub sub_status: Option<i32>,
    pub reason: Option<String>,
    pub tracks: Vec<TidalAlbumTrackItem>,
}

/// Classify HTTP errors during Tidal album track expansion (S145)
pub fn classify_album_expansion_error(
    status: reqwest::StatusCode,
    body: &str,
) -> (TidalAlbumExpansionStatus, Option<i32>, String) {
    let http_status = status.as_u16();
    let parsed_json: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let sub_status = parsed_json.as_ref().and_then(|v| {
        v.get("subStatus")
            .and_then(|s| s.as_i64())
            .map(|s| s as i32)
    });
    let user_msg = parsed_json
        .as_ref()
        .and_then(|v| {
            v.get("userMessage")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .and_then(|m| m.as_str())
        })
        .unwrap_or(body)
        .to_string();

    let msg_lower = user_msg.to_lowercase();
    let body_lower = body.to_lowercase();

    if http_status == 404
        || sub_status == Some(2001)
        || msg_lower.contains("not found")
        || body_lower.contains("asset not found")
    {
        (
            TidalAlbumExpansionStatus::UnavailableFromProvider,
            sub_status,
            user_msg,
        )
    } else if (http_status == 400 || http_status == 403)
        && (sub_status == Some(4005)
            || msg_lower.contains("not available in")
            || msg_lower.contains("country")
            || msg_lower.contains("region"))
    {
        (
            TidalAlbumExpansionStatus::RegionRestricted,
            sub_status,
            user_msg,
        )
    } else if http_status == 401
        || (http_status == 403 && !msg_lower.contains("region") && !msg_lower.contains("country"))
    {
        (TidalAlbumExpansionStatus::AuthFailed, sub_status, user_msg)
    } else if http_status == 429 {
        (TidalAlbumExpansionStatus::RateLimited, sub_status, user_msg)
    } else if http_status >= 500 {
        (
            TidalAlbumExpansionStatus::TemporarilyFailed,
            sub_status,
            user_msg,
        )
    } else {
        (
            TidalAlbumExpansionStatus::MalformedResponse,
            sub_status,
            user_msg,
        )
    }
}

/// S187: Decide whether another page must be fetched after ingesting a page of
/// a Tidal collection.
///
/// Contract:
///   - An empty page always ends pagination (defensive bound; offset advances
///     by the real page length on every round, so this terminates).
///   - A short-but-non-empty page CONTINUES while the provider-reported total
///     says items remain. Tidal's API returns `{limit, offset,
///     totalNumberOfItems, items}` with NO Spotify-style `next` field and can
///     return pages shorter than the requested limit mid-list (server-side
///     filtering), so `items.len() < limit` must NEVER be treated as end of
///     data — that exact bug truncated favorites at arbitrary totals ("91").
///   - A missing/malformed total (`<= 0`) falls back to "continue until an
///     empty page arrives" instead of stopping after one page.
pub fn should_continue_tidal_pagination(
    items_len: usize,
    accumulated_after: u64,
    provider_total: i64,
) -> bool {
    if items_len == 0 {
        return false;
    }
    if provider_total <= 0 {
        // Total unknown: keep walking until the API answers with an empty page.
        return true;
    }
    (accumulated_after as i64) < provider_total
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalFavoriteItem {
    #[serde(deserialize_with = "with_provider_ids")]
    pub item: TidalTrack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalFavoriteAlbumItem {
    #[serde(deserialize_with = "with_provider_ids")]
    pub item: TidalAlbum,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalPaginated {
    pub items: Vec<TidalFavoriteItem>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalAlbumTracksResponse {
    pub items: Vec<TidalAlbumTrackItem>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalAlbumPaginated {
    pub items: Vec<TidalFavoriteAlbumItem>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalFavoriteArtistItem {
    #[serde(deserialize_with = "with_provider_ids")]
    pub item: TidalArtist,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalArtistPaginated {
    pub items: Vec<TidalFavoriteArtistItem>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalPlaylist {
    pub uuid: String,
    pub title: String,
    pub description: Option<String>,
    #[serde(default, rename = "numberOfTracks")]
    pub track_count: i32,
    pub creator: Option<TidalPlaylistCreator>,
    pub public_playlist: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalPlaylistCreator {
    #[serde(default)]
    pub id: i64,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalPlaylistsResponse {
    pub items: Vec<TidalPlaylist>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TidalPlaylistTracksResponse {
    pub items: Vec<TidalPlaylistTrackItem>,
    #[serde(rename = "totalNumberOfItems")]
    pub total: i32,
}

#[derive(Debug, Clone)]
pub struct TidalPlaylistTrackItem {
    pub item: TidalTrack,
    pub item_type: String,
    /// Real date the item was added to the playlist (normalized UTC RFC 3339),
    /// extracted from outer `dateAdded`, inner `item.dateAdded`, or `created`.
    pub date_added: Option<String>,
}

impl TidalPlaylistTrackItem {
    /// Returns the normalized UTC RFC 3339 timestamp when Tidal reported one,
    /// or `None` when absent/unusable (never fabricates a date).
    pub fn added_at(&self) -> Option<String> {
        crate::services::import_pagination::normalize_optional_added_at(self.date_added.as_deref())
    }
}

pub(crate) fn extract_tidal_playlist_item_added_at(raw: &serde_json::Value) -> Option<String> {
    use crate::services::import_pagination::{
        normalize_optional_added_at, normalize_optional_unix_added_at,
    };

    let parse_value = |v: &serde_json::Value| -> Option<String> {
        if let Some(s) = v.as_str() {
            normalize_optional_added_at(Some(s))
        } else if let Some(n) = v.as_i64() {
            normalize_optional_unix_added_at(Some(n))
        } else {
            None
        }
    };

    raw.get("dateAdded")
        .and_then(parse_value)
        .or_else(|| {
            raw.get("item")
                .and_then(|item| item.get("dateAdded"))
                .and_then(parse_value)
        })
        .or_else(|| raw.get("created").and_then(parse_value))
}

impl<'de> Deserialize<'de> for TidalPlaylistTrackItem {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = serde_json::Value::deserialize(deserializer)?;
        let item_val = raw
            .get("item")
            .ok_or_else(|| serde::de::Error::missing_field("item"))?;
        let item: TidalTrack =
            with_provider_ids(item_val.clone()).map_err(serde::de::Error::custom)?;
        let item_type = raw
            .get("type")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| serde::de::Error::missing_field("type"))?
            .to_string();
        let date_added = extract_tidal_playlist_item_added_at(&raw);
        Ok(Self {
            item,
            item_type,
            date_added,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
struct TidalAlbumSearchItems {
    #[serde(default, deserialize_with = "with_provider_ids")]
    items: Vec<TidalAlbum>,
}

#[derive(Debug, Clone, Deserialize)]
struct TidalAlbumSearchResponse {
    #[serde(default)]
    albums: Option<TidalAlbumSearchItems>,
    #[serde(default, deserialize_with = "with_provider_ids")]
    items: Option<Vec<TidalAlbum>>,
}

impl TidalAlbumSearchResponse {
    fn into_items(self) -> Vec<TidalAlbum> {
        match self.albums {
            Some(albums) if !albums.items.is_empty() => albums.items,
            _ => self.items.unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct TidalArtistSearchItems {
    #[serde(default, deserialize_with = "with_provider_ids")]
    items: Vec<TidalArtist>,
}

#[derive(Debug, Clone, Deserialize)]
struct TidalArtistSearchResponse {
    #[serde(default)]
    artists: Option<TidalArtistSearchItems>,
    #[serde(default, deserialize_with = "with_provider_ids")]
    items: Option<Vec<TidalArtist>>,
}

impl TidalArtistSearchResponse {
    fn into_items(self) -> Vec<TidalArtist> {
        match self.artists {
            Some(artists) if !artists.items.is_empty() => artists.items,
            _ => self.items.unwrap_or_default(),
        }
    }
}

/// Album candidate returned by Tidal catalogue search (`/search/albums`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TidalAlbumSearchResult {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub total_tracks: Option<i32>,
}

/// Artist candidate returned by Tidal catalogue search (`/search/artists`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TidalArtistSearchResult {
    pub id: String,
    pub name: String,
}

/// Simplified search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct TidalSearchResult {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
    pub quality: Option<String>,
    #[serde(default)]
    pub track_number: Option<i32>,
    /// Catalogue copy tagged `HIRES_LOSSLESS`.
    #[serde(default)]
    pub hires: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub album_id: Option<i64>,
    /// `album.type` y artista del álbum, si la respuesta los trae (#664). La
    /// búsqueda de pistas suele omitirlos: `get_album` los completa.
    #[serde(default)]
    pub release_type: Option<String>,
    #[serde(default)]
    pub release_artist: Option<String>,
}

/// Detailed report for single playlist scoped import (S164)
#[cfg(any(test, feature = "test-helpers"))]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TidalSinglePlaylistImportReport {
    pub account_id: i64,
    pub playlist_db_id: i64,
    pub playlist_uuid: String,
    pub playlist_name: String,
    pub total_tracks_in_playlist: i32,
    pub tracks_processed: usize,
    pub new_canonical_tracks: usize,
    pub new_source_mappings: usize,
    pub new_playlist_links: usize,
    pub deduped_existing_tracks: usize,
    pub metadata_updates: usize,
    pub ghost_candidates: usize,
    pub failed_expansions: usize,
    pub tracks_changed_unique: usize,
}

/// Tidal API client
/// Public profile of the account behind a stored session (`GET /users/{id}`).
///
/// Used by the per-account identity refresh: the device-flow payload carries no
/// profile, so the username (or written name) comes from this endpoint. Every
/// field is optional — Tidal omits what it does not want to expose.
#[derive(Debug, Clone, Deserialize)]
pub struct TidalUserProfile {
    pub id: Option<i64>,
    pub username: Option<String>,
    pub email: Option<String>,
    #[serde(rename = "firstName")]
    pub first_name: Option<String>,
    #[serde(rename = "lastName")]
    pub last_name: Option<String>,
}

impl TidalUserProfile {
    /// Best human-readable name available: the written name first, then the
    /// username Tidal shows to other users.
    pub fn best_display_name(&self) -> Option<String> {
        let full: String = [self.first_name.as_deref(), self.last_name.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !full.trim().is_empty() {
            return Some(full);
        }
        self.username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }
}

pub struct TidalClient {
    client: Client,
    access_token: String,
    pub(crate) user_id: Option<String>,
    country_code: String,
    /// S187: API base URL. Defaults to the production endpoint; overridable so
    /// regression tests can point the client at a local mock Tidal server.
    base_url: String,
}

impl TidalClient {
    pub fn new(access_token: String) -> Self {
        Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_else(|_| Client::new()),
            access_token,
            user_id: None,
            country_code: "MX".into(), // Default, will be updated
            // Costura de pruebas, como `SYNCIFY_QOBUZ_API_BASE`.
            base_url: std::env::var("SYNCIFY_TIDAL_API_BASE")
                .ok()
                .filter(|base| !base.trim().is_empty())
                .unwrap_or_else(|| TIDAL_API_BASE.to_string()),
        }
    }

    pub fn with_user(mut self, user_id: String, country_code: String) -> Self {
        self.user_id = Some(user_id);
        self.country_code = country_code;
        self
    }

    /// FIX 2026-08-25: sustituye el bearer token tras un refresh forzado en
    /// caliente (reintento post-401 dentro del mismo sync, sin reconstruir el
    /// cliente ni perder user/country).
    pub fn set_access_token(&mut self, access_token: String) {
        self.access_token = access_token;
    }

    /// S187: override the API base URL (used by regression tests against a
    /// local mock server; harmless in production where it is never called).
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    fn handle_api_error(status: reqwest::StatusCode, body: &str, endpoint: &str) -> String {
        let sanitized_body = crate::commands::redact_auth_payload(body);
        if status.as_u16() == 401 || status.as_u16() == 403 {
            tracing::warn!(
                endpoint = %endpoint,
                http_status = status.as_u16(),
                credentials_invalid = true,
                "[Tidal Auth Diagnostics] Tidal API authentication rejected (HTTP {})", status.as_u16()
            );
            format!(
                "RequiresAuth: Tidal API authentication failed (HTTP {}): {}",
                status, sanitized_body
            )
        } else {
            format!("Tidal API error {}: {}", status, sanitized_body)
        }
    }

    /// S187: Fetch one page of a Tidal collection, retrying transient failures
    /// once with a short backoff before giving up.
    ///
    /// Contract (S187):
    ///   - Transient errors (HTTP 429/5xx, network failures) are retried with a
    ///     500 ms backoff (2 attempts total).
    ///   - Authentication/authorization failures ("RequiresAuth: ...", 401/403)
    ///     are terminal and returned immediately so the caller can surface them.
    pub(crate) async fn fetch_page_with_retry<T, F, Fut>(
        &self,
        flow: &str,
        offset: i32,
        fetch: F,
    ) -> Result<T, String>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        let max_attempts = crate::services::network_settings::max_attempts(2);
        for attempt in 1..=max_attempts {
            match fetch().await {
                Ok(page) => return Ok(page),
                Err(e) => {
                    if !crate::services::http_retry::is_transient_error_message(&e)
                        || attempt >= max_attempts
                    {
                        return Err(e);
                    }
                    tracing::warn!(
                        "[S187] Tidal {} page at offset {} failed (attempt {}/{}), retrying after backoff: {}",
                        flow, offset, attempt, max_attempts, e
                    );
                    tokio::time::sleep(crate::services::network_settings::delay(
                        std::time::Duration::from_millis(500),
                    ))
                    .await;
                }
            }
        }
        unreachable!("retry loop always returns")
    }

    /// S187 wrapper: favorite tracks page with transient-failure retry.
    pub async fn get_favorites_with_retry(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalPaginated, String> {
        self.fetch_page_with_retry("favorite tracks", offset, || {
            self.get_favorites(offset, limit)
        })
        .await
    }

    /// S187 wrapper: favorite albums page with transient-failure retry.
    pub async fn get_favorite_albums_with_retry(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalAlbumPaginated, String> {
        self.fetch_page_with_retry("favorite albums", offset, || {
            self.get_favorite_albums(offset, limit)
        })
        .await
    }

    /// S187 wrapper: favorite artists page with transient-failure retry.
    pub async fn get_favorite_artists_with_retry(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalArtistPaginated, String> {
        self.fetch_page_with_retry("favorite artists", offset, || {
            self.get_favorite_artists(offset, limit)
        })
        .await
    }

    /// S187 wrapper: playlists page with transient-failure retry.
    pub async fn get_playlists_with_retry(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalPlaylistsResponse, String> {
        self.fetch_page_with_retry("playlists", offset, || self.get_playlists(offset, limit))
            .await
    }

    /// S187 wrapper: playlist tracks page with transient-failure retry.
    pub async fn get_playlist_tracks_with_retry(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<TidalPlaylistTracksResponse, String> {
        self.fetch_page_with_retry("playlist tracks", offset, || {
            self.get_playlist_tracks(playlist_id, offset, limit)
        })
        .await
    }

    /// Profile of the account behind the stored session (`GET /users/{id}`).
    ///
    /// Identity refresh only: never used by sync, so a failure here can only
    /// leave the account with its generic name.
    pub async fn get_user_profile(&self) -> Result<TidalUserProfile, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;

        let url = format!("{}/users/{}", self.base_url, user_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .get(&url)
                .query(&[("countryCode", self.country_code.as_str())]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }

        response
            .json()
            .await
            .map_err(|e| format!("Failed to parse user profile: {}", e))
    }

    /// Subscription behind the stored session (`GET /users/{id}/subscription`),
    /// for the subscription refresh (#444). The body (`status`, `validUntil`)
    /// is interpreted by `commands::account_subscription_refresh`.
    pub async fn get_subscription(&self) -> Result<serde_json::Value, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/subscription", self.base_url, user_id);
        let response = self
            .send_get_with_429_retry(
                "subscription",
                &url,
                &[("countryCode", self.country_code.as_str())],
            )
            .await?;
        response
            .json()
            .await
            .map_err(|e| format!("Failed to parse subscription: {}", e))
    }

    /// GET a Tidal page honoring `Retry-After` on 429.
    ///
    /// The client used to fail the whole page on the first 429. The contract
    /// (ADR-0006, decisión 14) requires the server-directed wait to be
    /// respected, clamped by `rate_limiter::MAX_429_PENALTY`; other failures
    /// keep the caller's existing error text untouched.
    async fn send_get_with_429_retry(
        &self,
        flow: &str,
        url: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, String> {
        let max_attempts = crate::services::network_settings::max_attempts(3);
        let mut attempt = 0u32;
        loop {
            let response = syncify_core_domain::account_http::send(
                syncify_core_domain::account_http::Provider::Tidal,
                &self.access_token,
                self.client.get(url).query(query),
            )
            .await
            .map_err(|e| e.into_message("Request failed"))?;

            let status = response.status();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt + 1 < max_attempts {
                attempt += 1;
                let delay = crate::services::network_settings::rate_limit_delay(
                    crate::services::rate_limiter::retry_after_delay(
                        response.headers(),
                        std::time::Duration::from_millis(500),
                    ),
                );
                tracing::warn!(
                    "[S187][tidal] {} rate limited (attempt {}/{}), retrying in {:?}",
                    flow,
                    attempt,
                    max_attempts,
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(Self::handle_api_error(status, &body, url));
            }

            return Ok(response);
        }
    }

    /// GET a JSON resource of the v1 API for the account's country, with the
    /// `Retry-After` handling of `send_get_with_429_retry`.
    pub(super) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        flow: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, String> {
        let url = format!("{}/{}", self.base_url, path);
        let mut full_query = vec![("countryCode", self.country_code.as_str())];
        full_query.extend_from_slice(query);
        self.send_get_with_429_retry(flow, &url, &full_query)
            .await?
            .json()
            .await
            .map_err(|e| format!("Failed to parse Tidal {}: {}", flow, e))
    }

    /// Get user's favorite tracks (paginated)
    pub async fn get_favorites(&self, offset: i32, limit: i32) -> Result<TidalPaginated, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;

        let url = format!("{}/users/{}/favorites/tracks", self.base_url, user_id);

        let response = self
            .send_get_with_429_retry(
                "favorite tracks",
                &url,
                &[
                    ("countryCode", self.country_code.as_str()),
                    ("offset", &offset.to_string()),
                    ("limit", &limit.to_string()),
                ],
            )
            .await?;

        response
            .json()
            .await
            .map_err(|e| format!("Failed to parse: {}", e))
    }

    /// Get user's favorite albums (paginated)
    pub async fn get_favorite_albums(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalAlbumPaginated, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;

        let url = format!("{}/users/{}/favorites/albums", self.base_url, user_id);

        let response = self
            .send_get_with_429_retry(
                "favorite albums",
                &url,
                &[
                    ("countryCode", self.country_code.as_str()),
                    ("offset", &offset.to_string()),
                    ("limit", &limit.to_string()),
                ],
            )
            .await?;

        response
            .json::<TidalAlbumPaginated>()
            .await
            .map_err(|e| format!("Failed to parse albums: {}", e))
    }

    /// Get user's favorite artists (paginated)
    pub async fn get_favorite_artists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalArtistPaginated, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;

        let url = format!("{}/users/{}/favorites/artists", self.base_url, user_id);

        let response = self
            .send_get_with_429_retry(
                "favorite artists",
                &url,
                &[
                    ("countryCode", self.country_code.as_str()),
                    ("offset", &offset.to_string()),
                    ("limit", &limit.to_string()),
                ],
            )
            .await?;

        response
            .json::<TidalArtistPaginated>()
            .await
            .map_err(|e| format!("Failed to parse artists: {}", e))
    }

    /// Add a track to Tidal favorites (POST /users/{id}/favorites/tracks)
    pub async fn add_favorite_track(&self, track_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/favorites/tracks", self.base_url, user_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.post(&url).form(&[
                ("trackId", &track_id.to_string()),
                ("countryCode", &self.country_code),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Remove a track from Tidal favorites (DELETE /users/{id}/favorites/tracks/{trackId})
    pub async fn remove_favorite_track(&self, track_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!(
            "{}/users/{}/favorites/tracks/{}",
            self.base_url, user_id, track_id
        );

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .delete(&url)
                .query(&[("countryCode", &self.country_code)]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Add an album to Tidal favorites (POST /users/{id}/favorites/albums)
    pub async fn add_favorite_album(&self, album_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/favorites/albums", self.base_url, user_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.post(&url).form(&[
                ("albumId", &album_id.to_string()),
                ("countryCode", &self.country_code),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Remove an album from Tidal favorites (DELETE /users/{id}/favorites/albums/{albumId})
    pub async fn remove_favorite_album(&self, album_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!(
            "{}/users/{}/favorites/albums/{}",
            self.base_url, user_id, album_id
        );

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .delete(&url)
                .query(&[("countryCode", &self.country_code)]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Add an artist to Tidal favorites (POST /users/{id}/favorites/artists)
    pub async fn add_favorite_artist(&self, artist_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/favorites/artists", self.base_url, user_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.post(&url).form(&[
                ("artistId", &artist_id.to_string()),
                ("countryCode", &self.country_code),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Remove an artist from Tidal favorites (DELETE /users/{id}/favorites/artists/{artistId})
    pub async fn remove_favorite_artist(&self, artist_id: i64) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!(
            "{}/users/{}/favorites/artists/{}",
            self.base_url, user_id, artist_id
        );

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .delete(&url)
                .query(&[("countryCode", &self.country_code)]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Get user's playlists (paginated)
    pub async fn get_playlists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<TidalPlaylistsResponse, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/playlists", self.base_url, user_id);

        let response = self
            .send_get_with_429_retry(
                "playlists",
                &url,
                &[
                    ("countryCode", self.country_code.as_str()),
                    ("offset", &offset.to_string()),
                    ("limit", &limit.to_string()),
                ],
            )
            .await?;

        response
            .json()
            .await
            .map_err(|e| format!("Parse error: {}", e))
    }

    /// Get tracks in a playlist (paginated)
    pub async fn get_playlist_tracks(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<TidalPlaylistTracksResponse, String> {
        let url = format!("{}/playlists/{}/items", self.base_url, playlist_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.get(&url).query(&[
                ("countryCode", self.country_code.as_str()),
                ("offset", &offset.to_string()),
                ("limit", &limit.to_string()),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }

        response
            .json()
            .await
            .map_err(|e| format!("Failed to parse playlist tracks: {}", e))
    }

    /// Create a playlist on the user's Tidal account and return its remote id.
    ///
    /// Used by the migration engine when `create_playlists` is on: POST to the
    /// same user playlists collection `get_playlists` reads
    /// (`/users/{user_id}/playlists`, form-encoded like `add_favorite_track`).
    /// The response carries the new playlist under `uuid` (or `id`).
    pub async fn create_playlist(&self, name: &str, description: &str) -> Result<String, String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;
        let url = format!("{}/users/{}/playlists", self.base_url, user_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .post(&url)
                .query(&[("countryCode", self.country_code.as_str())])
                .form(&[("title", name), ("description", description)]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }

        let payload: serde_json::Value = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse created playlist: {}", e))?;

        let id = payload["uuid"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| payload["id"].as_i64().map(|v| v.to_string()))
            .or_else(|| payload["id"].as_str().map(|s| s.to_string()));

        id.ok_or_else(|| format!("No playlist id in Tidal create response: {}", payload))
    }

    /// Playlist y su ETag (`GET /playlists/{uuid}`). Tidal exige ese ETag en
    /// `If-None-Match` para aceptar cambios sobre la playlist.
    pub async fn get_playlist(
        &self,
        playlist_id: &str,
    ) -> Result<(TidalPlaylist, Option<String>), String> {
        let url = format!("{}/playlists/{}", self.base_url, playlist_id);
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .get(&url)
                .query(&[("countryCode", self.country_code.as_str())]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let playlist = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse playlist: {}", e))?;
        Ok((playlist, etag))
    }

    /// Ids de las pistas de una página de la playlist y el total de elementos.
    /// Los vídeos se omiten: Syncify no los gestiona.
    pub async fn get_playlist_item_ids(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<(Vec<String>, i32), String> {
        let url = format!("{}/playlists/{}/items", self.base_url, playlist_id);
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.get(&url).query(&[
                ("countryCode", self.country_code.as_str()),
                ("offset", &offset.to_string()),
                ("limit", &limit.to_string()),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }
        let page: serde_json::Value = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse playlist items: {}", e))?;
        let ids = page["items"]
            .as_array()
            .ok_or("Failed to parse playlist items: no items")?
            .iter()
            .filter(|entry| entry["type"].as_str() != Some("video"))
            .filter_map(|entry| entry["item"]["id"].as_i64())
            .map(|id| id.to_string())
            .collect();
        let total = page["totalNumberOfItems"].as_i64().unwrap_or(0) as i32;
        Ok((ids, total))
    }

    /// Add tracks to a Tidal playlist
    /// (POST `/playlists/{playlist_id}/items`, the same collection
    /// `get_playlist_tracks` reads, form-encoded `trackIds`).
    ///
    /// Tidal rechaza la petición sin el ETag vigente de la playlist. Con
    /// `allow_duplicates` una pista repetida conserva sus ocurrencias; sin él,
    /// Tidal omite las que ya están.
    pub async fn add_playlist_tracks(
        &self,
        playlist_id: &str,
        track_ids: &[String],
        allow_duplicates: bool,
    ) -> Result<(), String> {
        if track_ids.is_empty() {
            return Ok(());
        }

        let (_, etag) = self.get_playlist(playlist_id).await?;
        let url = format!("{}/playlists/{}/items", self.base_url, playlist_id);
        let joined = track_ids.join(",");

        let mut request = self
            .client
            .post(&url)
            .query(&[("countryCode", self.country_code.as_str())])
            .form(&[
                ("trackIds", joined.as_str()),
                ("onArtifactNotFound", "SKIP"),
                ("onDupes", if allow_duplicates { "ADD" } else { "SKIP" }),
            ]);
        if let Some(etag) = etag {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            request,
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Err(Self::handle_api_error(status, &body, &url))
        }
    }

    /// Metadatos de un ítem concreto, sin materializarlo en biblioteca.
    pub async fn get_track(&self, track_id: i64) -> Result<TidalTrack, String> {
        let url = format!("{}/tracks/{}", self.base_url, track_id);
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .get(&url)
                .query(&[("countryCode", self.country_code.as_str())]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }
        let body = response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| format!("Failed to parse track: {}", e))?;
        with_provider_ids(body).map_err(|e| format!("Failed to parse track: {}", e))
    }

    /// El release completo: la búsqueda de pistas no dice si es recopilación.
    pub async fn get_album(&self, album_id: i64) -> Result<TidalAlbum, String> {
        let url = format!("{}/albums/{}", self.base_url, album_id);
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client
                .get(&url)
                .query(&[("countryCode", self.country_code.as_str())]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }
        let body = response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| format!("Failed to parse album: {}", e))?;
        with_provider_ids(body).map_err(|e| format!("Failed to parse album: {}", e))
    }

    /// Get tracks in an album (paginated)
    pub async fn get_album_tracks(
        &self,
        album_id: i64,
        offset: i32,
        limit: i32,
    ) -> Result<TidalAlbumTracksResponse, String> {
        let url = format!("{}/albums/{}/tracks", self.base_url, album_id);

        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.get(&url).query(&[
                ("countryCode", self.country_code.as_str()),
                ("offset", &offset.to_string()),
                ("limit", &limit.to_string()),
            ]),
        )
        .await
        .map_err(|e| e.into_message("Request failed"))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Self::handle_api_error(status, &body, &url));
        }

        response
            .json::<TidalAlbumTracksResponse>()
            .await
            .map_err(|e| format!("Failed to parse album tracks: {}", e))
    }

    /// Get tracks in an album with granular status classification (S145)
    pub async fn get_album_tracks_expanded(
        &self,
        album_id: i64,
        offset: i32,
        limit: i32,
    ) -> Result<TidalAlbumExpansionResult, String> {
        let url = format!("{}/albums/{}/tracks", self.base_url, album_id);

        let response = match syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.get(&url).query(&[
                ("countryCode", self.country_code.as_str()),
                ("offset", &offset.to_string()),
                ("limit", &limit.to_string()),
            ]),
        )
        .await
        {
            Ok(resp) => resp,
            // La cuenta no puede usarse: no es un fallo pasajero del álbum.
            Err(syncify_core_domain::account_http::SendError::Refused(reason))
                if matches!(
                    crate::services::session_verdict::refusal_of(&reason),
                    Some(
                        crate::services::session_verdict::Refusal::Expired(_)
                            | crate::services::session_verdict::Refusal::Blocked(_)
                    )
                ) =>
            {
                return Ok(TidalAlbumExpansionResult {
                    status: TidalAlbumExpansionStatus::AuthFailed,
                    http_status: None,
                    sub_status: None,
                    reason: Some(reason),
                    tracks: Vec::new(),
                });
            }
            Err(e) => {
                return Ok(TidalAlbumExpansionResult {
                    status: TidalAlbumExpansionStatus::TemporarilyFailed,
                    http_status: None,
                    sub_status: None,
                    reason: Some(format!("Request failed: {}", e)),
                    tracks: Vec::new(),
                });
            }
        };

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let (expansion_status, sub_status, reason) =
                classify_album_expansion_error(status, &body);
            return Ok(TidalAlbumExpansionResult {
                status: expansion_status,
                http_status: Some(status.as_u16()),
                sub_status,
                reason: Some(reason),
                tracks: Vec::new(),
            });
        }

        match response.json::<TidalAlbumTracksResponse>().await {
            Ok(data) => Ok(TidalAlbumExpansionResult {
                status: TidalAlbumExpansionStatus::Available,
                http_status: Some(status.as_u16()),
                sub_status: None,
                reason: None,
                tracks: data.items,
            }),
            Err(e) => Ok(TidalAlbumExpansionResult {
                status: TidalAlbumExpansionStatus::MalformedResponse,
                http_status: Some(status.as_u16()),
                sub_status: None,
                reason: Some(format!("Failed to parse album tracks JSON: {}", e)),
                tracks: Vec::new(),
            }),
        }
    }

    /// Import all favorites to database
    pub async fn import_favorites(
        &self,
        db: &SqlitePool,
        account_id: i64,
        window: Option<&tauri::Window>,
    ) -> Result<super::ImportResult, String> {
        let tidal_service_id = self.get_service_id(db, "tidal").await?;

        // First, get total count for progress
        let first_page = self.get_favorites(0, 1).await?;
        let total_tracks = first_page.total;

        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "tidal",
                "started",
                0,
                total_tracks as u64,
                &format!("Starting import of {} favorite tracks...", total_tracks),
            );
        }

        let mut offset = 0;
        let limit = 10; // Reduced for constant feedback (S78)
        let mut imported = 0;
        let mut skipped = 0;
        // Route 2 (2026-10-18): Tidal re-reads offset windows (server-side
        // filtering + offset arithmetic), so a walk that counts repeats as
        // progress stops early and loses the tail. De-duplicate by item id and
        // stop only on an empty page (bounded below).
        let mut favorite_item_ids: std::collections::HashSet<i64> =
            std::collections::HashSet::new();
        let mut favorite_items_duplicated: u64 = 0;

        loop {
            // S187: a transient failure that survives retries must NOT abort the
            // whole import silently — record the gap and finish with what we have.
            let page = match self.get_favorites_with_retry(offset, limit).await {
                Ok(p) => p,
                Err(e) => {
                    if !crate::services::http_retry::is_transient_error_message(&e) {
                        return Err(e);
                    }
                    tracing::warn!(
                        "[S187][tidal] legacy favorites: page at offset {} failed after retry: {} — importadas {} de {} provider",
                        offset, e, imported + skipped, total_tracks
                    );
                    break;
                }
            };

            if page.items.is_empty() {
                break;
            }

            tracing::debug!(
                "Tidal: Processing {} favorites (Batch Start)",
                page.items.len()
            );

            let mut tx = db
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(|e| format!("Failed to start transaction: {}", e))?;

            for item in page.items.iter() {
                if !favorite_item_ids.insert(item.item.id) {
                    favorite_items_duplicated += 1;
                    continue;
                }
                let track = &item.item;

                // 1. Artist
                let raw_artist = track
                    .artist
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                let artist_name = syncify_core_domain::metadata::sanitize_artist_name(&raw_artist);
                let artist_res: Option<(i64,)> = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                    "INSERT OR IGNORE INTO artists (name) VALUES (?) RETURNING id",
                )
                .bind(&artist_name)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e: sqlx::Error| e.to_string())?;

                let artist_id = if let Some(row) = artist_res {
                    row.0
                } else {
                    sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                        "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
                    )
                    .bind(&artist_name)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e: sqlx::Error| e.to_string())?
                    .0
                };

                // 2. Album
                let album_id = if let Some(ref album) = track.album {
                    let is_comp = album.is_compilation();
                    let effective_album_artist_id = if is_comp {
                        crate::import_cache::get_or_create_canonical_various_artists_conn(&mut tx)
                            .await?
                    } else {
                        artist_id
                    };
                    let is_comp_val: i64 = if is_comp { 1 } else { 0 };
                    let clean_album_title =
                        syncify_core_domain::metadata::sanitize_album_title(&album.title);

                    let existing_id: Option<i64> = if is_comp {
                        crate::services::catalog_upsert::find_compilation_album(
                            &mut tx,
                            &clean_album_title,
                            effective_album_artist_id,
                            &release_identity(album),
                        )
                        .await
                        .map_err(|e| e.to_string())?
                    } else {
                        None
                    };

                    let album_id = if let Some(eid) = existing_id {
                        let _ = crate::db::write_or_log("import_favorites", sqlx::query(
                            "UPDATE albums SET is_compilation = 1, tidal_id = COALESCE(tidal_id, ?) WHERE id = ?"
                        )
                        .bind(album.id)
                        .bind(eid)
                        .execute(&mut *tx)).await;
                        eid
                    } else {
                        let aid: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                            "INSERT INTO albums (title, release_date, total_tracks, cover_art_url, tidal_id, label, upc, is_compilation)
                             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                             ON CONFLICT(tidal_id) WHERE tidal_id IS NOT NULL DO UPDATE SET
                                title = excluded.title,
                                label = COALESCE(albums.label, excluded.label),
                                upc = COALESCE(albums.upc, excluded.upc),
                                is_compilation = CASE WHEN excluded.is_compilation = 1 THEN 1 ELSE albums.is_compilation END
                             RETURNING id"
                        )
                        .bind(&clean_album_title)
                        .bind(crate::services::library_values::release_date_opt(album.release_date.as_deref()))
                        .bind(album.number_of_tracks.map(i64::from))
                        .bind(album.cover_url())
                        .bind(album.id)
                        .bind(&album.label)
                        .bind(&album.upc)
                        .bind(is_comp_val)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?;
                        aid.0
                    };

                    let _ = sqlx::query("INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
                        .bind(album_id)
                        .bind(effective_album_artist_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?;

                    Some(album_id)
                } else {
                    None
                };

                // 3. Track
                let (cleaned_title, feat_artists) =
                    syncify_core_domain::metadata::clean_title_and_extract_featured(&track.title);
                let clean_track_title =
                    syncify_core_domain::metadata::sanitize_track_title(&cleaned_title);
                let canonical_q = track.audio_quality.as_deref().map(|q| {
                    syncify_core_domain::quality::classify_audio_tier(None, None, None, Some(q))
                        .as_str()
                        .to_string()
                });
                let tid: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                    r#"
                    INSERT INTO tracks (title, album_id, duration_ms, isrc, track_number, disc_number, audio_quality)
                    VALUES (?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT(isrc) DO UPDATE SET
                        album_id = COALESCE(tracks.album_id, excluded.album_id),
                        track_number = COALESCE(tracks.track_number, excluded.track_number),
                        disc_number = COALESCE(tracks.disc_number, excluded.disc_number),
                        audio_quality = CASE
                            WHEN tracks.audio_quality = 'hires' THEN 'hires'
                            WHEN excluded.audio_quality = 'hires' THEN 'hires'
                            WHEN tracks.audio_quality = 'lossless' THEN 'lossless'
                            WHEN excluded.audio_quality = 'lossless' THEN 'lossless'
                            ELSE COALESCE(excluded.audio_quality, tracks.audio_quality)
                        END
                    RETURNING id
                    "#,
                )
                .bind(&clean_track_title)
                .bind(album_id)
                .bind(i64::from(track.duration) * 1000)
                .bind(crate::services::library_values::canonical_isrc(track.isrc.as_deref()))
                .bind(track.track_number)
                .bind(track.volume_number)
                .bind(canonical_q.as_deref())
                .fetch_one(&mut *tx)
                .await
                .map_err(|e: sqlx::Error| e.to_string())?;

                let track_id = tid.0;

                // Beta #42/#43 y reglas #44: si la pista ya estaba en otro álbum, la

                // edición que llegó se liga (o la pista pasa al disco original).

                if let (Some(album_db_id), Some(album)) = (album_id, track.album.as_ref()) {
                    let incoming_is_original = album
                        .album_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("ALBUM"))
                        && !album.is_compilation();

                    crate::services::orphan_albums::settle_imported_track_album_conn(
                        &mut tx,
                        track_id,
                        album_db_id,
                        incoming_is_original,
                    )
                    .await?;
                }

                // 4. Link artist
                let _ = sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
                    .bind(track_id)
                    .bind(artist_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e: sqlx::Error| e.to_string())?;

                // F4.3: Detect featured artists in track title and link with role = 'featured'
                for feat_name in feat_artists {
                    let clean_feat_name =
                        syncify_core_domain::metadata::sanitize_artist_name(&feat_name);
                    let feat_aid: Option<i64> =
                        sqlx::query_scalar("SELECT id FROM artists WHERE name = ? COLLATE NOCASE")
                            .bind(&clean_feat_name)
                            .fetch_optional(&mut *tx)
                            .await
                            .ok()
                            .flatten();
                    let final_feat_id = match feat_aid {
                        Some(id) => id,
                        None => {
                            crate::db::write_or_log("import_featured_artist", sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id=id RETURNING id").bind(&clean_feat_name).fetch_one(&mut *tx)).await.unwrap_or(0)
                        }
                    };
                    if final_feat_id > 0 && final_feat_id != artist_id {
                        let _ = crate::db::write_or_log("import_favorites", sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
                            .bind(track_id)
                            .bind(final_feat_id)
                            .execute(&mut *tx)).await;
                    }
                }

                // Add to library entry
                let result = sqlx::query(
                    "INSERT OR IGNORE INTO library_entries (account_id, track_id, is_liked) VALUES (?, ?, 1)"
                )
                .bind(account_id)
                .bind(track_id)
                .execute(&mut *tx)
                .await
                .map_err(|e: sqlx::Error| e.to_string())?;

                if result.rows_affected() > 0 {
                    imported += 1;
                } else {
                    skipped += 1;
                }

                // 5. Source
                let (bit_depth, sample_rate) = self.parse_quality(&track.audio_quality);
                let _ = sqlx::query("INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available) VALUES (?, ?, ?, 'FLAC', ?, ?, 1)")
                    .bind(track_id)
                    .bind(tidal_service_id)
                    .bind(track.id.to_string())
                    .bind(bit_depth)
                    .bind(sample_rate)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e: sqlx::Error| e.to_string())?;

                if let Some(w) = window {
                    let total = page.total as u64;
                    let current = (imported + skipped) as u64;
                    if current.is_multiple_of(50) || current == total {
                        crate::commands::emit_import_progress(
                            w,
                            "tidal",
                            "progress",
                            current,
                            total,
                            &format!("Processed {} favorites", current),
                        );
                    }
                }
            }

            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit favorites: {}", e))?;

            // S187/Route 2: advance by the REAL page length (a short page mid-list
            // is not end-of-data). Items repeated across pages are skipped above,
            // so the walk only ends on an empty page; the bound below is a
            // belt-and-braces stop against a provider that never sends one.
            offset += page.items.len() as i32;
            if page.total > 0 && offset > page.total + limit * 2 {
                tracing::warn!(
                    "[S187][tidal] legacy favorites pagination ran past the provider total (offset {}, total {}); stopping",
                    offset,
                    page.total
                );
                break;
            }
        }

        if favorite_items_duplicated > 0 {
            tracing::info!(
                "[S187][tidal] legacy import_favorites: {} ítems repetidos entre páginas omitidos",
                favorite_items_duplicated
            );
        }
        tracing::info!(
            "[S187][tidal] legacy import_favorites: importadas {} de {} (skipped {})",
            imported,
            total_tracks,
            skipped
        );
        Ok(super::ImportResult { imported, skipped })
    }

    pub async fn import_favorite_albums(
        &self,
        db: &SqlitePool,
        _account_id: i64,
        window: Option<&tauri::Window>,
    ) -> Result<super::ImportResult, String> {
        // First, get total count
        let first_page = self.get_favorite_albums(0, 1).await?;
        let total_albums = first_page.total;

        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "tidal_albums",
                "started",
                0,
                total_albums as u64,
                &format!("Starting import of {} favorite albums...", total_albums),
            );
        }

        let mut offset = 0;
        let limit = 20; // Warp Speed Batch
        let mut imported = 0;
        let skipped = 0;

        loop {
            // S187: warn-and-continue on transient page failures (never silent).
            let page = match self.get_favorite_albums_with_retry(offset, limit).await {
                Ok(p) => p,
                Err(e) => {
                    if !crate::services::http_retry::is_transient_error_message(&e) {
                        return Err(e);
                    }
                    tracing::warn!(
                        "[S187][tidal] legacy favorite albums: page at offset {} failed after retry: {} — importados {} de {} provider",
                        offset, e, imported + skipped, total_albums
                    );
                    break;
                }
            };
            if page.items.is_empty() {
                break;
            }

            tracing::debug!(
                "Tidal: Processing {} favorite albums (Batch Start)",
                page.items.len()
            );
            let mut tx = db
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(|e| format!("Failed to start transaction: {}", e))?;

            for fav_item in page.items.iter() {
                let album = &fav_item.item;

                // 1. Artist (if available)
                let artist_id = if let Some(ref artist) = album.artist {
                    let clean_name =
                        syncify_core_domain::metadata::sanitize_artist_name(&artist.name);
                    let artist_res: Option<(i64,)> = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                        "INSERT OR IGNORE INTO artists (name) VALUES (?) RETURNING id",
                    )
                    .bind(&clean_name)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e: sqlx::Error| e.to_string())?;

                    if let Some(row) = artist_res {
                        row.0
                    } else {
                        sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                            "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
                        )
                        .bind(&clean_name)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?
                        .0
                    }
                } else {
                    1 // Default "Unknown Artist" ID
                };

                // 2. Album Upsert (S77 pattern with S79 blind protection + S81 metadata)
                let clean_album_title =
                    syncify_core_domain::metadata::sanitize_album_title(&album.title);
                let aid: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                    r#"
                    INSERT INTO albums (title, release_date, total_tracks, cover_art_url, tidal_id, label, upc)
                    VALUES (?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT(tidal_id) WHERE tidal_id IS NOT NULL
                    DO UPDATE SET
                        title = excluded.title,
                        label = COALESCE(albums.label, excluded.label),
                        upc = COALESCE(albums.upc, excluded.upc)
                    RETURNING id
                    "#
                )
                .bind(&clean_album_title)
                .bind(crate::services::library_values::release_date_opt(album.release_date.as_deref()))
                .bind(album.number_of_tracks.map(i64::from))
                .bind(album.cover_url())
                .bind(album.id.map(|id| id.to_string()))
                .bind(&album.label)
                .bind(&album.upc)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e: sqlx::Error| e.to_string())?;

                let album_id = aid.0;

                // 3. Link Artist
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO album_artists (album_id, artist_id) VALUES (?, ?)",
                )
                .bind(album_id)
                .bind(artist_id)
                .execute(&mut *tx)
                .await
                .map_err(|e: sqlx::Error| e.to_string())?;

                imported += 1;

                if let Some(w) = window {
                    let total = page.total as u64;
                    let current = (imported + skipped) as u64;
                    if current.is_multiple_of(10) || current == total {
                        crate::commands::emit_import_progress(
                            w,
                            "tidal_albums",
                            "progress",
                            current,
                            total,
                            &format!("Processed {} albums", current),
                        );
                    }
                }
            }

            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit albums: {}", e))?;

            // S187: advance by the REAL page length; short pages mid-list continue.
            offset += page.items.len() as i32;
            if !should_continue_tidal_pagination(
                page.items.len(),
                (imported + skipped) as u64,
                page.total as i64,
            ) {
                break;
            }
        }

        if let Some(w) = window {
            crate::commands::emit_import_complete(
                w,
                "tidal_albums",
                imported as u64,
                skipped as u64,
            );
        }

        Ok(super::ImportResult { imported, skipped })
    }

    /// Get user's playlists (paginated)
    pub async fn import_favorite_artists(
        &self,
        db: &SqlitePool,
        _account_id: i64,
        window: Option<&tauri::Window>,
    ) -> Result<super::ImportResult, String> {
        // First, get total count
        let first_page = self.get_favorite_artists(0, 1).await?;
        let total_artists = first_page.total;

        tracing::info!("Tidal: Detected {} favorite artists", total_artists);

        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "tidal_artists",
                "started",
                0,
                total_artists as u64,
                &format!("Starting import of {} favorite artists...", total_artists),
            );
        }

        let mut offset = 0;
        let limit = 20; // Warp Speed Batch
        let mut imported = 0;
        let mut skipped = 0;

        loop {
            // S187: warn-and-continue on transient page failures (never silent).
            let page = match self.get_favorite_artists_with_retry(offset, limit).await {
                Ok(p) => p,
                Err(e) => {
                    if !crate::services::http_retry::is_transient_error_message(&e) {
                        return Err(e);
                    }
                    tracing::warn!(
                        "[S187][tidal] legacy favorite artists: page at offset {} failed after retry: {} — importados {} de {} provider",
                        offset, e, imported + skipped, total_artists
                    );
                    break;
                }
            };
            if page.items.is_empty() {
                break;
            }

            for fav_item in page.items.iter() {
                let artist = &fav_item.item;

                // Fix 1: Robust deduplication by tidal_id (auth identifier)
                let res = match artist.id {
                    Some(artist_id) => {
                        self.get_or_create_artist_by_tidal_id(
                            db,
                            &artist.name,
                            &artist_id.to_string(),
                        )
                        .await
                    }
                    None => self.get_or_create_artist(db, &artist.name).await,
                };

                match res {
                    Ok(_) => imported += 1,
                    Err(e) => {
                        tracing::error!("Tidal: Failed to import artist {}: {}", artist.name, e);
                        skipped += 1;
                    }
                }

                if let Some(w) = window {
                    let total = page.total as u64;
                    let current = (imported + skipped) as u64;
                    if current.is_multiple_of(10) || current == total {
                        crate::commands::emit_import_progress(
                            w,
                            "tidal_artists",
                            "progress",
                            current,
                            total,
                            &format!("Processed {} artists", current),
                        );
                    }
                }
            }

            // S187: advance by the REAL page length; short pages mid-list continue.
            offset += page.items.len() as i32;
            if !should_continue_tidal_pagination(
                page.items.len(),
                (imported + skipped) as u64,
                page.total as i64,
            ) {
                break;
            }
        }

        if let Some(w) = window {
            crate::commands::emit_import_complete(
                w,
                "tidal_artists",
                imported as u64,
                skipped as u64,
            );
        }

        Ok(super::ImportResult { imported, skipped })
    }

    pub async fn import_playlists(
        &self,
        db: &SqlitePool,
        account_id: i64,
        window: Option<&tauri::Window>,
    ) -> Result<(), String> {
        let mut offset = 0;
        let limit = 50;
        let mut playlists_processed = 0;

        let tidal_service_id = self.get_service_id(db, "tidal").await?;

        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "tidal_playlists",
                "started",
                0,
                0,
                "Fetching Tidal playlists...",
            );
        }

        let mut deferred_playlists = 0usize;
        let loop_result: Result<(), String> = async {
            loop {
                // S187: warn-and-continue on transient page failures (never silent).
                let page = match self.get_playlists_with_retry(offset, limit).await {
                Ok(p) => p,
                Err(e) => {
                    if !crate::services::http_retry::is_transient_error_message(&e) {
                        return Err(e);
                    }
                    tracing::warn!(
                        "[S187][tidal] legacy playlists: page at offset {} failed after retry: {} — procesadas {} hasta ahora",
                        offset, e, playlists_processed
                    );
                    break;
                }
            };

            if page.items.is_empty() {
                break;
            }

            for playlist in &page.items {
                playlists_processed += 1;
                // 1. Insert or update playlist (mitigate duplicate playlists A3 and register playlist_sources C2)
                let playlist_db_id = match crate::commands::upsert_playlist_and_source(
                    db,
                    account_id,
                    &playlist.uuid,
                    &playlist.title,
                    playlist.description.as_deref(),
                    playlist.creator.as_ref().and_then(|c| c.name.as_deref()),
                    1,
                    0,
                    None,
                    playlist.track_count,
                )
                .await
                {
                    Ok(Some(id)) => id,
                    Ok(None) => {
                        tracing::debug!(
                            "Tidal playlist '{}' tombstoneada; el sync la salta",
                            playlist.title
                        );
                        continue;
                    }
                    Err(e) => {
                        tracing::error!(
                            "Failed to insert/update playlist {}: {}",
                            playlist.title,
                            e
                        );
                        continue;
                    }
                };

                if let Some(w) = window {
                    crate::commands::emit_import_progress(
                        w,
                        "tidal_playlists",
                        "progress",
                        playlists_processed,
                        page.total as u64,
                        &format!("Importing playlist: {}", playlist.title),
                    );
                }

                // 2. Import tracks for this playlist
                let mut track_offset = 0;
                let track_limit = 20; // Reduced for better UI/Console feedback during batch
                let mut expansion_failed = false;
                let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();

                loop {
                    tracing::info!(
                        "Tidal: Fetching tracks for playlist {} (offset: {}, limit: {})",
                        playlist.title,
                        track_offset,
                        track_limit
                    );
                    // S187: a failed page after retry skips only THIS playlist's
                    // remainder (logged), not the whole import.
                    let tracks_page = match self
                        .get_playlist_tracks_with_retry(&playlist.uuid, track_offset, track_limit)
                        .await
                    {
                        Ok(p) => p,
                        Err(e) => {
                            if !crate::services::http_retry::is_transient_error_message(&e) {
                                return Err(e);
                            }
                            expansion_failed = true;
                            tracing::warn!(
                                "[S187][tidal] legacy playlist '{}': page at offset {} failed after retry: {} — importadas {} de {} provider",
                                playlist.title, track_offset, e, track_offset, playlist.track_count
                            );
                            break;
                        }
                    };

                    if tracks_page.items.is_empty() {
                        tracing::info!("Tidal: No more tracks in playlist {}", playlist.title);
                        break;
                    }

                    tracing::info!(
                        "Tidal: Processing {} tracks for playlist {} (Transaction Start)",
                        tracks_page.items.len(),
                        playlist.title
                    );

                    // --- BATCH TRANSACTION START ---
                    let mut tx = db
                        .begin_with("BEGIN IMMEDIATE")
                        .await
                        .map_err(|e| format!("Failed to start transaction: {}", e))?;

                    for (pos, track_item) in tracks_page.items.iter().enumerate() {
                        let track = &track_item.item;

                        // 1. Artist
                        let raw_artist = track
                            .artist
                            .as_ref()
                            .map(|a| a.name.clone())
                            .unwrap_or_default();
                        let artist_name =
                            syncify_core_domain::metadata::sanitize_artist_name(&raw_artist);
                        let artist_res: Option<(i64,)> = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                            "INSERT OR IGNORE INTO artists (name) VALUES (?) RETURNING id",
                        )
                        .bind(&artist_name)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?;

                        let artist_id = if let Some(row) = artist_res {
                            row.0
                        } else {
                            sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                                "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
                            )
                            .bind(&artist_name)
                            .fetch_one(&mut *tx)
                            .await
                            .map_err(|e: sqlx::Error| e.to_string())?
                            .0
                        };

                        // 2. Album
                        let album_id = if let Some(ref album) = track.album {
                            let clean_album_title =
                                syncify_core_domain::metadata::sanitize_album_title(&album.title);
                            let aid: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                                "INSERT INTO albums (title, release_date, total_tracks, cover_art_url, tidal_id, label, upc)
                                 VALUES (?, ?, ?, ?, ?, ?, ?)
                                 ON CONFLICT(tidal_id) WHERE tidal_id IS NOT NULL DO UPDATE SET
                                    title = excluded.title,
                                    label = COALESCE(albums.label, excluded.label),
                                    upc = COALESCE(albums.upc, excluded.upc)
                                 RETURNING id"
                            )
                            .bind(&clean_album_title)
                            .bind(crate::services::library_values::release_date_opt(album.release_date.as_deref()))
                            .bind(album.number_of_tracks.map(i64::from))
                            .bind(album.cover_url())
                            .bind(album.id.map(|id| id.to_string()))
                            .bind(&album.label)
                            .bind(&album.upc)
                            .fetch_one(&mut *tx)
                            .await
                            .map_err(|e: sqlx::Error| e.to_string())?;

                            let album_id = aid.0;
                            let _ = sqlx::query("INSERT OR IGNORE INTO album_artists (album_id, artist_id) VALUES (?, ?)")
                                .bind(album_id)
                                .bind(artist_id)
                                .execute(&mut *tx)
                                .await
                                .map_err(|e: sqlx::Error| e.to_string())?;

                            Some(album_id)
                        } else {
                            None
                        };

                        // 3. Track
                        let (cleaned_title, feat_artists) =
                            syncify_core_domain::metadata::clean_title_and_extract_featured(
                                &track.title,
                            );
                        let clean_track_title =
                            syncify_core_domain::metadata::sanitize_track_title(&cleaned_title);
                        let canonical_q = track.audio_quality.as_deref().map(|q| {
                            syncify_core_domain::quality::classify_audio_tier(
                                None,
                                None,
                                None,
                                Some(q),
                            )
                            .as_str()
                            .to_string()
                        });
                        let tid: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
                            r#"
                            INSERT INTO tracks (title, album_id, duration_ms, isrc, track_number, disc_number, audio_quality)
                            VALUES (?, ?, ?, ?, ?, ?, ?)
                            ON CONFLICT(isrc) DO UPDATE SET
                                album_id = COALESCE(tracks.album_id, excluded.album_id),
                                track_number = COALESCE(tracks.track_number, excluded.track_number),
                                disc_number = COALESCE(tracks.disc_number, excluded.disc_number),
                                audio_quality = CASE
                                    WHEN tracks.audio_quality = 'hires' THEN 'hires'
                                    WHEN excluded.audio_quality = 'hires' THEN 'hires'
                                    WHEN tracks.audio_quality = 'lossless' THEN 'lossless'
                                    WHEN excluded.audio_quality = 'lossless' THEN 'lossless'
                                    ELSE COALESCE(excluded.audio_quality, tracks.audio_quality)
                                END
                            RETURNING id
                            "#,
                        )
                        .bind(&clean_track_title)
                        .bind(album_id)
                        .bind(i64::from(track.duration) * 1000)
                        .bind(crate::services::library_values::canonical_isrc(track.isrc.as_deref()))
                        .bind(track.track_number)
                        .bind(track.volume_number)
                        .bind(canonical_q.as_deref())
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?;

                        let track_id = tid.0;

                        // Beta #42/#43 y reglas #44: si la pista ya estaba en otro álbum, la

                        // edición que llegó se liga (o la pista pasa al disco original).

                        if let (Some(album_db_id), Some(album)) = (album_id, track.album.as_ref()) {
                            let incoming_is_original = album
                                .album_type
                                .as_deref()
                                .is_some_and(|t| t.eq_ignore_ascii_case("ALBUM"))
                                && !album.is_compilation();

                            crate::services::orphan_albums::settle_imported_track_album_conn(
                                &mut tx,
                                track_id,
                                album_db_id,
                                incoming_is_original,
                            )
                            .await?;
                        }

                        // 4. Link artist
                        let _ = sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
                            .bind(track_id)
                            .bind(artist_id)
                            .execute(&mut *tx)
                            .await
                            .map_err(|e: sqlx::Error| e.to_string())?;

                        // F4.3: Detect featured artists in track title and link with role = 'featured'
                        for feat_name in feat_artists {
                            let clean_feat_name =
                                syncify_core_domain::metadata::sanitize_artist_name(&feat_name);
                            let feat_aid: Option<i64> = sqlx::query_scalar(
                                "SELECT id FROM artists WHERE name = ? COLLATE NOCASE",
                            )
                            .bind(&clean_feat_name)
                            .fetch_optional(&mut *tx)
                            .await
                            .ok()
                            .flatten();
                            let final_feat_id = match feat_aid {
                                Some(id) => id,
                                None => {
                                    crate::db::write_or_log("import_featured_artist", sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id=id RETURNING id").bind(&clean_feat_name).fetch_one(&mut *tx)).await.unwrap_or(0)
                                }
                            };
                            if final_feat_id > 0 && final_feat_id != artist_id {
                                let _ = crate::db::write_or_log("import_playlists", sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
                                    .bind(track_id)
                                    .bind(final_feat_id)
                                    .execute(&mut *tx)).await;
                            }
                        }

                        // 5. Source
                        let (bit_depth, sample_rate) = self.parse_quality(&track.audio_quality);
                        let _ = sqlx::query("INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available) VALUES (?, ?, ?, 'FLAC', ?, ?, 1)")
                            .bind(track_id)
                            .bind(tidal_service_id)
                            .bind(track.id.to_string())
                            .bind(bit_depth)
                            .bind(sample_rate)
                            .execute(&mut *tx)
                            .await
                            .map_err(|e: sqlx::Error| e.to_string())?;

                        // 6. Link to playlist
                        let added_at = track_item.added_at();
                        sqlx::query(
                            "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
                             VALUES (?, ?, ?, ?)
                             ON CONFLICT(playlist_id, position) DO UPDATE SET
                                 added_at = excluded.added_at
                             WHERE playlist_tracks.track_id = excluded.track_id
                               AND playlist_tracks.added_at IS NULL
                               AND excluded.added_at IS NOT NULL",
                        )
                        .bind(playlist_db_id)
                        .bind(track_id)
                        .bind(track_offset + pos as i32)
                        .bind(added_at.as_deref())
                        .execute(&mut *tx)
                        .await
                        .map_err(|e: sqlx::Error| e.to_string())?;
                        provider_tracks.push((track_id, added_at));
                    }

                    tx.commit()
                        .await
                        .map_err(|e| format!("Failed to commit transaction: {}", e))?;
                    // --- BATCH TRANSACTION END ---

                    // S187: advance by the REAL page length; short pages mid-list continue.
                    let processed_here = track_offset + tracks_page.items.len() as i32;
                    track_offset = processed_here;
                    if !should_continue_tidal_pagination(
                        tracks_page.items.len(),
                        processed_here as u64,
                        tracks_page.total as i64,
                    ) {
                        tracing::info!(
                            "Tidal: Reached end of playlist {} (total: {})",
                            playlist.title,
                            tracks_page.total
                        );
                        break;
                    }
                }

                if let Err(error) =
                    crate::services::playlist_canonical::backfill_null_playlist_track_added_at(
                        db,
                        playlist_db_id,
                        &provider_tracks,
                    )
                    .await
                {
                    tracing::warn!(
                        playlist_id = playlist_db_id,
                        %error,
                        "Tidal import_playlists: added_at backfill failed"
                    );
                }

                // #398: cierra la expansión de esta playlist y difiere la
                // canonicalización a una sola pasada por lotes al terminar.
                crate::services::playlist_canonical::finish_playlist_expansion_deferred(
                    db,
                    playlist_db_id,
                    expansion_failed,
                )
                .await;
                deferred_playlists += 1;
            }

            // S187: advance by the REAL page length; short pages mid-list continue.
            offset += page.items.len() as i32;
            if !should_continue_tidal_pagination(
                page.items.len(),
                playlists_processed,
                page.total as i64,
            ) {
                break;
            }
        }
            Ok(())
        }
        .await;

        if deferred_playlists > 0 {
            crate::services::playlist_canonical::finalize_deferred_playlist_canonicalization(db)
                .await;
        }
        loop_result?;

        tracing::info!(
            "Tidal: Playlist import complete. Processed {} playlists.",
            playlists_processed
        );
        Ok(())
    }

    /// Import a single Tidal playlist scoped up to `max_tracks` (S164)
    #[cfg(any(test, feature = "test-helpers"))]
    pub async fn import_single_playlist_scoped(
        &self,
        db: &SqlitePool,
        account_id: i64,
        playlist_uuid: &str,
        max_tracks: Option<usize>,
    ) -> Result<TidalSinglePlaylistImportReport, String> {
        let max_t = max_tracks.unwrap_or(50);
        let tidal_service_id = self.get_service_id(db, "tidal").await?;

        // 1. Fetch playlist items from Tidal API
        let tracks_page = self
            .get_playlist_tracks(playlist_uuid, 0, max_t as i32)
            .await?;
        let total_available = tracks_page.total;

        // 2. Fetch playlist metadata
        let playlist_name: String =
            sqlx::query_scalar("SELECT name FROM playlists WHERE service_playlist_id = ? LIMIT 1")
                .bind(playlist_uuid)
                .fetch_optional(db)
                .await
                .unwrap_or(None)
                .unwrap_or_else(|| "Tidal Playlist".to_string());

        let _ = crate::db::write_or_log(
            "import_single_playlist_scoped",
            sqlx::query(
                r#"
            INSERT INTO playlists (account_id, service_playlist_id, name, track_count, last_synced)
            VALUES (?, ?, ?, ?, CURRENT_TIMESTAMP)
            ON CONFLICT(account_id, service_playlist_id) DO UPDATE SET
                track_count = excluded.track_count,
                last_synced = CURRENT_TIMESTAMP
            "#,
            )
            .bind(account_id)
            .bind(playlist_uuid)
            .bind(&playlist_name)
            .bind(total_available)
            .execute(db),
        )
        .await;

        let playlist_db_id: i64 = sqlx::query_scalar(
            "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = ?",
        )
        .bind(account_id)
        .bind(playlist_uuid)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to get playlist ID: {}", e))?;

        let mut report = TidalSinglePlaylistImportReport {
            account_id,
            playlist_db_id,
            playlist_uuid: playlist_uuid.to_string(),
            playlist_name: playlist_name.clone(),
            total_tracks_in_playlist: total_available,
            ..Default::default()
        };

        let mut changed_track_ids = std::collections::HashSet::new();

        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| format!("Failed to start transaction: {}", e))?;

        for (pos, item) in tracks_page.items.iter().take(max_t).enumerate() {
            let track = &item.item;
            report.tracks_processed += 1;

            // 1. Artist
            let raw_artist = track
                .artist
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let artist_name = syncify_core_domain::metadata::sanitize_artist_name(&raw_artist);
            let artist_id: i64 = if !artist_name.is_empty() {
                let aid: Option<i64> = sqlx::query_scalar(
                    "INSERT OR IGNORE INTO artists (name) VALUES (?) RETURNING id",
                )
                .bind(&artist_name)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                match aid {
                    Some(id) => id,
                    None => sqlx::query_scalar(
                        "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
                    )
                    .bind(&artist_name)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?,
                }
            } else {
                1
            };

            // 2. Album
            let album_id = if let Some(ref album) = track.album {
                let is_comp = album.is_compilation();
                let effective_album_artist_id = if is_comp {
                    crate::import_cache::get_or_create_canonical_various_artists_conn(&mut tx)
                        .await?
                } else {
                    artist_id
                };
                let is_comp_val: i64 = if is_comp { 1 } else { 0 };
                let clean_album_title =
                    syncify_core_domain::metadata::sanitize_album_title(&album.title);

                let existing_id: Option<i64> = if is_comp {
                    crate::services::catalog_upsert::find_compilation_album(
                        &mut tx,
                        &clean_album_title,
                        effective_album_artist_id,
                        &release_identity(album),
                    )
                    .await
                    .map_err(|e| e.to_string())?
                } else {
                    None
                };

                let album_id = if let Some(eid) = existing_id {
                    let _ = crate::db::write_or_log("import_single_playlist_scoped", sqlx::query(
                        "UPDATE albums SET is_compilation = 1, tidal_id = COALESCE(tidal_id, ?) WHERE id = ?"
                    )
                    .bind(album.id.map(|id| id.to_string()))
                    .bind(eid)
                    .execute(&mut *tx)).await;
                    eid
                } else {
                    let aid: Option<i64> = sqlx::query_scalar(
                        "INSERT INTO albums (title, release_date, total_tracks, cover_art_url, tidal_id, label, upc, is_compilation)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                         ON CONFLICT(tidal_id) WHERE tidal_id IS NOT NULL DO UPDATE SET
                            title = excluded.title,
                            release_date = COALESCE(albums.release_date, excluded.release_date),
                            label = COALESCE(albums.label, excluded.label),
                            upc = COALESCE(albums.upc, excluded.upc),
                            is_compilation = CASE WHEN excluded.is_compilation = 1 THEN 1 ELSE albums.is_compilation END
                         RETURNING id"
                    )
                    .bind(&clean_album_title)
                    .bind(crate::services::library_values::release_date_opt(album.release_date.as_deref()))
                    .bind(album.number_of_tracks.map(i64::from))
                    .bind(album.cover_url())
                    .bind(album.id.map(|id| id.to_string()))
                    .bind(&album.label)
                    .bind(&album.upc)
                    .bind(is_comp_val)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;

                    match aid {
                        Some(id) => id,
                        None => {
                            let tid = album
                                .id
                                .ok_or_else(|| "Tidal album missing id after upsert".to_string())?;
                            sqlx::query_scalar("SELECT id FROM albums WHERE tidal_id = ?")
                                .bind(tid.to_string())
                                .fetch_one(&mut *tx)
                                .await
                                .map_err(|e| e.to_string())?
                        }
                    }
                };

                let _ = crate::db::write_or_log("import_single_playlist_scoped", sqlx::query("INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
                    .bind(album_id)
                    .bind(effective_album_artist_id)
                    .execute(&mut *tx)).await;

                Some(album_id)
            } else {
                None
            };

            // 3. Track resolution & canonical matching
            let clean_track_title =
                syncify_core_domain::metadata::sanitize_track_title(&track.title);
            let isrc_clean = crate::services::library_values::canonical_isrc(track.isrc.as_deref());

            // Check 1: By track_sources
            let by_ts: Option<i64> = sqlx::query_scalar(
                "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1"
            )
            .bind(tidal_service_id)
            .bind(track.id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or(None);

            // Check 2: By ISRC
            let by_isrc: Option<i64> = if by_ts.is_none() {
                if let Some(isrc_val) = isrc_clean.as_deref() {
                    sqlx::query_scalar("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
                        .bind(isrc_val)
                        .fetch_optional(&mut *tx)
                        .await
                        .unwrap_or(None)
                } else {
                    None
                }
            } else {
                None
            };

            // Check 3: By Title + Artist
            let by_meta: Option<i64> =
                if by_ts.is_none() && by_isrc.is_none() && !artist_name.is_empty() {
                    sqlx::query_scalar(
                        r#"SELECT t.id FROM tracks t
                       JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
                       WHERE ta.artist_id = ? AND LOWER(t.title) = LOWER(?)
                       LIMIT 1"#,
                    )
                    .bind(artist_id)
                    .bind(&clean_track_title)
                    .fetch_optional(&mut *tx)
                    .await
                    .unwrap_or(None)
                } else {
                    None
                };

            let existing_track_id = by_ts.or(by_isrc).or(by_meta);

            let canonical_q = track.audio_quality.as_deref().map(|q| {
                syncify_core_domain::quality::classify_audio_tier(None, None, None, Some(q))
                    .as_str()
                    .to_string()
            });

            let track_id = if let Some(ext_id) = existing_track_id {
                report.deduped_existing_tracks += 1;
                // Update missing/richer metadata
                let _ = crate::db::write_or_log("import_single_playlist_scoped", sqlx::query(
                    r#"UPDATE tracks SET
                        album_id = COALESCE(tracks.album_id, ?),
                        duration_ms = CASE WHEN duration_ms IS NULL OR duration_ms = 0 THEN ? ELSE duration_ms END,
                        track_number = COALESCE(tracks.track_number, ?),
                        disc_number = COALESCE(tracks.disc_number, ?),
                        audio_quality = CASE
                            WHEN tracks.audio_quality = 'hires' THEN 'hires'
                            WHEN ? = 'hires' THEN 'hires'
                            WHEN tracks.audio_quality = 'lossless' THEN 'lossless'
                            WHEN ? = 'lossless' THEN 'lossless'
                            ELSE COALESCE(?, tracks.audio_quality)
                        END,
                        isrc = COALESCE(tracks.isrc, ?)
                       WHERE id = ?"#
                )
                .bind(album_id)
                .bind(i64::from(track.duration) * 1000)
                .bind(track.track_number)
                .bind(track.volume_number)
                .bind(canonical_q.as_deref())
                .bind(canonical_q.as_deref())
                .bind(canonical_q.as_deref())
                .bind(isrc_clean.as_deref())
                .bind(ext_id)
                .execute(&mut *tx)).await;
                report.metadata_updates += 1;
                // Beta #42/#43 y reglas #44: si la pista ya estaba en otro álbum, la
                // edición que llegó se liga (o la pista pasa al disco original).
                if let (Some(album_db_id), Some(album)) = (album_id, track.album.as_ref()) {
                    let incoming_is_original = album
                        .album_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("ALBUM"))
                        && !album.is_compilation();
                    crate::services::orphan_albums::settle_imported_track_album_conn(
                        &mut tx,
                        ext_id,
                        album_db_id,
                        incoming_is_original,
                    )
                    .await?;
                }
                ext_id
            } else {
                report.new_canonical_tracks += 1;
                let (cleaned_title, feat_artists) =
                    syncify_core_domain::metadata::clean_title_and_extract_featured(&track.title);
                let clean_track_title =
                    syncify_core_domain::metadata::sanitize_track_title(&cleaned_title);
                let new_id: i64 = sqlx::query_scalar(
                    r#"INSERT INTO tracks (title, album_id, duration_ms, isrc, track_number, disc_number, audio_quality)
                       VALUES (?, ?, ?, ?, ?, ?, ?)
                       RETURNING id"#
                )
                .bind(&clean_track_title)
                .bind(album_id)
                .bind(i64::from(track.duration) * 1000)
                .bind(isrc_clean.as_deref())
                .bind(track.track_number)
                .bind(track.volume_number)
                .bind(canonical_q.as_deref())
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| format!("Failed to insert track: {}", e))?;

                let _ = crate::db::write_or_log("import_single_playlist_scoped", sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
                    .bind(new_id)
                    .bind(artist_id)
                    .execute(&mut *tx)).await;

                // F4.3: Detect featured artists in track title and link with role = 'featured'
                for feat_name in feat_artists {
                    let clean_feat_name =
                        syncify_core_domain::metadata::sanitize_artist_name(&feat_name);
                    let feat_aid: Option<i64> =
                        sqlx::query_scalar("SELECT id FROM artists WHERE name = ? COLLATE NOCASE")
                            .bind(&clean_feat_name)
                            .fetch_optional(&mut *tx)
                            .await
                            .ok()
                            .flatten();
                    let final_feat_id = match feat_aid {
                        Some(id) => id,
                        None => {
                            crate::db::write_or_log("import_featured_artist", sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id=id RETURNING id").bind(&clean_feat_name).fetch_one(&mut *tx)).await.unwrap_or(0)
                        }
                    };
                    if final_feat_id > 0 && final_feat_id != artist_id {
                        let _ = crate::db::write_or_log("import_single_playlist_scoped", sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
                            .bind(new_id)
                            .bind(final_feat_id)
                            .execute(&mut *tx)).await;
                    }
                }

                new_id
            };

            changed_track_ids.insert(track_id);

            // 4. Source mapping
            let (bit_depth, sample_rate) = self.parse_quality(&track.audio_quality);
            let ts_res = sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available)
                 VALUES (?, ?, ?, 'FLAC', ?, ?, 1)
                 ON CONFLICT(track_id, service_id) DO UPDATE SET
                     service_track_id = excluded.service_track_id,
                     bit_depth = COALESCE(excluded.bit_depth, track_sources.bit_depth),
                     sample_rate = COALESCE(excluded.sample_rate, track_sources.sample_rate),
                     available = 1"
            )
            .bind(track_id)
            .bind(tidal_service_id)
            .bind(track.id.to_string())
            .bind(bit_depth)
            .bind(sample_rate)
            .execute(&mut *tx)
            .await;

            if let Ok(r) = ts_res {
                if r.rows_affected() > 0 {
                    report.new_source_mappings += 1;
                }
            }

            // 5. Playlist link
            let added_at = item.added_at();
            let pl_res = sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT(playlist_id, position) DO UPDATE SET
                     track_id = excluded.track_id,
                     added_at = CASE
                         WHEN playlist_tracks.track_id = excluded.track_id
                             THEN COALESCE(playlist_tracks.added_at, excluded.added_at)
                         ELSE excluded.added_at
                     END",
            )
            .bind(playlist_db_id)
            .bind(track_id)
            .bind(pos as i32)
            .bind(added_at.as_deref())
            .execute(&mut *tx)
            .await;

            if let Ok(r) = pl_res {
                if r.rows_affected() > 0 {
                    report.new_playlist_links += 1;
                }
            }
        }

        tx.commit()
            .await
            .map_err(|e| format!("Failed to commit transaction: {}", e))?;

        report.tracks_changed_unique = changed_track_ids.len();

        Ok(report)
    }

    pub fn parse_quality(&self, quality: &Option<String>) -> (Option<i32>, Option<i32>) {
        match quality.as_deref() {
            Some("HI_RES") | Some("HI_RES_LOSSLESS") => (Some(24), Some(96000)),
            Some("LOSSLESS") => (Some(16), Some(44100)),
            Some("HIGH") => (Some(16), Some(44100)),
            _ => (None, None),
        }
    }

    pub async fn get_or_create_artist_by_tidal_id(
        &self,
        db: &SqlitePool,
        name: &str,
        tidal_id: &str,
    ) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_artist_by_tidal_id(db, name, tidal_id).await
    }

    pub async fn get_service_id(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        crate::services::catalog_upsert::get_service_id(db, name).await
    }

    pub async fn get_or_create_artist(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_artist(
            db,
            name,
            crate::services::catalog_upsert::ArtistUpsertOptions::TIDAL,
        )
        .await
    }

    /// Search for tracks by query string
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<TidalSearchResult>, String> {
        let url = format!("{}/search/tracks", self.base_url);
        self.fetch_tracks(&url, &[("query", query)], limit, "Tidal search")
            .await
    }

    /// Search the Tidal catalogue for albums (`/search/albums`).
    pub async fn search_albums(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<TidalAlbumSearchResult>, String> {
        let url = format!("{}/search/albums", self.base_url);
        let limit_str = limit.to_string();
        let response = self
            .send_get_with_429_retry(
                "album search",
                &url,
                &[
                    ("query", query),
                    ("limit", limit_str.as_str()),
                    ("countryCode", self.country_code.as_str()),
                ],
            )
            .await?;

        let parsed: TidalAlbumSearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse Tidal album search response: {}", e))?;

        Ok(parsed
            .into_items()
            .into_iter()
            .map(|album| {
                let artist = album.release_artist().unwrap_or_default();
                let upc = album
                    .upc
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty());
                TidalAlbumSearchResult {
                    id: album.id.map(|id| id.to_string()).unwrap_or_default(),
                    title: album.title,
                    artist,
                    upc,
                    total_tracks: album.number_of_tracks.and_then(|n| i32::try_from(n).ok()),
                }
            })
            .collect())
    }

    /// Search the Tidal catalogue for artists (`/search/artists`).
    pub async fn search_artists(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<TidalArtistSearchResult>, String> {
        let url = format!("{}/search/artists", self.base_url);
        let limit_str = limit.to_string();
        let response = self
            .send_get_with_429_retry(
                "artist search",
                &url,
                &[
                    ("query", query),
                    ("limit", limit_str.as_str()),
                    ("countryCode", self.country_code.as_str()),
                ],
            )
            .await?;

        let parsed: TidalArtistSearchResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse Tidal artist search response: {}", e))?;

        Ok(parsed
            .into_items()
            .into_iter()
            .map(|artist| TidalArtistSearchResult {
                id: artist.id.map(|id| id.to_string()).unwrap_or_default(),
                name: artist.name,
            })
            .collect())
    }

    /// Pistas del catálogo con este ISRC: `GET /v1/tracks?isrc=…`.
    ///
    /// Es el filtro del catálogo, no la búsqueda de texto: la búsqueda libre no
    /// indexa ISRCs y devolvía vacío (#543). Un ISRC suele estar en muchas
    /// recopilaciones; quien llama elige con las reglas de identidad.
    pub async fn tracks_by_isrc(
        &self,
        isrc: &str,
        limit: i32,
    ) -> Result<Vec<TidalSearchResult>, String> {
        let url = format!("{}/tracks", self.base_url);
        self.fetch_tracks(&url, &[("isrc", isrc)], limit, "Tidal ISRC lookup")
            .await
    }

    /// Todas las copias del catálogo con este ISRC, página a página (#578).
    ///
    /// Una página llena pide la siguiente; una corta, vacía o sin pistas nuevas
    /// termina, y `MAX_ISRC_PAGES` acota el recorrido. Si falla una página
    /// posterior a la primera se devuelve lo ya leído: perder la primera
    /// página por un fallo de la tercera sería peor que antes.
    pub async fn search_isrc_candidates_all(
        &self,
        isrc: &str,
        page_size: i32,
    ) -> Result<Vec<TidalSearchResult>, String> {
        const MAX_ISRC_PAGES: i32 = 10;
        let url = format!("{}/tracks", self.base_url);
        let mut copies: Vec<TidalSearchResult> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for page in 0..MAX_ISRC_PAGES {
            let offset = (page * page_size).to_string();
            let hits = match self
                .fetch_tracks(
                    &url,
                    &[("isrc", isrc), ("offset", offset.as_str())],
                    page_size,
                    "Tidal ISRC lookup",
                )
                .await
            {
                Ok(hits) => hits,
                Err(e) if page > 0 => {
                    tracing::warn!(isrc, page, error = %e, "[Tidal] ISRC lookup page failed; keeping earlier pages");
                    break;
                }
                Err(e) => return Err(e),
            };
            let full_page = hits.len() >= page_size.max(1) as usize;
            let before = copies.len();
            for hit in hits {
                if seen.insert(hit.track_id.clone()) {
                    copies.push(hit);
                }
            }
            if !full_page || copies.len() == before {
                break;
            }
        }
        Ok(copies
            .into_iter()
            .filter(|r| {
                r.isrc
                    .as_ref()
                    .map(|i| i.eq_ignore_ascii_case(isrc))
                    .unwrap_or(false)
            })
            .collect())
    }

    async fn fetch_tracks(
        &self,
        url: &str,
        params: &[(&str, &str)],
        limit: i32,
        what: &str,
    ) -> Result<Vec<TidalSearchResult>, String> {
        let limit = limit.to_string();
        let response = syncify_core_domain::account_http::send(
            syncify_core_domain::account_http::Provider::Tidal,
            &self.access_token,
            self.client.get(url).query(params).query(&[
                ("limit", limit.as_str()),
                ("countryCode", &self.country_code),
            ]),
        )
        .await
        .map_err(|e| e.into_message(&format!("{what} request failed")))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| format!("Read response: {}", e))?;

        if !status.is_success() {
            return Err(format!(
                "{what} failed ({}): {}",
                status,
                &text[..text.len().min(200)]
            ));
        }

        let search_resp: TidalSearchResponse =
            with_provider_ids(&mut serde_json::Deserializer::from_str(&text))
                .map_err(|e| format!("Parse {what} response: {e}"))?;

        Ok(search_resp
            .into_items()
            .into_iter()
            .map(|track| {
                let hires = track.is_hires_lossless();
                let release_type = track.album.as_ref().and_then(|a| a.album_type.clone());
                let release_artist = track.album.as_ref().and_then(TidalAlbum::release_artist);
                let album_id = track.album.as_ref().and_then(|a| a.id);
                TidalSearchResult {
                    album_id,
                    release_type,
                    release_artist,
                    track_id: track.id.to_string(),
                    title: track.title.clone(),
                    version: track.version.clone(),
                    artist: track.artist.map(|a| a.name).unwrap_or_default(),
                    album: track.album.map(|a| a.title),
                    isrc: track.isrc,
                    duration_ms: i64::from(track.duration) * 1000,
                    hires,
                    track_number: track.track_number,
                    quality: track.audio_quality,
                }
            })
            .collect())
    }

    /// All exact-ISRC hits, catalogue duplicates included.
    ///
    /// Provider catalogues can label one ISRC on two different recordings;
    /// callers must disambiguate with the shared identity rules instead of
    /// trusting catalogue order.
    pub async fn search_isrc_candidates(
        &self,
        isrc: &str,
        limit: i32,
    ) -> Result<Vec<TidalSearchResult>, String> {
        let results = self.tracks_by_isrc(isrc, limit).await?;
        Ok(results
            .into_iter()
            .filter(|r| {
                r.isrc
                    .as_ref()
                    .map(|i| i.eq_ignore_ascii_case(isrc))
                    .unwrap_or(false)
            })
            .collect())
    }

    /// Search for a track by ISRC code
    pub async fn search_by_isrc(&self, isrc: &str) -> Result<Option<TidalSearchResult>, String> {
        Ok(self
            .search_isrc_candidates(isrc, 5)
            .await?
            .into_iter()
            .next())
    }

    /// Add a track to user's favorites
    /// Includes retry logic with exponential backoff for rate limiting
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        let user_id = self.user_id.as_ref().ok_or("User ID not set")?;

        let url = format!("{}/users/{}/favorites/tracks", self.base_url, user_id);
        let options = crate::services::http_retry::ClientRetryOptions {
            service: "tidal",
            operation: "Tidal add_to_favorites",
            error_prefix: "Add to favorites",
            non_transient_format:
                crate::services::http_retry::NonTransientErrorFormat::FailedWithStatus {
                    prefix: "Add to favorites",
                    max_bytes: 200,
                },
        };

        crate::services::http_retry::send_with_retry(&options, || {
            syncify_core_domain::account_http::send(
                syncify_core_domain::account_http::Provider::Tidal,
                &self.access_token,
                self.client
                    .post(&url)
                    .query(&[("countryCode", &self.country_code)])
                    .form(&[("trackIds", track_id)]),
            )
        })
        .await?;

        tracing::debug!("Added track {} to Tidal favorites", track_id);
        Ok(())
    }

    /// Match a track by metadata (fallback when no ISRC)
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<TidalSearchResult>, String> {
        let query = format!("{} {}", artist, title);
        let results = self.search_track(&query, 10).await?;
        Ok(super::track_matcher::select_best_metadata_match(
            results,
            title,
            artist,
            |r| (&r.title, &r.artist),
        ))
    }
}

/// Check if an album has a cached availability status within TTL (S145)
pub async fn check_album_availability(
    db: &SqlitePool,
    service_id: i64,
    service_album_id: &str,
    ttl_seconds: i64,
) -> Result<Option<(TidalAlbumExpansionStatus, String)>, String> {
    let row: Option<(String, Option<String>, String)> = sqlx::query_as(
        r#"
        SELECT availability_status, reason, last_checked
        FROM service_album_availability
        WHERE service_id = ? AND service_album_id = ?
        "#,
    )
    .bind(service_id)
    .bind(service_album_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database query error in check_album_availability: {}", e))?;

    if let Some((status_str, reason_opt, last_checked_str)) = row {
        let status = TidalAlbumExpansionStatus::from_str_name(&status_str);
        if status == TidalAlbumExpansionStatus::Available {
            return Ok(None);
        }

        let is_valid_ttl = if let Ok(dt) =
            chrono::NaiveDateTime::parse_from_str(&last_checked_str, "%Y-%m-%d %H:%M:%S")
        {
            let now = chrono::Utc::now().naive_utc();
            let elapsed = (now - dt).num_seconds();
            elapsed >= 0 && elapsed < ttl_seconds
        } else {
            true
        };

        if is_valid_ttl {
            let reason = reason_opt.unwrap_or_else(|| status.as_str().to_string());
            return Ok(Some((status, reason)));
        }
    }

    Ok(None)
}

/// Record or update album availability in SQLite (S145)
pub async fn record_album_availability(
    db: &SqlitePool,
    service_id: i64,
    service_album_id: &str,
    status: TidalAlbumExpansionStatus,
    http_status: Option<u16>,
    sub_status: Option<i32>,
    reason: Option<&str>,
) -> Result<(), String> {
    sqlx::query(
        r#"
        INSERT INTO service_album_availability
            (service_id, service_album_id, availability_status, http_status, sub_status, reason, last_checked)
        VALUES (?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
        ON CONFLICT(service_id, service_album_id) DO UPDATE SET
            availability_status = excluded.availability_status,
            http_status = excluded.http_status,
            sub_status = excluded.sub_status,
            reason = excluded.reason,
            last_checked = CURRENT_TIMESTAMP
        "#
    )
    .bind(service_id)
    .bind(service_album_id)
    .bind(status.as_str())
    .bind(http_status.map(|s| s as i64))
    .bind(sub_status.map(|s| s as i64))
    .bind(reason)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to record album availability: {}", e))?;

    Ok(())
}

/// Clear album availability (e.g. on 200 OK recovery) (S145)
pub async fn clear_album_availability(
    db: &SqlitePool,
    service_id: i64,
    service_album_id: &str,
) -> Result<(), String> {
    sqlx::query(
        "DELETE FROM service_album_availability WHERE service_id = ? AND service_album_id = ?",
    )
    .bind(service_id)
    .bind(service_album_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to clear album availability: {}", e))?;

    Ok(())
}

// ==============================================
// S187 regression tests: Tidal import truncation
// ==============================================
//
// The owner reported favorites stopping at 91 and playlists capped at ~100
// tracks. Root causes (see sprint S187):
//   1. Pagination treated `items.len() < limit` as end-of-data. Tidal's real
//      response shape is `{limit, offset, totalNumberOfItems, items}` with NO
//      Spotify-style `next`, and it may return short pages mid-list.
//   2. The playlist-tracks expansion fetched a single page (offset always 0).
//   3. Any transient page error silently aborted the remaining import.
#[cfg(test)]
pub mod s187_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::Mutex as StdMutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // ---------- pure pagination-decision tests ----------

    #[test]
    fn test_s187_pagination_decision_continues_only_with_total_pending() {
        // (procesadas en la página, procesadas totales, total del proveedor)
        // -> seguir solo si queda total pendiente.
        let cases = [
            // página corta a mitad de la lista con total pendiente: sigue.
            (41, 91, 3490, true),
            // alcanzado el total: para.
            (40, 3490, 3490, false),
            // superado el total: para.
            (50, 3495, 3490, false),
        ];
        for (page_processed, processed, provider_total, expected) in cases {
            assert_eq!(
                should_continue_tidal_pagination(page_processed, processed, provider_total),
                expected,
                "page={page_processed} processed={processed} total={provider_total}"
            );
        }
    }

    // ---------- mock Tidal HTTP server ----------

    type Responder = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

    /// Spawn a local mock Tidal server; returns (base_url, request log).
    async fn spawn_mock_tidal(responder: Responder) -> (String, Arc<StdMutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(StdMutex::new(Vec::<String>::new()));
        let reqs = requests.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let responder = responder.clone();
                let reqs = reqs.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let request_line = raw.lines().next().unwrap_or("");
                    let target = request_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    reqs.lock().unwrap().push(target.clone());
                    let (status, body) = responder(&target);
                    let reason = match status {
                        200 => "OK",
                        401 => "Unauthorized",
                        503 => "Service Unavailable",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        reason,
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.flush().await;
                });
            }
        });
        (format!("http://{}", addr), requests)
    }

    fn query_param(query: &str, key: &str) -> Option<i32> {
        query.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            if k == key {
                v.parse::<i32>().ok()
            } else {
                None
            }
        })
    }

    /// Split "/path?query" into (path, query).
    fn split_target(target: &str) -> (&str, &str) {
        match target.split_once('?') {
            Some((p, q)) => (p, q),
            None => (target, ""),
        }
    }

    fn track_json(id: i64) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "title": format!("S187 Track {}", id),
            "duration": 200,
            "isrc": format!("ISRC{:08}", id),
            "audioQuality": "LOSSLESS",
            "artist": {"id": id % 7 + 1, "name": format!("Artist {}", id % 7 + 1)},
            "album": {
                "id": id % 13 + 1,
                "title": format!("Album {}", id % 13 + 1),
                "releaseDate": "2020-01-01",
                "numberOfTracks": 12,
                "cover": null
            },
            "trackNumber": 1,
            "volumeNumber": 1
        })
    }

    /// Real Tidal page shape: `{limit, offset, totalNumberOfItems, items}` — NO `next`.
    fn tidal_page_body(
        items: Vec<serde_json::Value>,
        total: i64,
        offset: i32,
        limit: i32,
    ) -> String {
        serde_json::json!({
            "limit": limit,
            "offset": offset,
            "totalNumberOfItems": total,
            "items": items
        })
        .to_string()
    }

    fn slice_catalog(
        catalog_total: i64,
        offset: i32,
        limit: i32,
        wrap_playlist_item: bool,
    ) -> Vec<serde_json::Value> {
        let off = offset.max(0) as i64;
        let end = (off + limit.max(1) as i64).min(catalog_total);
        if off >= catalog_total {
            return Vec::new();
        }
        (off..end)
            .map(|i| {
                if wrap_playlist_item {
                    serde_json::json!({"item": track_json(i + 1), "type": "track"})
                } else {
                    serde_json::json!({"item": track_json(i + 1)})
                }
            })
            .collect()
    }

    fn mock_client(base: String) -> TidalClient {
        TidalClient::new("test-token".to_string())
            .with_user("1".to_string(), "US".to_string())
            .with_base_url(base)
    }

    /// sqlx::test enables FOREIGN KEYS: the legacy import flows write
    /// library_entries / playlists rows bound to an account id, so seed one.
    async fn ensure_test_account(pool: &sqlx::SqlitePool, account_id: i64) {
        sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) SELECT ?, id, 'S187 Test', 1 FROM services WHERE name = 'tidal'")
            .bind(account_id)
            .execute(pool)
            .await
            .expect("seed account");
    }

    // ---------- end-to-end mock tests over the REAL client + legacy import flows ----------

    /// A 250-track playlist paginated `{limit, offset, total}` WITHOUT a `next`
    /// field must import all 250 tracks (previously capped at one 100-item page).
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_playlist_250_tracks_imports_all_without_next_field(
        pool: sqlx::SqlitePool,
    ) {
        let catalog_total: i64 = 250;
        let responder: Responder = Arc::new(move |target: &str| {
            let (path, query) = split_target(target);
            if path.ends_with("/playlists") {
                let body = serde_json::json!({
                    "totalNumberOfItems": 1,
                    "items": [{
                        "uuid": "p-s187",
                        "title": "S187 Long Playlist",
                        "description": null,
                        "numberOfTracks": catalog_total,
                        "creator": {"id": 9, "name": "Owner"}
                    }]
                });
                return (200, body.to_string());
            }
            if path.contains("/playlists/p-s187/items") {
                let offset = query_param(query, "offset").unwrap_or(0);
                let limit = query_param(query, "limit").unwrap_or(50);
                let items = slice_catalog(catalog_total, offset, limit, true);
                return (200, tidal_page_body(items, catalog_total, offset, limit));
            }
            (404, "{}".to_string())
        });
        let (base, requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);
        ensure_test_account(&pool, 42).await;

        client
            .import_playlists(&pool, 42, None)
            .await
            .expect("playlist import must succeed");

        let (rows, min_pos, max_pos): (i64, Option<i32>, Option<i32>) = sqlx::query_as(
            "SELECT COUNT(*), MIN(position), MAX(position) FROM playlist_tracks pt
             JOIN playlists p ON p.id = pt.playlist_id WHERE p.service_playlist_id = 'p-s187'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            rows, 250,
            "all 250 provider tracks must be linked to the playlist"
        );
        assert_eq!(min_pos, Some(0));
        assert_eq!(max_pos, Some(249));

        let log = requests.lock().unwrap();
        let item_requests: Vec<i32> = log
            .iter()
            .filter(|t| t.contains("/playlists/p-s187/items"))
            .filter_map(|t| query_param(split_target(t).1, "offset"))
            .collect();
        // Legacy import_playlists requests limit=20 per page; every page must be
        // fetched until the provider total is covered (no early stop).
        assert_eq!(
            item_requests,
            vec![0, 20, 40, 60, 80, 100, 120, 140, 160, 180, 200, 220, 240],
            "pagination must walk every page of the playlist"
        );
    }

    /// One transient 503 on page 2 must be retried (2 attempts) and the import
    /// must still complete — never a silent truncation after page 1.
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_playlist_page_503_retried_then_completes(pool: sqlx::SqlitePool) {
        let catalog_total: i64 = 250;
        let fail_once_at = Arc::new(StdMutex::new(Some(100i32)));
        let fail_counter = Arc::new(StdMutex::new(0u32));
        let fail_once_at_c = fail_once_at.clone();
        let fail_counter_c = fail_counter.clone();
        let responder: Responder = Arc::new(move |target: &str| {
            let (path, query) = split_target(target);
            if path.ends_with("/playlists") {
                let body = serde_json::json!({
                    "totalNumberOfItems": 1,
                    "items": [{"uuid": "p-flaky", "title": "Flaky", "description": null,
                               "numberOfTracks": catalog_total, "creator": {"id": 9, "name": "Owner"}}]
                });
                return (200, body.to_string());
            }
            if path.contains("/playlists/p-flaky/items") {
                let offset = query_param(query, "offset").unwrap_or(0);
                let limit = query_param(query, "limit").unwrap_or(50);
                if offset == 100 {
                    let mut once = fail_once_at_c.lock().unwrap();
                    if *once == Some(100) {
                        *once = None;
                        *fail_counter_c.lock().unwrap() += 1;
                        return (503, "{\"error\":\"overloaded\"}".to_string());
                    }
                }
                let items = slice_catalog(catalog_total, offset, limit, true);
                return (200, tidal_page_body(items, catalog_total, offset, limit));
            }
            (404, "{}".to_string())
        });
        let (base, _requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);
        ensure_test_account(&pool, 42).await;

        client
            .import_playlists(&pool, 42, None)
            .await
            .expect("import must survive the transient 503");

        let rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id WHERE p.service_playlist_id = 'p-flaky'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            rows, 250,
            "retry must recover the failed page and complete the import"
        );
        assert_eq!(
            *fail_counter.lock().unwrap(),
            1,
            "exactly one injected failure expected"
        );
    }

    /// Favorites totaling 141 where page at offset=20 returns a SHORT page
    /// (3 items < requested limit): the loop must continue from the real page
    /// length and still reach exactly 141 liked entries — this is the "91"
    /// bug class (arbitrary stop on short mid-list pages).
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_favorites_short_mid_page_reaches_provider_total(
        pool: sqlx::SqlitePool,
    ) {
        let catalog_total: i64 = 141;
        let responder: Responder = Arc::new(move |target: &str| {
            let (path, query) = split_target(target);
            if path.ends_with("/favorites/tracks") {
                let offset = query_param(query, "offset").unwrap_or(0);
                let limit = query_param(query, "limit").unwrap_or(50);
                // Simulate server-side filtering: only 3 items at offset=20.
                let items = if offset == 20 {
                    slice_catalog(catalog_total, offset, 3.min(limit), false)
                } else {
                    slice_catalog(catalog_total, offset, limit, false)
                };
                return (200, tidal_page_body(items, catalog_total, offset, limit));
            }
            (404, "{}".to_string())
        });
        let (base, _requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);
        ensure_test_account(&pool, 7).await;

        let result = client
            .import_favorites(&pool, 7, None)
            .await
            .expect("favorites import must succeed");

        assert_eq!(
            result.imported, 141,
            "every favorite must be imported despite short mid-list pages"
        );
        let liked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM library_entries WHERE account_id = 7 AND is_liked = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            liked, 141,
            "library_entries.is_liked drives the UI favorites count"
        );
    }

    /// Route 2 regression: every page overlaps the previous one by 5 positions
    /// (provider offset drift). The old walk counted the re-read items as
    /// progress and stopped 5 favorites short of the catalogue; the de-duplicated
    /// walk must import every unique item and finish exactly at the total.
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_favorites_overlapping_pages_import_every_unique_item(
        pool: sqlx::SqlitePool,
    ) {
        let catalog_total: i64 = 100;
        let responder: Responder = Arc::new(move |target: &str| {
            let (path, query) = split_target(target);
            if path.ends_with("/favorites/tracks") {
                let offset = query_param(query, "offset").unwrap_or(0);
                let limit = query_param(query, "limit").unwrap_or(10);
                let effective = (offset - 5).max(0);
                let items = slice_catalog(catalog_total, effective, limit, false);
                return (200, tidal_page_body(items, catalog_total, offset, limit));
            }
            (404, "{}".to_string())
        });
        let (base, _requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);
        ensure_test_account(&pool, 9).await;

        let result = client
            .import_favorites(&pool, 9, None)
            .await
            .expect("favorites import must succeed");

        assert_eq!(
            result.imported, 100,
            "overlapping pages must not truncate the tail of the favorites walk"
        );
        let liked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM library_entries WHERE account_id = 9 AND is_liked = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(liked, 100);
    }

    /// Transient failures that exhaust retries must NOT abort silently: the
    /// flow finishes with what it has and logs the gap (X of Y).
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_favorites_persistent_503_keeps_partial_result(pool: sqlx::SqlitePool) {
        let responder: Responder = Arc::new(|target: &str| {
            let (_path, query) = split_target(target);
            let offset = query_param(query, "offset").unwrap_or(0);
            if offset >= 50 {
                return (503, "{\"error\":\"tides are rough\"}".to_string());
            }
            let items = slice_catalog(3490, offset, 10, false);
            (200, tidal_page_body(items, 3490, offset, 10))
        });
        let (base, _requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);
        ensure_test_account(&pool, 8).await;

        let result = client
            .import_favorites(&pool, 8, None)
            .await
            .expect("partial failure is not an Err");
        assert_eq!(
            result.imported, 50,
            "only the pages before the persistent failure are imported"
        );

        let liked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM library_entries WHERE account_id = 8 AND is_liked = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(liked, 50);
    }

    /// Auth rejections are terminal: they propagate as RequiresAuth instead of
    /// being swallowed as a silent empty import.
    #[sqlx::test(migrations = "./migrations")]
    async fn test_s187_mock_auth_failure_propagates_terminal(pool: sqlx::SqlitePool) {
        let responder: Responder = Arc::new(|target: &str| {
            let (path, _q) = split_target(target);
            if path.ends_with("/playlists") {
                return (401, "{\"error\":\"invalid token\"}".to_string());
            }
            (404, "{}".to_string())
        });
        let (base, _requests) = spawn_mock_tidal(responder).await;
        let client = mock_client(base);

        let err = client
            .import_playlists(&pool, 42, None)
            .await
            .expect_err("401 must surface");
        assert!(
            err.contains("RequiresAuth"),
            "auth failure must propagate as RequiresAuth, got: {}",
            err
        );
    }
}

#[cfg(test)]
mod search_response_shape_tests {
    use super::TidalSearchResponse;

    fn track(id: i64) -> serde_json::Value {
        serde_json::json!({
            "id": id, "title": "My Girl", "duration": 176, "isrc": "USMO16490001",
            "audioQuality": "LOSSLESS",
            "artist": {"id": 1, "name": "The Temptations"},
            "album": {"id": 2, "title": "Viral Jams"}
        })
    }

    /// Respuesta real de `GET /v1/tracks?isrc=USMO16490001&countryCode=MX&limit=1`
    /// (catálogo público, capturada el 2026-12-01).
    const REAL_ISRC_LOOKUP: &str = r##"{
 "limit": 1,
 "offset": 0,
 "totalNumberOfItems": 191,
 "items": [
  {
   "id": 490308791,
   "title": "My Girl",
   "duration": 176,
   "replayGain": -10.58,
   "peak": 0.995392,
   "allowStreaming": true,
   "streamReady": true,
   "payToStream": false,
   "adSupportedStreamReady": true,
   "djReady": true,
   "stemReady": false,
   "streamStartDate": "2026-01-23T00:00:00.000+0000",
   "premiumStreamingOnly": false,
   "trackNumber": 16,
   "volumeNumber": 1,
   "version": null,
   "popularity": 14,
   "copyright": "℗ 1964 UMG Recordings, Inc.",
   "bpm": null,
   "key": null,
   "keyScale": null,
   "url": "http://www.tidal.com/track/490308791",
   "isrc": "USMO16490001",
   "editable": false,
   "explicit": false,
   "audioQuality": "LOSSLESS",
   "audioModes": [
    "STEREO"
   ],
   "mediaMetadata": {
    "tags": [
     "LOSSLESS"
    ]
   },
   "upload": false,
   "accessType": "PUBLIC",
   "spotlighted": false,
   "ai": false,
   "artist": {
    "id": 15727,
    "name": "THE TEMPTATIONS",
    "handle": null,
    "type": "MAIN",
    "picture": "60b1cf7c-6957-40d2-81ec-f5383051f1bc"
   },
   "artists": [
    {
     "id": 15727,
     "name": "THE TEMPTATIONS",
     "handle": null,
     "type": "MAIN",
     "picture": "60b1cf7c-6957-40d2-81ec-f5383051f1bc"
    }
   ],
   "album": {
    "id": 490308775,
    "title": "Musique pour faire la cuisine",
    "cover": "a2689c03-509e-4831-b208-15e3212addf6",
    "vibrantColor": "#9c4307",
    "videoCover": null
   },
   "mixes": {
    "TRACK_MIX": "001cef7389daa048adc4e5f9f1c7fd"
   }
  }
 ]
}"##;

    /// Sin id, un álbum o un artista no se puede reconocer en la siguiente
    /// sincronización: la página falla, no se guarda a medias.
    #[test]
    fn a_library_answer_without_album_or_artist_id_is_a_decode_error() {
        use super::{
            TidalAlbumSearchResponse, TidalAlbumTrackItem, TidalFavoriteAlbumItem,
            TidalFavoriteArtistItem, TidalFavoriteItem, TidalPlaylistTrackItem,
        };
        use serde_json::{from_value, json};
        let track = json!({ "id": 1, "title": "T", "duration": 1,
            "artist": { "id": 2, "name": "A" }, "album": { "id": 3, "title": "B" } });
        let mut orphan = track.clone();
        orphan["album"]["id"] = serde_json::Value::Null;

        assert!(from_value::<TidalFavoriteItem>(json!({ "item": track })).is_ok());
        assert!(from_value::<TidalAlbumTrackItem>(track.clone()).is_ok());
        let entry = json!({ "item": track, "type": "track" });
        assert!(from_value::<TidalPlaylistTrackItem>(entry).is_ok());

        assert!(from_value::<TidalFavoriteItem>(json!({ "item": orphan })).is_err());
        assert!(from_value::<TidalAlbumTrackItem>(orphan.clone()).is_err());
        assert!(from_value::<TidalAlbumTrackItem>(json!({ "item": orphan })).is_err());
        let entry = json!({ "item": orphan, "type": "track" });
        assert!(from_value::<TidalPlaylistTrackItem>(entry).is_err());
        let album = json!({ "item": { "title": "B" } });
        assert!(from_value::<TidalFavoriteAlbumItem>(album).is_err());
        let artist = json!({ "item": { "name": "A" } });
        assert!(from_value::<TidalFavoriteArtistItem>(artist).is_err());
        let search = json!({ "items": [{ "title": "B" }] });
        assert!(from_value::<TidalAlbumSearchResponse>(search).is_err());
    }

    #[test]
    fn real_isrc_lookup_body_parses() {
        let parsed: TidalSearchResponse = serde_json::from_str(REAL_ISRC_LOOKUP).unwrap();
        let items = parsed.into_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, 490308791);
        assert_eq!(items[0].isrc.as_deref(), Some("USMO16490001"));
        assert_eq!(items[0].duration, 176);
        assert_eq!(
            items[0].artist.as_ref().map(|a| a.name.as_str()),
            Some("THE TEMPTATIONS")
        );
    }

    /// La copia de la recopilación solo lleva `LOSSLESS`: no es hi-res, y la
    /// sesión device-code la serviría como AAC.
    #[test]
    fn media_metadata_tags_mark_hires_copies() {
        let parsed: TidalSearchResponse = serde_json::from_str(REAL_ISRC_LOOKUP).unwrap();
        let items = parsed.into_items();
        assert_eq!(items[0].track_number, Some(16));
        assert!(!items[0].is_hires_lossless());

        let hires: super::TidalTrack = serde_json::from_value(serde_json::json!({
            "id": 154851042, "title": "Hot Stuff", "duration": 199,
            "mediaMetadata": {"tags": ["LOSSLESS", "HIRES_LOSSLESS"]}
        }))
        .unwrap();
        assert!(hires.is_hires_lossless());
    }

    /// `/v1/tracks?isrc=` y `/v1/search/tracks` devuelven `items` en la raíz
    /// (forma observada el 2026-12-01). Antes se leía solo `tracks` y toda
    /// búsqueda salía vacía (#543).
    #[test]
    fn root_items_are_read() {
        let body = serde_json::json!({
            "limit": 10, "offset": 0, "totalNumberOfItems": 191,
            "items": [track(490308791), track(178244753)]
        });
        let parsed: TidalSearchResponse = serde_json::from_value(body).unwrap();
        let ids: Vec<i64> = parsed.into_items().iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![490308791, 178244753]);
    }

    #[tokio::test]
    async fn search_albums_and_artists_parse_candidates_and_retry_429() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let album_calls = Arc::new(AtomicUsize::new(0));
        let album_calls_server = Arc::clone(&album_calls);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let album_calls_req = Arc::clone(&album_calls_server);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = raw
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("");

                    let (status_line, extra_headers, body) = if target.starts_with("/search/albums")
                    {
                        let attempt = album_calls_req.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            (
                                "HTTP/1.1 429 Too Many Requests",
                                "Retry-After: 0\r\n",
                                r#"{"userMessage":"Too Many Requests"}"#.to_string(),
                            )
                        } else {
                            (
                                "HTTP/1.1 200 OK",
                                "",
                                serde_json::json!({
                                    "items": [{
                                        "id": 99123,
                                        "title": "Discovery (Remastered)",
                                        "numberOfTracks": 14,
                                        "upc": "0724384960650",
                                        "artist": {"id": 501, "name": "Daft Punk"}
                                    }]
                                })
                                .to_string(),
                            )
                        }
                    } else if target.starts_with("/search/artists") {
                        (
                            "HTTP/1.1 200 OK",
                            "",
                            serde_json::json!({
                                "artists": {
                                    "items": [
                                        {"id": 501, "name": "Daft Punk"}
                                    ]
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

        let client = super::TidalClient::new("test-token".to_string())
            .with_user("1".to_string(), "US".to_string())
            .with_base_url(base);

        let albums = client
            .search_albums("Daft Punk Discovery", 10)
            .await
            .unwrap();
        assert_eq!(album_calls.load(Ordering::SeqCst), 2, "retried once on 429");
        assert_eq!(
            albums,
            vec![super::TidalAlbumSearchResult {
                id: "99123".to_string(),
                title: "Discovery (Remastered)".to_string(),
                artist: "Daft Punk".to_string(),
                upc: Some("0724384960650".to_string()),
                total_tracks: Some(14),
            }]
        );

        let artists = client.search_artists("Daft Punk", 10).await.unwrap();
        assert_eq!(
            artists,
            vec![super::TidalArtistSearchResult {
                id: "501".to_string(),
                name: "Daft Punk".to_string(),
            }]
        );
    }
}
