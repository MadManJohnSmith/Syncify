//! Pruebas de integración de `syncify-flac-writer`.
//!
//! Cada módulo es un fichero de `crates/syncify-flac-writer/tests/`.

#[path = "../flac_container_test.rs"]
mod flac_container_test;
#[path = "../flac_picture_dimensions_test.rs"]
mod flac_picture_dimensions_test;
#[path = "../flac_provider_text_test.rs"]
mod flac_provider_text_test;
#[path = "../flac_silence_trim_test.rs"]
mod flac_silence_trim_test;
#[path = "../flac_streaminfo_md5_test.rs"]
mod flac_streaminfo_md5_test;
