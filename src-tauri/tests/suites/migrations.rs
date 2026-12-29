//! Migraciones de esquema y transferencia de colecciones entre servicios.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../account_external_user_id_0089_test.rs"]
mod account_external_user_id_0089_test;
#[path = "../account_lifecycle_migration_test.rs"]
mod account_lifecycle_migration_test;
#[path = "../account_profiles_migration_test.rs"]
mod account_profiles_migration_test;
#[path = "../album_edition_export_0167_test.rs"]
mod album_edition_export_0167_test;
#[path = "../apple_music_storefront_pagination_and_migration_test.rs"]
mod apple_music_storefront_pagination_and_migration_test;
#[path = "../bd_sql_column_alignment_test.rs"]
mod bd_sql_column_alignment_test;
#[path = "../display_title_mbid_cleanup_migration_test.rs"]
mod display_title_mbid_cleanup_migration_test;
#[path = "../download_jobs_schema_migration_test.rs"]
mod download_jobs_schema_migration_test;
#[path = "../downloads_missing_since_migration_upgrade_test.rs"]
mod downloads_missing_since_migration_upgrade_test;
#[path = "../empty_upc_album_reviews_0166_test.rs"]
mod empty_upc_album_reviews_0166_test;
#[path = "../enriched_tag_prefs_migration_test.rs"]
mod enriched_tag_prefs_migration_test;
#[path = "../isrc_raw_sanitization_0130_test.rs"]
mod isrc_raw_sanitization_0130_test;
#[path = "../library_fts_migration_upgrade_test.rs"]
mod library_fts_migration_upgrade_test;
#[path = "../library_membership_migration_test.rs"]
mod library_membership_migration_test;
#[path = "../lyrics_tidal_native_migration_test.rs"]
mod lyrics_tidal_native_migration_test;
#[path = "../lyrics_versions_migration_test.rs"]
mod lyrics_versions_migration_test;
#[path = "../lyrics_vocal_migration_test.rs"]
mod lyrics_vocal_migration_test;
#[path = "../migration_albums_fake_gateway_test.rs"]
mod migration_albums_fake_gateway_test;
#[path = "../migration_artists_fake_gateway_test.rs"]
mod migration_artists_fake_gateway_test;
#[path = "../migration_batch_rate_limit_test.rs"]
mod migration_batch_rate_limit_test;
#[path = "../migration_collections_items_test.rs"]
mod migration_collections_items_test;
#[path = "../migration_delete_undo_guard_test.rs"]
mod migration_delete_undo_guard_test;
#[path = "../migration_engine_characterization_test.rs"]
mod migration_engine_characterization_test;
#[path = "../migration_item_kinds_upgrade_test.rs"]
mod migration_item_kinds_upgrade_test;
#[path = "../migration_items_index_and_id_reuse_test.rs"]
mod migration_items_index_and_id_reuse_test;
#[path = "../migration_items_pagination_test.rs"]
mod migration_items_pagination_test;
#[path = "../migration_job_scope_and_accounting_test.rs"]
mod migration_job_scope_and_accounting_test;
#[path = "../migration_journal_engine_test.rs"]
mod migration_journal_engine_test;
#[path = "../migration_lifecycle_0064_test.rs"]
mod migration_lifecycle_0064_test;
#[path = "../migration_preview_and_preflight_test.rs"]
mod migration_preview_and_preflight_test;
#[path = "../migration_resume_idempotency_test.rs"]
mod migration_resume_idempotency_test;
#[path = "../migration_review_fake_gateway_test.rs"]
mod migration_review_fake_gateway_test;
#[path = "../migration_schema_alignment_test.rs"]
mod migration_schema_alignment_test;
#[path = "../migration_service_mode_test.rs"]
mod migration_service_mode_test;
#[path = "../migration_source_service_scope_and_paging_test.rs"]
mod migration_source_service_scope_and_paging_test;
#[path = "../migration_template_roundtrip_test.rs"]
mod migration_template_roundtrip_test;
#[path = "../migration_unmatched_csv_export_test.rs"]
mod migration_unmatched_csv_export_test;
#[path = "../mirror_metadata_and_album_totals_0088_test.rs"]
mod mirror_metadata_and_album_totals_0088_test;
#[path = "../p01_advance_decision_0132_test.rs"]
mod p01_advance_decision_0132_test;
#[path = "../player_local_play_stats_0091_test.rs"]
mod player_local_play_stats_0091_test;
#[path = "../player_queue_ephemeral_migration_test.rs"]
mod player_queue_ephemeral_migration_test;
#[path = "../player_queue_persistence_0131_test.rs"]
mod player_queue_persistence_0131_test;
#[path = "../repair_merged_albums_0133_test.rs"]
mod repair_merged_albums_0133_test;
#[path = "../schema_alignment_audit_0085_test.rs"]
mod schema_alignment_audit_0085_test;
#[path = "../service_defaults_0139_migration_test.rs"]
mod service_defaults_0139_migration_test;
#[path = "../service_sync_settings_migration_test.rs"]
mod service_sync_settings_migration_test;
#[path = "../services_download_capability_migration_test.rs"]
mod services_download_capability_migration_test;
#[path = "../sqlx_migrations_integrity_test.rs"]
mod sqlx_migrations_integrity_test;
#[path = "../sync_run_schema_migration_test.rs"]
mod sync_run_schema_migration_test;
#[path = "../track_duplicate_dismissals_0165_test.rs"]
mod track_duplicate_dismissals_0165_test;
