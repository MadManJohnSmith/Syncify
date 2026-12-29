//! Letras, reproductor y análisis de audio para reproducir.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../bpm_analysis_pipeline_test.rs"]
mod bpm_analysis_pipeline_test;
#[path = "../bpm_container_roundtrip_test.rs"]
mod bpm_container_roundtrip_test;
#[path = "../bpm_resource_safety_test.rs"]
mod bpm_resource_safety_test;
#[path = "../crossfade_settings_test.rs"]
mod crossfade_settings_test;
#[path = "../listening_overview_test.rs"]
mod listening_overview_test;
#[path = "../loudness_domain_tag_contract_test.rs"]
mod loudness_domain_tag_contract_test;
#[path = "../loudness_replaygain_test.rs"]
mod loudness_replaygain_test;
#[path = "../lyrics_active_version_test.rs"]
mod lyrics_active_version_test;
#[path = "../lyrics_cleanup_test.rs"]
mod lyrics_cleanup_test;
#[path = "../lyrics_negative_cache_test.rs"]
mod lyrics_negative_cache_test;
#[path = "../lyrics_pin_persistence_test.rs"]
mod lyrics_pin_persistence_test;
#[path = "../lyrics_pipeline_test.rs"]
mod lyrics_pipeline_test;
#[path = "../lyrics_stats_single_pass_test.rs"]
mod lyrics_stats_single_pass_test;
#[path = "../lyrics_vocal_versions_test.rs"]
mod lyrics_vocal_versions_test;
#[path = "../playback_gain_settings_test.rs"]
mod playback_gain_settings_test;
#[path = "../player_eq_settings_test.rs"]
mod player_eq_settings_test;
#[path = "../player_queue_load_guard_test.rs"]
mod player_queue_load_guard_test;
#[path = "../player_queue_promotion_test.rs"]
mod player_queue_promotion_test;
#[path = "../rhythm_key_metadata_test.rs"]
mod rhythm_key_metadata_test;
#[path = "../scrobbling_test.rs"]
mod scrobbling_test;
#[path = "../similar_tracks_test.rs"]
mod similar_tracks_test;
