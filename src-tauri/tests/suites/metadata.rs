//! Metadatos, etiquetas, portadas y enriquecimiento.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../animated_cover_pipeline_test.rs"]
mod animated_cover_pipeline_test;
#[path = "../artist_nocase_dedup_and_indexes_test.rs"]
mod artist_nocase_dedup_and_indexes_test;
#[path = "../artists_canonical_unification_test.rs"]
mod artists_canonical_unification_test;
#[path = "../artists_tags_roundtrip_test.rs"]
mod artists_tags_roundtrip_test;
#[path = "../audio_inspector_truncated_input_test.rs"]
mod audio_inspector_truncated_input_test;
#[path = "../batch_update_track_metadata_test.rs"]
mod batch_update_track_metadata_test;
#[path = "../compilation_artist_unification_test.rs"]
mod compilation_artist_unification_test;
#[path = "../compilation_flag_test.rs"]
mod compilation_flag_test;
#[path = "../compilation_various_artists_test.rs"]
mod compilation_various_artists_test;
#[path = "../compilations_fragmentation_unification_test.rs"]
mod compilations_fragmentation_unification_test;
#[path = "../country_alpha2_resolution_test.rs"]
mod country_alpha2_resolution_test;
#[path = "../country_tag_repair_command_test.rs"]
mod country_tag_repair_command_test;
#[path = "../cover_art_resolution_upgrade_test.rs"]
mod cover_art_resolution_upgrade_test;
#[path = "../cover_correct_per_track_test.rs"]
mod cover_correct_per_track_test;
#[path = "../credit_artists_carriage_return_purge_test.rs"]
mod credit_artists_carriage_return_purge_test;
#[path = "../disambiguation_repair_test.rs"]
mod disambiguation_repair_test;
#[path = "../download_tags_parity_test.rs"]
mod download_tags_parity_test;
#[path = "../enriched_file_tags_test.rs"]
mod enriched_file_tags_test;
#[path = "../enrichment_incremental_test.rs"]
mod enrichment_incremental_test;
#[path = "../enrichment_no_early_exit_test.rs"]
mod enrichment_no_early_exit_test;
#[path = "../enrichment_status_gate_test.rs"]
mod enrichment_status_gate_test;
#[path = "../exhaustive_enrichment_country_test.rs"]
mod exhaustive_enrichment_country_test;
#[path = "../exhaustive_enrichment_genre_test.rs"]
mod exhaustive_enrichment_genre_test;
#[path = "../exhaustive_enrichment_language_test.rs"]
mod exhaustive_enrichment_language_test;
#[path = "../facet_coverage_trace_test.rs"]
mod facet_coverage_trace_test;
#[path = "../facet_tags_roundtrip_test.rs"]
mod facet_tags_roundtrip_test;
#[path = "../featuring_and_appearances_test.rs"]
mod featuring_and_appearances_test;
#[path = "../flac_artifact_audit_test.rs"]
mod flac_artifact_audit_test;
#[path = "../flac_picture_compatibility_test.rs"]
mod flac_picture_compatibility_test;
#[path = "../genre_blacklist_no_false_positives_test.rs"]
mod genre_blacklist_no_false_positives_test;
#[path = "../genre_canonicalization_matrix_test.rs"]
mod genre_canonicalization_matrix_test;
#[path = "../genre_case_dedupe_test.rs"]
mod genre_case_dedupe_test;
#[path = "../genre_concatenation_rejection_test.rs"]
mod genre_concatenation_rejection_test;
#[path = "../genre_context_rejection_test.rs"]
mod genre_context_rejection_test;
#[path = "../genre_junk_rejection_test.rs"]
mod genre_junk_rejection_test;
#[path = "../genre_mood_rejection_test.rs"]
mod genre_mood_rejection_test;
#[path = "../grouping_tag_test.rs"]
mod grouping_tag_test;
#[path = "../isrc_normalizer_382_test.rs"]
mod isrc_normalizer_382_test;
#[path = "../language_tag_roundtrip_test.rs"]
mod language_tag_roundtrip_test;
#[path = "../library_metadata_edit_test.rs"]
mod library_metadata_edit_test;
#[path = "../m4a_cover_embedding_test.rs"]
mod m4a_cover_embedding_test;
#[path = "../mb_secondary_genres_style_test.rs"]
mod mb_secondary_genres_style_test;
#[path = "../mbid_validation_gate_test.rs"]
mod mbid_validation_gate_test;
#[path = "../media_type_from_mb_test.rs"]
mod media_type_from_mb_test;
#[path = "../metadata_audit_test.rs"]
mod metadata_audit_test;
#[path = "../metadata_enrichment_parity_test.rs"]
mod metadata_enrichment_parity_test;
#[path = "../metadata_parity_test.rs"]
mod metadata_parity_test;
#[path = "../metadata_review_ipc_test.rs"]
mod metadata_review_ipc_test;
#[path = "../metadata_score_alias_not_column_test.rs"]
mod metadata_score_alias_not_column_test;
#[path = "../metadata_score_weights_test.rs"]
mod metadata_score_weights_test;
#[path = "../multi_artist_vorbis_test.rs"]
mod multi_artist_vorbis_test;
#[path = "../multidisc_album_order_test.rs"]
mod multidisc_album_order_test;
#[path = "../multidisc_metadata_tags_test.rs"]
mod multidisc_metadata_tags_test;
#[path = "../multivalue_genre_normalization_test.rs"]
mod multivalue_genre_normalization_test;
#[path = "../musicbrainz_artist_credit_test.rs"]
mod musicbrainz_artist_credit_test;
#[path = "../musicbrainz_batch_enrichment_test.rs"]
mod musicbrainz_batch_enrichment_test;
#[path = "../musicbrainz_library_index_test.rs"]
mod musicbrainz_library_index_test;
#[path = "../musicbrainz_persistent_cache_test.rs"]
mod musicbrainz_persistent_cache_test;
#[path = "../musicbrainz_retropropagation_test.rs"]
mod musicbrainz_retropropagation_test;
#[path = "../physical_tag_inventory_test.rs"]
mod physical_tag_inventory_test;
#[path = "../redundant_remaster_strip_test.rs"]
mod redundant_remaster_strip_test;
#[path = "../release_upc_separation_test.rs"]
mod release_upc_separation_test;
#[path = "../residual_mojibake_test.rs"]
mod residual_mojibake_test;
#[path = "../social_metadata_backfill_test.rs"]
mod social_metadata_backfill_test;
#[path = "../symfonium_tag_parity_test.rs"]
mod symfonium_tag_parity_test;
#[path = "../track_identity_and_tagging_test.rs"]
mod track_identity_and_tagging_test;
#[path = "../version_derivation_and_search_test.rs"]
mod version_derivation_and_search_test;
#[path = "../whitespace_sanitization_test.rs"]
mod whitespace_sanitization_test;
