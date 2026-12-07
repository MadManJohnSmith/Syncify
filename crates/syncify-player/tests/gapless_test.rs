//! Gapless (#136, P05): el motor precarga la pista siguiente y la encadena en
//! el mismo sink, sin silencio ni reapertura del dispositivo. Audio sintético
//! y backend simulado con reloj virtual: ninguna prueba espera audio real.
//!
//! Congela:
//!   1. `prefetch_next` encola la siguiente sin `stop` ni `play` extra: no hay
//!      corte de transporte ni reinicio del backend.
//!   2. Al cruzar el final, `poll_gapless` cambia `loaded`/`duration`/`state`
//!      a la nueva pista y la posición arranca en 0, sin hueco.
//!   3. Un prefetch fallido no toca la pista actual ni la cola: se publica el
//!      fallo honesto y el fin natural sigue su curso.
//!   4. Seek, pausa y stop conservan su semántica con una pista encadenada.
//!   5. El mismo camino sirve para un fichero local y para la caché local de
//!      un stream (el motor solo ve un fichero decodificable).

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use syncify_player::sim::{SimHandle, SimulatedBackend, VirtualClock};
use syncify_player::{EngineError, EngineState, GaplessState, PlayerEngine};

/// Motor con backend simulado, reloj compartido y asa para interrogar el log.
fn sim_engine(clock: &VirtualClock) -> (PlayerEngine, SimHandle) {
    let backend = SimulatedBackend::new(clock.clone());
    let handle = backend.handle();
    (PlayerEngine::with_backend(Box::new(backend)), handle)
}

/// WAV sintético de un segundo (decodificación real mínima para el `load`).
fn one_second_wav(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    common::write_sine_wav(&path, 8000, 1.0);
    path
}

#[test]
fn prefetch_chains_the_next_track_without_stopping_the_backend() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, handle) = sim_engine(&clock);
    let first = one_second_wav(dir.path(), "a.wav");
    let second = one_second_wav(dir.path(), "b.wav");

    engine.load(&first, true).expect("load A");
    clock.advance(Duration::from_millis(200));
    let log_before = handle.log().len();

    engine.prefetch_next(&second).expect("prefetch B");

    // La coreografía del prefetch es append + reaplicar volumen/ritmo. Ni
    // `stop` ni `play`: el dispositivo y el sink siguen vivos y sin pausa.
    let prefetch_log = handle.log()[log_before..].to_vec();
    assert_eq!(
        prefetch_log,
        vec![
            "append".to_string(),
            "set_volume(1)".to_string(),
            "set_speed(1)".to_string()
        ]
    );
    assert_eq!(
        engine.gapless_state(),
        GaplessState::Queued {
            path: second.clone()
        }
    );
    assert_eq!(engine.loaded().map(|l| l.path.clone()), Some(first.clone()));
    // Dos fuentes en cola: todavía no hay fin de pista.
    assert_eq!(engine.state(), EngineState::Playing);
    assert!(!engine.track_ended());

    // A mitad de la primera: nada ha cambiado para el observador.
    clock.advance(Duration::from_millis(500));
    assert!(engine.poll_gapless().is_none());
    assert_eq!(engine.loaded().map(|l| l.path.clone()), Some(first.clone()));
    assert_eq!(engine.position(), Duration::from_millis(700));

    // Cruzado el final, el mismo sink sirve la segunda desde 0, sin hueco.
    clock.advance(Duration::from_millis(600));
    let advanced = engine.poll_gapless().expect("relevo gapless");
    assert_eq!(advanced.path, second);
    assert_eq!(
        engine.loaded().map(|l| l.path.clone()),
        Some(second.clone())
    );
    assert_eq!(engine.duration(), Some(Duration::from_secs(1)));
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.position(), Duration::from_millis(300));
    assert_eq!(engine.gapless_state(), GaplessState::Idle);
}

#[test]
fn prefetch_failure_is_honest_and_does_not_break_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, handle) = sim_engine(&clock);
    let first = one_second_wav(dir.path(), "a.wav");
    let second = one_second_wav(dir.path(), "b.wav");
    let missing = dir.path().join("no-existe.wav");

    engine.load(&first, true).expect("load A");
    clock.advance(Duration::from_millis(100));
    let log_before = handle.log().len();

    let err = engine.prefetch_next(&missing).expect_err("prefetch falla");
    assert!(matches!(err, EngineError::FileNotFound));
    // El fallo no tocó el backend: la pista actual sigue sonando sin cortes.
    assert_eq!(handle.log()[log_before..], Vec::<String>::new());
    assert_eq!(engine.loaded().map(|l| l.path.clone()), Some(first.clone()));
    assert_eq!(engine.state(), EngineState::Playing);
    assert!(matches!(
        engine.gapless_state(),
        GaplessState::Failed { .. }
    ));

    // Fin natural sin siguiente encadenada: hueco honesto (track_ended) y el
    // motor sigue aceptando una carga nueva: la cola no quedó rota.
    clock.advance(Duration::from_secs(2));
    assert!(engine.track_ended());
    assert_eq!(engine.state(), EngineState::Stopped);
    engine.load(&second, true).expect("la cola sigue viva");
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.gapless_state(), GaplessState::Idle);
}

#[test]
fn prefetch_accepts_the_local_cache_of_a_stream() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let first = one_second_wav(dir.path(), "a.wav");
    // La caché de streaming es un fichero local con nombre y extensión de la
    // fuente; el motor solo exige que symphonia lo decodifique.
    let stream_cache = dir.path().join("track-2-qobuz-16bit-44100.flac");
    common::write_sine_wav(&stream_cache, 8000, 1.0);

    engine.load(&first, true).expect("load A");
    engine
        .prefetch_next(&stream_cache)
        .expect("prefetch de la caché del stream");

    clock.advance(Duration::from_secs(1));
    let advanced = engine.poll_gapless().expect("relevo desde la caché");
    assert_eq!(advanced.path, stream_cache);
    assert_eq!(engine.duration(), Some(Duration::from_secs(1)));
    // La duración se deriva del audio real, no del nombre del fichero.
    assert!(advanced.duration.is_some());
}

#[test]
fn chained_track_interactions() {
    fn seek_pause_and_stop_keep_their_semantics(dir: &Path, clock: &VirtualClock) {
        let (mut engine, _handle) = sim_engine(clock);
        let first = one_second_wav(dir, "a.wav");
        let second = one_second_wav(dir, "b.wav");

        engine.load(&first, true).expect("load A");
        engine.prefetch_next(&second).expect("prefetch B");

        // La pausa congela la pista actual y no adelanta la encadenada.
        clock.advance(Duration::from_millis(400));
        engine.pause();
        clock.advance(Duration::from_secs(2));
        assert_eq!(engine.state(), EngineState::Paused);
        assert_eq!(engine.position(), Duration::from_millis(400));
        assert!(engine.loaded().is_some());
        assert!(!engine.track_ended());

        // El seek mueve la pista actual; la siguiente sigue encolada.
        engine.seek(Duration::from_millis(200)).expect("seek");
        assert_eq!(engine.position(), Duration::from_millis(200));
        assert!(matches!(
            engine.gapless_state(),
            GaplessState::Queued { .. }
        ));

        engine.resume().expect("resume");
        clock.advance(Duration::from_millis(900));
        assert!(engine.poll_gapless().is_some(), "el encadenado sigue vivo");
        assert_eq!(
            engine.loaded().map(|l| l.path.clone()),
            Some(second.clone())
        );

        // `stop` descarta también la fuente encadenada.
        engine.stop();
        assert_eq!(engine.state(), EngineState::Stopped);
        assert_eq!(engine.gapless_state(), GaplessState::Idle);
        assert!(matches!(
            engine.prefetch_next(&second),
            Err(EngineError::NothingLoaded)
        ));
        assert!(engine.loaded().is_none());
    }

    fn seek_to_the_end_hands_over(dir: &Path, clock: &VirtualClock) {
        let (mut engine, _handle) = sim_engine(clock);
        let first = one_second_wav(dir, "a.wav");
        let second = one_second_wav(dir, "b.wav");

        engine.load(&first, true).expect("load A");
        clock.advance(Duration::from_millis(250));
        engine.prefetch_next(&second).expect("prefetch B");

        engine.seek(Duration::from_secs(30)).expect("seek al final");
        // La pista actual se agotó y la encadenada ya está lista para sonar.
        let advanced = engine
            .poll_gapless()
            .expect("el seek al final entrega la encadenada");
        assert_eq!(advanced.path, second);
        assert_eq!(engine.position(), Duration::ZERO);
        assert_eq!(engine.state(), EngineState::Playing);
    }

    type Case = (&'static str, fn(&Path, &VirtualClock));
    let cases: [Case; 2] = [
        (
            "seek, pausa y stop conservan su semántica",
            seek_pause_and_stop_keep_their_semantics,
        ),
        (
            "seek al final entrega la encadenada",
            seek_to_the_end_hands_over,
        ),
    ];

    for (label, case) in cases {
        let dir = tempfile::tempdir().unwrap();
        let clock = VirtualClock::new();
        case(dir.path(), &clock);
        let _ = label;
    }
}

#[test]
fn prefetch_requires_a_loaded_track_and_rejects_a_second_one() {
    let dir = tempfile::tempdir().unwrap();
    let clock = VirtualClock::new();
    let (mut engine, _handle) = sim_engine(&clock);
    let first = one_second_wav(dir.path(), "a.wav");
    let second = one_second_wav(dir.path(), "b.wav");

    assert!(matches!(
        engine.prefetch_next(&first),
        Err(EngineError::NothingLoaded)
    ));

    engine.load(&first, true).expect("load A");
    engine.prefetch_next(&second).expect("prefetch B");
    assert!(matches!(
        engine.prefetch_next(&first),
        Err(EngineError::PrefetchAlreadyQueued)
    ));
}
