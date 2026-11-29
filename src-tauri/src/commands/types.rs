//! Shared types for Syncify Tauri commands
//!
//! Contains all response types and progress event structures used across command modules.

use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use std::fmt;

// ==============================================
// ERROR TYPES
// ==============================================

/// Standard error type for service operations
#[derive(Debug)]
pub enum ServiceError {
    /// Account not connected or not found
    NotConnected(String),
    /// Invalid or expired credentials
    InvalidCredentials(String),
    /// Database operation failed
    Database(String),
    /// Encryption/decryption failed
    Crypto(String),
    /// Network request failed
    Network(String),
    /// Service-specific API error
    Api(String),
    /// General error with message
    Other(String),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServiceError::NotConnected(s) => write!(f, "{} account not connected", s),
            ServiceError::InvalidCredentials(s) => write!(f, "Invalid credentials: {}", s),
            ServiceError::Database(s) => write!(f, "Database error: {}", s),
            ServiceError::Crypto(s) => write!(f, "Encryption error: {}", s),
            ServiceError::Network(s) => write!(f, "Network error: {}", s),
            ServiceError::Api(s) => write!(f, "API error: {}", s),
            ServiceError::Other(s) => write!(f, "{}", s),
        }
    }
}

impl std::error::Error for ServiceError {}

impl From<ServiceError> for String {
    fn from(err: ServiceError) -> String {
        err.to_string()
    }
}

impl From<sqlx::Error> for ServiceError {
    fn from(err: sqlx::Error) -> Self {
        ServiceError::Database(err.to_string())
    }
}

impl From<serde_json::Error> for ServiceError {
    fn from(err: serde_json::Error) -> Self {
        ServiceError::InvalidCredentials(err.to_string())
    }
}

// Result type alias for service operations
// pub type ServiceResult<T> = Result<T, ServiceError>;

// ==============================================
// PROGRESS EVENT TYPES
// ==============================================

/// Progress event for downloads, scans, etc.
#[derive(Debug, Clone, Serialize)]
pub struct ProgressEvent {
    pub operation: String,               // "download", "scan", "import", "organize"
    pub id: String,                      // unique identifier for this operation
    pub status: String,                  // "started", "progress", "completed", "failed"
    pub current: u64,                    // current progress
    pub total: u64,                      // total items
    pub percentage: f64,                 // 0.0 - 100.0
    pub message: Option<String>,         // human-readable status
    pub data: Option<serde_json::Value>, // additional context
}

impl ProgressEvent {
    pub fn new(operation: &str, id: &str) -> Self {
        Self {
            operation: operation.to_string(),
            id: id.to_string(),
            status: "started".to_string(),
            current: 0,
            total: 0,
            percentage: 0.0,
            message: None,
            data: None,
        }
    }

    pub fn progress(mut self, current: u64, total: u64, message: &str) -> Self {
        self.status = "progress".to_string();
        self.current = current;
        self.total = total;
        self.percentage = if total > 0 {
            (current as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        self.message = Some(message.to_string());
        self
    }

    pub fn completed(mut self, message: &str) -> Self {
        self.status = "completed".to_string();
        self.percentage = 100.0;
        self.message = Some(message.to_string());
        self
    }

    pub fn failed(mut self, error: &str) -> Self {
        self.status = "failed".to_string();
        self.message = Some(error.to_string());
        self
    }
}

/// Unified Progress Event for service synchronizations (S128B)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncProgressEvent {
    pub service: String,
    pub account_id: Option<i64>,
    pub operation: String,
    pub phase: String,
    pub current: u64,
    pub total: Option<u64>,
    pub message: String,
    pub imported_tracks_total: u64,
    pub favorite_tracks_total: u64,
    pub terminal: bool,
    pub status: String, // "running" | "completed" | "failed" | "requires_auth"
}

impl SyncProgressEvent {
    #[allow(dead_code)] // Cubierta por `tests/account_credentials_ipc_hygiene_test.rs`, `tests/accounts_auth_status_test.rs`.
    pub fn new(
        service: impl Into<String>,
        account_id: Option<i64>,
        operation: impl Into<String>,
    ) -> Self {
        Self {
            service: service.into(),
            account_id,
            operation: operation.into(),
            phase: "authenticating".to_string(),
            current: 0,
            total: None,
            message: String::new(),
            imported_tracks_total: 0,
            favorite_tracks_total: 0,
            terminal: false,
            status: "running".to_string(),
        }
    }

    pub fn running(
        service: &str,
        account_id: Option<i64>,
        phase: &str,
        current: u64,
        total: Option<u64>,
        message: impl Into<String>,
        imported_tracks_total: u64,
        favorite_tracks_total: u64,
    ) -> Self {
        Self {
            service: service.to_string(),
            account_id,
            operation: "sync".to_string(),
            phase: phase.to_string(),
            current,
            total,
            message: message.into(),
            imported_tracks_total,
            favorite_tracks_total,
            terminal: false,
            status: "running".to_string(),
        }
    }

    pub fn completed(
        service: &str,
        account_id: Option<i64>,
        message: impl Into<String>,
        imported_tracks_total: u64,
        favorite_tracks_total: u64,
        total: Option<u64>,
    ) -> Self {
        Self {
            service: service.to_string(),
            account_id,
            operation: "sync".to_string(),
            phase: "completed".to_string(),
            current: total.unwrap_or(imported_tracks_total),
            total,
            message: message.into(),
            imported_tracks_total,
            favorite_tracks_total,
            terminal: true,
            status: "completed".to_string(),
        }
    }

    pub fn failed(
        service: &str,
        account_id: Option<i64>,
        phase: &str,
        message: impl Into<String>,
        imported_tracks_total: u64,
        favorite_tracks_total: u64,
    ) -> Self {
        Self {
            service: service.to_string(),
            account_id,
            operation: "sync".to_string(),
            phase: phase.to_string(),
            current: 0,
            total: None,
            message: message.into(),
            imported_tracks_total,
            favorite_tracks_total,
            terminal: true,
            status: "failed".to_string(),
        }
    }

    pub fn requires_auth(
        service: &str,
        account_id: Option<i64>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            service: service.to_string(),
            account_id,
            operation: "sync".to_string(),
            phase: "requires_auth".to_string(),
            current: 0,
            total: None,
            message: message.into(),
            imported_tracks_total: 0,
            favorite_tracks_total: 0,
            terminal: true,
            status: "requires_auth".to_string(),
        }
    }
}

// ==============================================
// RESPONSE TYPES
// ==============================================

/// Detailed track source availability status
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackSourceAvailability {
    pub id: i64,
    pub track_id: i64,
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
    pub format: Option<String>,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub quality_score: Option<i32>,
    pub available: i64,
    pub availability_status: String, // "available" | "stale_404" | "region_unavailable" | "requires_auth" | "unknown_unchecked"
    pub availability_reason: Option<String>,
    pub last_checked: Option<String>,
}

/// Track with artist info for UI display
#[derive(Debug, Clone, Default, Serialize, Deserialize, FromRow)]
#[sqlx(default)]
pub struct LibraryTrack {
    pub id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub artist_id: Option<i64>,
    pub album_name: Option<String>,
    pub album_id: Option<i64>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<String>,
    pub services: Option<String>, // Comma-separated service names (historical or all linked)
    pub imported_from: Option<String>, // Historical import provenance (e.g. "Spotify", "Qobuz")
    /// #108: número de playlists vivas a las que pertenece la pista (badge
    /// «en playlist»). Lo proyecta `query_library`; las demás consultas lo
    /// dejan en 0.
    #[sqlx(default)]
    pub playlist_count: i64,
    pub downloaded_from: Option<String>, // Effective download provider (e.g. "Tidal")
    pub available_services: Option<String>, // Services verified available
    pub availability_summary: Option<String>, // JSON or summary of source statuses
    pub quality: Option<String>,         // e.g. "24/96", "16/44.1", "320kbps"
    // L14 (#109): calidad efectiva del fichero descargado ('FLAC 24/96',
    // 'MP3'); `None` si la pista no está descargada. Solo la proyecta
    // `query_library`; las demás consultas la dejan en su default.
    #[sqlx(default)]
    pub download_quality: Option<String>,
    // FE-10: dashboard-compatible quality bucket ('Hi-Res (24-bit+)' |
    // 'CD Quality' | 'Lossy'), computed by get_library, search_tracks and
    // get_favorite_tracks (ADR-0025, decisión 5) so the /library?filter=quality
    // deep-link no longer degrades on FTS and favorites.
    #[sqlx(default)]
    pub quality_bucket: Option<String>,
    pub download_status: Option<String>, // "downloaded", "queued", "downloading", "failed", "not_downloaded"
    pub metadata_score: Option<i32>,     // 0-100 based on field completeness
    pub lyrics_type: Option<String>,     // "synced", "timed", "plain", "none"
    pub cover_art_url: Option<String>,   // Album artwork URL
    pub spotify_track_id: Option<String>, // External Spotify ID
    // Extended metadata fields
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub release_year: Option<i32>,
    pub explicit: Option<bool>,
    pub is_favorite: Option<bool>,
    pub favorite_at: Option<String>,
    // Route 2 (2026-10-18): identity of the favorited release row in the
    // expanded favorites list (get_favorite_tracks only). `#[sqlx(default)]`
    // keeps every other query decodable without selecting it.
    #[sqlx(default)]
    pub edition_item_id: Option<String>,
    #[sqlx(default)]
    pub musicbrainz_id: Option<String>,
    pub file_path: Option<String>,
    #[sqlx(default)]
    pub display_title: Option<String>,
    #[sqlx(default)]
    pub source_title: Option<String>,
    #[sqlx(default)]
    pub file_disambiguator: Option<String>,
    // L09 (#457): la pista tiene alguna pertenencia en cuarentena (directa o
    // por una fuente de playlist ausente). `quarantine_reason` es el motivo
    // estable más reciente y `quarantine_last_seen_at` la fecha de la
    // evidencia. Solo `query_library`/`get_library_track_detail` los
    // proyectan; el resto de consultas los dejan en su default.
    #[sqlx(default)]
    pub quarantined: bool,
    #[sqlx(default)]
    pub quarantine_reason: Option<String>,
    #[sqlx(default)]
    pub quarantine_last_seen_at: Option<String>,
    #[sqlx(default)]
    pub position: Option<i64>,
    #[sqlx(default)]
    pub loudness: Option<f64>,
    #[sqlx(default)]
    pub replaygain_track_gain: Option<String>,
    #[sqlx(default)]
    pub replaygain_track_peak: Option<String>,
    #[sqlx(default)]
    pub replaygain_album_gain: Option<String>,
    #[sqlx(default)]
    pub replaygain_album_peak: Option<String>,
}

/// Paginated library response
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryPage {
    pub tracks: Vec<LibraryTrack>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    pub has_more: bool,
}

/// Paginated search result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub tracks: Vec<LibraryTrack>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    pub has_more: bool,
}

/// Download queue item
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct DownloadItem {
    pub id: i64,
    pub title: String,
    pub artist_name: String,
    pub status: String,
    pub progress_percent: f64,
}

/// Application settings
///
/// #197: `auto_download_favorites` retirado — el disparador de auto-descarga
/// de favoritos no existe (PLAN A-04); se reabre al cablear el disparador.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub download_path: String,
    pub preferred_quality: String,
}

/// Library statistics
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LibraryStats {
    pub total_tracks: i64,
    pub total_artists: i64,
    pub total_albums: i64,
    pub total_downloads: i64,
    pub queued_downloads: i64,
    pub active_downloads: i64,
    pub library_entries: i64,
    pub playlists: i64,
    pub services_with_data: i64,
}

/// Playlist for UI display
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub owner_name: Option<String>,
    pub track_count: i64,
    pub image_url: Option<String>,
    pub service_name: Option<String>,
    #[sqlx(default)]
    #[serde(default)]
    pub is_smart: bool,
    #[sqlx(default)]
    #[serde(default)]
    pub rules_json: Option<String>,
}

/// Per-account provider collection snapshot. Counts include overlaps across accounts.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AccountImportCount {
    pub account_id: i64,
    pub collection: String,
    pub reported_total: Option<i64>,
    pub imported_total: i64,
    pub scanned_at: String,
    pub completeness: String,
}

/// Service connection status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub name: String,
    pub connected: bool,
    pub account_email: Option<String>,
    pub library_count: i64,
    /// All account snapshots for this service; never deduplicated across accounts.
    pub account_import_counts: Vec<AccountImportCount>,
    pub favorites_count: i64,
    pub playlists_count: i64,
    pub last_synced: Option<String>,
    pub credentials_invalid: bool,
    pub invalid_reason: Option<String>,
    pub last_auth_error: Option<String>,
}

/// Real Service Authentication Status DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceAuthStatus {
    pub service: String,
    #[serde(alias = "account_id")]
    pub account_id: Option<i64>,
    /// Multi-cuenta: si la fila consultada es la CUENTA ACTIVA del servicio.
    ///
    /// Se serializa en `snake_case` (`is_active`, igual que `AccountInfo`) para
    /// que el normalizador de la UI pueda leerlo directamente; `isActive` se
    /// acepta en deserialización por si alguien lo built/cached en camelCase.
    /// Con varias cuentas del servicio es la única señal de si el estado
    /// devuelto es el de "la cuenta activa" o el de una elegida/desactivada.
    #[serde(rename = "is_active", alias = "isActive", default)]
    pub is_active: bool,
    pub status: String, // "connected_valid" | "requires_auth" | "expired" | "missing" | "error"
    #[serde(alias = "is_authenticated")]
    pub is_authenticated: bool,
    #[serde(default, alias = "credentials_valid")]
    pub credentials_valid: bool,
    #[serde(default, alias = "credentials_expired")]
    pub credentials_expired: bool,
    #[serde(default, alias = "credentials_invalid")]
    pub credentials_invalid: bool,
    #[serde(default, alias = "sync_available")]
    pub sync_available: bool,
    #[serde(default, alias = "download_entitled")]
    pub download_entitled: bool,
    #[serde(default, alias = "download_auth_failed")]
    pub download_auth_failed: bool,
    #[serde(default, alias = "display_name")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default, alias = "error_message")]
    pub error_message: Option<String>,
    #[serde(default, alias = "last_auth_error")]
    pub last_auth_error: Option<String>,
    #[serde(default, alias = "last_auth_error_at")]
    pub last_auth_error_at: Option<String>,
    #[serde(default, alias = "last_checked")]
    pub last_checked: Option<String>,
}

/// Structured Service Notification DTO with Stable Deduplication
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceNotification {
    pub service: String,
    #[serde(alias = "account_id")]
    pub account_id: Option<i64>,
    pub operation: String, // "sync" | "download"
    pub kind: String, // "auth" | "entitlement" | "rate_limit" | "network" | "quality" | "expansion"
    pub severity: String, // "info" | "warning" | "error"
    #[serde(alias = "dedupe_key")]
    pub dedupe_key: String, // Stable hash/key to avoid duplicate toasts
    pub message: String,
    #[serde(alias = "occurred_at")]
    pub occurred_at: String,
    #[serde(default, alias = "resolved_at")]
    pub resolved_at: Option<String>,
}

/// Unified Import Preferences per Service DTO
///
/// #197: `incremental_sync` retirado del contrato — ningún código lo leía para
/// decidir el recorrido del sync (siempre recorrido completo, spec #64); la
/// columna con DEFAULT 1 permanece en BD sin consumidores.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPreferences {
    pub service_name: String,
    pub favorite_tracks: bool,
    pub favorite_albums: bool,
    pub favorite_artists: bool,
    pub playlists: bool,
    pub purchases: bool,
    pub library_history: bool,
    pub include_appearances: bool,
    #[serde(default)]
    pub force_retry_unavailable: bool,
    /// #78 (ADR-0006, decisión 25): refresco de playlists individuales. `None`
    /// recorre todas las playlists de la cuenta; `Some(ids)` expande solo las
    /// playlists con esos ids del proveedor y no barre el resto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_playlist_ids: Option<Vec<String>>,
}

impl ImportPreferences {
    /// ¿Entra esta playlist del proveedor en el alcance de la corrida? Sin
    /// filtro entran todas; con filtro, solo los ids pedidos.
    pub fn includes_playlist(&self, provider_playlist_id: &str) -> bool {
        match &self.only_playlist_ids {
            None => true,
            Some(ids) => ids
                .iter()
                .any(|id| id.trim() == provider_playlist_id.trim()),
        }
    }

    /// Colecciones de `account_import_counts` que esta corrida recorre
    /// enteras. Solo esas pueden degradarse a parcial al empezar y
    /// certificarse al terminar: una corrida de alcance parcial no toca la
    /// cobertura de lo que no barrió, y refrescar una playlist no es barrer
    /// la colección de playlists.
    pub fn swept_count_collections(&self) -> Vec<&'static str> {
        let mut swept = Vec::new();
        if self.favorite_tracks {
            swept.push("favorites");
        }
        if self.favorite_albums {
            swept.push("albums");
        }
        if self.playlists && self.only_playlist_ids.is_none() {
            swept.push("playlists");
        }
        swept
    }
}

/// Honest, secret-free summary of WHAT KIND of credential an account has stored.
///
/// The account's real credential material (passwords, cookies, OAuth tokens)
/// never leaves the backend. Some flows, however, leave the user with no way to
/// tell whether their login actually stored something reusable or only a
/// browser cookie — which is exactly the difference between "reconnect works
/// again automatically" and "you must log in in a browser every time".
///
/// This DTO answers that question with only booleans and an enumerated kind:
/// no value of any credential is present in any field, so serializing it over
/// IPC cannot leak a password, cookie or token even by accident.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredCredentialKind {
    /// Username + password are stored (Qobuz form login).
    Password,
    /// A browser session cookie / provider session id is stored (Deezer ARL,
    /// Spotify `sp_dc`): it works until the provider expires it and cannot be
    /// refreshed from the app.
    Cookie,
    /// A long-lived API token is stored (Qobuz `user_auth_token`).
    Token,
    /// An OAuth access token is stored (SoundCloud, Tidal device flow).
    Oauth,
    /// Several kinds are present at once (e.g. token plus fallback password).
    Mixed,
    /// Nothing usable is stored.
    None,
}

/// Secret-free description of an account's stored credential. See
/// [`StoredCredentialKind`]: no field ever holds credential material, only the
/// shape of what is stored and whether it can be refreshed without the user.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredentialState {
    /// Which kind of credential the account holds.
    pub kind: StoredCredentialKind,
    /// True only when a username/email paired with a password is stored.
    pub has_password: bool,
    /// True when a browser/provider session cookie or session id is stored.
    pub has_cookie: bool,
    /// True when any token-ish secret (API token, OAuth token, cookie token) is stored.
    pub has_token: bool,
    /// False when nothing usable is stored at all.
    pub has_credential: bool,
    /// True when the stored credential can renew itself (OAuth refresh token).
    /// False for cookies and passwords: those need the user to log in again.
    pub auto_refreshable: bool,
}

impl Default for StoredCredentialState {
    fn default() -> Self {
        Self {
            kind: StoredCredentialKind::None,
            has_password: false,
            has_cookie: false,
            has_token: false,
            has_credential: false,
            auto_refreshable: false,
        }
    }
}

impl Default for ImportPreferences {
    fn default() -> Self {
        Self {
            service_name: String::new(),
            favorite_tracks: true,
            favorite_albums: true,
            favorite_artists: true,
            playlists: true,
            purchases: false,
            library_history: false,
            include_appearances: false,
            force_retry_unavailable: false,
            only_playlist_ids: None,
        }
    }
}

/// Canonical effective download and service preferences DTO
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveDownloadPreferences {
    pub download_path: String,
    pub staging_path: String,
    pub path_status: String,
    pub free_space_bytes: u64,
    pub max_quality: String,
    pub preferred_format: String,
    pub fallback_action: String,
    pub allow_downgrade: bool,
    pub strict_quality: bool,
    pub preferred_download_service: Option<String>,
    pub service_priority_order: Vec<String>,
    pub service_qualities: Vec<crate::models::QualityPreference>,
    pub max_concurrent_downloads: u32,
    pub rate_limit_delay_ms: u32,
    pub max_retries: u32,
    pub retry_delay_seconds: u32,
    pub generate_lyrics_lrc: bool,
    pub generate_cover_art: bool,
    pub generate_animated_cover: bool,
    pub generate_booklet: bool,
    pub generate_artist_sidecars: bool,
    pub auto_sync_enabled: bool,
    pub sync_interval_value: u32,
    pub sync_interval_unit: String,
    pub sync_on_startup: bool,
    pub background_download: bool,
    pub pause_on_metered: bool,
    pub pause_on_low_battery: bool,
    pub folder_template: String,
    pub file_template: String,
    pub artist_separator: String,
    pub replace_spaces_with: Option<String>,
    pub max_path_length: u32,
}

/// Execution time per sync phase (ms)
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncPhaseTimings {
    pub api_fetch_ms: u64,
    pub entity_expansion_ms: u64,
    pub enrichment_ms: u64,
    pub persistence_ms: u64,
    pub availability_check_ms: u64,
    pub total_elapsed_ms: u64,
}

/// Album sync expansion metrics
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncExpansionMetrics {
    pub albums_received: u64,
    pub albums_needing_expansion: u64,
    pub album_detail_requests: u64,
    pub album_detail_success: u64,
    pub album_detail_failed: u64,
    pub tracks_received: u64,
    pub tracks_persisted_new: u64,
    pub tracks_existing: u64,
    pub tracks_invalid: u64,
    pub first_error_code: Option<String>,
    pub first_error_album_id: Option<String>,
}

/// Unified Service Sync Result DTO
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSyncResult {
    pub service: String,
    #[serde(alias = "account_id")]
    pub account_id: Option<i64>,
    pub success: bool,
    pub message: String,
    #[serde(alias = "imported_tracks_total")]
    pub imported_tracks_total: u64,
    #[serde(alias = "favorite_tracks_total")]
    pub favorite_tracks_total: u64,
    #[serde(alias = "favorite_albums_total")]
    pub favorite_albums_total: u64,
    #[serde(alias = "favorite_artists_total")]
    pub favorite_artists_total: u64,
    #[serde(alias = "playlists_total")]
    pub playlists_total: u64,
    #[serde(alias = "purchases_total")]
    pub purchases_total: u64,
    #[serde(alias = "skipped_tracks_total")]
    pub skipped_tracks_total: u64,
    #[serde(default, alias = "albums_total")]
    pub albums_total: u64,
    #[serde(default, alias = "metadata_enriched")]
    pub metadata_enriched: u64,
    #[serde(default, alias = "metadata_partial")]
    pub metadata_partial: u64,
    #[serde(default, alias = "availability_unknown")]
    pub availability_unknown: u64,
    #[serde(default, alias = "availability_checked")]
    pub availability_checked: u64,
    #[serde(default, alias = "phase_timings")]
    pub phase_timings: Option<SyncPhaseTimings>,
    #[serde(default, alias = "album_expansion_metrics")]
    pub album_expansion_metrics: Option<AlbumSyncExpansionMetrics>,
    #[serde(default, alias = "tracks_processed")]
    pub tracks_processed: u64,
    #[serde(default, alias = "tracks_changed_unique")]
    pub tracks_changed_unique: u64,
    #[serde(default, alias = "tracks_new_global")]
    pub tracks_new_global: u64,
    #[serde(default, alias = "sources_new_for_service")]
    pub sources_new_for_service: u64,
    #[serde(default, alias = "library_entries_new_for_account")]
    pub library_entries_new_for_account: u64,
    #[serde(default, alias = "tracks_already_present")]
    pub tracks_already_present: u64,
    #[serde(default, alias = "favorites_seen")]
    pub favorites_seen: u64,
    #[serde(default, alias = "albums_seen")]
    pub albums_seen: u64,
    #[serde(default, alias = "playlists_seen")]
    pub playlists_seen: u64,
    #[serde(default, alias = "tracks_expanded")]
    pub tracks_expanded: u64,
    #[serde(default, alias = "tracks_expansion_failed")]
    pub tracks_expansion_failed: u64,
    #[serde(default, alias = "albums_unavailable")]
    pub albums_unavailable: u64,
    #[serde(default, alias = "tracks_unavailable")]
    pub tracks_unavailable: u64,
    #[serde(default, alias = "tracks_expansion_deferred")]
    pub tracks_expansion_deferred: u64,
    #[serde(default, alias = "sync_outcome")]
    pub sync_outcome: Option<String>,
    #[serde(default, alias = "warnings")]
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// #78: alcance de la corrida manual (`account`, una colección o
    /// `playlist`). `None` en las corridas que no pasan por ese contrato.
    #[serde(default)]
    pub scope: Option<String>,
}

/// Parsed URL result from streaming service, including enqueued item info
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ParsedUrl {
    pub service: String,      // "spotify", "qobuz", "tidal", "deezer"
    pub content_type: String, // "track", "album", "playlist", "artist"
    pub id: String,           // service-specific ID
    pub url: String,          // original URL
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub job_id: Option<i64>,
    #[serde(default)]
    pub track_id: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

impl ParsedUrl {
    pub fn new(
        service: impl Into<String>,
        content_type: impl Into<String>,
        id: impl Into<String>,
        url: impl Into<String>,
    ) -> Self {
        Self {
            service: service.into(),
            content_type: content_type.into(),
            id: id.into(),
            url: url.into(),
            queue_id: None,
            job_id: None,
            track_id: None,
            title: None,
            artist: None,
            status: None,
        }
    }
}

// ==============================================
// DOWNLOAD PREFLIGHT & SAFE BATCH TYPES (S138A)
// ==============================================

/// Preflight downloadability classification status for tracks
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DownloadPreflightStatus {
    /// Exact source locked and available on requested/primary download provider with active account
    ReadyExactSource,
    /// Exact fallback identity matched via ISRC, MusicBrainz Recording ID, MusicBrainz Release+duration, or AcoustID
    ReadyFallbackExactIdentity,
    /// Candidate source returned 404/not found/stale with no valid alternative fallback
    StaleSource,
    /// Candidate provider requires credentials or active authenticated account is missing
    RequiresAuth,
    /// Source quality is below requested quality under strict quality policy
    RejectedQuality,
    /// Ambiguous source due to competing active accounts or only loose title+artist match
    AmbiguousSource,
    /// Spotify/unsupported source with no downloadable provider source (Qobuz/Tidal) or identity mapping
    NoDownloadProvider,
    /// Transient network error, rate limit (HTTP 429), or timeout retryable
    NetworkRetryable,
    /// Track is already downloaded and present in local library
    AlreadyDownloaded,
    /// Track is already in queue in 'queued' or 'downloading' status
    AlreadyQueued,
}

impl DownloadPreflightStatus {
    #[allow(dead_code)] // Cubierta por `tests/batch_100_pilot_test.rs`, `tests/download_settings_canonical_test.rs`.
    pub fn is_eligible(&self) -> bool {
        matches!(
            self,
            DownloadPreflightStatus::ReadyExactSource
                | DownloadPreflightStatus::ReadyFallbackExactIdentity
        )
    }

    pub fn code(&self) -> &'static str {
        match self {
            DownloadPreflightStatus::ReadyExactSource => "ReadyExactSource",
            DownloadPreflightStatus::ReadyFallbackExactIdentity => "ReadyFallbackExactIdentity",
            DownloadPreflightStatus::StaleSource => "StaleSource",
            DownloadPreflightStatus::RequiresAuth => "RequiresAuth",
            DownloadPreflightStatus::RejectedQuality => "RejectedQuality",
            DownloadPreflightStatus::AmbiguousSource => "AmbiguousSource",
            DownloadPreflightStatus::NoDownloadProvider => "NoDownloadProvider",
            DownloadPreflightStatus::NetworkRetryable => "NetworkRetryable",
            DownloadPreflightStatus::AlreadyDownloaded => "AlreadyDownloaded",
            DownloadPreflightStatus::AlreadyQueued => "AlreadyQueued",
        }
    }
}

/// Detailed preflight evaluation result for a single track
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackPreflightResult {
    pub track_id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub status: DownloadPreflightStatus,
    pub is_eligible: bool,
    pub resolved_service_id: Option<i64>,
    pub resolved_service_name: Option<String>,
    pub resolved_service_track_id: Option<String>,
    pub resolved_quality: Option<String>,
    pub reason: String,
    pub match_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality_decision: Option<syncify_core_domain::quality::QualityDecision>,
}

/// Consolidated counters for preflight batch evaluation
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct PreflightSummaryCounts {
    pub requested_total: i64,
    pub eligible_total: i64,
    pub ready_exact: i64,
    pub ready_fallback: i64,
    pub already_downloaded: i64,
    pub already_queued: i64,
    pub no_download_provider: i64,
    pub ambiguous_source: i64,
    pub rejected_quality: i64,
    pub stale_source: i64,
    pub requires_auth: i64,
    pub network_retryable: i64,
}

/// Response returned by preflight_download_batch
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightBatchResponse {
    pub summary: PreflightSummaryCounts,
    pub tracks: Vec<TrackPreflightResult>,
    pub estimated_size_mb: f64,
}

/// Response returned by safe batch enqueue operations
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchEnqueueResult {
    pub submitted: i64,
    pub added: i64,
    pub enqueued: i64,
    pub deduplicated: i64,
    pub skipped: i64,
    pub job_id: i64,
    pub summary: PreflightSummaryCounts,
    pub tracks: Vec<TrackPreflightResult>,
}

/// Detailed information on an excluded track during preflight evaluation
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreflightExclusion {
    pub track_id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub status: DownloadPreflightStatus,
    pub skip_reason: String,
}

/// Summary counts for library enqueue reconciliation
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueueReconciliationSummary {
    pub selected: i64,
    pub eligible: i64,
    pub enqueued: i64,
    pub skipped: i64,
    pub deduplicated: i64,
    pub already_downloaded: i64,
    pub already_queued: i64,
    pub no_download_provider: i64,
    pub rejected_quality: i64,
    pub requires_auth: i64,
    pub stale_source: i64,
}

/// Detailed response from enqueue_tracks
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueTracksResponse {
    pub selected: i64,
    pub eligible: i64,
    pub enqueued: i64,
    pub skipped: i64,
    pub deduplicated: i64,
    pub job_id: i64,
    pub excluded_preflight: Vec<PreflightExclusion>,
    pub skip_reasons: Vec<String>,
    pub tracks: Vec<TrackPreflightResult>,
    pub summary: QueueReconciliationSummary,
}

/// Comprehensive report returned by reconcile_queue
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueReconciliationReport {
    pub selected: i64,
    pub eligible: i64,
    pub excluded_preflight: i64,
    pub pending: i64,
    pub active: i64,
    pub completed: i64,
    pub failed: i64,
    pub skipped: i64,
    pub exclusions: Vec<PreflightExclusion>,
    pub breakdown_by_reason: std::collections::HashMap<String, i64>,
}

// ==============================================
// TESTS
// ==============================================

#[cfg(test)]
mod types_tests {
    use super::*;

    #[test]
    fn test_service_error_display() {
        let err = ServiceError::NotConnected("Spotify".to_string());
        assert_eq!(err.to_string(), "Spotify account not connected");

        let err = ServiceError::Database("connection failed".to_string());
        assert_eq!(err.to_string(), "Database error: connection failed");

        let err = ServiceError::InvalidCredentials("expired".to_string());
        assert_eq!(err.to_string(), "Invalid credentials: expired");
    }

    #[test]
    fn test_service_error_to_string() {
        let err = ServiceError::Api("rate limited".to_string());
        let s: String = err.into();
        assert_eq!(s, "API error: rate limited");
    }

    #[test]
    fn test_progress_event_new() {
        let event = ProgressEvent::new("download", "track-123");
        assert_eq!(event.operation, "download");
        assert_eq!(event.id, "track-123");
        assert_eq!(event.status, "started");
        assert_eq!(event.current, 0);
        assert_eq!(event.total, 0);
    }

    #[test]
    fn test_progress_event_progress() {
        let event = ProgressEvent::new("import", "job-1").progress(50, 100, "Halfway done");
        assert_eq!(event.status, "progress");
        assert_eq!(event.current, 50);
        assert_eq!(event.total, 100);
        assert_eq!(event.percentage, 50.0);
        assert_eq!(event.message, Some("Halfway done".to_string()));
    }

    #[test]
    fn test_progress_event_completed() {
        let event = ProgressEvent::new("scan", "scan-1").completed("All done");
        assert_eq!(event.status, "completed");
        assert_eq!(event.percentage, 100.0);
        assert_eq!(event.message, Some("All done".to_string()));
    }

    #[test]
    fn test_progress_event_failed() {
        let event = ProgressEvent::new("download", "d-1").failed("Network timeout");
        assert_eq!(event.status, "failed");
        assert_eq!(event.message, Some("Network timeout".to_string()));
    }

    #[test]
    fn test_sync_progress_event_constructors() {
        let started = SyncProgressEvent::new("qobuz", Some(1), "sync");
        assert_eq!(started.service, "qobuz");
        assert_eq!(started.account_id, Some(1));
        assert_eq!(started.operation, "sync");
        assert_eq!(started.phase, "authenticating");
        assert_eq!(started.status, "running");
        assert!(!started.terminal);
        assert_eq!(started.current, 0);

        let running = SyncProgressEvent::running(
            "qobuz",
            Some(1),
            "fetching_favorite_tracks",
            10,
            Some(50),
            "Fetching favorite tracks (10/50)",
            10,
            10,
        );
        assert_eq!(running.phase, "fetching_favorite_tracks");
        assert_eq!(running.current, 10);
        assert_eq!(running.total, Some(50));
        assert_eq!(running.imported_tracks_total, 10);
        assert_eq!(running.favorite_tracks_total, 10);
        assert!(!running.terminal);

        let completed = SyncProgressEvent::completed("qobuz", Some(1), "Done", 50, 50, Some(50));
        assert_eq!(completed.phase, "completed");
        assert_eq!(completed.status, "completed");
        assert!(completed.terminal);
        assert_eq!(completed.current, 50);

        let failed = SyncProgressEvent::failed(
            "qobuz",
            Some(1),
            "fetching_favorite_tracks",
            "Network error",
            10,
            10,
        );
        assert_eq!(failed.phase, "fetching_favorite_tracks");
        assert_eq!(failed.status, "failed");
        assert!(failed.terminal);

        let req_auth = SyncProgressEvent::requires_auth("qobuz", Some(1), "Token expired");
        assert_eq!(req_auth.phase, "requires_auth");
        assert_eq!(req_auth.status, "requires_auth");
        assert!(req_auth.terminal);
    }
}

/// Mutex wrapper for library import exclusivity
pub struct ImportLock(pub tokio::sync::Mutex<()>);

/// S152A: Scope of physical library reconciliation
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
#[derive(Default)]
pub enum ReconciliationScope {
    #[default]
    All,
    SelectedDownloadIds(Vec<i64>),
    SelectedRoot(String),
}

/// S152A: Policy for handling records whose files are missing on disk
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum MissingFilePolicy {
    #[default]
    ReportOnly,
    MarkMissing,
    DeleteRecord,
}

/// S152A: Policy for handling physical audio files missing from SQLite downloads
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum OrphanPolicy {
    #[default]
    ReportOnly,
    RelinkIfExactIdentity,
    Ignore,
}

/// S152A: Policy for handling residual files in .staging directory
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum StagingPolicy {
    #[default]
    ReportOnly,
    PurgeSafeResiduals,
}

/// S152A: Options and Safety parameters for physical library reconciliation
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReconciliationOptions {
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub scope: ReconciliationScope,
    #[serde(default)]
    pub missing_file_policy: MissingFilePolicy,
    #[serde(default)]
    pub orphan_policy: OrphanPolicy,
    #[serde(default)]
    pub staging_policy: StagingPolicy,
    #[serde(default)]
    pub confirm_delete: Option<bool>,
    #[serde(default)]
    pub base_folder_override: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for ReconciliationOptions {
    fn default() -> Self {
        Self {
            dry_run: true,
            scope: ReconciliationScope::All,
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: Some(false),
            base_folder_override: None,
        }
    }
}

/// S152A: Proposed or executed atomic reconciliation action
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReconciliationActionItem {
    pub action_type: String,
    pub target: String,
    pub details: String,
    pub track_id: Option<i64>,
    pub download_id: Option<i64>,
    pub service: Option<String>,
    pub executed: bool,
}

/// S152A: Statistics summary for library physical and database state
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReconciliationStats {
    pub total_download_records: u64,
    pub physical_audio_files: u64,
    pub missing_file_records: u64,
    pub orphan_files_count: u64,
    pub staging_residuals_count: u64,
}

/// S152A: Physical library reconciliation audit and execution report
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryReconciliationReport {
    pub report_id: String,
    pub timestamp: String,
    pub dry_run: bool,
    pub scope: ReconciliationScope,
    pub missing_policy: MissingFilePolicy,
    pub orphan_policy: OrphanPolicy,
    pub staging_policy: StagingPolicy,
    pub backup_id: Option<String>,
    pub backup_path: Option<String>,
    pub backup_sha256: Option<String>,
    pub purged_missing: u64,
    pub relinked_orphans: u64,
    pub cleaned_staging_residuals: u64,
    pub verified_total: u64,
    pub orphan_files: Vec<String>,
    pub missing_files: Vec<String>,
    pub ambiguous_orphans: Vec<String>,
    pub planned_actions: Vec<ReconciliationActionItem>,
    pub executed_actions: Vec<ReconciliationActionItem>,
    pub failures: Vec<String>,
    pub before_stats: ReconciliationStats,
    pub after_stats: ReconciliationStats,
}
