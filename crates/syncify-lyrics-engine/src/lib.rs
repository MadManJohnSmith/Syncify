//! Motor de letras v2 (ADR-0017): un módulo por Fuente de letras, con la
//! política y la selección dentro del crate; `src-tauri` lo consume vía su
//! fachada fina en `download/lyrics.rs`. La frontera es el contrato de dominio
//! (`syncify-lyrics-domain`): sin Tauri ni BD — el cliente HTTP, el limitador
//! de peticiones y el token de Apple Music llegan inyectados vía `EngineHooks`.

pub mod cache;
pub mod client;
pub mod config;
pub mod failures;
pub mod flac;
pub mod hooks;
pub mod native;
pub mod pipeline;
pub mod probe;
pub mod quality;
mod refine;
pub mod sources;
pub mod types;

pub use cache::{clear_lyrics_cache, set_cached_lyrics};
pub use client::{is_valid_lyrics, LyricsClient, LyricsSourceCredentials};
pub use config::{
    unavailable_source_reason, LyricsEngineConfig, LyricsSourceSetting, LyricsStoragePolicy,
    LYRICS_SOURCE_IDS, UNAVAILABLE_SOURCES,
};
pub use failures::{
    classify_failure_message, classify_source_error, redact_failure_detail, LyricsCascadeReport,
    LyricsFailureKind, LyricsResolutionReport, LyricsSourceFailure,
};
pub use flac::validate_and_embed_flac_lyrics;
pub use hooks::{EngineHooks, NoopHooks};
pub use native::{
    fetch_tidal_native_lyrics, parse_tidal_native_payload, TidalNativeAccess, TIDAL_API_BASE,
    TIDAL_NATIVE_PROVIDER, TIDAL_NATIVE_SOURCE,
};
pub use pipeline::{
    compete_with_native, generate_sidecar_lrc, LyricsDelivery, LyricsPipelineService,
};
pub use probe::{
    lyrics_source_probe_spec, resolve_probe_credential, LyricsProbeEndpoints, LyricsSourceProbe,
    LyricsSourceProbeSpec, LyricsSourceProbeStatus, LYRICS_SOURCE_PROBES,
};
pub use quality::{
    delivered_quality, plan_probe_order, source_best_quality, CandidateScore, SyncQuality,
};
pub use sources::lrclib::LRCLibResponse;
pub use types::{LyricsLine, LyricsResponse, ReleaseHints};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod policy_tests;

#[cfg(test)]
mod vocal_tests;

#[cfg(test)]
mod cleanup_tests;
