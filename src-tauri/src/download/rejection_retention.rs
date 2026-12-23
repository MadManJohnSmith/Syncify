//! #891 / #675: cuánto se conserva lo que el gate de verificación rechazó.
//!
//! De fábrica, todo: la cuarentena es la única copia de un rechazo y borrarla
//! es una decisión del usuario. Con un límite elegido en Ajustes, se borra lo
//! que supere la edad y, después, lo más antiguo hasta caber en el tamaño.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use syncify_core_domain::layout::REJECTION_QUARANTINE_DIR_NAME;

use super::staging::STAGING_DIR_NAME;

pub const MAX_AGE_KEY: &str = "dl_rejected_max_age_days";
pub const MAX_SIZE_KEY: &str = "dl_rejected_max_size_gb";

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const GIB: u64 = 1024 * 1024 * 1024;

/// Límites elegidos por el usuario; `0` es «sin límite».
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RetentionPolicy {
    pub max_age_days: u32,
    pub max_size_gb: u32,
}

impl RetentionPolicy {
    pub fn keeps_everything(self) -> bool {
        self == Self::default()
    }
}

/// Lo que hay en cuarentena y lo que una política borraría ahora.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RejectedFilesStatus {
    pub files: usize,
    pub bytes: u64,
    /// Segundos epoch del rechazo más antiguo.
    pub oldest_at: Option<u64>,
    pub expired_files: usize,
    pub expired_bytes: u64,
}

/// Resultado de un borrado.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RejectedFilesRemoval {
    pub removed_files: usize,
    pub removed_bytes: u64,
    /// `ruta: motivo` de cada fichero que no se pudo borrar.
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
struct RejectedFile {
    path: PathBuf,
    bytes: u64,
    rejected_at: SystemTime,
}

pub async fn load_policy(db: &crate::DbPool) -> Result<RetentionPolicy, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key IN (?, ?)")
            .bind(MAX_AGE_KEY)
            .bind(MAX_SIZE_KEY)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Could not read the rejected downloads limits: {e}"))?;
    let mut policy = RetentionPolicy::default();
    for (key, value) in rows {
        // Un valor ilegible no autoriza a borrar nada.
        let limit = value.trim().parse().unwrap_or(0);
        if key == MAX_AGE_KEY {
            policy.max_age_days = limit;
        } else {
            policy.max_size_gb = limit;
        }
    }
    Ok(policy)
}

pub async fn save_policy(db: &crate::DbPool, policy: RetentionPolicy) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    for (key, value) in [
        (MAX_AGE_KEY, policy.max_age_days),
        (MAX_SIZE_KEY, policy.max_size_gb),
    ] {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Could not save the rejected downloads limits: {e}"))?;
    }
    tx.commit()
        .await
        .map_err(|e| format!("Could not save the rejected downloads limits: {e}"))
}

/// Aplica la política guardada. Sin límites no recorre el disco.
pub async fn enforce(db: &crate::DbPool) -> Result<RejectedFilesRemoval, String> {
    let policy = load_policy(db).await?;
    if policy.keeps_everything() {
        return Ok(RejectedFilesRemoval::default());
    }
    let root = library_root(db).await?;
    let removal = blocking(move || remove(&root, Some(policy))).await?;
    if removal != RejectedFilesRemoval::default() {
        tracing::info!(
            removed_files = removal.removed_files,
            removed_bytes = removal.removed_bytes,
            errors = ?removal.errors,
            "Rejected downloads over the configured limits removed"
        );
    }
    Ok(removal)
}

pub async fn library_root(db: &crate::DbPool) -> Result<PathBuf, String> {
    crate::commands::resolve_effective_download_paths(db)
        .await
        .map(|paths| PathBuf::from(paths.library_root))
}

pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("Rejected downloads cleanup did not finish: {e}"))
}

pub fn status(library_root: &Path, policy: RetentionPolicy) -> RejectedFilesStatus {
    let files = collect(library_root);
    let expired = expired(&files, policy, SystemTime::now());
    RejectedFilesStatus {
        files: files.len(),
        bytes: files.iter().map(|f| f.bytes).sum(),
        oldest_at: files
            .iter()
            .map(|f| f.rejected_at)
            .min()
            .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|since| since.as_secs()),
        expired_files: expired.len(),
        expired_bytes: expired.iter().map(|f| f.bytes).sum(),
    }
}

/// Borra lo que `policy` da por caducado, o todo lo rechazado con `None`.
pub fn remove(library_root: &Path, policy: Option<RetentionPolicy>) -> RejectedFilesRemoval {
    let files = collect(library_root);
    let doomed = match policy {
        Some(policy) => expired(&files, policy, SystemTime::now()),
        None => files,
    };
    let mut removal = RejectedFilesRemoval::default();
    for file in doomed {
        match std::fs::remove_file(&file.path) {
            Ok(()) => {
                removal.removed_files += 1;
                removal.removed_bytes += file.bytes;
                prune_empty_dirs(&file.path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => removal.errors.push(format!("{}: {e}", file.path.display())),
        }
    }
    removal
}

/// Quita las carpetas que quedaron vacías, hasta la propia cuarentena incluida.
fn prune_empty_dirs(file: &Path) {
    for dir in file.ancestors().skip(1) {
        let is_root = dir.file_name() == Some(REJECTION_QUARANTINE_DIR_NAME.as_ref());
        // `remove_dir` solo quita carpetas vacías.
        if std::fs::remove_dir(dir).is_err() || is_root {
            break;
        }
    }
}

/// Los ficheros rechazados de la biblioteca: la cuarentena de la raíz y las que
/// versiones anteriores dejaban en la carpeta de cada álbum. Solo cuentan los
/// que llevan la marca del rechazo; cualquier otro es ajeno y no se toca.
fn collect(library_root: &Path) -> Vec<RejectedFile> {
    walkdir::WalkDir::new(library_root)
        .into_iter()
        .filter_entry(|entry| entry.file_name() != STAGING_DIR_NAME)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| has_rejection_tag(&entry.file_name().to_string_lossy()))
        .filter(|entry| {
            entry
                .path()
                .strip_prefix(library_root)
                .is_ok_and(syncify_core_domain::layout::is_rejection_quarantine)
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some(RejectedFile {
                bytes: meta.len(),
                rejected_at: meta.modified().ok()?,
                path: entry.into_path(),
            })
        })
        .collect()
}

/// `<pista>.rejected-q<id>.<ext>` y `rejected-q<id>.<sidecar>`, los nombres de
/// `rejection_cleanup`.
fn has_rejection_tag(name: &str) -> bool {
    const TAG: &str = "rejected-q";
    name.match_indices(TAG).any(|(at, _)| {
        (at == 0 || name[..at].ends_with('.'))
            && name[at + TAG.len()..].starts_with(|c: char| c.is_ascii_digit())
    })
}

fn expired(files: &[RejectedFile], policy: RetentionPolicy, now: SystemTime) -> Vec<RejectedFile> {
    let mut newest_first = files.to_vec();
    newest_first.sort_by(|a, b| {
        b.rejected_at
            .cmp(&a.rejected_at)
            .then_with(|| a.path.cmp(&b.path))
    });
    let max_age = (policy.max_age_days > 0).then(|| DAY * policy.max_age_days);
    let max_bytes = (policy.max_size_gb > 0).then(|| u64::from(policy.max_size_gb) * GIB);
    let mut kept_bytes = 0u64;
    let mut over_size = false;
    newest_first
        .into_iter()
        .filter(|file| {
            let age = now.duration_since(file.rejected_at).unwrap_or_default();
            if max_age.is_some_and(|max| age > max) {
                return true;
            }
            // Se conserva lo más reciente que quepa; a partir del primero que no
            // cabe, todo lo anterior sobra.
            over_size = over_size
                || max_bytes.is_some_and(|max| kept_bytes.saturating_add(file.bytes) > max);
            if !over_size {
                kept_bytes += file.bytes;
            }
            over_size
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn rejected(root: &Path, relative: &str, bytes: usize, age_days: u64) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![0u8; bytes]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - DAY * age_days as u32)
            .unwrap();
        path
    }

    fn file(name: &str, gib: u64, age_days: u32) -> RejectedFile {
        RejectedFile {
            path: name.into(),
            bytes: gib * GIB,
            rejected_at: SystemTime::UNIX_EPOCH + DAY * (1000 - age_days),
        }
    }

    fn expired_names(files: &[RejectedFile], policy: RetentionPolicy) -> Vec<String> {
        expired(files, policy, SystemTime::UNIX_EPOCH + DAY * 1000)
            .iter()
            .map(|f| f.path.display().to_string())
            .collect()
    }

    #[test]
    fn without_limits_nothing_expires() {
        let files = [file("a", 100, 900)];
        assert!(expired_names(&files, RetentionPolicy::default()).is_empty());
    }

    #[test]
    fn age_and_size_limits_take_the_oldest() {
        let files = [file("old", 1, 40), file("mid", 2, 20), file("new", 2, 1)];
        let policy = |max_age_days, max_size_gb| RetentionPolicy {
            max_age_days,
            max_size_gb,
        };
        assert_eq!(expired_names(&files, policy(30, 0)), ["old"]);
        assert_eq!(expired_names(&files, policy(0, 4)), ["old"]);
        assert_eq!(expired_names(&files, policy(0, 3)), ["mid", "old"]);
        assert_eq!(expired_names(&files, policy(30, 3)), ["mid", "old"]);
    }

    #[test]
    fn only_tagged_files_inside_a_quarantine_count() {
        let library = tempfile::tempdir().unwrap();
        let root = library.path();
        let shared = rejected(root, ".syncify-quarantine/A/B/1.rejected-q7.flac", 10, 50);
        let cover = rejected(root, ".syncify-quarantine/A/B/rejected-q7.cover.jpg", 5, 50);
        let nested = rejected(root, "C/D/.syncify-quarantine/2.rejected-q8.1.m4a", 20, 50);
        let recent = rejected(root, ".syncify-quarantine/E/3.rejected-q9.flac", 40, 1);
        let own = rejected(root, ".syncify-quarantine/A/B/my notes.txt", 1, 50);
        let library_file = rejected(root, "F/unrejected-q1.rejected-q2.flac", 1, 50);
        let month = RetentionPolicy {
            max_age_days: 30,
            max_size_gb: 0,
        };

        let before = status(root, month);
        assert_eq!((before.files, before.bytes), (4, 75));
        assert_eq!((before.expired_files, before.expired_bytes), (3, 35));

        let removal = remove(root, Some(month));

        assert_eq!((removal.removed_files, removal.removed_bytes), (3, 35));
        assert!(removal.errors.is_empty());
        assert!(!shared.exists() && !cover.exists() && !nested.exists());
        assert!(!nested.parent().unwrap().exists(), "emptied folders go too");
        assert!(
            root.join("C/D").exists(),
            "the album folder is not ours to prune"
        );
        assert!(recent.exists() && own.exists() && library_file.exists());

        remove(root, None);
        assert!(!recent.exists());
        assert!(own.exists() && library_file.exists());
    }

    #[tokio::test]
    async fn the_policy_is_off_until_it_is_saved() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT)")
            .execute(&db)
            .await
            .unwrap();
        assert!(load_policy(&db).await.unwrap().keeps_everything());
        let chosen = RetentionPolicy {
            max_age_days: 30,
            max_size_gb: 5,
        };
        save_policy(&db, chosen).await.unwrap();
        assert_eq!(load_policy(&db).await.unwrap(), chosen);
    }
}
