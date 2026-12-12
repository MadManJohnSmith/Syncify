//! Serialización de las mutaciones de la bandeja (#848).
//!
//! `tray-icon` guarda su estado en un `RefCell`: `set_menu` y `set_tooltip`
//! hacen `borrow_mut()`. Si el hilo principal reentra en una de ellas mientras
//! otra sigue en curso (por ejemplo, un `run_on_main_thread` pendiente que se
//! ejecuta durante el bucle de GTK que `set_menu` provoca), el segundo
//! `borrow_mut()` panickea con «RefCell already borrowed» y la app muere.
//!
//! Este módulo es puro (no toca Tauri) y contiene las tres piezas que evitan
//! la reentrada:
//!
//! * [`TrayCoordinator`]: guarda el último estado pedido (menú y tooltip) y
//!   dice si ya hay un vaciado programado. Las peticiones rápidas se funden:
//!   gana la última.
//! * [`TrayCallGuard`]: bandera por hilo que marca «estoy dentro de una llamada
//!   a la bandeja».
//! * [`drain`]: aplica lo pendiente bajo la bandera; si detecta reentrada no
//!   borra nada y devuelve [`DrainOutcome::Reentrant`] para que quien llama
//!   reprograme el vaciado en vez de prestar el `RefCell` otra vez.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

/// Estado de actividad que pinta el menú de bandeja.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSnapshot {
    pub is_visible: bool,
    pub is_downloading: bool,
    pub download_count: usize,
    pub sync_service: Option<String>,
}

/// Lo que falta por aplicar a la bandeja: solo el último valor de cada cosa.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrayPending {
    pub menu: Option<MenuSnapshot>,
    pub tooltip: Option<String>,
}

#[derive(Debug)]
struct CoordState {
    pending: TrayPending,
    drain_scheduled: bool,
}

/// Cola de un solo hueco por tipo de mutación, con la marca de «vaciado ya
/// programado» para no encolar un cierre por cada petición.
#[derive(Debug)]
pub struct TrayCoordinator {
    state: Mutex<CoordState>,
}

impl TrayCoordinator {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(CoordState {
                pending: TrayPending {
                    menu: None,
                    tooltip: None,
                },
                drain_scheduled: false,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CoordState> {
        // Un panic con el cerrojo tomado no deja el estado a medias (solo se
        // asignan campos enteros): se sigue con el valor que haya.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registra el último menú pedido. Devuelve `true` si quien llama debe
    /// programar un vaciado en el hilo principal.
    pub fn submit_menu(&self, snapshot: MenuSnapshot) -> bool {
        let mut st = self.lock();
        st.pending.menu = Some(snapshot);
        Self::claim_schedule(&mut st)
    }

    /// Registra el último tooltip pedido. Devuelve `true` si hay que programar
    /// un vaciado.
    pub fn submit_tooltip(&self, tooltip: String) -> bool {
        let mut st = self.lock();
        st.pending.tooltip = Some(tooltip);
        Self::claim_schedule(&mut st)
    }

    fn claim_schedule(st: &mut CoordState) -> bool {
        if st.drain_scheduled {
            false
        } else {
            st.drain_scheduled = true;
            true
        }
    }

    /// Saca lo pendiente. Si no queda nada, libera la marca de vaciado
    /// programado en el mismo paso atómico: una petición posterior vuelve a
    /// programar y ninguna se pierde.
    pub fn take(&self) -> Option<TrayPending> {
        let mut st = self.lock();
        if st.pending == TrayPending::default() {
            st.drain_scheduled = false;
            None
        } else {
            Some(std::mem::take(&mut st.pending))
        }
    }

    /// Descarta la marca de vaciado programado cuando no se pudo encolar el
    /// cierre (bucle de eventos cerrado); sin esto no se programaría nunca más.
    pub fn abandon_schedule(&self) {
        self.lock().drain_scheduled = false;
    }

    /// Hay algo por aplicar (para tests y diagnóstico).
    pub fn has_pending(&self) -> bool {
        self.lock().pending != TrayPending::default()
    }
}

impl Default for TrayCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

thread_local! {
    static IN_TRAY_CALL: Cell<bool> = const { Cell::new(false) };
}

/// Bandera por hilo: existe mientras el hilo está dentro de una llamada a la
/// bandeja. Se libera también al desenrollar un panic.
#[derive(Debug)]
pub struct TrayCallGuard {
    _private: (),
}

impl TrayCallGuard {
    /// `None` si este hilo ya está dentro de una llamada a la bandeja.
    pub fn enter() -> Option<Self> {
        IN_TRAY_CALL.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self { _private: () })
            }
        })
    }

    /// Si este hilo está dentro de una llamada a la bandeja.
    pub fn is_active() -> bool {
        IN_TRAY_CALL.with(Cell::get)
    }
}

impl Drop for TrayCallGuard {
    fn drop(&mut self) {
        IN_TRAY_CALL.with(|flag| flag.set(false));
    }
}

/// Resultado de un intento de vaciado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrainOutcome {
    /// Se aplicaron `applied` lotes; `panics` de ellos terminaron en panic
    /// contenido (el siguiente cambio de estado los sustituye).
    Done { applied: usize, panics: usize },
    /// Este hilo ya estaba dentro de una llamada a la bandeja: no se tocó
    /// nada y el vaciado sigue programado. Hay que reprogramarlo fuera de esta
    /// pila.
    Reentrant,
}

/// Aplica lo pendiente de `coordinator` con `apply`, de uno en uno, hasta que
/// no quede nada. Reentrada → [`DrainOutcome::Reentrant`] sin prestar nada.
pub fn drain(coordinator: &TrayCoordinator, mut apply: impl FnMut(TrayPending)) -> DrainOutcome {
    let Some(_guard) = TrayCallGuard::enter() else {
        return DrainOutcome::Reentrant;
    };
    let mut applied = 0usize;
    let mut panics = 0usize;
    while let Some(pending) = coordinator.take() {
        applied += 1;
        if catch_unwind(AssertUnwindSafe(|| apply(pending))).is_err() {
            panics += 1;
        }
    }
    DrainOutcome::Done { applied, panics }
}

/// Ejecuta una operación contra la bandeja convirtiendo un panic en error
/// descriptivo (el panic de `tray-icon` nunca debe abortar la app).
pub fn contain_tray_panic<T>(
    label: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "panic sin mensaje".to_string()
            };
            Err(format!("{label} panicked: {msg}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(count: usize) -> MenuSnapshot {
        MenuSnapshot {
            is_visible: true,
            is_downloading: count > 0,
            download_count: count,
            sync_service: None,
        }
    }

    #[test]
    fn rapid_updates_coalesce_and_latest_wins() {
        let coord = TrayCoordinator::new();
        assert!(coord.submit_menu(snap(1)), "la primera programa el vaciado");
        assert!(!coord.submit_menu(snap(2)), "las siguientes no reprograman");
        assert!(!coord.submit_menu(snap(3)));
        assert!(!coord.submit_tooltip("a".into()));
        assert!(!coord.submit_tooltip("b".into()));

        let mut batches = Vec::new();
        let outcome = drain(&coord, |p| batches.push(p));

        assert_eq!(
            outcome,
            DrainOutcome::Done {
                applied: 1,
                panics: 0
            }
        );
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].menu, Some(snap(3)));
        assert_eq!(batches[0].tooltip.as_deref(), Some("b"));
    }

    #[test]
    fn drain_releases_the_schedule_so_a_later_submit_schedules_again() {
        let coord = TrayCoordinator::new();
        assert!(coord.submit_tooltip("x".into()));
        drain(&coord, |_| {});
        assert!(!coord.has_pending());
        assert!(
            coord.submit_tooltip("y".into()),
            "tras vaciar se reprograma"
        );
    }

    #[test]
    fn reentrant_drain_does_not_apply_and_keeps_the_latest_state() {
        // Reproduce #848: mientras una llamada a la bandeja sigue en curso
        // (el RefCell de tray-icon prestado), llega otro vaciado al mismo hilo.
        let coord = TrayCoordinator::new();
        assert!(coord.submit_menu(snap(1)));

        let mut inner_outcome = None;
        let mut inner_applied = 0usize;
        let mut seen = Vec::new();
        let outer = drain(&coord, |batch| {
            seen.push(batch.menu.clone());
            if seen.len() == 1 {
                // Mientras se aplica el primero llega un cambio y un vaciado reentrante.
                assert!(!coord.submit_menu(snap(2)), "ya hay un vaciado programado");
                inner_outcome = Some(drain(&coord, |_| inner_applied += 1));
            }
        });

        assert_eq!(inner_outcome, Some(DrainOutcome::Reentrant));
        assert_eq!(inner_applied, 0, "la reentrada no puede tocar la bandeja");
        // El vaciado externo recoge el estado más reciente en su siguiente vuelta.
        assert_eq!(seen, vec![Some(snap(1)), Some(snap(2))]);
        assert_eq!(
            outer,
            DrainOutcome::Done {
                applied: 2,
                panics: 0
            }
        );
        assert!(!TrayCallGuard::is_active(), "la bandera se libera al salir");
    }

    #[test]
    fn reentrant_drain_with_nothing_applied_leaves_state_for_the_retry() {
        let coord = TrayCoordinator::new();
        let guard = TrayCallGuard::enter().expect("primera entrada");
        assert!(coord.submit_menu(snap(5)));

        assert_eq!(
            drain(&coord, |_| panic!("no debe aplicar")),
            DrainOutcome::Reentrant
        );
        assert!(coord.has_pending(), "lo pendiente sobrevive a la reentrada");

        drop(guard);
        let mut seen = Vec::new();
        assert_eq!(
            drain(&coord, |p| seen.push(p)),
            DrainOutcome::Done {
                applied: 1,
                panics: 0
            }
        );
        assert_eq!(seen[0].menu, Some(snap(5)));
    }

    #[test]
    fn guard_cannot_be_taken_twice_and_is_released_on_drop() {
        let g = TrayCallGuard::enter().expect("libre");
        assert!(TrayCallGuard::enter().is_none());
        drop(g);
        assert!(TrayCallGuard::enter().is_some());
    }

    #[test]
    fn guard_is_per_thread() {
        let _g = TrayCallGuard::enter().expect("libre");
        let other = std::thread::spawn(|| TrayCallGuard::enter().is_some())
            .join()
            .expect("hilo");
        assert!(other, "otro hilo tiene su propia bandera");
    }

    #[test]
    fn panic_in_apply_is_contained_and_guard_released() {
        let coord = TrayCoordinator::new();
        coord.submit_menu(snap(1));
        let outcome = drain(&coord, |_| panic!("RefCell already borrowed"));
        assert_eq!(
            outcome,
            DrainOutcome::Done {
                applied: 1,
                panics: 1
            }
        );
        assert!(!TrayCallGuard::is_active());
        // La bandeja sigue siendo utilizable tras el panic.
        assert!(coord.submit_menu(snap(2)));
    }

    #[test]
    fn contain_tray_panic_turns_a_panic_into_an_error() {
        let err = contain_tray_panic("set_menu", || -> Result<(), String> {
            panic!("RefCell already borrowed")
        })
        .expect_err("el panic debe volverse error");
        assert!(err.contains("set_menu"), "{err}");
        assert!(err.contains("already borrowed"), "{err}");

        assert_eq!(contain_tray_panic("x", || Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            contain_tray_panic("x", || Err::<(), _>("fallo".to_string())),
            Err("fallo".to_string())
        );
    }

    #[test]
    fn abandon_schedule_allows_scheduling_again() {
        let coord = TrayCoordinator::new();
        assert!(coord.submit_tooltip("a".into()));
        assert!(!coord.submit_tooltip("b".into()));
        coord.abandon_schedule();
        assert!(coord.submit_tooltip("c".into()));
    }
}
