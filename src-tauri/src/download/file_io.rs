//! #586: IO de fichero síncrona del camino de entrega, fuera de los hilos del
//! runtime.
//!
//! Etiquetar, releer o inspeccionar una entrega lee y escribe el fichero entero
//! con `std::fs`. Hecho inline en un `async fn`, un disco lento retenía un hilo
//! del runtime y con él el reproductor y los comandos de la UI. Estas funciones
//! son los mismos escritores y lectores, en el pool de blocking.

use std::path::{Path, PathBuf};

use syncify_flac_writer::{FlacMetadata, TagVerification, TagWriteOptions};
use syncify_lyrics_domain::LyricsResolution;

use super::audio_inspector::{inspect_physical_audio_file, PhysicalAudioMetadata};
use crate::services::mp4_writer::{Mp4Metadata, Mp4TagVerification};

/// Bounded concurrency semaphore for blocking FLAC file rewrites.
/// Keeps at least 3 concurrent slots (matching default download concurrency)
/// while capping bursty batch lyrics/tagging jobs so disk I/O and the blocking
/// thread pool are never saturated.
fn flac_write_semaphore() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SEMAPHORE: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::OnceLock::new();
    SEMAPHORE.get_or_init(|| {
        let permits = flac_write_concurrency_limit();
        std::sync::Arc::new(tokio::sync::Semaphore::new(permits))
    })
}

pub(crate) fn flac_write_concurrency_limit() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(3, 8))
        .unwrap_or(4)
}

/// Un pánico del trabajo llega como error: la entrega falla con su causa en vez
/// de seguir como si el fichero estuviera bien.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(format!("File task did not finish: {error}")))
}

/// Executes a synchronous FLAC write/rewrite operation on Tokio's blocking pool,
/// guarded by the process-wide bounded FLAC write semaphore.
pub async fn run_flac_write_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let permit = std::sync::Arc::clone(flac_write_semaphore())
        .acquire_owned()
        .await
        .map_err(|error| format!("FLAC write semaphore closed: {error}"))?;
    blocking(move || {
        let _permit = permit;
        work()
    })
    .await
}

pub async fn tag_flac(
    path: &Path,
    metadata: FlacMetadata,
    options: TagWriteOptions,
) -> Result<TagVerification, String> {
    let path = path.to_path_buf();
    run_flac_write_blocking(move || {
        syncify_flac_writer::apply_and_verify_flac_tags_with_options(&path, &metadata, &options)
    })
    .await
}

pub async fn tag_mp4(path: &Path, metadata: Mp4Metadata) -> Result<Mp4TagVerification, String> {
    let path = path.to_path_buf();
    blocking(move || crate::services::mp4_writer::apply_and_verify_mp4_tags(&path, &metadata)).await
}

pub async fn embed_flac_lyrics(path: &Path, lyrics: &LyricsResolution) -> Result<bool, String> {
    let (path, lyrics) = (path.to_path_buf(), lyrics.clone());
    run_flac_write_blocking(move || {
        crate::download::lyrics::validate_and_embed_flac_lyrics(&path, &lyrics)
    })
    .await
}

/// Reads FLAC STREAMINFO `(bits_per_sample, sample_rate)` on the blocking pool.
pub async fn read_flac_streaminfo(path: &Path) -> Option<(i32, f64)> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let tag = metaflac::Tag::read_from_path(&path).ok()?;
        let info = tag.get_streaminfo()?;
        Some((info.bits_per_sample as i32, info.sample_rate as f64))
    })
    .await
    .ok()
    .flatten()
}

/// Regenera desde la portada incrustada los sidecars que falten o estén vacíos.
pub async fn restore_flac_sidecars(flac: &Path, target_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let (flac, target_dir) = (flac.to_path_buf(), target_dir.to_path_buf());
    blocking(move || crate::services::flac_picture::ensure_flac_sidecars_intact(&flac, &target_dir))
        .await
}

/// Igual que [`restore_flac_sidecars`], desde el átomo `covr` de un M4A.
pub async fn restore_m4a_sidecars(m4a: &Path, target_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let (m4a, target_dir) = (m4a.to_path_buf(), target_dir.to_path_buf());
    blocking(move || crate::services::mp4_writer::ensure_m4a_sidecars_intact(&m4a, &target_dir))
        .await
}

pub async fn audit_flac(
    stage: &'static str,
    path: &Path,
) -> Result<syncify_flac_writer::FlacPictureAuditReport, String> {
    let path = path.to_path_buf();
    blocking(move || syncify_flac_writer::audit_flac_stage(stage, &path)).await
}

/// Inspección física. `None` si el fichero no se puede leer como audio.
pub async fn inspect_audio(path: &Path) -> Option<PhysicalAudioMetadata> {
    let owned = path.to_path_buf();
    blocking(move || Ok(inspect_physical_audio_file(&owned)))
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(path = %path.display(), %error, "Physical audio inspection failed");
            None
        })
}
