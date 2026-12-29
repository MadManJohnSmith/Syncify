//! Integración MPRIS nativa (Linux) del motor de reproducción local.
//!
//! La ruta antigua (`<audio>` + WebKit MediaSession) heredaba MPRIS del motor
//! media de WebKitGTK. Con el motor nativo (`syncify-player`, rodio + symphonia)
//! esa herencia desaparece: este servicio la reconstruye con `zbus` sobre el bus
//! de sesión y expone `org.mpris.MediaPlayer2` + `.Player` en
//! `/org/mpris/MediaPlayer2` (nombre de bus `org.mpris.MediaPlayer2.syncify`).
//!
//! Desde P02 (#133) MPRIS lee y manda sobre el BACKEND, no sobre la webview:
//! - El ticker alimenta transporte, posición y la identidad de la pista
//!   cargada; los metadatos (título, artista, álbum, carátula) se resuelven
//!   desde la biblioteca por `track_id`, sin que la UI los empuje.
//! - Play/Pause/Next/Previous/Stop/Seek/SetPosition se ejecutan con
//!   `services::player_control` sobre `PlayerState` y el agregado persistido
//!   de cola. Las propiedades `Shuffle` y `LoopStatus` son escribibles y se
//!   persisten en `player_state`.
//! - La UI es una vista: recibe `player:advanced` y `player:modes-changed`.
//!
//! Sin bus de sesión disponible (o fuera de Linux) el servicio degrada a no-op:
//! la app arranca igual y los comandos no fallan.

// El Mutex solo lo tocan el estado compartido y lock_shared, plumbing de los
// backends nativos (D-Bus MPRIS en Linux, SMTC en Windows); en el resto de
// plataformas el servicio es un stub.
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tauri::AppHandle;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use tauri::Manager;

/// Estado de reproducción que ve MPRIS (`PlaybackStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
}

impl PlaybackStatus {
    // Solo el hilo D-Bus de Linux lo traduce a string; en el resto de
    // plataformas el servicio es un stub y quedaria como codigo muerto.
    #[cfg(target_os = "linux")]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
        }
    }
}

/// Identidad y duración de la pista que el motor tiene cargada. La publica el
/// ticker; los metadatos textuales los completa el servicio desde SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowPlaying {
    pub track_id: i64,
    pub duration: Option<Duration>,
}

/// `LoopStatus` de MPRIS ("None" | "Track" | "Playlist").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg(any(target_os = "linux", target_os = "windows"))]
enum LoopStatus {
    #[default]
    None,
    Track,
    Playlist,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl LoopStatus {
    #[cfg(target_os = "linux")]
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track => "Track",
            Self::Playlist => "Playlist",
        }
    }

    fn from_repeat(value: &str) -> Self {
        match value {
            "one" => Self::Track,
            "all" => Self::Playlist,
            _ => Self::None,
        }
    }
}

/// Copia interna (normalizada) de los metadatos.
// El plumbing siguiente (MprisMetadata, Shared, Snapshot, lock_shared,
// LoopStatus) lo consumen los backends de Linux (MPRIS) y Windows (SMTC); en
// el resto de plataformas el servicio es un stub y quedaria como codigo muerto.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg(any(target_os = "linux", target_os = "windows"))]
struct MprisMetadata {
    track_id: Option<i64>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration_us: Option<i64>,
    art_url: Option<String>,
}

/// Capacidades que MPRIS anuncia (`CanPlay`, `CanPause`, `CanGoNext`,
/// `CanGoPrevious`, `CanSeek`). Solo se anuncia lo posible: sin pista cargada
/// no hay nada que reproducir, pausar, saltar ni buscar (#644 punto 4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(any(target_os = "linux", target_os = "windows"))]
struct Capabilities {
    can_play: bool,
    can_pause: bool,
    can_go_next: bool,
    can_go_previous: bool,
    can_seek: bool,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Capabilities {
    /// Con pista, `Previous` siempre actúa (reinicia la actual o vuelve al
    /// historial) y `Next` solo si la cola tiene a dónde ir.
    fn for_state(has_track: bool, queue_has_next: bool) -> Self {
        Self {
            can_play: has_track,
            can_pause: has_track,
            can_go_next: has_track && queue_has_next,
            can_go_previous: has_track,
            can_seek: has_track,
        }
    }
}

/// ¿Un `next` manual haría algo con esta cola? Misma decisión que ejecuta la
/// acción real, para que lo anunciado y lo posible no se separen.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn queue_has_next(snapshot: &crate::commands::playback_queue::PlaybackQueueSnapshot) -> bool {
    !matches!(
        crate::services::playback_advance::decide_manual_next(snapshot),
        crate::services::playback_advance::AdvanceDecision::Stop
    )
}

/// Cada cuánto se relee la cola para refrescar `CanGoNext` mientras suena una
/// pista (la cola cambia sin que la pista cambie: añadir, quitar, reordenar).
#[cfg(any(target_os = "linux", target_os = "windows"))]
const QUEUE_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// Estado compartido entre el ticker/acciones y el hilo del backend nativo.
#[derive(Debug, Clone, Default)]
#[cfg(any(target_os = "linux", target_os = "windows"))]
struct Shared {
    playback: PlaybackStatus,
    position_us: i64,
    metadata: MprisMetadata,
    loop_status: LoopStatus,
    shuffle: bool,
    /// La cola tiene siguiente (último valor leído; ver `queue_checked_at`).
    queue_has_next: bool,
    /// Cuándo se lanzó la última lectura de la cola; `None` fuerza otra.
    queue_checked_at: Option<std::time::Instant>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Shared {
    fn capabilities(&self) -> Capabilities {
        Capabilities::for_state(self.metadata.track_id.is_some(), self.queue_has_next)
    }
}

/// Subconjunto que decide si hay que emitir `PropertiesChanged` o actualizar SMTC.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg(any(target_os = "linux", target_os = "windows"))]
struct Snapshot {
    playback: PlaybackStatus,
    metadata: MprisMetadata,
    loop_status: LoopStatus,
    shuffle: bool,
    capabilities: Capabilities,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl From<&Shared> for Snapshot {
    fn from(shared: &Shared) -> Self {
        Self {
            playback: shared.playback,
            metadata: shared.metadata.clone(),
            loop_status: shared.loop_status,
            shuffle: shared.shuffle,
            capabilities: shared.capabilities(),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn lock_shared(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Servicio de controles multimedia del SO. En Linux arranca el hilo D-Bus
/// (MPRIS), en Windows arranca el hilo SMTC (`souvlaki`); en el resto es no-op.
pub struct MprisService {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    shared: std::sync::Arc<Mutex<Shared>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl MprisService {
    /// Arranca el servicio (Linux/Windows) o devuelve el no-op (resto de plataformas).
    /// No falla nunca: si el backend del SO no está disponible sólo se registra un aviso.
    pub fn start(app: &AppHandle) -> Self {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            use std::sync::atomic::AtomicBool;
            use std::sync::Arc;

            let shared = Arc::new(Mutex::new(Shared::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let service = Self {
                shared: Arc::clone(&shared),
                stop: Arc::clone(&stop),
            };
            // Modos persistidos desde el arranque: refleja la cola real
            // antes de que la webview restaure nada.
            if let Some(db) = app
                .try_state::<crate::AppState>()
                .map(|state| state.db.clone())
            {
                let shared = Arc::clone(&shared);
                tauri::async_runtime::spawn(async move {
                    match crate::commands::playback_queue::perform_get_playback_queue(&db).await {
                        Ok(snapshot) => {
                            let mut shared = lock_shared(&shared);
                            shared.shuffle = snapshot.shuffle;
                            shared.loop_status = LoopStatus::from_repeat(&snapshot.repeat);
                        }
                        Err(e) => tracing::warn!("mpris: no se pudieron leer los modos: {e}"),
                    }
                });
            }
            let app = app.clone();
            let spawn = std::thread::Builder::new()
                .name("syncify-mpris".into())
                .spawn(move || {
                    #[cfg(target_os = "linux")]
                    if let Err(err) = linux::serve(&app, &shared, &stop) {
                        tracing::warn!("mpris: servicio no disponible: {err}");
                    }
                    #[cfg(target_os = "windows")]
                    if let Err(err) = windows::serve(&app, &shared, &stop) {
                        tracing::warn!("smtc: servicio no disponible: {err}");
                    }
                });
            if let Err(err) = spawn {
                tracing::warn!("mpris: no se pudo arrancar el hilo: {err}");
            }
            service
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = app;
            Self {}
        }
    }

    /// Publica el estado del motor (lo llama el ticker cada 250 ms). Si la
    /// pista cambió, resuelve sus metadatos desde la biblioteca en segundo
    /// plano; la UI no participa.
    pub fn update_playback<R: tauri::Runtime>(
        &self,
        app: &AppHandle<R>,
        status: PlaybackStatus,
        position: Duration,
        now_playing: Option<NowPlaying>,
    ) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let mut fetch_track = None;
            let mut refresh_queue = false;
            {
                let mut shared = lock_shared(&self.shared);
                shared.playback = status;
                shared.position_us = i64::try_from(position.as_micros()).unwrap_or(i64::MAX);
                let track_id = now_playing.map(|now| now.track_id);
                if shared.metadata.track_id != track_id {
                    shared.metadata = MprisMetadata {
                        track_id,
                        duration_us: now_playing
                            .and_then(|now| now.duration)
                            .and_then(|duration| i64::try_from(duration.as_micros()).ok()),
                        ..MprisMetadata::default()
                    };
                    if let Some(track_id) = track_id {
                        fetch_track = Some(track_id);
                    }
                } else if let Some(duration) = now_playing.and_then(|now| now.duration) {
                    shared.metadata.duration_us =
                        Some(i64::try_from(duration.as_micros()).unwrap_or(i64::MAX));
                }
                if track_id.is_none() {
                    // Sin pista no hay siguiente que anunciar; la próxima pista
                    // vuelve a leer la cola.
                    shared.queue_has_next = false;
                    shared.queue_checked_at = None;
                } else if fetch_track.is_some()
                    || shared
                        .queue_checked_at
                        .map_or(true, |at| at.elapsed() >= QUEUE_REFRESH_INTERVAL)
                {
                    shared.queue_checked_at = Some(std::time::Instant::now());
                    refresh_queue = true;
                }
            }
            if let Some(track_id) = fetch_track {
                spawn_metadata_fetch(app.clone(), track_id);
            }
            if refresh_queue {
                spawn_queue_refresh(app.clone());
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (app, status, position, now_playing);
        }
    }

    /// Publica shuffle/repeat persistidos. Lo llaman las acciones del backend
    /// (`player_control`) y el comando `playback_state_set_modes`.
    pub fn update_modes(&self, shuffle: bool, repeat: &str) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let mut shared = lock_shared(&self.shared);
            shared.shuffle = shuffle;
            shared.loop_status = LoopStatus::from_repeat(repeat);
            // `repeat all` cambia si hay siguiente: releer la cola en el
            // próximo tick.
            shared.queue_checked_at = None;
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (shuffle, repeat);
        }
    }

    /// Publica si la cola tiene siguiente (`CanGoNext`).
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn apply_queue_navigation(&self, has_next: bool) {
        lock_shared(&self.shared).queue_has_next = has_next;
    }

    /// Rellena los metadatos textuales de la pista actual si sigue vigente.
    /// Una consulta lenta de una pista ya sustituida no pisa la nueva.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn apply_track_metadata(
        &self,
        track_id: i64,
        metadata: &crate::commands::library::TrackMetadata,
    ) {
        let mut shared = lock_shared(&self.shared);
        if shared.metadata.track_id != Some(track_id) {
            return;
        }
        shared.metadata.title = Some(metadata.title.clone());
        shared.metadata.artist = metadata.artist_name.clone();
        shared.metadata.album = metadata.album_name.clone();
        shared.metadata.art_url = resolve_static_art_url(metadata);
        if shared.metadata.duration_us.is_none() {
            shared.metadata.duration_us = metadata
                .duration_ms
                .and_then(|ms| i64::try_from(ms).ok())
                .map(|ms| ms * 1_000);
        }
    }
}

/// Choose a static artwork URL for OS media controls (MPRIS on Linux, SMTC on Windows).
///
/// Desktop media widgets expect a static image and break or freeze on animated WebP.
/// Prefers `cover_art_url` when non-empty and not `.webp`, otherwise uses the resolved
/// static `hd_cover_path` (`cover.jpg` in `animated_in_static_out`, or the materialized
/// secondary static embedded picture in `both_embedded`, ADR-0032) as a `file://` URL.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn resolve_static_art_url(metadata: &crate::commands::library::TrackMetadata) -> Option<String> {
    if let Some(url) = metadata.cover_art_url.as_deref().map(str::trim) {
        if !url.is_empty() && !url.to_ascii_lowercase().ends_with(".webp") {
            return Some(url.to_string());
        }
    }
    if let Some(path) = metadata.hd_cover_path.as_deref().map(str::trim) {
        if !path.is_empty() && !path.to_ascii_lowercase().ends_with(".webp") {
            if let Ok(url) = reqwest::Url::from_file_path(path) {
                return Some(url.to_string());
            }
        }
    }
    None
}

/// `souvlaki` abre en Windows lo que sigue a `file://` como una ruta tal cual: sin
/// decodificar `%20` y con la barra previa a la unidad. Le damos la ruta nativa.
#[cfg(any(target_os = "windows", test))]
fn smtc_cover_url(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .filter(|parsed| parsed.scheme() == "file")
        .and_then(|parsed| parsed.to_file_path().ok())
        .map(|path| format!("file://{}", path.display()))
        .unwrap_or_else(|| url.to_string())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn spawn_queue_refresh<R: tauri::Runtime + 'static>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        let Some(db) = app
            .try_state::<crate::AppState>()
            .map(|state| state.db.clone())
        else {
            return;
        };
        match crate::commands::playback_queue::perform_get_playback_queue(&db).await {
            Ok(snapshot) => {
                if let Some(service) = app.try_state::<MprisService>() {
                    service.apply_queue_navigation(queue_has_next(&snapshot));
                }
            }
            Err(e) => tracing::debug!("mpris: cola no disponible para CanGoNext: {e}"),
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn spawn_metadata_fetch<R: tauri::Runtime + 'static>(app: AppHandle<R>, track_id: i64) {
    tauri::async_runtime::spawn(async move {
        let Some(db) = app
            .try_state::<crate::AppState>()
            .map(|state| state.db.clone())
        else {
            return;
        };
        match crate::commands::library::fetch_track_metadata(&db, track_id).await {
            Ok(metadata) => {
                if let Some(service) = app.try_state::<MprisService>() {
                    service.apply_track_metadata(track_id, &metadata);
                }
            }
            Err(e) => tracing::debug!(track_id, "mpris: metadatos no disponibles: {e}"),
        }
    });
}

impl Drop for MprisService {
    fn drop(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tauri::{AppHandle, Manager};
    use zbus::blocking::object_server::InterfaceRef;
    use zbus::blocking::Connection;
    use zbus::fdo::Properties;
    use zbus::interface;
    use zbus::names::InterfaceName;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

    use super::{lock_shared, MprisMetadata, Shared, Snapshot};
    use crate::services::player_control::{self, BackendAction, RepeatMode};

    const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
    const BUS_NAME: &str = "org.mpris.MediaPlayer2.syncify";
    const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";

    /// Sirve ambos objetos D-Bus y bombea `PropertiesChanged` hasta que se alce
    /// la bandera `stop` (al soltar el servicio, al cerrar la app).
    pub(super) fn serve(
        app: &AppHandle,
        shared: &Arc<Mutex<Shared>>,
        stop: &Arc<AtomicBool>,
    ) -> zbus::Result<()> {
        let connection = Connection::session()?;
        connection.request_name(BUS_NAME)?;
        let object_server = connection.object_server();
        object_server.at(MPRIS_PATH, MprisRoot { app: app.clone() })?;
        object_server.at(
            MPRIS_PATH,
            MprisPlayer {
                app: app.clone(),
                shared: Arc::clone(shared),
            },
        )?;
        let player = object_server.interface::<_, MprisPlayer>(MPRIS_PATH)?;

        let mut last = Snapshot::from(&*lock_shared(shared));
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            let current = Snapshot::from(&*lock_shared(shared));
            if current != last {
                emit_properties_changed(&player, &current);
                last = current;
            }
        }
        Ok(())
    }

    fn emit_properties_changed(player: &InterfaceRef<MprisPlayer>, snapshot: &Snapshot) {
        let Ok(interface_name) = InterfaceName::try_from(PLAYER_INTERFACE) else {
            tracing::warn!("mpris: nombre de interfaz inválido: {PLAYER_INTERFACE}");
            return;
        };
        let mut changed: HashMap<&str, Value<'_>> = HashMap::new();
        changed.insert("PlaybackStatus", Value::from(snapshot.playback.as_str()));
        changed.insert("Metadata", Value::from(metadata_dict(&snapshot.metadata)));
        changed.insert("LoopStatus", Value::from(snapshot.loop_status.as_str()));
        changed.insert("Shuffle", Value::from(snapshot.shuffle));
        let caps = snapshot.capabilities;
        changed.insert("CanPlay", Value::from(caps.can_play));
        changed.insert("CanPause", Value::from(caps.can_pause));
        changed.insert("CanGoNext", Value::from(caps.can_go_next));
        changed.insert("CanGoPrevious", Value::from(caps.can_go_previous));
        changed.insert("CanSeek", Value::from(caps.can_seek));
        let invalidated: Cow<'_, [&str]> = Cow::Owned(Vec::new());

        if let Err(err) = zbus::block_on(Properties::properties_changed(
            player.signal_emitter(),
            interface_name,
            changed,
            invalidated,
        )) {
            tracing::warn!("mpris: no se pudo emitir PropertiesChanged: {err}");
        }
    }

    /// Dict `a{sv}` con los metadatos en el vocabulario MPRIS.
    fn metadata_dict(meta: &MprisMetadata) -> HashMap<String, OwnedValue> {
        let mut dict: HashMap<String, OwnedValue> = HashMap::new();
        let path_str = track_path(meta.track_id);
        if let Ok(path) = ObjectPath::try_from(path_str.as_str()) {
            if let Ok(value) = OwnedValue::try_from(Value::from(path)) {
                dict.insert("mpris:trackid".to_string(), value);
            }
        }
        if let Some(length) = meta.duration_us {
            dict.insert("mpris:length".to_string(), OwnedValue::from(length));
        }
        if let Some(title) = &meta.title {
            if let Ok(value) = OwnedValue::try_from(Value::from(title.clone())) {
                dict.insert("xesam:title".to_string(), value);
            }
        }
        if let Some(artist) = &meta.artist {
            if let Ok(value) = OwnedValue::try_from(Value::from(vec![artist.clone()])) {
                dict.insert("xesam:artist".to_string(), value);
            }
        }
        if let Some(album) = &meta.album {
            if let Ok(value) = OwnedValue::try_from(Value::from(album.clone())) {
                dict.insert("xesam:album".to_string(), value);
            }
        }
        if let Some(art_url) = &meta.art_url {
            if let Ok(value) = OwnedValue::try_from(Value::from(art_url.clone())) {
                dict.insert("mpris:artUrl".to_string(), value);
            }
        }
        dict
    }

    /// `mpris:trackid` estable por pista (mismo formato en `SetPosition`).
    fn track_path(track_id: Option<i64>) -> String {
        format!("/org/syncify/track/{}", track_id.unwrap_or(0))
    }

    struct MprisRoot {
        app: AppHandle,
    }

    #[interface(name = "org.mpris.MediaPlayer2")]
    impl MprisRoot {
        /// Trae la ventana principal al frente.
        fn raise(&self) {
            if let Some(window) = self.app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }

        /// Cierra la aplicación (como el Quit de cualquier reproductor MPRIS).
        fn quit(&self) {
            self.app.exit(0);
        }

        #[zbus(property)]
        fn can_quit(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn can_raise(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn has_track_list(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn identity(&self) -> String {
            "Syncify".to_string()
        }

        #[zbus(property)]
        fn desktop_entry(&self) -> String {
            "syncify".to_string()
        }

        #[zbus(property)]
        fn supported_uri_schemes(&self) -> Vec<String> {
            Vec::new()
        }

        #[zbus(property)]
        fn supported_mime_types(&self) -> Vec<String> {
            vec![
                "audio/flac".to_string(),
                "audio/mpeg".to_string(),
                "audio/mp4".to_string(),
                "audio/ogg".to_string(),
                "audio/wav".to_string(),
            ]
        }
    }

    struct MprisPlayer {
        app: AppHandle,
        shared: Arc<Mutex<Shared>>,
    }

    #[interface(name = "org.mpris.MediaPlayer2.Player")]
    impl MprisPlayer {
        fn next(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::Next);
        }

        fn previous(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::Previous);
        }

        fn pause(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::Pause);
        }

        fn play_pause(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::PlayPause);
        }

        fn stop(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::Stop);
        }

        fn play(&self) {
            player_control::spawn_action(self.app.clone(), BackendAction::Play);
        }

        /// Offset relativo en microsegundos (puede ser negativo).
        fn seek(&self, offset: i64) {
            player_control::spawn_action(self.app.clone(), BackendAction::SeekByMicros(offset));
        }

        /// Posición absoluta; se ignora si el trackid no es el actual (spec MPRIS).
        fn set_position(&self, track_id: OwnedObjectPath, position: i64) {
            let is_current = {
                let shared = lock_shared(&self.shared);
                track_id.as_str() == track_path(shared.metadata.track_id)
            };
            if is_current {
                player_control::spawn_action(
                    self.app.clone(),
                    BackendAction::SetPositionMicros {
                        track_id: lock_shared(&self.shared).metadata.track_id.unwrap_or(0),
                        position_us: position,
                    },
                );
            }
        }

        fn open_uri(&self, _uri: String) {
            // Syncify no resuelve URIs externas: no-op deliberado.
        }

        #[zbus(property)]
        fn playback_status(&self) -> String {
            lock_shared(&self.shared).playback.as_str().to_string()
        }

        #[zbus(property)]
        fn loop_status(&self) -> String {
            lock_shared(&self.shared).loop_status.as_str().to_string()
        }

        #[zbus(property)]
        fn set_loop_status(&self, value: String) {
            if let Some(repeat) = RepeatMode::from_mpris_loop_status(&value) {
                player_control::spawn_set_repeat(self.app.clone(), repeat);
            }
        }

        #[zbus(property)]
        fn rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn shuffle(&self) -> bool {
            lock_shared(&self.shared).shuffle
        }

        #[zbus(property)]
        fn set_shuffle(&self, value: bool) {
            player_control::spawn_set_shuffle(self.app.clone(), value);
        }

        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            metadata_dict(&lock_shared(&self.shared).metadata)
        }

        /// Sin sync inverso de volumen por ahora: el panel no escribe el nuestro.
        #[zbus(property)]
        fn volume(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn position(&self) -> i64 {
            lock_shared(&self.shared).position_us
        }

        #[zbus(property)]
        fn minimum_rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn maximum_rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            lock_shared(&self.shared).capabilities().can_go_next
        }

        #[zbus(property)]
        fn can_go_previous(&self) -> bool {
            lock_shared(&self.shared).capabilities().can_go_previous
        }

        #[zbus(property)]
        fn can_play(&self) -> bool {
            lock_shared(&self.shared).capabilities().can_play
        }

        #[zbus(property)]
        fn can_pause(&self) -> bool {
            lock_shared(&self.shared).capabilities().can_pause
        }

        #[zbus(property)]
        fn can_seek(&self) -> bool {
            lock_shared(&self.shared).capabilities().can_seek
        }

        #[zbus(property)]
        fn can_control(&self) -> bool {
            true
        }
    }
}

/// Salto relativo por defecto (10 s) cuando SMTC emite FastForward/Rewind sin
/// duración explícita.
#[cfg(any(target_os = "windows", test))]
const DEFAULT_SEEK_STEP_US: i64 = 10_000_000;

/// Dirección de salto relativo independiente del crate de plataforma.
#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeekDir {
    Forward,
    Backward,
}

/// Evento normalizado de controles multimedia del SO para mapear a
/// `BackendAction` sin acoplar los tests unitarios a `souvlaki` en Linux.
#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    Seek(SeekDir),
    SeekBy(SeekDir, Duration),
    SetPosition(Duration),
}

#[cfg(any(target_os = "windows", test))]
fn map_media_command(
    command: MediaCommand,
    current_track_id: Option<i64>,
) -> Option<crate::services::player_control::BackendAction> {
    use crate::services::player_control::BackendAction;

    match command {
        MediaCommand::Play => Some(BackendAction::Play),
        MediaCommand::Pause => Some(BackendAction::Pause),
        MediaCommand::Toggle => Some(BackendAction::PlayPause),
        MediaCommand::Stop => Some(BackendAction::Stop),
        MediaCommand::Next => Some(BackendAction::Next),
        MediaCommand::Previous => Some(BackendAction::Previous),
        MediaCommand::Seek(SeekDir::Forward) => {
            Some(BackendAction::SeekByMicros(DEFAULT_SEEK_STEP_US))
        }
        MediaCommand::Seek(SeekDir::Backward) => {
            Some(BackendAction::SeekByMicros(-DEFAULT_SEEK_STEP_US))
        }
        MediaCommand::SeekBy(direction, duration) => {
            let offset_us = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
            let signed = match direction {
                SeekDir::Forward => offset_us,
                SeekDir::Backward => -offset_us,
            };
            Some(BackendAction::SeekByMicros(signed))
        }
        MediaCommand::SetPosition(position) => {
            let track_id = current_track_id?;
            let position_us = i64::try_from(position.as_micros()).unwrap_or(i64::MAX);
            Some(BackendAction::SetPositionMicros {
                track_id,
                position_us,
            })
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use souvlaki::{
        MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition,
        PlatformConfig, SeekDirection,
    };
    use tauri::{AppHandle, Manager};

    use super::{
        lock_shared, map_media_command, MediaCommand, MprisMetadata, PlaybackStatus, SeekDir,
        Shared, Snapshot,
    };
    use crate::services::player_control;

    fn to_media_command(event: MediaControlEvent) -> Option<MediaCommand> {
        match event {
            MediaControlEvent::Play => Some(MediaCommand::Play),
            MediaControlEvent::Pause => Some(MediaCommand::Pause),
            MediaControlEvent::Toggle => Some(MediaCommand::Toggle),
            MediaControlEvent::Stop => Some(MediaCommand::Stop),
            MediaControlEvent::Next => Some(MediaCommand::Next),
            MediaControlEvent::Previous => Some(MediaCommand::Previous),
            MediaControlEvent::Seek(SeekDirection::Forward) => {
                Some(MediaCommand::Seek(SeekDir::Forward))
            }
            MediaControlEvent::Seek(SeekDirection::Backward) => {
                Some(MediaCommand::Seek(SeekDir::Backward))
            }
            MediaControlEvent::SeekBy(SeekDirection::Forward, duration) => {
                Some(MediaCommand::SeekBy(SeekDir::Forward, duration))
            }
            MediaControlEvent::SeekBy(SeekDirection::Backward, duration) => {
                Some(MediaCommand::SeekBy(SeekDir::Backward, duration))
            }
            MediaControlEvent::SetPosition(MediaPosition(duration)) => {
                Some(MediaCommand::SetPosition(duration))
            }
            _ => None,
        }
    }

    fn to_media_playback(status: PlaybackStatus, position_us: i64) -> MediaPlayback {
        let progress = Some(MediaPosition(Duration::from_micros(
            position_us.max(0) as u64
        )));
        match status {
            PlaybackStatus::Stopped => MediaPlayback::Stopped,
            PlaybackStatus::Playing => MediaPlayback::Playing { progress },
            PlaybackStatus::Paused => MediaPlayback::Paused { progress },
        }
    }

    fn push_metadata(controls: &mut MediaControls, meta: &MprisMetadata) {
        let duration = meta
            .duration_us
            .and_then(|us| u64::try_from(us).ok())
            .map(Duration::from_micros);
        let cover_url = meta.art_url.as_deref().map(super::smtc_cover_url);
        // `souvlaki` en Windows solo sobrescribe title/artist/album cuando son
        // `Some(...)`. Pasar `Some("")` limpia los metadatos de la pista anterior
        // antes de que `spawn_metadata_fetch` termine.
        let payload = MediaMetadata {
            title: Some(meta.title.as_deref().unwrap_or("")),
            artist: Some(meta.artist.as_deref().unwrap_or("")),
            album: Some(meta.album.as_deref().unwrap_or("")),
            cover_url: cover_url.as_deref(),
            duration,
        };
        if let Err(err) = controls.set_metadata(payload) {
            if meta.art_url.is_some() {
                tracing::debug!(
                    "smtc: fallo set_metadata con carátula ({err}); reintentando sin carátula"
                );
                let fallback = MediaMetadata {
                    title: Some(meta.title.as_deref().unwrap_or("")),
                    artist: Some(meta.artist.as_deref().unwrap_or("")),
                    album: Some(meta.album.as_deref().unwrap_or("")),
                    cover_url: None,
                    duration,
                };
                if let Err(fallback_err) = controls.set_metadata(fallback) {
                    tracing::warn!("smtc: no se pudieron actualizar los metadatos: {fallback_err}");
                }
            } else {
                tracing::warn!("smtc: no se pudieron actualizar los metadatos: {err}");
            }
        }
    }

    /// Inicializa Windows SMTC sobre la ventana principal `"main"` y sincroniza
    /// estado, posición y metadatos hasta que se alce `stop`.
    pub(super) fn serve(
        app: &AppHandle,
        shared: &Arc<Mutex<Shared>>,
        stop: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "ventana principal 'main' no disponible".to_string())?;
        let hwnd = window
            .hwnd()
            .map_err(|err| format!("no se pudo obtener el HWND de la ventana principal: {err}"))?;
        let config = PlatformConfig {
            display_name: "Syncify",
            dbus_name: "syncify",
            hwnd: Some(hwnd.0 as *mut c_void),
        };
        let mut controls =
            MediaControls::new(config).map_err(|err| format!("MediaControls::new falló: {err}"))?;

        let app_cb = app.clone();
        let shared_cb = Arc::clone(shared);
        controls
            .attach(move |event| {
                let Some(command) = to_media_command(event) else {
                    return;
                };
                let current_track_id = lock_shared(&shared_cb).metadata.track_id;
                if let Some(action) = map_media_command(command, current_track_id) {
                    player_control::spawn_action(app_cb.clone(), action);
                }
            })
            .map_err(|err| format!("MediaControls::attach falló: {err}"))?;

        let (mut last_snapshot, mut last_position_us) = {
            let guard = lock_shared(shared);
            (Snapshot::from(&*guard), guard.position_us)
        };
        push_metadata(&mut controls, &last_snapshot.metadata);
        if let Err(err) =
            controls.set_playback(to_media_playback(last_snapshot.playback, last_position_us))
        {
            tracing::warn!("smtc: no se pudo inicializar el estado de reproducción: {err}");
        }

        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            let (current_snapshot, current_position_us) = {
                let guard = lock_shared(shared);
                (Snapshot::from(&*guard), guard.position_us)
            };
            if current_snapshot.metadata != last_snapshot.metadata {
                push_metadata(&mut controls, &current_snapshot.metadata);
            }
            let playback_changed = current_snapshot.playback != last_snapshot.playback;
            let position_changed = current_snapshot.playback != PlaybackStatus::Stopped
                && current_position_us != last_position_us;
            if playback_changed || position_changed {
                if let Err(err) = controls.set_playback(to_media_playback(
                    current_snapshot.playback,
                    current_position_us,
                )) {
                    tracing::warn!("smtc: no se pudo actualizar el estado de reproducción: {err}");
                }
            }
            if current_snapshot != last_snapshot {
                last_snapshot = current_snapshot;
            }
            last_position_us = current_position_us;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "mpris_tests.rs"]
mod tests;
