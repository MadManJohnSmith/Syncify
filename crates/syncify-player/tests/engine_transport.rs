//! Transporte del motor contra el backend simulado: reloj virtual, sin audio
//! y sin red. Congela la semántica observable que Fase B va a mover.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use syncify_player::sim::{SimulatedBackend, VirtualClock};
use syncify_player::{EngineError, EngineState, PlayerEngine};

/// Motor con backend simulado y reloj compartido.
fn sim_engine(clock: &VirtualClock) -> PlayerEngine {
    PlayerEngine::with_backend(Box::new(SimulatedBackend::new(clock.clone())))
}

/// WAV de 1 segundo a 8 kHz (decodificación real mínima para el `load`).
fn one_second_wav(dir: &std::path::Path, name: &str) -> (PathBuf, f64) {
    let path = dir.join(name);
    let duration = common::write_sine_wav(&path, 8000, 1.0);
    (path, duration)
}

#[test]
fn load_reports_position_zero_and_state_per_autoplay() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (path, duration) = one_second_wav(dir.path(), "a.wav");

    for (autoplay, expected_state) in [(true, EngineState::Playing), (false, EngineState::Paused)] {
        let mut engine = sim_engine(&clock);
        let loaded = engine.load(&path, autoplay).expect("load");

        assert_eq!(loaded.path, path, "autoplay={autoplay}");
        assert_eq!(
            loaded.duration,
            Some(Duration::from_secs_f64(duration)),
            "autoplay={autoplay}"
        );
        assert_eq!(engine.state(), expected_state, "autoplay={autoplay}");
        assert_eq!(engine.position(), Duration::ZERO, "autoplay={autoplay}");
        assert_eq!(
            engine.duration(),
            Some(Duration::from_secs_f64(duration)),
            "autoplay={autoplay}"
        );
        assert_eq!(
            engine.loaded().map(|l| l.path.clone()),
            Some(path.clone()),
            "autoplay={autoplay}"
        );
        assert!(!engine.track_ended(), "autoplay={autoplay}");

        if !autoplay {
            // La restauración de sesión reanuda desde la posición 0.
            engine.resume().expect("resume");
            assert_eq!(engine.state(), EngineState::Playing);
        }
    }
}

/// Un paso de la tabla de transporte: avanza el reloj, pausa/reanuda, o solo
/// comprueba la posición (sin mover el reloj).
#[derive(Clone, Copy)]
enum Step {
    Advance(u64),
    Pause,
    Resume,
    ExpectPosition(u64),
}

#[test]
fn position_follows_the_clock_and_freezes_while_paused() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = one_second_wav(dir.path(), "a.wav");

    let cases: [(&str, &[Step]); 2] = [
        (
            "avance",
            &[
                Step::Advance(250),
                Step::ExpectPosition(250),
                Step::Advance(250),
                Step::ExpectPosition(500),
                Step::ExpectPosition(500),
            ],
        ),
        (
            "pausa y resume",
            &[
                Step::Advance(250),
                Step::Pause,
                Step::Advance(500),
                Step::ExpectPosition(250),
                Step::Resume,
                Step::Advance(250),
                Step::ExpectPosition(500),
            ],
        ),
    ];

    for (label, steps) in cases {
        let clock = VirtualClock::new();
        let mut engine = sim_engine(&clock);
        engine.load(&path, true).expect("load");

        for step in steps {
            match step {
                Step::Advance(ms) => clock.advance(Duration::from_millis(*ms)),
                Step::Pause => engine.pause(),
                Step::Resume => engine.resume().expect("resume"),
                Step::ExpectPosition(ms) => {
                    assert_eq!(engine.position(), Duration::from_millis(*ms), "{label}")
                }
            }
        }
        assert_eq!(engine.state(), EngineState::Playing, "{label}");
    }
}

#[test]
fn rate_multiplies_virtual_position() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let mut engine = sim_engine(&clock);
    let (path, _) = one_second_wav(dir.path(), "a.wav");
    engine.load(&path, true).expect("load");

    engine.set_rate(2.0);
    clock.advance(Duration::from_millis(250));
    assert!(
        (engine.position().as_secs_f64() - 0.5).abs() < 1e-6,
        "position {}",
        engine.position().as_secs_f64()
    );

    // Volver a ritmo normal recupera el avance unitario desde la posición actual.
    engine.set_rate(1.0);
    clock.advance(Duration::from_millis(250));
    assert!(
        (engine.position().as_secs_f64() - 0.75).abs() < 1e-6,
        "position {}",
        engine.position().as_secs_f64()
    );
}

/// Cómo se llega al final de la pista: por reproducción natural o por seek.
#[derive(Clone, Copy)]
enum ReachEnd {
    Eof,
    SeekPastEnd,
}

#[test]
fn reaching_the_end_leaves_stopped_and_a_frozen_position() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (path, duration) = one_second_wav(dir.path(), "a.wav");

    for reach in [ReachEnd::Eof, ReachEnd::SeekPastEnd] {
        let mut engine = sim_engine(&clock);
        match reach {
            ReachEnd::Eof => {
                engine.load(&path, true).expect("load");

                clock.advance(Duration::from_secs_f64(duration));
                assert_eq!(engine.state(), EngineState::Stopped);
                assert!(engine.track_ended());
                // La posición se congela en el final, aunque el reloj siga corriendo.
                clock.advance(Duration::from_secs(10));
                assert_eq!(engine.position(), Duration::from_secs_f64(duration));
                assert!(engine.track_ended());

                // `stop()` descarga la pista: el fin ya no está reportado.
                engine.stop();
                assert!(!engine.track_ended());
                assert!(engine.loaded().is_none());
            }
            ReachEnd::SeekPastEnd => {
                engine.load(&path, false).expect("load paused");

                engine.seek(Duration::from_secs_f64(0.4)).expect("seek");
                assert_eq!(engine.position(), Duration::from_secs_f64(0.4));
                // Seek en pausa no reanuda.
                assert_eq!(engine.state(), EngineState::Paused);

                // Fuera de rango se acota a la duración de la pista. Buscar (o acotarse)
                // al último instante consume la fuente: la pista queda terminada, igual
                // que en rodio (fin natural, no `stop()`).
                engine.seek(Duration::from_secs(30)).expect("seek");
                assert_eq!(engine.position(), Duration::from_secs_f64(duration));
                assert_eq!(engine.state(), EngineState::Stopped);
                assert!(engine.track_ended());

                // La posición queda congelada también en el final alcanzado por seek.
                clock.advance(Duration::from_secs(10));
                assert_eq!(engine.position(), Duration::from_secs_f64(duration));
            }
        }
    }
}

#[test]
fn fresh_and_stopped_engine_report_nothing_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (path, _) = one_second_wav(dir.path(), "a.wav");

    // (estado del motor, destino del seek que debe fallar)
    for (after_stop, seek_target) in [(false, Duration::from_secs(1)), (true, Duration::ZERO)] {
        let mut engine = sim_engine(&clock);
        if after_stop {
            engine.load(&path, false).expect("load");
            engine.stop();
        }

        assert_eq!(engine.state(), EngineState::Stopped);
        assert_eq!(engine.duration(), None);
        assert!(engine.loaded().is_none());
        assert!(matches!(engine.resume(), Err(EngineError::NothingLoaded)));
        assert!(matches!(
            engine.seek(seek_target),
            Err(EngineError::NothingLoaded)
        ));

        if !after_stop {
            assert_eq!(engine.position(), Duration::ZERO);
            assert!(!engine.track_ended());
            // `toggle` sin pista es un no-op.
            engine.toggle();
            assert_eq!(engine.state(), EngineState::Stopped);
        }
    }
}

#[test]
fn volume_and_rate_are_reapplied_on_every_load() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let backend = SimulatedBackend::new(clock.clone());
    let handle = backend.handle();
    let mut engine = PlayerEngine::with_backend(Box::new(backend));
    let (first, _) = one_second_wav(dir.path(), "a.wav");
    let (second, _) = one_second_wav(dir.path(), "b.wav");

    engine.set_volume(0.5);
    engine.set_rate(1.5);
    engine.load(&first, false).expect("load 1");
    engine.load(&second, true).expect("load 2");

    // El motor conserva los valores entre cargas…
    assert_eq!(engine.volume(), 0.5);
    assert_eq!(engine.rate(), 1.5);
    assert_eq!(handle.speed(), 1.5);
    // …y el registro del backend congela la coreografía completa de `load`:
    // stop → [pause] → append → set_volume → set_speed → try_seek(0) → [play].
    assert_eq!(
        handle.log(),
        vec![
            "set_volume(0.5)",
            "set_speed(1.5)",
            "stop",
            "pause",
            "append",
            "set_volume(0.5)",
            "set_speed(1.5)",
            "try_seek(0)",
            "stop",
            "append",
            "set_volume(0.5)",
            "set_speed(1.5)",
            "try_seek(0)",
            "play",
        ]
    );
}

#[test]
fn load_missing_file_returns_file_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let mut engine = sim_engine(&clock);

    let err = engine
        .load(&dir.path().join("no-existe.wav"), true)
        .expect_err("missing file");
    assert!(matches!(err, EngineError::FileNotFound));
    assert_eq!(engine.state(), EngineState::Stopped);

    // El motor sigue utilizable tras el error.
    let (path, _) = one_second_wav(dir.path(), "a.wav");
    engine.load(&path, true).expect("load after error");
    assert_eq!(engine.state(), EngineState::Playing);
}

#[test]
fn volume_and_rate_inputs_are_sanitized() {
    let clock = VirtualClock::new();
    let mut engine = sim_engine(&clock);

    engine.set_volume(-1.0);
    assert_eq!(engine.volume(), 0.0);
    engine.set_volume(0.75);
    assert_eq!(engine.volume(), 0.75);

    engine.set_rate(0.0);
    assert_eq!(engine.rate(), 1.0);
    engine.set_rate(-2.0);
    assert_eq!(engine.rate(), 1.0);
    engine.set_rate(f32::NAN);
    assert_eq!(engine.rate(), 1.0);
    engine.set_rate(1.25);
    assert_eq!(engine.rate(), 1.25);
}
