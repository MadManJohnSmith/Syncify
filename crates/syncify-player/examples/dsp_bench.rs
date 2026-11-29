//! Banco local del coste DSP del motor de reproducción (#462, split de #149).
//!
//! Mide el coste por segundo de audio y el retardo algorítmico de las etapas
//! DSP del motor sobre audio sintético pregenerado:
//!
//! - referencia sin DSP (fuente directa);
//! - gapless: dos pistas encadenadas sin mezcla (como la cola del backend);
//! - crossfade de 5 s (curva equal-power + limiter);
//! - AGC (filtro K de BS.1770, ventana momentary, limiter);
//! - EQ paramétrico de 5 y 10 bandas (biquads en cascada);
//! - cadenas EQ→AGC y EQ→crossfade, en el orden fijo de ADR-0014.
//!
//! El audio se sintetiza una sola vez fuera de la medición y los escenarios
//! solo consumen muestras, de modo que la diferencia contra la referencia es
//! el coste marginal de cada etapa, no el decodificador ni la salida de audio.
//! El tiempo reportado es el de CPU del proceso (`/proc/self/schedstat`), no el
//! de pared: el planificador no infla la cifra cuando la máquina está cargada.
//!
//! **No forma parte de la suite normal ni de CI.** El rendimiento de la
//! máquina no es una puerta: este binario es una herramienta local para
//! reproducir la evidencia fechada de `docs/historico/`.
//!
//! Uso:
//!
//! ```text
//! tools/bench-player-dsp.sh
//! SYNCIFY_DSP_BENCH_SECONDS=30 SYNCIFY_DSP_BENCH_REPS=9 tools/bench-player-dsp.sh
//! ```
//!
//! `SYNCIFY_DSP_BENCH_SECONDS` (60 por defecto), `SYNCIFY_DSP_BENCH_REPS` (7)
//! y `SYNCIFY_DSP_BENCH_WARMUP` (2) ajustan la corrida. El lanzador compila en
//! `--release`, que es el perfil que se distribuye.

use std::hint::black_box;
use std::num::NonZero;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use syncify_player::agc::{AgcSettings, AgcSource};
use syncify_player::crossfade::{CrossfadeConfig, CrossfadeSource};
use syncify_player::eq::{EqBand, EqSettings, EqSource};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// Mezcla del escenario de crossfade.
const CROSSFADE_SECONDS: f64 = 5.0;
/// Segundos de audio sintético con los que se construye el programa.
const DEFAULT_SECONDS: f64 = 60.0;
const DEFAULT_REPS: usize = 7;
const DEFAULT_WARMUP: usize = 2;
/// Un impulso por debajo de esto no se distingue del silencio de la fuente.
const IMPULSE_THRESHOLD: f32 = 1e-9;

/// Audio intercalado inmutable que comparten todos los escenarios.
struct AudioBuffer {
    samples: Arc<[Sample]>,
    channels: ChannelCount,
    rate: SampleRate,
}

impl AudioBuffer {
    /// Programa sintético de `seconds` con dinámica y contenido espectral
    /// suficiente para que AGC y EQ trabajen de verdad.
    fn program(seconds: f64) -> Self {
        let rate = SAMPLE_RATE;
        let channels = CHANNELS;
        let frames = (seconds * f64::from(rate)).round() as usize;
        let mut samples = Vec::with_capacity(frames * usize::from(channels));
        let tau = std::f64::consts::TAU;
        for frame in 0..frames {
            let t = frame as f64 / f64::from(rate);
            // Envolvente lenta (periodo 20 s) y tres parciales por canal, con
            // fase distinta para no correlacionar los canales.
            let envelope = 0.22 + 0.10 * (tau * 0.05 * t).sin();
            let left = envelope
                * ((tau * 220.0 * t).sin()
                    + 0.35 * (tau * 880.0 * t).sin()
                    + 0.12 * (tau * 3_500.0 * t).sin());
            let right = envelope
                * ((tau * 220.0 * t + 0.4).sin()
                    + 0.35 * (tau * 880.0 * t + 0.9).sin()
                    + 0.12 * (tau * 3_500.0 * t + 1.7).sin());
            samples.push(left as f32);
            samples.push(right as f32);
        }
        Self {
            samples: samples.into(),
            channels: NonZero::new(channels).expect("canales > 0"),
            rate: NonZero::new(rate).expect("frecuencia > 0"),
        }
    }

    /// Buffer de 1 s con un impulso en el primer frame y silencio después.
    fn impulse() -> Self {
        let frames = SAMPLE_RATE as usize;
        let channels = usize::from(CHANNELS);
        let mut samples = vec![0.0f32; frames * channels];
        samples[..channels].fill(1.0);
        Self {
            samples: samples.into(),
            channels: NonZero::new(CHANNELS).expect("canales > 0"),
            rate: NonZero::new(SAMPLE_RATE).expect("frecuencia > 0"),
        }
    }

    fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.get())
    }

    /// Fuente sobre `frames` frames a partir de `start_frame`.
    fn source(&self, start_frame: usize, frames: usize) -> BufferSource {
        let channels = usize::from(self.channels.get());
        let start = start_frame.min(self.frames()) * channels;
        let end = (start_frame.saturating_add(frames)).min(self.frames()) * channels;
        BufferSource {
            samples: Arc::clone(&self.samples),
            pos: start,
            end,
            span: end - start,
            channels: self.channels,
            rate: self.rate,
        }
    }
}

/// Fuente de solo lectura sobre [`AudioBuffer`], con formato constante.
struct BufferSource {
    samples: Arc<[Sample]>,
    pos: usize,
    end: usize,
    span: usize,
    channels: ChannelCount,
    rate: SampleRate,
}

impl Iterator for BufferSource {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.end {
            return None;
        }
        let sample = self.samples[self.pos];
        self.pos += 1;
        Some(sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.end - self.pos;
        (remaining, Some(remaining))
    }
}

impl Source for BufferSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.pos >= self.end {
            Some(0)
        } else {
            Some(self.span)
        }
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            (self.span / usize::from(self.channels.get())) as f64 / f64::from(self.rate.get()),
        ))
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: "dsp bench buffer",
        })
    }
}

/// Dos fuentes consecutivas con el mismo formato: el encadenado que hace el
/// backend de rodio al agotar la pista actual (sin DSP adicional).
struct GaplessQueue {
    sources: Vec<BufferSource>,
    current: usize,
    channels: ChannelCount,
    rate: SampleRate,
}

impl GaplessQueue {
    fn new(sources: Vec<BufferSource>) -> Self {
        assert!(!sources.is_empty(), "la cola gapless necesita una fuente");
        let channels = sources[0].channels();
        let rate = sources[0].sample_rate();
        Self {
            sources,
            current: 0,
            channels,
            rate,
        }
    }
}

impl Iterator for GaplessQueue {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let source = self.sources.get_mut(self.current)?;
            if let Some(sample) = source.next() {
                return Some(sample);
            }
            self.current += 1;
        }
    }
}

impl Source for GaplessQueue {
    fn current_span_len(&self) -> Option<usize> {
        self.sources
            .get(self.current)
            .and_then(Source::current_span_len)
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Escenarios medidos. Todos producen el mismo número de frames de salida
/// (`SYNCIFY_DSP_BENCH_SECONDS` segundos), salvo la referencia, que lee el
/// mismo programa directamente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Reference,
    Gapless,
    Crossfade,
    Agc,
    Eq5,
    Eq10,
    EqAgc,
    CrossfadeEq10,
}

impl Scenario {
    const ALL: [Self; 8] = [
        Self::Reference,
        Self::Gapless,
        Self::Crossfade,
        Self::Agc,
        Self::Eq5,
        Self::Eq10,
        Self::EqAgc,
        Self::CrossfadeEq10,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Reference => "referencia_sin_dsp",
            Self::Gapless => "gapless_2_pistas",
            Self::Crossfade => "crossfade_5s",
            Self::Agc => "agc",
            Self::Eq5 => "eq_5_bandas",
            Self::Eq10 => "eq_10_bandas",
            Self::EqAgc => "eq_10_bandas_agc",
            Self::CrossfadeEq10 => "crossfade_5s_eq_10_bandas",
        }
    }

    /// Construye la fuente del escenario. La construcción queda fuera de la
    /// medición: solo se cronometra el consumo de muestras.
    fn build(self, buffer: &AudioBuffer) -> Box<dyn Source<Item = Sample> + Send> {
        let frames = buffer.frames();
        let fade =
            Duration::from_secs_f64(CROSSFADE_SECONDS.min(frames as f64 / f64::from(SAMPLE_RATE)));
        let fade_frames = (f64::from(SAMPLE_RATE) * fade.as_secs_f64()).round() as usize;
        let eq10 = eq_settings(10);
        match self {
            Self::Reference => Box::new(buffer.source(0, frames)),
            Self::Gapless => {
                let first = frames / 2;
                Box::new(GaplessQueue::new(vec![
                    buffer.source(0, first),
                    buffer.source(first, frames - first),
                ]))
            }
            Self::Crossfade => {
                let tail_start = frames.saturating_sub(fade_frames);
                let tail = buffer.source(tail_start, frames - tail_start);
                let incoming = buffer.source(0, frames);
                let mixed = CrossfadeSource::new(tail, incoming, CrossfadeConfig::new(fade))
                    .expect("el banco entrega el mismo formato a las dos fuentes");
                Box::new(mixed)
            }
            Self::Agc => Box::new(AgcSource::with_settings(
                buffer.source(0, frames),
                agc_settings(),
            )),
            Self::Eq5 => Box::new(EqSource::new(buffer.source(0, frames), eq_settings(5))),
            Self::Eq10 => Box::new(EqSource::new(buffer.source(0, frames), eq10)),
            Self::EqAgc => Box::new(AgcSource::with_settings(
                EqSource::new(buffer.source(0, frames), eq10),
                agc_settings(),
            )),
            Self::CrossfadeEq10 => {
                let tail_start = frames.saturating_sub(fade_frames);
                let tail = EqSource::new(buffer.source(tail_start, frames - tail_start), eq10);
                let incoming = EqSource::new(buffer.source(0, frames), eq10);
                let mixed = CrossfadeSource::new(tail, incoming, CrossfadeConfig::new(fade))
                    .expect("el banco entrega el mismo formato a las dos fuentes");
                Box::new(mixed)
            }
        }
    }
}

fn agc_settings() -> AgcSettings {
    // Target de referencia ReplayGain 2.0: el mismo que usa el ajuste por
    // defecto del modo AGC.
    AgcSettings::enabled().with_target_lufs(-18.0)
}

/// Preset de EQ con bandas audibles en todo el espectro. Las ganancias son
/// distintas de cero para que ninguna banda se omita por no tener efecto.
fn eq_settings(count: usize) -> EqSettings {
    const FREQUENCIES: [f32; 10] = [
        32.0, 64.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
    ];
    const GAINS: [f32; 10] = [3.0, -2.0, 1.5, 2.5, -1.0, 2.0, -1.5, 1.0, -2.5, 2.0];
    EqSettings::from_bands(
        FREQUENCIES
            .iter()
            .zip(GAINS)
            .take(count.min(FREQUENCIES.len()))
            .map(|(&frequency_hz, gain_db)| EqBand::peak(frequency_hz, 0.9, gain_db)),
    )
}

struct Measurement {
    scenario: Scenario,
    /// Mejor tiempo de CPU de una repetición (el menos perturbado). Si
    /// `schedstat` no está disponible, cae al tiempo de pared.
    best_cpu: Duration,
    /// Mediana de las repeticiones.
    median_cpu: Duration,
    /// Suma de comprobación de la última repetición (impide optimizar el bucle).
    checksum: f64,
}

impl Measurement {
    fn best_us_per_audio_second(&self, seconds: f64) -> f64 {
        self.best_cpu.as_secs_f64() * 1e6 / seconds
    }

    fn realtime_factor(&self, seconds: f64) -> f64 {
        seconds / self.best_cpu.as_secs_f64()
    }
}

/// Tiempo de CPU del proceso en nanosegundos, leído de `/proc/self/schedstat`
/// (`se.sum_exec_runtime`). `None` fuera de Linux o si el fichero no existe.
fn process_cpu_time() -> Option<Duration> {
    let text = std::fs::read_to_string("/proc/self/schedstat").ok()?;
    let nanos: u64 = text.split_whitespace().next()?.parse().ok()?;
    Some(Duration::from_nanos(nanos))
}

/// Consume una fuente entera y devuelve `(muestras, checksum)`.
#[inline]
fn drain(source: &mut dyn Source<Item = Sample>) -> (usize, f64) {
    let mut samples = 0usize;
    let mut sum = 0.0f64;
    for sample in &mut *source {
        sum += f64::from(sample);
        samples += 1;
    }
    (samples, black_box(sum))
}

fn measure(
    scenario: Scenario,
    buffer: &AudioBuffer,
    expected_samples: usize,
    warmup: usize,
    reps: usize,
) -> Measurement {
    for _ in 0..warmup {
        let mut source = scenario.build(buffer);
        let (samples, checksum) = drain(source.as_mut());
        assert_eq!(
            samples,
            expected_samples,
            "{} produjo {samples} muestras, se esperaban {expected_samples}",
            scenario.label()
        );
        black_box(checksum);
    }

    let mut wall_times = Vec::with_capacity(reps);
    let mut cpu_times = Vec::with_capacity(reps);
    let mut checksum = 0.0f64;
    for _ in 0..reps {
        let mut source = scenario.build(buffer);
        let cpu_start = process_cpu_time();
        let start = Instant::now();
        let (samples, sum) = drain(source.as_mut());
        let wall = start.elapsed();
        let cpu = match (cpu_start, process_cpu_time()) {
            (Some(before), Some(after)) => Some(after.saturating_sub(before)),
            _ => None,
        };
        assert_eq!(
            samples,
            expected_samples,
            "{} produjo {samples} muestras, se esperaban {expected_samples}",
            scenario.label()
        );
        assert!(
            sum.is_finite(),
            "{} produjo muestras no finitas",
            scenario.label()
        );
        checksum = sum;
        wall_times.push(wall);
        if let Some(cpu) = cpu {
            cpu_times.push(cpu);
        }
    }
    wall_times.sort_unstable();
    let best_wall = wall_times[0];
    let cpu_complete = cpu_times.len() == reps && cpu_times.iter().all(|time| !time.is_zero());
    let best_cpu = if cpu_complete {
        cpu_times.sort_unstable();
        cpu_times[0]
    } else {
        best_wall
    };
    let median_cpu = if cpu_complete {
        cpu_times[cpu_times.len() / 2]
    } else {
        wall_times[wall_times.len() / 2]
    };
    Measurement {
        scenario,
        best_cpu,
        median_cpu,
        checksum: black_box(checksum),
    }
}

/// Frame del primer valor no despreciable de la salida; mide el retardo
/// algorítmico (lookahead) de la etapa, no su retardo de grupo.
fn first_non_silent_frame(
    source: &mut dyn Source<Item = Sample>,
    channels: usize,
    limit_frames: usize,
) -> Option<usize> {
    for frame in 0..limit_frames {
        let mut peak = 0.0f32;
        for _ in 0..channels {
            let sample = source.next()?;
            peak = peak.max(sample.abs());
        }
        if peak > IMPULSE_THRESHOLD {
            return Some(frame);
        }
    }
    None
}

fn machine_line() -> String {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, value)| value.trim().to_string())
        })
        .unwrap_or_else(|| "n/d".to_string());
    let memory_kib = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("MemTotal:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse::<u64>().ok())
        })
        .unwrap_or(0);
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|_| "n/d".to_string());
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|_| "n/d".to_string());
    let cpus = std::thread::available_parallelism()
        .map(NonZero::<usize>::get)
        .unwrap_or(0);
    let load = std::fs::read_to_string("/proc/loadavg")
        .map(|value| {
            value
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_else(|_| "n/d".to_string());
    format!(
        "host={host} kernel={kernel} arch={} cpus={cpus} load={load} cpu=\"{cpu}\" mem={:.1} GiB",
        std::env::consts::ARCH,
        memory_kib as f64 / (1024.0 * 1024.0)
    )
}

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(default)
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn main() {
    let seconds = env_f64("SYNCIFY_DSP_BENCH_SECONDS", DEFAULT_SECONDS);
    let reps = env_usize("SYNCIFY_DSP_BENCH_REPS", DEFAULT_REPS);
    let warmup = env_usize("SYNCIFY_DSP_BENCH_WARMUP", DEFAULT_WARMUP);

    println!("== Máquina ==");
    println!("{}", machine_line());
    println!(
        "perfil={} rate={SAMPLE_RATE} Hz canales={CHANNELS} audio={seconds:.1} s reps={reps} warmup={warmup}",
        if cfg!(debug_assertions) {
            "dev"
        } else {
            "release"
        }
    );
    println!();

    let program = AudioBuffer::program(seconds);
    let expected_samples = program.frames() * usize::from(program.channels.get());

    println!("== Coste por segundo de audio ==");
    println!(
        "reloj={}",
        if process_cpu_time().is_some() {
            "cpu (/proc/self/schedstat)"
        } else {
            "pared (schedstat no disponible)"
        }
    );
    println!(
        "{:<30} {:>10} {:>12} {:>12} {:>12} {:>9} {:>10}",
        "escenario", "audio_s", "cpu_mejor_ms", "cpu_mediana_ms", "us_cpu/s", "x_tiempo", "delta_%"
    );
    let mut results = Vec::with_capacity(Scenario::ALL.len());
    for scenario in Scenario::ALL {
        let measurement = measure(scenario, &program, expected_samples, warmup, reps);
        results.push(measurement);
    }
    let reference_us = results[0].best_us_per_audio_second(seconds);
    for measurement in &results {
        let us = measurement.best_us_per_audio_second(seconds);
        let delta = if measurement.scenario == Scenario::Reference {
            "—".to_string()
        } else {
            format!("{:+.1}", (us - reference_us) / reference_us * 100.0)
        };
        println!(
            "{:<30} {:>10.1} {:>12.3} {:>12.3} {:>12.1} {:>9.1} {:>10}",
            measurement.scenario.label(),
            seconds,
            measurement.best_cpu.as_secs_f64() * 1e3,
            measurement.median_cpu.as_secs_f64() * 1e3,
            us,
            measurement.realtime_factor(seconds),
            delta
        );
    }
    println!();

    println!("== Retardo algorítmico y coste de bloque ==");
    println!(
        "{:<30} {:>12} {:>16} {:>18}",
        "escenario", "frames", "bloque_1024_us", "presupuesto_1024_us"
    );
    let block_frames = 1_024usize;
    let block_budget_us = block_frames as f64 / f64::from(SAMPLE_RATE) * 1e6;
    let impulse = AudioBuffer::impulse();
    let channels = usize::from(impulse.channels.get());
    let impulse_frames = impulse.frames();
    for measurement in &results {
        let mut source = measurement.scenario.build(&impulse);
        let delay = first_non_silent_frame(source.as_mut(), channels, impulse_frames)
            .map_or_else(|| "n/d".to_string(), |frames| frames.to_string());
        let block_us = measurement.best_us_per_audio_second(seconds) * block_frames as f64
            / f64::from(SAMPLE_RATE);
        println!(
            "{:<30} {:>12} {:>16.3} {:>18.1}",
            measurement.scenario.label(),
            delay,
            block_us,
            block_budget_us
        );
    }
    println!();

    println!(
        "OK escenarios={} muestras_por_escenario={expected_samples} checksum_ultimo={:.3}",
        results.len(),
        results
            .last()
            .map(|measurement| measurement.checksum)
            .unwrap_or(0.0)
    );
}
