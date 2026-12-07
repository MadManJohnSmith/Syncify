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

/// Tabla de acortado del fade: pista corta, prefetch tardío y prefetch al
/// final. El fade nunca supera a ninguna de las dos pistas; un prefetch
/// tardío conserva el margen de seguridad y uno al final degrada a gapless.
#[test]
fn the_fade_is_shortened_to_fit_and_falls_back_to_gapless_when_it_cannot() {
    enum Expected {
        Armed(Duration),
        Gapless,
    }
    enum Poll {
        None,
        Some,
        Handoff,
    }

    #[allow(clippy::type_complexity)]
    let cases: [(
        &str,
        CrossfadeConfig,
        f64,
        Duration,
        Expected,
        &[(u64, Poll)],
    ); 3] = [
        (
            "pista corta: el fade no supera la duración de la entrante",
            CrossfadeConfig::MAX,
            0.3,
            ms(0),
            Expected::Armed(ms(300)),
            &[(710, Poll::Some)],
        ),
        (
            "prefetch tardío: acorta el fade y conserva el margen",
            CrossfadeConfig::new(ms(600)),
            1.0,
            ms(500),
            Expected::Armed(ms(250)),
            &[],
        ),
        (
            "prefetch al final: sin sitio, gapless",
            CrossfadeConfig::from_secs(5.0),
            1.0,
            ms(900),
            Expected::Gapless,
            &[(90, Poll::None), (20, Poll::Handoff)],
        ),
    ];

    for (name, fade, incoming_seconds, before_prefetch, expected, steps) in cases {
        let dir = tempfile::tempdir().unwrap();
        let clock = VirtualClock::new();
        let (mut engine, _handle) = sim_engine(&clock);
        let a = wav(dir.path(), "a.wav", 8000, 1.0);
        let b = wav(dir.path(), "b.wav", 8000, incoming_seconds);
        engine.set_crossfade(fade);
        engine.load(&a, true).expect("load A");
        clock.advance(before_prefetch);
        engine.prefetch_next(&b).expect("prefetch");

        match expected {
            Expected::Armed(fade) => assert_eq!(
                engine.crossfade_state(),
                CrossfadeState::Armed { fade },
                "{name}"
            ),
            Expected::Gapless => assert!(
                matches!(engine.crossfade_state(), CrossfadeState::Gapless { .. }),
                "{name}: {:?}",
                engine.crossfade_state()
            ),
        }

        for (advance, poll) in steps {
            clock.advance(ms(*advance));
            match poll {
                Poll::None => assert!(engine.poll_gapless().is_none(), "{name}"),
                Poll::Some => assert!(engine.poll_gapless().is_some(), "{name}"),
                Poll::Handoff => assert_eq!(
                    engine.poll_gapless().map(|t| t.path),
                    Some(b.clone()),
                    "{name}"
                ),
            }
        }
    }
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

/// Tabla de reseteos: desactivar, stop y una carga manual limpian el blend
/// armado (desactivar vuelve al encadenado gapless; stop y carga manual dejan
/// el estado en `Waiting`).
#[test]
fn disabling_stopping_or_loading_manually_clears_the_armed_blend() {
    enum Reset {
        Disable,
        ManualLoad,
        Stop,
    }

    let cases = [
        ("desactivar", Reset::Disable, CrossfadeState::Off),
        ("carga manual", Reset::ManualLoad, CrossfadeState::Waiting),
        ("stop", Reset::Stop, CrossfadeState::Waiting),
    ];

    for (name, reset, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let clock = VirtualClock::new();
        let (mut engine, _handle) = sim_engine(&clock);
        let a = wav(dir.path(), "a.wav", 8000, 1.0);
        let b = wav(dir.path(), "b.wav", 8000, 1.0);
        engine.set_crossfade(CrossfadeConfig::new(ms(400)));

        engine.load(&a, true).expect("load A");
        engine.prefetch_next(&b).expect("prefetch B");
        assert_eq!(
            engine.crossfade_state(),
            CrossfadeState::Armed { fade: ms(400) },
            "{name}"
        );

        match reset {
            Reset::Disable => {
                engine.set_crossfade(CrossfadeConfig::OFF);
                assert_eq!(engine.crossfade_state(), expected, "{name}");
                clock.advance(ms(990));
                assert!(engine.poll_gapless().is_none(), "{name}: A suena entera");
                clock.advance(ms(20));
                assert!(engine.poll_gapless().is_some(), "{name}");
            }
            Reset::ManualLoad => {
                // La carga nueva sustituye la cola sin mezclar.
                engine.load(&b, true).expect("load B");
                assert_eq!(engine.crossfade_state(), expected, "{name}");
                clock.advance(ms(700));
                assert_eq!(engine.state(), EngineState::Playing, "{name}");
                assert_eq!(engine.position(), ms(700), "{name}");
            }
            Reset::Stop => {
                engine.stop();
                assert_eq!(engine.crossfade_state(), expected, "{name}");
                assert_eq!(engine.state(), EngineState::Stopped, "{name}");
            }
        }
    }
}
