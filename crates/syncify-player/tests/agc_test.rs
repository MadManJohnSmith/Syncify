//! Motor AGC con audio sintético (ADR-0011): sin dispositivo de audio, sin
//! red y sin dormir. Cada test consume un `SamplesBuffer` construido en
//! memoria y mide el nivel de la salida.

use std::num::NonZero;
use std::time::Duration;

use rodio::buffer::SamplesBuffer;
use rodio::Source;
use syncify_player::agc::{AgcSettings, AgcSource};

const SAMPLE_RATE: u32 = 44_100;

fn channels(count: u16) -> NonZero<u16> {
    NonZero::new(count).expect("channel count")
}

fn rate(hz: u32) -> NonZero<u32> {
    NonZero::new(hz).expect("sample rate")
}

fn buffer(samples: Vec<f32>) -> SamplesBuffer {
    SamplesBuffer::new(channels(1), rate(SAMPLE_RATE), samples)
}

/// Senoidal sintética de 1 kHz con la amplitud pedida (0.0..=1.0). Se usa
/// 1 kHz porque el filtro K de BS.1770 es prácticamente plano ahí: dos pistas
/// con la misma forma y distinta amplitud deben converger al mismo nivel.
fn sine(amplitude: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let phase = 2.0 * std::f32::consts::PI * 1_000.0 * i as f32 / SAMPLE_RATE as f32;
            amplitude * phase.sin()
        })
        .collect()
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0_f32, |max, sample| max.max(sample.abs()))
}

fn rms(samples: &[f32]) -> f32 {
    let mean_square =
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    mean_square.sqrt()
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.log10()
}

/// RMS del tramo `[start_sec, end_sec)` de una pista.
fn rms_between(samples: &[f32], start_sec: f64, end_sec: f64) -> f32 {
    let start = (start_sec * SAMPLE_RATE as f64) as usize;
    let end = ((end_sec * SAMPLE_RATE as f64) as usize).min(samples.len());
    rms(&samples[start..end])
}

#[test]
fn disabled_by_default_and_passes_every_sample_untouched() {
    let settings = AgcSettings::default();
    assert!(!settings.enabled, "AGC debe nacer apagado");

    let input = sine(0.37, 4_800);
    let output: Vec<f32> = AgcSource::with_settings(buffer(input.clone()), settings).collect();
    assert_eq!(output, input);
}

#[test]
fn agc_levels_different_inputs_toward_the_same_target() {
    let frames = (SAMPLE_RATE as f64 * 2.0) as usize;
    let target_lufs = -18.0;
    let mut observations = Vec::new();

    for amplitude in [0.1_f32, 0.8_f32] {
        let input = sine(amplitude, frames);
        let input_level = db(rms(&input));
        let output: Vec<f32> = AgcSource::with_settings(
            buffer(input),
            AgcSettings::enabled().with_target_lufs(target_lufs),
        )
        .collect();

        // Se descarta el primer segundo (ventana + asentamiento) y se mide el
        // régimen estacionario.
        let level = db(rms_between(&output, 0.9, 1.9));
        observations.push((input_level, level));
        assert!(
            (level - target_lufs).abs() < 0.5,
            "amplitud {amplitude} (entrada {input_level:.2} dBFS) quedó en {level:.2} dBFS"
        );
        assert!(peak(&output) <= 1.0, "la salida no debe clipar");
    }

    let quiet = observations[0];
    let loud = observations[1];
    assert!(
        (quiet.1 - loud.1).abs() < 0.5,
        "dos pistas con niveles distintos deben converger: {observations:?}"
    );
    assert!(
        quiet.1 > quiet.0,
        "la pista baja debe subir: entrada {:.2} -> salida {:.2}",
        quiet.0,
        quiet.1
    );
    assert!(
        loud.1 < loud.0,
        "la pista alta debe bajar: entrada {:.2} -> salida {:.2}",
        loud.0,
        loud.1
    );
}

#[test]
fn a_lower_target_lowers_the_steady_state_level() {
    let frames = (SAMPLE_RATE as f64 * 2.0) as usize;
    let input = sine(0.3, frames);

    let level_for = |target: f32| {
        let output: Vec<f32> = AgcSource::with_settings(
            buffer(input.clone()),
            AgcSettings::enabled().with_target_lufs(target),
        )
        .collect();
        db(rms_between(&output, 0.9, 1.9))
    };

    let quieter = level_for(-24.0);
    let louder = level_for(-14.0);
    assert!(
        (louder - quieter - 10.0).abs() < 0.5,
        "10 LUFS de target deben ser ~10 dB de salida: {quieter:.2} vs {louder:.2}"
    );
}

#[test]
fn the_limiter_keeps_the_ceiling_on_hot_material() {
    let frames = (SAMPLE_RATE as f64 * 2.0) as usize;
    let input = sine(0.95, frames);
    let settings = AgcSettings::enabled()
        .with_target_lufs(-6.0)
        .with_limiter_ceiling_dbfs(-6.0);
    let source = AgcSource::with_settings(buffer(input), settings);
    let meter = source.meter();
    let output: Vec<f32> = source.collect();

    let ceiling = 10f32.powf(-6.0 / 20.0);
    assert!(
        peak(&output) <= ceiling + 1e-4,
        "el limiter debe respetar {ceiling}: pico {}",
        peak(&output)
    );
    assert!(meter.limited(), "el limiter debe haberse activado");
}

#[test]
fn agc_tracks_a_level_change_inside_the_track() {
    let half = SAMPLE_RATE as usize;
    let mut input = sine(0.1, half);
    input.extend(sine(0.8, half));

    let output: Vec<f32> =
        AgcSource::with_settings(buffer(input), AgcSettings::enabled()).collect();

    let quiet = db(rms_between(&output, 0.6, 0.95));
    let loud = db(rms_between(&output, 1.6, 1.95));
    assert!(
        (quiet - (-18.0)).abs() < 0.6,
        "el tramo bajo debe subir al target: {quiet:.2}"
    );
    assert!(
        (loud - (-18.0)).abs() < 0.6,
        "el tramo alto debe bajar al target: {loud:.2}"
    );
    assert!(
        (quiet - loud).abs() < 0.6,
        "ambos tramos deben quedar nivelados: {quiet:.2} vs {loud:.2}"
    );
}

#[test]
fn source_properties_seek_and_size_hint_are_forwarded() {
    let frames = 48_000u32;
    let mut data = Vec::with_capacity(frames as usize * 2);
    for _ in 0..frames {
        data.push(0.5);
        data.push(-0.5);
    }
    let inner = SamplesBuffer::new(channels(2), rate(48_000), data.clone());
    let expected_duration = inner.total_duration();
    let expected_span = inner.current_span_len();

    let mut source = AgcSource::with_settings(inner, AgcSettings::enabled());
    assert_eq!(source.channels().get(), 2);
    assert_eq!(source.sample_rate().get(), 48_000);
    assert_eq!(source.total_duration(), expected_duration);
    assert_eq!(source.current_span_len(), expected_span);
    assert_eq!(source.size_hint(), (data.len(), Some(data.len())));

    let first: Vec<f32> = source.by_ref().take(4).collect();
    assert!((first[0] - 0.5).abs() < 1e-4);
    assert!((first[1] + 0.5).abs() < 1e-4);

    source
        .try_seek(Duration::from_millis(500))
        .expect("seek through the AGC wrapper");
    let after_seek = source.next().expect("sample after seek");
    // 0.5 s a 48 kHz = 24 000 frames; estéreo intercalado = muestra 48 000.
    assert!((after_seek - data[48_000]).abs() < 1e-4);
    assert_eq!(
        source.current_gain(),
        1.0,
        "un seek reinicia el análisis y la ganancia"
    );
}

#[test]
fn silence_is_not_boosted() {
    let frames = (SAMPLE_RATE as f64) as usize;
    let input = vec![0.0_f32; frames];
    let source = AgcSource::with_settings(buffer(input), AgcSettings::enabled());
    let meter = source.meter();
    let output: Vec<f32> = source.collect();

    assert!(output.iter().all(|sample| *sample == 0.0));
    assert_eq!(meter.peak(), 0.0);
    assert!(!meter.limited());
}
