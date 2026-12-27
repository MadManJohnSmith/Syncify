//! Typed IPC error payload shared across Tauri commands.
//!
//! Commands serialize only the machine-readable `code` and optional safe
//! display `params` (such as a file extension or field name). Raw OS errors,
//! local paths, and sandbox diagnostics stay in `detail` which is skipped
//! during serialization and emitted solely to backend `tracing` logs.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Stable machine-readable error codes sent across the Tauri IPC boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IpcErrorCode {
    // Lyrics file import & confinement
    LyricsPathEmpty,
    LyricsPathNotAbsolute,
    LyricsPathTraversal,
    LyricsPathProtected,
    LyricsFileNameInvalid,
    LyricsHiddenFile,
    LyricsExtensionMissing,
    LyricsExtensionUnsupported,
    LyricsFileNotFound,
    LyricsFileTooLarge,
    LyricsPathOutsideAllowed,
    LyricsReadFailed,
    LyricsFileEmpty,

    // Playlist file import & lookup
    PlaylistExtensionMissing,
    PlaylistFormatUnsupported,
    PlaylistFileEmpty,
    PlaylistAccountRequired,
    PlaylistNotFound,
    PlaylistDeleted,

    // Local sidecar opening
    SidecarPathEmpty,
    SidecarPathUnc,
    SidecarPathNotAbsolute,
    SidecarPathTraversal,
    SidecarPathProtected,
    SidecarFileNameInvalid,
    SidecarHiddenFile,
    SidecarPathOutsideAllowed,
    SidecarFileNotFound,
    SidecarExtensionUnsupported,
    SidecarOpenFailed,

    // Batch library actions & metadata validation
    MetadataFieldDuplicateAlias,
    MetadataFieldUnknown,
    MetadataFieldInvalidText,
    MetadataFieldEmpty,
    MetadataFieldInvalidYear,
    MetadataFieldYearOutOfRange,
    MetadataFieldInvalidInteger,
    MetadataFieldOutOfRange,
    MetadataFieldInvalidBoolean,
    MetadataTrackNotFound,
    MetadataUpdateFailed,
    LibraryActionPerTrackOnly,
    LibraryActionFailed,

    // Playback queue
    QueueInvalidProvider,
    QueueMissingProviderTrack,
    QueueProviderNotFound,
    QueueProviderStreamingUnsupported,
    QueueEntryNotInHistory,
    QueueEntryNotPending,
    QueueReorderMismatch,
    QueueReorderEmpty,
    QueueEntryNotPlayableState,
    QueueInvalidTrackId,
    QueueInvalidEntryId,
    QueueAmbiguousCurrent,
    QueueEntryNotFound,
    QueueInvalidPosition,
    QueueInvalidVolume,
    QueueOperationFailed,

    // Track tag reading/writing & repair
    TagFileNotDownloaded,
    TagFlacReadFailed,
    TagFlacWriteFailed,
    TagRepairVerificationFailed,
    TagRepairUnsupportedFormat,
    TagPayloadMissing,
    TagReadFailed,

    // Service sync
    SyncAuthRequired,

    // Playback resolution
    NoPlayableSource,
}

/// Structured IPC error returned by Tauri commands.
///
/// `detail` is intentionally excluded from serialization (`skip_serializing`)
/// so internal OS messages, file paths, or sandbox notes never leak to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcError {
    pub code: IpcErrorCode,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    #[serde(skip_serializing, default)]
    pub detail: Option<String>,
}

impl IpcError {
    pub fn new(code: IpcErrorCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
            detail: None,
        }
    }

    pub fn with_param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Emit full diagnostic details to backend `tracing` logs without exposing
    /// them in the serialized IPC payload.
    pub fn log(&self, context: &str) {
        tracing::warn!(
            code = ?self.code,
            params = ?self.params,
            detail = self.detail.as_deref().unwrap_or(""),
            context,
            "IPC command error"
        );
    }

    /// Log the diagnostic detail via `tracing` and serialize `{ code, params }`
    /// as JSON for commands whose Rust signature returns `Result<T, String>`.
    pub fn into_ipc_json(self, context: &str) -> String {
        self.log(context);
        serde_json::to_string(&self)
            .unwrap_or_else(|_| r#"{"code":"LIBRARY_ACTION_FAILED"}"#.to_string())
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match serde_json::to_string(self) {
            Ok(json) => f.write_str(&json),
            Err(_) => write!(f, "{:?}", self.code),
        }
    }
}

impl std::error::Error for IpcError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_code_and_params_without_detail() {
        let err = IpcError::new(IpcErrorCode::PlaylistFormatUnsupported)
            .with_param("ext", "json")
            .with_detail("internal path /secret/user/file.json (sandbox violation)");

        let json = serde_json::to_string(&err).expect("serialize IpcError");
        assert!(json.contains(r#""code":"PLAYLIST_FORMAT_UNSUPPORTED""#));
        assert!(json.contains(r#""ext":"json""#));
        assert!(!json.contains("detail"));
        assert!(!json.contains("/secret/user/file.json"));
        assert!(!json.contains("sandbox violation"));

        let parsed: IpcError = serde_json::from_str(&json).expect("deserialize IpcError");
        assert_eq!(parsed.code, IpcErrorCode::PlaylistFormatUnsupported);
        assert_eq!(parsed.params.get("ext").map(String::as_str), Some("json"));
        assert_eq!(parsed.detail, None);
    }

    #[test]
    fn omits_empty_params_field() {
        let err = IpcError::new(IpcErrorCode::LyricsFileEmpty).with_detail("0 bytes after trim");

        let json = serde_json::to_string(&err).expect("serialize IpcError");
        assert_eq!(json, r#"{"code":"LYRICS_FILE_EMPTY"}"#);
    }
}
