//! Manifest models for auditability and batch pipeline execution summaries.

use serde::{Deserialize, Serialize};

/// Track-level audit record for reproducible manifest.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrackManifestEntry {
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub track_id: Option<i64>,
    pub provider: String,
    pub source_track_id: String,
    pub isrc: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format_requested: String,
    pub format_obtained: Option<String>,
    pub quality_class_requested: String,
    pub quality_class_obtained: Option<String>,
    pub codec: Option<String>,
    pub container: Option<String>,
    pub extension: Option<String>,
    pub source: Option<String>,
    pub quality_fallback: bool,
    pub download_result: String, // "Success", "SkippedExisting", "Failed", "RejectedQuality"
    pub rejection_reason: Option<String>,
    pub audio_validation: String, // "Valid", "Invalid", "None"
    pub error: Option<String>,
    pub format_id_requested: String,
    pub format_id_obtained: Option<String>,
    pub final_path: Option<String>,
    pub size_bytes: Option<u64>,
    pub flac_validation: String, // "Valid", "Invalid", "Skipped", "None"
    pub tagging_result: String,  // "Success", "Failed", "Skipped"
    pub enrichment_result: String, // "Success", "Partial", "None"
    pub cover_result: String,    // "StaticJPEG", "StaticAndAnimated", "None", "Failed"
    pub lyrics_result: String,   // "WordSynced", "LineSynced", "Plain", "None"
    #[serde(default)]
    pub created_artifacts: Vec<String>,
    #[serde(default)]
    pub bit_depth: Option<i32>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
}

/// Complete batch execution summary separating all metrics cleanly.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FavoritesBatchSummary {
    pub requested: usize,
    pub received: usize,
    pub deduplicated: usize,
    pub skipped_existing: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub enriched: usize,
    pub validated: usize,
    pub output_files: usize,
    pub manifest: Vec<TrackManifestEntry>,
}

/// Generic batch download manifest file for audit and reconciliation
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BatchDownloadManifest {
    pub generated_at: String,
    pub total_requested: usize,
    pub total_succeeded: usize,
    pub total_failed: usize,
    pub total_skipped: usize,
    pub entries: Vec<TrackManifestEntry>,
}

impl TrackManifestEntry {
    pub fn is_success(&self) -> bool {
        self.download_result == "Success"
    }
}

impl FavoritesBatchSummary {
    pub fn new(requested: usize) -> Self {
        Self {
            requested,
            ..Default::default()
        }
    }

    pub fn to_batch_manifest(&self, generated_at: impl Into<String>) -> BatchDownloadManifest {
        BatchDownloadManifest {
            generated_at: generated_at.into(),
            total_requested: self.requested,
            total_succeeded: self.succeeded,
            total_failed: self.failed,
            total_skipped: self.skipped_existing,
            entries: self.manifest.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_success_flag_and_summary_mapping() {
        let success = TrackManifestEntry {
            download_result: "Success".to_string(),
            ..Default::default()
        };
        assert!(success.is_success());
        for result in ["Failed", "Skipped", "", "success"] {
            let entry = TrackManifestEntry {
                download_result: result.to_string(),
                ..Default::default()
            };
            assert!(!entry.is_success(), "{result:?}");
        }

        let mut summary = FavoritesBatchSummary::new(4);
        summary.succeeded = 1;
        summary.failed = 2;
        summary.skipped_existing = 1;
        summary.manifest = vec![success];

        let manifest = summary.to_batch_manifest("2026-01-01T00:00:00Z");
        assert_eq!(manifest.generated_at, "2026-01-01T00:00:00Z");
        assert_eq!(manifest.total_requested, 4);
        assert_eq!(manifest.total_succeeded, 1);
        assert_eq!(manifest.total_failed, 2);
        assert_eq!(manifest.total_skipped, 1);
        assert_eq!(manifest.entries, summary.manifest);
    }
}
