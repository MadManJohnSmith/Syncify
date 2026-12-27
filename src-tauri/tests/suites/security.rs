//! Confinamiento de ficheros, secretos, inyección y permisos.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.
// `common` se declara dentro de cada fichero que lo usa.
#![allow(clippy::duplicate_mod)]

#[path = "../animated_cover_security_test.rs"]
mod animated_cover_security_test;
#[path = "../asset_protocol_scope_test.rs"]
mod asset_protocol_scope_test;
#[path = "../auth_bridge_security_test.rs"]
mod auth_bridge_security_test;
#[path = "../capability_and_csp_security_test.rs"]
mod capability_and_csp_security_test;
#[path = "../crypto_key_storage_security_test.rs"]
mod crypto_key_storage_security_test;
#[path = "../dependency_manager_security_test.rs"]
mod dependency_manager_security_test;
#[path = "../file_confinement_security_test.rs"]
mod file_confinement_security_test;
#[path = "../log_redaction_test.rs"]
mod log_redaction_test;
#[path = "../plaintext_credentials_persistence_security_test.rs"]
mod plaintext_credentials_persistence_security_test;
#[path = "../profile_permissions_hardening_test.rs"]
mod profile_permissions_hardening_test;
#[path = "../qobuz_credentials_leak_test.rs"]
mod qobuz_credentials_leak_test;
#[path = "../secrets_isolation_security_test.rs"]
mod secrets_isolation_security_test;
#[path = "../sensitive_masking_and_logging_test.rs"]
mod sensitive_masking_and_logging_test;
#[path = "../ssrf_url_guard_security_test.rs"]
mod ssrf_url_guard_security_test;
#[path = "../staging_purge_traversal_test.rs"]
mod staging_purge_traversal_test;
#[path = "../tools_whitelist_test.rs"]
mod tools_whitelist_test;
#[path = "../update_track_metadata_sql_injection_test.rs"]
mod update_track_metadata_sql_injection_test;
#[path = "../update_track_metadata_sqli_security_test.rs"]
mod update_track_metadata_sqli_security_test;
#[path = "../webp_chunk_parser_security_test.rs"]
mod webp_chunk_parser_security_test;
#[path = "../write_text_file_path_traversal_security_test.rs"]
mod write_text_file_path_traversal_security_test;
