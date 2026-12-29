//! Motor de reproducción local nativo de Syncify.
//!
//! Fase 1 del plan de reproducción: sustituye la ruta `<audio>` + custom scheme
//! `syncify-media://` (rota: el motor media de WebKitGTK falla con `FormatError`
//! al consumirla — ver `docs/auditoria/playback-fase0-evidencia-2026-10-17.md`)
//! por decodificación y salida en Rust puro:
//!
//! - **Salida**: `cpal` a través de `rodio` (ALSA/PipeWire en Linux, WASAPI en Windows).
//! - **Decodificación**: `symphonia` a través de `rodio` (FLAC 16/24-bit, MP3, M4A/AAC,
//!   WAV, Ogg Vorbis).
//! - Sin GStreamer, sin WebKit y sin dependencias externas en el camino de audio.
//!
//! El motor es síncrono y no conoce la cola, el historial ni el crédito de escucha
//! (eso vive en la capa Tauri/UI). Aquí solo hay: cargar → reproducir → pausar →
//! reanudar → buscar → parar, con estado y posición legibles en cualquier momento.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rodio::stream::MixerDeviceSink;
use rodio::{Decoder, Player, Source};

use crate::agc::{AgcSettings, AgcSource};
use crate::crossfade::{
    CrossfadeCancel, CrossfadeConfig, CrossfadeError, CrossfadeSource, CutHandle, CutSource,
};
use crate::device::open_rodio_sink;
use crate::eq::{EqSettings, EqSource};
use crate::gain::{GainMode, GainSettings, GainSource, ReplayGain};

pub mod agc;
pub mod crossfade;
pub mod device;
pub mod sim;

pub use crate::device::{
    list_output_devices, resolve_output_device_status, OutputDeviceInfo, OutputDeviceStatus,
    OUTPUT_DEVICE_OPEN_FAILED_REASON, OUTPUT_DEVICE_UNAVAILABLE_REASON,
};

/// Errores del motor. Texto legible en inglés (la UI los sanea antes de mostrarlos).
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// No hay dispositivo de salida por defecto (o `cpal` no pudo abrirlo).
    #[error("no default audio output available: {0}")]
    OutputUnavailable(String),
    /// El archivo no existe o no se puede leer. La ruta se registra en el log,
    /// nunca viaja en el mensaje (la UI lo muestra tal cual).
    #[error("audio file not found")]
    FileNotFound,
    /// `symphonia`/`rodio` no pudieron decodificar el archivo.
    #[error("could not decode audio file: {0}")]
    Decode(String),
    /// La fuente cargada no soporta búsqueda.
    #[error("seek not supported by the loaded source")]
    SeekNotSupported,
    /// No hay pista cargada sobre la que actuar.
    #[error("no track is loaded")]
    NothingLoaded,
    /// Ya hay una pista encadenada esperando su turno: no se puede precargar
    /// una segunda sin hueco (el encadenado es de una pista).
    #[error("a next track is already prefetched")]
    PrefetchAlreadyQueued,
}

/// Información de la pista cargada.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedTrack {
    /// Ruta tal y como la entregó el llamador (no canonicalizada para mostrarla).
    pub path: PathBuf,
    /// Duración reportada por el decodificador, si el contenedor la conoce.
    pub duration: Option<Duration>,
}

/// Estado observable del motor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    /// Sin pista cargada o pista detenida.
    Stopped,
    /// Reproduciendo ahora mismo.
    Playing,
    /// Pausado (la pista sigue cargada en su posición).
    Paused,
}

/// Contrato de la salida de audio que el motor gobierna.
///
/// Producción: `RodioBackend` (rodio + cpal sobre el dispositivo por defecto).
/// Las pruebas y la tooling pueden inyectar un backend simulado con
/// [`PlayerEngine::with_backend`] (véase [`sim::SimulatedBackend`]) para
/// caracterizar el motor sin dispositivo de audio ni red.
///
/// Todas las operaciones son `&self` con mutación interior, igual que el
/// `Player` de rodio que envuelve la implementación de producción.
pub trait PlaybackBackend: Send {
    /// Encola una fuente (decodificador o decodificador filtrado por el EQ),
    /// sustituyendo a la anterior.
    fn append(&self, source: EngineSource);
    fn play(&self);
    fn pause(&self);
    fn is_paused(&self) -> bool;
    /// Vacía la cola; la pista deja de estar cargada para el motor.
    fn stop(&self);
    fn set_volume(&self, volume: f32);
    fn set_speed(&self, rate: f32);
    /// Busca una posición absoluta. Acotar por el final de la pista es
    /// responsabilidad del motor; rodio además satura por su cuenta.
    fn try_seek(&self, pos: Duration) -> Result<(), rodio::source::SeekError>;
    fn get_pos(&self) -> Duration;
    /// `true` cuando no queda ninguna fuente en cola (parada o fin natural).
    fn empty(&self) -> bool;
    /// Fuentes todavía encoladas, incluida la que suena: `0` = fin natural o
    /// parada, `1` = la actual, `2` = actual + siguiente encadenada.
    fn queued_sources(&self) -> usize;
}

/// Fuente decodificada que el motor entrega al backend (symphonia vía rodio).
pub type EngineDecoder = Decoder<BufReader<std::fs::File>>;

/// Fuente que el motor entrega al backend: el decodificador, con o sin la
/// cascada de EQ delante. Se borra el tipo para que el backend no dependa de la
/// configuración de EQ vigente; el adaptador `EqSource` ya reenvía canales,
/// frecuencia, duración, span y seek.
pub type EngineSource = Box<dyn Source<Item = f32> + Send>;

/// Salida de producción: rodio + cpal sobre el sink por defecto.
struct RodioBackend {
    /// Se conserva para mantener vivo el stream de salida (`cpal`).
    _sink: MixerDeviceSink,
    player: Player,
}

impl RodioBackend {
    /// Abre un dispositivo de salida en modo compartido (`None` = defecto del SO).
    fn open(device_id: Option<&str>) -> Result<(Self, OutputDeviceStatus), EngineError> {
        let (sink, status) = open_rodio_sink(device_id)?;
        let player = Player::connect_new(sink.mixer());
        Ok((
            Self {
                _sink: sink,
                player,
            },
            status,
        ))
    }
}

/// Abre un backend de salida nativo (`rodio` + `cpal`) en modo compartido sin
/// necesitar el lock del motor. Útil para ejecutar la apertura en un hilo
/// bloqueante y luego instalarlo con [`PlayerEngine::switch_backend`].
pub fn open_output_backend(
    device_id: Option<&str>,
) -> Result<(Box<dyn PlaybackBackend>, OutputDeviceStatus), EngineError> {
    let (backend, status) = RodioBackend::open(device_id)?;
    Ok((Box::new(backend), status))
}

impl PlaybackBackend for RodioBackend {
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

    fn try_seek(&self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.player.try_seek(pos)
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

/// Estado del encadenado gapless de la pista siguiente.
///
/// El motor solo conoce el fichero siguiente que el llamador precargó: la
/// decisión de qué entrada de la cola toca vive en la capa que conoce la cola.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GaplessState {
    /// No hay siguiente precargada.
    Idle,
    /// La siguiente fuente ya está encolada en el backend: el encadenado no
    /// abrirá otro dispositivo ni pasará por silencio.
    Queued { path: PathBuf },
    /// El último prefetch falló; al terminar la pista actual habrá un hueco
    /// (la cola sigue intacta y el avance normal decide qué suena después).
    Failed { reason: String },
}

/// Estado observable del crossfade (#137) para la UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrossfadeState {
    /// Ajuste a 0 s: transiciones gapless.
    Off,
    /// Activado, sin pista siguiente encadenada todavía.
    Waiting,
    /// La mezcla con la siguiente está preparada y empezará al llegar a la cola.
    Armed { fade: Duration },
    /// La pista actual está entrando mezclada con la anterior.
    Mixing { fade: Duration },
    /// Activado, pero la próxima transición será gapless (motivo honesto).
    Gapless { reason: String },
}

impl CrossfadeState {
    /// Etiqueta estable para el IPC: `off|waiting|armed|mixing|gapless`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Waiting => "waiting",
            Self::Armed { .. } => "armed",
            Self::Mixing { .. } => "mixing",
            Self::Gapless { .. } => "gapless",
        }
    }
}

/// Margen mínimo entre la posición actual y el inicio de la mezcla al
/// armarla: el hilo de audio sigue avanzando mientras el motor decodifica la
/// cola, y un corte ya rebasado repetiría audio.
pub const CROSSFADE_ARM_MARGIN: Duration = Duration::from_millis(250);

/// Mezcla más corta que merece la pena armar; por debajo se queda gapless.
pub const CROSSFADE_MIN_FADE: Duration = Duration::from_millis(50);

/// Mezcla armada entre la pista actual y la encadenada.
#[derive(Debug, Clone)]
struct ArmedCrossfade {
    cut_frame: u64,
    fade: Duration,
    cancel: CrossfadeCancel,
}

/// Mezcla imposible: la entrante (si no se consumió) y el motivo.
struct ArmFailure {
    incoming: Option<EngineSource>,
    reason: String,
}

impl ArmFailure {
    fn keep(incoming: Decoded, reason: impl Into<String>) -> Self {
        Self {
            incoming: Some(incoming.source),
            reason: reason.into(),
        }
    }
}

/// Instantánea inmutable de los ajustes DSP para preparar una fuente fuera
/// del lock de [`PlayerEngine`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DspSnapshot {
    pub eq: EqSettings,
    pub gain: GainSettings,
    pub agc: AgcSettings,
    pub replaygain: ReplayGain,
}

impl Default for DspSnapshot {
    fn default() -> Self {
        Self {
            eq: EqSettings::flat(),
            gain: GainSettings::default(),
            agc: AgcSettings::disabled(),
            replaygain: ReplayGain::default(),
        }
    }
}

/// Fuente decodificada lista para el backend, con su asa de corte.
struct Decoded {
    source: EngineSource,
    duration: Option<Duration>,
    cut: CutHandle,
}

/// Pista ya abierta y decodificada con su cadena DSP aplicada, lista para
/// instalarse en un [`PlayerEngine`] sin volver a tocar el disco.
pub struct PreparedTrack {
    path: PathBuf,
    decoded: Decoded,
    replaygain: ReplayGain,
}

impl PreparedTrack {
    /// Ruta original de la pista preparada.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Duración reportada por el decodificador, si el contenedor la conoce.
    pub fn duration(&self) -> Option<Duration> {
        self.decoded.duration
    }
}

/// Resultado de preparar una carga fuera del lock del motor: opcionalmente un
/// backend de audio recién abierto y la pista ya decodificada.
pub struct PreparedLoad {
    pub backend: Option<(Box<dyn PlaybackBackend>, OutputDeviceStatus)>,
    pub track: PreparedTrack,
}

/// Abre y decodifica un fichero con una instantánea de ajustes DSP, sin tocar
/// el backend ni requerir `&mut PlayerEngine`. Cadena fija de ADR-0014:
/// EQ → ganancia (AGC **o** ReplayGain) → limiter → corte.
fn decode_source_with_dsp(path: &Path, dsp: DspSnapshot) -> Result<Decoded, EngineError> {
    if !path.is_file() {
        tracing::warn!("player: file not found: {}", path.display());
        return Err(EngineError::FileNotFound);
    }

    let file = std::fs::File::open(path).map_err(|e| {
        tracing::warn!("player: could not open {}: {e}", path.display());
        EngineError::FileNotFound
    })?;
    // El impl `TryFrom<File>` fija `byte_len` desde los metadatos y activa el
    // seek: imprescindible para duración fiable (MP3/Vorbis) y para contenedores
    // como MP4 cuyo `moov` puede estar al final del archivo.
    let decoder = Decoder::try_from(file).map_err(|e| EngineError::Decode(e.to_string()))?;
    let duration = rodio::Source::total_duration(&decoder);
    let mut source: EngineSource = if dsp.eq.is_flat() {
        Box::new(decoder)
    } else {
        Box::new(EqSource::new(decoder, dsp.eq))
    };
    if dsp.agc.enabled {
        source = Box::new(AgcSource::with_settings(source, dsp.agc));
    } else if dsp.gain.mode != GainMode::Off {
        source = Box::new(GainSource::with_settings(source, dsp.gain, &dsp.replaygain));
    }
    // El corte es transparente hasta que un crossfade lo arma.
    let source = CutSource::new(source);
    let cut = source.handle();
    Ok(Decoded {
        source: Box::new(source),
        duration,
        cut,
    })
}

/// Decodifica una pista con la instantánea DSP indicada sin requerir el lock
/// del motor. Pensada para ejecutarse en un hilo bloqueante (`spawn_blocking`)
/// e instalarse después con [`PlayerEngine::install_prepared`].
pub fn prepare_track(path: &Path, dsp: DspSnapshot) -> Result<PreparedTrack, EngineError> {
    let decoded = decode_source_with_dsp(path, dsp)?;
    Ok(PreparedTrack {
        path: path.to_path_buf(),
        decoded,
        replaygain: dsp.replaygain,
    })
}

/// Prepara una carga completa fuera del lock del motor: abre el dispositivo de
/// salida vía [`open_output_backend`] si `open_backend` es `true`, y decodifica
/// la pista con la instantánea DSP indicada.
pub fn prepare_track_load(
    device_id: Option<&str>,
    open_backend: bool,
    path: &Path,
    dsp: DspSnapshot,
) -> Result<PreparedLoad, EngineError> {
    let backend = if open_backend {
        Some(open_output_backend(device_id)?)
    } else {
        None
    };
    let track = prepare_track(path, dsp)?;
    Ok(PreparedLoad { backend, track })
}

/// Motor de reproducción. Mantiene un único stream de salida abierto durante
/// toda la sesión (abrirlo por pista produce chasquidos y desperdicia el buffer).
pub struct PlayerEngine {
    backend: Box<dyn PlaybackBackend>,
    loaded: Option<LoadedTrack>,
    /// Siguiente pista ya encolada en el backend. Mientras exista, la cola del
    /// backend tiene dos fuentes y la transición es continua.
    chained: Option<LoadedTrack>,
    /// Último fallo de prefetch, para publicar un estado honesto (habrá hueco).
    prefetch_failure: Option<String>,
    volume: f32,
    rate: f32,
    eq: EqSettings,
    /// Ganancia ReplayGain; `Off` mientras AGC esté activo.
    gain: GainSettings,
    /// Nivelación dinámica, alternativa excluyente a ReplayGain.
    agc: AgcSettings,
    /// Etiquetas ReplayGain de la pista cargada: toda reconstrucción de la
    /// fuente (EQ, ganancia, cola de crossfade) las reutiliza.
    loaded_replaygain: ReplayGain,
    /// Etiquetas de la siguiente encadenada; pasan a `loaded_replaygain` al
    /// relevo.
    chained_replaygain: Option<ReplayGain>,
    /// Ajuste de crossfade para la próxima transición (#137).
    crossfade: CrossfadeConfig,
    /// Asa de corte de la pista que suena.
    current_cut: Option<CutHandle>,
    /// Asa de corte de la pista encadenada (pasa a `current_cut` al relevo).
    chained_cut: Option<CutHandle>,
    /// Mezcla armada hacia la pista encadenada.
    armed: Option<ArmedCrossfade>,
    /// Mezcla con la que entró la pista actual (para publicar `Mixing`).
    mixing: Option<ArmedCrossfade>,
    /// Motivo por el que la próxima transición será gapless pese al ajuste.
    crossfade_fallback: Option<String>,
    /// Estado observable del dispositivo de salida activo (incluido fallback).
    output_status: OutputDeviceStatus,
}

impl PlayerEngine {
    /// Abre el dispositivo de salida por defecto una sola vez.
    pub fn new() -> Result<Self, EngineError> {
        Self::with_output_device(None)
    }

    /// Abre un dispositivo de salida específico (`None` = defecto del SO),
    /// degradando al defecto del SO si el dispositivo pedido no está disponible.
    pub fn with_output_device(device_id: Option<&str>) -> Result<Self, EngineError> {
        let (backend, status) = open_output_backend(device_id)?;
        Ok(Self::with_backend_and_status(backend, status))
    }

    /// Motor sobre un backend inyectado: pruebas y tooling sin dispositivo de
    /// audio. La producción usa [`PlayerEngine::new`] o
    /// [`PlayerEngine::with_output_device`].
    pub fn with_backend(backend: Box<dyn PlaybackBackend>) -> Self {
        Self::with_backend_and_status(backend, OutputDeviceStatus::system_default())
    }

    /// Motor sobre un backend inyectado con un estado de salida explícito.
    pub fn with_backend_and_status(
        backend: Box<dyn PlaybackBackend>,
        output_status: OutputDeviceStatus,
    ) -> Self {
        Self {
            backend,
            loaded: None,
            chained: None,
            prefetch_failure: None,
            volume: 1.0,
            rate: 1.0,
            eq: EqSettings::flat(),
            gain: GainSettings::default(),
            agc: AgcSettings::disabled(),
            loaded_replaygain: ReplayGain::default(),
            chained_replaygain: None,
            crossfade: CrossfadeConfig::OFF,
            current_cut: None,
            chained_cut: None,
            armed: None,
            mixing: None,
            crossfade_fallback: None,
            output_status,
        }
    }

    /// Estado del dispositivo de salida activo (incluye fallback si aplica).
    pub fn output_device_status(&self) -> &OutputDeviceStatus {
        &self.output_status
    }

    /// Sustituye el backend de salida en caliente, preservando la pista activa,
    /// posición, volumen, ritmo, estado pausa/reproducción y cadena DSP (EQ,
    /// ReplayGain, AGC, crossfade). Limpia el prefetch gapless pendiente para
    /// que los metadatos de la siguiente pista no diverjan del nuevo sink.
    pub fn switch_backend(
        &mut self,
        new_backend: Box<dyn PlaybackBackend>,
        status: OutputDeviceStatus,
    ) -> Result<(), EngineError> {
        let active_restore = match (&self.loaded, self.state()) {
            (Some(loaded), EngineState::Playing) => {
                Some((loaded.path.clone(), self.position(), true))
            }
            (Some(loaded), EngineState::Paused) => {
                Some((loaded.path.clone(), self.position(), false))
            }
            _ => None,
        };

        self.backend.stop();
        self.backend = new_backend;
        self.output_status = status;
        self.chained = None;
        self.chained_replaygain = None;
        self.prefetch_failure = None;
        self.clear_crossfade();

        if let Some((path, position, was_playing)) = active_restore {
            self.load_with_gain(&path, was_playing, self.loaded_replaygain)?;
            if position > Duration::ZERO {
                if let Err(err) = self.seek(position) {
                    if !matches!(err, EngineError::SeekNotSupported) {
                        return Err(err);
                    }
                    tracing::warn!(
                        "player: seek not supported while restoring position after output switch"
                    );
                }
            }
        } else {
            self.backend.set_volume(self.volume);
            self.backend.set_speed(self.rate);
        }

        Ok(())
    }

    /// Cambia el dispositivo de salida nativo en caliente.
    pub fn switch_output_device(
        &mut self,
        device_id: Option<&str>,
    ) -> Result<OutputDeviceStatus, EngineError> {
        let (backend, status) = open_output_backend(device_id)?;
        self.switch_backend(backend, status.clone())?;
        Ok(status)
    }

    /// Abre y decodifica un fichero con el EQ y la ganancia vigentes, sin
    /// tocar el backend. Cadena fija de ADR-0014: EQ → ganancia (AGC **o**
    /// ReplayGain) → limiter → corte.
    ///
    /// La usan [`PlayerEngine::load`] y [`PlayerEngine::prefetch_next`]: la
    /// única diferencia entre ambas es cuándo y cómo se encola la fuente.
    fn decode_source(&self, path: &Path, rg: &ReplayGain) -> Result<Decoded, EngineError> {
        decode_source_with_dsp(
            path,
            DspSnapshot {
                eq: self.eq,
                gain: self.gain,
                agc: self.agc,
                replaygain: *rg,
            },
        )
    }

    /// Instala una pista previamente decodificada con [`prepare_track`] (y, si
    /// se aporta, sustituye el backend de salida por uno preabierto con
    /// [`open_output_backend`]), aplicando volumen, velocidad y `try_seek(0)`
    /// con la misma semántica que [`PlayerEngine::load_with_gain`].
    pub fn install_prepared(
        &mut self,
        prepared: PreparedTrack,
        autoplay: bool,
        new_backend: Option<(Box<dyn PlaybackBackend>, OutputDeviceStatus)>,
    ) -> LoadedTrack {
        let PreparedTrack {
            path,
            decoded:
                Decoded {
                    source,
                    duration,
                    cut,
                },
            replaygain,
        } = prepared;

        // Sustituir la pista anterior: `stop()` vacía la cola del reproductor,
        // incluida cualquier siguiente encadenada (y su mezcla armada).
        self.chained = None;
        self.chained_replaygain = None;
        self.loaded_replaygain = replaygain;
        self.prefetch_failure = None;
        self.clear_crossfade();
        self.current_cut = Some(cut);
        self.backend.stop();
        if let Some((backend, status)) = new_backend {
            self.backend = backend;
            self.output_status = status;
        }
        if !autoplay {
            self.backend.pause();
        }
        self.backend.append(source);
        self.backend.set_volume(self.volume);
        self.backend.set_speed(self.rate);
        // La posición latcheada por rodio (cada ~5 ms) puede devolver todavía el
        // valor de la pista anterior tras el swap, porque la fuente nueva aún no
        // ha corrido su reloj. Un seek a 0 la fija de forma determinista antes de
        // devolver (bloquea hasta el feedback del hilo de audio). El error de una
        // fuente sin soporte de seek se ignora: es un no-op.
        let _ = self.backend.try_seek(Duration::ZERO);
        if autoplay {
            self.backend.play();
        }

        let info = LoadedTrack { path, duration };
        self.loaded = Some(info.clone());
        tracing::info!(
            "player: {} {} ({:?})",
            if autoplay { "playing" } else { "loaded paused" },
            info.path.display(),
            info.duration
        );
        info
    }

    /// Carga un archivo local sustituyendo cualquier pista anterior (cola
    /// vaciada, posición a cero). Con `autoplay = false` la fuente queda
    /// cargada y **pausada** en la posición 0 (restauración de sesión).
    pub fn load(&mut self, path: &Path, autoplay: bool) -> Result<LoadedTrack, EngineError> {
        self.load_with_gain(path, autoplay, ReplayGain::default())
    }

    /// Como [`PlayerEngine::load`], con las etiquetas ReplayGain de la pista.
    pub fn load_with_gain(
        &mut self,
        path: &Path,
        autoplay: bool,
        replaygain: ReplayGain,
    ) -> Result<LoadedTrack, EngineError> {
        let prepared = prepare_track(
            path,
            DspSnapshot {
                eq: self.eq,
                gain: self.gain,
                agc: self.agc,
                replaygain,
            },
        )?;
        Ok(self.install_prepared(prepared, autoplay, None))
    }

    /// Carga y reproduce (equivale a `load(path, true)`).
    pub fn load_and_play(&mut self, path: &Path) -> Result<LoadedTrack, EngineError> {
        self.load(path, true)
    }

    /// Precarga la pista siguiente y la encola en el backend **sin parar** la
    /// actual: rodio la reproducirá en el mismo sink, sin abrir otro
    /// dispositivo ni pasar por silencio (gapless).
    ///
    /// La capa que conoce la cola decide qué fichero toca y llama aquí antes
    /// de que la pista actual termine. El fichero puede ser local o la caché
    /// local de un stream: el motor solo ve audio decodificable.
    ///
    /// Un fallo (fichero ausente, decodificación imposible) deja la pista
    /// actual intacta, registra [`GaplessState::Failed`] y devuelve el error:
    /// habrá hueco al terminar, y la cola seguirá su avance normal.
    pub fn prefetch_next(&mut self, path: &Path) -> Result<LoadedTrack, EngineError> {
        self.prefetch_next_with_gain(path, ReplayGain::default())
    }

    /// Como [`PlayerEngine::prefetch_next`], con las etiquetas ReplayGain de la
    /// pista siguiente.
    pub fn prefetch_next_with_gain(
        &mut self,
        path: &Path,
        replaygain: ReplayGain,
    ) -> Result<LoadedTrack, EngineError> {
        if self.loaded.is_none() {
            return Err(EngineError::NothingLoaded);
        }
        if self.chained.is_some() {
            return Err(EngineError::PrefetchAlreadyQueued);
        }
        let decoded = match self.decode_source(path, &replaygain) {
            Ok(decoded) => decoded,
            Err(err) => {
                self.prefetch_failure = Some(err.to_string());
                tracing::warn!(
                    "player: gapless prefetch failed for {}: {err}",
                    path.display()
                );
                return Err(err);
            }
        };
        let duration = decoded.duration;
        let (source, chained_cut) = self.chain_source(path, decoded, &replaygain)?;
        self.chained_cut = Some(chained_cut);
        self.backend.append(source);
        // El sink conserva volumen y ritmo entre fuentes, pero se reaplican
        // para que un backend que los guarde por fuente no los pierda.
        self.backend.set_volume(self.volume);
        self.backend.set_speed(self.rate);
        let info = LoadedTrack {
            path: path.to_path_buf(),
            duration,
        };
        self.chained = Some(info.clone());
        self.chained_replaygain = Some(replaygain);
        self.prefetch_failure = None;
        tracing::info!(
            "player: gapless prefetch queued {} ({:?})",
            info.path.display(),
            info.duration
        );
        Ok(info)
    }

    /// Prepara la fuente que se encola tras la actual: la entrante tal cual
    /// (gapless) o, con crossfade activado, la mezcla de la cola de la actual
    /// con la entrante, cortando la actual donde empieza la mezcla.
    ///
    /// Cualquier imposibilidad de mezclar (duración desconocida, formatos
    /// distintos, cola ya rebasada) degrada a gapless con motivo registrado.
    fn chain_source(
        &mut self,
        path: &Path,
        incoming: Decoded,
        incoming_replaygain: &ReplayGain,
    ) -> Result<(EngineSource, CutHandle), EngineError> {
        self.armed = None;
        self.crossfade_fallback = None;
        let cut = incoming.cut.clone();
        if !self.crossfade.is_enabled() {
            return Ok((incoming.source, cut));
        }
        match self.arm_crossfade(incoming) {
            Ok(source) => Ok((source, cut)),
            Err(ArmFailure { incoming, reason }) => {
                tracing::info!("player: crossfade falls back to gapless: {reason}");
                self.crossfade_fallback = Some(reason);
                match incoming {
                    Some(source) => Ok((source, cut)),
                    // La entrante se consumió al validar formatos: se reabre.
                    None => self
                        .decode_source(path, incoming_replaygain)
                        .map(|decoded| (decoded.source, decoded.cut)),
                }
            }
        }
    }

    /// Arma la mezcla. En error devuelve la entrante intacta si aún existe.
    fn arm_crossfade(&mut self, incoming: Decoded) -> Result<EngineSource, ArmFailure> {
        let Some(loaded) = self.loaded.clone() else {
            return Err(ArmFailure::keep(incoming, "no track is loaded"));
        };
        let Some(current_duration) = loaded.duration else {
            return Err(ArmFailure::keep(
                incoming,
                "current track has unknown duration",
            ));
        };
        let Some(cut) = self.current_cut.clone() else {
            return Err(ArmFailure::keep(incoming, "current track cannot be cut"));
        };
        let mut fade = self.crossfade.duration().min(current_duration);
        if let Some(incoming_duration) = incoming.duration {
            fade = fade.min(incoming_duration);
        }
        // La posición del backend es la que oye el usuario; el corte se mide
        // en frames de la fuente, con margen para lo que avance entre tanto.
        let position = self.position();
        let start = current_duration
            .saturating_sub(fade)
            .max(position + CROSSFADE_ARM_MARGIN);
        let fade = current_duration.saturating_sub(start);
        if fade < CROSSFADE_MIN_FADE {
            return Err(ArmFailure::keep(
                incoming,
                "too close to the end of the current track",
            ));
        }
        let mut tail = match self.decode_source(&loaded.path, &self.loaded_replaygain) {
            Ok(decoded) => decoded.source,
            Err(err) => return Err(ArmFailure::keep(incoming, err.to_string())),
        };
        if let Err(err) = tail.try_seek(start) {
            return Err(ArmFailure::keep(
                incoming,
                format!("cannot seek the tail: {err}"),
            ));
        }
        let mixed = match CrossfadeSource::new(tail, incoming.source, CrossfadeConfig::new(fade)) {
            Ok(mixed) => mixed,
            Err(err @ CrossfadeError::FormatMismatch { .. }) => {
                return Err(ArmFailure {
                    incoming: None,
                    reason: err.to_string(),
                })
            }
        };
        let cut_frame = cut.frames_for(start);
        cut.cut_at(cut_frame);
        let cancel = mixed.cancel_handle();
        self.armed = Some(ArmedCrossfade {
            cut_frame,
            fade,
            cancel,
        });
        tracing::info!("player: crossfade armed ({:?} from {:?})", fade, start);
        Ok(Box::new(mixed))
    }

    /// Desarma cualquier mezcla y retira el corte de la pista actual.
    fn clear_crossfade(&mut self) {
        if let Some(armed) = self.armed.take() {
            armed.cancel.cancel();
        }
        if let Some(cut) = &self.current_cut {
            cut.clear();
        }
        self.current_cut = None;
        self.chained_cut = None;
        self.mixing = None;
        self.crossfade_fallback = None;
    }

    /// Ajuste de crossfade para las próximas transiciones (#137).
    ///
    /// Desactivarlo con una mezcla ya armada la desarma: la transición
    /// pendiente vuelve a ser gapless. Un cambio de duración espera al
    /// próximo encadenado.
    pub fn set_crossfade(&mut self, config: CrossfadeConfig) {
        self.crossfade = config;
        if !config.is_enabled() {
            self.disarm_crossfade("crossfade disabled");
        }
    }

    /// Ajuste de crossfade vigente.
    pub fn crossfade(&self) -> CrossfadeConfig {
        self.crossfade
    }

    /// Desarma la mezcla pendiente sin tocar la cola del backend: la saliente
    /// suena hasta su final real y la entrante entra sin mezcla.
    fn disarm_crossfade(&self, reason: &str) {
        if let Some(armed) = &self.armed {
            if !armed.cancel.is_cancelled() {
                tracing::info!("player: crossfade disarmed ({reason})");
                armed.cancel.cancel();
                if let Some(cut) = &self.current_cut {
                    cut.clear();
                }
            }
        }
    }

    /// Estado del crossfade para la UI.
    pub fn crossfade_state(&self) -> CrossfadeState {
        if let Some(mixing) = &self.mixing {
            if !mixing.cancel.is_cancelled()
                && self.state() != EngineState::Stopped
                && self.position() < mixing.fade
            {
                return CrossfadeState::Mixing { fade: mixing.fade };
            }
        }
        if !self.crossfade.is_enabled() {
            return CrossfadeState::Off;
        }
        if let Some(armed) = &self.armed {
            return if armed.cancel.is_cancelled() {
                CrossfadeState::Gapless {
                    reason: "seek into the crossfade region".to_string(),
                }
            } else {
                CrossfadeState::Armed { fade: armed.fade }
            };
        }
        if let Some(reason) = &self.crossfade_fallback {
            return CrossfadeState::Gapless {
                reason: reason.clone(),
            };
        }
        if self.chained.is_some() {
            return CrossfadeState::Gapless {
                reason: "next track was queued before crossfade was enabled".to_string(),
            };
        }
        CrossfadeState::Waiting
    }

    /// Estado del encadenado gapless (para publicar el hueco de forma honesta).
    pub fn gapless_state(&self) -> GaplessState {
        if let Some(info) = &self.chained {
            GaplessState::Queued {
                path: info.path.clone(),
            }
        } else if let Some(reason) = &self.prefetch_failure {
            GaplessState::Failed {
                reason: reason.clone(),
            }
        } else {
            GaplessState::Idle
        }
    }

    /// Comprueba si la pista encadenada ya tomó el relevo y actualiza
    /// [`PlayerEngine::loaded`] a la nueva pista. Devuelve la pista que acaba
    /// de empezar, o `None` si la actual sigue sonando.
    ///
    /// El encadenado de rodio mantiene las dos fuentes en la misma cola: la
    /// posición del backend salta a la nueva sin silencio, pero el motor
    /// necesita este paso para que `loaded`, `duration` y `state` describan la
    /// pista que realmente suena. El ticker de la capa Tauri lo llama en cada
    /// paso; sin él, `track_ended` nunca sería cierto con una siguiente
    /// encolada.
    pub fn poll_gapless(&mut self) -> Option<LoadedTrack> {
        self.chained.as_ref()?;
        if self.backend.queued_sources() > 1 {
            return None;
        }
        let info = self.chained.take()?;
        self.loaded = Some(info.clone());
        self.loaded_replaygain = self.chained_replaygain.take().unwrap_or_default();
        self.prefetch_failure = None;
        self.current_cut = self.chained_cut.take();
        self.mixing = self
            .armed
            .take()
            .filter(|armed| !armed.cancel.is_cancelled());
        self.crossfade_fallback = None;
        tracing::info!(
            "player: gapless advanced to {} ({:?})",
            info.path.display(),
            info.duration
        );
        Some(info)
    }

    /// Ajuste de EQ que se aplicará en la próxima carga.
    ///
    /// No toca la reproducción en curso: es la vía de la capa Tauri para que el
    /// ajuste persistido esté listo antes de abrir la pista. Para aplicar el
    /// cambio a lo que ya suena, usar [`PlayerEngine::apply_eq`].
    pub fn set_eq(&mut self, settings: EqSettings) {
        self.eq = settings;
    }

    /// Ajuste de EQ vigente.
    pub fn eq(&self) -> &EqSettings {
        &self.eq
    }

    /// Aplica un ajuste nuevo reconstruyendo la fuente si hay una pista activa.
    ///
    /// El EQ no tiene estado compartido con el hilo de audio: el adaptador se
    /// construye de nuevo. Se conserva la posición y el estado pausa/reproducción
    /// para que el cambio no reinicie la escucha. Si el archivo ya no se puede
    /// abrir, el motor conserva la pista anterior y devuelve el error.
    pub fn apply_eq(&mut self, settings: EqSettings) -> Result<(), EngineError> {
        self.eq = settings;
        self.rebuild_active_source()
    }

    /// Ajuste de ganancia que se aplicará en la próxima carga. AGC y ReplayGain
    /// son excluyentes: con AGC activo, ReplayGain queda en `Off`.
    pub fn set_playback_gain(&mut self, mut gain: GainSettings, agc: AgcSettings) {
        if agc.enabled {
            gain.mode = GainMode::Off;
        }
        self.gain = gain;
        self.agc = agc;
    }

    /// Ajuste de ReplayGain y AGC vigente.
    pub fn playback_gain(&self) -> (GainSettings, AgcSettings) {
        (self.gain, self.agc)
    }

    /// Aplica un ajuste de ganancia nuevo a la pista activa, con las mismas
    /// garantías que [`PlayerEngine::apply_eq`].
    pub fn apply_playback_gain(
        &mut self,
        gain: GainSettings,
        agc: AgcSettings,
    ) -> Result<(), EngineError> {
        self.set_playback_gain(gain, agc);
        self.rebuild_active_source()
    }

    /// Reabre la pista activa con el DSP vigente conservando posición y
    /// pausa/reproducción.
    fn rebuild_active_source(&mut self) -> Result<(), EngineError> {
        let Some(loaded) = self.loaded.clone() else {
            return Ok(());
        };
        // Una pista terminada no se reabre: el ajuste espera a la próxima carga.
        if !matches!(self.state(), EngineState::Playing | EngineState::Paused) {
            return Ok(());
        }
        let position = self.position();
        let was_playing = matches!(self.state(), EngineState::Playing);
        self.load_with_gain(&loaded.path, was_playing, self.loaded_replaygain)?;
        if position > Duration::ZERO {
            self.seek(position)?;
        }
        Ok(())
    }

    /// Pausa si está reproduciendo (no-op en cualquier otro estado).
    pub fn pause(&self) {
        if !self.backend.is_paused() {
            self.backend.pause();
        }
    }

    /// Reanuda si hay una pista pausada.
    pub fn resume(&self) -> Result<(), EngineError> {
        if self.loaded.is_none() {
            return Err(EngineError::NothingLoaded);
        }
        if self.backend.is_paused() {
            self.backend.play();
        }
        Ok(())
    }

    /// Alterna pausa/reanudación. Sin pista cargada es un no-op.
    pub fn toggle(&self) {
        if self.loaded.is_none() {
            return;
        }
        if self.backend.is_paused() {
            self.backend.play();
        } else {
            self.backend.pause();
        }
    }

    /// Detiene y descarga la pista actual. El stream de salida sigue abierto.
    pub fn stop(&mut self) {
        self.backend.stop();
        self.loaded = None;
        self.chained = None;
        self.chained_replaygain = None;
        self.loaded_replaygain = ReplayGain::default();
        self.prefetch_failure = None;
        self.clear_crossfade();
    }

    /// Busca una posición absoluta. Fuera de rango se acota a `[0, duración]`
    /// (rodio ya acota por el final; aquí además se rechaza sin pista cargada).
    pub fn seek(&self, position: Duration) -> Result<(), EngineError> {
        let Some(loaded) = &self.loaded else {
            return Err(EngineError::NothingLoaded);
        };
        let clamped = match loaded.duration {
            Some(total) => position.min(total),
            None => position,
        };
        // Un seek nunca mezcla (#137): saltar dentro de la cola desarma la
        // mezcla pendiente, y un seek durante la entrada mezclada la abandona.
        if let (Some(armed), Some(cut)) = (&self.armed, &self.current_cut) {
            if cut.frames_for(clamped) >= armed.cut_frame {
                self.disarm_crossfade("seek into the crossfade region");
            }
        }
        if let Some(mixing) = &self.mixing {
            mixing.cancel.cancel();
        }
        self.backend.try_seek(clamped).map_err(|e| match e {
            rodio::source::SeekError::NotSupported { .. } => EngineError::SeekNotSupported,
            other => EngineError::Decode(other.to_string()),
        })
    }

    /// Volumen lineal `[0.0, 1.0+]` aplicado por el reproductor.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.max(0.0);
        self.backend.set_volume(self.volume);
    }

    /// Volumen actual.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Ritmo de reproducción (`1.0` = normal). rodio varía el tono con la
    /// velocidad (no hay time-stretch); el valor se reaplica en cada carga.
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
        self.backend.set_speed(self.rate);
    }

    /// Ritmo actual.
    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Estado observable. Una pista que llegó al final (cola vacía) se reporta
    /// como `Stopped` aunque `loaded` siga presente hasta el siguiente `stop()`.
    pub fn state(&self) -> EngineState {
        if self.loaded.is_none() || self.backend.empty() {
            EngineState::Stopped
        } else if self.backend.is_paused() {
            EngineState::Paused
        } else {
            EngineState::Playing
        }
    }

    /// Posición actual de reproducción (se congela al llegar al final).
    pub fn position(&self) -> Duration {
        self.backend.get_pos()
    }

    /// Duración de la pista cargada, si el contenedor la declara.
    pub fn duration(&self) -> Option<Duration> {
        self.loaded.as_ref().and_then(|l| l.duration)
    }

    /// Pista cargada actualmente.
    pub fn loaded(&self) -> Option<&LoadedTrack> {
        self.loaded.as_ref()
    }

    /// `true` cuando la pista terminó de reproducirse (la cola quedó vacía por
    /// final natural, no por `stop()`; `stop()` además limpia `loaded`).
    pub fn track_ended(&self) -> bool {
        self.loaded.is_some() && self.backend.empty()
    }
}

impl std::fmt::Debug for PlayerEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerEngine")
            .field("state", &self.state())
            .field("position", &self.position())
            .field("loaded", &self.loaded)
            .field("gapless", &self.gapless_state())
            .field("crossfade", &self.crossfade_state())
            .field("volume", &self.volume)
            .finish()
    }
}

pub mod eq;
pub mod gain;
