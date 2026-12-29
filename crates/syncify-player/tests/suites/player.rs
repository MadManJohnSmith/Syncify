//! Pruebas de integración de `syncify-player`.
//!
//! Cada módulo es un fichero de `crates/syncify-player/tests/`.
// `common` se declara dentro de cada fichero que lo usa.
#![allow(clippy::duplicate_mod)]

#[path = "../agc_test.rs"]
mod agc_test;
#[path = "../crossfade_engine_test.rs"]
mod crossfade_engine_test;
#[path = "../crossfade_test.rs"]
mod crossfade_test;
#[path = "../engine_eq.rs"]
mod engine_eq;
#[path = "../engine_gain.rs"]
mod engine_gain;
#[path = "../engine_synthetic_audio.rs"]
mod engine_synthetic_audio;
#[path = "../engine_transport.rs"]
mod engine_transport;
#[path = "../eq_test.rs"]
mod eq_test;
#[path = "../gain_test.rs"]
mod gain_test;
#[path = "../gapless_test.rs"]
mod gapless_test;
#[path = "../output_device_test.rs"]
mod output_device_test;
#[path = "../output_sample_rate_test.rs"]
mod output_sample_rate_test;
#[path = "../prepared_load.rs"]
mod prepared_load;
