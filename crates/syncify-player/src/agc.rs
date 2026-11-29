//! Motor de nivelación dinámica (AGC) con limiter de pico.
//!
//! AGC es el modo alternativo a ReplayGain en la cadena fija de ADR-0014
//! (EQ → ganancia → limiter → salida). No lee etiquetas: mide el nivel de la
//! pista mientras suena y mueve una ganancia lenta hacia el target del
//! usuario. La capa de preferencias elige **uno** de los dos modos, de modo
//! que AGC y ReplayGain nunca se aplican a la vez.
//!
//! # Medida
//!
//! La sonoridad se mide con el filtro K de ITU-R BS.1770 (estantería de agudos
//! más paso alto) y la energía media de una ventana de 400 ms, la ventana
//! *momentary* de EBU R128. La fórmula es la del estándar:
//!
//! `LUFS = -0.691 + 10·log10(energía media ponderada)`
//!
//! La ventana se actualiza cada 50 ms. Los coeficientes se derivan de la
//! frecuencia de muestreo de la fuente, así que el medidor funciona a 44,1,
//! 48 y 96 kHz sin una tabla fija.
//!
//! # Ganancia
//!
//! La ganancia pedida es `target_lufs - loudness_medida`, acotada a
//! [`AGC_MAX_GAIN_DB`] de boost y [`AGC_MIN_GAIN_DB`] de atenuación. La primera
//! medida se aplica de inmediato; después la ganancia se interpola con una
//! constante de 80 ms para que no haya escalones audibles. En silencio no se
//! inventa ganancia: se conserva la última, de modo que un silencio entre
//! pistas no dispara un boost que después habría que recortar.
//!
//! # Limiter
//!
//! Después de la ganancia, cada muestra se satura al techo
//! ([`AgcSettings::limiter_ceiling_dbfs`], 0 dBFS por defecto). El medidor
//! compartido [`PeakMeter`] publica el pico de salida y si la guarda actuó.
//! Es la misma guarda de última hora que usa ReplayGain, no una compresión:
//! AGC ya mueve el nivel, el limiter solo impide que un transitorio supere
//! fondo de escala.
//!
//! # Uso
//!
//! [`AgcSource`] envuelve cualquier [`rodio::Source`] y reenvía canales,
//! frecuencia, duración, span y seek, igual que el adaptador de ganancia.
//!
//! ```text
//! use std::num::NonZero;
//!
//! use rodio::buffer::SamplesBuffer;
//! use syncify_player::agc::{AgcSettings, AgcSource};
//!
//! let channels = NonZero::new(1u16).unwrap();
//! let rate = NonZero::new(44_100u32).unwrap();
//! let source = SamplesBuffer::new(channels, rate, vec![0.5f32; 44_100]);
//! let normalized: Vec<f32> = AgcSource::with_settings(
//!     source,
//!     AgcSettings::enabled().with_target_lufs(-18.0),
//! )
//! .collect();
//! assert_eq!(normalized.len(), 44_100);
//! ```
//!
//! El ejemplo no se compila como doctest: en Windows el linker de doctests no
//! resuelve la CRT de las dependencias de audio. El comportamiento está
//! cubierto por `tests/agc_test.rs`.

use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};

use crate::gain::{PeakMeter, DEFAULT_LIMITER_CEILING_DBFS, REPLAYGAIN_REFERENCE_LUFS};

/// Target por defecto: la referencia ReplayGain 2.0. Así el modo AGC y el modo
/// ReplayGain comparten el mismo punto de partida y el usuario solo mueve un
/// control.
pub const DEFAULT_AGC_TARGET_LUFS: f32 = REPLAYGAIN_REFERENCE_LUFS;

/// Suelo del target del motor, en LUFS. La capa de preferencias usa un rango
/// más estrecho (-35..=-6); este es solo el límite de seguridad del DSP.
pub const MIN_AGC_TARGET_LUFS: f32 = -60.0;
/// Techo del target del motor, en LUFS.
pub const MAX_AGC_TARGET_LUFS: f32 = 0.0;

/// Boost máximo que puede aplicar AGC, en dB. Una pista muy baja no se sube
/// sin límite: eso amplificaría ruido de fondo.
pub const AGC_MAX_GAIN_DB: f32 = 12.0;
/// Atenuación máxima que puede aplicar AGC, en dB.
pub const AGC_MIN_GAIN_DB: f32 = -24.0;

/// Ventana de medida de sonoridad, en segundos (momentary de EBU R128).
const LOUDNESS_WINDOW_SECONDS: f64 = 0.4;
/// Cada cuánto se recalcula la sonoridad de la ventana, en segundos.
const LOUDNESS_UPDATE_SECONDS: f64 = 0.05;
/// Constante de suavizado de la ganancia, en segundos.
const GAIN_SMOOTHING_SECONDS: f64 = 0.08;
/// Energía media por debajo de la cual la ventana es silencio práctico.
const SILENCE_MEAN_SQUARE: f64 = 1e-12;
/// Término constante de la fórmula de sonoridad de ITU-R BS.1770.
const LOUDNESS_OFFSET: f64 = -0.691;

/// Ajustes del motor AGC.
///
/// El modo por defecto es **apagado**: con `enabled = false` el adaptador
/// devuelve cada muestra sin tocarla. La activación la decide el ajuste de
/// reproducción persistido, que nunca puede pedir AGC y ReplayGain a la vez.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AgcSettings {
    /// Activa la nivelación. Por defecto, apagada.
    pub enabled: bool,
    /// Target de sonoridad en LUFS.
    pub target_lufs: f32,
    /// Techo del limiter en dBFS (≤ 0; por encima de 0 no evitaría clipping).
    pub limiter_ceiling_dbfs: f32,
}

impl Default for AgcSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            target_lufs: DEFAULT_AGC_TARGET_LUFS,
            limiter_ceiling_dbfs: DEFAULT_LIMITER_CEILING_DBFS,
        }
    }
}

impl AgcSettings {
    /// AGC apagado: pasa el audio sin tocarlo.
    pub fn disabled() -> Self {
        Self::default()
    }

    /// AGC encendido con target y techo por defecto.
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    /// Fija el target en LUFS. Un valor no finito cae al default y el resto se
    /// satura al rango seguro del DSP.
    pub fn with_target_lufs(mut self, target_lufs: f32) -> Self {
        self.target_lufs = if target_lufs.is_finite() {
            target_lufs.clamp(MIN_AGC_TARGET_LUFS, MAX_AGC_TARGET_LUFS)
        } else {
            DEFAULT_AGC_TARGET_LUFS
        };
        self
    }

    /// Fija el techo del limiter en dBFS, saturado a `[-120, 0]`.
    pub fn with_limiter_ceiling_dbfs(mut self, dbfs: f32) -> Self {
        self.limiter_ceiling_dbfs = if dbfs.is_finite() {
            dbfs.clamp(-120.0, DEFAULT_LIMITER_CEILING_DBFS)
        } else {
            DEFAULT_LIMITER_CEILING_DBFS
        };
        self
    }

    fn linear_ceiling(&self) -> f64 {
        db_to_linear(self.limiter_ceiling_dbfs as f64)
    }
}

/// Adaptador de [`rodio::Source`] que nivela dinámicamente hacia el target.
///
/// El análisis es *feed-forward*: mide la energía de entrada filtrada, de modo
/// que la ganancia aplicada no contamina la medida. La primera ventana llena
/// fija la ganancia de una vez; a partir de ahí se interpola. Un seek exitoso
/// descarta el estado (filtros, ventana y ganancia) para que el tramo nuevo no
/// herede la cola del anterior.
#[derive(Debug)]
pub struct AgcSource<S> {
    input: S,
    settings: AgcSettings,
    meter: PeakMeter,
    filters: Vec<KWeighting>,
    channels: usize,
    frame: usize,
    /// Anillo de energía cuadrática de la ventana de 400 ms (muestras
    /// intercaladas de todos los canales).
    ring: Vec<f64>,
    ring_pos: usize,
    ring_sum: f64,
    ring_filled: usize,
    block_remaining: usize,
    block_samples: usize,
    current_gain: f64,
    target_gain: f64,
    smooth_coeff: f64,
    first_measurement: bool,
    ceiling: f64,
}

impl<S: Source> AgcSource<S> {
    /// Envuelve una fuente con los ajustes dados.
    pub fn with_settings(input: S, settings: AgcSettings) -> Self {
        let sample_rate = input.sample_rate().get();
        let channels = input.channels().get() as usize;
        let window_samples = ((sample_rate as f64 * LOUDNESS_WINDOW_SECONDS).round() as usize)
            .max(1)
            .saturating_mul(channels);
        let block_samples = ((sample_rate as f64 * LOUDNESS_UPDATE_SECONDS).round() as usize)
            .max(1)
            .saturating_mul(channels);
        let smooth_coeff = 1.0 - (-1.0 / (GAIN_SMOOTHING_SECONDS * sample_rate as f64)).exp();
        Self {
            input,
            settings,
            meter: PeakMeter::new(),
            filters: (0..channels)
                .map(|_| KWeighting::new(sample_rate))
                .collect(),
            channels,
            frame: 0,
            ring: vec![0.0; window_samples],
            ring_pos: 0,
            ring_sum: 0.0,
            ring_filled: 0,
            block_remaining: block_samples,
            block_samples,
            current_gain: 1.0,
            target_gain: 1.0,
            smooth_coeff,
            first_measurement: true,
            ceiling: settings.linear_ceiling(),
        }
    }

    /// Ajustes vigentes.
    pub fn settings(&self) -> AgcSettings {
        self.settings
    }

    /// Asa compartida al medidor. Tómala **antes** de mover la fuente al
    /// backend; clonarla conserva acceso a los valores acumulados.
    pub fn meter(&self) -> PeakMeter {
        self.meter.clone()
    }

    /// Fuente original.
    pub fn inner(&self) -> &S {
        &self.input
    }

    /// Fuente original, mutable.
    pub fn inner_mut(&mut self) -> &mut S {
        &mut self.input
    }

    /// Desenvuelve la fuente original descartando el medidor y el análisis.
    pub fn into_inner(self) -> S {
        self.input
    }

    /// Ganancia lineal aplicada en la última muestra (para diagnóstico y
    /// tests). El valor cambia muestra a muestra mientras la nivelación está
    /// activa.
    pub fn current_gain(&self) -> f32 {
        self.current_gain as f32
    }

    fn reset_analysis(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.ring.fill(0.0);
        self.ring_pos = 0;
        self.ring_sum = 0.0;
        self.ring_filled = 0;
        self.block_remaining = self.block_samples;
        self.frame = 0;
        self.current_gain = 1.0;
        self.target_gain = 1.0;
        self.first_measurement = true;
    }

    fn update_loudness(&mut self) {
        if self.ring_filled < self.ring.len() {
            return;
        }
        let mean_square = self.ring_sum / self.ring.len() as f64;
        if !mean_square.is_finite() || mean_square <= SILENCE_MEAN_SQUARE {
            // Silencio: se conserva la ganancia vigente para no bombear.
            return;
        }
        let loudness = LOUDNESS_OFFSET + 10.0 * mean_square.log10();
        let desired_db = (self.settings.target_lufs as f64 - loudness)
            .clamp(AGC_MIN_GAIN_DB as f64, AGC_MAX_GAIN_DB as f64);
        self.target_gain = db_to_linear(desired_db);
        if self.first_measurement {
            self.current_gain = self.target_gain;
            self.first_measurement = false;
        }
    }
}

impl<S: Source> Iterator for AgcSource<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.input.next()?;
        if !self.settings.enabled {
            return Some(sample);
        }

        let channel = self.frame;
        self.frame = (self.frame + 1) % self.channels;
        let filtered = self.filters[channel].process(sample);
        let energy = if filtered.is_finite() {
            filtered * filtered
        } else {
            0.0
        };

        if self.ring_filled < self.ring.len() {
            self.ring[self.ring_pos] = energy;
            self.ring_sum += energy;
            self.ring_filled += 1;
        } else {
            self.ring_sum += energy - self.ring[self.ring_pos];
            self.ring[self.ring_pos] = energy;
        }
        self.ring_pos += 1;
        if self.ring_pos == self.ring.len() {
            self.ring_pos = 0;
        }

        self.block_remaining -= 1;
        if self.block_remaining == 0 {
            self.block_remaining = self.block_samples;
            self.update_loudness();
        }

        self.current_gain += (self.target_gain - self.current_gain) * self.smooth_coeff;
        let gained = sample as f64 * self.current_gain;
        let output = gained.clamp(-self.ceiling, self.ceiling) as f32;
        if gained > self.ceiling || gained < -self.ceiling {
            self.meter.mark_limited();
        }
        if gained.is_finite() {
            self.meter.record(gained.abs() as f32, output.abs());
        }
        Some(output)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.input.size_hint()
    }
}

impl<S: Source> Source for AgcSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.input.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.input.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.input.try_seek(pos)?;
        self.reset_analysis();
        Ok(())
    }
}

/// Coeficientes de un biquad en forma directa II traspuesta.
#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadCoeffs {
    fn process(&self, x: f64, state: &mut BiquadState) -> f64 {
        let y = self.b0 * x + state.z1;
        state.z1 = self.b1 * x - self.a1 * y + state.z2;
        state.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Filtro K de ITU-R BS.1770: estantería de agudos + paso alto.
#[derive(Debug, Clone, Copy)]
struct KWeighting {
    shelf: BiquadCoeffs,
    high_pass: BiquadCoeffs,
    shelf_state: BiquadState,
    high_pass_state: BiquadState,
}

impl KWeighting {
    fn new(sample_rate: u32) -> Self {
        let (shelf, high_pass) = k_weighting_coeffs(sample_rate);
        Self {
            shelf,
            high_pass,
            shelf_state: BiquadState::default(),
            high_pass_state: BiquadState::default(),
        }
    }

    fn process(&mut self, sample: f32) -> f64 {
        let shelved = self.shelf.process(f64::from(sample), &mut self.shelf_state);
        self.high_pass.process(shelved, &mut self.high_pass_state)
    }

    fn reset(&mut self) {
        self.shelf_state = BiquadState::default();
        self.high_pass_state = BiquadState::default();
    }
}

/// Deriva los dos biquads del filtro K para una frecuencia de muestreo.
///
/// Las fórmulas son las del prototipo analógico de BS.1770 con transformada
/// bilineal y pre-warping; `f0` se acota a 0.45·fs para no cruzar Nyquist en
/// frecuencias de muestreo bajas.
fn k_weighting_coeffs(sample_rate: u32) -> (BiquadCoeffs, BiquadCoeffs) {
    let fs = f64::from(sample_rate);
    let nyquist_guard = 0.45 * fs;

    let f0 = 1681.974450955533_f64.min(nyquist_guard);
    let gain_db = 3.999843853973347_f64;
    let q = 0.7071752369554196_f64;
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = BiquadCoeffs {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };

    let f0 = 38.13547087602444_f64.min(nyquist_guard);
    let q = 0.5003270373238773_f64;
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = BiquadCoeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };

    (shelf, high_pass)
}

fn db_to_linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}
