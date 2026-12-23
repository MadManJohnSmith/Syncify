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

/// Un pánico del trabajo llega como error: la entrega falla con su causa en vez
/// de seguir como si el fichero estuviera bien.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(format!("File task did not finish: {error}")))
}

pub async fn tag_flac(
    path: &Path,
    metadata: FlacMetadata,
    options: TagWriteOptions,
) -> Result<TagVerification, String> {
    let path = path.to_path_buf();
    blocking(move || {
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
    blocking(move || crate::download::lyrics::validate_and_embed_flac_lyrics(&path, &lyrics)).await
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
