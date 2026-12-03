//! Migraciones pendientes antes de crear Tauri, con una ventana de aviso.
//!
//! `setup` migraba la BD con el hilo principal bloqueado y la ventana de
//! Tauri ya creada: tras una actualización con migraciones largas la ventana
//! se quedaba en negro ~40 s (prueba manual 2026-11-30). Aquí se migra antes,
//! en el runtime de tokio, mientras el hilo principal pinta una ventana GTK
//! mínima. Sin migraciones pendientes no se abre nada; `init_db` sigue siendo
//! quien crea una BD nueva y quien informa de un fallo.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gtk::prelude::*;

use crate::db;

/// Una migración rápida no merece un parpadeo: la ventana solo aparece si
/// el trabajo dura más que esto.
pub const SHOW_AFTER: Duration = Duration::from_millis(300);

/// Resultado para el log de arranque, que aún no existe cuando esto corre.
#[derive(Debug)]
pub enum PremigrationReport {
    /// No hay BD (primer arranque) o no hay nada pendiente.
    NothingPending,
    Applied {
        pending: usize,
        elapsed: Duration,
        splash_shown: bool,
    },
    Failed {
        pending: usize,
        error: String,
    },
}

impl PremigrationReport {
    pub fn log(&self) {
        match self {
            Self::NothingPending => {}
            Self::Applied {
                pending,
                elapsed,
                splash_shown,
            } => tracing::info!(
                pending,
                elapsed_ms = elapsed.as_millis() as u64,
                splash_shown,
                "Pending migrations applied before opening the window"
            ),
            // `init_db` reintentará y, si vuelve a fallar, aborta como antes.
            Self::Failed { pending, error } => tracing::warn!(
                pending,
                %error,
                "Pre-window migration failed; init_db will retry"
            ),
        }
    }
}

/// Texto de la ventana de aviso. Separado de GTK para poder probarlo sin X11.
#[must_use]
pub fn splash_title(pending: usize) -> String {
    let noun = if pending == 1 {
        "migration"
    } else {
        "migrations"
    };
    format!("Updating the database… {pending} {noun}")
}

/// BD existente de la app: misma resolución que la lectura previa de ajustes
/// de log (`existing_db_path_for_logging`). No `cmd_utils::db_path_hint`:
/// su `SYNCIFY_DB_PATH` solo lo usan los puentes, no `init_db`.
#[must_use]
pub fn existing_db_path() -> Option<PathBuf> {
    // Identificador de `tauri.conf.json`; sin AppHandle todavía.
    let data_dir = dirs::data_local_dir()?.join("com.syncify.app");
    db::existing_db_path_for_logging(data_dir, std::env::current_exe().ok())
}

/// Aplica lo pendiente con la ventana de aviso. Debe correr en el hilo
/// principal, antes de construir Tauri.
pub fn run(rt: &tokio::runtime::Runtime) -> PremigrationReport {
    let Some(db_path) = existing_db_path() else {
        return PremigrationReport::NothingPending;
    };
    run_for(rt, &db_path)
}

fn run_for(rt: &tokio::runtime::Runtime, db_path: &Path) -> PremigrationReport {
    let pending = match rt.block_on(db::pending_migration_count(db_path)) {
        Some(pending) if pending > 0 => pending,
        _ => return PremigrationReport::NothingPending,
    };

    let started = Instant::now();
    let owned_path = db_path.to_path_buf();
    // Hilo propio con `block_on`, no `rt.spawn`: el futuro del migrador de
    // sqlx no es `Send` para todo lifetime y no puede ir a un worker.
    let handle = rt.handle().clone();
    let task = std::thread::spawn(move || handle.block_on(db::premigrate(&owned_path)));

    let gtk_ready = gtk::init().is_ok();
    drive(task, pending, started, SHOW_AFTER, |pending| {
        gtk_ready.then(|| GtkSplash(build_splash(pending)))
    })
}

/// Pinta el aviso mientras corre la migración. La fábrica y la tarea son
/// parámetros para probar el aviso sin X11 ni una BD real.
fn drive<S, F>(
    task: std::thread::JoinHandle<Result<(), sqlx::Error>>,
    pending: usize,
    started: Instant,
    show_after: Duration,
    make_splash: F,
) -> PremigrationReport
where
    S: Splash,
    F: FnOnce(usize) -> Option<S>,
{
    let mut splash: Option<S> = None;
    let mut splash_attempted = false;
    let mut make_splash = Some(make_splash);
    while !task.is_finished() {
        if !splash_attempted && started.elapsed() >= show_after {
            splash_attempted = true;
            splash = make_splash.take().and_then(|make| make(pending));
        }
        if let Some(ui) = &splash {
            ui.pump();
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    let splash_shown = splash.is_some();
    if let Some(ui) = splash {
        ui.close();
    }

    match task.join() {
        Ok(Ok(())) => PremigrationReport::Applied {
            pending,
            elapsed: started.elapsed(),
            splash_shown,
        },
        Ok(Err(error)) => PremigrationReport::Failed {
            pending,
            error: error.to_string(),
        },
        Err(_) => PremigrationReport::Failed {
            pending,
            error: "migration thread panicked".to_string(),
        },
    }
}

/// La ventana de aviso mínima. `pump` procesa los eventos GTK del hilo
/// principal mientras la migración corre en su hilo.
trait Splash {
    fn pump(&self);
    fn close(self);
}

struct GtkSplash(gtk::Window);

impl Splash for GtkSplash {
    fn pump(&self) {
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
    }

    fn close(self) {
        self.0.close();
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
    }
}

fn build_splash(pending: usize) -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Syncify");
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_position(gtk::WindowPosition::Center);
    window.set_default_size(360, 0);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(24);
    content.set_margin_bottom(24);
    content.set_margin_start(32);
    content.set_margin_end(32);

    let spinner = gtk::Spinner::new();
    spinner.start();
    let title = gtk::Label::new(Some(&splash_title(pending)));
    let detail = gtk::Label::new(Some("This can take a minute after an update."));
    detail.set_opacity(0.7);

    content.pack_start(&spinner, false, false, 0);
    content.pack_start(&title, false, false, 0);
    content.pack_start(&detail, false, false, 0);
    window.add(&content);
    window.show_all();
    window
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;

    #[test]
    fn the_notice_says_how_many_migrations_are_pending() {
        assert_eq!(splash_title(1), "Updating the database… 1 migration");
        assert_eq!(splash_title(3), "Updating the database… 3 migrations");
    }

    #[test]
    fn a_missing_database_is_left_to_init_db() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("syncify.db");
        assert!(matches!(
            run_for(&rt, &path),
            PremigrationReport::NothingPending
        ));
        assert!(!path.exists());
    }

    #[test]
    fn an_up_to_date_database_opens_no_window() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("syncify.db");
        rt.block_on(async {
            let options = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true);
            sqlx::SqlitePool::connect_with(options)
                .await
                .unwrap()
                .close()
                .await;
            db::premigrate(&path).await.unwrap();
        });
        assert!(matches!(
            run_for(&rt, &path),
            PremigrationReport::NothingPending
        ));
    }

    struct RecordingSplash(Arc<AtomicUsize>);

    impl Splash for RecordingSplash {
        fn pump(&self) {}

        fn close(self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_slow_migration_shows_the_notice_with_the_pending_count() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let task = std::thread::spawn(move || {
            release_rx
                .recv()
                .expect("la fábrica del aviso debe liberar al worker");
            Ok(())
        });
        let shown = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicUsize::new(0));
        let report = drive(task, 3, Instant::now(), Duration::ZERO, {
            let shown = Arc::clone(&shown);
            let closed = Arc::clone(&closed);
            move |pending| {
                shown.store(pending, Ordering::SeqCst);
                let _ = release_tx.send(());
                Some(RecordingSplash(Arc::clone(&closed)))
            }
        });
        assert!(matches!(
            report,
            PremigrationReport::Applied {
                pending: 3,
                splash_shown: true,
                ..
            }
        ));
        assert_eq!(shown.load(Ordering::SeqCst), 3);
        assert_eq!(closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_fast_migration_does_not_flash_the_notice() {
        let task = std::thread::spawn(|| Ok(()));
        let closed = Arc::new(AtomicUsize::new(0));
        let report = drive(task, 1, Instant::now(), Duration::from_secs(60), {
            let closed = Arc::clone(&closed);
            move |_| Some(RecordingSplash(Arc::clone(&closed)))
        });
        assert!(matches!(
            report,
            PremigrationReport::Applied {
                pending: 1,
                splash_shown: false,
                ..
            }
        ));
        assert_eq!(closed.load(Ordering::SeqCst), 0);
    }
}
