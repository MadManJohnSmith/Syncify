//! Syncify Core Domain Contract
//!
//! Pure, I/O-free domain types, quality policy, error models, manifest schema,
//! typed progress events, metadata models, cover preservation rules, byte validators,
//! and library layout engine.
//!
//! The [`process`] module is the one procedural exception, and deliberately so:
//! it holds no domain state, only the two policies every spawn site in the
//! workspace needs — "never give a console-subsystem child its own window" and
//! "never leave a piped stderr unread". Both are append-only helpers over the
//! standard library, so the crate still depends on nothing beyond `serde`,
//! `serde_json`, `chrono` and `regex`.

pub mod account_failure;
pub mod byte_validators;

pub mod concurrency;
pub mod cover_rules;
pub mod credit_tags;
pub mod errors;
pub mod events;
pub mod job_state;
pub mod layout;
pub mod library_signals;
pub mod manifest;
pub mod metadata;
pub mod operation_recovery;
pub mod parity;
pub mod process;
pub mod quality;
pub mod repair;
pub mod url_guard;
pub mod version_derivation;

pub use account_failure::{
    AccountDisposition, AccountFailure, BACKOFF_BASE_SECS, BACKOFF_MAX_SECS,
};
pub use byte_validators::{
    AudioByteValidator, FlacStreamInfo, ImageByteValidator, ImageDimensions, WebpByteValidator,
    WebpStructureInfo, WebpValidationError,
};
pub use concurrency::{
    ConcurrencyStatsSummary, LockHierarchyLevel, LockOutcome, LockScope, LockTelemetry,
};
pub use cover_rules::{CoverPreservationPolicy, CoverType, CoverUpdateDecision};
pub use credit_tags::{
    composer_from_credit_string, credit_string_from_tidal_json, credit_tags_from_string,
    CreditTags, CREDIT_VORBIS_KEYS,
};
pub use errors::{ErrorTaxonomy, PipelineError, RequiresAuthReason};
pub use events::{PipelineProgressEvent, PipelineStepStatus};
pub use layout::{
    canonical_album_name, is_rejection_quarantine, is_various_artists, rejection_quarantine_dir,
    sanitize_filename, FolderFileTemplateConfig, LibraryLayout, TrackLayoutContext,
    REJECTION_QUARANTINE_DIR_NAME,
};
pub use manifest::{BatchDownloadManifest, FavoritesBatchSummary, TrackManifestEntry};
pub use metadata::{
    artist_matches, classify_album, classify_artist, classify_title, clean_mojibake, clean_title,
    clean_title_and_extract_featured, decode_html_entities, dedupe_copyright,
    extract_featured_artists, has_album_remaster_marker, has_technical_role_prefix,
    is_placeholder_album, is_placeholder_artist, is_placeholder_title, is_technical_role,
    is_valid_isrc, is_various_artists_variant, normalize_compilation_artist,
    normalize_compilation_artist_name, parse_credit_role_and_name, parse_credits_string,
    sanitize_album_title, sanitize_artist_name, sanitize_track_title, score_tidal_candidate,
    score_tidal_release, split_technical_role_and_name, strip_artist_role_annotations,
    strip_redundant_remaster, title_matches, MetadataClassification, ProviderTrackIdentity,
    TidalAlbum, TidalArtist, TidalMediaMetadata, TidalSearchResponse, TidalSearchTracks,
    TidalTrack, CANONICAL_VARIOUS_ARTISTS,
};
pub use operation_recovery::{
    OperationJournalEntry, OperationPhase, OperationRecoveryDetail, OperationStatus, OperationType,
    RecoveryAction, RecoveryAuditSummary,
};
pub use parity::{
    build_parity_report, compare_snapshots, get_expected_intentional_difference_registry,
    NormalizedOutputSnapshot, ParityCaseId, ParityClassification, ParityDifferenceRegistryItem,
    ParityExecutionResult, ParityReport,
};
pub use process::{
    configure_hidden, join_stderr_drain, spawn_stderr_drain, StderrDrainReport,
    CREATE_NO_WINDOW_FLAG,
};
pub use quality::{
    classify_audio_tier, normalize_audio_quality, AudioTier, FormatId, QualityClass,
    QualityDecision, QualityDecisionKind, QualityPolicy, StreamResolution, StreamSourceType,
};
pub use repair::{
    RepairFileBaseline, RepairHistoryRecord, RepairOutputHashes, RepairValidationStatus,
};
pub use version_derivation::{
    derive_track_version, DerivedVersionInfo, VersionConfidence, VersionDerivationInput,
};

// Declared at the END of the file so the test-support module does not shift the
// line numbers cited by `docs/auditoria/` and existing tests.
#[cfg(test)]
mod hostile_input;
