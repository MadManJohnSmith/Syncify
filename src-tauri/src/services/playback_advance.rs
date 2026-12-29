//! Avance automático de cola en el backend (#132, P01 — parte de #130).
//!
//! Antes de P01, `player:ended` sólo notificaba a la webview y era la UI quien
//! decidía la siguiente pista (y, cerrada a bandeja o estancada, nadie
//! avanzaba). Ahora el backend decide: cuando el ticker reporta el final
//! natural de una pista, `spawn_auto_advance` consulta el agregado persistido
//! (migración 0109), resuelve la siguiente entrada según los modos —
//! pendientes primero; `repeat one` repite la actual; `repeat all` reconstruye
//! el ciclo desde el historial; el orden de shuffle es el que el backend
//! tiene persistido —, ejecuta la transición del agregado con los mismos
//! `perform_*` que la UI y carga la pista en el motor.
//!
//! La UI sigue siendo una vista: recibe el evento `player:advanced` con la
//! generación (`seq`) nueva y sincroniza su proyección. Los modos y la
//! decisión viven aquí; la UI no cronometra ni avanza.
//!
//! Carrera con la UI: una acción del usuario (`next`, play de otra pista) crea
//! su propia carga con `seq` mayor. El guard de generación comprueba, antes de
//! tocar nada, que el motor sigue en la carga que terminó (`ended_seq`): si la
//! UI ya cargó otra pista, el avance automático se retira. La ventana entre
//! ese guard y `open` es el único hueco residual y es la misma que el resto de
//! transiciones del player ya tolera.

use std::collections::HashMap;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::playback_queue::{
    perform_get_playback_queue, perform_rebuild_cycle, perform_set_current_entry,
    perform_set_position, PlaybackQueueEntryDto, PlaybackQueueSnapshot,
};
use crate::services::playback_session::{
    is_replaced_load, lock_core, GaplessAdvanced, PlayerState,
};
use crate::services::stream_cache::StreamCacheState;
use crate::services::streaming::StreamTarget;

/// Payload de `player:advanced`: la carga que el backend abrió al avanzar.
/// `seq` identifica la generación para el filtro de eventos obsoletos de la
/// UI (mismo contrato que `player_load_track`).
#[derive(Debug, Clone, Serialize)]
pub struct PlayerAdvancedPayload {
    pub seq: u64,
    /// `0` mientras la entrada actual sigue siendo efímera.
    pub track_id: i64,
    pub service_id: Option<i64>,
    pub service_track_id: Option<String>,
    pub entry_id: String,
    /// Presente sólo cuando el avance lo pidió `previous`: la pista que sonaba
    /// vuelve al FRENTE de los pendientes (no al historial) y la entrada
    /// avanzada (la última del historial) pasa a ser la actual. La UI usa este
    /// dato para proyectar el estado sin adivinar (#133, P02).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_entry_id: Option<String>,
    /// Presente sólo cuando `repeat all` reconstruyó el ciclo: los pendientes
    /// nuevos en el orden del agregado (sin la cabeza, que ya suena). Sin él
    /// la UI no ve el ciclo y «a continuación» queda vacío (#644).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_entry_ids: Option<Vec<String>>,
}

impl PlayerAdvancedPayload {
    /// Anuncio inmediato de un relevo gapless (#821): el audio de la siguiente
    /// ya suena, así que la UI no debe esperar a la transición del agregado
    /// (un escritor de SQLite ocupado la retrasa segundos). Solo para la
    /// cabeza de los pendientes: `previous` y `repeat all` llevan datos que
    /// únicamente la transición conoce y siguen el camino completo.
    pub(crate) fn from_gapless_relay(advanced: &GaplessAdvanced) -> Option<Self> {
        if !advanced.announce_early {
            return None;
        }
        let (track_id, service_id, service_track_id) = match &advanced.target {
            StreamTarget::Library(track_id) => (*track_id, None, None),
            StreamTarget::Provider(item) => (
                0,
                Some(item.service_id),
                Some(item.service_track_id.clone()),
            ),
        };
        Some(Self {
            seq: advanced.seq,
            track_id,
            service_id,
            service_track_id,
            entry_id: advanced.entry_id.clone(),
            previous_entry_id: None,
            pending_entry_ids: None,
        })
    }

    /// `true` si `self` no aporta nada sobre un anuncio ya emitido: misma
    /// generación y entrada, sin datos extra de la transición.
    fn repeats(&self, announced: &Self) -> bool {
        self.seq == announced.seq
            && self.entry_id == announced.entry_id
            && self.previous_entry_id.is_none()
            && self.pending_entry_ids.is_none()
    }
}

/// Qué hacer cuando una pista llega a su final natural. Decisión PURA sobre la
/// instantánea del agregado: testeable sin motor ni red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvanceDecision {
    /// Hay pendientes: consumir la cabeza (en cualquier modo de repeat; la
    /// cabeza ya lleva el orden que el backend tiene persistido, incluida la
    /// permutación de shuffle).
    PlayHead { entry_id: String, track_id: i64 },
    /// Sin pendientes y `repeat one`: repetir la pista actual (nueva sesión de
    /// escucha, posición a 0; no duplica el historial).
    ReplayCurrent { entry_id: String, track_id: i64 },
    /// Sin pendientes y `repeat all`: reconstruir el ciclo (historial en orden
    /// de reproducción + pista actual, conservando la última ocurrencia por
    /// entrada) y consumir su cabeza. Con shuffle, la permutación se resuelve
    /// aquí, en el backend.
    RebuildCycle {
        order: Vec<String>,
        head_entry_id: String,
        head_track_id: i64,
    },
    /// Nada que hacer: sin pendientes y repeat `off` (o sin nada que repetir).
    Stop,
}

/// Orden del ciclo de `repeat all`: historial en orden de reproducción +
/// pista actual, conservando la ÚLTIMA ocurrencia por entrada (recorrer un
/// ciclo completo reproduce cada entrada una vez) y permutándolo si shuffle
/// está activo. `None` si no hay nada que repetir.
fn rebuild_cycle_decision(snapshot: &PlaybackQueueSnapshot) -> Option<AdvanceDecision> {
    let mut cycle: Vec<&PlaybackQueueEntryDto> = snapshot.history.iter().collect();
    if let Some(current) = snapshot.current.as_ref() {
        cycle.push(current);
    }
    if cycle.is_empty() {
        return None;
    }
    let mut last_index: HashMap<&str, usize> = HashMap::new();
    for (i, entry) in cycle.iter().enumerate() {
        last_index.insert(entry.entry_id.as_str(), i);
    }
    let mut order: Vec<String> = cycle
        .iter()
        .enumerate()
        .filter(|(i, entry)| last_index.get(entry.entry_id.as_str()) == Some(i))
        .map(|(_, entry)| entry.entry_id.clone())
        .collect();
    if snapshot.shuffle {
        use rand::seq::SliceRandom;
        order.shuffle(&mut rand::thread_rng());
    }
    let head_entry_id = order[0].clone();
    let head_track_id = cycle
        .iter()
        .find(|entry| entry.entry_id == head_entry_id)
        .map(|entry| entry.track_id)
        .unwrap_or_default();
    Some(AdvanceDecision::RebuildCycle {
        order,
        head_entry_id,
        head_track_id,
    })
}

/// Resuelve la siguiente entrada tras un fin natural: `repeat one` repite la
/// actual aunque haya pendientes (PL-20: antes la cabeza de la cola ganaba y
/// el modo no hacía nada con un álbum sonando); si no, los pendientes mandan;
/// `all` reconstruye el ciclo deduplicado por identidad de entrada. El Next
/// manual (`decide_manual_next`) sigue saltando a la cabeza. El precargado
/// gapless usa esta misma decisión, así que con `one` prepara la actual.
pub fn decide_auto_advance(snapshot: &PlaybackQueueSnapshot) -> AdvanceDecision {
    if snapshot.repeat == "one" {
        if let Some(current) = snapshot.current.as_ref() {
            return AdvanceDecision::ReplayCurrent {
                entry_id: current.entry_id.clone(),
                track_id: current.track_id,
            };
        }
    }
    if let Some(head) = snapshot.pending.first() {
        return AdvanceDecision::PlayHead {
            entry_id: head.entry_id.clone(),
            track_id: head.track_id,
        };
    }
    match snapshot.repeat.as_str() {
        "one" => snapshot
            .current
            .as_ref()
            .map(|c| AdvanceDecision::ReplayCurrent {
                entry_id: c.entry_id.clone(),
                track_id: c.track_id,
            })
            .unwrap_or(AdvanceDecision::Stop),
        "all" => rebuild_cycle_decision(snapshot).unwrap_or(AdvanceDecision::Stop),
        _ => AdvanceDecision::Stop,
    }
}

/// Decisión de un `next` MANUAL (MPRIS, bandeja, teclado): consume la cabeza
/// de los pendientes; si la cola se agotó, sólo `repeat all` reconstruye el
/// ciclo. A diferencia del fin natural, `repeat one` NO repite la actual: un
/// next manual con la cola vacía es un no-op (misma regla que la UI).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn decide_manual_next(snapshot: &PlaybackQueueSnapshot) -> AdvanceDecision {
    if let Some(head) = snapshot.pending.first() {
        return AdvanceDecision::PlayHead {
            entry_id: head.entry_id.clone(),
            track_id: head.track_id,
        };
    }
    if snapshot.repeat == "all" {
        return rebuild_cycle_decision(snapshot).unwrap_or(AdvanceDecision::Stop);
    }
    AdvanceDecision::Stop
}

/// Transición decidida y ya aplicada al agregado persistido.
struct DecidedAdvance {
    entry_id: String,
    track_id: i64,
    service_id: Option<i64>,
    service_track_id: Option<String>,
    previous_entry_id: Option<String>,
    pending_entry_ids: Option<Vec<String>>,
}

impl DecidedAdvance {
    fn from_entry(entry: PlaybackQueueEntryDto, previous_entry_id: Option<String>) -> Self {
        Self {
            entry_id: entry.entry_id,
            track_id: entry.track_id,
            service_id: entry.service_id,
            service_track_id: entry.service_track_id,
            previous_entry_id,
            pending_entry_ids: None,
        }
    }
}

/// Aplica una decisión al agregado con los `perform_*` reales. `previous` sólo
/// viaja en la decisión de retroceso manual (la pista que sonaba vuelve a los
/// pendientes); el resto de avances lo dejan vacío.
async fn apply_decision(
    db: &crate::DbPool,
    decision: AdvanceDecision,
    previous_entry_id: Option<String>,
) -> Result<Option<DecidedAdvance>, String> {
    match decision {
        AdvanceDecision::Stop => Ok(None),
        AdvanceDecision::PlayHead { entry_id, .. } => {
            let entry = perform_set_current_entry(db, &entry_id).await?;
            Ok(Some(DecidedAdvance::from_entry(entry, previous_entry_id)))
        }
        AdvanceDecision::ReplayCurrent { entry_id, .. } => {
            perform_set_position(db, 0.0).await?;
            let entry =
                crate::commands::playback_queue::perform_get_queue_entry(db, &entry_id).await?;
            Ok(Some(DecidedAdvance::from_entry(entry, previous_entry_id)))
        }
        AdvanceDecision::RebuildCycle {
            order,
            head_entry_id,
            ..
        } => {
            perform_rebuild_cycle(db, &order).await?;
            let entry = perform_set_current_entry(db, &head_entry_id).await?;
            // La UI no ve el ciclo reconstruido: viaja en el evento (#644).
            let pending = perform_get_playback_queue(db)
                .await?
                .pending
                .into_iter()
                .map(|entry| entry.entry_id)
                .collect();
            Ok(Some(DecidedAdvance {
                pending_entry_ids: Some(pending),
                ..DecidedAdvance::from_entry(entry, previous_entry_id)
            }))
        }
    }
}

/// Carga en el motor la entrada decidida con el volumen persistido y devuelve
/// el payload de `player:advanced` (el mismo contrato que P01).
async fn open_decided<R: tauri::Runtime>(
    app: &AppHandle<R>,
    snapshot: &PlaybackQueueSnapshot,
    decided: DecidedAdvance,
) -> Result<PlayerAdvancedPayload, String> {
    let db = app.state::<crate::AppState>().db.clone();
    let state = app.state::<PlayerState>();
    let volume = if snapshot.muted { 0.0 } else { snapshot.volume };
    let cache = app.state::<StreamCacheState>();
    let result = if decided.track_id > 0 {
        state
            .open(app, &cache, &db, decided.track_id, true, volume)
            .await?
    } else {
        let service_id = decided
            .service_id
            .ok_or_else(|| "la entrada efímera no tiene service_id".to_string())?;
        let service_track_id = decided
            .service_track_id
            .clone()
            .ok_or_else(|| "la entrada efímera no tiene service_track_id".to_string())?;
        state
            .open_provider_item(
                app,
                &cache,
                &db,
                crate::services::streaming::ProviderStreamItem {
                    entry_id: decided.entry_id.clone(),
                    service_id,
                    service_track_id,
                },
                true,
                volume,
            )
            .await?
    };
    // #136: el avance normal también deja preparada la siguiente entrada; si
    // no hay fichero todavía, el evento honesto lo dirá y el fin de pista
    // volverá a decidir con la cola real.
    crate::services::playback_session::spawn_gapless_prefetch(app.clone(), result.seq);
    Ok(PlayerAdvancedPayload {
        seq: result.seq,
        track_id: decided.track_id,
        service_id: decided.service_id,
        service_track_id: decided.service_track_id,
        entry_id: decided.entry_id,
        previous_entry_id: decided.previous_entry_id,
        pending_entry_ids: decided.pending_entry_ids,
    })
}

/// Ejecuta el avance automático tras un fin natural: guard de generación,
/// decisión pura sobre la instantánea real y transición completa.
/// Devuelve `None` si no hay nada que hacer (o la generación fue superada).
pub async fn run_auto_advance<R: tauri::Runtime>(
    app: &AppHandle<R>,
    ended_seq: u64,
) -> Result<Option<PlayerAdvancedPayload>, String> {
    let state = app.state::<PlayerState>();
    {
        let core = lock_core(&state)?;
        if core.seq != ended_seq {
            return Ok(None);
        }
    }
    let db = app.state::<crate::AppState>().db.clone();
    let snapshot = perform_get_playback_queue(&db).await?;
    let Some(decided) = apply_decision(&db, decide_auto_advance(&snapshot), None).await? else {
        return Ok(None);
    };
    open_decided(app, &snapshot, decided).await.map(Some)
}

/// `next` manual desde el backend (#133): la cola manda; repeat one no repite
/// y repeat all reconstruye el ciclo cuando no quedan pendientes. La UI, MPRIS
/// y la bandeja comparten esta transición.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub async fn run_manual_next<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> Result<Option<PlayerAdvancedPayload>, String> {
    let db = app.state::<crate::AppState>().db.clone();
    let snapshot = perform_get_playback_queue(&db).await?;
    let Some(decided) = apply_decision(&db, decide_manual_next(&snapshot), None).await? else {
        return Ok(None);
    };
    open_decided(app, &snapshot, decided).await.map(Some)
}

/// `previous` manual desde el backend (#133): con más de 3 s reproducidos
/// reinicia la pista actual; si no, recupera la última entrada del historial y
/// devuelve la pista que sonaba al frente de los pendientes.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub async fn run_manual_previous<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> Result<Option<PlayerAdvancedPayload>, String> {
    let state = app.state::<PlayerState>();
    if !state.is_loaded() {
        return Ok(None);
    }
    let db = app.state::<crate::AppState>().db.clone();
    let position = state
        .position()
        .map(|position| position.as_secs_f64())
        .unwrap_or(0.0);
    if position > PREVIOUS_RESTART_SECS {
        let cache = app.state::<StreamCacheState>();
        state.seek(app, &cache, 0.0)?;
        perform_set_position(&db, 0.0).await?;
        return Ok(None);
    }
    let snapshot = perform_get_playback_queue(&db).await?;
    let Some(current) = snapshot.current.clone() else {
        return Ok(None);
    };
    let Some(previous) = snapshot.history.last().cloned() else {
        let cache = app.state::<StreamCacheState>();
        state.seek(app, &cache, 0.0)?;
        perform_set_position(&db, 0.0).await?;
        return Ok(None);
    };
    let previous =
        crate::commands::playback_queue::perform_return_to_pending_and_set_current_entry(
            &db,
            &previous.entry_id,
        )
        .await?;
    let decided = DecidedAdvance {
        entry_id: previous.entry_id,
        track_id: previous.track_id,
        service_id: previous.service_id,
        service_track_id: previous.service_track_id,
        previous_entry_id: Some(current.entry_id),
        pending_entry_ids: None,
    };
    open_decided(app, &snapshot, decided).await.map(Some)
}

/// Segundos a partir de los cuales `previous` reinicia la pista en vez de
/// saltar al historial (paridad con la UI desde la fase 1).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub const PREVIOUS_RESTART_SECS: f64 = 3.0;

/// Aplica la transición de cola de un relevo YA encadenado en el motor
/// (#136): el audio de la siguiente entrada ya suena, así que no se vuelve a
/// cargar. Si la cola cambió desde el prefetch, manda la cola y se carga la
/// entrada decidida (con corte, pero correcta).
pub async fn run_gapless_advance<R: tauri::Runtime>(
    app: &AppHandle<R>,
    seq: u64,
    entry_id: &str,
) -> Result<Option<PlayerAdvancedPayload>, String> {
    let db = app.state::<crate::AppState>().db.clone();
    let snapshot = perform_get_playback_queue(&db).await?;
    let Some(decided) = apply_decision(&db, decide_auto_advance(&snapshot), None).await? else {
        // La cola ya no manda reproducir: parar en vez de dejar sonando una
        // entrada que dejó de ser la actual.
        let state = app.state::<PlayerState>();
        let cache = app.state::<StreamCacheState>();
        state.stop(&cache)?;
        return Ok(None);
    };
    if decided.entry_id != entry_id {
        return open_decided(app, &snapshot, decided).await.map(Some);
    }
    // El audio ya lleva unos milisegundos de la pista nueva: la posición
    // persistida debe reflejarlo, no un 0 que la UI pintaría como reinicio.
    if let Some(position) = app.state::<PlayerState>().position() {
        perform_set_position(&db, position.as_secs_f64()).await?;
    }
    crate::services::playback_session::spawn_gapless_prefetch(app.clone(), seq);
    Ok(Some(PlayerAdvancedPayload {
        seq,
        track_id: decided.track_id,
        service_id: decided.service_id,
        service_track_id: decided.service_track_id,
        entry_id: decided.entry_id,
        previous_entry_id: None,
        pending_entry_ids: decided.pending_entry_ids,
    }))
}

/// Payload de `player:advance-failed` (#492): el avance automático no pudo
/// abrir la siguiente entrada y la reproducción quedó parada. `seq` es la
/// generación de la pista que terminó; `error` es el mensaje saneado.
#[derive(Debug, Clone, Serialize)]
pub struct PlayerAdvanceFailedPayload {
    pub seq: u64,
    pub error: String,
}

/// Avisa a la UI de un avance fallido: antes solo quedaba en el log y la UI
/// seguía en «cargando» sin saber que la cola se había detenido.
fn emit_advance_failed<R: tauri::Runtime>(app: &AppHandle<R>, seq: u64, error: &str) {
    let payload = PlayerAdvanceFailedPayload {
        seq,
        error: error.to_string(),
    };
    if let Err(e) = app.emit("player:advance-failed", &payload) {
        tracing::warn!("no se pudo emitir player:advance-failed: {e}");
    }
}

/// Payload de `player:queue-ended` (#799): la pista terminó y la cola no
/// tiene nada más que reproducir (repeat off sin pendientes). `seq` es la
/// generación de la pista que terminó.
#[derive(Debug, Clone, Serialize)]
pub struct PlayerQueueEndedPayload {
    pub seq: u64,
}

/// Avisa a la UI del fin de cola: sin este evento, `player:ended` no distingue
/// «el backend va a avanzar» de «ya no hay nada más» y el mini reproductor no
/// puede dejar de mostrar la pista como en curso.
fn emit_queue_ended<R: tauri::Runtime>(app: &AppHandle<R>, seq: u64) {
    let payload = PlayerQueueEndedPayload { seq };
    if let Err(e) = app.emit("player:queue-ended", &payload) {
        tracing::warn!("no se pudo emitir player:queue-ended: {e}");
    }
}

/// `true` si `seq` sigue siendo la generación cargada en el motor: un avance
/// retirado por una carga más nueva no es un fin de cola.
fn is_current_generation<R: tauri::Runtime>(app: &AppHandle<R>, seq: u64) -> bool {
    lock_core(&app.state::<PlayerState>())
        .map(|core| core.seq == seq)
        .unwrap_or(false)
}

/// Relevo gapless lanzado por el ticker cuando el motor ya cambió de pista.
pub fn spawn_gapless_advance<R: tauri::Runtime + 'static>(
    app: AppHandle<R>,
    advanced: GaplessAdvanced,
) {
    tauri::async_runtime::spawn(async move {
        // #821: el audio ya cambió; la UI se entera ahora y no tras la
        // transición del agregado, que espera al escritor de SQLite.
        let announced = PlayerAdvancedPayload::from_gapless_relay(&advanced);
        if let Some(payload) = &announced {
            let _ = app.emit("player:advanced", payload);
        }
        match run_gapless_advance(&app, advanced.seq, &advanced.entry_id).await {
            Ok(Some(payload)) => {
                if !announced
                    .as_ref()
                    .is_some_and(|early| payload.repeats(early))
                {
                    let _ = app.emit("player:advanced", &payload);
                }
            }
            // La cola ya no manda reproducir y el motor se paró: fin de cola.
            Ok(None) => emit_queue_ended(&app, advanced.seq),
            Err(e) => {
                tracing::warn!("avance gapless de cola falló tras el relevo del motor: {e}");
                // Con el relevo ya anunciado el audio sigue sonando: un
                // «avance fallido» pararía la UI en una pista que suena.
                if announced.is_none() {
                    emit_advance_failed(&app, advanced.seq, &e);
                }
            }
        }
    });
}

/// Avance automático lanzado por el ticker cuando `player:ended` se emite.
/// Jamás escala: un fallo (sin fuente, red caída, BD ocupada) deja la
/// reproducción parada, el fallo en el log y `player:advance-failed` para la
/// UI (#492); la cola no se corrompe porque
/// cada transición del agregado es transaccional y previa a la carga.
pub fn spawn_auto_advance<R: tauri::Runtime + 'static>(app: AppHandle<R>, ended_seq: u64) {
    tauri::async_runtime::spawn(async move {
        match run_auto_advance(&app, ended_seq).await {
            Ok(Some(payload)) => {
                let _ = app.emit("player:advanced", &payload);
            }
            Ok(None) => {
                // `None` también significa «generación superada»: solo es fin
                // de cola si la pista que terminó sigue siendo la cargada.
                if is_current_generation(&app, ended_seq) {
                    emit_queue_ended(&app, ended_seq);
                }
            }
            Err(e) => {
                tracing::warn!("avance automático de cola falló tras el fin de pista: {e}");
                // Una carga más reciente (el usuario saltó de pista) ya manda:
                // que el avance retirado pierda no es un fallo de reproducción.
                if !is_replaced_load(&e) {
                    emit_advance_failed(&app, ended_seq, &e);
                }
            }
        }
    });
}

#[cfg(test)]
#[path = "playback_advance_tests.rs"]
mod tests;
