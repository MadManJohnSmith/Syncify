//! Cuentas, credenciales y puentes de inicio de sesión.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../a1_deezer_init_verdict_test.rs"]
mod a1_deezer_init_verdict_test;
#[path = "../account_credential_refresh_test.rs"]
mod account_credential_refresh_test;
#[path = "../account_credential_state_ipc_test.rs"]
mod account_credential_state_ipc_test;
#[path = "../account_credentials_ipc_hygiene_test.rs"]
mod account_credentials_ipc_hygiene_test;
#[path = "../account_failure_pause_test.rs"]
mod account_failure_pause_test;
#[path = "../account_identity_refresh_test.rs"]
mod account_identity_refresh_test;
#[path = "../account_lifecycle_test.rs"]
mod account_lifecycle_test;
#[path = "../account_login_artifact_save_test.rs"]
mod account_login_artifact_save_test;
#[path = "../account_logout_test.rs"]
mod account_logout_test;
#[path = "../account_pause_ipc_test.rs"]
mod account_pause_ipc_test;
#[path = "../account_reconnect_dedup_test.rs"]
mod account_reconnect_dedup_test;
#[path = "../account_refresh_wiring_test.rs"]
mod account_refresh_wiring_test;
#[path = "../account_wp19_test.rs"]
mod account_wp19_test;
#[path = "../accounts_auth_status_test.rs"]
mod accounts_auth_status_test;
#[path = "../auth_bridge_json_error_preserved_test.rs"]
mod auth_bridge_json_error_preserved_test;
#[path = "../bridges_client_test.rs"]
mod bridges_client_test;
#[path = "../multi_account_auth_test.rs"]
mod multi_account_auth_test;
#[path = "../notification_auth_state_test.rs"]
mod notification_auth_state_test;
#[path = "../provider_adapters_test.rs"]
mod provider_adapters_test;
#[path = "../provider_gateway_test.rs"]
mod provider_gateway_test;
#[path = "../qobuz_account_identity_test.rs"]
mod qobuz_account_identity_test;
#[path = "../qobuz_auth_persistence_test.rs"]
mod qobuz_auth_persistence_test;
#[path = "../qobuz_s186_sync_credentials_test.rs"]
mod qobuz_s186_sync_credentials_test;
#[path = "../service_import_credentials_test.rs"]
mod service_import_credentials_test;
#[path = "../soundcloud_likes_quota_test.rs"]
mod soundcloud_likes_quota_test;
#[path = "../spotify_429_bounded_retry_test.rs"]
mod spotify_429_bounded_retry_test;
#[path = "../spotify_oauth_state_test.rs"]
mod spotify_oauth_state_test;
#[path = "../tidal_s185_auth_persistence_test.rs"]
mod tidal_s185_auth_persistence_test;
