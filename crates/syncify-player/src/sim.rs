//! Backend de salida simulado para caracterizar el motor sin dispositivo de
//! audio (la promesa de ADR-0011: «los tests del motor usan audio sintético»).
//!
//! El reloj es virtual: la posición solo avanza cuando el test llama
//! [`VirtualClock::advance`], de modo que los tests no duermen ni dependen de
//! temporización real. El backend replica la semántica observable del `Player`
//! de rodio que usa la producción:
//!
//! - pausar congela la posición; la velocidad multiplica el avance;
//! - el seek satura en el final de la pista (y es un no-op `Ok` sin fuente);
//! - llegar al final «vacía la cola» (`empty`) sin descargar la pista, que es
//!   como el motor distingue el fin natural (`track_ended`) del `stop()`;
//! - la posición se congela en la duración al llegar al final;
//! - `append` añade la fuente DETRÁS de la actual, como el `Player` de rodio:
//!   con dos fuentes encoladas la primera termina y la segunda empieza en el
//!   mismo reloj, sin hueco. [`SimHandle::queued`] expone cuántas quedan.
//!
//! No decodifica en streaming ni produce audio: la fuente entregada por el
//! motor se conserva solo para leer su duración declarada en cada paso, que
//! puede cambiar si el motor arma un corte de crossfade (#137) después de
//! encolarla.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

use crate::{EngineSource, PlaybackBackend};

/// Reloj virtual compartido entre el backend simulado y el test.
///
/// Clonar comparte la misma hora; el test avanza el tiempo y el backend lo
/// consulta en cada operación.
#[derive(Clone, Default)]
pub struct VirtualClock(Arc<Mutex<f64>>);

impl VirtualClock {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(0.0)))
    }

    /// Avanza el tiempo virtual.
    pub fn advance(&self, delta: Duration) {
        if let Ok(mut now) = self.0.lock() {
            *now += delta.as_secs_f64();
        }
    }

    fn now(&self) -> f64 {
        self.0.lock().map(|now| *now).unwrap_or(0.0)
    }
}

/// Estado del backend simulado.
struct SimState {
    /// Fuentes encoladas en orden de reproducción (la primera es la actual).
    /// Una duración desconocida nunca termina en el reloj virtual.
    queue: VecDeque<EngineSource>,
    /// Posición latcheada dentro de la fuente actual (ya con la velocidad).
    pos_secs: f64,
    /// Hora virtual en la que empezó el tramo en reproducción actual.
    anchor_secs: f64,
    paused: bool,
    speed: f32,
    /// Registro de operaciones de transporte, para congelar la coreografía del
    /// motor en los tests (`log()`).
    log: Vec<String>,
}

/// Duración declarada de una fuente encolada, en segundos.
fn declared_secs(source: &EngineSource) -> Option<f64> {
    Source::total_duration(source).map(|d| d.as_secs_f64())
}

impl SimState {
    fn front_duration(&self) -> Option<Option<f64>> {
        self.queue.front().map(declared_secs)
    }

    /// Consume las fuentes que ya llegaron a su final (incluido el caso de un
    /// seek exacto al final) y deja la posición del último en su duración.
    fn prune_finished(&mut self) {
        while let Some(Some(duration)) = self.front_duration() {
            if self.pos_secs < duration {
                break;
            }
            self.queue.pop_front();
            if self.queue.is_empty() {
                self.pos_secs = duration;
                break;
            }
            self.pos_secs = 0.0;
        }
    }

    /// Incorpora el avance virtual pendiente a la posición latcheada. Si la
    /// pista actual termina y hay otra encolada, la consume y sigue contando
    /// el resto del intervalo en la siguiente (encadenado sin silencio).
    fn fold(&mut self, now: f64) {
        self.prune_finished();
        if !self.paused && !self.queue.is_empty() {
            let mut delta = ((now - self.anchor_secs) * self.speed as f64).max(0.0);
            while delta > 0.0 {
                let Some(head) = self.front_duration() else {
                    break;
                };
                let Some(duration) = head else {
                    self.pos_secs += delta;
                    break;
                };
                let remaining = (duration - self.pos_secs).max(0.0);
                if delta < remaining {
                    self.pos_secs += delta;
                    delta = 0.0;
                } else {
                    delta -= remaining;
                    self.queue.pop_front();
                    if self.queue.is_empty() {
                        // Como el `Player` real: la última fuente deja la
                        // posición congelada en su duración.
                        self.pos_secs = duration;
                        break;
                    } else {
                        self.pos_secs = 0.0;
                    }
                }
            }
        }
        self.anchor_secs = now;
    }
}

/// Backend de salida simulado (pruebas y tooling; la producción usa rodio).
pub struct SimulatedBackend {
    clock: VirtualClock,
    state: Arc<Mutex<SimState>>,
}

impl SimulatedBackend {
    pub fn new(clock: VirtualClock) -> Self {
        Self {
            clock,
            state: Arc::new(Mutex::new(SimState {
                queue: VecDeque::new(),
                pos_secs: 0.0,
                anchor_secs: 0.0,
                paused: false,
                speed: 1.0,
                log: Vec::new(),
            })),
        }
    }

    /// Asa compartido sobre el estado del backend: se toma ANTES de mover el
    /// backend dentro del motor y permite al test leer el registro de
    /// operaciones y la velocidad aplicada.
    pub fn handle(&self) -> SimHandle {
        SimHandle {
            state: Arc::clone(&self.state),
        }
    }
}

/// Vista de solo lectura sobre el backend simulado, válida después de moverlo
/// al motor (`PlayerEngine::with_backend`).
#[derive(Clone)]
pub struct SimHandle {
    state: Arc<Mutex<SimState>>,
}

impl SimHandle {
    /// Operaciones de transporte registradas hasta ahora (sin los sondeos de
    /// estado `get_pos`/`empty`, que son lecturas).
    pub fn log(&self) -> Vec<String> {
        self.state
            .lock()
            .map(|state| state.log.clone())
            .unwrap_or_default()
    }

    /// Última velocidad aplicada al backend.
    pub fn speed(&self) -> f32 {
        self.state.lock().map(|state| state.speed).unwrap_or(1.0)
    }

    /// Fuentes que siguen encoladas (la actual incluida), como `Player::len`.
    pub fn queued(&self) -> usize {
        let Ok(mut state) = self.state.lock() else {
            return 0;
        };
        state.prune_finished();
        state.queue.len()
    }
}

impl PlaybackBackend for SimulatedBackend {
    fn append(&self, source: EngineSource) {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            // Solo resetear la posición si la cola estaba vacía: encadenar la
            // siguiente NO debe rebobinar la pista que está sonando.
            let was_empty = state.queue.is_empty();
            state.queue.push_back(source);
            if was_empty {
                state.pos_secs = 0.0;
            }
            state.log.push("append".to_string());
        }
    }

    fn play(&self) {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            state.paused = false;
            state.log.push("play".to_string());
        }
    }

    fn pause(&self) {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            state.paused = true;
            state.log.push("pause".to_string());
        }
    }

    fn is_paused(&self) -> bool {
        self.state.lock().map(|state| state.paused).unwrap_or(false)
    }

    fn stop(&self) {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            state.queue.clear();
            state.pos_secs = 0.0;
            state.log.push("stop".to_string());
        }
    }

    fn set_volume(&self, volume: f32) {
        if let Ok(mut state) = self.state.lock() {
            state.log.push(format!("set_volume({volume})"));
        }
    }

    fn set_speed(&self, rate: f32) {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            state.speed = rate;
            state.log.push(format!("set_speed({rate})"));
        }
    }

    fn try_seek(&self, pos: Duration) -> Result<(), SeekError> {
        let now = self.clock.now();
        if let Ok(mut state) = self.state.lock() {
            state.fold(now);
            if let Some(Some(duration)) = state.front_duration() {
                state.pos_secs = pos.as_secs_f64().min(duration);
            } else if !state.queue.is_empty() {
                state.pos_secs = pos.as_secs_f64();
            }
            // Sin fuente en cola rodio no hace nada y devuelve Ok.
            state.log.push(format!("try_seek({})", pos.as_secs_f64()));
        }
        Ok(())
    }

    fn get_pos(&self) -> Duration {
        let now = self.clock.now();
        let pos = self
            .state
            .lock()
            .map(|mut state| {
                state.fold(now);
                state.pos_secs
            })
            .unwrap_or(0.0);
        Duration::from_secs_f64(pos.max(0.0))
    }

    fn empty(&self) -> bool {
        let now = self.clock.now();
        self.state
            .lock()
            .map(|mut state| {
                state.fold(now);
                state.queue.is_empty()
            })
            .unwrap_or(true)
    }

    fn queued_sources(&self) -> usize {
        let now = self.clock.now();
        self.state
            .lock()
            .map(|mut state| {
                state.fold(now);
                state.queue.len()
            })
            .unwrap_or(0)
    }
}
