//! P09b (#428): el motor entrega la fuente filtrada por el EQ y vuelve al
//! pass-through exacto cuando el ajuste es plano.
//!
//! El backend captura la fuente que `PlayerEngine::load` encola, de modo que
//! el test mide la señal que saldría al dispositivo (audio sintético, sin
//! abrir ALSA/PipeWire ni dormir).

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::source::SeekError;
use syncify_player::eq::{EqBand, EqSettings};
use syncify_player::{EngineSource, EngineState, PlaybackBackend, PlayerEngine};

#[derive(Default)]
struct CaptureState {
    source: Option<EngineSource>,
    has_source: bool,
    paused: bool,
}

/// Backend de prueba que conserva la última fuente encolada y no reproduce.
struct CapturingBackend {
    state: Arc<Mutex<CaptureState>>,
}

impl CapturingBackend {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(CaptureState::default())),
        }
    }

    fn handle(&self) -> CaptureHandle {
        CaptureHandle {
            state: Arc::clone(&self.state),
        }
    }
}

#[derive(Clone)]
struct CaptureHandle {
    state: Arc<Mutex<CaptureState>>,
}

impl CaptureHandle {
    /// Extrae la fuente encolada para consumirla en el test.
    fn take_source(&self) -> EngineSource {
        self.state
            .lock()
            .expect("capture state")
            .source
            .take()
            .expect("the engine must have appended a source")
    }
}

impl PlaybackBackend for CapturingBackend {
    fn append(&self, source: EngineSource) {
        let mut state = self.state.lock().expect("capture state");
        state.source = Some(source);
        state.has_source = true;
        state.paused = false;
    }

    fn play(&self) {
        self.state.lock().expect("capture state").paused = false;
    }

    fn pause(&self) {
        self.state.lock().expect("capture state").paused = true;
    }

    fn is_paused(&self) -> bool {
        self.state.lock().expect("capture state").paused
    }

    fn stop(&self) {
        let mut state = self.state.lock().expect("capture state");
        state.has_source = false;
        state.source = None;
    }

    fn set_volume(&self, _volume: f32) {}

    fn set_speed(&self, _rate: f32) {}

    fn try_seek(&self, _pos: Duration) -> Result<(), SeekError> {
        Ok(())
    }

    fn get_pos(&self) -> Duration {
        Duration::ZERO
    }

    fn empty(&self) -> bool {
        !self.state.lock().expect("capture state").has_source
    }

    fn queued_sources(&self) -> usize {
        usize::from(self.state.lock().expect("capture state").has_source)
    }
}

fn rms(samples: &[f32]) -> f32 {
    let mean_square =
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    mean_square.sqrt()
}

#[test]
fn engine_applies_eq_and_flat_restores_bit_identical_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sine.wav");
    common::write_sine_wav(&path, 44_100, 1.0);

    let backend = CapturingBackend::new();
    let capture = backend.handle();
    let mut engine = PlayerEngine::with_backend(Box::new(backend));

    engine.load(&path, true).expect("load flat");
    let flat: Vec<f32> = capture.take_source().collect();
    assert!(flat.len() > 4_000);
    let flat_rms = rms(&flat);

    // El ajuste se fija antes de la carga y la fuente nace filtrada.
    let boost = EqSettings::from_bands([EqBand::peak(440.0, 1.0, 12.0)]);
    engine.set_eq(boost);
    engine.load(&path, true).expect("load boosted");
    let boosted: Vec<f32> = capture.take_source().collect();
    let boosted_rms = rms(&boosted);
    assert!(
        boosted_rms > flat_rms * 2.0,
        "un boost de +12 dB a 440 Hz debe elevar la senoidal: {flat_rms} -> {boosted_rms}"
    );
    assert_eq!(engine.eq(), &boost);
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.position(), Duration::ZERO);

    // Volver a plano mientras suena reconstruye el pass-through exacto.
    engine
        .apply_eq(EqSettings::flat())
        .expect("apply flat while playing");
    let flat_again: Vec<f32> = capture.take_source().collect();
    assert_eq!(flat_again.len(), flat.len());
    for (index, (after, before)) in flat_again.iter().zip(&flat).enumerate() {
        assert_eq!(
            after.to_bits(),
            before.to_bits(),
            "plano debe ser bit-idéntico; muestra {index}"
        );
    }
    assert_eq!(engine.state(), EngineState::Playing);
}

#[test]
fn applying_eq_to_a_stopped_engine_only_arms_the_next_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sine.wav");
    common::write_sine_wav(&path, 8_000, 1.0);

    let backend = CapturingBackend::new();
    let capture = backend.handle();
    let mut engine = PlayerEngine::with_backend(Box::new(backend));
    engine.load(&path, true).expect("load");
    let _ = capture.take_source();
    engine.stop();
    assert!(engine.loaded().is_none());

    let eq = EqSettings::from_bands([EqBand::high_shelf(2_000.0, 0.7, -6.0)]);
    engine.apply_eq(eq).expect("stopped engine accepts eq");
    assert_eq!(engine.eq(), &eq);

    engine.load(&path, true).expect("load again");
    let filtered: Vec<f32> = capture.take_source().collect();
    assert!(!filtered.is_empty());
}
