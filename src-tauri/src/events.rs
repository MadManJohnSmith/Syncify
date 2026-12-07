//! Contratos de eventos compartidos entre el backend y la UI.
//!
//! La UI no debería reconstruir la forma de un evento leyendo al productor:
//! cada evento vive aquí con su nombre canónico y su tipo serializable.

use crate::services::incremental_enrichment::EnrichmentJobSummary;
use serde::Serialize;

/// Nombre canónico del canal de progreso de enriquecimiento.
pub const ENRICHMENT_PROGRESS_EVENT: &str = "enrichment-progress";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MusicBrainzStatus {
    Started,
    Processing,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicBrainzProgress {
    pub status: MusicBrainzStatus,
    pub total: usize,
    pub current: usize,
    pub enriched: usize,
    pub failed: usize,
    pub current_track: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EnrichmentEvent {
    #[serde(rename = "musicbrainz")]
    MusicBrainz(MusicBrainzProgress),
    #[serde(rename = "incrementalSummary")]
    IncrementalSummary(EnrichmentJobSummary),
}

/// Emite un evento de enriquecimiento. Un fallo de emisión no debe tumbar la
/// operación que lo produce: se registra y se sigue.
pub fn emit_enrichment<R: tauri::Runtime>(app: &tauri::AppHandle<R>, event: &EnrichmentEvent) {
    use tauri::Emitter;

    if let Err(error) = app.emit(ENRICHMENT_PROGRESS_EVENT, event) {
        tracing::warn!(%error, "no se pudo emitir enrichment-progress");
    }
}
