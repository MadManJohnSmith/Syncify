//! Service connectors module
//!
//! OAuth and API integration for streaming services.

pub mod account_subscription;
pub mod album_editions;
pub mod album_export;
pub mod animated_cover;
pub mod apple_music;
pub mod catalog_identity_audit;
pub mod catalog_identity_repair;
pub mod catalog_upsert;
pub mod concurrency_manager;
pub mod decision_log;
pub mod deezer;
pub mod dialog_grants;
pub mod disambiguation_repair;
pub mod download_replaygain;
pub mod empty_upc_albums;
pub mod enriched_file_tags;
pub mod enrichment;
pub mod favorite_collections;
pub mod favorite_release;
pub(crate) mod flac_container;
pub mod flac_cover_sanitizer;
pub mod flac_picture;
pub mod http_retry;
pub mod identity_duplicates;
pub mod import_pagination;
pub mod incremental_enrichment;
pub mod lastfm;
pub mod library_data_repair;
pub mod library_dedup;
pub mod library_membership;
pub mod library_signals;
pub mod library_values;
pub mod listenbrainz;
pub mod logging;
pub mod lyrics_cleanup;
pub mod lyrics_negative_cache;
pub mod lyrics_sweep;
pub mod lyrics_timing;
pub mod lyrics_versions;
pub mod manifest_writer;
pub mod mb_dump_import;
pub mod metadata_refresh;
pub mod metadata_review;
pub mod metadata_score;
pub mod migration_journal;
pub mod migration_preview;
pub mod migration_review;
pub mod mp4_writer;
pub mod mpris;
pub mod musicbrainz;
pub mod network_settings;
pub mod notification;
pub mod operation_recovery;
pub mod playback_advance;
pub mod playback_promotion;
pub mod playback_session;
pub mod playlist_canonical;
pub mod playlist_duplicates;
pub mod playlist_migration;
pub mod playlist_push;
// Consumido por MPRIS (Linux) y SMTC (Windows): fuera de esas plataformas sus
// funciones quedarían sin uso y `-D warnings` rompe el binario.
pub mod orphan_albums;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod player_control;
pub mod qobuz;
pub mod qobuz_wire;
pub mod rate_limiter;
pub mod repair_guardrail;
pub mod repair_history;
pub mod scrobbler;
pub mod session_verdict;
pub mod silence_trimmer;
pub mod soundcloud;
pub mod spotify;
pub mod stream_cache;
pub mod streaming;
pub mod sync_quarantine;
pub mod tag_writer;
pub mod tempo_analyzer;
pub mod tidal;
pub mod tidal_mix;
pub mod tidal_pipeline;
pub mod tidal_pkce;
pub mod track_appearances;
pub mod track_duplicates;
pub mod track_identity;
pub mod track_identity_review;
pub mod track_matcher;
pub mod user_reports;
pub mod uuid_rename_revert;

pub use apple_music::AppleMusicClient;
pub use concurrency_manager::{
    get_global_concurrency_manager, ConcurrencyError, ConcurrencyGuard, ConcurrencyManager,
    MultiConcurrencyGuard,
};
pub use deezer::DeezerClient;
pub use manifest_writer::ManifestWriter;
pub use musicbrainz::MusicBrainzClient;
pub use qobuz::QobuzClient;
pub use soundcloud::SoundCloudClient;
pub use spotify::{
    spotify_can_write_playlists, ImportResult, SpotifyClient, SpotifyConfig, SPOTIFY_SCOPES,
};
pub use tidal::TidalClient;

pub mod catalog_search;
