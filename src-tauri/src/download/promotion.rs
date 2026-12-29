//! Promoción de un fichero del staging a la biblioteca.
//!
//! `rename` dentro del mismo volumen. Entre volúmenes, copia en streaming a un
//! temporal junto al destino, verificada por hash, y renombrado encima: el
//! fichero que ya ocupa el destino queda intacto hasta tener la copia buena
//! (#563) y nada se carga entero en memoria (#891).

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};

const COPY_BUFFER_BYTES: usize = 1024 * 1024;
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Mueve `staged` a `final_path`. Si devuelve `Err`, `final_path` queda como
/// estaba.
pub async fn promote_file(staged: &Path, final_path: &Path) -> Result<()> {
    let Err(rename_error) = tokio::fs::rename(staged, final_path).await else {
        return Ok(());
    };
    promote_by_verified_copy(staged, final_path)
        .await
        .map_err(|copy_error| anyhow!("rename err={rename_error}, copy err={copy_error:#}"))?;
    if let Err(error) = tokio::fs::remove_file(staged).await {
        tracing::warn!(path = %staged.display(), %error, "Cannot remove a staged file after its promotion");
    }
    Ok(())
}

/// Copia verificada con renombrado final (ver el módulo). No borra `staged`.
pub async fn promote_by_verified_copy(staged: &Path, final_path: &Path) -> Result<()> {
    // Si la descarga se cancela, el futuro se descarta pero el hilo de blocking
    // sigue: el guard le dice que no llegue a tocar la biblioteca.
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let guard = CancelOnDrop(Arc::new(AtomicBool::new(false)));
    let cancelled = guard.0.clone();
    let (staged, final_path) = (staged.to_path_buf(), final_path.to_path_buf());
    tokio::task::spawn_blocking(move || copy_verified_blocking(&staged, &final_path, &cancelled))
        .await
        .context("promotion task did not finish")?
}

/// Mueve `from` a `to` desde un hilo de blocking: rename o, entre volúmenes,
/// copia verificada y borrado del origen.
pub fn move_verified_blocking(from: &Path, to: &Path) -> Result<()> {
    let Err(rename_error) = std::fs::rename(from, to) else {
        return Ok(());
    };
    copy_verified_blocking(from, to, &AtomicBool::new(false))
        .map_err(|copy_error| anyhow!("rename err={rename_error}, copy err={copy_error:#}"))?;
    std::fs::remove_file(from).with_context(|| format!("copied to {to:?} but {from:?} remains"))
}

/// Copia verificada desde un hilo de blocking, sin cancelación.
pub fn copy_verified_uncancelled(from: &Path, to: &Path) -> std::io::Result<()> {
    copy_verified_blocking(from, to, &AtomicBool::new(false))
        .map_err(|error| std::io::Error::other(format!("{error:#}")))
}

/// ¿Tienen los dos ficheros los mismos bytes? Un error de lectura cuenta como
/// que no.
pub fn same_content_blocking(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| std::fs::metadata(path).map(|meta| meta.len()).ok();
    if size(a).is_none() || size(a) != size(b) {
        return false;
    }
    let hash =
        |path: &Path| hash_stream(&mut File::open(path)?, &AtomicBool::new(false), |_| Ok(()));
    matches!((hash(a), hash(b)), (Ok(a), Ok(b)) if a == b)
}

/// Escribe `bytes` en un temporal único junto a `final_path` y lo renombra
/// atómicamente sobre el destino. Si falla, el destino queda intacto y el
/// temporal se elimina.
pub fn write_bytes_atomic_blocking(final_path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (tmp_path, mut target) = create_unique_temp_file(final_path)?;
    let result = (|| -> std::io::Result<()> {
        target.write_all(bytes)?;
        target.sync_all()?;
        drop(target);
        std::fs::rename(&tmp_path, final_path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Genera una ruta temporal única en `dir` conservando la extensión `ext`
/// (necesaria para herramientas como FFmpeg que infieren el contenedor por sufijo).
pub fn unique_temp_with_extension(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let pid = std::process::id();
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{stem}.{pid}.{seq}.tmp.{ext}"))
}

fn create_unique_temp_file(final_path: &Path) -> std::io::Result<(PathBuf, File)> {
    for _ in 0..16 {
        let tmp_path = temp_beside(final_path);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((tmp_path, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        format!(
            "could not allocate unique temp file beside {}",
            final_path.display()
        ),
    ))
}

fn copy_verified_blocking(staged: &Path, final_path: &Path, cancelled: &AtomicBool) -> Result<()> {
    let (tmp_path, mut target) = create_unique_temp_file(final_path)
        .with_context(|| format!("Failed to create temporary file beside {final_path:?}"))?;
    let result = (|| {
        let mut source =
            File::open(staged).with_context(|| format!("Failed to read staged file {staged:?}"))?;
        let copied = hash_stream(&mut source, cancelled, |chunk| target.write_all(chunk))?;
        target.sync_all()?;
        drop(target);
        let written = hash_stream(&mut File::open(&tmp_path)?, cancelled, |_| Ok(()))?;
        if written != copied {
            return Err(anyhow!(
                "IntegrityMismatch: promoted copy differs from the staged file \
                 (size {} vs {}, sha256 {:x} vs {:x})",
                written.0,
                copied.0,
                written.1,
                copied.1
            ));
        }
        std::fs::rename(&tmp_path, final_path)?;
        Ok(())
    })();
    if result.is_err() {
        // Best-effort: si el temporal no llegó a crearse no hay nada que quitar.
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

fn temp_beside(final_path: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = final_path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".promote.{pid}.{seq}.tmp"));
    final_path.with_file_name(name)
}

/// Lee `source` por bloques: `(bytes, sha256)`.
fn hash_stream(
    source: &mut File,
    cancelled: &AtomicBool,
    mut each: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(u64, sha2::digest::Output<Sha256>)> {
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("Download cancelled by user"));
        }
        let read = source.read(&mut buffer)?;
        if read == 0 {
            return Ok((total, hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
        each(&buffer[..read])?;
        total += read as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn copy_larger_than_the_buffer_arrives_whole() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.flac");
        let library = dir.path().join("01 - Song.flac");
        let payload: Vec<u8> = (0..COPY_BUFFER_BYTES * 2 + 17)
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(&staged, &payload).unwrap();

        promote_by_verified_copy(&staged, &library).await.unwrap();

        assert_eq!(std::fs::read(&library).unwrap(), payload);
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".promote."))
                .count(),
            0
        );
    }

    #[test]
    fn a_cancelled_copy_never_reaches_the_library_file() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.flac");
        let library = dir.path().join("01 - Song.flac");
        std::fs::write(&staged, b"fLaC new").unwrap();
        std::fs::write(&library, b"fLaC old").unwrap();

        let result = copy_verified_blocking(&staged, &library, &AtomicBool::new(true));

        assert!(result.is_err());
        assert_eq!(std::fs::read(&library).unwrap(), b"fLaC old");
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".promote."))
                .count(),
            0
        );
    }

    #[test]
    fn concurrent_promotions_to_same_album_file_never_collide_or_leave_temps() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("cover.webp");
        let payload = vec![0x52u8; 64 * 1024];
        let mut handles = Vec::new();

        for i in 0..16usize {
            let staged = dir.path().join(format!("staged-{i}.webp"));
            std::fs::write(&staged, &payload).unwrap();
            let dest_clone = dest.clone();
            handles.push(std::thread::spawn(move || {
                copy_verified_uncancelled(&staged, &dest_clone)
            }));
        }

        for h in handles {
            h.join()
                .expect("worker thread must not panic")
                .expect("concurrent promotion to shared album file must succeed");
        }

        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        let leftover_temps: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".promote."))
            .collect();
        assert!(
            leftover_temps.is_empty(),
            "no leftover promote temp files allowed: {leftover_temps:?}"
        );
    }

    #[test]
    fn write_bytes_atomic_leaves_no_temp_and_preserves_target_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cover.webp");
        write_bytes_atomic_blocking(&target, b"webp-v1").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"webp-v1");

        // Destination is a directory -> rename fails, temp must be cleaned up.
        let dir_target = dir.path().join("cover_dir.webp");
        std::fs::create_dir(&dir_target).unwrap();
        assert!(write_bytes_atomic_blocking(&dir_target, b"webp-v2").is_err());
        let leftover_temps: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".promote."))
            .collect();
        assert!(leftover_temps.is_empty(), "{leftover_temps:?}");
    }

    #[tokio::test]
    async fn promote_moves_the_staged_file() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.flac");
        let library = dir.path().join("01 - Song.flac");
        std::fs::write(&staged, b"fLaC").unwrap();
        promote_file(&staged, &library).await.unwrap();
        assert!(!staged.exists());
        assert_eq!(std::fs::read(&library).unwrap(), b"fLaC");
    }
}
