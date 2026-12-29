//! Biblioteca, duplicados, reparación y copias de seguridad.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../album_total_tracks_recalculation_test.rs"]
mod album_total_tracks_recalculation_test;
#[path = "../backup_manifest_v2_test.rs"]
mod backup_manifest_v2_test;
#[path = "../backup_restore_e2e_test.rs"]
mod backup_restore_e2e_test;
#[path = "../dashboard_health_e2e_test.rs"]
mod dashboard_health_e2e_test;
#[path = "../dashboard_unified_snapshot_contract_test.rs"]
mod dashboard_unified_snapshot_contract_test;
#[path = "../decision_retention_test.rs"]
mod decision_retention_test;
#[path = "../duplicate_resolution_safety_test.rs"]
mod duplicate_resolution_safety_test;
#[path = "../duplicates_fuzzy_pairs_scale_test.rs"]
mod duplicates_fuzzy_pairs_scale_test;
#[path = "../duplicates_level2_3_merge_test.rs"]
mod duplicates_level2_3_merge_test;
#[path = "../favorite_push_test.rs"]
mod favorite_push_test;
#[path = "../full_catalog_on_demand_test.rs"]
mod full_catalog_on_demand_test;
#[path = "../integrity_audit_e2e_test.rs"]
mod integrity_audit_e2e_test;
#[path = "../library_actions_test.rs"]
mod library_actions_test;
#[path = "../library_albums_test.rs"]
mod library_albums_test;
#[path = "../library_artists_test.rs"]
mod library_artists_test;
#[path = "../library_first_page_counts_test.rs"]
mod library_first_page_counts_test;
#[path = "../library_membership_test.rs"]
mod library_membership_test;
#[path = "../library_query_search_test.rs"]
mod library_query_search_test;
#[path = "../library_query_shape_test.rs"]
mod library_query_shape_test;
#[path = "../library_query_test.rs"]
mod library_query_test;
#[path = "../library_reconciliation_safety_gate_test.rs"]
mod library_reconciliation_safety_gate_test;
#[path = "../library_reconciliation_test.rs"]
mod library_reconciliation_test;
#[path = "../library_source_availability_test.rs"]
mod library_source_availability_test;
#[path = "../library_track_detail_test.rs"]
mod library_track_detail_test;
#[path = "../queries_consistency_test.rs"]
mod queries_consistency_test;
#[path = "../repair_history_audit_test.rs"]
mod repair_history_audit_test;
#[path = "../repair_integrity_guardrail_test.rs"]
mod repair_integrity_guardrail_test;
#[path = "../reset_database_test.rs"]
mod reset_database_test;
#[path = "../storage_cache_invalidation_test.rs"]
mod storage_cache_invalidation_test;
#[path = "../track_duplicates_ipc_contract_test.rs"]
mod track_duplicates_ipc_contract_test;
#[path = "../uuid_rename_revert_test.rs"]
mod uuid_rename_revert_test;
