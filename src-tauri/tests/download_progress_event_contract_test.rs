// Test Suite: Download Progress Event Contract & Telemetry (S149)
//
// Verifies:
// 1. Rapidly emitted phases are all delivered to the emitter without loss.

use std::sync::Arc;
use syncify_tauri_lib::download::progress::{DownloadPhase, DownloadProgress, ProgressTracker};

#[tokio::test]
async fn test_fast_fire_phase_emissions_not_dropped() {
    let tracker = ProgressTracker::new();
    let emitted_phases = Arc::new(std::sync::Mutex::new(Vec::new()));
    let emitted_clone = emitted_phases.clone();

    tracker.set_emitter(move |prog| {
        emitted_clone.lock().unwrap().push(prog.phase.clone());
    });

    let phases_to_emit = [
        DownloadPhase::QueueWait,
        DownloadPhase::Auth,
        DownloadPhase::ResolveStream,
        DownloadPhase::Transfer,
        DownloadPhase::ValidateAudio,
        DownloadPhase::EnrichMetadata,
        DownloadPhase::ResolveLyrics,
        DownloadPhase::ResolveCover,
        DownloadPhase::Tagging,
        DownloadPhase::Promotion,
        DownloadPhase::Persisting,
        DownloadPhase::Completed,
    ];

    // Fire all phases rapidly without artificial pauses
    for phase in &phases_to_emit {
        tracker.update(DownloadProgress::phase_update(
            "999",
            Some("qobuz"),
            *phase,
            None,
        ));
    }

    let records = emitted_phases.lock().unwrap().clone();
    assert_eq!(
        records.len(),
        12,
        "All 12 emitted phases must be captured without dropping"
    );
    for (i, phase) in phases_to_emit.iter().enumerate() {
        assert_eq!(records[i].as_str(), phase.as_str());
    }
}
