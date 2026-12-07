//! Classified errors for Syncify pipeline without I/O dependencies.

use serde::{Deserialize, Serialize};

/// High-level classified error categories for pipeline execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "details", rename_all = "snake_case")]
pub enum PipelineError {
    /// Track could not be resolved or found on provider
    TrackUnresolved { provider: String, query: String },
    /// Authentication required or expired
    RequiresAuth(RequiresAuthReason),
    /// Playback endpoint returned unauthorized (e.g. HTTP 401 with subStatus or expired session)
    PlaybackUnauthorized {
        provider: String,
        http_status: u16,
        sub_status: Option<String>,
        message: String,
    },
    /// Provider API temporarily unavailable or service down
    SourceUnavailable { provider: String, message: String },
    /// Stream obtained failed strict quality criteria (downgrade rejected)
    RejectedQuality {
        requested: String,
        obtained: String,
        reason: String,
    },
    /// Network connection or timeout error
    NetworkError {
        provider: String,
        endpoint: String,
        message: String,
    },
    /// Track not found on provider (alias for TrackUnresolved)
    NotFound { provider: String, query: String },
    /// Audio file corruption or invalid header
    InvalidAudioPayload { format: String, reason: String },
    /// Cover art processing error
    CoverError { stage: String, reason: String },
    /// Input file or sidecar changed between dry-run validation and apply execution
    RepairInputChanged { reason: String },
    /// General unclassified failure
    InternalError(String),
}

impl PipelineError {
    /// Whether this error represents a transient failure that may be retried automatically.
    /// Permanent errors (RequiresAuth, PlaybackUnauthorized, RejectedQuality, TrackUnresolved) return false.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            PipelineError::NetworkError { .. } | PipelineError::SourceUnavailable { .. }
        )
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::TrackUnresolved { provider, query } => {
                write!(f, "Track unresolved on {}: {}", provider, query)
            }
            PipelineError::RequiresAuth(r) => write!(f, "Authentication required: {}", r),
            PipelineError::PlaybackUnauthorized {
                provider,
                http_status,
                sub_status,
                message,
            } => {
                if let Some(sub) = sub_status {
                    write!(
                        f,
                        "Playback unauthorized on {} (HTTP {}, subStatus {}): {}",
                        provider, http_status, sub, message
                    )
                } else {
                    write!(
                        f,
                        "Playback unauthorized on {} (HTTP {}): {}",
                        provider, http_status, message
                    )
                }
            }
            PipelineError::SourceUnavailable { provider, message } => {
                write!(f, "Provider {} unavailable: {}", provider, message)
            }
            PipelineError::RejectedQuality {
                requested,
                obtained,
                reason,
            } => {
                write!(
                    f,
                    "Quality rejected (requested: {}, obtained: {}): {}",
                    requested, obtained, reason
                )
            }
            PipelineError::NetworkError {
                provider,
                endpoint,
                message,
            } => {
                write!(
                    f,
                    "Network error on {} [{}]: {}",
                    provider, endpoint, message
                )
            }
            PipelineError::NotFound { provider, query } => {
                write!(f, "Track not found on {}: {}", provider, query)
            }
            PipelineError::InvalidAudioPayload { format, reason } => {
                write!(f, "Invalid {} audio payload: {}", format, reason)
            }
            PipelineError::CoverError { stage, reason } => {
                write!(f, "Cover processing error during {}: {}", stage, reason)
            }
            PipelineError::RepairInputChanged { reason } => {
                write!(f, "RepairInputChanged: {}", reason)
            }
            PipelineError::InternalError(msg) => write!(f, "Internal pipeline error: {}", msg),
        }
    }
}

/// Central taxonomy of pipeline and catalog errors for import, download, and UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "category", rename_all = "snake_case")]
pub enum ErrorTaxonomy {
    AuthInvalid {
        message: String,
    },
    AuthRefreshable {
        message: String,
    },
    EntitlementDenied {
        provider: String,
        reason: String,
    },
    RejectedQuality {
        requested: String,
        obtained: String,
        reason: String,
    },
    RegionRestricted {
        provider: String,
        country: String,
    },
    UnavailableFromProvider {
        provider: String,
        item_id: String,
        reason: String,
    },
    RateLimited {
        provider: String,
        retry_after_sec: Option<u64>,
    },
    TemporaryNetworkFailure {
        endpoint: String,
        message: String,
    },
    Timeout {
        endpoint: String,
        elapsed_ms: u64,
    },
    MalformedProviderPayload {
        provider: String,
        field: String,
        reason: String,
    },
    /// A playable sample was supplied instead of the requested full track.
    /// Retrying another provider/account is safe; it is not an auth verdict.
    QobuzPreviewPayload {
        requested_format: String,
        obtained_format: String,
        reason: String,
    },
    IdentityConflict {
        field: String,
        existing_value: String,
        conflicting_value: String,
    },
    MetadataResolutionFailed {
        provider: String,
        query: String,
        reason: String,
    },
    AudioValidationFailed {
        format: String,
        reason: String,
    },
    TaggingFailed {
        stage: String,
        reason: String,
    },
    FilesystemFailed {
        path: String,
        reason: String,
    },
    DatabaseFailed {
        operation: String,
        reason: String,
    },
    RepairInputChanged {
        reason: String,
    },
    Cancelled {
        reason: String,
    },
}

impl ErrorTaxonomy {
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            ErrorTaxonomy::AuthRefreshable { .. }
                | ErrorTaxonomy::RateLimited { .. }
                | ErrorTaxonomy::TemporaryNetworkFailure { .. }
                | ErrorTaxonomy::Timeout { .. }
                | ErrorTaxonomy::QobuzPreviewPayload { .. }
        )
    }

    pub fn retry_delay_sec(&self) -> u64 {
        match self {
            ErrorTaxonomy::RateLimited {
                retry_after_sec, ..
            } => retry_after_sec.unwrap_or(30),
            ErrorTaxonomy::TemporaryNetworkFailure { .. } => 3,
            ErrorTaxonomy::Timeout { .. } => 5,
            ErrorTaxonomy::AuthRefreshable { .. } => 1,
            // Provider/account alternation has its own bounded policy in the caller;
            // allow only a single later queue retry, not a transport-style loop.
            ErrorTaxonomy::QobuzPreviewPayload { .. } => 1,
            _ => 0,
        }
    }

    pub fn max_attempts(&self) -> u32 {
        match self {
            ErrorTaxonomy::TemporaryNetworkFailure { .. } => 3,
            ErrorTaxonomy::Timeout { .. } => 2,
            ErrorTaxonomy::RateLimited { .. } => 3,
            ErrorTaxonomy::AuthRefreshable { .. } => 2,
            _ => 1,
        }
    }

    pub fn requires_user_action(&self) -> bool {
        matches!(
            self,
            ErrorTaxonomy::AuthInvalid { .. }
                | ErrorTaxonomy::EntitlementDenied { .. }
                | ErrorTaxonomy::RegionRestricted { .. }
                | ErrorTaxonomy::IdentityConflict { .. }
        )
    }

    pub fn is_terminal(&self) -> bool {
        !self.is_retryable()
    }

    pub fn ui_message(&self) -> String {
        match self {
            ErrorTaxonomy::AuthInvalid { message } => {
                format!("Authentication invalid: {}", message)
            }
            ErrorTaxonomy::AuthRefreshable { message } => {
                format!("Refreshing session: {}", message)
            }
            ErrorTaxonomy::EntitlementDenied { provider, reason } => {
                format!("Access denied on {}: {}", provider, reason)
            }
            ErrorTaxonomy::RejectedQuality {
                requested,
                obtained,
                reason,
            } => format!(
                "Quality {} rejected (obtained {}): {}",
                requested, obtained, reason
            ),
            ErrorTaxonomy::RegionRestricted { provider, country } => {
                format!("Content unavailable in {} on {}", country, provider)
            }
            ErrorTaxonomy::UnavailableFromProvider {
                provider,
                item_id,
                reason,
            } => format!("Item {} unavailable on {}: {}", item_id, provider, reason),
            ErrorTaxonomy::RateLimited {
                provider,
                retry_after_sec,
            } => format!(
                "Rate limit on {}, wait {}s",
                provider,
                retry_after_sec.unwrap_or(30)
            ),
            ErrorTaxonomy::TemporaryNetworkFailure { message, .. } => {
                format!("Network error: {}", message)
            }
            ErrorTaxonomy::Timeout {
                endpoint,
                elapsed_ms,
            } => format!("Timeout after {}ms on {}", elapsed_ms, endpoint),
            ErrorTaxonomy::MalformedProviderPayload {
                provider,
                field,
                reason,
            } => format!("Malformed {} from {}: {}", field, provider, reason),
            ErrorTaxonomy::QobuzPreviewPayload {
                requested_format,
                obtained_format,
                reason,
            } => format!(
                "QobuzPreviewPayload: Qobuz delivered {} instead of requested {}: {}",
                obtained_format, requested_format, reason
            ),
            ErrorTaxonomy::IdentityConflict {
                field,
                existing_value,
                conflicting_value,
            } => format!(
                "Conflict on {}: existing '{}' vs candidate '{}'",
                field, existing_value, conflicting_value
            ),
            ErrorTaxonomy::MetadataResolutionFailed { query, reason, .. } => {
                format!("Metadata failed for {}: {}", query, reason)
            }
            ErrorTaxonomy::AudioValidationFailed { format, reason } => {
                format!("Invalid {} audio: {}", format, reason)
            }
            ErrorTaxonomy::TaggingFailed { stage, reason } => {
                format!("Tagging error in {}: {}", stage, reason)
            }
            ErrorTaxonomy::FilesystemFailed { path, reason } => {
                format!("Disk error at {}: {}", path, reason)
            }
            ErrorTaxonomy::DatabaseFailed { operation, reason } => {
                format!("Database error during {}: {}", operation, reason)
            }
            ErrorTaxonomy::RepairInputChanged { reason } => {
                format!("Repair input changed: {}", reason)
            }
            ErrorTaxonomy::Cancelled { reason } => format!("Operation cancelled: {}", reason),
        }
    }
}

/// Detailed reasons for authentication requirements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiresAuthReason {
    NoCredentialsStored,
    TokenExpired,
    InvalidPayload,
    DeviceCodePending,
    Unauthorized(String),
}

impl std::fmt::Display for RequiresAuthReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequiresAuthReason::NoCredentialsStored => write!(f, "No active credentials stored"),
            RequiresAuthReason::TokenExpired => {
                write!(f, "User token has expired and refresh failed")
            }
            RequiresAuthReason::InvalidPayload => {
                write!(f, "Token payload invalid for requested endpoint")
            }
            RequiresAuthReason::DeviceCodePending => {
                write!(f, "OAuth device code authorization pending")
            }
            RequiresAuthReason::Unauthorized(msg) => write!(f, "Unauthorized: {}", msg),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qobuz_preview_taxonomy_is_retryable_but_not_auth() {
        let preview = ErrorTaxonomy::QobuzPreviewPayload {
            requested_format: "FLAC format_id=6".to_string(),
            obtained_format: "MP3".to_string(),
            reason: "short sample".to_string(),
        };
        assert!(preview.is_retryable());
        assert!(!preview.is_terminal());
        assert!(!preview.requires_user_action());
        assert_eq!(preview.max_attempts(), 1);
        assert!(preview.ui_message().starts_with("QobuzPreviewPayload:"));
        let serialized = serde_json::to_string(&preview).unwrap();
        assert!(serialized.contains("qobuz_preview_payload"));
        assert_eq!(
            serde_json::from_str::<ErrorTaxonomy>(&serialized).unwrap(),
            preview
        );
        assert!(!ErrorTaxonomy::MalformedProviderPayload {
            provider: "qobuz".to_string(),
            field: "unknown".to_string(),
            reason: "other".to_string(),
        }
        .is_retryable());
    }

    #[test]
    fn test_error_taxonomy_and_retryability() {
        let auth_err = PipelineError::RequiresAuth(RequiresAuthReason::TokenExpired);
        assert!(!auth_err.is_retryable());
        assert!(matches!(
            auth_err,
            PipelineError::RequiresAuth(_) | PipelineError::PlaybackUnauthorized { .. }
        ));

        let playback_err = PipelineError::PlaybackUnauthorized {
            provider: "tidal".to_string(),
            http_status: 401,
            sub_status: Some("11002".to_string()),
            message: "Token has invalid payload".to_string(),
        };
        assert!(!playback_err.is_retryable());
        assert!(matches!(
            playback_err,
            PipelineError::RequiresAuth(_) | PipelineError::PlaybackUnauthorized { .. }
        ));

        let quality_err = PipelineError::RejectedQuality {
            requested: "24-192".to_string(),
            obtained: "320".to_string(),
            reason: "Lossy downgrade rejected".to_string(),
        };
        assert!(!quality_err.is_retryable());
        assert!(!matches!(
            quality_err,
            PipelineError::RequiresAuth(_) | PipelineError::PlaybackUnauthorized { .. }
        ));

        let unresolved_err = PipelineError::TrackUnresolved {
            provider: "tidal".to_string(),
            query: "Unknown Track".to_string(),
        };
        assert!(!unresolved_err.is_retryable());
        assert!(!matches!(
            unresolved_err,
            PipelineError::RequiresAuth(_) | PipelineError::PlaybackUnauthorized { .. }
        ));

        let net_err = PipelineError::NetworkError {
            provider: "tidal".to_string(),
            endpoint: "playbackinfopostpaywall".to_string(),
            message: "Connection timed out".to_string(),
        };
        assert!(net_err.is_retryable());
        assert!(!matches!(
            net_err,
            PipelineError::RequiresAuth(_) | PipelineError::PlaybackUnauthorized { .. }
        ));
    }

    #[test]
    fn test_error_taxonomy_comprehensive() {
        let auth_inv = ErrorTaxonomy::AuthInvalid {
            message: "Token revoked".to_string(),
        };
        assert!(!auth_inv.is_retryable());
        // Only AuthInvalid invalidates stored credentials.
        assert!(matches!(auth_inv, ErrorTaxonomy::AuthInvalid { .. }));
        assert!(auth_inv.requires_user_action());

        let rate_lim = ErrorTaxonomy::RateLimited {
            provider: "spotify".to_string(),
            retry_after_sec: Some(45),
        };
        assert!(rate_lim.is_retryable());
        assert_eq!(rate_lim.retry_delay_sec(), 45);
        assert_eq!(rate_lim.max_attempts(), 3);
        assert!(!matches!(rate_lim, ErrorTaxonomy::AuthInvalid { .. }));

        let timeout = ErrorTaxonomy::Timeout {
            endpoint: "api.tidal.com".to_string(),
            elapsed_ms: 10000,
        };
        assert!(timeout.is_retryable());
        assert_eq!(timeout.retry_delay_sec(), 5);

        let rejected_q = ErrorTaxonomy::RejectedQuality {
            requested: "Lossless".to_string(),
            obtained: "AAC".to_string(),
            reason: "Strict lossless policy".to_string(),
        };
        assert!(!rejected_q.is_retryable());
        assert!(rejected_q.is_terminal());
    }

    #[test]
    fn error_taxonomy_retry_policy_is_explicit() {
        let timeout = ErrorTaxonomy::Timeout {
            endpoint: "api".to_string(),
            elapsed_ms: 10,
        };
        assert_eq!(timeout.max_attempts(), 2);
        assert_eq!(timeout.retry_delay_sec(), 5);

        let network = ErrorTaxonomy::TemporaryNetworkFailure {
            endpoint: "api".to_string(),
            message: "down".to_string(),
        };
        assert_eq!(network.max_attempts(), 3);
        assert_eq!(network.retry_delay_sec(), 3);

        let rate = ErrorTaxonomy::RateLimited {
            provider: "tidal".to_string(),
            retry_after_sec: None,
        };
        assert_eq!(rate.max_attempts(), 3);
        assert_eq!(rate.retry_delay_sec(), 30);
        let rate_after = ErrorTaxonomy::RateLimited {
            provider: "tidal".to_string(),
            retry_after_sec: Some(7),
        };
        assert_eq!(rate_after.retry_delay_sec(), 7);

        let auth = ErrorTaxonomy::AuthRefreshable {
            message: "expired".to_string(),
        };
        assert_eq!(auth.max_attempts(), 2);
        assert_eq!(auth.retry_delay_sec(), 1);

        let preview = ErrorTaxonomy::QobuzPreviewPayload {
            requested_format: "flac".to_string(),
            obtained_format: "mp3".to_string(),
            reason: "preview".to_string(),
        };
        assert_eq!(preview.retry_delay_sec(), 1);

        // Everything else is a single attempt with no delay.
        let other = ErrorTaxonomy::Cancelled {
            reason: "user".to_string(),
        };
        assert_eq!(other.max_attempts(), 1);
        assert_eq!(other.retry_delay_sec(), 0);
    }

    #[test]
    fn requires_auth_reason_has_a_human_message() {
        for reason in [
            RequiresAuthReason::NoCredentialsStored,
            RequiresAuthReason::TokenExpired,
            RequiresAuthReason::InvalidPayload,
            RequiresAuthReason::DeviceCodePending,
            RequiresAuthReason::Unauthorized("token".to_string()),
        ] {
            assert!(!reason.to_string().is_empty(), "{reason:?}");
        }
        assert_eq!(
            RequiresAuthReason::TokenExpired.to_string(),
            "User token has expired and refresh failed"
        );
    }

    #[test]
    fn error_taxonomy_ui_message_renders_the_user_facing_text() {
        assert_eq!(
            ErrorTaxonomy::Cancelled {
                reason: "user".to_string()
            }
            .ui_message(),
            "Operation cancelled: user"
        );
        assert_eq!(
            ErrorTaxonomy::Timeout {
                endpoint: "api".to_string(),
                elapsed_ms: 1500
            }
            .ui_message(),
            "Timeout after 1500ms on api"
        );
        assert_eq!(
            ErrorTaxonomy::RateLimited {
                provider: "tidal".to_string(),
                retry_after_sec: None
            }
            .ui_message(),
            "Rate limit on tidal, wait 30s"
        );
    }
}
