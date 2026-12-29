//! Database models matching the production schema
//!
//! Every struct here mirrors a table or view of the production schema and has at
//! least one consumer (a command, a service or an integration test); structs
//! without consumers were removed instead of being parked behind `dead_code`.

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

// ==============================================
// SPRINT 1: SERVICE PREFERENCES & SYNC SETTINGS
// ==============================================

/// Service preference for import priority ordering
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ServicePreference {
    pub id: i64,
    pub service_name: String,
    pub priority: i64,
    pub auto_import_enabled: bool,
}

/// Global sync settings (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct SyncSettings {
    pub id: i64,
    pub auto_sync_enabled: bool,
    pub sync_interval_value: i64,
    pub sync_interval_unit: String,
    pub sync_on_startup: bool,
    pub background_download: bool,
    pub max_concurrent_downloads: i64,
    pub rate_limit_delay_ms: i64,
    pub pause_on_metered: bool,
    pub pause_on_low_battery: bool,
}

/// Per-service sync settings
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ServiceSyncSettings {
    pub id: i64,
    pub service_name: String,
    pub sync_favorites: bool,
    pub sync_playlists: bool,
    pub sync_albums: bool,
    #[serde(default)]
    pub sync_favorite_artists: bool,
    #[serde(default)]
    pub sync_purchases: bool,
    #[serde(default)]
    pub sync_library_history: bool,
    #[serde(default)]
    pub sync_include_appearances: bool,
    // #197: `incremental_sync` fuera del contrato; la columna (DEFAULT 1)
    // permanece en BD sin lectores hasta la retirada de esquema.
    pub last_synced: Option<String>,
}

// ==============================================
// SPRINT 2: DOWNLOADS + FILE SETTINGS
// ==============================================

/// Cuenta preferida de descarga por servicio (D09, tabla de D00).
#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq)]
pub struct ServicePreferredAccount {
    pub service_name: String,
    pub account_id: i64,
    pub updated_at: String,
}

/// Quality preference per streaming service
#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq)]
pub struct QualityPreference {
    pub id: i64,
    pub service_name: String,
    pub max_quality: String,
    pub preferred_format: String,
    pub fallback_quality: String,
    pub fallback_format: String,
}

/// Folder structure and file naming settings (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq)]
pub struct FolderSettings {
    pub id: i64,
    pub base_folder: String,
    pub folder_template: String,
    pub file_template: String,
    pub artist_separator: String,
    pub replace_spaces_with: Option<String>,
    pub max_path_length: i64,
    pub fallback_action: String,
}

// #197 (SB02): el struct `DuplicateSettings` se retiró junto a sus comandos
// CRUD; la tabla `duplicate_settings` permanece para el reset y su reapertura
// está registrada en docs/auditoria/matriz-ajustes.md.

/// Audio processing settings (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AudioProcessingSettings {
    pub id: i64,
    pub replay_gain_mode: String,
    pub target_loudness_lufs: f64,
    pub transcode_enabled: bool,
    pub transcode_format: String,
    pub transcode_bitrate: i64,
    pub keep_original_after_transcode: bool,
    pub embed_lyrics: bool,
    pub embed_artwork: bool,
    pub artwork_max_size: i64,
}

// ==============================================
// SPRINT 3: LYRICS TAB + SETTINGS
// ==============================================

/// Lyrics provider settings (priority ordering)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LyricsProviderSetting {
    pub id: i64,
    pub provider_id: String,
    pub provider_name: String,
    pub enabled: bool,
    pub priority: i64,
    pub sync_level: String,
    /// Whether `test_lyrics_provider` can probe this source: only the ones that
    /// declare a probe in the lyrics engine (#564).
    #[sqlx(default)]
    #[serde(default)]
    pub test_supported: bool,
}

/// Global lyrics configuration (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LyricsConfig {
    pub id: i64,
    pub min_sync_level: String,
    pub preferred_language: String,
    pub storage_format: String,
    pub auto_fetch_on_import: bool,
    pub retry_failed: bool,
    pub retry_frequency: String,
    /// Tidal's own lyrics endpoint competes in the Tidal download pipeline.
    /// Optional on the wire so an older form payload keeps working.
    #[serde(default = "lyrics_tidal_native_default")]
    pub tidal_native_enabled: bool,
}

fn lyrics_tidal_native_default() -> bool {
    true
}

// ==============================================
// SPRINT 4: DASHBOARD + LIBRARY DETAIL VIEWS
// ==============================================

/// Library snapshot for historical tracking
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LibrarySnapshot {
    pub id: i64,
    pub snapshot_date: String,
    pub total_tracks: i64,
    pub total_albums: i64,
    pub total_artists: i64,
    pub total_size_bytes: i64,
    pub tracks_with_lyrics: i64,
    pub tracks_lossless: i64,
    pub tracks_hires: i64,
    pub downloaded_tracks: i64,
}

/// Service health information
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ServiceHealthInfo {
    pub id: i64,
    pub service_name: String,
    pub is_connected: bool,
    pub token_valid: bool,
    pub token_expires_at: Option<String>,
    pub last_checked: String,
    pub error_message: Option<String>,
    pub rate_limit_remaining: Option<i64>,
    pub rate_limit_reset_at: Option<String>,
}

// ==============================================
// SPRINT 5: ADVANCED SETTINGS & POLISH
// ==============================================

/// Advanced application settings (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AdvancedSettings {
    pub id: i64,
    // Logging settings
    pub log_level: String,
    pub log_to_file: bool,
    pub log_file_max_size_mb: i64,
    pub log_file_retention_days: i64,
    // Worker settings
    pub max_concurrent_downloads: i64,
    pub max_concurrent_imports: i64,
    pub worker_timeout_seconds: i64,
    // Cache settings
    pub cache_enabled: bool,
    pub cache_max_size_mb: i64,
    pub cache_ttl_hours: i64,
    // Matching settings
    pub fuzzy_match_threshold: f64,
    pub use_acoustic_fingerprinting: bool,
    pub prefer_exact_matches: bool,
    // Network settings
    pub request_timeout_seconds: i64,
    pub max_retries: i64,
    pub retry_delay_seconds: i64,
    pub use_proxy: bool,
    pub proxy_url: Option<String>,
    // Debug settings
    pub debug_mode: bool,
    pub verbose_api_logging: bool,
}

// ==============================================
// SPRINT 14: METADATA PREFERENCES
// ==============================================

fn default_true() -> bool {
    true
}

/// Metadata preferences for tagging (singleton)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MetadataPreferences {
    pub id: i64,
    pub enable_musicbrainz: bool,
    pub enable_lastfm: bool,
    pub enable_acoustid: bool,
    pub overwrite_on_reimport: bool,
    pub preserve_custom_tags: bool,
    pub multi_value_separator: String,
    pub write_releasetype: bool,
    pub write_label: bool,
    pub write_work_composer: bool,
    pub write_musicbrainz_ids: bool,
    pub write_download_source: bool,
    pub write_download_date: bool,
    pub write_only_available_on: bool,
    pub write_not_available_streaming: bool,
    pub write_quality_score: bool,
    pub write_lyrics_tags: bool,
    /// #673: reescribe en los ficheros descargados por Syncify las etiquetas
    /// enriquecidas (género, sello, MBID, ReplayGain...). Fábrica: activado.
    #[serde(default = "default_true")]
    #[sqlx(default)]
    pub write_enriched_tags_to_downloads: bool,
    /// #673: lo mismo para ficheros externos (importados de la biblioteca
    /// local). Fábrica: apagado.
    #[serde(default)]
    #[sqlx(default)]
    pub write_enriched_tags_to_external: bool,
    pub weight_album: i64,
    pub weight_isrc: i64,
    pub weight_mb_id: i64,
    pub weight_cover: i64,
    pub weight_year: i64,
    pub weight_genre: i64,
}

/// Diagnostic result for system health check
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticResult {
    pub check_name: String,
    pub status: String,
    pub message: String,
    pub duration_ms: i64,
}

// ==============================================
// SPRINT 6: MIGRATION TAB
// ==============================================

/// Migration job tracking
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MigrationJob {
    pub id: String,
    pub source_service: String,
    pub destination_service: String,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub source_playlist_ids: Option<String>, // JSON array
    /// JSON array of the collections the job carries (0113); NULL keeps
    /// meaning the legacy track-favorites flow.
    #[serde(default)]
    pub collections: Option<String>,
    pub options: String, // JSON MigrationOptions
    pub status: String,
    pub total_items: i64,
    pub completed_items: i64,
    pub failed_items: i64,
    pub skipped_items: i64,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
}

/// Individual migration item (one unit of a collection being migrated)
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MigrationItem {
    pub id: i64,
    pub job_id: String,
    pub source_track_id: String,
    pub source_track_title: String,
    pub source_track_artist: String,
    pub source_track_album: Option<String>,
    pub source_playlist_id: Option<String>,
    pub source_playlist_name: Option<String>,
    /// Collection the item belongs to (0113): 'track' for the legacy
    /// track-favorites flow, 'album' for favorite albums. All kinds share
    /// the id/match/status columns, named for the track flow they grew from.
    #[serde(default)]
    pub kind: String,
    pub destination_track_id: Option<String>,
    pub match_confidence: Option<f64>,
    pub match_method: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub processed_at: Option<String>,
    pub created_at: String,
}

/// Paginated slice of migration items for a job along with total count and continuation flag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationItemsPage {
    pub items: Vec<MigrationItem>,
    pub total: i64,
    pub has_more: bool,
}

/// Lightweight SQLite aggregate counts for a migration job's items.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MigrationItemSummary {
    pub total: i64,
    pub matched: i64,
    pub failed: i64,
    pub skipped: i64,
    pub manual_matched: i64,
    pub transferred_by_kind: std::collections::BTreeMap<String, i64>,
}

/// Migration template for saved configurations
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MigrationTemplate {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub source_service: String,
    pub destination_service: String,
    pub options: String, // JSON
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default)]
    pub schedule_interval_hours: Option<i64>,
    #[serde(default)]
    pub source_account_id: Option<i64>,
    #[serde(default)]
    pub destination_account_id: Option<i64>,
    #[serde(default)]
    pub playlist_ids: Option<String>, // JSON array of playlist IDs
    #[serde(default)]
    pub last_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Migration options (passed to start_migration)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationOptions {
    pub match_threshold: f64,
    pub skip_unmatched: bool,
    pub create_playlists: bool,
    pub merge_existing: bool,
    pub download_matched: bool,
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            match_threshold: 0.80,
            skip_unmatched: true,
            create_playlists: true,
            merge_existing: false,
            download_matched: true,
        }
    }
}

/// Preview result for migration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationPreviewResult {
    pub total_tracks: i64,
    pub matched_tracks: i64,
    pub unmatched_tracks: i64,
    pub playlists: Vec<PlaylistPreview>,
}

/// `migration-preview-progress` event (#863): tracks compared against the
/// destination so far while `preview_migration` runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationPreviewProgress {
    pub compared: i64,
    pub total: i64,
    /// compared / total * 100, one decimal.
    pub percent: f64,
    /// Seconds left at the observed pace; absent until a pace exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistPreview {
    pub id: String,
    pub name: String,
    pub track_count: i64,
    pub matched_count: i64,
}

/// Migration progress event
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationProgress {
    pub job_id: String,
    pub current_item: i64,
    pub total_items: i64,
    pub current_track: String,
    pub status: String,
    pub completed_count: i64,
    pub failed_count: i64,
    pub skipped_count: i64,
    /// Completion percentage: current_item / total_items * 100.
    pub percent: f64,
    /// Estimated throughput in items per minute.
    pub speed: f64,
    /// Estimated time remaining, derived from the observed throughput.
    pub eta: String,
    /// Human readable description of the operation being performed.
    pub current_action: String,
    /// Collection kind of the item being processed (0113): 'track' | 'album' |
    /// 'artist'. Absent in the events that do not address a specific item
    /// (start, playlist mirror, close).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_kind: Option<String>,
    /// Batch that produced this event (M06): the progress stream is per batch,
    /// never per item, so a 30k-item job emits `batch_total` events instead of
    /// 30k. Absent in events that are not per-batch (start, close).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_index: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_total: Option<i64>,
    /// Outcomes of this batch alone: created (written now), preexisting
    /// (already in the destination), failed and skipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_created: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_preexisting: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_failed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_skipped: Option<i64>,
    /// M-16: de `completed_count`, cuántos ya estaban en el destino (no se
    /// escribieron). Total del job, no del lote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preexisting_count: Option<i64>,
}

/// Migration schema audit report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationReport {
    pub schema_version: i64,
    pub schema_ok: bool,
    pub missing_tables: Vec<String>,
    pub legacy_services_detected: Vec<String>,
    pub summary: String,
}

/// Search result for manual matching
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DestinationTrackMatch {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: i64,
    pub quality: Option<String>,
    pub confidence: f64,
}
