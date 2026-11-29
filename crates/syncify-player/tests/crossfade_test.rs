//! Caracterización del motor de crossfade con fuentes sintéticas (P06a, #407):
//! curva, limiter y comportamiento gapless, sin dispositivo de audio, sin
//! dormir y sin red.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};
use std::num::NonZero;
use std::time::Duration;

use rodio::buffer::SamplesBuffer;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use syncify_player::crossfade::{
    mix_gains, CrossfadeConfig, CrossfadeError, CrossfadeSource, CutSource, PeakLimiter,
    Transition, LIMITER_CEILING,
};

const RATE: u32 = 1_000;

fn nz_u16(value: u16) -> ChannelCount {
    NonZero::new(value).unwrap()
}

fn nz_u32(value: u32) -> SampleRate {
    NonZero::new(value).unwrap()
}

/// Fuente sintética mono a [`RATE`] Hz.
fn mono(samples: Vec<f32>) -> SamplesBuffer {
    SamplesBuffer::new(nz_u16(1), nz_u32(RATE), samples)
}

fn collect(source: impl Source) -> Vec<Sample> {
    source.collect()
}

/// Coseno de 10 Hz: pico a unidad en la primera muestra, útil para forzar el
/// limiter desde el primer frame de la mezcla.
fn cosine(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (2.0 * FRAC_PI_2 * 10.0 * i as f32 / RATE as f32).cos())
        .collect()
}

#[test]
fn curve_is_equal_power_with_unity_endpoints() {
    assert_eq!(mix_gains(0.0), (1.0, 0.0));
    let (out, inc) = mix_gains(1.0);
    assert!(out.abs() < 1e-7);
    assert!((inc - 1.0).abs() < 1e-7);

    let (out, inc) = mix_gains(0.5);
    assert!((out - FRAC_1_SQRT_2).abs() < 1e-6);
    assert!((inc - FRAC_1_SQRT_2).abs() < 1e-6);

    // Potencia constante en todo el recorrido: cos² + sin² = 1, con ambas
    // ganancias en [0, 1] y la entrante creciente.
    let mut previous = 0.0;
    for step in 0..=1_000 {
        let progress = step as f32 / 1_000.0;
        let (out, inc) = mix_gains(progress);
        assert!((out * out + inc * inc - 1.0).abs() < 1e-5, "p={progress}");
        assert!((0.0..=1.0).contains(&out));
        assert!((0.0..=1.0).contains(&inc));
        assert!(inc >= previous, "la entrante debe crecer en p={progress}");
        previous = inc;
    }
}

#[test]
fn curve_clamps_progress_outside_the_unit_interval() {
    assert_eq!(mix_gains(-1.0), mix_gains(0.0));
    assert_eq!(mix_gains(2.0), mix_gains(1.0));
}

#[test]
fn zero_seconds_is_an_exact_gapless_concatenation() {
    // Amplitudes por encima del techo del limiter: con 0 s no debe tocar nada.
    let outgoing = mono(vec![1.5, -1.5, 0.25]);
    let incoming = mono(vec![2.0, -2.0]);
    let joined =
        CrossfadeSource::new(outgoing, incoming, CrossfadeConfig::OFF).expect("formatos iguales");

    assert_eq!(joined.channels(), nz_u16(1));
    assert_eq!(joined.sample_rate(), nz_u32(RATE));
    assert_eq!(joined.fade_frames(), 0);
    // 3 muestras a 1000 Hz + 2 muestras a 1000 Hz.
    assert_eq!(joined.total_duration(), Some(Duration::from_millis(5)));
    assert_eq!(
        collect(joined),
        vec![1.5, -1.5, 0.25, 2.0, -2.0],
        "0 s debe concatenar sin atenuar ni limitar"
    );
}

#[test]
fn blend_follows_the_curve_and_then_hands_over_to_the_incoming_track() {
    let fade_frames = 20; // 20 ms a 1000 Hz.
    let config = CrossfadeConfig::from_secs(0.020);
    assert_eq!(config.duration(), Duration::from_millis(20));
    let outgoing = mono(vec![0.8; fade_frames]);
    let incoming = mono(vec![0.2; 100]);
    let joined = CrossfadeSource::new(outgoing, incoming, config).expect("formatos iguales");

    assert_eq!(joined.fade_frames(), fade_frames as u64);
    assert_eq!(joined.total_duration(), Some(Duration::from_millis(100)));
    let output = collect(joined);
    assert_eq!(output.len(), 100);

    for (frame, sample) in output.iter().enumerate().take(fade_frames) {
        let progress = (frame as f32 + 0.5) / fade_frames as f32;
        let (out_gain, in_gain) = mix_gains(progress);
        let expected = 0.8 * out_gain + 0.2 * in_gain;
        assert!(
            (sample - expected).abs() < 1e-6,
            "frame {frame}: {sample} != {expected}"
        );
    }
    // Tras la mezcla, la entrante pasa intacta.
    assert!(output[fade_frames..].iter().all(|sample| *sample == 0.2));
    // La mezcla arranca pegada a la saliente y termina pegada a la entrante.
    assert!((output[0] - 0.8).abs() < 0.01);
    assert!((output[fade_frames - 1] - 0.2).abs() < 0.05);
}

#[test]
fn blend_peak_never_exceeds_the_limiter_ceiling() {
    // Dos pistas a escala completa en fase: la suma cruda llega a 1.414 y el
    // limiter debe dejarla en el techo sin aplastarla.
    let config = CrossfadeConfig::from_secs(0.1);
    let fade_frames = (RATE as f64 * config.duration().as_secs_f64()).round() as usize;
    let outgoing = mono(cosine(100));
    let incoming = mono(cosine(1_000));
    let joined = CrossfadeSource::new(outgoing, incoming, config).expect("formatos iguales");

    let output = collect(joined);
    let peak = output[..fade_frames]
        .iter()
        .fold(0.0_f32, |peak, s| peak.max(s.abs()));
    assert!(
        peak <= LIMITER_CEILING + 1e-6,
        "el pico {peak} supera el techo {LIMITER_CEILING}"
    );
    assert!(
        peak > 0.9,
        "el limiter no debe aplastar la señal: pico {peak}"
    );
    // Fuera de la mezcla, la entrante pasa intacta (el limiter es del cruce,
    // no de la pista).
    assert!(output[fade_frames..]
        .iter()
        .any(|sample| (sample - 1.0).abs() < 1e-6));
}

#[test]
fn limiter_couples_channels_and_releases_toward_unity() {
    let mut limiter = PeakLimiter::new(RATE);
    let mut frame = [2.0, 0.5];
    limiter.process_frame(&mut frame);

    // La misma ganancia reduce ambos canales: la proporción (imagen estéreo)
    // se conserva y el pico queda exactamente en el techo.
    assert!((frame[0] - LIMITER_CEILING).abs() < 1e-6);
    assert!((frame[1] - 0.5 * LIMITER_CEILING / 2.0).abs() < 1e-6);
    assert!((limiter.gain() - LIMITER_CEILING / 2.0).abs() < 1e-6);

    // Un segundo de frames suaves a 1000 Hz lleva el release a ~1.0.
    for _ in 0..RATE {
        let mut quiet = [0.1, 0.1];
        limiter.process_frame(&mut quiet);
    }
    assert!(limiter.gain() > 0.999, "ganancia {}", limiter.gain());
    assert!((limiter.gain() - 1.0).abs() < 1e-3);
}

#[test]
fn limiter_holds_the_ceiling_on_sustained_peaks() {
    let mut limiter = PeakLimiter::new(RATE);
    // Un tono sostenido por encima del techo no puede colarse por el release:
    // cada frame se limita con la ganancia que exige su propio pico.
    for _ in 0..RATE {
        let mut frame = [1.5, 0.75];
        limiter.process_frame(&mut frame);
        assert!(frame[0].abs() <= LIMITER_CEILING + 1e-6);
        assert!(frame[1].abs() <= LIMITER_CEILING + 1e-6);
    }
    assert!((limiter.gain() - LIMITER_CEILING / 1.5).abs() < 1e-6);
}

#[test]
fn transport_cuts_never_start_a_crossfade() {
    let enabled = CrossfadeConfig::from_secs(3.0);
    assert!(enabled.applies_to(Transition::NaturalEnd));
    assert!(!enabled.applies_to(Transition::Seek));
    assert!(!enabled.applies_to(Transition::Pause));
    assert!(!enabled.applies_to(Transition::Stop));

    assert!(!CrossfadeConfig::OFF.applies_to(Transition::NaturalEnd));
}

#[test]
fn config_saturates_to_the_twelve_second_setting() {
    assert_eq!(CrossfadeConfig::from_secs(-1.0), CrossfadeConfig::OFF);
    assert_eq!(CrossfadeConfig::from_secs(f32::NAN), CrossfadeConfig::OFF);
    assert_eq!(
        CrossfadeConfig::from_secs(f32::INFINITY),
        CrossfadeConfig::OFF
    );
    assert_eq!(
        CrossfadeConfig::from_secs(99.0),
        CrossfadeConfig::MAX,
        "el ajuste no puede pasar de 12 s"
    );
    assert_eq!(
        CrossfadeConfig::new(Duration::from_secs(13)),
        CrossfadeConfig::MAX
    );
    assert!(CrossfadeConfig::MAX.is_enabled());
}

#[test]
fn mismatched_formats_are_rejected_instead_of_mixed() {
    let outgoing = mono(vec![0.0; 4]);
    let stereo = SamplesBuffer::new(nz_u16(2), nz_u32(RATE), vec![0.0; 4]);
    let error = CrossfadeSource::new(outgoing, stereo, CrossfadeConfig::from_secs(1.0))
        .expect_err("mono y estéreo no se pueden mezclar");
    assert_eq!(
        error,
        CrossfadeError::FormatMismatch {
            outgoing_channels: 1,
            outgoing_rate: RATE,
            incoming_channels: 2,
            incoming_rate: RATE,
        }
    );

    let outgoing = mono(vec![0.0; 4]);
    let other_rate = SamplesBuffer::new(nz_u16(1), nz_u32(48_000), vec![0.0; 4]);
    let error = CrossfadeSource::new(outgoing, other_rate, CrossfadeConfig::from_secs(1.0))
        .expect_err("frecuencias distintas no se pueden mezclar");
    assert!(matches!(
        error,
        CrossfadeError::FormatMismatch {
            incoming_rate: 48_000,
            ..
        }
    ));
}

#[test]
fn seek_abandons_the_blend_and_positions_the_incoming_track() {
    // #137: un seek nunca mezcla. A mitad de la unión, el adaptador descarta
    // la saliente y sigue con la entrante sola desde la posición pedida.
    let incoming: Vec<f32> = (0..20).map(|i| i as f32 / 100.0).collect();
    let mut joined = CrossfadeSource::new(
        mono(vec![0.5; 10]),
        mono(incoming.clone()),
        CrossfadeConfig::from_secs(0.010),
    )
    .expect("formatos iguales");
    let _ = joined.next();
    joined
        .try_seek(Duration::from_millis(5))
        .expect("la entrante soporta seek");
    assert_eq!(collect(joined), incoming[5..].to_vec());
}

#[test]
fn cancelled_blend_plays_only_the_incoming_track() {
    let incoming: Vec<f32> = (0..8).map(|i| i as f32 / 10.0).collect();
    let joined = CrossfadeSource::new(
        mono(vec![0.9; 4]),
        mono(incoming.clone()),
        CrossfadeConfig::from_secs(0.004),
    )
    .expect("formatos iguales");
    joined.cancel_handle().cancel();
    // Ni rastro de la saliente ni atenuación de la entrante: gapless.
    assert_eq!(collect(joined), incoming);
}

#[test]
fn cut_source_is_transparent_until_a_cut_is_armed() {
    let samples: Vec<f32> = (0..10).map(|i| i as f32).collect();
    let source = CutSource::new(mono(samples.clone()));
    let handle = source.handle();
    assert_eq!(handle.cut_frame(), None);
    assert_eq!(source.total_duration(), Some(Duration::from_millis(10)));
    assert_eq!(collect(source), samples);
    assert_eq!(handle.emitted_frames(), 10);
}

#[test]
fn cut_source_ends_at_the_armed_frame_and_reports_the_new_duration() {
    let samples: Vec<f32> = (0..10).map(|i| i as f32).collect();
    let mut source = CutSource::new(mono(samples.clone()));
    let handle = source.handle();
    assert_eq!(source.next(), Some(0.0));
    handle.cut_at(handle.frames_for(Duration::from_millis(6)));
    assert_eq!(source.total_duration(), Some(Duration::from_millis(6)));
    assert_eq!(collect(source), samples[1..6].to_vec());

    // Retirar el corte devuelve la duración real.
    let mut source = CutSource::new(mono(samples.clone()));
    let handle = source.handle();
    handle.cut_at(3);
    handle.clear();
    assert_eq!(source.total_duration(), Some(Duration::from_millis(10)));
    source.try_seek(Duration::from_millis(4)).expect("seek");
    assert_eq!(handle.emitted_frames(), 4);
    assert_eq!(collect(source), samples[4..].to_vec());
}

#[test]
fn cut_plus_blend_is_continuous_and_never_clips() {
    // El encadenado que arma el motor, con audio sintético a escala completa:
    // la saliente se corta donde empieza su cola, y la cola (decodificada
    // aparte) se mezcla con la entrante. El resultado es la saliente intacta,
    // la mezcla de potencia constante bajo el limiter y la entrante intacta.
    const TRACK: usize = 400;
    const FADE: usize = 100;
    // Dos pistas casi a escala completa y en fase: la suma de potencia
    // constante llegaría a ~1.34 en el centro sin limiter.
    let outgoing: Vec<f32> = (0..TRACK).map(|i| 0.95 - i as f32 * 1e-4).collect();
    let incoming: Vec<f32> = (0..TRACK).map(|i| 0.95 - i as f32 * 2e-4).collect();

    let head = CutSource::new(mono(outgoing.clone()));
    head.handle().cut_at((TRACK - FADE) as u64);
    let mut tail = mono(outgoing.clone());
    tail.try_seek(Duration::from_millis((TRACK - FADE) as u64))
        .expect("seek a la cola");
    let blend = CrossfadeSource::new(
        tail,
        mono(incoming.clone()),
        CrossfadeConfig::new(Duration::from_millis(FADE as u64)),
    )
    .expect("formatos iguales");

    let stream: Vec<f32> = head.chain(blend).collect();
    // Duración total: saliente sin su cola + entrante completa.
    assert_eq!(stream.len(), TRACK - FADE + TRACK);
    assert_eq!(stream[..TRACK - FADE], outgoing[..TRACK - FADE]);
    assert_eq!(stream[TRACK..], incoming[FADE..]);
    for (index, sample) in stream[TRACK - FADE..TRACK].iter().enumerate() {
        assert!(sample.abs() <= LIMITER_CEILING + 1e-6, "clip en {index}");
        let (out_gain, in_gain) = mix_gains((index as f32 + 0.5) / FADE as f32);
        let raw = outgoing[TRACK - FADE + index] * out_gain + incoming[index] * in_gain;
        // Sin limiter la mezcla sería `raw`; el limiter solo puede atenuar.
        assert!(sample.abs() <= raw.abs() + 1e-6);
    }
    // La prueba solo vale si sin limiter la mezcla habría clipado.
    let peak_without_limiter = (0..FADE)
        .map(|i| {
            let (o, n) = mix_gains((i as f32 + 0.5) / FADE as f32);
            (outgoing[TRACK - FADE + i] * o + incoming[i] * n).abs()
        })
        .fold(0.0_f32, f32::max);
    assert!(
        peak_without_limiter > 1.2,
        "pico sin limiter {peak_without_limiter}"
    );
}
