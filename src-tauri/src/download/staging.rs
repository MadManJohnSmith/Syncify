//! #891: staging de una descarga con dueño.
//!
//! Tidal montaba cada descarga en `<temp del sistema>/syncify_staging_<uuid>` y
//! solo la borraba en llamadas explícitas: cancelar, abortar o matar la app
//! dejaba el directorio para siempre, fuera del alcance de la purga de
//! arranque (que solo mira `.staging`) y, en Linux, ocupando RAM (`/tmp` es
//! tmpfs). [`StagingDir`] vive en `<biblioteca>/.staging/`, como el de Qobuz, y
//! se borra al soltarlo, también cuando la cancelación descarta el futuro.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// Directorio de staging dentro de la raíz de la biblioteca.
pub const STAGING_DIR_NAME: &str = ".staging";

/// Prefijo de los directorios que dejaba la versión anterior en el temporal
/// del sistema.
const LEGACY_PREFIX: &str = "syncify_staging_";

/// Un directorio heredado más reciente puede ser de otra instancia (una
/// versión anterior) que sigue descargando.
const LEGACY_MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Rutas canónicas de los directorios vivos de este proceso. La purga de
/// arranque corre a la vez que el worker y no debe llevarse una descarga en
/// curso.
fn live_dirs() -> &'static Mutex<HashSet<PathBuf>> {
    static LIVE: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(HashSet::new()))
}

/// ¿Está `canonical_path` dentro de un staging que este proceso sigue usando?
pub fn is_live(canonical_path: &Path) -> bool {
    live_dirs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|dir| canonical_path.starts_with(dir))
}

/// Directorio de staging de una descarga. Se borra al soltarlo.
#[derive(Debug)]
pub struct StagingDir {
    path: PathBuf,
    canonical: PathBuf,
    closed: bool,
}

impl StagingDir {
    /// Crea `<library_root>/.staging/<label>-<uuid>/`.
    pub async fn create(library_root: &Path, label: &str) -> io::Result<Self> {
        let root = library_root.join(STAGING_DIR_NAME);
        tokio::fs::create_dir_all(&root).await?;
        let name = format!("{label}-{}", uuid::Uuid::new_v4());
        let staging = Self {
            path: root.join(&name),
            canonical: tokio::fs::canonicalize(&root).await?.join(&name),
            closed: false,
        };
        // Se registra antes de existir: la purga nunca lo ve sin dueño.
        live_dirs()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(staging.canonical.clone());
        tokio::fs::create_dir(&staging.path).await?;
        Ok(staging)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borra el directorio y espera a que desaparezca.
    pub async fn close(mut self) {
        self.closed = true;
        let canonical = self.canonical.clone();
        if let Err(error) = tokio::task::spawn_blocking(move || remove(&canonical)).await {
            tracing::warn!(path = %self.path.display(), %error, "Staging cleanup did not finish");
        }
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        let canonical = self.canonical.clone();
        match tokio::runtime::Handle::try_current() {
            // Un disco lento no debe retener un hilo del runtime (#586).
            Ok(handle) => {
                handle.spawn_blocking(move || remove(&canonical));
            }
            Err(_) => remove(&canonical),
        }
    }
}

fn remove(canonical: &Path) {
    // Una escritura en el pool de blocking (#586) no se interrumpe al cancelar:
    // puede estar terminando de crear un fichero mientras se borra la carpeta.
    const ATTEMPTS: u32 = 5;
    for attempt in 1..=ATTEMPTS {
        match std::fs::remove_dir_all(canonical) {
            Ok(()) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(_) if attempt < ATTEMPTS => std::thread::sleep(Duration::from_millis(200)),
            Err(error) => tracing::warn!(
                path = %canonical.display(),
                %error,
                "Cannot remove a download staging directory; the next startup purge retries it"
            ),
        }
    }
    live_dirs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(canonical);
}

/// Borra los `syncify_staging_*` que la versión anterior abandonó en
/// `temp_dir` hace más de un día. Devuelve cuántos directorios quitó.
pub fn sweep_legacy_staging(temp_dir: &Path) -> usize {
    sweep_legacy_staging_older_than(temp_dir, LEGACY_MIN_AGE)
}

fn sweep_legacy_staging_older_than(temp_dir: &Path, min_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let is_legacy = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(LEGACY_PREFIX))
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok());
        // `DirEntry::metadata` no sigue enlaces: un symlink con ese nombre no
        // es un directorio y se deja.
        let old_dir = is_legacy
            && entry.metadata().is_ok_and(|meta| {
                meta.is_dir()
                    && meta
                        .modified()
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age >= min_age)
            });
        if !old_dir {
            continue;
        }
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => removed += 1,
            Err(error) => tracing::warn!(
                path = %entry.path().display(),
                %error,
                "Cannot remove an abandoned download staging directory"
            ),
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn wait_until_gone(path: &Path) {
        for _ in 0..200 {
            if !path.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} is still on disk", path.display());
    }

    #[tokio::test]
    async fn close_removes_the_directory_and_its_files() {
        let library = tempfile::tempdir().unwrap();
        let staging = StagingDir::create(library.path(), "tidal").await.unwrap();
        let path = staging.path().to_path_buf();
        assert!(path.starts_with(library.path().join(".staging")));
        std::fs::write(path.join("1.flac"), b"fLaC").unwrap();
        let canonical = std::fs::canonicalize(&path).unwrap();
        assert!(is_live(&canonical.join("1.flac")));

        staging.close().await;

        assert!(!path.exists());
        assert!(!is_live(&canonical));
    }

    /// Cancelar una descarga descarta su futuro en un `select!`: nadie llega a
    /// la limpieza explícita.
    #[tokio::test]
    async fn dropping_the_download_future_removes_the_staging() {
        let library = tempfile::tempdir().unwrap();
        let (sent, received) = tokio::sync::oneshot::channel();
        let root = library.path().to_path_buf();
        let download = async move {
            let staging = StagingDir::create(&root, "tidal").await.unwrap();
            std::fs::write(staging.path().join("1.flac"), b"fLaC partial").unwrap();
            sent.send(staging.path().to_path_buf()).unwrap();
            std::future::pending::<()>().await;
        };
        let path = tokio::select! {
            _ = download => unreachable!(),
            path = received => path.unwrap(),
        };
        wait_until_gone(&path).await;
    }

    #[test]
    fn legacy_sweep_only_takes_old_directories_of_the_app() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp
            .path()
            .join(format!("syncify_staging_{}", uuid::Uuid::new_v4()));
        let foreign = temp.path().join("syncify_staging_notes");
        for dir in [&legacy, &foreign] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("1.flac"), b"x").unwrap();
        }

        assert_eq!(sweep_legacy_staging(temp.path()), 0, "too recent");
        assert!(legacy.exists());

        assert_eq!(
            sweep_legacy_staging_older_than(temp.path(), Duration::ZERO),
            1
        );
        assert!(!legacy.exists());
        assert!(foreign.exists(), "not one of ours");
    }
}
