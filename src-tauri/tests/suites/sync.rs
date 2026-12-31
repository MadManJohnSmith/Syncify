//! Sincronización e importación desde los servicios.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../album_stubs_and_placeholders_test.rs"]
mod album_stubs_and_placeholders_test;
#[path = "../ambiguous_source_dedupe_test.rs"]
mod ambiguous_source_dedupe_test;
#[path = "../apple_music_qobuz_batched_writes_test.rs"]
mod apple_music_qobuz_batched_writes_test;
#[path = "../apple_music_unified_contract_test.rs"]
mod apple_music_unified_contract_test;
#[path = "../concurrency_immediate_tx_test.rs"]
mod concurrency_immediate_tx_test;
#[path = "../controlled_favorites_sample_test.rs"]
mod controlled_favorites_sample_test;
#[path = "../deezer_totals_pagination_test.rs"]
mod deezer_totals_pagination_test;
#[path = "../favorites_batch_persistence_test.rs"]
mod favorites_batch_persistence_test;
#[path = "../favorites_counts_and_paged_enrichment_test.rs"]
mod favorites_counts_and_paged_enrichment_test;
#[path = "../favorites_service_arms_test.rs"]
mod favorites_service_arms_test;
#[path = "../favorites_service_filtering_test.rs"]
mod favorites_service_filtering_test;
#[path = "../favorites_sync_test.rs"]
mod favorites_sync_test;
#[path = "../favorites_test.rs"]
mod favorites_test;
#[path = "../favorites_toctou_concurrency_test.rs"]
mod favorites_toctou_concurrency_test;
#[path = "../favorites_unlike_read_failure_test.rs"]
mod favorites_unlike_read_failure_test;
#[path = "../import_cache_album_matching_test.rs"]
mod import_cache_album_matching_test;
#[path = "../import_preferences_sync_test.rs"]
mod import_preferences_sync_test;
#[path = "../library_items_continuous_sync_test.rs"]
mod library_items_continuous_sync_test;
#[path = "../manual_sync_granularity_test.rs"]
mod manual_sync_granularity_test;
#[path = "../mb_dump_import_test.rs"]
mod mb_dump_import_test;
#[path = "../orphan_albums_and_multidisc_consistency_test.rs"]
mod orphan_albums_and_multidisc_consistency_test;
#[path = "../orphan_albums_import_test.rs"]
mod orphan_albums_import_test;
#[path = "../qobuz_album_expansion_production_shape_test.rs"]
mod qobuz_album_expansion_production_shape_test;
#[path = "../s189_deezer_unified_engine_test.rs"]
mod s189_deezer_unified_engine_test;
#[path = "../service_import_pagination_and_purchases_test.rs"]
mod service_import_pagination_and_purchases_test;
#[path = "../soundcloud_unified_engine_test.rs"]
mod soundcloud_unified_engine_test;
#[path = "../spotify_album_declared_total_test.rs"]
mod spotify_album_declared_total_test;
#[path = "../spotify_import_test.rs"]
mod spotify_import_test;
#[path = "../spotify_sync_counts_test.rs"]
mod spotify_sync_counts_test;
#[path = "../sync_mirror_reconcile_test.rs"]
mod sync_mirror_reconcile_test;
#[path = "../sync_orchestrator_phases_characterization_test.rs"]
mod sync_orchestrator_phases_characterization_test;
#[path = "../sync_pre_enrichment_test.rs"]
mod sync_pre_enrichment_test;
#[path = "../sync_profile_test.rs"]
mod sync_profile_test;
#[path = "../sync_progress_events_test.rs"]
mod sync_progress_events_test;
#[path = "../sync_run_job_fake_source_test.rs"]
mod sync_run_job_fake_source_test;
#[path = "../sync_run_status_coverage_test.rs"]
mod sync_run_status_coverage_test;
#[path = "../sync_scale_load_test.rs"]
mod sync_scale_load_test;
#[path = "../sync_scheduler_ipc_test.rs"]
mod sync_scheduler_ipc_test;
#[path = "../sync_service_entry_characterization_test.rs"]
mod sync_service_entry_characterization_test;
#[path = "../sync_source_adapters_test.rs"]
mod sync_source_adapters_test;
#[path = "../sync_writer_lock_test.rs"]
mod sync_writer_lock_test;
#[path = "../tidal_album_level_compilation_test.rs"]
mod tidal_album_level_compilation_test;
#[path = "../tidal_metadata_enrichment_s156_test.rs"]
mod tidal_metadata_enrichment_s156_test;
#[path = "../tidal_s187_import_pagination_test.rs"]
mod tidal_s187_import_pagination_test;
#[path = "../tidal_sync_persistence_test.rs"]
mod tidal_sync_persistence_test;
#[path = "../tidal_unavailable_album_test.rs"]
mod tidal_unavailable_album_test;
#[path = "../track_identity_sync_test.rs"]
mod track_identity_sync_test;
