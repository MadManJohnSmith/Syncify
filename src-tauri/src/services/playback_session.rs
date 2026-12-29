//! Sesión de reproducción (ADR-0024): la puerta única de UNA pista.
//!
//! Extraída de `commands::player` con comportamiento idéntico (Fase B de P6):
//! resuelve la fuente (fichero local → caché completa → streaming progresivo o
//! DASH), gobierna el transporte sobre el motor (`syncify-player`), la
//! frontera de streaming y la generación (`seq`), y produce un paso de tick
//! para que el ticker del comando emita `player:tick`, `player:ended`, MPRIS y
//! el estado de stream.
//!
//! Reparto:
//! - Aquí: la sesión (estado del motor, generación, prime/frontera, spawns de
//!   descarga). La resolución de streaming es inyectable (`StreamResolver`);
//!   producción usa `streaming::resolve_stream_for_track`.
//! - En `commands::player`: los comandos Tauri delegan en la sesión y el
//!   ticker de 250 ms consume `PlayerState::tick()`.
//! - En la UI (`usePlayer.ts`): cola, historial, modos, crédito de escucha y
//!   persistencia.
//!
//! Eventos (el frontend descarta todo lo que no case con su `seq`):
//! - `player:tick {seq, state, position_sec, duration_sec}` — cada 250 ms
//!   mientras suena, y una vez tras cada cambio de transporte (carga, pausa,
//!   seek en pausa...).
//! - `player:ended {seq}` — una única vez por carga cuando la pista llegó a su
//!   final natural (no con `player_stop`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use sqlx::SqlitePool;
use syncify_player::agc::AgcSettings;
use syncify_player::crossfade::CrossfadeConfig;
use syncify_player::eq::EqSettings;
use syncify_player::gain::{GainSettings, ReplayGain};
use syncify_player::{
    DspSnapshot, EngineError, EngineState, GaplessState, OutputDeviceStatus, PlaybackBackend,
    PlayerEngine,
};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

use super::mpris::PlaybackStatus;
use super::stream_cache::{self, StallCheck, StreamCacheState, StreamSession, StreamStatePayload};
use super::streaming::{
    self, DashManifest, ProviderStreamItem, ResolvedStream, StreamSourceInfo, StreamTarget,
};

/// Buffer mínimo antes de abrir el motor para una pista en streaming.
pub(crate) const STREAM_MIN_PRIME_BYTES: u64 = 256 * 1024;
/// Techo del buffer inicial (no esperar más de esto aunque quede descarga).
pub(crate) const STREAM_MAX_PRIME_BYTES: u64 = 8 * 1024 * 1024;
/// Buffer inicial cuando el servidor no declara Content-Length.
pub(crate) const STREAM_FALLBACK_PRIME_BYTES: u64 = 4 * 1024 * 1024;
/// Paciencia máxima para el buffer inicial.
pub(crate) const STREAM_PRIME_TIMEOUT: Duration = Duration::from_secs(45);
/// Ventana de espera acotada del seek pendiente (Q4): si en este tiempo la
/// descarga no avanza nada, se re-resuelve la fuente una vez; si tras el
/// relleno sigue estancada otra ventana igual, error tipado.
pub(crate) const STREAM_PENDING_SEEK_TIMEOUT: Duration = Duration::from_secs(10);
/// Pausa por buffer cuando la posición se acerca a lo descargado.
pub(crate) const FRONTIER_PAUSE_MARGIN_SECS: f64 = 5.0;
/// Reanuda cuando lo descargado supera la posición + este margen.
pub(crate) const FRONTIER_RESUME_MARGIN_SECS: f64 = 10.0;

/// Errores internos tipados del relleno de la sesión de streaming (ADR-0024):
/// por dentro la sesión distingue los casos; por fuera el payload de
/// `player:stream-state` sigue llevando `error: Option<String>` con el
/// mensaje.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamFillError {
    /// La re-resolución única falló (sin fuente o sin red).
    ReResolve(String),
    /// La fuente re-resuelta no permite continuar el relleno en curso (DASH
    /// con motor ya cargado, calidad distinta, sin soporte de Range).
    Incompatible(String),
    /// Tras la re-resolución, la descarga siguió estancada dentro de la
    /// espera acotada del seek.
    StillStalled,
}

impl StreamFillError {
    /// Mensaje que viaja en `player:stream-state.error`.
    pub(crate) fn message(&self) -> String {
        match self {
            StreamFillError::ReResolve(e) => {
                format!("El buffer dejó de avanzar y el reintento de fuente falló: {e}")
            }
            StreamFillError::Incompatible(detail) => format!(
                "El buffer dejó de avanzar y el reintento no sirve para la descarga en curso \
                 ({detail})"
            ),
            StreamFillError::StillStalled => {
                "El buffer sigue sin avanzar tras reintentar la fuente".to_string()
            }
        }
    }
}
/// Cadencia máxima de eventos `player:stream-state` durante la descarga.
const STREAM_EVENT_INTERVAL: Duration = Duration::from_millis(750);
/// Cada cuánto se comprueba si la pista actual ya terminó de bajar, antes de
/// adelantar la siguiente.
const WARM_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Pasado este tiempo sin que la actual termine de bajar, no se adelanta nada.
const WARM_MAX_WAIT: Duration = Duration::from_secs(10 * 60);
/// Estados HTTP que permiten la re-resolución única (ADR-0010.enm.4): fuente
/// sin autorización (401), URL firmada caducada (403) o recurso retirado del
/// catálogo (410). Otros fallos no re-resuelven.
const CATALOG_RETRY_STATUSES: [u16; 3] = [401, 403, 410];

/// `true` si el estado HTTP da derecho a la re-resolución única.
pub(crate) fn is_catalog_status(status: u16) -> bool {
    CATALOG_RETRY_STATUSES.contains(&status)
}

/// Payload de `player:tick`.
#[derive(Debug, Clone, Serialize)]
pub struct PlayerTickPayload {
    /// Generación de la carga actual (1, 2, ...). La UI compara con el `seq`
    /// devuelto por `player_load_track` y descarta eventos de una pista ya
    /// sustituida.
    pub seq: u64,
    /// `"stopped" | "playing" | "paused"`.
    pub state: &'static str,
    pub position_sec: f64,
    pub duration_sec: Option<f64>,
    /// Estado del crossfade (#137): `off | waiting | armed | mixing | gapless`.
    pub crossfade: &'static str,
}

/// Payload de `player:ended`.
#[derive(Debug, Clone, Serialize)]
pub struct PlayerEndedPayload {
    pub seq: u64,
}

/// Umbral de acreditación de escucha (#132, P01): 30 s de reproducción REAL,
/// acumulados por el ticker del backend; nunca `position >= 30`. Igual
/// semántica que la que la UI aplicaba antes de P01 (pausa suspende sin
/// borrar, seek re-ancla, la velocidad divide el avance de medio).
pub const LISTEN_THRESHOLD_SEC: f64 = 30.0;

/// Escucha acreditada por el tick: el ticker la convierte en una llamada única
/// a `record_local_play` (idempotente por PK de sesión).
#[derive(Debug, Clone)]
pub struct ListenCredit {
    pub target: StreamTarget,
    pub listen_session_id: String,
}

/// Resultado de una carga (`player_load_track`).
#[derive(Debug, Clone, Serialize)]
pub struct PlayerLoadResult {
    pub seq: u64,
    pub duration_sec: Option<f64>,
    /// Presente sólo cuando la pista se resolvió por streaming: etiqueta
    /// honesta de la calidad obtenida (la URL nunca sale del backend).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamSourceInfo>,
}

/// Payload de `player:prefetch-state`: el encadenado gapless es honesto.
///
/// `queued` = la siguiente ya está en la cola del motor (sin hueco);
/// `unavailable` = no hay fichero local/caché completa todavía; `failed` = el
/// prefetch se intentó y falló. En los dos últimos casos habrá hueco y el
/// avance normal decidirá la siguiente pista: la cola no se rompe.
#[derive(Debug, Clone, Serialize)]
pub struct PrefetchStatePayload {
    /// Generación de la pista que sonaba cuando se intentó el prefetch.
    pub seq: u64,
    /// `queued | unavailable | failed`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Evento del estado del prefetch gapless.
pub const PLAYER_PREFETCH_STATE_EVENT: &str = "player:prefetch-state";

/// Pista siguiente ya encadenada en el motor y la entrada de cola a la que
/// corresponde. El ticker la consume cuando el motor cruza el final.
#[derive(Debug, Clone)]
pub(crate) struct PendingGapless {
    pub(crate) entry_id: String,
    pub(crate) path: PathBuf,
    pub(crate) target: StreamTarget,
    /// La entrada es la cabeza de los pendientes (`PlayHead`): su relevo se
    /// puede anunciar a la UI sin esperar a la transición del agregado (#821).
    pub(crate) announce_early: bool,
}

/// Relevo gapless observado por el ticker: generación nueva y entrada activa.
#[derive(Debug, Clone)]
pub struct GaplessAdvanced {
    pub seq: u64,
    pub entry_id: String,
    /// Identidad de lo que ya suena, para anunciarlo antes de persistir (#821).
    pub target: StreamTarget,
    /// Ver [`PendingGapless::announce_early`].
    pub announce_early: bool,
}

/// Resultado de intentar precargar la siguiente entrada de la cola.
pub(crate) enum PrefetchOutcome {
    Queued {
        entry_id: String,
    },
    Unavailable {
        entry_id: Option<String>,
        reason: String,
        /// La siguiente pista solo existe en streaming: conviene bajarla a la
        /// caché mientras suena la actual.
        warm: Option<StreamTarget>,
    },
    Failed {
        entry_id: String,
        reason: String,
    },
    Skipped,
}

#[derive(Default)]
pub(crate) struct PlayerCore {
    pub(crate) engine: Option<PlayerEngine>,
    pub(crate) seq: u64,
    /// Ajuste de EQ vigente (P09b, #428): plano por defecto. Vive en el core
    /// para que la creación perezosa del motor lo reciba antes de la primera
    /// carga; `apply_eq` lo cambia también en la pista en curso.
    pub(crate) eq: EqSettings,
    /// ReplayGain y AGC vigentes; mismo ciclo de vida que `eq`.
    pub(crate) gain: GainSettings,
    pub(crate) agc: AgcSettings,
    /// Ajuste de crossfade (#137) que se aplica al encadenar la siguiente.
    pub(crate) crossfade: CrossfadeConfig,
    /// Fuerza un `player:tick` en el siguiente paso del ticker aunque el
    /// transporte esté parado (p. ej. seek en pausa: la posición cambió sin
    /// ticks de reproducción).
    pub(crate) dirty: bool,
    /// `player:ended` ya emitido para la carga actual.
    pub(crate) ended_reported: bool,
    /// Sesión de escucha en curso (P01): comienza con cada carga exitosa del
    /// motor y acredita UNA vez por sesión al cruzar `LISTEN_THRESHOLD_SEC`.
    pub(crate) listen_target: Option<StreamTarget>,
    pub(crate) listen_session_id: Option<String>,
    /// Segundos de escucha real acumulados en esta sesión.
    pub(crate) listen_accum_sec: f64,
    /// La sesión ya acreditó (el crédito es una única vez por sesión).
    pub(crate) listen_credited: bool,
    /// Posición del motor en el último tick elegible (ancla del incremento).
    /// `None` re-ancla sin acreditar: arranque, reanudación tras pausa/buffer
    /// y seek (cualquier salto de posición no acredita el tramo saltado).
    pub(crate) listen_anchor: Option<f64>,
    /// Siguiente pista ya encadenada en el motor (#136): su entrada de cola,
    /// el fichero que suena y el target para la nueva sesión de escucha.
    pub(crate) gapless_next: Option<PendingGapless>,
    /// Relevo gapless ya conciliado que el ticker todavía no ha publicado.
    pub(crate) unreported_advance: Option<GaplessAdvanced>,
    /// Guardados de EQ, ganancia y dispositivo de salida aplicados: una carga
    /// que leyó el ajuste antes de un guardado no puede pisarlo.
    pub(crate) eq_saves: u64,
    pub(crate) gain_saves: u64,
    pub(crate) output_device_saves: u64,
    /// Dispositivo de salida solicitado (`None` = defecto del SO). Se aplica
    /// al abrir perezosamente el motor o al cambiar en caliente.
    pub(crate) output_device_id: Option<String>,
    /// Último estado observable de la salida de audio (incluido fallback).
    pub(crate) output_device_status: OutputDeviceStatus,
    /// Último ticket de apertura entregado a `open_target` (#821): cada
    /// petición toma el siguiente y solo la más reciente puede publicar una
    /// generación. Sin él, una carga lenta (stream) que termina después de otra
    /// rápida (local) sobrescribía al motor con la pista que el usuario ya
    /// había dejado atrás.
    pub(crate) open_ticket: u64,
    /// Controles pulsados mientras una carga se prepara fuera del lock.
    pub(crate) during_load: ControlsDuringLoad,
}

/// Controles que llegan entre el inicio de una preparación y su instalación.
/// El motor todavía tiene la pista anterior (o no existe), así que se aplican
/// también a la nueva al instalarla.
#[derive(Default)]
pub(crate) struct ControlsDuringLoad {
    playing: Option<bool>,
    volume: Option<f64>,
    rate: Option<f64>,
    stopped: bool,
}

impl PlayerCore {
    /// Toma el ticket de una petición de apertura: la más reciente manda.
    pub(crate) fn claim_open_ticket(&mut self) -> u64 {
        self.open_ticket += 1;
        self.open_ticket
    }

    /// `true` si otra petición de apertura tomó un ticket posterior.
    pub(crate) fn is_superseded(&self, ticket: u64) -> bool {
        self.open_ticket != ticket
    }
}

/// Resolución de streaming inyectable (ADR-0024): producción delega en
/// `streaming::resolve_stream_for_track`; las pruebas de Fase A/C pueden
/// instalar un doble que resuelva sin red.
type ResolveFuture = Pin<Box<dyn Future<Output = Result<ResolvedStream, String>> + Send>>;
pub(crate) type StreamResolver =
    Arc<dyn Fn(SqlitePool, reqwest::Client, StreamTarget) -> ResolveFuture + Send + Sync>;

fn production_resolver() -> StreamResolver {
    Arc::new(|db, http, target| {
        Box::pin(async move { streaming::resolve_stream_for_target(&db, &http, &target).await })
    })
}

/// Apertura de backend de salida inyectable en pruebas para simular
/// inicializaciones lentas sin dispositivo de audio real.
#[cfg(test)]
pub(crate) type BackendOpener = Arc<
    dyn Fn(Option<&str>) -> Result<(Box<dyn PlaybackBackend>, OutputDeviceStatus), EngineError>
        + Send
        + Sync,
>;

/// Hook de pruebas invocado en `spawn_blocking` justo antes de decodificar una
/// pista, fuera del lock de `PlayerCore`.
#[cfg(test)]
pub(crate) type PrepareHook = Arc<dyn Fn(&Path) + Send + Sync>;

/// Estado gestionado del player (singleton de la app): la sesión de
/// reproducción de ADR-0024. Única dueña de la generación (`seq`).
pub struct PlayerState {
    core: Arc<Mutex<PlayerCore>>,
    resolver: StreamResolver,
    #[cfg(test)]
    backend_opener: Option<BackendOpener>,
    #[cfg(test)]
    prepare_hook: Option<PrepareHook>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            core: Arc::new(Mutex::new(PlayerCore::default())),
            resolver: production_resolver(),
            #[cfg(test)]
            backend_opener: None,
            #[cfg(test)]
            prepare_hook: None,
        }
    }
}

#[cfg(test)]
impl PlayerState {
    /// Sólo pruebas: sesión con un resolver falso (las pruebas de Fase A/C
    /// resuelven sin red contra servidores locales).
    pub(crate) fn with_resolver(resolver: StreamResolver) -> Self {
        Self {
            core: Arc::new(Mutex::new(PlayerCore::default())),
            resolver,
            backend_opener: None,
            prepare_hook: None,
        }
    }

    /// Sólo pruebas: inyecta un abridor de backend de audio (por ejemplo,
    /// bloqueante/lento sobre `SimulatedBackend`) para verificar concurrencia.
    pub(crate) fn with_backend_opener(mut self, opener: BackendOpener) -> Self {
        self.backend_opener = Some(opener);
        self
    }

    /// Sólo pruebas: inyecta un hook ejecutado en `spawn_blocking` antes de
    /// decodificar la pista (fuera del lock de `PlayerCore`).
    pub(crate) fn with_prepare_hook(mut self, hook: PrepareHook) -> Self {
        self.prepare_hook = Some(hook);
        self
    }
}

/// Estado que el ticker publica en MPRIS (#133, P02): transporte, posición y
/// la identidad de la pista que el motor tiene cargada. Los metadatos se
/// resuelven desde la BD en el servicio MPRIS, no los empuja la UI.
#[derive(Debug, Clone)]
pub struct MprisTick {
    pub status: PlaybackStatus,
    pub position: Duration,
    pub track_id: Option<i64>,
    pub duration: Option<Duration>,
}

/// Lo que un paso del ticker necesita emitir: `player:tick`, `player:ended`,
/// la actualización de MPRIS y los estados de stream que la frontera haya
/// producido (se emiten en este orden, como dentro de `collect_tick`).
/// `stall_refill` pide lanzar la re-resolución única del seek estancado (Q4).
/// `listen_credit` pide acreditar la escucha de la pista actual (#132, P01).
#[derive(Default)]
pub struct TickOutput {
    pub stream_states: Vec<StreamStatePayload>,
    pub mpris: Option<MprisTick>,
    pub tick: Option<PlayerTickPayload>,
    pub ended: Option<PlayerEndedPayload>,
    pub stall_refill: Option<Arc<StreamSession>>,
    pub listen_credit: Option<ListenCredit>,
    /// El motor cruzó a la pista encadenada sin hueco (#136): el ticker debe
    /// aplicar la transición de cola y emitir `player:advanced`.
    pub gapless_advanced: Option<GaplessAdvanced>,
}

fn state_str(state: EngineState) -> &'static str {
    match state {
        EngineState::Stopped => "stopped",
        EngineState::Playing => "playing",
        EngineState::Paused => "paused",
    }
}

fn engine_error(err: EngineError) -> String {
    err.to_string()
}

/// Error de una carga retirada porque otra petición más reciente tomó el
/// relevo (último clic gana). No es un fallo de reproducción.
pub(crate) const REPLACED_LOAD_ERROR: &str = "carga reemplazada por otra pista";

/// `true` si el error es el de una carga retirada por otra más reciente.
pub(crate) fn is_replaced_load(error: &str) -> bool {
    error.starts_with("carga reemplazada")
}

/// `true` si el motor no encontró el fichero de caché que se le pidió cargar.
fn is_cache_file_missing(error: &str) -> bool {
    error == EngineError::FileNotFound.to_string()
}

/// Ejecuta `attempt` y, si falla porque el fichero de caché del stream ya no
/// existe, lo repite una vez: la segunda pasada resuelve y descarga de nuevo
/// en lugar de dejar la pista en el error (#821).
async fn retry_if_cache_vanished<T, F, Fut>(mut attempt: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    match attempt().await {
        Err(error) if is_cache_file_missing(&error) => {
            tracing::warn!("streaming: la caché de la pista desapareció; se resuelve de nuevo");
            attempt().await
        }
        other => other,
    }
}

pub(crate) fn lock_core(
    state: &PlayerState,
) -> Result<std::sync::MutexGuard<'_, PlayerCore>, String> {
    state
        .core
        .lock()
        .map_err(|_| "player state poisoned".to_string())
}

/// Instantánea de los ajustes de `PlayerCore` necesarios para preparar una
/// pista y, si procede, abrir el backend de audio fuera del lock.
struct PrepSnapshot {
    needs_engine: bool,
    output_device_id: Option<String>,
    output_device_saves: u64,
    eq: EqSettings,
    gain: GainSettings,
    agc: AgcSettings,
}

impl PrepSnapshot {
    fn capture(core: &mut PlayerCore) -> Self {
        core.during_load = ControlsDuringLoad::default();
        Self {
            needs_engine: core.engine.is_none(),
            output_device_id: core.output_device_id.clone(),
            output_device_saves: core.output_device_saves,
            eq: core.eq,
            gain: core.gain,
            agc: core.agc,
        }
    }

    fn dsp(&self, replaygain: ReplayGain) -> DspSnapshot {
        DspSnapshot {
            eq: self.eq,
            gain: self.gain,
            agc: self.agc,
            replaygain,
        }
    }
}

/// Instala en `PlayerCore` una pista ya decodificada (y un backend preabierto
/// si el motor aún no existía). Debe ejecutarse en un hilo bloqueante porque
/// `install_prepared` llama a `backend.try_seek(Duration::ZERO)`.
fn install_prepared_into_core(
    core: &mut PlayerCore,
    prepared: syncify_player::PreparedTrack,
    opened_backend: Option<(Box<dyn PlaybackBackend>, OutputDeviceStatus)>,
    autoplay: bool,
    volume: f64,
) -> Result<Option<Duration>, String> {
    let autoplay = core.during_load.playing.unwrap_or(autoplay);
    let volume = core.during_load.volume.unwrap_or(volume);
    let mut unused_backend = None;
    if core.engine.is_none() {
        let Some((backend, status)) = opened_backend else {
            return Err("player engine unavailable".to_string());
        };
        let mut engine = PlayerEngine::with_backend_and_status(backend, status);
        engine.set_eq(core.eq);
        engine.set_playback_gain(core.gain, core.agc);
        engine.set_crossfade(core.crossfade);
        core.output_device_status = engine.output_device_status().clone();
        core.engine = Some(engine);
    } else {
        unused_backend = opened_backend;
    }
    let Some(engine) = core.engine.as_mut() else {
        return Err("player engine unavailable".to_string());
    };
    engine.set_volume(volume.clamp(0.0, 1.0) as f32);
    if let Some(rate) = core.during_load.rate {
        engine.set_rate(rate as f32);
    }
    let loaded = engine.install_prepared(prepared, autoplay, None);
    core.gapless_next = None;
    core.unreported_advance = None;
    core.ended_reported = false;
    core.dirty = true;
    drop(unused_backend);
    Ok(loaded.duration)
}

async fn prepare_partial_for_stream_async(
    cache_dir: PathBuf,
    cache_path: PathBuf,
    info: StreamSourceInfo,
    is_dash: bool,
) -> Result<Option<stream_cache::PartialResume>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("No se pudo crear la caché de streaming: {}", e))?;
        let partial = stream_cache::read_resumable_partial(&cache_path, &info, is_dash);
        if partial.is_none() {
            stream_cache::discard_partial(&cache_path);
        }
        Ok(partial)
    })
    .await
    .map_err(|e| format!("No se pudo preparar el parcial de caché: {e}"))?
}

async fn discard_partial_async(path: PathBuf) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        stream_cache::discard_partial(&path);
    })
    .await;
}

async fn read_complete_cache_async(path: PathBuf) -> Option<StreamSourceInfo> {
    tauri::async_runtime::spawn_blocking(move || stream_cache::read_complete_cache(&path))
        .await
        .ok()
        .flatten()
}

async fn publish_warm_async(
    session: Arc<StreamSession>,
    final_path: PathBuf,
    in_use: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        stream_cache::publish_warm(&session, &final_path, in_use)
    })
    .await
    .map_err(|e| format!("No se pudo publicar la caché adelantada: {e}"))?
}

/// Carga un fichero (local o caché de streaming ya primada) en el motor.
/// No incrementa `seq`: el llamante decide la generación.
pub(crate) fn load_path_into_core(
    core: &mut PlayerCore,
    path: &Path,
    autoplay: bool,
    volume: f64,
    replaygain: ReplayGain,
) -> Result<Option<Duration>, String> {
    if core.engine.is_none() {
        let mut engine = PlayerEngine::with_output_device(core.output_device_id.as_deref())
            .map_err(engine_error)?;
        engine.set_eq(core.eq);
        engine.set_playback_gain(core.gain, core.agc);
        engine.set_crossfade(core.crossfade);
        core.output_device_status = engine.output_device_status().clone();
        core.engine = Some(engine);
    }
    let Some(engine) = core.engine.as_mut() else {
        return Err("player engine unavailable".to_string());
    };
    engine.set_volume(volume.clamp(0.0, 1.0) as f32);
    let loaded = engine
        .load_with_gain(path, autoplay, replaygain)
        .map_err(engine_error)?;
    core.gapless_next = None;
    core.unreported_advance = None;
    core.ended_reported = false;
    core.dirty = true;
    Ok(loaded.duration)
}

/// Etiquetas ReplayGain guardadas de una pista de la biblioteca. Sin fila o sin
/// medida, vacías; un error de BD se registra y no bloquea la reproducción.
pub async fn load_track_replaygain(db: &SqlitePool, track_id: i64) -> ReplayGain {
    type Columns = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Result<Option<Columns>, sqlx::Error> = sqlx::query_as(
        "SELECT replaygain_track_gain, replaygain_track_peak, \
                replaygain_album_gain, replaygain_album_peak \
         FROM tracks WHERE id = ?",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await;
    match row {
        Ok(Some((track_gain, track_peak, album_gain, album_peak))) => ReplayGain::from_tag_strings(
            track_gain.as_deref(),
            track_peak.as_deref(),
            album_gain.as_deref(),
            album_peak.as_deref(),
        ),
        Ok(None) => ReplayGain::default(),
        Err(error) => {
            tracing::warn!(
                track_id,
                "no se pudo leer el ReplayGain de la pista: {error}"
            );
            ReplayGain::default()
        }
    }
}

/// #136: si la pista encadenada tomó el relevo, la generación avanza, la sesión
/// de escucha es nueva y la transición de cola queda pendiente de publicar.
/// Antes de reconstruir la fuente activa hay que llamarla, o se reabriría la
/// pista anterior.
fn reconcile_gapless(core: &mut PlayerCore) {
    let Some(track) = core.engine.as_mut().and_then(PlayerEngine::poll_gapless) else {
        return;
    };
    let Some(next) = core.gapless_next.take() else {
        return;
    };
    if next.path != track.path {
        core.gapless_next = Some(next);
        return;
    }
    core.seq += 1;
    begin_listen_session(core, next.target.clone());
    core.ended_reported = false;
    core.dirty = true;
    core.unreported_advance = Some(GaplessAdvanced {
        seq: core.seq,
        entry_id: next.entry_id,
        target: next.target,
        announce_early: next.announce_early,
    });
}

fn install_eq(core: &mut PlayerCore, settings: EqSettings) {
    core.eq = settings;
    if let Some(engine) = core.engine.as_mut() {
        engine.set_eq(settings);
    }
}

fn install_gain(core: &mut PlayerCore, gain: GainSettings, agc: AgcSettings) {
    core.gain = gain;
    core.agc = agc;
    if let Some(engine) = core.engine.as_mut() {
        engine.set_playback_gain(gain, agc);
    }
}

/// Reconstruye la fuente activa con un ajuste nuevo. Reconstruir vacía la cola
/// del backend; la marca de encadenado solo se conserva si el motor sigue
/// teniendo la siguiente, aunque la reapertura o el seek hayan fallado. El fin
/// de pista volverá a decidir con la cola real (puede haber hueco, nunca una
/// cola desincronizada).
fn rebuild_engine_source(
    core: &mut PlayerCore,
    apply: impl FnOnce(&mut PlayerEngine) -> Result<(), EngineError>,
) -> Result<(), String> {
    reconcile_gapless(core);
    let Some(engine) = core.engine.as_mut() else {
        return Ok(());
    };
    let result = apply(engine);
    if !matches!(engine.gapless_state(), GaplessState::Queued { .. }) {
        core.gapless_next = None;
    }
    core.dirty = true;
    result.map_err(engine_error)
}

/// Detiene y descarga la pista actual sin cerrar el stream de salida.
fn stop_core(core: &mut PlayerCore) {
    if let Some(engine) = core.engine.as_mut() {
        engine.stop();
    }
    core.gapless_next = None;
    core.unreported_advance = None;
    core.ended_reported = false;
    // Sin pista no hay identidad que publicar en MPRIS ni escucha que
    // acreditar (#644).
    core.listen_target = None;
    core.listen_session_id = None;
    core.dirty = true;
}

/// Abre la sesión de escucha de una pista (P01): identidad nueva por carga
/// exitosa del motor; el acumulador parte de cero (la posición restaurada no
/// acredita tiempo anterior). Sólo se llama tras una carga que SÍ entró en el
/// motor: si `open` falla, el motor sigue con la pista anterior y su sesión.
pub(crate) fn begin_listen_session(core: &mut PlayerCore, target: StreamTarget) {
    core.listen_target = Some(target);
    core.listen_session_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    core.listen_accum_sec = 0.0;
    core.listen_credited = false;
    // La carga deja el motor en 0 (load_path_into_core hace seek a cero): el
    // primer tick ya cuenta su tramo. Anclar en None perdería ese primer
    // tramo y retrasaría el umbral un tick.
    core.listen_anchor = Some(0.0);
}

/// Un paso de la acumulación de escucha (P01). El incremento viene del propio
/// motor (posición entre ticks elegibles, dividida por la velocidad: acredita
/// segundos de reloj, no de medio), que sólo avanza mientras suena. Devuelve
/// el acumulado y si este paso cruzó el umbral de acreditación (una única vez
/// por sesión).
fn listen_step(
    anchor: &mut Option<f64>,
    accum_sec: &mut f64,
    credited: &mut bool,
    position_sec: f64,
    rate: f64,
) -> (f64, bool) {
    let Some(anchor_sec) = *anchor else {
        *anchor = Some(position_sec);
        return (*accum_sec, false);
    };
    let delta = position_sec - anchor_sec;
    *anchor = Some(position_sec);
    if delta >= 0.0 {
        let rate = if rate > 0.0 { rate } else { 1.0 };
        *accum_sec += delta / rate;
    }
    let crossed = !*credited && *accum_sec >= LISTEN_THRESHOLD_SEC;
    if crossed {
        *credited = true;
    }
    (*accum_sec, crossed)
}

impl PlayerState {
    /// Resolver de streaming en uso (producción o el doble de pruebas).
    pub(crate) fn resolver(&self) -> StreamResolver {
        self.resolver.clone()
    }

    /// Estado de transporte observable sin tocar el ticker (#133): MPRIS y
    /// las acciones del backend deciden play/pause sobre el motor real.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn playback_status(&self) -> PlaybackStatus {
        let Ok(core) = self.core.lock() else {
            return PlaybackStatus::Stopped;
        };
        match core.engine.as_ref().map(PlayerEngine::state) {
            Some(EngineState::Playing) => PlaybackStatus::Playing,
            Some(EngineState::Paused) => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        }
    }

    /// `true` si el motor tiene una pista cargada (aunque esté pausada o haya
    /// llegado a su final natural). `false` tras `stop` o antes de la primera
    /// carga.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn is_loaded(&self) -> bool {
        self.core
            .lock()
            .map(|core| {
                core.engine
                    .as_ref()
                    .map(|engine| engine.loaded().is_some())
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    }

    /// Identidad de la pista cargada (la misma que el ticker publica en
    /// MPRIS). No depende de que la webview haya restaurado nada.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn current_track_id(&self) -> Option<i64> {
        self.core
            .lock()
            .ok()
            .and_then(|core| core.listen_target.clone())
            .and_then(|target| match target {
                StreamTarget::Library(track_id) => Some(track_id),
                StreamTarget::Provider(_) => None,
            })
    }

    /// Posición actual del motor, si hay algo cargado.
    pub fn position(&self) -> Option<Duration> {
        self.core
            .lock()
            .ok()
            .and_then(|core| core.engine.as_ref().map(PlayerEngine::position))
    }

    /// Carga y reproduce una pista de la biblioteca: usa el archivo local
    /// descargado si existe y, si no, resuelve una fuente de streaming
    /// (Qobuz/Tidal) con caché progresiva. La URL firmada vive sólo en
    /// backend; el resultado expone la calidad realmente obtenida.
    pub async fn open<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        db: &SqlitePool,
        track_id: i64,
        autoplay: bool,
        volume: f64,
    ) -> Result<PlayerLoadResult, String> {
        self.open_target(
            app,
            cache,
            db,
            StreamTarget::Library(track_id),
            autoplay,
            volume,
        )
        .await
    }

    /// Abre una entrada efímera sin crear Track: sólo resuelve su stream.
    pub async fn open_provider_item<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        db: &SqlitePool,
        item: ProviderStreamItem,
        autoplay: bool,
        volume: f64,
    ) -> Result<PlayerLoadResult, String> {
        self.open_target(
            app,
            cache,
            db,
            StreamTarget::Provider(item),
            autoplay,
            volume,
        )
        .await
    }

    /// Abre `target`; si la caché del stream desapareció entre validarla y
    /// cargarla, lo vuelve a resolver una vez en lugar de quedarse en el error
    /// (#821).
    async fn open_target<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        db: &SqlitePool,
        target: StreamTarget,
        autoplay: bool,
        volume: f64,
    ) -> Result<PlayerLoadResult, String> {
        let result = retry_if_cache_vanished(|| {
            self.open_target_once(app, cache, db, target.clone(), autoplay, volume)
        })
        .await;
        if result.is_ok() && autoplay {
            let db_clone = db.clone();
            let target_clone = target.clone();
            tauri::async_runtime::spawn(async move {
                crate::services::scrobbler::send_now_playing_for_target(&db_clone, &target_clone)
                    .await;
            });
        }
        if let Err(error) = &result {
            if !is_replaced_load(error) {
                self.rearm_end_of_loaded_track();
            }
        }
        result
    }

    /// Una carga fallida deja en el motor la pista anterior: si aún suena, su
    /// final natural debe volver a avisarse. Si ya había terminado, no (ese
    /// final es el que pidió la carga que acaba de fallar).
    fn rearm_end_of_loaded_track(&self) {
        if let Ok(mut core) = lock_core(self) {
            let still_playing = core
                .engine
                .as_ref()
                .is_some_and(|engine| engine.loaded().is_some() && !engine.track_ended());
            if still_playing {
                core.ended_reported = false;
            }
        }
    }

    /// Publica una generación nueva para una carga por streaming: cancela la
    /// sesión anterior y devuelve su `seq`. Falla si otra petición más reciente
    /// ya tomó el relevo.
    ///
    /// El motor sigue con la pista anterior hasta que el stream haga prime. Si
    /// esa pista ya terminó, su final está atendido: sin marcarlo aquí, el
    /// siguiente tick lo avisaba otra vez con el `seq` nuevo y la cola avanzaba
    /// dos entradas.
    fn publish_stream_generation(
        &self,
        cache: &StreamCacheState,
        ticket: u64,
    ) -> Result<u64, String> {
        let mut core = lock_core(self)?;
        if core.is_superseded(ticket) {
            return Err(REPLACED_LOAD_ERROR.to_string());
        }
        cache.cancel_current();
        core.seq += 1;
        core.unreported_advance = None;
        core.ended_reported = true;
        Ok(core.seq)
    }

    /// Carga en el motor una caché de streaming ya completa: sin red.
    #[allow(clippy::too_many_arguments)]
    async fn load_complete_cache<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        seq: u64,
        target: StreamTarget,
        info: StreamSourceInfo,
        path: PathBuf,
        autoplay: bool,
        volume: f64,
        replaygain: ReplayGain,
    ) -> Result<PlayerLoadResult, String> {
        let mut snap = {
            let mut core = lock_core(self)?;
            if core.seq != seq {
                return Err(REPLACED_LOAD_ERROR.to_string());
            }
            PrepSnapshot::capture(&mut core)
        };
        let session = StreamSession::for_target(seq, target.clone(), info.clone(), path.clone());
        let _ = session.replaygain.set(replaygain);
        let core_arc = Arc::clone(&self.core);
        let cache_slot = cache.session_slot();
        let session_for_worker = Arc::clone(&session);
        #[cfg(test)]
        let backend_opener = self.backend_opener.clone();
        #[cfg(test)]
        let prepare_hook = self.prepare_hook.clone();

        let duration = tauri::async_runtime::spawn_blocking(move || {
            let open_backend = |device_id: Option<&str>| {
                #[cfg(test)]
                if let Some(ref opener) = backend_opener {
                    return opener(device_id);
                }
                syncify_player::open_output_backend(device_id)
            };

            let total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            session_for_worker
                .total_bytes
                .store(total, Ordering::SeqCst);
            session_for_worker
                .downloaded_bytes
                .store(total, Ordering::SeqCst);
            session_for_worker.complete.store(true, Ordering::SeqCst);

            let mut opened_backend = if snap.needs_engine {
                Some(open_backend(snap.output_device_id.as_deref()).map_err(engine_error)?)
            } else {
                None
            };
            #[cfg(test)]
            if let Some(ref hook) = prepare_hook {
                hook(&path);
            }
            let mut prepared =
                syncify_player::prepare_track(&path, snap.dsp(replaygain)).map_err(engine_error)?;

            loop {
                let mut core = core_arc
                    .lock()
                    .map_err(|_| "player state poisoned".to_string())?;
                if core.seq != seq {
                    drop(core);
                    drop(prepared);
                    drop(opened_backend);
                    return Err(REPLACED_LOAD_ERROR.to_string());
                }
                let need_reopen_backend = core.engine.is_none()
                    && (opened_backend.is_none()
                        || core.output_device_saves != snap.output_device_saves);
                let need_redecode =
                    core.eq != snap.eq || core.gain != snap.gain || core.agc != snap.agc;
                if need_reopen_backend || need_redecode {
                    snap.output_device_id = core.output_device_id.clone();
                    snap.output_device_saves = core.output_device_saves;
                    snap.eq = core.eq;
                    snap.gain = core.gain;
                    snap.agc = core.agc;
                    drop(core);
                    if need_reopen_backend {
                        opened_backend = Some(
                            open_backend(snap.output_device_id.as_deref()).map_err(engine_error)?,
                        );
                    }
                    if need_redecode {
                        prepared = syncify_player::prepare_track(&path, snap.dsp(replaygain))
                            .map_err(engine_error)?;
                    }
                    continue;
                }

                StreamCacheState::install_in_slot(&cache_slot, Arc::clone(&session_for_worker));
                let duration = install_prepared_into_core(
                    &mut core,
                    prepared,
                    opened_backend,
                    autoplay,
                    volume,
                )?;
                begin_listen_session(&mut core, target);
                if core.during_load.stopped {
                    StreamCacheState::cancel_in_slot(&cache_slot);
                    stop_core(&mut core);
                }
                session_for_worker.started.store(true, Ordering::SeqCst);
                return Ok(duration);
            }
        })
        .await
        .map_err(|e| format!("Failed to load cached track: {e}"))??;

        stream_cache::emit_state(app, &session, None);
        Ok(PlayerLoadResult {
            seq,
            duration_sec: duration.map(|d| d.as_secs_f64()),
            stream: Some(info),
        })
    }

    async fn open_target_once<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        db: &SqlitePool,
        target: StreamTarget,
        autoplay: bool,
        volume: f64,
    ) -> Result<PlayerLoadResult, String> {
        // Esta petición es la más reciente hasta que otra tome el siguiente.
        let ticket = lock_core(self)?.claim_open_ticket();
        let track_id = target.track_id();
        // Guardados vistos antes de leer los ajustes de la BD.
        let saves_seen = self.dsp_saves()?;
        // P09b (#428): el EQ persistido se aplica antes de abrir la pista. La
        // lectura es tolerante: si la fila KV falta o está corrupta el ajuste
        // queda plano y la reproducción no se bloquea por un ajuste.
        let persisted_eq = match crate::commands::settings::perform_get_player_eq_settings(db).await
        {
            Ok(settings) => settings.to_engine(),
            Err(error) => {
                tracing::warn!("no se pudo leer el EQ persistido; se reproduce en plano: {error}");
                EqSettings::flat()
            }
        };
        // Mismo criterio tolerante para ReplayGain/AGC: ilegible = apagado.
        let persisted_gain =
            match crate::commands::settings::perform_get_playback_gain_settings(db).await {
                Ok(settings) => settings,
                Err(error) => {
                    tracing::warn!(
                        "no se pudo leer la ganancia persistida; se reproduce sin ella: {error}"
                    );
                    Default::default()
                }
            };
        // Mismo criterio tolerante para el dispositivo de salida persistido.
        let persisted_output_device =
            match crate::commands::settings::perform_get_player_output_device(db).await {
                Ok(device_id) => device_id,
                Err(error) => {
                    tracing::warn!(
                        "no se pudo leer el dispositivo de salida persistido; se usa el defecto del SO: {error}"
                    );
                    None
                }
            };
        self.install_persisted_dsp(
            saves_seen,
            persisted_eq,
            persisted_gain.replaygain_engine_settings(),
            persisted_gain.agc_engine_settings(),
            persisted_output_device,
        )?;
        // Un ítem de proveedor no tiene etiquetas guardadas (AGC sí le aplica).
        let replaygain = match &target {
            StreamTarget::Library(library_id) => load_track_replaygain(db, *library_id).await,
            StreamTarget::Provider(_) => ReplayGain::default(),
        };
        if let StreamTarget::Provider(item) = &target {
            if let Err(reason) =
                streaming::ensure_provider_streaming_account(db, item.service_id).await
            {
                if let Err(error) =
                    crate::commands::playback_queue::perform_set_provider_promotion_error(
                        db,
                        &item.entry_id,
                        &reason,
                    )
                    .await
                {
                    tracing::warn!(
                        entry_id = %item.entry_id,
                        "no se pudo persistir el preflight de streaming: {error}"
                    );
                }
                return Err(reason);
            }
        }
        // 1) Archivo local descargado (sólo biblioteca).
        if let StreamTarget::Library(library_id) = &target {
            let local: Option<String> =
                sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1")
                    .bind(library_id)
                    .fetch_optional(db)
                    .await
                    .map_err(|e| e.to_string())?;
            if let Some(path) = local {
                let mut snap = {
                    let mut core = lock_core(self)?;
                    if core.is_superseded(ticket) {
                        return Err(REPLACED_LOAD_ERROR.to_string());
                    }
                    PrepSnapshot::capture(&mut core)
                };
                let path_buf = PathBuf::from(path);
                let core_arc = Arc::clone(&self.core);
                let cache_slot = cache.session_slot();
                let target_for_worker = target.clone();
                #[cfg(test)]
                let backend_opener = self.backend_opener.clone();
                #[cfg(test)]
                let prepare_hook = self.prepare_hook.clone();

                let local_loaded = tauri::async_runtime::spawn_blocking(move || {
                    if !path_buf.is_file() {
                        return Ok(None);
                    }
                    let open_backend = |device_id: Option<&str>| {
                        #[cfg(test)]
                        if let Some(ref opener) = backend_opener {
                            return opener(device_id);
                        }
                        syncify_player::open_output_backend(device_id)
                    };

                    let mut opened_backend = if snap.needs_engine {
                        Some(open_backend(snap.output_device_id.as_deref()).map_err(engine_error)?)
                    } else {
                        None
                    };
                    #[cfg(test)]
                    if let Some(ref hook) = prepare_hook {
                        hook(&path_buf);
                    }
                    let mut prepared =
                        syncify_player::prepare_track(&path_buf, snap.dsp(replaygain))
                            .map_err(engine_error)?;

                    loop {
                        let mut core = core_arc
                            .lock()
                            .map_err(|_| "player state poisoned".to_string())?;
                        if core.is_superseded(ticket) {
                            drop(core);
                            drop(prepared);
                            drop(opened_backend);
                            return Err(REPLACED_LOAD_ERROR.to_string());
                        }
                        let need_reopen_backend = core.engine.is_none()
                            && (opened_backend.is_none()
                                || core.output_device_saves != snap.output_device_saves);
                        let need_redecode =
                            core.eq != snap.eq || core.gain != snap.gain || core.agc != snap.agc;
                        if need_reopen_backend || need_redecode {
                            snap.output_device_id = core.output_device_id.clone();
                            snap.output_device_saves = core.output_device_saves;
                            snap.eq = core.eq;
                            snap.gain = core.gain;
                            snap.agc = core.agc;
                            drop(core);
                            if need_reopen_backend {
                                opened_backend = Some(
                                    open_backend(snap.output_device_id.as_deref())
                                        .map_err(engine_error)?,
                                );
                            }
                            if need_redecode {
                                prepared =
                                    syncify_player::prepare_track(&path_buf, snap.dsp(replaygain))
                                        .map_err(engine_error)?;
                            }
                            continue;
                        }

                        StreamCacheState::cancel_in_slot(&cache_slot);
                        let duration = install_prepared_into_core(
                            &mut core,
                            prepared,
                            opened_backend,
                            autoplay,
                            volume,
                        )?;
                        core.seq += 1;
                        let seq = core.seq;
                        begin_listen_session(&mut core, target_for_worker);
                        if core.during_load.stopped {
                            stop_core(&mut core);
                        }
                        return Ok(Some((seq, duration)));
                    }
                })
                .await
                .map_err(|e| format!("Failed to prepare local audio track: {e}"))??;

                if let Some((seq, duration)) = local_loaded {
                    return Ok(PlayerLoadResult {
                        seq,
                        duration_sec: duration.map(|d| d.as_secs_f64()),
                        stream: None,
                    });
                }
            }
        }

        // 1b) Caché completa (ya escuchada o precalentada): suena sin
        // resolver fuente ni tocar la red.
        if let Some((path, info)) = Self::complete_cache_for_target(app, &target).await? {
            let seq = self.publish_stream_generation(cache, ticket)?;
            return self
                .load_complete_cache(
                    app, cache, seq, target, info, path, autoplay, volume, replaygain,
                )
                .await;
        }

        // 2) Streaming: resolver la mejor fuente disponible.
        let http = stream_http_client();
        let mut resolved = (self.resolver)(db.clone(), http.clone(), target.clone()).await?;

        // Parcial reanudable (Fase C): la ruta de caché no depende del GET,
        // así que el parcial se valida ANTES de abrir el stream. Uno con
        // cabecera válida reanuda (Range en el progresivo, segmento siguiente
        // en DASH); uno inválido se descarta y se baja desde cero.
        let cache_dir = stream_cache::cache_dir_path(app)?;
        let mut cache_path =
            stream_cache::cache_file_path_in_dir(&cache_dir, &target, &resolved.info);
        stream_cache::spawn_cleanup_cache(app, Some(cache_path.clone()));
        let mut partial = prepare_partial_for_stream_async(
            cache_dir.clone(),
            cache_path.clone(),
            resolved.info.clone(),
            resolved.dash.is_some(),
        )
        .await?;

        // GET inicial con UNA re-resolución ante fallo de catálogo
        // (401/403/410, ADR-0010.enm.4): la URL firmada pudo caducar. El
        // intento fallido termina aquí, sin publicar generación nueva ni
        // cancelar la reproducción en curso. Con parcial reanudable el GET
        // pide Range desde el byte escrito; si el servidor no soporta Range
        // (200 en vez de 206), el parcial se descarta y se pide desde cero.
        // DASH no abre GET aquí: sus peticiones se reintentan dentro de la
        // tarea de descarga.
        let mut response = None;
        if resolved.dash.is_none() {
            let mut retried = false;
            loop {
                let mut request = http.get(&resolved.url);
                if let Some(resume) = partial {
                    request =
                        request.header(reqwest::header::RANGE, format!("bytes={}-", resume.bytes));
                }
                match request.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        if partial.is_some()
                            && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT
                        {
                            tracing::warn!(
                                track_id,
                                status = resp.status().as_u16(),
                                "streaming: servidor sin soporte de Range; parcial descartado"
                            );
                            discard_partial_async(cache_path.clone()).await;
                            partial = None;
                            continue;
                        }
                        response = Some(resp);
                        break;
                    }
                    Ok(resp) if is_catalog_status(resp.status().as_u16()) && !retried => {
                        retried = true;
                        tracing::warn!(
                            track_id,
                            status = resp.status().as_u16(),
                            "streaming: re-resolución única tras fallo de catálogo en el GET inicial"
                        );
                        resolved =
                            (self.resolver)(db.clone(), http.clone(), target.clone()).await?;
                        if resolved.dash.is_some() {
                            // La fuente re-resuelta es DASH: sin GET progresivo.
                            break;
                        }
                        // La fuente re-resuelta puede ser otra calidad: otra
                        // ruta de caché y otro parcial.
                        cache_path = stream_cache::cache_file_path_in_dir(
                            &cache_dir,
                            &target,
                            &resolved.info,
                        );
                        partial = prepare_partial_for_stream_async(
                            cache_dir.clone(),
                            cache_path.clone(),
                            resolved.info.clone(),
                            false,
                        )
                        .await?;
                    }
                    Ok(resp) => {
                        return Err(format!(
                            "El proveedor rechazó el stream (HTTP {})",
                            resp.status()
                        ));
                    }
                    Err(e) => return Err(format!("No se pudo abrir el stream: {}", e)),
                }
            }
        }

        let seq = self.publish_stream_generation(cache, ticket)?;

        // 2a) La caché se completó mientras se resolvía la fuente.
        if let Some(info) = read_complete_cache_async(cache_path.clone()).await {
            return self
                .load_complete_cache(
                    app, cache, seq, target, info, cache_path, autoplay, volume, replaygain,
                )
                .await;
        }

        // 2b) Descarga progresiva: prime (buffer inicial) + tarea de fondo.
        // El canal `ready` y la tarea viven en la sesión: si la descarga se
        // estanca y el relleno la sustituye (Q4), el prime tardío sigue
        // respondiendo a esta carga. Con parcial reanudado, la sesión arranca
        // con la frontera del parcial (bytes y, en DASH, segmentos y audio).
        let session =
            StreamSession::for_target(seq, target.clone(), resolved.info.clone(), cache_path);
        let _ = session.replaygain.set(replaygain);
        session.set_transport_intent(autoplay, volume);
        if let Some(resume) = partial {
            session
                .downloaded_bytes
                .store(resume.bytes, Ordering::SeqCst);
            if resolved.dash.is_some() {
                session
                    .audio_millis
                    .store(resume.audio_millis, Ordering::SeqCst);
                session.set_segments_done(resume.segments_done);
            }
        }
        cache.install(session.clone());
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<Option<f64>, String>>();
        session.install_ready(ready_tx);

        if let Some(dash) = resolved.dash.clone() {
            // Tidal lossless/hi-res llega segmentado: el backend lo convierte a
            // FLAC nativo progresivo (init + frames) mientras se reproduce.
            let handle = spawn_dash_stream_download(
                app.clone(),
                session.clone(),
                http.clone(),
                self.resolver(),
                db.clone(),
                dash,
                autoplay,
                volume,
                partial.is_some(),
            );
            session.set_task(handle);
        } else {
            let response = response.expect("GET inicial del stream progresivo");
            let mode = match partial {
                Some(resume) => StreamDownloadMode::ResumePrime { from: resume.bytes },
                None => StreamDownloadMode::Fresh,
            };
            let handle = spawn_stream_download(
                app.clone(),
                session.clone(),
                response,
                autoplay,
                volume,
                mode,
            );
            session.set_task(handle);
        }

        match tokio::time::timeout(STREAM_PRIME_TIMEOUT, ready_rx).await {
            Ok(Ok(Ok(duration_sec))) => Ok(PlayerLoadResult {
                seq,
                duration_sec,
                stream: Some(resolved.info),
            }),
            Ok(Ok(Err(err))) => {
                session.canceled.store(true, Ordering::SeqCst);
                Err(err)
            }
            Ok(Err(_)) => {
                session.canceled.store(true, Ordering::SeqCst);
                Err("La descarga del stream terminó antes de poder reproducir".to_string())
            }
            Err(_) => {
                session.canceled.store(true, Ordering::SeqCst);
                Err("Tiempo de espera agotado obteniendo el buffer inicial del stream".to_string())
            }
        }
    }

    /// Pausa (no-op si no hay nada sonando). La pausa es del usuario aunque el
    /// motor ya estuviera parado por buffering: la guarda de frontera no debe
    /// reanudar ni al avanzar la descarga ni al servir un seek aparcado (#644).
    pub fn pause(&self, cache: &StreamCacheState) -> Result<(), String> {
        let mut core = lock_core(self)?;
        if let Some(session) = cache.for_seq(core.seq) {
            session.paused_for_buffer.store(false, Ordering::SeqCst);
            session.set_resume_after_seek(false);
        }
        core.during_load.playing = Some(false);
        if let Some(engine) = core.engine.as_mut() {
            if matches!(engine.state(), EngineState::Playing) {
                engine.pause();
                core.dirty = true;
            }
        }
        Ok(())
    }

    /// Reanuda la pista pausada (no-op si no hay nada cargado).
    pub fn resume(&self) -> Result<(), String> {
        let mut core = lock_core(self)?;
        core.during_load.playing = Some(true);
        if let Some(engine) = core.engine.as_mut() {
            if engine.loaded().is_some() {
                engine.resume().map_err(engine_error)?;
                core.dirty = true;
            }
        }
        Ok(())
    }

    /// Detiene y descarga la pista actual. El stream de salida sigue abierto.
    pub fn stop(&self, cache: &StreamCacheState) -> Result<(), String> {
        cache.cancel_current();
        let mut core = lock_core(self)?;
        core.during_load.stopped = true;
        stop_core(&mut core);
        Ok(())
    }

    /// Busca una posición absoluta en segundos (acotada por el motor a la
    /// pista). En streaming, un seek más allá de la frontera descargada queda
    /// pendiente: el motor se pausa ("buffering") y el ticker lo completa
    /// cuando la descarga alcanza la posición pedida.
    pub fn seek<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        cache: &StreamCacheState,
        sec: f64,
    ) -> Result<(), String> {
        if !sec.is_finite() || sec < 0.0 {
            return Err("invalid seek position".to_string());
        }
        let mut core = lock_core(self)?;
        let seq = core.seq;
        {
            let Some(session) = cache.for_seq(seq) else {
                drop(core);
                return self.seek_engine(sec);
            };
            if session.complete.load(Ordering::SeqCst) || session.is_canceled() {
                drop(session);
                drop(core);
                return self.seek_engine(sec);
            }
            let Some(engine) = core.engine.as_mut() else {
                return Err(engine_error(EngineError::NothingLoaded));
            };
            let duration = engine.duration().map(|d| d.as_secs_f64());
            let gated = duration
                .and_then(|d| session.frontier_secs(d))
                .map(|frontier| sec > frontier - 1.0)
                .unwrap_or(false);
            if gated {
                let was_playing = matches!(engine.state(), EngineState::Playing);
                session.set_pending_seek(sec);
                session.set_resume_after_seek(was_playing);
                // Espera acotada (Q4): el reloj de estancamiento arranca aquí.
                session.begin_stall_watch();
                if was_playing {
                    engine.pause();
                }
                session.paused_for_buffer.store(true, Ordering::SeqCst);
                core.dirty = true;
                drop(core);
                stream_cache::emit_state(app, &session, None);
                return Ok(());
            }
        }
        drop(core);
        self.seek_engine(sec)
    }

    /// Seek directo al motor (sin lógica de frontera de streaming).
    fn seek_engine(&self, sec: f64) -> Result<(), String> {
        let mut core = lock_core(self)?;
        let Some(engine) = core.engine.as_mut() else {
            return Err(engine_error(EngineError::NothingLoaded));
        };
        engine
            .seek(Duration::from_secs_f64(sec))
            .map_err(engine_error)?;
        // El tramo saltado no acredita escucha: el siguiente tick elegible
        // re-ancla desde la posición nueva.
        core.listen_anchor = None;
        core.dirty = true;
        Ok(())
    }

    /// Volumen lineal `[0, 1]`. Antes de abrir el motor es un no-op: la carga
    /// aplica el volumen recibido.
    pub fn set_volume(&self, volume: f64) -> Result<(), String> {
        let mut core = lock_core(self)?;
        core.during_load.volume = Some(volume);
        if let Some(engine) = core.engine.as_mut() {
            engine.set_volume(volume.clamp(0.0, 1.0) as f32);
        }
        Ok(())
    }

    /// Ritmo de reproducción (`1.0` = normal). Nota: rodio varía el tono con la
    /// velocidad (sin time-stretch), a diferencia de `audio.playbackRate`.
    pub fn set_rate(&self, rate: f64) -> Result<(), String> {
        if !rate.is_finite() || rate <= 0.0 {
            return Err("invalid playback rate".to_string());
        }
        let mut core = lock_core(self)?;
        core.during_load.rate = Some(rate);
        if let Some(engine) = core.engine.as_mut() {
            engine.set_rate(rate as f32);
        }
        Ok(())
    }

    /// Deja listo el EQ para la próxima carga sin tocar la pista en curso.
    ///
    /// Es lo que hace `open` con el ajuste persistido: una carga nueva ya nace
    /// con la cascada correcta, también en streaming (el fichero cacheado se
    /// abre por la misma ruta local).
    /// Ajuste de crossfade (#137) para las próximas transiciones. Se guarda
    /// en el núcleo para que un motor creado más tarde lo herede.
    pub fn set_crossfade(&self, seconds: f64) -> Result<(), String> {
        let config = CrossfadeConfig::from_secs(seconds as f32);
        let mut core = lock_core(self)?;
        core.crossfade = config;
        if let Some(engine) = core.engine.as_mut() {
            engine.set_crossfade(config);
            core.dirty = true;
        }
        Ok(())
    }

    pub fn set_eq_for_next_load(&self, settings: EqSettings) -> Result<(), String> {
        install_eq(&mut *lock_core(self)?, settings);
        Ok(())
    }

    /// Aplica el EQ a la reproducción en curso reconstruyendo la fuente.
    ///
    /// Se llama desde el comando de escritura: el guardado del ajuste no espera
    /// al hilo de audio más allá del swap de la fuente y la posición se conserva.
    pub fn apply_eq(&self, settings: EqSettings) -> Result<(), String> {
        let mut core = lock_core(self)?;
        core.eq = settings;
        core.eq_saves += 1;
        rebuild_engine_source(&mut core, |engine| engine.apply_eq(settings))
    }

    /// Cuántos guardados de EQ, ganancia y dispositivo de salida se han aplicado.
    fn dsp_saves(&self) -> Result<(u64, u64, u64), String> {
        let core = lock_core(self)?;
        Ok((core.eq_saves, core.gain_saves, core.output_device_saves))
    }

    /// Deja listos para la próxima carga los ajustes leídos de la BD, salvo los
    /// que se hayan guardado desde que se empezó a leer (`saves_seen`).
    fn install_persisted_dsp(
        &self,
        saves_seen: (u64, u64, u64),
        eq: EqSettings,
        gain: GainSettings,
        agc: AgcSettings,
        output_device_id: Option<String>,
    ) -> Result<(), String> {
        // Un solo lock: un guardado no puede colarse entre comprobar y escribir.
        let mut core = lock_core(self)?;
        if core.eq_saves == saves_seen.0 {
            install_eq(&mut core, eq);
        }
        if core.gain_saves == saves_seen.1 {
            install_gain(&mut core, gain, agc);
        }
        if core.output_device_saves == saves_seen.2 {
            core.output_device_id = output_device_id;
        }
        Ok(())
    }

    /// Devuelve `(motor_iniciado, estado_de_salida)` del player.
    pub fn output_device_runtime_state(&self) -> Result<(bool, OutputDeviceStatus), String> {
        let core = lock_core(self)?;
        if let Some(engine) = core.engine.as_ref() {
            Ok((true, engine.output_device_status().clone()))
        } else {
            Ok((false, core.output_device_status.clone()))
        }
    }

    /// Aplica un cambio de dispositivo de salida ya abierto fuera del lock del
    /// motor. Reconcilia el estado gapless antes de cambiar de sink y devuelve
    /// `(estado_activo, seq_para_reprefetch)`.
    pub fn apply_output_device(
        &self,
        device_id: Option<String>,
        opened: Option<(Box<dyn PlaybackBackend>, OutputDeviceStatus)>,
        probed_status: OutputDeviceStatus,
    ) -> Result<(OutputDeviceStatus, Option<u64>), String> {
        let mut core = lock_core(self)?;
        reconcile_gapless(&mut core);
        core.output_device_id = device_id;
        core.output_device_saves += 1;

        let current_seq = core.seq;
        if let Some(engine) = core.engine.as_mut() {
            if let Some((backend, status)) = opened {
                engine
                    .switch_backend(backend, status.clone())
                    .map_err(engine_error)?;
                let prefetch_seq = engine.loaded().map(|_| current_seq);
                core.gapless_next = None;
                core.output_device_status = status.clone();
                core.dirty = true;
                return Ok((status, prefetch_seq));
            }
            let current = engine.output_device_status().clone();
            core.output_device_status = current.clone();
            return Ok((current, None));
        }

        core.output_device_status = probed_status.clone();
        Ok((probed_status, None))
    }

    /// Deja listos ReplayGain y AGC para la próxima carga sin tocar la pista
    /// en curso.
    pub fn set_playback_gain_for_next_load(
        &self,
        gain: GainSettings,
        agc: AgcSettings,
    ) -> Result<(), String> {
        install_gain(&mut *lock_core(self)?, gain, agc);
        Ok(())
    }

    /// Aplica ReplayGain/AGC a la reproducción en curso reconstruyendo la
    /// fuente, igual que [`PlayerState::apply_eq`].
    pub fn apply_playback_gain(&self, gain: GainSettings, agc: AgcSettings) -> Result<(), String> {
        let mut core = lock_core(self)?;
        core.gain = gain;
        core.agc = agc;
        core.gain_saves += 1;
        rebuild_engine_source(&mut core, |engine| engine.apply_playback_gain(gain, agc))
    }

    /// Ajuste de ReplayGain y AGC que usará la próxima carga.
    pub fn playback_gain(&self) -> Result<(GainSettings, AgcSettings), String> {
        let core = lock_core(self)?;
        Ok((core.gain, core.agc))
    }

    /// Un paso del ticker: produce lo que hay que emitir — los estados de
    /// stream que la frontera haya generado, la actualización de MPRIS,
    /// `player:tick` mientras suena (o si hay cambios pendientes) y
    /// `player:ended` la primera vez que la cola queda vacía con la pista aún
    /// cargada (final natural). El ticker del comando emite en ese orden.
    pub fn tick(&self, cache: Option<&StreamCacheState>) -> TickOutput {
        let Ok(mut core) = self.core.lock() else {
            return TickOutput::default();
        };
        // #136: si la pista encadenada tomó el relevo, la generación avanza y
        // la sesión de escucha es nueva. El tick que sigue ya describe la
        // pista nueva (el ticker aplicará la transición de cola).
        reconcile_gapless(&mut core);
        let gapless_advanced = core.unreported_advance.take();
        // Destructurar el guard: los préstamos disjuntos de campos no funcionan a
        // través de `DerefMut` del MutexGuard (presta el guard entero).
        let PlayerCore {
            engine,
            seq,
            dirty,
            ended_reported,
            listen_target,
            listen_session_id,
            listen_accum_sec,
            listen_credited,
            listen_anchor,
            gapless_next: _,
            unreported_advance: _,
            eq_saves: _,
            gain_saves: _,
            output_device_saves: _,
            output_device_id: _,
            output_device_status: _,
            open_ticket: _,
            during_load: _,
            eq: _,
            gain: _,
            agc: _,
            crossfade: _,
        } = &mut *core;
        let Some(engine) = engine.as_mut() else {
            return TickOutput::default();
        };
        // Streaming: si la reproducción alcanza la frontera descargada, pausar y
        // esperar a que la descarga avance (y completar seeks pendientes, con
        // espera acotada si la descarga se estanca).
        let mut stream_states = Vec::new();
        let mut stall_refill = None;
        if let Some(cache) = cache {
            if let Some(session) = cache.for_seq(*seq) {
                match guard_stream_frontier(engine, &session, dirty) {
                    FrontierOutcome::Quiet => {}
                    FrontierOutcome::State(payload) => stream_states.push(*payload),
                    FrontierOutcome::StallRefill => stall_refill = Some(session),
                }
            }
        }
        let engine_state = engine.state();
        // MPRIS: estado + posición + identidad de la pista cargada (el hilo
        // D-Bus emite PropertiesChanged si cambian; la posición sólo se
        // expone, nunca se emite en el diff).
        let mpris = Some(MprisTick {
            status: match engine_state {
                EngineState::Playing => PlaybackStatus::Playing,
                EngineState::Paused => PlaybackStatus::Paused,
                EngineState::Stopped => PlaybackStatus::Stopped,
            },
            position: engine.position(),
            track_id: listen_target.as_ref().and_then(|target| match target {
                StreamTarget::Library(track_id) => Some(*track_id),
                StreamTarget::Provider(_) => None,
            }),
            duration: engine.duration(),
        });
        let playing = matches!(engine_state, EngineState::Playing);
        // Acumulación de escucha (P01): sólo avanza con el motor en Playing
        // (pausa/buffer suspenden sin borrar; el re-anclaje tras un parón o un
        // seek hace que el tramo saltado no acredite).
        let listen_credit = if playing {
            if let (Some(target), Some(session_id)) =
                (listen_target.clone(), listen_session_id.clone())
            {
                let position = engine.position().as_secs_f64();
                let rate = engine.rate() as f64;
                let (_, crossed) = listen_step(
                    listen_anchor,
                    listen_accum_sec,
                    listen_credited,
                    position,
                    rate,
                );
                if crossed {
                    Some(ListenCredit {
                        target,
                        listen_session_id: session_id,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            *listen_anchor = None;
            None
        };
        let tick = if playing || *dirty {
            *dirty = false;
            Some(PlayerTickPayload {
                seq: *seq,
                state: state_str(engine_state),
                position_sec: engine.position().as_secs_f64(),
                duration_sec: engine.duration().map(|d| d.as_secs_f64()),
                crossfade: engine.crossfade_state().as_str(),
            })
        } else {
            None
        };
        let ended = if engine.track_ended() && !*ended_reported {
            *ended_reported = true;
            Some(PlayerEndedPayload { seq: *seq })
        } else {
            None
        };
        TickOutput {
            stream_states,
            mpris,
            tick,
            ended,
            stall_refill,
            listen_credit,
            gapless_advanced,
        }
    }

    /// Intenta precargar la siguiente entrada de la cola en el motor (#136).
    ///
    /// Usa la misma decisión pura que el avance natural, pero solo encadena
    /// audio ya reproducible en disco: el fichero descargado de biblioteca o
    /// la caché completa de un stream. No fuerza una descarga nueva: si no
    /// está, devuelve `unavailable` y el fin de pista sigue el camino normal
    /// (habrá hueco, nunca se finge continuidad).
    pub(crate) async fn prefetch_for_queue<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        db: &SqlitePool,
        after_seq: u64,
    ) -> Result<PrefetchOutcome, String> {
        use crate::services::playback_advance::{decide_auto_advance, AdvanceDecision};

        let snapshot = crate::commands::playback_queue::perform_get_playback_queue(db).await?;
        let (entry_id, track_id, announce_early) = match decide_auto_advance(&snapshot) {
            AdvanceDecision::PlayHead { entry_id, track_id } => (entry_id, track_id, true),
            AdvanceDecision::ReplayCurrent { entry_id, track_id } => (entry_id, track_id, false),
            AdvanceDecision::RebuildCycle {
                head_entry_id,
                head_track_id,
                ..
            } => (head_entry_id, head_track_id, false),
            AdvanceDecision::Stop => return Ok(PrefetchOutcome::Skipped),
        };
        let entry = snapshot
            .pending
            .iter()
            .chain(snapshot.history.iter())
            .chain(snapshot.current.iter())
            .find(|entry| entry.entry_id == entry_id);
        let target = if track_id > 0 {
            StreamTarget::Library(track_id)
        } else {
            let Some(entry) = entry else {
                return Ok(PrefetchOutcome::Unavailable {
                    entry_id: Some(entry_id),
                    reason: "la entrada de cola ya no existe".to_string(),
                    warm: None,
                });
            };
            let (Some(service_id), Some(service_track_id)) =
                (entry.service_id, entry.service_track_id.clone())
            else {
                return Ok(PrefetchOutcome::Unavailable {
                    entry_id: Some(entry_id),
                    reason: "la entrada efímera no tiene identidad de proveedor".to_string(),
                    warm: None,
                });
            };
            StreamTarget::Provider(ProviderStreamItem {
                entry_id: entry_id.clone(),
                service_id,
                service_track_id,
            })
        };

        // 1) Biblioteca descargada: el camino natural de `open`.
        let local = if let StreamTarget::Library(library_id) = &target {
            let candidate = sqlx::query_scalar::<_, String>(
                "SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1",
            )
            .bind(library_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
            match candidate {
                Some(path)
                    if tokio::fs::metadata(&path)
                        .await
                        .is_ok_and(|meta| meta.is_file()) =>
                {
                    Some(path)
                }
                _ => None,
            }
        } else {
            None
        };
        let path = match local {
            Some(path) => PathBuf::from(path),
            None => {
                // 2) Caché completa de un stream: el motor la ve como un
                // fichero local más y el encadenado es idéntico.
                match Self::complete_cache_for_target(app, &target).await {
                    Ok(Some((path, _))) => path,
                    Ok(None) => {
                        return Ok(PrefetchOutcome::Unavailable {
                            entry_id: Some(entry_id),
                            reason: "sin fichero local ni caché completa del stream".to_string(),
                            warm: Some(target),
                        })
                    }
                    Err(reason) => {
                        return Ok(PrefetchOutcome::Unavailable {
                            entry_id: Some(entry_id),
                            reason,
                            warm: None,
                        })
                    }
                }
            }
        };

        // #137: el ajuste persistido decide si el encadenado mezcla. Lectura
        // tolerante: un ajuste ilegible conserva el último conocido.
        let crossfade = match crate::commands::settings::perform_get_crossfade_settings(db).await {
            Ok(settings) => Some(CrossfadeConfig::from_secs(settings.seconds as f32)),
            Err(error) => {
                tracing::warn!("no se pudo leer el crossfade persistido: {error}");
                None
            }
        };

        let replaygain = match &target {
            StreamTarget::Library(library_id) => load_track_replaygain(db, *library_id).await,
            StreamTarget::Provider(_) => ReplayGain::default(),
        };

        let mut core = lock_core(self)?;
        if let Some(config) = crossfade {
            core.crossfade = config;
        }
        let crossfade = core.crossfade;
        // Si el motor ya cargó otra pista mientras resolvíamos, el prefetch
        // pertenece a una generación muerta.
        if core.seq != after_seq {
            return Ok(PrefetchOutcome::Skipped);
        }
        if core.gapless_next.is_some() {
            // Otra tarea ya encadenó la siguiente para esta generación.
            return Ok(PrefetchOutcome::Skipped);
        }
        let Some(engine) = core.engine.as_mut() else {
            return Ok(PrefetchOutcome::Skipped);
        };
        engine.set_crossfade(crossfade);
        match engine.prefetch_next_with_gain(&path, replaygain) {
            Ok(_) => {
                core.gapless_next = Some(PendingGapless {
                    entry_id: entry_id.clone(),
                    path,
                    target,
                    announce_early,
                });
                Ok(PrefetchOutcome::Queued { entry_id })
            }
            Err(err) => Ok(PrefetchOutcome::Failed {
                entry_id,
                reason: err.to_string(),
            }),
        }
    }

    /// Localiza en la caché la copia completa de un target de streaming.
    ///
    /// Busca por el prefijo de identidad que usa `cache_file_path_for_target`
    /// (track o proveedor) y valida el marcador `.done`: solo se encadena
    /// audio íntegro, nunca un parcial creciendo. No resuelve red y ejecuta el
    /// escaneo de disco en `spawn_blocking`.
    async fn complete_cache_for_target<R: tauri::Runtime>(
        app: &AppHandle<R>,
        target: &StreamTarget,
    ) -> Result<Option<(PathBuf, StreamSourceInfo)>, String> {
        let dir = stream_cache::cache_dir_path(app)?;
        let target = target.clone();
        tauri::async_runtime::spawn_blocking(move || {
            use sha2::Digest;

            let prefix = match &target {
                StreamTarget::Library(track_id) => format!("track-{track_id}-"),
                StreamTarget::Provider(item) => {
                    let digest = sha2::Sha256::digest(item.service_track_id.as_bytes());
                    format!("provider-{}-{:x}-", item.service_id, digest)
                }
            };
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return Ok(None);
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !name.starts_with(&prefix)
                    || name.ends_with(".done")
                    || name.ends_with(".partial")
                    || name.ends_with(stream_cache::WARM_SUFFIX)
                {
                    continue;
                }
                if let Some(info) = stream_cache::read_complete_cache(&path) {
                    return Ok(Some((path, info)));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|e| format!("Failed to scan stream cache: {e}"))?
    }

    fn is_current_generation(&self, seq: u64) -> bool {
        lock_core(self).is_ok_and(|core| core.seq == seq)
    }

    /// Baja a la caché el stream completo de la siguiente pista mientras suena
    /// la generación `after_seq`. No toca el motor: solo deja el fichero listo
    /// para que «siguiente» y el encadenado lo abran sin red.
    ///
    /// Espera a que la pista actual termine de bajar para no quitarle ancho de
    /// banda. Devuelve `true` si el fichero quedó completo; una generación
    /// nueva cancela la descarga.
    pub(crate) async fn warm_stream_cache<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        db: &SqlitePool,
        target: StreamTarget,
        after_seq: u64,
    ) -> Result<bool, String> {
        let waiting_since = Instant::now();
        loop {
            if !self.is_current_generation(after_seq) || waiting_since.elapsed() > WARM_MAX_WAIT {
                return Ok(false);
            }
            let settled = app
                .state::<StreamCacheState>()
                .for_seq(after_seq)
                .is_none_or(|session| session.complete.load(Ordering::SeqCst));
            if settled {
                break;
            }
            tokio::time::sleep(WARM_POLL_INTERVAL).await;
        }

        let http = stream_http_client();
        let resolved = (self.resolver)(db.clone(), http.clone(), target.clone()).await?;
        let cache_dir = stream_cache::cache_dir_path(app)?;
        tokio::fs::create_dir_all(&cache_dir)
            .await
            .map_err(|e| format!("No se pudo crear la caché de streaming: {}", e))?;
        let final_path = stream_cache::cache_file_path_in_dir(&cache_dir, &target, &resolved.info);
        let session = StreamSession::for_target(
            after_seq,
            target,
            resolved.info.clone(),
            stream_cache::warm_path(&final_path),
        );
        let downloaded = self
            .download_warm_stream(&http, &session, &resolved, after_seq)
            .await;
        if !matches!(downloaded, Ok(true)) {
            discard_partial_async(session.path.clone()).await;
            return downloaded;
        }
        let in_use = app
            .state::<StreamCacheState>()
            .current()
            .is_some_and(|current| current.path == final_path);
        publish_warm_async(Arc::clone(&session), final_path.clone(), in_use).await?;
        stream_cache::spawn_cleanup_cache(app, Some(final_path));
        Ok(!in_use)
    }

    async fn download_warm_stream(
        &self,
        http: &reqwest::Client,
        session: &StreamSession,
        resolved: &ResolvedStream,
        after_seq: u64,
    ) -> Result<bool, String> {
        if let Some(dash) = &resolved.dash {
            let mut cancel_if_stale = || {
                if !self.is_current_generation(after_seq) {
                    session.canceled.store(true, Ordering::SeqCst);
                }
            };
            stream_cache::download_dash_to_cache(
                http,
                session,
                dash,
                &mut || Ok(()),
                &mut cancel_if_stale,
                false,
            )
            .await
            .map_err(|fail| fail.message)?;
            return Ok(session.complete.load(Ordering::SeqCst));
        }

        let mut response = http
            .get(&resolved.url)
            .send()
            .await
            .and_then(|response| response.error_for_status())
            .map_err(|e| e.without_url().to_string())?;
        let expected = response.content_length();
        let mut file = tokio::fs::File::create(&session.path)
            .await
            .map_err(|e| e.to_string())?;
        let mut written = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| e.without_url().to_string())?
        {
            if !self.is_current_generation(after_seq) {
                return Ok(false);
            }
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            written += chunk.len() as u64;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        if expected.is_some_and(|total| total != written) {
            return Err("el stream de la siguiente pista llegó incompleto".to_string());
        }
        session.downloaded_bytes.store(written, Ordering::SeqCst);
        Ok(written > 0)
    }
}

/// Lanza el prefetch de la siguiente entrada sin bloquear la carga actual.
/// El evento `player:prefetch-state` publica `queued`, `unavailable` o
/// `failed`: nunca se pretende que hubo encadenado cuando no lo hubo.
///
/// Si la siguiente solo está en streaming, la baja a la caché y vuelve a
/// intentar el encadenado con el fichero ya completo.
pub fn spawn_gapless_prefetch<R: tauri::Runtime + 'static>(app: AppHandle<R>, seq: u64) {
    tauri::async_runtime::spawn(async move {
        let Some(target) = run_gapless_prefetch(&app, seq).await else {
            return;
        };
        let Some(app_state) = app.try_state::<crate::AppState>() else {
            return;
        };
        let db = app_state.db.clone();
        let warmed = app
            .state::<PlayerState>()
            .warm_stream_cache(&app, &db, target, seq)
            .await;
        match warmed {
            Ok(true) => {
                run_gapless_prefetch(&app, seq).await;
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!("streaming: no se pudo adelantar la siguiente pista: {error}");
            }
        }
    });
}

/// Un intento de encadenado. Devuelve el target cuando la siguiente pista solo
/// existe en streaming y falta en la caché.
async fn run_gapless_prefetch<R: tauri::Runtime>(
    app: &AppHandle<R>,
    seq: u64,
) -> Option<StreamTarget> {
    let db = app.try_state::<crate::AppState>()?.db.clone();
    let outcome = {
        let state = app.state::<PlayerState>();
        state.prefetch_for_queue(app, &db, seq).await
    };
    let mut to_warm = None;
    let payload = match outcome {
        Ok(PrefetchOutcome::Queued { entry_id }) => PrefetchStatePayload {
            seq,
            state: "queued",
            entry_id: Some(entry_id),
            error: None,
        },
        Ok(PrefetchOutcome::Unavailable {
            entry_id,
            reason,
            warm,
        }) => {
            to_warm = warm;
            PrefetchStatePayload {
                seq,
                state: "unavailable",
                entry_id,
                error: Some(reason),
            }
        }
        Ok(PrefetchOutcome::Failed { entry_id, reason }) => PrefetchStatePayload {
            seq,
            state: "failed",
            entry_id: Some(entry_id),
            error: Some(reason),
        },
        Ok(PrefetchOutcome::Skipped) => return None,
        Err(error) => {
            tracing::warn!("gapless: no se pudo preparar la siguiente pista: {error}");
            PrefetchStatePayload {
                seq,
                state: "failed",
                entry_id: None,
                error: Some(error),
            }
        }
    };
    let _ = app.emit(PLAYER_PREFETCH_STATE_EVENT, payload);
    to_warm
}

/// Cliente HTTP para streaming: sin timeout global (una pista puede tardar
/// minutos) pero con timeout de conexión.
fn stream_http_client() -> reqwest::Client {
    crate::download::http_client::apply_ssrf_guards(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/120.0.0.0 Safari/537.36",
            ),
    )
    .build()
    .expect("failed to initialize SSRF-safe stream HTTP client")
}

/// Carga en el motor la caché en curso, validando que siga siendo la
/// generación vigente.
pub(crate) fn load_stream_into_engine<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session: &StreamSession,
    autoplay: bool,
    volume: f64,
) -> Result<Option<f64>, String> {
    let state = app.state::<PlayerState>();
    let mut core = lock_core(&state)?;
    if core.seq != session.seq {
        return Err("carga reemplazada por otra pista".to_string());
    }
    let replaygain = session.replaygain.get().copied().unwrap_or_default();
    let duration = load_path_into_core(&mut core, &session.path, autoplay, volume, replaygain)?;
    begin_listen_session(&mut core, session.target.clone());
    session.started.store(true, Ordering::SeqCst);
    Ok(duration.map(|d| d.as_secs_f64()))
}

/// Modo de la descarga progresiva (ADR-0024, Fase C).
pub(crate) enum StreamDownloadMode {
    /// Descarga nueva: crea la caché desde cero y hace prime.
    Fresh,
    /// Reanuda un parcial validado desde `from` (bytes ya en disco) y hace
    /// prime: la cabecera del parcial se validó antes de darlo por bueno.
    ResumePrime { from: u64 },
    /// Relevo tras estancamiento (Q4): el motor ya está cargado, así que se
    /// añade por Range desde el byte escrito (la respuesta 206 empieza
    /// exactamente ahí) sin volver a primar.
    Takeover { from: u64 },
}

/// Descarga progresiva: escribe la caché mientras el motor la reproduce.
/// El primer tramo (`prime_target`) abre el motor y responde por el canal
/// `ready` que la sesión lleva; el resto continúa en segundo plano.
///
/// `Fresh` y `ResumePrime` hacen prime; `Takeover` no (el motor ya está
/// cargado con la caché en curso).
pub(crate) fn spawn_stream_download<R: tauri::Runtime + 'static>(
    app: AppHandle<R>,
    session: Arc<StreamSession>,
    response: reqwest::Response,
    autoplay: bool,
    volume: f64,
    mode: StreamDownloadMode,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        match mode {
            StreamDownloadMode::Takeover { from } => {
                run_stream_takeover(&app, &session, response, from).await;
            }
            StreamDownloadMode::Fresh => {
                run_stream_download_with_prime(&app, &session, response, autoplay, volume, 0).await;
            }
            StreamDownloadMode::ResumePrime { from } => {
                run_stream_download_with_prime(&app, &session, response, autoplay, volume, from)
                    .await;
            }
        }
    })
}

/// Cuerpo con prime de la descarga progresiva. Con `from == 0` crea la caché
/// desde cero; con `from > 0` reanuda un parcial validado (Fase C): la respuesta
/// 206 continúa exactamente en `from`, el fichero se abre sin truncar y el
/// contador de bytes arranca en `from`, de modo que el prime y la frontera
/// consideran lo ya descargado.
async fn run_stream_download_with_prime<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session: &Arc<StreamSession>,
    mut response: reqwest::Response,
    autoplay: bool,
    volume: f64,
    from: u64,
) {
    // En un 206 el Content-Length cubre el tramo restante: el total de la pista
    // es lo ya escrito más lo que queda. Sin length, la frontera queda
    // desconocida (como en una descarga nueva sin Content-Length).
    let total = response
        .content_length()
        .map(|rest| from + rest)
        .unwrap_or(0);
    session.total_bytes.store(total, Ordering::SeqCst);
    let prime_target = if total > 0 {
        (total / 10).clamp(STREAM_MIN_PRIME_BYTES, STREAM_MAX_PRIME_BYTES)
    } else {
        STREAM_FALLBACK_PRIME_BYTES
    };

    let mut file = if from > 0 {
        // Parcial reanudado: los bytes ya están en disco y su cabecera fue
        // validada al abrir; la respuesta continúa exactamente en `from`.
        use std::io::SeekFrom;
        use tokio::io::AsyncSeekExt;
        let mut reopened = match tokio::fs::OpenOptions::new()
            .write(true)
            .open(&session.path)
            .await
        {
            Ok(file) => file,
            Err(e) => {
                let msg = format!("No se pudo reabrir la caché del stream: {}", e);
                session.canceled.store(true, Ordering::SeqCst);
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Err(msg.clone()));
                }
                stream_cache::emit_state(app, session, Some(msg));
                return;
            }
        };
        if let Err(e) = reopened.seek(SeekFrom::Start(from)).await {
            let msg = format!("No se pudo reabrir la caché del stream: {}", e);
            session.canceled.store(true, Ordering::SeqCst);
            if let Some(tx) = session.take_ready() {
                let _ = tx.send(Err(msg.clone()));
            }
            stream_cache::emit_state(app, session, Some(msg));
            return;
        }
        reopened
    } else {
        match tokio::fs::File::create(&session.path).await {
            Ok(file) => file,
            Err(e) => {
                let msg = format!("No se pudo crear la caché del stream: {}", e);
                session.canceled.store(true, Ordering::SeqCst);
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Err(msg.clone()));
                }
                stream_cache::emit_state(app, session, Some(msg));
                return;
            }
        }
    };
    if from > 0 {
        session.downloaded_bytes.store(from, Ordering::SeqCst);
    }

    let mut primed = session.started.load(Ordering::SeqCst);
    let mut last_emit = Instant::now();

    loop {
        if session.is_canceled() {
            let _ = file.flush().await;
            if !session.complete.load(Ordering::SeqCst) {
                let _ = tokio::fs::remove_file(&session.path).await;
            }
            if let Some(tx) = session.take_ready() {
                let _ = tx.send(Err("carga reemplazada".to_string()));
            }
            return;
        }
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    let msg = format!("Error escribiendo la caché del stream: {}", e);
                    session.canceled.store(true, Ordering::SeqCst);
                    if let Some(tx) = session.take_ready() {
                        let _ = tx.send(Err(msg.clone()));
                    }
                    stream_cache::emit_state(app, session, Some(msg));
                    return;
                }
                let downloaded = session
                    .downloaded_bytes
                    .fetch_add(chunk.len() as u64, Ordering::SeqCst)
                    + chunk.len() as u64;
                if !primed && downloaded >= prime_target {
                    primed = true;
                    match load_stream_into_engine(app, session, autoplay, volume) {
                        Ok(duration) => {
                            if let Some(tx) = session.take_ready() {
                                let _ = tx.send(Ok(duration));
                            }
                        }
                        Err(err) => {
                            session.canceled.store(true, Ordering::SeqCst);
                            if let Some(tx) = session.take_ready() {
                                let _ = tx.send(Err(err.clone()));
                            }
                            stream_cache::emit_state(app, session, Some(err));
                            return;
                        }
                    }
                }
                if last_emit.elapsed() >= STREAM_EVENT_INTERVAL {
                    last_emit = Instant::now();
                    stream_cache::emit_state(app, session, None);
                }
            }
            Ok(None) => {
                let _ = file.flush().await;
                session.complete.store(true, Ordering::SeqCst);
                if !primed {
                    match load_stream_into_engine(app, session, autoplay, volume) {
                        Ok(duration) => {
                            if let Some(tx) = session.take_ready() {
                                let _ = tx.send(Ok(duration));
                            }
                        }
                        Err(err) => {
                            session.canceled.store(true, Ordering::SeqCst);
                            if let Some(tx) = session.take_ready() {
                                let _ = tx.send(Err(err.clone()));
                            }
                            stream_cache::emit_state(app, session, Some(err));
                            return;
                        }
                    }
                }
                let _ = stream_cache::write_done_marker(session);
                stream_cache::emit_state(app, session, None);
                return;
            }
            Err(e) => {
                let msg = format!("Se interrumpió la descarga del stream: {}", e);
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Err(msg.clone()));
                }
                stream_cache::emit_state(app, session, Some(msg));
                return;
            }
        }
    }
}

/// Modo relevo del relleno tras un estancamiento (Q4): el motor ya está
/// cargado con la caché en curso, así que se añaden los bytes de la respuesta
/// 206 (que empieza en `from`) sin tocar lo escrito ni volver a primar. Si el
/// fichero tiene una cola rasgada de la tarea abortada, se recorta a `from`.
async fn run_stream_takeover<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session: &Arc<StreamSession>,
    mut response: reqwest::Response,
    from: u64,
) {
    let mut file = match tokio::fs::OpenOptions::new()
        .write(true)
        .open(&session.path)
        .await
    {
        Ok(file) => file,
        Err(e) => {
            let msg = format!("No se pudo reabrir la caché del stream: {}", e);
            session.canceled.store(true, Ordering::SeqCst);
            stream_cache::emit_state(app, session, Some(msg));
            return;
        }
    };
    use std::io::SeekFrom;
    use tokio::io::AsyncSeekExt;
    let reopen_failed = |session: &StreamSession, e: String| -> String {
        session.canceled.store(true, Ordering::SeqCst);
        session.paused_for_buffer.store(false, Ordering::SeqCst);
        format!("No se pudo reabrir la caché del stream: {}", e)
    };
    let disk_len = match file.metadata().await {
        Ok(meta) => meta.len(),
        Err(e) => {
            let msg = reopen_failed(session, e.to_string());
            stream_cache::emit_state(app, session, Some(msg));
            return;
        }
    };
    if disk_len < from {
        // Bytes contados que no están en el disco: no hay reanudación fiable.
        let msg = reopen_failed(
            session,
            format!("el fichero mide {} bytes y se esperaban {}", disk_len, from),
        );
        stream_cache::emit_state(app, session, Some(msg));
        return;
    }
    if disk_len > from {
        // Bytes contados de más (escritura abortada a medias): recorte limpio.
        if let Err(e) = file.set_len(from).await {
            let msg = reopen_failed(session, e.to_string());
            stream_cache::emit_state(app, session, Some(msg));
            return;
        }
    }
    if let Err(e) = file.seek(SeekFrom::Start(from)).await {
        let msg = reopen_failed(session, e.to_string());
        stream_cache::emit_state(app, session, Some(msg));
        return;
    }

    let mut last_emit = Instant::now();
    loop {
        if session.is_canceled() {
            let _ = file.flush().await;
            if !session.complete.load(Ordering::SeqCst) {
                let _ = tokio::fs::remove_file(&session.path).await;
            }
            return;
        }
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    let msg = format!("Error escribiendo la caché del stream: {}", e);
                    session.canceled.store(true, Ordering::SeqCst);
                    stream_cache::emit_state(app, session, Some(msg));
                    return;
                }
                session
                    .downloaded_bytes
                    .fetch_add(chunk.len() as u64, Ordering::SeqCst);
                if last_emit.elapsed() >= STREAM_EVENT_INTERVAL {
                    last_emit = Instant::now();
                    stream_cache::emit_state(app, session, None);
                }
            }
            Ok(None) => {
                let _ = file.flush().await;
                session.complete.store(true, Ordering::SeqCst);
                let _ = stream_cache::write_done_marker(session);
                stream_cache::emit_state(app, session, None);
                return;
            }
            Err(e) => {
                let msg = format!("Se interrumpió la descarga del stream: {}", e);
                stream_cache::emit_state(app, session, Some(msg));
                return;
            }
        }
    }
}

/// Descarga progresiva de un manifiesto DASH de Tidal: convierte cada segmento
/// (FLAC-en-ISOBMFF) en frames de un FLAC nativo que crece, para que el motor
/// pueda reproducirlo y buscar como con cualquier FLAC local. El prime
/// responde por el canal `ready` que la sesión lleva.
///
/// Con `start_resume` la descarga arranca reanudando un parcial validado
/// (Fase C): la sesión lleva la frontera del último segmento completo.
///
/// Un fallo de catálogo (401/403/410) en el init o en un segmento re-resuelve
/// UNA vez por sesión (ADR-0010.enm.4) y continúa desde el último segmento
/// completo escrito; un segundo fallo termina con error como hoy (parcial
/// borrado). Fallos no-catalog no re-resuelven.
fn spawn_dash_stream_download<R: tauri::Runtime + 'static>(
    app: AppHandle<R>,
    session: Arc<StreamSession>,
    http: reqwest::Client,
    resolver: StreamResolver,
    db: SqlitePool,
    dash: DashManifest,
    autoplay: bool,
    volume: f64,
    start_resume: bool,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut prime = || match load_stream_into_engine(&app, &session, autoplay, volume) {
            Ok(duration) => {
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Ok(duration));
                }
                Ok(())
            }
            Err(err) => {
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Err(err.clone()));
                }
                Err(err)
            }
        };
        let mut progress = || stream_cache::emit_state(&app, &session, None);
        let mut dash = dash;
        let mut resume = start_resume;
        let result = loop {
            let attempt = stream_cache::download_dash_to_cache(
                &http,
                &session,
                &dash,
                &mut prime,
                &mut progress,
                resume,
            )
            .await;
            match attempt {
                Ok(()) => break Ok(()),
                Err(fail) => {
                    let catalog_failure = fail.status.map(is_catalog_status).unwrap_or(false);
                    let can_retry = !session.is_canceled()
                        && !session.complete.load(Ordering::SeqCst)
                        && catalog_failure
                        && session.take_catalog_retry();
                    if !can_retry {
                        break Err(fail);
                    }
                    match resolver(db.clone(), http.clone(), session.target.clone()).await {
                        Ok(new)
                            if new.dash.is_some()
                                && compatible_source(&session.info, &new.info) =>
                        {
                            tracing::warn!(
                                track_id = session.track_id,
                                status = fail.status,
                                "streaming: re-resolución única DASH tras fallo de catálogo; continúa en el segmento siguiente"
                            );
                            dash = new.dash.expect("fuente DASH re-resuelta");
                            resume = true;
                        }
                        Ok(_) => {
                            break Err(stream_cache::DashFailure::from_message(format!(
                                "{}; la fuente re-resuelta no permite continuar la descarga",
                                fail.message
                            )))
                        }
                        Err(e) => {
                            break Err(stream_cache::DashFailure {
                                message: format!(
                                    "{}; el reintento de fuente falló: {}",
                                    fail.message, e
                                ),
                                status: None,
                            })
                        }
                    }
                }
            }
        };
        match result {
            Ok(()) => {
                if session.is_canceled() {
                    if let Some(tx) = session.take_ready() {
                        let _ = tx.send(Err("carga reemplazada".to_string()));
                    }
                } else {
                    stream_cache::emit_state(&app, &session, None);
                }
            }
            Err(err) => {
                // Error final, como hoy: el parcial se borra para no dejar una
                // caché mentirosa (la cancelación ya limpia la tarea sola).
                if !session.complete.load(Ordering::SeqCst) && !session.is_canceled() {
                    discard_partial_async(session.path.clone()).await;
                }
                session.canceled.store(true, Ordering::SeqCst);
                if let Some(tx) = session.take_ready() {
                    let _ = tx.send(Err(err.message.clone()));
                }
                stream_cache::emit_state(&app, &session, Some(err.message));
            }
        }
    })
}

/// Re-resolución única tras la espera acotada del seek pendiente (Q4;
/// ADR-0010.enm.4): resuelve la fuente de nuevo y rellena la MISMA caché.
///
/// - Motor ya cargado (`started`): la fuente re-resuelta continúa por Range
///   desde el byte escrito (modo relevo de `spawn_stream_download`); si la
///   fuente nueva no es compatible con la descarga en curso, error tipado.
/// - Sin prime aún: reinicia la descarga desde cero con la intención de
///   transporte original; el prime responde por el `ready` que la sesión
///   lleva, así que la carga que espera no se entera del relevo.
///
/// Cualquier fallo termina en el error tipado de la sesión y en un estado de
/// error de `player:stream-state` (payload sin cambiar). La tarea que lo
/// invoca la lanza el ticker cuando `PlayerState::tick` reporta
/// `FrontierOutcome::StallRefill`; en pruebas se llama directamente.
pub(crate) fn spawn_stall_refill<R: tauri::Runtime + 'static>(
    app: AppHandle<R>,
    session: Arc<StreamSession>,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move { run_stall_refill(&app, session).await })
}

async fn run_stall_refill<R: tauri::Runtime>(app: &AppHandle<R>, session: Arc<StreamSession>) {
    // La pista pudo cambiar entre el aviso del guard y aquí: sesión muerta,
    // nada que rellenar.
    if session.is_canceled() || session.complete.load(Ordering::SeqCst) {
        return;
    }
    // La tarea estancada no puede escribir más: se aborta antes de resolver
    // para que no compita con el relevo por el fichero de caché.
    session.abort_task();
    let db = app.state::<crate::AppState>().db.clone();
    let http = stream_http_client();
    let state = app.state::<PlayerState>();
    let resolver = state.resolver();
    let resolved = match resolver(db.clone(), http.clone(), session.target.clone()).await {
        Ok(resolved) => resolved,
        Err(e) => return finish_stall(app, &session, StreamFillError::ReResolve(e)),
    };
    let (autoplay, volume) = session.transport_intent();

    if session.started.load(Ordering::SeqCst) {
        if resolved.dash.is_some() || !compatible_source(&session.info, &resolved.info) {
            return finish_stall(
                app,
                &session,
                StreamFillError::Incompatible(
                    "la nueva fuente no es la misma descarga".to_string(),
                ),
            );
        }
        let from = session.downloaded_bytes.load(Ordering::SeqCst);
        let response = match http
            .get(&resolved.url)
            .header(reqwest::header::RANGE, format!("bytes={from}-"))
            .send()
            .await
        {
            Ok(response) if response.status() == reqwest::StatusCode::PARTIAL_CONTENT => response,
            Ok(response) => {
                return finish_stall(
                    app,
                    &session,
                    StreamFillError::Incompatible(format!(
                        "sin soporte de Range (HTTP {})",
                        response.status()
                    )),
                );
            }
            Err(e) => {
                return finish_stall(app, &session, StreamFillError::ReResolve(e.to_string()))
            }
        };
        tracing::info!(
            track_id = session.track_id,
            from,
            "streaming: relleno tras estancamiento por Range desde el byte escrito"
        );
        let handle = spawn_stream_download(
            app.clone(),
            session.clone(),
            response,
            autoplay,
            volume,
            StreamDownloadMode::Takeover { from },
        );
        session.set_task(handle);
    } else {
        // Sin prime aún: la caché se reescribe desde cero (nada la está
        // leyendo) y el prime responde por el `ready` de la sesión.
        if !resolved.dash.is_some() && !compatible_source(&session.info, &resolved.info) {
            return finish_stall(
                app,
                &session,
                StreamFillError::Incompatible("la nueva fuente es otra calidad".to_string()),
            );
        }
        session.downloaded_bytes.store(0, Ordering::SeqCst);
        session.audio_millis.store(0, Ordering::SeqCst);
        match resolved.dash.clone() {
            Some(dash) => {
                tracing::info!(
                    track_id = session.track_id,
                    "streaming: relleno tras estancamiento reinicia la descarga DASH"
                );
                let handle = spawn_dash_stream_download(
                    app.clone(),
                    session.clone(),
                    http.clone(),
                    resolver.clone(),
                    db.clone(),
                    dash,
                    autoplay,
                    volume,
                    false,
                );
                session.set_task(handle);
            }
            None => match http.get(&resolved.url).send().await {
                Ok(response) if response.status().is_success() => {
                    tracing::info!(
                        track_id = session.track_id,
                        "streaming: relleno tras estancamiento reinicia la descarga desde cero"
                    );
                    let handle = spawn_stream_download(
                        app.clone(),
                        session.clone(),
                        response,
                        autoplay,
                        volume,
                        StreamDownloadMode::Fresh,
                    );
                    session.set_task(handle);
                }
                Ok(response) => {
                    finish_stall(
                        app,
                        &session,
                        StreamFillError::ReResolve(format!("HTTP {}", response.status())),
                    );
                }
                Err(e) => {
                    finish_stall(app, &session, StreamFillError::ReResolve(e.to_string()));
                }
            },
        }
    }
}

/// Fin de línea del relleno estancado: aborta la tarea, suelta el seek
/// pendiente, limpia el buffering, cancela la sesión y devuelve el estado de
/// error para `player:stream-state` (payload sin cambiar).
fn terminate_stall(session: &StreamSession, err: StreamFillError) -> StreamStatePayload {
    tracing::warn!(
        track_id = session.track_id,
        error = %err.message(),
        "streaming: relleno tras estancamiento falló"
    );
    session.abort_task();
    session.clear_pending_seek();
    session.paused_for_buffer.store(false, Ordering::SeqCst);
    session.canceled.store(true, Ordering::SeqCst);
    stream_cache::state_payload(session, Some(err.message()))
}

/// Fin de línea del relleno lanzado por el ticker: terminaliza y emite.
fn finish_stall<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session: &Arc<StreamSession>,
    err: StreamFillError,
) {
    let payload = terminate_stall(session, err);
    stream_cache::emit_state(app, session, payload.error);
}

/// Dos fuentes son la misma descarga reanudable: mismo servicio, formato y
/// calidad física (el nombre de caché codifica exactamente esos campos).
pub(crate) fn compatible_source(a: &StreamSourceInfo, b: &StreamSourceInfo) -> bool {
    a.service_name == b.service_name
        && a.extension == b.extension
        && a.bit_depth == b.bit_depth
        && a.sample_rate == b.sample_rate
}

/// Lo que un paso de la guarda de frontera pide al ticker.
#[derive(Debug)]
pub(crate) enum FrontierOutcome {
    /// Nada que hacer.
    Quiet,
    /// Estado de stream a emitir por `player:stream-state`.
    State(Box<StreamStatePayload>),
    /// El seek pendiente lleva una ventana completa de espera acotada sin
    /// progreso de descarga: lanzar la re-resolución única (relleno).
    StallRefill,
}

/// Guarda de frontera del streaming: mantiene la reproducción por detrás de
/// lo descargado.
///
/// - Seek pendiente: se aplica cuando la descarga alcanza el destino (+3 s de
///   margen) y se reanuda si el usuario buscaba mientras sonaba. La espera es
///   ACOTADA (Q4): si la descarga no avanza nada durante
///   `STREAM_PENDING_SEEK_TIMEOUT`, se pide la re-resolución única; si tras el
///   relleno sigue estancada otra ventana igual, se suelta el seek con un
///   error tipado. Una sesión completa sirve el seek directamente (los datos
///   ya están) y una sesión interrumpida lo suelta sin dejar buffering.
/// - Reproducción en directo: si la posición entra en los últimos segundos
///   descargados, se pausa (`buffering`); se reanuda cuando lo descargado
///   supera la posición + 10 s.
pub(crate) fn guard_stream_frontier(
    engine: &mut PlayerEngine,
    session: &StreamSession,
    dirty: &mut bool,
) -> FrontierOutcome {
    // El seek pendiente se atiende antes que nada: una sesión completa sirve
    // el seek directamente (los datos ya están) y una interrumpida lo suelta
    // sin dejar buffering; ninguna de las dos puede quedarse esperando.
    if let Some(target) = session.take_pending_seek() {
        if session.complete.load(Ordering::SeqCst) {
            return serve_pending_seek(engine, session, dirty, target);
        }
        if session.is_canceled() {
            session.paused_for_buffer.store(false, Ordering::SeqCst);
            return FrontierOutcome::State(Box::new(stream_cache::state_payload(session, None)));
        }
        let duration = engine.duration().map(|d| d.as_secs_f64());
        let reachable = duration
            .and_then(|d| session.frontier_secs(d))
            .map(|frontier| frontier >= target + 3.0)
            .unwrap_or(false);
        if reachable {
            return serve_pending_seek(engine, session, dirty, target);
        }
        // Aparcar de nuevo y vigilar el estancamiento: ventana acotada sin
        // progreso -> re-resolución única; otra ventana tras el relleno ->
        // error tipado.
        session.set_pending_seek(target);
        session.paused_for_buffer.store(true, Ordering::SeqCst);
        return match session.stall_check(STREAM_PENDING_SEEK_TIMEOUT) {
            StallCheck::Progressing => FrontierOutcome::Quiet,
            StallCheck::Stalled => FrontierOutcome::StallRefill,
            StallCheck::Exhausted => FrontierOutcome::State(Box::new(terminate_stall(
                session,
                StreamFillError::StillStalled,
            ))),
        };
    }

    if session.complete.load(Ordering::SeqCst) || session.is_canceled() {
        return FrontierOutcome::Quiet;
    }
    let duration = match engine.duration().map(|d| d.as_secs_f64()) {
        Some(duration) => duration,
        None => return FrontierOutcome::Quiet,
    };
    let Some(frontier) = session.frontier_secs(duration) else {
        return FrontierOutcome::Quiet;
    };

    let position = engine.position().as_secs_f64();
    let playing = matches!(engine.state(), EngineState::Playing);
    if playing && position >= frontier - FRONTIER_PAUSE_MARGIN_SECS {
        engine.pause();
        session.paused_for_buffer.store(true, Ordering::SeqCst);
        *dirty = true;
        FrontierOutcome::State(Box::new(stream_cache::state_payload(session, None)))
    } else if !playing
        && session.paused_for_buffer.load(Ordering::SeqCst)
        && frontier >= position + FRONTIER_RESUME_MARGIN_SECS
    {
        let _ = engine.resume();
        session.paused_for_buffer.store(false, Ordering::SeqCst);
        *dirty = true;
        FrontierOutcome::State(Box::new(stream_cache::state_payload(session, None)))
    } else {
        FrontierOutcome::Quiet
    }
}

/// Sirve un seek pendiente: mueve el motor, reanuda si el usuario buscaba
/// sonando y limpia el buffering. Si el motor no puede moverse, el seek vuelve
/// a la cola para el siguiente paso.
fn serve_pending_seek(
    engine: &mut PlayerEngine,
    session: &StreamSession,
    dirty: &mut bool,
    target: f64,
) -> FrontierOutcome {
    if engine.seek(Duration::from_secs_f64(target)).is_ok() {
        if session.take_resume_after_seek() {
            let _ = engine.resume();
        }
        session.paused_for_buffer.store(false, Ordering::SeqCst);
        *dirty = true;
        FrontierOutcome::State(Box::new(stream_cache::state_payload(session, None)))
    } else {
        session.set_pending_seek(target);
        FrontierOutcome::Quiet
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn la_peticion_de_apertura_mas_reciente_retira_a_las_anteriores() {
        let mut core = PlayerCore::default();
        let lenta = core.claim_open_ticket();
        assert!(!core.is_superseded(lenta), "sola, la petición manda");

        let rapida = core.claim_open_ticket();

        assert!(core.is_superseded(lenta), "la lenta ya no puede publicar");
        assert!(!core.is_superseded(rapida));
    }

    #[test]
    fn solo_la_carga_retirada_se_distingue_de_un_fallo_real() {
        assert!(is_replaced_load(REPLACED_LOAD_ERROR));
        assert!(is_replaced_load("carga reemplazada"));
        assert!(!is_replaced_load("sin fuente: la resolución falló"));
    }

    #[tokio::test]
    async fn una_cache_desaparecida_se_resuelve_de_nuevo_una_vez() {
        let attempts = AtomicUsize::new(0);

        let result = retry_if_cache_vanished(|| async {
            match attempts.fetch_add(1, Ordering::SeqCst) {
                0 => Err(engine_error(EngineError::FileNotFound)),
                _ => Ok("reproduciendo"),
            }
        })
        .await;

        assert_eq!(result, Ok("reproduciendo"));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn otro_error_no_se_reintenta_y_la_cache_que_sigue_ausente_se_intenta_solo_dos_veces() {
        let attempts = AtomicUsize::new(0);
        let result: Result<(), String> = retry_if_cache_vanished(|| async {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err("El proveedor rechazó el stream (HTTP 403)".to_string())
        })
        .await;
        assert!(result.is_err());
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            1,
            "un fallo real no se repite"
        );

        attempts.store(0, Ordering::SeqCst);
        let result: Result<(), String> = retry_if_cache_vanished(|| async {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err(engine_error(EngineError::FileNotFound))
        })
        .await;
        assert_eq!(result, Err("audio file not found".to_string()));
        assert_eq!(attempts.load(Ordering::SeqCst), 2, "un único reintento");
    }

    /// WAV PCM mono de 16 bits en silencio.
    fn write_wav(path: &Path, seconds: u32) {
        let data_len = seconds * 8_000 * 2;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8_000u32.to_le_bytes());
        bytes.extend_from_slice(&16_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.resize(44 + data_len as usize, 0);
        std::fs::write(path, bytes).expect("wav");
    }

    #[test]
    fn un_ajuste_guardado_tras_el_relevo_reabre_la_pista_nueva_y_lo_publica() {
        use syncify_player::sim::{SimulatedBackend, VirtualClock};

        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        write_wav(&first, 1);
        write_wav(&second, 5);
        let clock = VirtualClock::new();
        let mut engine = PlayerEngine::with_backend(Box::new(SimulatedBackend::new(clock.clone())));
        engine.load(&first, true).unwrap();
        engine.prefetch_next(&second).unwrap();
        let state = PlayerState::default();
        {
            let mut core = lock_core(&state).unwrap();
            core.engine = Some(engine);
            core.gapless_next = Some(PendingGapless {
                entry_id: "b".to_string(),
                path: second.clone(),
                target: StreamTarget::Library(2),
                announce_early: true,
            });
        }
        // El audio ya cruzó a la segunda, pero el ticker aún no ha pasado.
        clock.advance(Duration::from_millis(1_500));

        state
            .apply_playback_gain(GainSettings::track(), AgcSettings::disabled())
            .unwrap();

        {
            let core = lock_core(&state).unwrap();
            let engine = core.engine.as_ref().unwrap();
            assert_eq!(engine.loaded().map(|t| t.path.clone()), Some(second));
            assert_eq!(core.seq, 1);
        }
        let advanced = state.tick(None).gapless_advanced.expect("relevo publicado");
        assert_eq!((advanced.seq, advanced.entry_id.as_str()), (1, "b"));
        assert!(state.tick(None).gapless_advanced.is_none());
    }

    #[test]
    fn una_lectura_anterior_a_un_guardado_no_lo_pisa() {
        let state = PlayerState::default();
        let seen = state.dsp_saves().unwrap();
        state
            .apply_playback_gain(GainSettings::track(), AgcSettings::disabled())
            .unwrap();
        let old_eq = EqSettings::from_bands([syncify_player::eq::EqBand::peak(440.0, 1.0, 3.0)]);

        state
            .install_persisted_dsp(
                seen,
                old_eq,
                GainSettings::off(),
                AgcSettings::disabled(),
                None,
            )
            .unwrap();

        assert_eq!(state.playback_gain().unwrap().0, GainSettings::track());
        // Del EQ no hubo guardado: la lectura sí se instala.
        assert_eq!(lock_core(&state).unwrap().eq, old_eq);
    }
}
