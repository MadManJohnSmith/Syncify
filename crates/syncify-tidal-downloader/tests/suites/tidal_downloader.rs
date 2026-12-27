//! Pruebas de integración de `syncify-tidal-downloader`.
//!
//! Cada módulo es un fichero de `crates/syncify-tidal-downloader/tests/`.

#[path = "../dash_segment_limit_test.rs"]
mod dash_segment_limit_test;
#[path = "../dash_sequential_payload_test.rs"]
mod dash_sequential_payload_test;
#[path = "../header_validation_test.rs"]
mod header_validation_test;
#[path = "../lossless_arrival_test.rs"]
mod lossless_arrival_test;
