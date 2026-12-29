//! Playlists: modelo local, importación, conflictos y envío.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../playlist_conflict_modes_test.rs"]
mod playlist_conflict_modes_test;
#[path = "../playlist_conflict_ui_contract_test.rs"]
mod playlist_conflict_ui_contract_test;
#[path = "../playlist_crud_local_delete_test.rs"]
mod playlist_crud_local_delete_test;
#[path = "../playlist_dates_and_names_regression_test.rs"]
mod playlist_dates_and_names_regression_test;
#[path = "../playlist_dedup_and_reorder_test.rs"]
mod playlist_dedup_and_reorder_test;
#[path = "../playlist_duplicate_tracks_preservation_test.rs"]
mod playlist_duplicate_tracks_preservation_test;
#[path = "../playlist_file_import_test.rs"]
mod playlist_file_import_test;
#[path = "../playlist_identity_and_collision_test.rs"]
mod playlist_identity_and_collision_test;
#[path = "../playlist_library_s201_test.rs"]
mod playlist_library_s201_test;
#[path = "../playlist_local_model_migration_test.rs"]
mod playlist_local_model_migration_test;
#[path = "../playlist_migration_test.rs"]
mod playlist_migration_test;
#[path = "../playlist_occurrences_pl02_test.rs"]
mod playlist_occurrences_pl02_test;
#[path = "../playlist_position_recompact_test.rs"]
mod playlist_position_recompact_test;
#[path = "../playlist_pull_tombstones_test.rs"]
mod playlist_pull_tombstones_test;
#[path = "../playlist_push_ui_contract_test.rs"]
mod playlist_push_ui_contract_test;
#[path = "../playlist_track_count_reconcile_test.rs"]
mod playlist_track_count_reconcile_test;
#[path = "../playlist_track_count_recount_test.rs"]
mod playlist_track_count_recount_test;
#[path = "../playlist_tracks_ipc_test.rs"]
mod playlist_tracks_ipc_test;
#[path = "../playlist_wp11_qa_test.rs"]
mod playlist_wp11_qa_test;
#[path = "../qobuz_playlist_arm_characterization_test.rs"]
mod qobuz_playlist_arm_characterization_test;
#[path = "../s189_sync_playlists_aggregate_test.rs"]
mod s189_sync_playlists_aggregate_test;
#[path = "../smart_playlists_persistence_test.rs"]
mod smart_playlists_persistence_test;
#[path = "../soundcloud_playlists_client_test.rs"]
mod soundcloud_playlists_client_test;
#[path = "../symfonium_visibility_contract_test.rs"]
mod symfonium_visibility_contract_test;
#[path = "../sync_album_playlist_persistence_test.rs"]
mod sync_album_playlist_persistence_test;
#[path = "../tidal_mix_import_test.rs"]
mod tidal_mix_import_test;
