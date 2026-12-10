//! Domain models for repair integrity guardrails, baseline validation, and hash reporting.

use serde::{Deserialize, Serialize};

/// Snapshot baseline of an audio file and its optional sidecar LRC
/// calculated during the dry-run inspection phase.
///
/// Serialized and deserialized as snake_case, matching the rest of the IPC contract:
/// a baseline embedded in a dry-run plan is sent back to the backend verbatim by
/// `execute_disambiguation_repair`, so both directions must use the same field names.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RepairFileBaseline {
    pub file_path: String,
    pub input_sha256: String,
    pub input_size: u64,
    pub input_modified_at: u64,
    pub audio_content_hash: Option<String>,
    pub lrc_path: Option<String>,
    pub lrc_sha256: Option<String>,
    pub lrc_size: Option<u64>,
    pub lrc_modified_at: Option<u64>,
}

/// Output hash audit capturing before-and-after states of the file,
/// audio payload, and optional sidecar LRC.
///
/// snake_case on the wire for the same round-trip reason as `RepairFileBaseline`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RepairOutputHashes {
    pub file_hash_before: String,
    pub file_hash_after: Option<String>,
    pub audio_content_hash_before: Option<String>,
    pub audio_content_hash_after: Option<String>,
    pub lrc_hash_before: Option<String>,
    pub lrc_hash_after: Option<String>,
}

/// Outcome of pre-flight baseline validation before applying mutations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", content = "details", rename_all = "snake_case")]
#[derive(Default)]
pub enum RepairValidationStatus {
    #[default]
    Valid,
    RepairInputChanged {
        reason: String,
    },
    FileNotFound {
        path: String,
    },
}

impl RepairValidationStatus {
    pub fn is_valid(&self) -> bool {
        matches!(self, RepairValidationStatus::Valid)
    }

    pub fn error_message(&self) -> Option<String> {
        match self {
            RepairValidationStatus::Valid => None,
            RepairValidationStatus::RepairInputChanged { reason } => {
                Some(format!("RepairInputChanged: {}", reason))
            }
            RepairValidationStatus::FileNotFound { path } => {
                Some(format!("FileNotFound: {}", path))
            }
        }
    }
}

/// Persistent, append-only historical audit record of an applied repair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepairHistoryRecord {
    pub id: i64,
    pub repair_id: String,
    pub timestamp: String,
    pub download_id: Option<i64>,
    pub old_track_id: Option<i64>,
    pub new_track_id: Option<i64>,
    pub old_path: String,
    pub new_path: String,
    pub input_file_hash: String,
    pub output_file_hash: Option<String>,
    pub audio_payload_hash_before: Option<String>,
    pub audio_payload_hash_after: Option<String>,
    pub baseline_validation: String,
    pub actions: Vec<String>,
    pub rollback_state: Option<String>,
    pub provenance: String,
    pub result: String,
    pub details_json: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La ejecución de reparaciones y el pipeline de Tidal abortan con este
    /// mensaje cuando el fichero cambió entre la inspección y la aplicación:
    /// solo `Valid` deja seguir, y cada fallo nombra su causa con el detalle.
    #[test]
    fn only_valid_passes_and_each_failure_names_its_cause() {
        let valid = RepairValidationStatus::Valid;
        assert!(valid.is_valid());
        assert_eq!(valid.error_message(), None);

        let changed = RepairValidationStatus::RepairInputChanged {
            reason: "sha256 mismatch".into(),
        };
        assert!(!changed.is_valid());
        assert_eq!(
            changed.error_message().as_deref(),
            Some("RepairInputChanged: sha256 mismatch")
        );

        let missing = RepairValidationStatus::FileNotFound {
            path: "/music/a.flac".into(),
        };
        assert!(!missing.is_valid());
        assert_eq!(
            missing.error_message().as_deref(),
            Some("FileNotFound: /music/a.flac")
        );
    }
}
