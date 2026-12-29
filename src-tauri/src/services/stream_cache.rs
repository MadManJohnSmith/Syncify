//! Fase 2 — Caché y sesión de streaming progresivo.
//!
//! El motor nativo (`syncify-player`, rodio+symphonia) reproduce ficheros
//! locales. Para streaming, la descarga progresiva escribe un fichero en la
//! caché de la app y el motor lo reproduce mientras crece:
//!
//! 1. `services::playback_session` resuelve la URL (`services::streaming`),
//!    hace el *prime* (buffer inicial) y carga el motor.
//! 2. El resto de la descarga continúa en segundo plano escribiendo el mismo
//!    fichero.
//! 3. El ticker de `commands::player` (vía `PlayerState::tick`) vigila la
//!    frontera descargada: si la reproducción se acerca al final de lo
//!    descargado, pausa y espera ("buffering"); los seeks fuera del rango
//!    descargado quedan pendientes hasta que la descarga los alcanza.
//!
//! La URL y la sesión viven sólo en backend; al webview le llega una etiqueta
//! honesta de calidad (`StreamSourceInfo`) y eventos de estado.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::Digest;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

use super::streaming::{DashManifest, StreamSourceInfo, StreamTarget};

/// Presupuesto máximo de la caché de streaming (se limpia la más antigua).
const CACHE_BUDGET_BYTES: u64 = 3 * 1024 * 1024 * 1024; // 3 GiB
/// Sufijo del fichero que se baja por adelantado: no es una caché servible
/// hasta que [`publish_warm`] lo renombra.
pub(crate) const WARM_SUFFIX: &str = ".warm";
/// Los parciales abandonados (crash) se limpian al arrancar la siguiente sesión.
const PARTIAL_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Payload de `player:stream-state` (camelCase para el webview).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatePayload {
    pub seq: u64,
    /// `0` para una entrada efímera de proveedor.
    pub track_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    pub buffering: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub complete: bool,
    pub pending_seek_sec: Option<f64>,
    pub service_name: String,
    pub quality_label: String,
    pub quality_tier: String,
    /// `direct` | `isrc` | `metadata` (identidad de la grabación).
    pub match_method: String,
    pub error: Option<String>,
}

/// Reloj de estancamiento del seek pendiente (Fase C, Q4): los bytes vistos
/// por última vez y el instante desde el que no hay progreso de descarga.
#[derive(Debug, Clone)]
pub(crate) struct StallWatch {
    pub(crate) bytes: u64,
    pub(crate) since: Instant,
}

/// Estado del reloj de estancamiento en un paso del guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StallCheck {
    /// La descarga avanza (o no hay seek aparcado): seguir esperando.
    Progressing,
    /// Ventana completa sin progreso y relleno aún no intentado: toca la
    /// re-resolución única.
    Stalled,
    /// Ventana completa sin progreso y relleno ya intentado: error tipado.
    Exhausted,
}

/// Sesión de streaming activa (o cacheada) para UNA carga del motor.
pub struct StreamSession {
    /// `seq` del motor al que pertenece esta sesión.
    pub seq: u64,
    /// `0` para una entrada efímera de proveedor.
    pub track_id: i64,
    pub target: StreamTarget,
    pub info: StreamSourceInfo,
    pub path: PathBuf,
    /// `0` = desconocido (servidor sin Content-Length).
    pub total_bytes: AtomicU64,
    pub downloaded_bytes: AtomicU64,
    /// Milisegundos de audio ya escritos (0 = no aplica): el streaming DASH
    /// conoce la duración real por muestras demuxeadas, no por bytes.
    pub audio_millis: AtomicU64,
    pub complete: AtomicBool,
    pub canceled: AtomicBool,
    /// El motor ya está cargado con este fichero.
    pub started: AtomicBool,
    /// El ticker pausó el motor por quedarse sin buffer.
    pub paused_for_buffer: AtomicBool,
    /// Seek pedido más allá de la frontera descargada (se completa al llegar).
    pub pending_seek_sec: Mutex<Option<f64>>,
    /// Tras completar un seek pendiente, reanudar (el usuario buscaba mientras sonaba).
    resume_after_seek: AtomicBool,
    /// Con qué transporte debe abrirse el motor al primar (el relleno que
    /// toma la descarga tras un estancamiento reutiliza la intención original).
    autoplay_on_prime: AtomicBool,
    volume_on_prime: Mutex<f64>,
    /// Canal `ready` del `open` en curso: sobrevive a la sustitución de la
    /// tarea de descarga (re-resolución tras estancamiento) para que el prime
    /// tardío siga respondiendo a la carga que espera.
    ready: Mutex<Option<tokio::sync::oneshot::Sender<Result<Option<f64>, String>>>>,
    /// Tarea de descarga en curso (el relleno tras estancamiento la aborta
    /// antes de tomar el relevo).
    download_task: Mutex<Option<JoinHandle<()>>>,
    /// Vigilancia del estancamiento del seek pendiente (Q4).
    stall_watch: Mutex<Option<StallWatch>>,
    /// La re-resolución única del relleno ya se intentó para esta sesión.
    refill_attempted: AtomicBool,
    /// Segmentos DASH completos ya demuxeados y escritos (0 = progresivo o
    /// sin segmentos terminados): la frontera exacta para reanudar por
    /// segmentos.
    segments_done: AtomicU32,
    /// La re-resolución única por fallo de catálogo (401/403/410,
    /// ADR-0010.enm.4) ya se consumió en esta sesión.
    catalog_retried: AtomicBool,
    /// Etiquetas ReplayGain de la pista, para la carga en el motor al primar
    /// (vacías en una entrada de proveedor).
    pub replaygain: std::sync::OnceLock<syncify_player::gain::ReplayGain>,
}

impl StreamSession {
    pub fn new(
        seq: u64,
        track_id: i64,
        info: StreamSourceInfo,
        path: PathBuf,
    ) -> Arc<StreamSession> {
        Self::for_target(seq, StreamTarget::Library(track_id), info, path)
    }

    pub fn for_target(
        seq: u64,
        target: StreamTarget,
        info: StreamSourceInfo,
        path: PathBuf,
    ) -> Arc<StreamSession> {
        let track_id = target.track_id();
        Arc::new(StreamSession {
            seq,
            track_id,
            target,
            info,
            path,
            total_bytes: AtomicU64::new(0),
            downloaded_bytes: AtomicU64::new(0),
            audio_millis: AtomicU64::new(0),
            complete: AtomicBool::new(false),
            canceled: AtomicBool::new(false),
            started: AtomicBool::new(false),
            paused_for_buffer: AtomicBool::new(false),
            pending_seek_sec: Mutex::new(None),
            resume_after_seek: AtomicBool::new(false),
            autoplay_on_prime: AtomicBool::new(false),
            volume_on_prime: Mutex::new(1.0),
            ready: Mutex::new(None),
            download_task: Mutex::new(None),
            stall_watch: Mutex::new(None),
            refill_attempted: AtomicBool::new(false),
            segments_done: AtomicU32::new(0),
            catalog_retried: AtomicBool::new(false),
            replaygain: std::sync::OnceLock::new(),
        })
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::SeqCst)
    }

    /// Segundos de audio disponibles según los bytes descargados.
    /// `None` cuando aún no se conoce el tamaño total.
    ///
    /// El streaming DASH (FLAC segmentado) escribe las muestras demuxeadas, así
    /// que su frontera es exacta: `audio_millis` manda cuando está presente.
    pub fn frontier_secs(&self, duration_secs: f64) -> Option<f64> {
        let audio_ms = self.audio_millis.load(Ordering::SeqCst);
        if audio_ms > 0 && duration_secs.is_finite() && duration_secs > 0.0 {
            return Some((audio_ms as f64 / 1000.0).min(duration_secs));
        }
        let total = self.total_bytes.load(Ordering::SeqCst);
        if total == 0 || !duration_secs.is_finite() || duration_secs <= 0.0 {
            return None;
        }
        let downloaded = self.downloaded_bytes.load(Ordering::SeqCst).min(total);
        Some(downloaded as f64 / total as f64 * duration_secs)
    }

    pub fn take_pending_seek(&self) -> Option<f64> {
        self.pending_seek_sec.lock().ok().and_then(|mut p| p.take())
    }

    pub fn set_pending_seek(&self, sec: f64) {
        if let Ok(mut p) = self.pending_seek_sec.lock() {
            *p = Some(sec);
        }
    }

    pub fn set_resume_after_seek(&self, resume: bool) {
        self.resume_after_seek.store(resume, Ordering::SeqCst);
    }

    pub fn take_resume_after_seek(&self) -> bool {
        self.resume_after_seek.swap(false, Ordering::SeqCst)
    }

    /// Descarta el seek pendiente sin servirlo (sesión interrumpida o
    /// estancada de verdad: el guard deja de reaparcarlo).
    pub fn clear_pending_seek(&self) {
        if let Ok(mut p) = self.pending_seek_sec.lock() {
            *p = None;
        }
    }

    /// Registra la intención de transporte con la que el prime debe abrir el
    /// motor (la usa el relleno que toma la descarga tras un estancamiento).
    pub fn set_transport_intent(&self, autoplay: bool, volume: f64) {
        self.autoplay_on_prime.store(autoplay, Ordering::SeqCst);
        if let Ok(mut v) = self.volume_on_prime.lock() {
            *v = volume;
        }
    }

    /// `(autoplay, volume)` con los que esta carga quería abrir el motor.
    pub fn transport_intent(&self) -> (bool, f64) {
        let volume = self.volume_on_prime.lock().map(|v| *v).unwrap_or(1.0);
        (self.autoplay_on_prime.load(Ordering::SeqCst), volume)
    }

    /// Instala el canal `ready` que responde al `open` en curso.
    pub fn install_ready(&self, tx: tokio::sync::oneshot::Sender<Result<Option<f64>, String>>) {
        if let Ok(mut ready) = self.ready.lock() {
            *ready = Some(tx);
        }
    }

    /// Toma el canal `ready` (una sola vez): el prime responde con él.
    pub fn take_ready(&self) -> Option<tokio::sync::oneshot::Sender<Result<Option<f64>, String>>> {
        self.ready.lock().ok().and_then(|mut ready| ready.take())
    }

    /// Registra la tarea de descarga en curso.
    pub fn set_task(&self, handle: JoinHandle<()>) {
        if let Ok(mut task) = self.download_task.lock() {
            *task = Some(handle);
        }
    }

    /// Aborta la tarea de descarga en curso, si la hay.
    pub fn abort_task(&self) {
        if let Ok(mut task) = self.download_task.lock() {
            if let Some(handle) = task.take() {
                handle.abort();
            }
        }
    }

    /// Segmentos DASH completos ya escritos.
    #[cfg(test)]
    pub(crate) fn segments_done(&self) -> u32 {
        self.segments_done.load(Ordering::SeqCst)
    }

    /// Registra el último segmento DASH completo demuxeado y escrito.
    pub fn set_segments_done(&self, segments: u32) {
        self.segments_done.store(segments, Ordering::SeqCst);
    }

    /// Consume la re-resolución única por fallo de catálogo: `true` si este
    /// paso es quien la toma (toca re-resolver), `false` si ya se usó.
    pub fn take_catalog_retry(&self) -> bool {
        !self.catalog_retried.swap(true, Ordering::SeqCst)
    }

    /// Arranca la vigilancia del estancamiento para un seek recién aparcado.
    pub fn begin_stall_watch(&self) {
        if let Ok(mut watch) = self.stall_watch.lock() {
            *watch = Some(StallWatch {
                bytes: self.downloaded_bytes.load(Ordering::SeqCst),
                since: Instant::now(),
            });
        }
    }

    /// Sólo pruebas: fija la base de bytes actual y envejece el reloj de
    /// estancamiento, como si la ventana completa hubiera pasado sin progreso.
    /// Sincronizar `bytes` evita que una escritura tardía de la descarga
    /// reinicie la ventana y convierta el test en un flake de timing.
    #[cfg(test)]
    pub(crate) fn age_stall_watch(&self, by: Duration) {
        if let Ok(mut watch) = self.stall_watch.lock() {
            if let Some(w) = watch.as_mut() {
                w.bytes = self.downloaded_bytes.load(Ordering::SeqCst);
                w.since -= by;
            }
        }
    }

    /// Sólo pruebas: si la re-resolución única ya se consumió.
    #[cfg(test)]
    pub(crate) fn refill_attempted_for_test(&self) -> bool {
        self.refill_attempted.load(Ordering::SeqCst)
    }

    /// Paso del reloj de estancamiento (Q4): compara los bytes descargados con
    /// la última observación; una ventana completa sin progreso declara la
    /// descarga estancada y consume la re-resolución única.
    pub(crate) fn stall_check(&self, window: Duration) -> StallCheck {
        let downloaded = self.downloaded_bytes.load(Ordering::SeqCst);
        let Ok(mut guard) = self.stall_watch.lock() else {
            return StallCheck::Progressing;
        };
        let Some(watch) = guard.as_mut() else {
            return StallCheck::Progressing;
        };
        if downloaded != watch.bytes {
            watch.bytes = downloaded;
            watch.since = Instant::now();
            return StallCheck::Progressing;
        }
        if watch.since.elapsed() < window {
            return StallCheck::Progressing;
        }
        watch.since = Instant::now();
        if !self.refill_attempted.swap(true, Ordering::SeqCst) {
            StallCheck::Stalled
        } else {
            StallCheck::Exhausted
        }
    }
}

/// Estado gestionado (`app.manage`) con la sesión de streaming actual.
#[derive(Default)]
pub struct StreamCacheState {
    current: Arc<Mutex<Option<Arc<StreamSession>>>>,
    /// Raíz alternativa de la caché (sólo pruebas: el runtime simulado no
    /// tiene directorio de caché propio y no debe escribir en `~/.cache`).
    dir_override: Mutex<Option<PathBuf>>,
    /// Bandera single-flight para evitar escaneos simultáneos de `cleanup_cache`.
    cleanup_in_flight: Arc<AtomicBool>,
}

impl StreamCacheState {
    /// Sólo pruebas: fija la raíz de la caché para este estado gestionado.
    #[cfg(test)]
    pub(crate) fn set_cache_dir_override(&self, dir: PathBuf) {
        if let Ok(mut guard) = self.dir_override.lock() {
            *guard = Some(dir);
        }
    }

    fn cache_root(&self) -> Option<PathBuf> {
        self.dir_override
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub(crate) fn session_slot(&self) -> Arc<Mutex<Option<Arc<StreamSession>>>> {
        Arc::clone(&self.current)
    }

    pub(crate) fn cleanup_in_flight_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cleanup_in_flight)
    }

    pub(crate) fn install_in_slot(
        slot: &Mutex<Option<Arc<StreamSession>>>,
        session: Arc<StreamSession>,
    ) {
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(session);
        }
    }

    pub(crate) fn cancel_in_slot(
        slot: &Mutex<Option<Arc<StreamSession>>>,
    ) -> Option<Arc<StreamSession>> {
        if let Ok(mut guard) = slot.lock() {
            if let Some(session) = guard.take() {
                session.canceled.store(true, Ordering::SeqCst);
                return Some(session);
            }
        }
        None
    }

    pub fn install(&self, session: Arc<StreamSession>) {
        Self::install_in_slot(&self.current, session);
    }

    pub fn current(&self) -> Option<Arc<StreamSession>> {
        self.current.lock().ok().and_then(|guard| guard.clone())
    }

    /// Sesión cuya `seq` coincide con la carga actual del motor.
    pub fn for_seq(&self, seq: u64) -> Option<Arc<StreamSession>> {
        self.current().filter(|session| session.seq == seq)
    }

    /// Cancela y olvida la sesión actual (la descarga en curso lo detecta y
    /// limpia su parcial). Devuelve la sesión si existía.
    pub fn cancel_current(&self) -> Option<Arc<StreamSession>> {
        Self::cancel_in_slot(&self.current)
    }
}

/// Construye el payload de `player:stream-state` para la sesión (lo usan
/// `emit_state` y la sesión de reproducción, que lo devuelve al ticker).
pub fn state_payload(session: &StreamSession, error: Option<String>) -> StreamStatePayload {
    let total = session.total_bytes.load(Ordering::SeqCst);
    StreamStatePayload {
        seq: session.seq,
        track_id: session.track_id,
        entry_id: match &session.target {
            StreamTarget::Provider(item) => Some(item.entry_id.clone()),
            StreamTarget::Library(_) => None,
        },
        buffering: session.paused_for_buffer.load(Ordering::SeqCst),
        downloaded_bytes: session.downloaded_bytes.load(Ordering::SeqCst),
        total_bytes: (total > 0).then_some(total),
        complete: session.complete.load(Ordering::SeqCst),
        pending_seek_sec: session.pending_seek_sec.lock().ok().and_then(|p| *p),
        service_name: session.info.service_name.clone(),
        quality_label: session.info.quality_label.clone(),
        match_method: session.info.match_method.clone(),
        quality_tier: session.info.quality_tier.clone(),
        error,
    }
}

/// Emite `player:stream-state` para la sesión.
pub fn emit_state<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session: &StreamSession,
    error: Option<String>,
) {
    let payload = state_payload(session, error);
    let _ = app.emit("player:stream-state", payload);
}

// ---------------------------------------------------------------------------
// Caché en disco
// ---------------------------------------------------------------------------

/// Resuelve la ruta del directorio de caché de streaming sin tocar el disco.
pub(crate) fn cache_dir_path<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    match app
        .try_state::<StreamCacheState>()
        .and_then(|state| state.cache_root())
    {
        Some(root) => Ok(root),
        None => Ok(app
            .path()
            .app_cache_dir()
            .map_err(|e| format!("No se pudo obtener la caché de la app: {}", e))?
            .join("stream")),
    }
}

/// Directorio de caché de streaming (`app_cache_dir/stream`). Las pruebas
/// pueden fijar una raíz alternativa en `StreamCacheState` (el runtime
/// simulado no tiene directorio de caché propio).
pub fn cache_dir<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = cache_dir_path(app)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("No se pudo crear la caché de streaming: {}", e))?;
    Ok(dir)
}

/// Calcula la ruta de caché dentro de `dir` sin tocar el disco.
pub(crate) fn cache_file_path_in_dir(
    dir: &Path,
    target: &StreamTarget,
    info: &StreamSourceInfo,
) -> PathBuf {
    let identity = match target {
        StreamTarget::Library(track_id) => format!("track-{track_id}"),
        StreamTarget::Provider(item) => {
            let digest = sha2::Sha256::digest(item.service_track_id.as_bytes());
            format!("provider-{}-{:x}", item.service_id, digest)
        }
    };
    let name = format!(
        "{identity}-{}-{}bit-{}hz.{}",
        info.service_name,
        info.bit_depth.unwrap_or(0),
        info.sample_rate.unwrap_or(0),
        info.extension
    );
    dir.join(name)
}

/// Nombre estable por pista+calidad: permite reutilizar una descarga completa
/// aunque la URL firmada haya caducado.
pub fn cache_file_path<R: tauri::Runtime>(
    app: &AppHandle<R>,
    track_id: i64,
    info: &StreamSourceInfo,
) -> Result<PathBuf, String> {
    cache_file_path_for_target(app, &StreamTarget::Library(track_id), info)
}

pub fn cache_file_path_for_target<R: tauri::Runtime>(
    app: &AppHandle<R>,
    target: &StreamTarget,
    info: &StreamSourceInfo,
) -> Result<PathBuf, String> {
    Ok(cache_file_path_in_dir(&cache_dir(app)?, target, info))
}

fn marker_path(path: &Path) -> PathBuf {
    with_suffix(path, ".done")
}

fn partial_marker_path(path: &Path) -> PathBuf {
    with_suffix(path, ".partial")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "stream".to_string());
    name.push_str(suffix);
    path.with_file_name(name)
}

#[derive(Serialize, Deserialize)]
struct CacheMarker {
    bytes: u64,
    info: StreamSourceInfo,
}

/// Frontera exacta de un parcial DASH (Fase C): el último segmento completo
/// demuxeado y los bytes/milisegundos que había escritos en ese punto. La
/// escritura va detrás de los frames de cada segmento, así que tras un crash
/// puede estar un segmento por detrás del fichero: la reanudación trunca a
/// esta frontera y recupera el segmento siguiente.
#[derive(Serialize, Deserialize)]
struct PartialMarker {
    bytes: u64,
    segments_done: u32,
    audio_millis: u64,
}

/// Escribe el marcador `.done` al completar una descarga (con la info real de
/// calidad obtenida, para que la reutilización no mienta). La escritura es
/// atómica para los lectores: se escribe un temporal en el mismo directorio y
/// se renombra; `read_complete_cache` nunca observa un JSON truncado.
pub fn write_done_marker(session: &StreamSession) -> Result<(), String> {
    let marker = CacheMarker {
        bytes: session.downloaded_bytes.load(Ordering::SeqCst),
        info: session.info.clone(),
    };
    let json = serde_json::to_vec(&marker)
        .map_err(|e| format!("No se pudo serializar el marcador de caché: {}", e))?;
    let dest = marker_path(&session.path);
    let tmp = with_suffix(&session.path, &format!(".done.tmp-{}", std::process::id()));

    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("No se pudo escribir el marcador de caché: {}", e));
    }

    #[cfg(windows)]
    {
        // `rename` no reemplaza en Windows; se retira el anterior. El lector
        // puede ver `None`, pero nunca un marcador a medias.
        let _ = std::fs::remove_file(&dest);
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("No se pudo publicar el marcador de caché: {}", e));
    }
    Ok(())
}

/// Comprueba si el fichero cacheado está completo (marcador + tamaño real).
pub fn read_complete_cache(path: &Path) -> Option<StreamSourceInfo> {
    let raw = std::fs::read(marker_path(path)).ok()?;
    let marker: CacheMarker = serde_json::from_slice(&raw).ok()?;
    let len = std::fs::metadata(path).ok()?.len();
    if len == marker.bytes && marker.bytes > 0 {
        Some(marker.info)
    } else {
        None
    }
}

/// Ruta provisional de una descarga adelantada para `final_path`.
pub(crate) fn warm_path(final_path: &Path) -> PathBuf {
    with_suffix(final_path, WARM_SUFFIX)
}

/// Convierte una descarga adelantada completa en caché servible. Si la pista ya
/// se está reproduciendo desde `final_path` (`in_use`), manda esa sesión y lo
/// adelantado se descarta.
pub(crate) fn publish_warm(
    warm: &StreamSession,
    final_path: &Path,
    in_use: bool,
) -> Result<(), String> {
    let _ = std::fs::remove_file(marker_path(&warm.path));
    if in_use {
        discard_partial(&warm.path);
        return Ok(());
    }
    discard_partial(final_path);
    std::fs::rename(&warm.path, final_path)
        .map_err(|e| format!("No se pudo publicar la caché adelantada: {}", e))?;
    let _ = std::fs::remove_file(partial_marker_path(&warm.path));
    let ready = StreamSession::for_target(
        warm.seq,
        warm.target.clone(),
        warm.info.clone(),
        final_path.to_path_buf(),
    );
    ready.downloaded_bytes.store(
        warm.downloaded_bytes.load(Ordering::SeqCst),
        Ordering::SeqCst,
    );
    write_done_marker(&ready)
}

/// Lo que una reanudación de parcial necesita saber (Fase C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PartialResume {
    /// Bytes ya escritos (frontera de reanudación: Range en el progresivo,
    /// truncado a frontera de segmento en DASH).
    pub bytes: u64,
    /// Último segmento DASH completo demuxeado (0 en el progresivo).
    pub segments_done: u32,
    /// Milisegundos de audio escritos (0 en el progresivo).
    pub audio_millis: u64,
}

/// Escribe el marcador de parcial DASH de la sesión: la frontera exacta para
/// reanudar tras un crash (un segmento por detrás como mucho).
pub(crate) fn write_partial_marker(session: &StreamSession) -> Result<(), String> {
    let marker = PartialMarker {
        bytes: session.downloaded_bytes.load(Ordering::SeqCst),
        segments_done: session.segments_done.load(Ordering::SeqCst),
        audio_millis: session.audio_millis.load(Ordering::SeqCst),
    };
    let json = serde_json::to_vec(&marker)
        .map_err(|e| format!("No se pudo serializar el marcador de parcial: {}", e))?;
    std::fs::write(partial_marker_path(&session.path), json)
        .map_err(|e| format!("No se pudo escribir el marcador de parcial: {}", e))
}

/// Descarta un parcial y su marcador (el parcial inválido se descarta, no se
/// reanuda ni se deja para el siguiente arranque). No-op sin fichero.
pub(crate) fn discard_partial(path: &Path) {
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_file(partial_marker_path(path));
}

/// Descarga completada (Fase C): elimina toda entrada de caché de streaming de
/// la pista —fichero, `.done` y `.partial`— para que la siguiente reproducción
/// no sirva contenido viejo: o manda el fichero local recién descargado, o se
/// vuelve a streamear. Fallo blando: la invalidación nunca debe fallar la
/// descarga; una entrada que no se pudiera borrar queda avisada en el log y la
/// recogerá después la limpieza por LRU. El `-` del prefijo evita colisiones
/// (`track-1-` no casa con `track-11-`).
pub fn invalidate_track<R: tauri::Runtime>(app: &AppHandle<R>, track_id: i64) {
    let dir = match cache_dir(app) {
        Ok(dir) => dir,
        Err(e) => {
            tracing::warn!(
                track_id,
                error = %e,
                "streaming: no se pudo localizar la caché para invalidarla tras la descarga"
            );
            return;
        }
    };
    let prefix = format!("track-{track_id}-");
    let mut removed = 0u32;
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(&prefix) {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        tracing::info!(
            track_id,
            entries = removed,
            "streaming: caché de la pista invalidada tras completar la descarga"
        );
    }
}

/// Parcial reanudable en `path` para esta fuente (Fase C): valida la cabecera
/// ANTES de darlo por bueno y hacer prime.
///
/// - FLAC (extensión `flac`, y siempre en DASH, que cachea FLAC nativo): la
///   cabecera debe ser `fLaC` + STREAMINFO válido (`read_flac_header`).
/// - DASH exige además el marcador de segmentos, coherente con el fichero (el
///   fichero puede tener una cola rasgada del crash; nunca menos bytes que la
///   frontera del marcador).
/// - El progresivo reanuda desde el tamaño en disco: es "el byte recibido".
///   Otros formatos progresivos (mp3) no tienen validación fiable de cabecera:
///   no se reanudan (descarga desde cero, como hoy).
///
/// `None` si no hay parcial o no es reanudable.
pub(crate) fn read_resumable_partial(
    path: &Path,
    info: &StreamSourceInfo,
    dash: bool,
) -> Option<PartialResume> {
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 {
        return None;
    }
    let is_flac = dash || info.extension.eq_ignore_ascii_case("flac");
    if !is_flac {
        // Sin validación fiable para otros formatos: no reanudar.
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    syncify_fmp4_flac::read_flac_header(&mut file).ok()?;
    if dash {
        let raw = std::fs::read(partial_marker_path(path)).ok()?;
        let marker: PartialMarker = serde_json::from_slice(&raw).ok()?;
        if marker.bytes == 0 || marker.segments_done == 0 || len < marker.bytes {
            // Marcador ausente, recién reiniciado o incoherente con el fichero.
            return None;
        }
        Some(PartialResume {
            bytes: marker.bytes,
            segments_done: marker.segments_done,
            audio_millis: marker.audio_millis,
        })
    } else {
        // Una cola rasgada (chunk a medias en el crash) queda dentro de estos
        // bytes: es el riesgo declarado de reanudar por el byte recibido.
        Some(PartialResume {
            bytes: len,
            segments_done: 0,
            audio_millis: 0,
        })
    }
}

/// Intervalo máximo entre eventos de progreso durante la descarga DASH.
const DASH_EVENT_INTERVAL: Duration = Duration::from_millis(750);
/// Reintentos por petición (init y cada segmento).
const DASH_FETCH_ATTEMPTS: u32 = 3;

/// Fallo de una descarga DASH: mensaje final y, si la petición recibió un
/// estado HTTP, el código (la re-resolución única ante 401/403/410 de
/// ADR-0010.enm.4 decide con él).
#[derive(Debug, Clone)]
pub struct DashFailure {
    pub(crate) message: String,
    pub(crate) status: Option<u16>,
}

impl DashFailure {
    pub(crate) fn from_message(message: impl Into<String>) -> DashFailure {
        DashFailure {
            message: message.into(),
            status: None,
        }
    }
}

/// Descarga un manifiesto DASH (FLAC-en-ISOBMFF segmentado, lo que Tidal
/// entrega para lossless/hi-res) a la caché como un **FLAC nativo que crece**:
/// cabecera con el STREAMINFO real del init + frames demuxeados por segmento.
///
/// `on_prime` se llama una vez, cuando hay suficiente audio para abrir el
/// motor (devolver `Err` aborta); `on_progress` se llama como mucho cada
/// `DASH_EVENT_INTERVAL` para emitir estado. El parcial NO se borra aquí ante
/// un fallo: lo decide el lanzador, que conoce la re-resolución única (un
/// fallo de catálogo continúa desde el último segmento completo; el error
/// final borra, como hoy). Sí se borra al detectar cancelación.
///
/// Con `resume` continúa una descarga interrumpida: trunca al último
/// segmento completo demuxeado (lo lleva `segments_done` en la sesión) y
/// sigue desde el segmento siguiente sin reescribir la cabecera.
pub async fn download_dash_to_cache<F, G>(
    http: &reqwest::Client,
    session: &StreamSession,
    dash: &DashManifest,
    on_prime: &mut F,
    on_progress: &mut G,
    resume: bool,
) -> Result<(), DashFailure>
where
    F: FnMut() -> Result<(), String>,
    G: FnMut(),
{
    download_dash_inner(http, session, dash, on_prime, on_progress, resume).await
}

async fn download_dash_inner<F, G>(
    http: &reqwest::Client,
    session: &StreamSession,
    dash: &DashManifest,
    on_prime: &mut F,
    on_progress: &mut G,
    resume: bool,
) -> Result<(), DashFailure>
where
    F: FnMut() -> Result<(), String>,
    G: FnMut(),
{
    use std::io::SeekFrom;
    use tokio::io::AsyncSeekExt;

    // El init trae el STREAMINFO real: de ahí salen la duración y la etiqueta
    // (Tidal declara 96 kHz en el MPD donde el FLAC real trae 192 kHz).
    let init = get_bytes_with_retries(http, &dash.init_url)
        .await
        .map_err(|fail| DashFailure {
            message: format!("No se pudo descargar el init del stream: {}", fail.message),
            status: fail.status,
        })?;
    let info = syncify_fmp4_flac::read_init(&init)
        .map_err(|e| DashFailure::from_message(format!("El init del stream no es FLAC: {}", e)))?;

    let mut file;
    let mut samples_total: u64;
    let mut written_bytes: u64;
    let start_segment;

    if resume {
        // Reanudación por segmentos (Fase C): la sesión lleva el último
        // segmento completo demuxeado; el truncado limpio recorta cualquier
        // cola rasgada de la interrupción. Si la frontera ya cubre todos los
        // segmentos (crash entre el último segmento y el marcador .done), el
        // bucle no ejecuta iteraciones y la cola de la función completa la
        // caché sin re-descargar nada.
        let segments_done = session.segments_done.load(Ordering::SeqCst);
        written_bytes = session.downloaded_bytes.load(Ordering::SeqCst);
        let rate = info.sample_rate as u64;
        samples_total = if rate > 0 {
            session
                .audio_millis
                .load(Ordering::SeqCst)
                .saturating_mul(rate)
                / 1000
        } else {
            0
        };
        start_segment = segments_done + 1;
        let mut reopened = tokio::fs::OpenOptions::new()
            .write(true)
            .open(&session.path)
            .await
            .map_err(|e| {
                DashFailure::from_message(format!("No se pudo reabrir la caché del stream: {}", e))
            })?;
        reopened.set_len(written_bytes).await.map_err(|e| {
            DashFailure::from_message(format!("No se pudo reabrir la caché del stream: {}", e))
        })?;
        reopened
            .seek(SeekFrom::Start(written_bytes))
            .await
            .map_err(|e| {
                DashFailure::from_message(format!("No se pudo reabrir la caché del stream: {}", e))
            })?;
        file = reopened;
        tracing::info!(
            track_id = session.track_id,
            from_segment = start_segment,
            bytes = written_bytes,
            "streaming: reanudación DASH desde el último segmento completo"
        );
    } else {
        start_segment = 1;
        samples_total = 0;
        // La descarga desde cero invalida cualquier marcador de parcial previo.
        let _ = std::fs::remove_file(partial_marker_path(&session.path));
        file = tokio::fs::File::create(&session.path).await.map_err(|e| {
            DashFailure::from_message(format!("No se pudo crear la caché del stream: {}", e))
        })?;
        let mut header: Vec<u8> = Vec::with_capacity(4 + 4 + 34);
        syncify_fmp4_flac::write_flac_header(&mut header, &info).map_err(|e| {
            DashFailure::from_message(format!("No se pudo escribir la cabecera FLAC: {}", e))
        })?;
        file.write_all(&header).await.map_err(|e| {
            DashFailure::from_message(format!("Error escribiendo la caché del stream: {}", e))
        })?;
        written_bytes = header.len() as u64;
        session
            .downloaded_bytes
            .store(written_bytes, Ordering::SeqCst);
    }

    let total_secs = info.duration_secs();
    let prime_secs = (total_secs / 10.0).clamp(8.0, 30.0);
    let mut primed = session.started.load(Ordering::SeqCst);
    let mut last_emit = Instant::now();

    for seg in start_segment..=dash.total_segments {
        if session.is_canceled() {
            let _ = file.flush().await;
            if !session.complete.load(Ordering::SeqCst) {
                let _ = tokio::fs::remove_file(&session.path).await;
                let _ = std::fs::remove_file(partial_marker_path(&session.path));
            }
            return Ok(());
        }

        let segment = get_bytes_with_retries(http, &dash.segment_url(seg))
            .await
            .map_err(|fail| DashFailure {
                message: format!(
                    "Se interrumpió la descarga (segmento {}): {}",
                    seg, fail.message
                ),
                status: fail.status,
            })?;

        // Los frames de cada segmento se escriben de una vez para no partir una
        // escritura en mitad de un frame.
        let mut frames: Vec<u8> = Vec::with_capacity(segment.len());
        let samples = syncify_fmp4_flac::demux_segment(&init, &segment, &mut |frame| {
            frames.extend_from_slice(frame);
            Ok(())
        })
        .map_err(|e| DashFailure::from_message(format!("Segmento {} ilegible: {}", seg, e)))?;

        file.write_all(&frames).await.map_err(|e| {
            DashFailure::from_message(format!("Error escribiendo la caché del stream: {}", e))
        })?;
        samples_total += samples;
        written_bytes += frames.len() as u64;
        session
            .downloaded_bytes
            .store(written_bytes, Ordering::SeqCst);
        session.set_segments_done(seg);
        if info.sample_rate > 0 {
            let audio_ms = samples_total.saturating_mul(1000) / info.sample_rate as u64;
            session.audio_millis.store(audio_ms, Ordering::SeqCst);
            // Estimación para la barra de progreso: bytes por segundo escritos.
            if audio_ms > 0 && total_secs > 0.0 {
                let estimate =
                    (written_bytes as f64 / (audio_ms as f64 / 1000.0) * total_secs) as u64;
                session
                    .total_bytes
                    .store(estimate.max(written_bytes), Ordering::SeqCst);
            }
        }
        // Frontera durable del parcial (Fase C): el crash deja el marcador un
        // segmento por detrás del fichero, nunca por delante.
        if let Err(error) = write_partial_marker(session) {
            tracing::warn!(path = %session.path.display(), %error, "[StreamCache] A partial stream could not be marked; it will not be resumed");
        }

        let audio_secs = if info.sample_rate > 0 {
            samples_total as f64 / info.sample_rate as f64
        } else {
            0.0
        };
        if !primed && audio_secs >= prime_secs {
            primed = true;
            on_prime().map_err(DashFailure::from_message)?;
        }
        if last_emit.elapsed() >= DASH_EVENT_INTERVAL {
            last_emit = Instant::now();
            on_progress();
        }
    }

    file.flush().await.map_err(|e| {
        DashFailure::from_message(format!("Error escribiendo la caché del stream: {}", e))
    })?;
    session.complete.store(true, Ordering::SeqCst);
    if !primed {
        on_prime().map_err(DashFailure::from_message)?;
    }
    if let Err(error) = write_done_marker(session) {
        tracing::warn!(path = %session.path.display(), %error, "[StreamCache] A finished stream could not be marked; it will be fetched again");
    }
    // El marcador de parcial ya no describe nada: la caché está completa.
    let _ = std::fs::remove_file(partial_marker_path(&session.path));
    on_progress();
    Ok(())
}

/// GET con reintentos acotados: son muchos payloads pequeños y un fallo
/// puntual no debe matar la reproducción. El error conserva el último estado
/// HTTP recibido, si lo hubo.
async fn get_bytes_with_retries(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, DashFailure> {
    let mut last_err = String::new();
    let mut last_status: Option<u16> = None;
    for attempt in 1..=DASH_FETCH_ATTEMPTS {
        match http.get(url).send().await {
            Ok(response) if response.status().is_success() => match response.bytes().await {
                Ok(bytes) => return Ok(bytes.to_vec()),
                Err(e) => last_err = e.to_string(),
            },
            Ok(response) => {
                last_status = Some(response.status().as_u16());
                last_err = format!("HTTP {}", response.status());
            }
            Err(e) => last_err = e.to_string(),
        }
        if attempt < DASH_FETCH_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
        }
    }
    Err(DashFailure {
        message: last_err,
        status: last_status,
    })
}

/// Limpia parciales abandonados y recorta la caché en `dir` al presupuesto
/// (borra los más antiguos). Nunca toca `keep`.
pub(crate) fn cleanup_cache_in_dir(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    let now = SystemTime::now();
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let is_keep = keep.map(|k| k == path).unwrap_or(false);
        if is_keep {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        // Parciales viejos: descartar sin piedad.
        if path.extension().map(|e| e == "part").unwrap_or(false)
            && now
                .duration_since(modified)
                .map(|d| d > PARTIAL_MAX_AGE)
                .unwrap_or(false)
        {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(marker_path(&path));
            let _ = std::fs::remove_file(partial_marker_path(&path));
            continue;
        }
        files.push((path, meta.len(), modified));
    }

    let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= CACHE_BUDGET_BYTES {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, len, _) in files {
        if total <= CACHE_BUDGET_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            let _ = std::fs::remove_file(marker_path(&path));
            let _ = std::fs::remove_file(partial_marker_path(&path));
            total = total.saturating_sub(len);
        }
    }
}

/// Limpia parciales abandonados y recorta la caché al presupuesto (borra los
/// más antiguos). Nunca toca el fichero de la sesión recién creada.
pub fn cleanup_cache<R: tauri::Runtime>(app: &AppHandle<R>, keep: Option<&Path>) {
    let Ok(dir) = cache_dir(app) else {
        return;
    };
    cleanup_cache_in_dir(&dir, keep);
}

/// Lanza `cleanup_cache_in_dir` en `spawn_blocking` en modo fire-and-forget,
/// protegido por una bandera single-flight para evitar escaneos simultáneos.
/// Devuelve `true` si se lanzó la tarea o `false` si ya había una en curso.
pub(crate) fn spawn_cleanup_cache_in_dir(
    dir: PathBuf,
    keep: Option<PathBuf>,
    in_flight: Arc<AtomicBool>,
) -> bool {
    if in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    drop(tauri::async_runtime::spawn_blocking(move || {
        struct ResetGuard(Arc<AtomicBool>);
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = ResetGuard(in_flight);
        cleanup_cache_in_dir(&dir, keep.as_deref());
    }));
    true
}

/// Lanza la limpieza de caché en segundo plano (`spawn_blocking`) sin bloquear
/// el hilo del runtime Tokio ni solapar escaneos concurrentes.
pub(crate) fn spawn_cleanup_cache<R: tauri::Runtime>(app: &AppHandle<R>, keep: Option<PathBuf>) {
    let Ok(dir) = cache_dir_path(app) else {
        return;
    };
    let in_flight = app
        .try_state::<StreamCacheState>()
        .map(|state| state.cleanup_in_flight_flag())
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let _ = spawn_cleanup_cache_in_dir(dir, keep, in_flight);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::streaming::StreamSourceInfo;

    fn sample_info() -> StreamSourceInfo {
        StreamSourceInfo {
            service_name: "qobuz".to_string(),
            service_track_id: "1".to_string(),
            format: "FLAC".to_string(),
            codec: Some("flac".to_string()),
            container: Some("FLAC".to_string()),
            extension: "flac".to_string(),
            bit_depth: Some(24),
            sample_rate: Some(192000),
            quality_label: "FLAC 24 bits / 192 kHz".to_string(),
            quality_tier: "hires".to_string(),
            source_name: "Qobuz API oficial".to_string(),
            match_method: "direct".to_string(),
        }
    }

    #[test]
    fn dash_frontier_uses_written_audio_not_bytes() {
        // El streaming DASH conoce las muestras escritas: la frontera es exacta
        // aunque la estimación de bytes sea imprecisa.
        let session = StreamSession::new(1, 42, sample_info(), PathBuf::from("/tmp/x.flac"));
        session.total_bytes.store(1_000, Ordering::SeqCst);
        session.downloaded_bytes.store(100, Ordering::SeqCst);
        session.audio_millis.store(42_500, Ordering::SeqCst);
        assert_eq!(session.frontier_secs(200.0), Some(42.5));
        // Nunca por encima de la duración real.
        session.audio_millis.store(999_000, Ordering::SeqCst);
        assert_eq!(session.frontier_secs(200.0), Some(200.0));
        // Sin audio escrito vuelve a la estimación por bytes.
        session.audio_millis.store(0, Ordering::SeqCst);
        assert_eq!(session.frontier_secs(200.0), Some(20.0));
    }

    /// FLAC nativo sintético: cabecera real (la del fixture fMP4) + cola.
    fn write_flac_partial(path: &Path, tail: &[u8]) {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/syncify-fmp4-flac/tests/fixtures/tiny-fmp4-flac.m4a");
        let data = std::fs::read(&fixture).expect("fixture fmp4");
        let info = syncify_fmp4_flac::read_init(&data).expect("init");
        let mut out = Vec::new();
        syncify_fmp4_flac::write_flac_header(&mut out, &info).expect("cabecera");
        out.extend_from_slice(tail);
        std::fs::write(path, out).expect("parcial");
    }

    #[test]
    fn resumable_partial_validates_the_flac_header_before_accepting_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track-1-qobuz-24bit-192000hz.flac");
        // Sin fichero no hay parcial.
        assert!(read_resumable_partial(&path, &sample_info(), false).is_none());
        // Cabecera FLAC válida: reanudable desde el byte en disco.
        write_flac_partial(&path, &[0xFF, 0xF8, 1, 2, 3, 4]);
        let resume = read_resumable_partial(&path, &sample_info(), false).expect("parcial válido");
        assert_eq!(resume.bytes, std::fs::metadata(&path).unwrap().len());
        assert_eq!(resume.segments_done, 0);
        assert_eq!(resume.audio_millis, 0);
        // Basura guardada con la extensión FLAC: descartada, no reanudada.
        std::fs::write(&path, b"<html>404 Not Found</html>").unwrap();
        assert!(read_resumable_partial(&path, &sample_info(), false).is_none());
        // Fichero vacío (crash antes de la cabecera): nada que reanudar.
        std::fs::write(&path, b"").unwrap();
        assert!(read_resumable_partial(&path, &sample_info(), false).is_none());
    }

    #[test]
    fn progressive_partials_without_reliable_validation_are_not_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track-1-deezer-0bit-320000hz.mp3");
        std::fs::write(&path, b"ID3 audio bytes").unwrap();
        let mut info = sample_info();
        info.extension = "mp3".to_string();
        assert!(read_resumable_partial(&path, &info, false).is_none());
    }

    #[test]
    fn dash_partials_require_a_coherent_segment_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track-1-tidal-16bit-44100hz.flac");
        write_flac_partial(&path, &[0u8; 64]);
        let len = std::fs::metadata(&path).unwrap().len();
        let marker_path = partial_marker_path(&path);
        // Sin marcador no se sabe qué segmentos están completos: no reanudar.
        assert!(read_resumable_partial(&path, &sample_info(), true).is_none());
        // Marcador coherente con el fichero: reanudable en la frontera.
        std::fs::write(
            &marker_path,
            serde_json::json!({"bytes": len, "segments_done": 2, "audio_millis": 4_200})
                .to_string(),
        )
        .unwrap();
        let resume = read_resumable_partial(&path, &sample_info(), true).expect("coherente");
        assert_eq!(resume.bytes, len);
        assert_eq!(resume.segments_done, 2);
        assert_eq!(resume.audio_millis, 4_200);
        // Marcador por delante del fichero (fichero recortado): incoherente.
        std::fs::write(
            &marker_path,
            serde_json::json!({"bytes": len + 10, "segments_done": 2, "audio_millis": 4_200})
                .to_string(),
        )
        .unwrap();
        assert!(read_resumable_partial(&path, &sample_info(), true).is_none());
        // Frontera 0: marcador de una descarga recién reiniciada.
        std::fs::write(
            &marker_path,
            serde_json::json!({"bytes": 0, "segments_done": 0, "audio_millis": 0}).to_string(),
        )
        .unwrap();
        assert!(read_resumable_partial(&path, &sample_info(), true).is_none());
    }

    #[test]
    fn cancel_marks_session() {
        let state = StreamCacheState::default();
        let session = StreamSession::new(3, 7, sample_info(), PathBuf::from("/tmp/y.flac"));
        assert!(state.for_seq(3).is_none());
        state.install(session.clone());
        assert!(state.for_seq(3).is_some());
        assert!(state.cancel_current().is_some());
        assert!(session.is_canceled());
        assert!(state.current().is_none());
    }

    #[tokio::test]
    async fn spawn_cleanup_cache_single_flight_prevents_overlapping_scans() {
        let dir = tempfile::tempdir().unwrap();
        let flag = Arc::new(AtomicBool::new(true));

        // Mientras la bandera está activa, no se lanza un segundo escaneo.
        assert!(!spawn_cleanup_cache_in_dir(
            dir.path().to_path_buf(),
            None,
            Arc::clone(&flag)
        ));

        // Al liberarla, se lanza una sola tarea y al terminar restablece la bandera.
        flag.store(false, Ordering::Release);
        assert!(spawn_cleanup_cache_in_dir(
            dir.path().to_path_buf(),
            None,
            Arc::clone(&flag)
        ));

        for _ in 0..50 {
            if !flag.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            !flag.load(Ordering::Acquire),
            "single-flight flag must reset after cleanup finishes"
        );
    }
}
