//! ReplayGain y AGC en el motor nativo: la fuente que `PlayerEngine` encola ya
//! sale nivelada, y las reconstrucciones conservan las etiquetas cargadas.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::source::SeekError;
use syncify_player::agc::AgcSettings;
use syncify_player::eq::{EqBand, EqSettings};
use syncify_player::gain::{GainSettings, ReplayGain};
use syncify_player::{EngineSource, EngineState, PlaybackBackend, PlayerEngine};

#[derive(Default)]
struct State {
    queue: Vec<EngineSource>,
    paused: bool,
    position: Duration,
    ended: bool,
}

/// Backend que conserva las fuentes encoladas sin reproducirlas.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<State>>);

impl Capture {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().expect("capture state")
    }

    /// Consume las muestras de la fuente más reciente sin sacarla de la cola.
    fn samples(&self) -> Vec<f32> {
        let mut state = self.state();
        state.queue.last_mut().expect("a source").collect()
    }
}

impl PlaybackBackend for Capture {
    fn append(&self, source: EngineSource) {
        let mut state = self.state();
        state.queue.push(source);
        state.ended = false;
    }
    fn play(&self) {
        self.state().paused = false;
    }
    fn pause(&self) {
        self.state().paused = true;
    }
    fn is_paused(&self) -> bool {
        self.state().paused
    }
    fn stop(&self) {
        let mut state = self.state();
        state.queue.clear();
        state.position = Duration::ZERO;
    }
    fn set_volume(&self, _volume: f32) {}
    fn set_speed(&self, _rate: f32) {}
    fn try_seek(&self, pos: Duration) -> Result<(), SeekError> {
        self.state().position = pos;
        Ok(())
    }
    fn get_pos(&self) -> Duration {
        self.state().position
    }
    fn empty(&self) -> bool {
        let state = self.state();
        state.ended || state.queue.is_empty()
    }
    fn queued_sources(&self) -> usize {
        self.state().queue.len()
    }
}

fn engine() -> (PlayerEngine, Capture) {
    let capture = Capture::default();
    (
        PlayerEngine::with_backend(Box::new(capture.clone())),
        capture,
    )
}

fn sine(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    common::write_sine_wav(&path, 8_000, 1.0);
    path
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |max, s| max.max(s.abs()))
}

fn tags(track_db: f32) -> ReplayGain {
    ReplayGain {
        track_gain_db: Some(track_db),
        ..ReplayGain::default()
    }
}

/// Pico de la senoidal de prueba sin procesar.
const SINE_PEAK: f32 = 0.3;
const HALF_DB: f32 = -6.0206;

fn assert_peak(samples: &[f32], expected: f32) {
    let actual = peak(samples);
    assert!(
        (actual - expected).abs() < 0.005,
        "peak {actual}, expected {expected}"
    );
}

#[test]
fn off_leaves_samples_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();

    engine.load(&path, true).unwrap();
    let plain = capture.samples();
    engine.load_with_gain(&path, true, tags(HALF_DB)).unwrap();
    assert_eq!(capture.samples(), plain);
}

#[test]
fn track_mode_applies_the_gain_and_limits_by_peak() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();
    engine.set_playback_gain(GainSettings::track(), AgcSettings::disabled());

    engine.load_with_gain(&path, true, tags(HALF_DB)).unwrap();
    assert_peak(&capture.samples(), SINE_PEAK / 2.0);

    // +20 dB pediría 3.0: el peak medido limita la ganancia a fondo de escala.
    let loud = ReplayGain {
        track_peak: Some(SINE_PEAK),
        ..tags(20.0)
    };
    engine.load_with_gain(&path, true, loud).unwrap();
    assert_peak(&capture.samples(), 1.0);
}

#[test]
fn album_mode_uses_album_gain_and_falls_back_to_track() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();
    engine.set_playback_gain(GainSettings::album(), AgcSettings::disabled());

    let both = ReplayGain {
        album_gain_db: Some(HALF_DB),
        ..tags(2.0 * HALF_DB)
    };
    engine.load_with_gain(&path, true, both).unwrap();
    assert_peak(&capture.samples(), SINE_PEAK / 2.0);

    engine
        .load_with_gain(&path, true, tags(2.0 * HALF_DB))
        .unwrap();
    assert_peak(&capture.samples(), SINE_PEAK / 4.0);
}

#[test]
fn agc_levels_the_audio_and_excludes_replaygain() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();

    let agc = AgcSettings::enabled().with_target_lufs(-30.0);
    engine.set_playback_gain(GainSettings::track(), agc);
    assert_eq!(engine.playback_gain().0, GainSettings::off());

    engine.load_with_gain(&path, true, tags(20.0)).unwrap();
    let leveled = capture.samples();
    // Pasada la primera ventana de 400 ms la senoidal baja hacia -30 LUFS.
    assert!(peak(&leveled[6_000..]) < SINE_PEAK / 2.0);
}

#[test]
fn apply_playback_gain_keeps_position_and_pause_and_eq_keeps_the_tags() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();
    engine.load_with_gain(&path, false, tags(HALF_DB)).unwrap();
    engine.seek(Duration::from_millis(300)).unwrap();

    engine
        .apply_playback_gain(GainSettings::track(), AgcSettings::disabled())
        .unwrap();
    assert_eq!(engine.state(), EngineState::Paused);
    assert_eq!(engine.position(), Duration::from_millis(300));
    assert_peak(&capture.samples(), SINE_PEAK / 2.0);

    // Activar y desactivar el EQ reconstruye la fuente con las mismas etiquetas.
    engine
        .apply_eq(EqSettings::from_bands([EqBand::peak(440.0, 1.0, 1.0)]))
        .unwrap();
    engine.apply_eq(EqSettings::flat()).unwrap();
    assert_peak(&capture.samples(), SINE_PEAK / 2.0);
}

#[test]
fn apply_playback_gain_does_not_reopen_an_ended_or_idle_engine() {
    let dir = tempfile::tempdir().unwrap();
    let path = sine(dir.path(), "a.wav");
    let (mut engine, capture) = engine();

    engine
        .apply_playback_gain(GainSettings::track(), AgcSettings::disabled())
        .unwrap();
    assert!(capture.state().queue.is_empty());

    engine.load_with_gain(&path, true, tags(HALF_DB)).unwrap();
    let _ = capture.samples();
    capture.state().ended = true;
    engine
        .apply_playback_gain(GainSettings::off(), AgcSettings::disabled())
        .unwrap();
    assert_eq!(engine.state(), EngineState::Stopped);
    // Sigue la fuente consumida: no se encoló otra.
    assert!(capture.samples().is_empty());
}

#[test]
fn gapless_handover_takes_the_chained_tags() {
    let dir = tempfile::tempdir().unwrap();
    let first = sine(dir.path(), "a.wav");
    let second = sine(dir.path(), "b.wav");
    let (mut engine, capture) = engine();
    engine.set_playback_gain(GainSettings::track(), AgcSettings::disabled());
    engine.load_with_gain(&first, true, tags(0.0)).unwrap();

    engine
        .prefetch_next_with_gain(&second, tags(HALF_DB))
        .unwrap();
    capture.state().queue.remove(0);
    assert!(engine.poll_gapless().is_some());

    // La reconstrucción de la pista relevada usa sus propias etiquetas.
    engine
        .apply_playback_gain(GainSettings::track(), AgcSettings::disabled())
        .unwrap();
    assert_peak(&capture.samples(), SINE_PEAK / 2.0);
}
