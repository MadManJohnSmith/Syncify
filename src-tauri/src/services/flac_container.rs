//! Completa el MD5 de audio y el `SEEKTABLE` de los FLAC que llegan sin ellos.
//!
//! El cálculo vive en `syncify-flac-writer`; aquí se aplica sobre una copia que
//! solo sustituye al original si los frames salen byte a byte iguales.

use crate::services::enriched_file_tags::{container_of, replace_atomically_checking, Container};
use crate::services::repair_guardrail::compute_bytes_sha256;
use std::path::Path;
use syncify_flac_writer::{
    complete_flac_container, flac_container_gaps, flac_first_frame_offset, FlacContainerGaps,
};
use tracing::{debug, warn};

/// Hash de los frames, sin los metadatos: el del guardarraíl incluye el MD5 de
/// `STREAMINFO`, que es justo lo que aquí se rellena.
fn frames_hash(bytes: &[u8]) -> Result<String, String> {
    flac_first_frame_offset(bytes)
        .map(|start| compute_bytes_sha256(&bytes[start..]))
        .ok_or_else(|| "the FLAC has no audio frames".to_string())
}

/// Rellena lo que falte en `path`. Bloquea: decodifica la pista para el MD5.
pub(crate) fn complete_blocking(path: &Path) -> FlacContainerGaps {
    let nothing = FlacContainerGaps::default();
    match flac_container_gaps(path) {
        Ok(gaps) if gaps.any() => {}
        Ok(_) => return nothing,
        Err(error) => {
            warn!(?path, %error, "Could not inspect the FLAC container");
            return nothing;
        }
    }
    let mut filled = nothing;
    let mut skipped = Vec::new();
    let outcome = replace_atomically_checking(path, frames_hash, |tmp| {
        let completion = complete_flac_container(tmp)?;
        filled = completion.filled;
        skipped = completion.skipped;
        if filled.any() {
            Ok(())
        } else {
            Err("nothing could be completed".to_string())
        }
    });
    if !skipped.is_empty() {
        warn!(?path, ?skipped, "FLAC container left incomplete");
    }
    match outcome {
        Ok(_) => filled,
        Err(error) => {
            debug!(?path, %error, "FLAC container not rewritten");
            nothing
        }
    }
}

/// [`complete_blocking`] fuera del ejecutor. `true` si reescribió el fichero.
pub(crate) async fn complete(path: &Path) -> bool {
    if container_of(path) != Some(Container::Flac) {
        return false;
    }
    let path = path.to_path_buf();
    match tokio::task::spawn_blocking(move || complete_blocking(&path)).await {
        Ok(filled) => filled.any(),
        Err(error) => {
            warn!(%error, "The FLAC container task failed");
            false
        }
    }
}
