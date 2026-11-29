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

use rodio::stream::{DeviceSinkBuilder, MixerDeviceSink};
use rodio::{Decoder, Player, Source};

use crate::eq::{EqSettings, EqSource};

pub mod agc;
pub mod crossfade;
pub mod sim;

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
    /// Abre el dispositivo de salida por defecto una sola vez.
    fn new() -> Result<Self, EngineError> {
        let sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|e| EngineError::OutputUnavailable(e.to_string()))?;
        let player = Player::connect_new(sink.mixer());
        Ok(Self {
            _sink: sink,
            player,
        })
    }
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
}

impl PlayerEngine {
    /// Abre el dispositivo de salida por defecto una sola vez.
    pub fn new() -> Result<Self, EngineError> {
        Ok(Self::with_backend(Box::new(RodioBackend::new()?)))
    }

    /// Motor sobre un backend inyectado: pruebas y tooling sin dispositivo de
    /// audio. La producción usa [`PlayerEngine::new`].
    pub fn with_backend(backend: Box<dyn PlaybackBackend>) -> Self {
        Self {
            backend,
            loaded: None,
            chained: None,
            prefetch_failure: None,
            volume: 1.0,
            rate: 1.0,
            eq: EqSettings::flat(),
        }
    }

    /// Abre y decodifica un fichero con el EQ vigente, sin tocar el backend.
    ///
    /// La usan [`PlayerEngine::load`] y [`PlayerEngine::prefetch_next`]: la
    /// única diferencia entre ambas es cuándo y cómo se encola la fuente.
    fn decode_source(&self, path: &Path) -> Result<(EngineSource, Option<Duration>), EngineError> {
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
        let source: EngineSource = if self.eq.is_flat() {
            Box::new(decoder)
        } else {
            Box::new(EqSource::new(decoder, self.eq))
        };
        Ok((source, duration))
    }

    /// Carga un archivo local sustituyendo cualquier pista anterior (cola
    /// vaciada, posición a cero). Con `autoplay = false` la fuente queda
    /// cargada y **pausada** en la posición 0 (restauración de sesión).
    pub fn load(&mut self, path: &Path, autoplay: bool) -> Result<LoadedTrack, EngineError> {
        let (source, duration) = self.decode_source(path)?;

        // Sustituir la pista anterior: `stop()` vacía la cola del reproductor,
        // incluida cualquier siguiente encadenada.
        self.chained = None;
        self.prefetch_failure = None;
        self.backend.stop();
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

        let info = LoadedTrack {
            path: path.to_path_buf(),
            duration,
        };
        self.loaded = Some(info.clone());
        tracing::info!(
            "player: {} {} ({:?})",
            if autoplay { "playing" } else { "loaded paused" },
            info.path.display(),
            info.duration
        );
        Ok(info)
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
        if self.loaded.is_none() {
            return Err(EngineError::NothingLoaded);
        }
        if self.chained.is_some() {
            return Err(EngineError::PrefetchAlreadyQueued);
        }
        let (source, duration) = match self.decode_source(path) {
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
        self.prefetch_failure = None;
        tracing::info!(
            "player: gapless prefetch queued {} ({:?})",
            info.path.display(),
            info.duration
        );
        Ok(info)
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
        self.prefetch_failure = None;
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
        let Some(loaded) = self.loaded.clone() else {
            return Ok(());
        };
        // Una pista terminada no se reabre: el ajuste espera a la próxima carga.
        if !matches!(self.state(), EngineState::Playing | EngineState::Paused) {
            return Ok(());
        }
        let position = self.position();
        let was_playing = matches!(self.state(), EngineState::Playing);
        self.load(&loaded.path, was_playing)?;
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
        self.prefetch_failure = None;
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
            .field("volume", &self.volume)
            .finish()
    }
}

pub mod eq;
pub mod gain;
