//! Resolución, calidad, ediciones y entrega de descargas.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

// Varias pruebas cargan `synthetic_media` como módulo propio.
#![allow(clippy::duplicate_mod)]

#[path = "../amazon_quality_test.rs"]
mod amazon_quality_test;
#[path = "../animated_cover_mp4_sidecar_test.rs"]
mod animated_cover_mp4_sidecar_test;
#[path = "../audio_quality_normalization_test.rs"]
mod audio_quality_normalization_test;
#[path = "../audio_quality_reconciliation_test.rs"]
mod audio_quality_reconciliation_test;
#[path = "../catalog_identity_and_import_prevention_test.rs"]
mod catalog_identity_and_import_prevention_test;
#[path = "../catalog_search_commands_test.rs"]
mod catalog_search_commands_test;
#[path = "../catalog_source_resolution_test.rs"]
mod catalog_source_resolution_test;
#[path = "../db_locked_sync_download_test.rs"]
mod db_locked_sync_download_test;
#[path = "../delivered_quality_and_job_closure_test.rs"]
mod delivered_quality_and_job_closure_test;
#[path = "../delivery_next_candidate_939_test.rs"]
mod delivery_next_candidate_939_test;
#[path = "../delivery_responsiveness_586_test.rs"]
mod delivery_responsiveness_586_test;
#[path = "../delivery_verification_test.rs"]
mod delivery_verification_test;
#[path = "../disk_layout_normalization_test.rs"]
mod disk_layout_normalization_test;
#[path = "../dlx01_local_baseline_test.rs"]
mod dlx01_local_baseline_test;
#[path = "../dlx05_cover_dedupe_test.rs"]
mod dlx05_cover_dedupe_test;
#[path = "../download_fallback_paths_test.rs"]
mod download_fallback_paths_test;
#[path = "../download_format_normalization_test.rs"]
mod download_format_normalization_test;
#[path = "../download_path_collision_test.rs"]
mod download_path_collision_test;
#[path = "../download_pipeline_safety_and_rollback_test.rs"]
mod download_pipeline_safety_and_rollback_test;
#[path = "../download_resolver_test.rs"]
mod download_resolver_test;
#[path = "../download_settings_canonical_test.rs"]
mod download_settings_canonical_test;
#[path = "../download_settings_commands_test.rs"]
mod download_settings_commands_test;
#[path = "../download_silent_errors_660_test.rs"]
mod download_silent_errors_660_test;
#[path = "../downloads_flow_e2e_test.rs"]
mod downloads_flow_e2e_test;
#[path = "../downloads_missing_file_startup_test.rs"]
mod downloads_missing_file_startup_test;
#[path = "../downloads_storage_reconciliation_test.rs"]
mod downloads_storage_reconciliation_test;
#[path = "../downloads_trimmed_edges_test.rs"]
mod downloads_trimmed_edges_test;
#[path = "../downloads_worker_e2e_test.rs"]
mod downloads_worker_e2e_test;
#[path = "../edition_gate_664_test.rs"]
mod edition_gate_664_test;
#[path = "../edition_identity_test.rs"]
mod edition_identity_test;
#[path = "../edition_import_boundary_test.rs"]
mod edition_import_boundary_test;
#[path = "../edition_selector_test.rs"]
mod edition_selector_test;
#[path = "../flac_cover_sanitizer_recovery_test.rs"]
mod flac_cover_sanitizer_recovery_test;
#[path = "../fragmented_m4a_delivery_test.rs"]
mod fragmented_m4a_delivery_test;
#[path = "../hires_quality_reconciliation_test.rs"]
mod hires_quality_reconciliation_test;
#[path = "../layout_sidecars_test.rs"]
mod layout_sidecars_test;
#[path = "../manifest_writer_domain_summary_test.rs"]
mod manifest_writer_domain_summary_test;
#[path = "../manifest_writer_real_audio_test.rs"]
mod manifest_writer_real_audio_test;
#[path = "../missing_download_files_test.rs"]
mod missing_download_files_test;
#[path = "../mp3_external_reader_test.rs"]
mod mp3_external_reader_test;
#[path = "../network_resilience_test.rs"]
mod network_resilience_test;
#[path = "../ola5_402_catalog_gateway_test.rs"]
mod ola5_402_catalog_gateway_test;
#[path = "../physical_download_path_test.rs"]
mod physical_download_path_test;
#[path = "../provider_dispatch_test.rs"]
mod provider_dispatch_test;
#[path = "../provider_fallback_identity_test.rs"]
mod provider_fallback_identity_test;
#[path = "../qobuz_delivery_happy_path_test.rs"]
mod qobuz_delivery_happy_path_test;
#[path = "../qobuz_delivery_path_characterization_test.rs"]
mod qobuz_delivery_path_characterization_test;
#[path = "../qobuz_downloader_characterization_test.rs"]
mod qobuz_downloader_characterization_test;
#[path = "../qobuz_parity_e2e_test.rs"]
mod qobuz_parity_e2e_test;
#[path = "../qobuz_payload_classification_test.rs"]
mod qobuz_payload_classification_test;
#[path = "../qobuz_quality_and_failure_classification_test.rs"]
mod qobuz_quality_and_failure_classification_test;
#[path = "../qobuz_sync_arm_simulated_provider_test.rs"]
mod qobuz_sync_arm_simulated_provider_test;
#[path = "../qobuz_technical_roles_purge_test.rs"]
mod qobuz_technical_roles_purge_test;
#[path = "../quality_fallback_persistence_test.rs"]
mod quality_fallback_persistence_test;
#[path = "../quality_policy_matrix_test.rs"]
mod quality_policy_matrix_test;
#[path = "../quality_preflight_downloader_consistency_test.rs"]
mod quality_preflight_downloader_consistency_test;
#[path = "../redownload_preserves_local_file_test.rs"]
mod redownload_preserves_local_file_test;
#[path = "../session_expiry_test.rs"]
mod session_expiry_test;
#[path = "../settings_wp18_test.rs"]
mod settings_wp18_test;
#[path = "../sidecar_completeness_test.rs"]
mod sidecar_completeness_test;
#[path = "../sidecar_zero_byte_guard_test.rs"]
mod sidecar_zero_byte_guard_test;
#[path = "../songlink_native_engines_test.rs"]
mod songlink_native_engines_test;
#[path = "../soundcloud_download_test.rs"]
mod soundcloud_download_test;
#[path = "../source_refinement_829_830_test.rs"]
mod source_refinement_829_830_test;
#[path = "../sync_run_qobuz_parity_test.rs"]
mod sync_run_qobuz_parity_test;
#[path = "../tidal_auth_sync_download_test.rs"]
mod tidal_auth_sync_download_test;
#[path = "../tidal_fallback_adapter_offline_test.rs"]
mod tidal_fallback_adapter_offline_test;
#[path = "../tidal_single_track_pipeline_test.rs"]
mod tidal_single_track_pipeline_test;
#[path = "../tidal_tag_and_sidecars_parity_test.rs"]
mod tidal_tag_and_sidecars_parity_test;
