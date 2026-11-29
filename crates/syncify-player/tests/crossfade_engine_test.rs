//! Crossfade integrado en el motor (#137, P06): el ajuste persistido llega al
//! motor, que arma la mezcla al encadenar la siguiente pista. Backend simulado
//! con reloj virtual y WAV sintéticos: sin dispositivo, sin dormir, sin red.
//!
//! Congela:
//!   1. Con 0 s el encadenado es exactamente el gapless de #136.
//!   2. Con >0 s la pista actual cede el sitio al empezar su cola y la
//!      siguiente entra mezclada (estado `Armed` → `Mixing`).
//!   3. Seek, pausa y parada no disparan mezcla: un seek dentro de la cola la
//!      desarma; la pausa congela; `stop` lo limpia todo.
//!   4. Cualquier imposibilidad de mezclar degrada a gapless con motivo.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use syncify_player::crossfade::CrossfadeConfig;
use syncify_player::sim::{SimHandle, SimulatedBackend, VirtualClock};
use syncify_player::{CrossfadeState, EngineState, PlayerEngine};

fn sim_engine(clock: &VirtualClock) -> (PlayerEngine, SimHandle) {
    let backend = SimulatedBackend::new(clock.clone());
    let handle = backend.handle();
    (PlayerEngine::with_backend(Box::new(backend)), handle)
}

fn wav(dir: &Path, name: &str, rate: u32, seconds: f64) -> PathBuf {
    let path = dir.join(name);
    common::write_sine_wav(&path, rate, seconds);
    path
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn zero_seconds_keeps_the_gapless_chain() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::OFF);

    engine.load(&a, true).expect("load A");
    let log_before = handle.log().len();
    engine.prefetch_next(&b).expect("prefetch B");
    assert_eq!(
        handle.log()[log_before..].to_vec(),
        vec!["append", "set_volume(1)", "set_speed(1)"]
    );
    assert_eq!(engine.crossfade_state(), CrossfadeState::Off);

    // La saliente suena entera: el relevo llega en 1 s, no antes.
    clock.advance(ms(990));
    assert!(engine.poll_gapless().is_none());
    clock.advance(ms(20));
    assert_eq!(engine.poll_gapless().map(|t| t.path), Some(b));
    assert_eq!(engine.position(), ms(10));
    assert_eq!(engine.crossfade_state(), CrossfadeState::Off);
}

#[test]
fn enabled_crossfade_starts_the_next_track_at_the_tail_and_reports_mixing() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Armed { fade: ms(400) }
    );
    // Las dos pistas ocupan su sitio en la cola: no hay segundo dispositivo.
    assert_eq!(engine.state(), EngineState::Playing);

    clock.advance(ms(590));
    assert!(
        engine.poll_gapless().is_none(),
        "la cola de A aún no empieza"
    );
    clock.advance(ms(20));
    // En 0.6 s empieza la mezcla: el motor ya describe B, desde su inicio.
    assert_eq!(engine.poll_gapless().map(|t| t.path), Some(b.clone()));
    assert_eq!(engine.position(), ms(10));
    assert_eq!(engine.duration(), Some(Duration::from_secs(1)));
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Mixing { fade: ms(400) }
    );

    // Pasada la mezcla, B suena sola y el ajuste espera a la siguiente.
    clock.advance(ms(400));
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);
    assert_eq!(engine.state(), EngineState::Playing);
    clock.advance(ms(600));
    assert!(engine.track_ended());
}

#[test]
fn the_fade_never_exceeds_either_track() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let short = wav(dir.path(), "short.wav", 8000, 0.3);
    engine.set_crossfade(CrossfadeConfig::MAX);

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&short).expect("prefetch");
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Armed { fade: ms(300) }
    );
    clock.advance(ms(710));
    assert!(engine.poll_gapless().is_some());
}

#[test]
fn a_late_prefetch_shortens_the_fade_and_keeps_a_safety_margin() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(600)));

    engine.load(&a, true).expect("load A");
    clock.advance(ms(500));
    engine.prefetch_next(&b).expect("prefetch");
    // Empieza en 0.5 + margen de 0.25 s: quedan 0.25 s de mezcla.
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Armed { fade: ms(250) }
    );
}

#[test]
fn a_prefetch_at_the_very_end_falls_back_to_gapless() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::from_secs(5.0));

    engine.load(&a, true).expect("load A");
    clock.advance(ms(900));
    engine.prefetch_next(&b).expect("prefetch");
    assert!(matches!(
        engine.crossfade_state(),
        CrossfadeState::Gapless { .. }
    ));
    clock.advance(ms(90));
    assert!(engine.poll_gapless().is_none());
    clock.advance(ms(20));
    assert_eq!(engine.poll_gapless().map(|t| t.path), Some(b));
}

#[test]
fn mismatched_formats_fall_back_to_gapless() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 16000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch gapless");
    let CrossfadeState::Gapless { reason } = engine.crossfade_state() else {
        panic!("se esperaba gapless: {:?}", engine.crossfade_state());
    };
    assert!(reason.contains("share format"), "{reason}");
    clock.advance(ms(990));
    assert!(engine.poll_gapless().is_none());
    clock.advance(ms(20));
    assert_eq!(engine.poll_gapless().map(|t| t.path), Some(b));
}

#[test]
fn seek_into_the_tail_disarms_the_blend() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");

    // Un seek antes de la cola conserva la mezcla armada.
    engine.seek(ms(300)).expect("seek");
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Armed { fade: ms(400) }
    );

    // Un seek dentro de la cola no mezcla: A sigue hasta su final real.
    engine.seek(ms(800)).expect("seek");
    assert!(matches!(
        engine.crossfade_state(),
        CrossfadeState::Gapless { .. }
    ));
    assert_eq!(engine.position(), ms(800));
    clock.advance(ms(190));
    assert!(engine.poll_gapless().is_none());
    clock.advance(ms(20));
    assert_eq!(engine.poll_gapless().map(|t| t.path), Some(b));
    // La entrante no entra "mezclando".
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);
}

#[test]
fn seek_during_the_blend_ends_the_mix() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");
    clock.advance(ms(700));
    assert!(engine.poll_gapless().is_some());
    assert!(matches!(
        engine.crossfade_state(),
        CrossfadeState::Mixing { .. }
    ));
    engine.seek(ms(50)).expect("seek en B");
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);
    assert_eq!(engine.position(), ms(50));
}

#[test]
fn pause_freezes_the_armed_blend_without_starting_it() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");
    clock.advance(ms(300));
    engine.pause();
    clock.advance(Duration::from_secs(5));
    assert!(engine.poll_gapless().is_none());
    assert_eq!(engine.state(), EngineState::Paused);
    assert_eq!(
        engine.crossfade_state(),
        CrossfadeState::Armed { fade: ms(400) }
    );
    engine.resume().expect("resume");
    clock.advance(ms(310));
    assert!(engine.poll_gapless().is_some());
}

#[test]
fn disabling_while_armed_restores_the_gapless_transition() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");
    engine.set_crossfade(CrossfadeConfig::OFF);
    assert_eq!(engine.crossfade_state(), CrossfadeState::Off);
    clock.advance(ms(990));
    assert!(engine.poll_gapless().is_none(), "A suena entera");
    clock.advance(ms(20));
    assert!(engine.poll_gapless().is_some());
}

#[test]
fn stop_and_manual_load_clear_the_armed_blend() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let a = wav(dir.path(), "a.wav", 8000, 1.0);
    let b = wav(dir.path(), "b.wav", 8000, 1.0);
    engine.set_crossfade(CrossfadeConfig::new(ms(400)));

    engine.load(&a, true).expect("load A");
    engine.prefetch_next(&b).expect("prefetch B");
    // Salto manual: la carga nueva sustituye la cola sin mezclar.
    engine.load(&b, true).expect("load B");
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);
    clock.advance(ms(700));
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.position(), ms(700));

    engine.prefetch_next(&a).expect("prefetch A");
    engine.stop();
    assert_eq!(engine.crossfade_state(), CrossfadeState::Waiting);
    assert_eq!(engine.state(), EngineState::Stopped);
}
