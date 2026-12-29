//! Cola de descargas, trabajos, progreso y recuperación.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../batch_preflight_bulk_enqueue_test.rs"]
mod batch_preflight_bulk_enqueue_test;
#[path = "../download_job_state_test.rs"]
mod download_job_state_test;
#[path = "../download_jobs_test.rs"]
mod download_jobs_test;
#[path = "../download_progress_event_contract_test.rs"]
mod download_progress_event_contract_test;
#[path = "../download_progress_stream_test.rs"]
mod download_progress_stream_test;
#[path = "../download_queue_recovery_test.rs"]
mod download_queue_recovery_test;
#[path = "../download_recovery_measured_audio_test.rs"]
mod download_recovery_measured_audio_test;
#[path = "../embed_preferences_worker_guard_test.rs"]
mod embed_preferences_worker_guard_test;
#[path = "../enqueue_100_selected_test.rs"]
mod enqueue_100_selected_test;
#[path = "../enqueue_quality_normalization_test.rs"]
mod enqueue_quality_normalization_test;
#[path = "../enrichment_worker_test.rs"]
mod enrichment_worker_test;
#[path = "../error_taxonomy_retry_policy_test.rs"]
mod error_taxonomy_retry_policy_test;
#[path = "../operation_recovery_fault_injection_test.rs"]
mod operation_recovery_fault_injection_test;
#[path = "../operation_recovery_staging_test.rs"]
mod operation_recovery_staging_test;
#[path = "../preflight_skip_reasons_test.rs"]
mod preflight_skip_reasons_test;
#[path = "../qa_wp12_downloads_test.rs"]
mod qa_wp12_downloads_test;
#[path = "../queue_audit_and_guardrails_test.rs"]
mod queue_audit_and_guardrails_test;
#[path = "../queue_concurrency_and_reconciliation_test.rs"]
mod queue_concurrency_and_reconciliation_test;
#[path = "../queue_download_preflight_test.rs"]
mod queue_download_preflight_test;
#[path = "../queue_downloads_job_lifecycle_test.rs"]
mod queue_downloads_job_lifecycle_test;
#[path = "../queue_failure_route_test.rs"]
mod queue_failure_route_test;
#[path = "../queue_global_progress_test.rs"]
mod queue_global_progress_test;
#[path = "../queue_source_resolution_test.rs"]
mod queue_source_resolution_test;
#[path = "../queue_state_transition_test.rs"]
mod queue_state_transition_test;
#[path = "../recovery_responsiveness_test.rs"]
mod recovery_responsiveness_test;
#[path = "../recovery_startup_reconciliation_test.rs"]
mod recovery_startup_reconciliation_test;
#[path = "../retry_failed_skips_terminal_test.rs"]
mod retry_failed_skips_terminal_test;
#[path = "../sync_run_interrupted_recovery_test.rs"]
mod sync_run_interrupted_recovery_test;
#[path = "../url_import_atomic_edition_test.rs"]
mod url_import_atomic_edition_test;
#[path = "../url_import_queue_test.rs"]
mod url_import_queue_test;
#[path = "../worker_qobuz_service_characterization_test.rs"]
mod worker_qobuz_service_characterization_test;
