//! Pruebas contra servicios, credenciales o ficheros reales. Casi todas ignoradas por defecto.
//!
//! Cada módulo es un fichero de `src-tauri/tests/`; ver `tests/README.md`.

#[path = "../batch_100_pilot_test.rs"]
mod batch_100_pilot_test;
#[path = "../live_network_pilot_10_audit.rs"]
mod live_network_pilot_10_audit;
#[path = "../live_network_pilot_20_audit.rs"]
mod live_network_pilot_20_audit;
#[path = "../s161_live_network_test.rs"]
mod s161_live_network_test;
#[path = "../s164_fresh_import_test.rs"]
mod s164_fresh_import_test;
#[path = "../s167_live_execution_50_audit.rs"]
mod s167_live_execution_50_audit;
#[path = "../s167_live_preflight_50_audit.rs"]
mod s167_live_preflight_50_audit;
#[path = "../s197_live_isrc_resolution_test.rs"]
mod s197_live_isrc_resolution_test;
#[path = "../streaming_live.rs"]
mod streaming_live;
#[path = "../tidal_native_lyrics_live_test.rs"]
mod tidal_native_lyrics_live_test;
