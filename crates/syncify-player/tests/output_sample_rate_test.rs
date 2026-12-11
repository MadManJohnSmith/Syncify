//! Frecuencia de muestreo en la salida (#820): pistas de 44,1, 48 y 96 kHz
//! encadenadas en la misma sesión deben durar lo que dicen, sea cual sea la
//! frecuencia de la primera.
//!
//! El motor real se conecta a un `Player` de rodio sobre un mezclador
//! **offline** de 48 kHz: el mismo camino de remuestreo que el dispositivo
//! (`UniformSourceIterator` por fuente), sin tarjeta de sonido ni hilo de
//! audio. El test tira de las muestras y cuenta cuántas salen hasta que la cola
//! se vacía.
//!
//! La regresión: `CutSource` y `CrossfadeSource` anunciaban
//! `current_span_len() == None`. Rodio solo relee `sample_rate()` al agotar un
//! tramo, así que el mezclador quedaba fijado a la frecuencia de la primera
//! pista de la sesión: un FLAC de 96 kHz tras una de 48 kHz sonaba a la mitad
//! de velocidad y uno de 44,1 kHz, un 9 % más rápido.

mod common;

use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::buffer::SamplesBuffer;
use rodio::mixer::{mixer, MixerSource};
use rodio::source::SeekError;
use rodio::{ChannelCount, Player, SampleRate, Source};
use syncify_player::crossfade::{CrossfadeConfig, CrossfadeSource, CutSource};
use syncify_player::{EngineSource, PlaybackBackend, PlayerEngine};

/// Frecuencia fija del «dispositivo» simulado.
const DEVICE_RATE: u32 = 48_000;
/// Segundos de cada pista sintética.
const TRACK_SECS: f64 = 3.0;
/// Tope de seguridad: un test colgado falla en vez de girar sin fin.
const MAX_FRAMES: usize = DEVICE_RATE as usize * 60;

type SharedOutput = Arc<Mutex<MixerSource>>;

/// `Player` de rodio sobre un mezclador offline (mono, [`DEVICE_RATE`]).
struct OfflineBackend {
    player: Player,
}

impl OfflineBackend {
    fn new() -> (Self, SharedOutput) {
        let channels: ChannelCount = NonZero::new(1).unwrap();
        let rate: SampleRate = NonZero::new(DEVICE_RATE).unwrap();
        let (input, output) = mixer(channels, rate);
        let player = Player::connect_new(&input);
        (Self { player }, Arc::new(Mutex::new(output)))
    }
}

impl PlaybackBackend for OfflineBackend {
    fn append(&self, source: EngineSource) {
        self.player.append(source);
    }

    fn play(&self) {
        self.player.play();
    }

    fn pause(&self) {
        self.player.pause();
    }

    fn is_paused(&self) -> bool {
        self.player.is_paused()
    }

    fn stop(&self) {
        self.player.stop();
    }

    fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume);
    }

    fn set_speed(&self, rate: f32) {
        self.player.set_speed(rate);
    }

    /// Sin hilo de audio, `Player::try_seek` esperaría su respuesta para
    /// siempre: el test no busca posiciones.
    fn try_seek(&self, _pos: Duration) -> Result<(), SeekError> {
        Ok(())
    }

    fn get_pos(&self) -> Duration {
        self.player.get_pos()
    }

    fn empty(&self) -> bool {
        self.player.empty()
    }

    fn queued_sources(&self) -> usize {
        self.player.len()
    }
}

fn offline_engine() -> (PlayerEngine, SharedOutput) {
    let (backend, output) = OfflineBackend::new();
    (PlayerEngine::with_backend(Box::new(backend)), output)
}

fn wav(dir: &Path, name: &str, rate: u32) -> PathBuf {
    let path = dir.join(name);
    common::write_sine_wav(&path, rate, TRACK_SECS);
    path
}

/// Avanza el mezclador `frames` muestras (silencio entre pistas).
fn idle(output: &SharedOutput, frames: usize) {
    let mut output = output.lock().unwrap();
    for _ in 0..frames {
        output.next();
    }
}

/// Reproduce `first` y el resto encadenado en gapless/crossfade hasta que la
/// cola se vacía; devuelve los segundos de salida a [`DEVICE_RATE`].
fn play_chain(
    engine: &mut PlayerEngine,
    output: &SharedOutput,
    first: &Path,
    rest: &[PathBuf],
) -> f64 {
    engine.load(first, true).expect("load first");
    let mut rest = rest.iter();
    if let Some(next) = rest.next() {
        engine.prefetch_next(next).expect("prefetch");
    }
    let mut output = output.lock().unwrap();
    let mut frames = 0usize;
    while !engine.track_ended() {
        assert!(output.next().is_some(), "the mixer ran dry");
        frames += 1;
        assert!(frames < MAX_FRAMES, "the queue never drained");
        // Ticker de la capa Tauri: relevo y siguiente precarga.
        if frames.is_multiple_of(256) && engine.poll_gapless().is_some() {
            if let Some(next) = rest.next() {
                engine.prefetch_next(next).expect("prefetch");
            }
        }
    }
    frames as f64 / DEVICE_RATE as f64
}

fn assert_duration(actual: f64, expected: f64, what: &str) {
    let tolerance = expected * 0.01;
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: {actual:.3} s de salida, se esperaban {expected:.3} s ±1 %"
    );
}

#[test]
fn direct_loads_of_mixed_rates_play_at_nominal_speed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, output) = offline_engine();
    // La primera pista fija la frecuencia con el fallo: 48 kHz.
    for (name, rate) in [("a", 48_000), ("b", 96_000), ("c", 44_100), ("d", 96_000)] {
        let path = wav(dir.path(), &format!("{name}.wav"), rate);
        let secs = play_chain(&mut engine, &output, &path, &[]);
        assert_duration(secs, TRACK_SECS, &format!("{rate} Hz tras otras cargas"));
        // Silencio de relleno de la cola, como entre dos pistas reales.
        idle(&output, 5_000);
    }
}

#[test]
fn gapless_chain_of_mixed_rates_plays_at_nominal_speed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, output) = offline_engine();
    let a = wav(dir.path(), "a.wav", 44_100);
    let b = wav(dir.path(), "b.wav", 96_000);
    let c = wav(dir.path(), "c.wav", 48_000);
    let d = wav(dir.path(), "d.wav", 44_100);

    let secs = play_chain(&mut engine, &output, &a, &[b, c, d]);

    assert_duration(secs, TRACK_SECS * 4.0, "44,1 → 96 → 48 → 44,1 kHz gapless");
}

#[test]
fn crossfade_chain_of_mixed_rates_plays_at_nominal_speed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, output) = offline_engine();
    engine.set_crossfade(CrossfadeConfig::from_secs(1.0));
    let a = wav(dir.path(), "a.wav", 44_100);
    let b = wav(dir.path(), "b.wav", 44_100);
    let c = wav(dir.path(), "c.wav", 96_000);
    let d = wav(dir.path(), "d.wav", 96_000);

    let secs = play_chain(&mut engine, &output, &a, &[b, c, d]);

    // A→B y C→D comparten formato y se mezclan (1 s cada una); B→C cambia de
    // frecuencia y cae a gapless.
    assert_duration(
        secs,
        TRACK_SECS * 4.0 - 2.0,
        "crossfade con cambio de frecuencia",
    );
}

/// Cuenta de muestras de una fuente a 8 kHz para los tests de tramo.
fn mono_8k(samples: usize) -> SamplesBuffer {
    SamplesBuffer::new(
        NonZero::new(1).unwrap(),
        NonZero::new(8_000).unwrap(),
        vec![0.25; samples],
    )
}

/// Recorre `source` comprobando que anuncia siempre un tramo finito y nunca
/// `Some(0)` mientras queda audio (rodio lo trata como fuente agotada).
fn assert_spans_stay_finite_until_the_end(mut source: impl Source, expected_samples: usize) {
    for produced in 0..expected_samples {
        match source.current_span_len() {
            Some(span) if span > 0 => {}
            other => panic!("muestra {produced}: tramo {other:?} con audio pendiente"),
        }
        assert!(source.next().is_some(), "se agotó en la muestra {produced}");
    }
    assert!(source.next().is_none());
}

#[test]
fn cut_and_crossfade_sources_never_hide_the_span_from_the_mixer() {
    // Gapless (0 s): saliente y luego entrante.
    let gapless = CrossfadeSource::new(mono_8k(30), mono_8k(100), CrossfadeConfig::OFF).unwrap();
    assert_spans_stay_finite_until_the_end(gapless, 130);

    // Mezcla de 20 ms = 160 frames a 8 kHz sobre una saliente de 200.
    let blend =
        CrossfadeSource::new(mono_8k(200), mono_8k(500), CrossfadeConfig::from_secs(0.02)).unwrap();
    assert_spans_stay_finite_until_the_end(blend, 500);

    // Sin corte, `CutSource` no oculta el tramo de la fuente que envuelve.
    let inner = mono_8k(64);
    let expected = inner.current_span_len();
    let cut = CutSource::new(inner);
    assert_eq!(cut.current_span_len(), expected);
    assert!(expected.is_some());
}
