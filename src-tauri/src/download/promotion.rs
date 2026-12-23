//! Promoción de un fichero del staging a la biblioteca.
//!
//! `rename` dentro del mismo volumen. Entre volúmenes, copia en streaming a un
//! temporal junto al destino, verificada por hash, y renombrado encima: el
//! fichero que ya ocupa el destino queda intacto hasta tener la copia buena
//! (#563) y nada se carga entero en memoria (#891).

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};

const COPY_BUFFER_BYTES: usize = 1024 * 1024;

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

fn copy_verified_blocking(staged: &Path, final_path: &Path, cancelled: &AtomicBool) -> Result<()> {
    let tmp_path = temp_beside(final_path);
    let result = (|| {
        let mut source =
            File::open(staged).with_context(|| format!("Failed to read staged file {staged:?}"))?;
        let mut target = File::create(&tmp_path)
            .with_context(|| format!("Failed to create {tmp_path:?} in the library"))?;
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
    let mut name = final_path.file_name().unwrap_or_default().to_os_string();
    name.push(".promote.tmp");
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
        assert!(!temp_beside(&library).exists());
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
        assert!(!temp_beside(&library).exists());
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
