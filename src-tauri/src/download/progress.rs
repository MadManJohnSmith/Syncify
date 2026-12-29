// Progress tracking for downloads

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Instant;

/// Download status
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    /// Waiting in queue
    Queued,
    /// Searching for track on services
    Searching,
    /// Downloading audio file
    Downloading,
    /// Embedding metadata and artwork
    Finalizing,
    /// Download complete
    Complete,
    /// Download failed
    Failed,
    /// Download cancelled by user
    Cancelled,
}

/// Progress information for a download
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub item_id: String,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub percent: Option<f32>,
    pub status: DownloadStatus,
    pub service: Option<String>,
    pub message: Option<String>,
    #[serde(default)]
    pub instant_kbps: f64,
    #[serde(default)]
    pub average_kbps: f64,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub terminal: bool,
}

impl DownloadProgress {
    pub fn new(item_id: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: Some(0.0),
            status: DownloadStatus::Queued,
            service: None,
            message: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "queued".to_string(),
            terminal: false,
        }
    }

    pub fn searching(item_id: &str, service: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: Some(0.0),
            status: DownloadStatus::Searching,
            service: Some(service.to_string()),
            message: Some(format!("Searching on {}", service)),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "searching".to_string(),
            terminal: false,
        }
    }

    pub fn downloading(item_id: &str, service: &str, bytes: u64, total: u64) -> Self {
        let (total_opt, percent_opt) = if total > 0 {
            (
                Some(total),
                Some(((bytes as f32 / total as f32) * 100.0).min(100.0)),
            )
        } else {
            (None, None)
        };
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: bytes,
            bytes_total: total,
            total_bytes: total_opt,
            percent: percent_opt,
            status: DownloadStatus::Downloading,
            service: Some(service.to_string()),
            message: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "downloading".to_string(),
            terminal: false,
        }
    }

    pub fn downloading_bytes(
        item_id: &str,
        service: &str,
        bytes: u64,
        total_opt: Option<u64>,
        instant_kbps: f64,
        avg_kbps: f64,
    ) -> Self {
        let percent_opt = total_opt.and_then(|tot| {
            if tot > 0 {
                Some(((bytes as f32 / tot as f32) * 100.0).min(100.0))
            } else {
                None
            }
        });
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: bytes,
            bytes_total: total_opt.unwrap_or(0),
            total_bytes: total_opt,
            percent: percent_opt,
            status: DownloadStatus::Downloading,
            service: Some(service.to_string()),
            message: None,
            instant_kbps,
            average_kbps: avg_kbps,
            phase: "downloading".to_string(),
            terminal: false,
        }
    }

    pub fn finalizing(item_id: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: Some(100.0),
            status: DownloadStatus::Finalizing,
            service: None,
            message: Some("Embedding metadata...".to_string()),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "finalizing".to_string(),
            terminal: false,
        }
    }

    pub fn complete(item_id: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: Some(100.0),
            status: DownloadStatus::Complete,
            service: None,
            message: None,
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "complete".to_string(),
            terminal: true,
        }
    }

    pub fn failed(item_id: &str, error: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: None,
            status: DownloadStatus::Failed,
            service: None,
            message: Some(error.to_string()),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "failed".to_string(),
            terminal: true,
        }
    }

    pub fn cancelled(item_id: &str) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: None,
            status: DownloadStatus::Cancelled,
            service: None,
            message: Some("Download cancelled by user".to_string()),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: "cancelled".to_string(),
            terminal: true,
        }
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn phase_update(
        item_id: &str,
        service: Option<&str>,
        phase: DownloadPhase,
        message: Option<&str>,
    ) -> Self {
        Self {
            item_id: item_id.to_string(),
            bytes_downloaded: 0,
            bytes_total: 0,
            total_bytes: None,
            percent: None,
            status: match phase {
                DownloadPhase::Completed => DownloadStatus::Complete,
                DownloadPhase::Failed => DownloadStatus::Failed,
                DownloadPhase::Cancelled => DownloadStatus::Cancelled,
                _ => DownloadStatus::Downloading,
            },
            service: service.map(|s| s.to_string()),
            message: message.map(|m| m.to_string()),
            instant_kbps: 0.0,
            average_kbps: 0.0,
            phase: phase.as_str().to_string(),
            terminal: matches!(
                phase,
                DownloadPhase::Completed | DownloadPhase::Failed | DownloadPhase::Cancelled
            ),
        }
    }
}

/// Helper to track byte-level streaming telemetry with throttling and throughput calculation
pub struct ByteStreamTracker {
    pub item_id: String,
    pub service: String,
    pub total_bytes: Option<u64>,
    pub start_time: Instant,
    pub last_sample_time: Instant,
    pub last_sample_bytes: u64,
    pub last_emit_time: Instant,
    pub last_instant_kbps: f64,
    pub throttle_duration: std::time::Duration,
}

impl ByteStreamTracker {
    pub fn new(item_id: &str, service: &str, total_bytes: Option<u64>) -> Self {
        let now = Instant::now();
        Self {
            item_id: item_id.to_string(),
            service: service.to_string(),
            total_bytes,
            start_time: now,
            last_sample_time: now,
            last_sample_bytes: 0,
            last_emit_time: now,
            last_instant_kbps: 0.0,
            throttle_duration: std::time::Duration::from_millis(250), // 4 updates/sec max
        }
    }

    /// Process chunk reception, calculate instant/average throughput, and return progress if throttle window elapsed
    pub fn on_bytes(&mut self, current_downloaded: u64, force: bool) -> Option<DownloadProgress> {
        let now = Instant::now();
        let elapsed_total = now.duration_since(self.start_time).as_secs_f64();
        let average_kbps = if elapsed_total > 0.001 {
            (current_downloaded as f64 / 1024.0) / elapsed_total
        } else {
            0.0
        };

        let sample_elapsed = now.duration_since(self.last_sample_time).as_secs_f64();
        if sample_elapsed >= 0.25 {
            let delta_bytes = current_downloaded.saturating_sub(self.last_sample_bytes);
            self.last_instant_kbps = (delta_bytes as f64 / 1024.0) / sample_elapsed;
            self.last_sample_time = now;
            self.last_sample_bytes = current_downloaded;
        }

        let time_since_last_emit = now.duration_since(self.last_emit_time);
        if force || time_since_last_emit >= self.throttle_duration {
            self.last_emit_time = now;
            Some(DownloadProgress::downloading_bytes(
                &self.item_id,
                &self.service,
                current_downloaded,
                self.total_bytes,
                self.last_instant_kbps,
                average_kbps,
            ))
        } else {
            None
        }
    }
}

/// Result of a successful download
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadResult {
    pub file_path: String,
    pub bit_depth: i32,
    pub sample_rate: i32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub release_date: Option<String>,
    pub track_number: i32,
    pub disc_number: i32,
    /// ISRC for tagging; it may come from the request or the catalogue.
    pub isrc: Option<String>,
    /// ISRC the provider API reported for the delivered item (#664). `None`
    /// means unknown: the delivery gate never takes the request's own value as
    /// proof of what was delivered.
    #[serde(default)]
    pub item_isrc: Option<String>,
    /// Duration the provider API reported for the delivered item, in seconds.
    /// `None` means unknown.
    #[serde(default)]
    pub item_duration_secs: Option<f64>,
    /// Release of the delivered item according to the provider API.
    #[serde(default)]
    pub item_release_id: Option<String>,
    #[serde(default)]
    pub item_release_kind: crate::download::resolver::ReleaseKind,
    /// Provider item the adapter actually fetched, when it knows it (#939).
    /// It can differ from `effective_service_track_id`, which carries the
    /// routed request: an adapter may swap a locked item for a verified
    /// replacement. `None` means the adapter did not say.
    #[serde(default)]
    pub item_service_track_id: Option<String>,
    pub service: String,
    #[serde(default)]
    pub origin_service: Option<String>,
    #[serde(default)]
    pub origin_service_track_id: Option<String>,
    #[serde(default)]
    pub effective_service: Option<String>,
    #[serde(default)]
    pub effective_service_track_id: Option<String>,
    #[serde(default)]
    pub fallback_reason: Option<String>,
    #[serde(default)]
    pub match_method: Option<String>,
    #[serde(default)]
    pub match_confidence: Option<f64>,
    #[serde(default)]
    pub phase_timings: Option<DownloadPhaseTimings>,
    #[serde(default)]
    pub quality_decision: Option<syncify_core_domain::quality::QualityDecision>,
    #[serde(default)]
    pub channels: Option<i32>,
    #[serde(default)]
    pub bitrate: Option<i32>,
    /// D05 (#117): id de la cuenta que ENTREGÓ esta descarga, propagado desde
    /// `ProviderDelivery.account_id`. El ledger `downloads.account_id` lo
    /// persiste para auditar el enrutado; `None` en rutas sin cuenta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Ficheros que debían acompañar al audio y no se pudieron guardar, un
    /// mensaje por fichero (#660). La entrega vale igual.
    #[serde(default)]
    pub unsaved_files: Vec<String>,
    /// Instantánea física de esta entrega. Es memoria interna, no parte del
    /// contrato serializado: calidad, gateway y worker reutilizan la misma
    /// inspección en vez de releer el fichero por resultado (DLX-03).
    #[serde(skip)]
    pub physical_audio: Option<crate::download::audio_inspector::PhysicalAudioMetadata>,
    /// Silencio digital quitado de los bordes (ADR-0030). `None`: no se sabe,
    /// es de una versión que recortaba sin anotarlo.
    #[serde(default)]
    pub edge_trim: Option<syncify_flac_writer::silence_trim::TrimmedEdges>,
}

/// Download Phase state machine according to strict contract
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "PascalCase")]
pub enum DownloadPhase {
    QueueWait,
    Auth,
    ResolveStream,
    Transfer,
    ValidateAudio,
    EnrichMetadata,
    ResolveLyrics,
    ResolveCover,
    Tagging,
    Promotion,
    Persisting,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadPhase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::QueueWait => "QueueWait",
            Self::Auth => "Auth",
            Self::ResolveStream => "ResolveStream",
            Self::Transfer => "Transfer",
            Self::ValidateAudio => "ValidateAudio",
            Self::EnrichMetadata => "EnrichMetadata",
            Self::ResolveLyrics => "ResolveLyrics",
            Self::ResolveCover => "ResolveCover",
            Self::Tagging => "Tagging",
            Self::Promotion => "Promotion",
            Self::Persisting => "Persisting",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

impl std::fmt::Display for DownloadPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Chronological record of an individual download phase execution
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DownloadPhaseRecord {
    pub phase: DownloadPhase,
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
}

/// Cache hit report across auxiliary enrichment pipelines
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CacheHitReport {
    #[serde(default)]
    pub lyrics_hit: bool,
    #[serde(default)]
    pub cover_hit: bool,
    #[serde(default)]
    pub metadata_hit: bool,
}

fn default_transfer_source() -> String {
    "network".to_string()
}

/// Detailed benchmark phase timings for download execution
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DownloadPhaseTimings {
    #[serde(default)]
    pub queue_wait_ms: u64,
    #[serde(default)]
    pub auth_ms: u64,
    #[serde(default)]
    pub resolve_stream_ms: u64,
    #[serde(default)]
    pub transfer_ms: u64,
    pub stream_duration_ms: u64,
    #[serde(default)]
    pub validate_audio_ms: u64,
    #[serde(default)]
    pub metadata_duration_ms: u64,
    #[serde(default)]
    pub lyrics_duration_ms: u64,
    #[serde(default)]
    pub cover_duration_ms: u64,
    #[serde(default)]
    pub tagging_duration_ms: u64,
    #[serde(default)]
    pub promotion_duration_ms: u64,
    #[serde(default)]
    pub persisting_duration_ms: u64,
    pub total_duration_ms: u64,
    #[serde(default = "default_transfer_source")]
    pub transfer_source: String,
    #[serde(default)]
    pub bytes_transferred: u64,
    #[serde(default)]
    pub throughput_mibps: f64,
    #[serde(default)]
    pub cache_hits: CacheHitReport,
    #[serde(default)]
    pub phases: Vec<DownloadPhaseRecord>,
}

/// Helper to track phases monotonically and generate verified telemetry
pub struct DownloadPhaseTracker {
    pub origin_instant: Instant,
    pub current_phase: Option<(DownloadPhase, Instant)>,
    pub phases: Vec<DownloadPhaseRecord>,
    pub queue_wait_ms: u64,
    pub auth_ms: u64,
    pub resolve_stream_ms: u64,
    pub transfer_ms: u64,
    pub validate_audio_ms: u64,
    pub metadata_duration_ms: u64,
    pub lyrics_duration_ms: u64,
    pub cover_duration_ms: u64,
    pub tagging_duration_ms: u64,
    pub promotion_duration_ms: u64,
    pub persisting_duration_ms: u64,
    pub transfer_source: String,
    pub bytes_transferred: u64,
    pub cache_hits: CacheHitReport,
}

impl Default for DownloadPhaseTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadPhaseTracker {
    pub fn new() -> Self {
        Self {
            origin_instant: Instant::now(),
            current_phase: None,
            phases: Vec::new(),
            queue_wait_ms: 0,
            auth_ms: 0,
            resolve_stream_ms: 0,
            transfer_ms: 0,
            validate_audio_ms: 0,
            metadata_duration_ms: 0,
            lyrics_duration_ms: 0,
            cover_duration_ms: 0,
            tagging_duration_ms: 0,
            promotion_duration_ms: 0,
            persisting_duration_ms: 0,
            transfer_source: "network".to_string(),
            bytes_transferred: 0,
            cache_hits: CacheHitReport::default(),
        }
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn with_queue_wait(queue_wait_ms: u64) -> Self {
        let mut tracker = Self::new();
        tracker.queue_wait_ms = queue_wait_ms;
        if queue_wait_ms > 0 {
            tracker.phases.push(DownloadPhaseRecord {
                phase: DownloadPhase::QueueWait,
                start_ms: 0,
                end_ms: queue_wait_ms,
                duration_ms: queue_wait_ms,
            });
        }
        tracker
    }

    pub fn start_phase(&mut self, phase: DownloadPhase) {
        let now = Instant::now();
        if let Some((prev_phase, prev_start)) = self.current_phase.take() {
            let elapsed_ms = now.duration_since(prev_start).as_millis() as u64;
            let start_offset = prev_start.duration_since(self.origin_instant).as_millis() as u64;
            let end_offset = now.duration_since(self.origin_instant).as_millis() as u64;

            self.record_phase_duration(prev_phase, elapsed_ms);
            self.phases.push(DownloadPhaseRecord {
                phase: prev_phase,
                start_ms: start_offset,
                end_ms: end_offset,
                duration_ms: elapsed_ms,
            });
        }
        self.current_phase = Some((phase, now));
    }

    pub fn end_current_phase(&mut self) {
        let now = Instant::now();
        if let Some((prev_phase, prev_start)) = self.current_phase.take() {
            let elapsed_ms = now.duration_since(prev_start).as_millis() as u64;
            let start_offset = prev_start.duration_since(self.origin_instant).as_millis() as u64;
            let end_offset = now.duration_since(self.origin_instant).as_millis() as u64;

            self.record_phase_duration(prev_phase, elapsed_ms);
            self.phases.push(DownloadPhaseRecord {
                phase: prev_phase,
                start_ms: start_offset,
                end_ms: end_offset,
                duration_ms: elapsed_ms,
            });
        }
    }

    fn record_phase_duration(&mut self, phase: DownloadPhase, dur_ms: u64) {
        match phase {
            DownloadPhase::QueueWait => self.queue_wait_ms = self.queue_wait_ms.max(dur_ms),
            DownloadPhase::Auth => self.auth_ms += dur_ms,
            DownloadPhase::ResolveStream => self.resolve_stream_ms += dur_ms,
            DownloadPhase::Transfer => {
                // If bytes transferred > 0, ensure transfer duration is strictly > 0 ms
                let final_dur = if self.bytes_transferred > 0 && dur_ms == 0 {
                    1
                } else {
                    dur_ms
                };
                self.transfer_ms += final_dur;
            }
            DownloadPhase::ValidateAudio => self.validate_audio_ms += dur_ms,
            DownloadPhase::EnrichMetadata => self.metadata_duration_ms += dur_ms,
            DownloadPhase::ResolveLyrics => self.lyrics_duration_ms += dur_ms,
            DownloadPhase::ResolveCover => self.cover_duration_ms += dur_ms,
            DownloadPhase::Tagging => self.tagging_duration_ms += dur_ms,
            DownloadPhase::Promotion => self.promotion_duration_ms += dur_ms,
            DownloadPhase::Persisting => self.persisting_duration_ms += dur_ms,
            _ => {}
        }
    }

    pub fn set_transfer_metrics(&mut self, bytes: u64, source: &str) {
        self.bytes_transferred = bytes;
        self.transfer_source = source.to_string();
    }

    pub fn set_cache_hits(&mut self, lyrics: bool, cover: bool, metadata: bool) {
        self.cache_hits = CacheHitReport {
            lyrics_hit: lyrics,
            cover_hit: cover,
            metadata_hit: metadata,
        };
    }

    pub fn finish_completed(&mut self) -> DownloadPhaseTimings {
        self.start_phase(DownloadPhase::Completed);
        self.end_current_phase();

        let total_wall_ms = self.origin_instant.elapsed().as_millis() as u64 + self.queue_wait_ms;
        let effective_transfer_ms = if self.bytes_transferred > 0 && self.transfer_ms == 0 {
            1
        } else {
            self.transfer_ms
        };

        let throughput_mibps = if effective_transfer_ms > 0 && self.bytes_transferred > 0 {
            let mib = self.bytes_transferred as f64 / 1_048_576.0;
            let sec = effective_transfer_ms as f64 / 1000.0;
            mib / sec
        } else {
            0.0
        };

        DownloadPhaseTimings {
            queue_wait_ms: self.queue_wait_ms,
            auth_ms: self.auth_ms,
            resolve_stream_ms: self.resolve_stream_ms,
            transfer_ms: effective_transfer_ms,
            stream_duration_ms: effective_transfer_ms,
            validate_audio_ms: self.validate_audio_ms,
            metadata_duration_ms: self.metadata_duration_ms,
            lyrics_duration_ms: self.lyrics_duration_ms,
            cover_duration_ms: self.cover_duration_ms,
            tagging_duration_ms: self.tagging_duration_ms,
            promotion_duration_ms: self.promotion_duration_ms,
            persisting_duration_ms: self.persisting_duration_ms,
            total_duration_ms: total_wall_ms.max(
                self.queue_wait_ms
                    + self.auth_ms
                    + self.resolve_stream_ms
                    + effective_transfer_ms
                    + self.validate_audio_ms
                    + self.metadata_duration_ms
                    + self.lyrics_duration_ms
                    + self.cover_duration_ms
                    + self.tagging_duration_ms
                    + self.promotion_duration_ms
                    + self.persisting_duration_ms,
            ),
            transfer_source: self.transfer_source.clone(),
            bytes_transferred: self.bytes_transferred,
            throughput_mibps,
            cache_hits: self.cache_hits.clone(),
            phases: self.phases.clone(),
        }
    }
}

/// Global progress calculation state with stable denominator
#[cfg(any(test, feature = "test-helpers"))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueueGlobalProgress {
    pub total_selected: usize,
    pub preflight_excluded: usize,
    pub initial_eligible_total: usize,
    pub pending: usize,
    pub active: usize,
    pub completed: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub skipped: usize,
    pub active_fraction: f64,
    pub progress_percent: f64,
    pub transfer_throughput_bps: f64,
    pub eta_seconds: Option<u64>,
}

#[cfg(any(test, feature = "test-helpers"))]
impl QueueGlobalProgress {
    pub fn compute(
        total_selected: usize,
        preflight_excluded: usize,
        initial_eligible_total: usize,
        pending: usize,
        active: usize,
        completed: usize,
        failed: usize,
        cancelled: usize,
        skipped: usize,
        active_fraction: f64,
        real_transfer_throughput_bps: f64,
        remaining_bytes: u64,
    ) -> Self {
        let progress_percent = if initial_eligible_total == 0 {
            if total_selected > 0 {
                100.0
            } else {
                0.0
            }
        } else {
            let numerator = (completed as f64)
                + (failed as f64)
                + (skipped as f64)
                + active_fraction.clamp(0.0, active as f64);
            ((numerator / (initial_eligible_total as f64)) * 100.0).clamp(0.0, 100.0)
        };

        let eta_seconds = if active == 0 && pending == 0 {
            Some(0)
        } else if real_transfer_throughput_bps > 0.0 && remaining_bytes > 0 {
            Some((remaining_bytes as f64 / real_transfer_throughput_bps).ceil() as u64)
        } else {
            None
        };

        Self {
            total_selected,
            preflight_excluded,
            initial_eligible_total,
            pending,
            active,
            completed,
            failed,
            cancelled,
            skipped,
            active_fraction,
            progress_percent,
            transfer_throughput_bps: real_transfer_throughput_bps,
            eta_seconds,
        }
    }
}

/// Sidecar policy, independent of embedded FLAC artwork and lyrics.
/// Missing fields preserve the historical sidecar-generating behaviour.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactPolicy {
    pub lyrics_lrc: bool,
    pub cover_art: bool,
    pub animated_cover: bool,
    /// #623: opt-in embed of the animated WebP as the FLAC CoverFront block.
    /// Independent of the animated sidecar above; default off.
    pub embed_animated_cover: bool,
    /// ADR-0032: how animated and static covers coexist when `embed_animated_cover`
    /// is enabled. Default: `AnimatedInStaticOut` (Symfonium-compatible).
    pub animated_cover_coexistence: crate::download::cover_embed::AnimatedCoverCoexistence,
    pub booklet: bool,
    pub artist_sidecars: bool,
    /// #760: no escribir el `.lrc` aparte cuando la letra ya quedó incrustada
    /// en el audio. Apagado por defecto: comportamiento histórico.
    pub skip_lrc_when_lyrics_embedded: bool,
    /// #760: no guardar `cover.jpg` aparte cuando la portada ya quedó
    /// incrustada en el audio. Apagado por defecto: comportamiento histórico.
    pub skip_cover_when_embedded: bool,
}

impl Default for ArtifactPolicy {
    fn default() -> Self {
        Self {
            lyrics_lrc: true,
            cover_art: true,
            animated_cover: true,
            embed_animated_cover: false,
            animated_cover_coexistence:
                crate::download::cover_embed::AnimatedCoverCoexistence::AnimatedInStaticOut,
            booklet: true,
            artist_sidecars: true,
            skip_lrc_when_lyrics_embedded: false,
            skip_cover_when_embedded: false,
        }
    }
}

impl ArtifactPolicy {
    /// #760: `true` si el `.lrc` separado sobra porque el ajuste está activo y
    /// la letra ya está en las etiquetas del audio ya verificado. Si la
    /// incrustación no se produjo (sin letra, MP3, etiqueta desactivada), el
    /// sidecar sigue siendo la única copia y no se omite.
    pub fn lrc_redundant(&self, lyrics_embedded: bool) -> bool {
        self.skip_lrc_when_lyrics_embedded && lyrics_embedded
    }

    /// #760 + ADR-0032: whether `cover.jpg` is redundant because a static cover
    /// is already embedded inside the audio file.
    ///
    /// When animated cover embedding is active in `AnimatedInStaticOut` mode,
    /// the FLAC carries ONLY the animated WebP so `cover.jpg` is the sole static
    /// cover (required by Symfonium) and is NEVER suppressed by
    /// `skip_cover_when_embedded`. If the user explicitly disabled `cover_art`
    /// (`dl_generate_cover_art = false`), `without_embedded_duplicates` still
    /// leaves `effective.cover_art = false`.
    pub fn cover_redundant(&self, cover_embedded: bool) -> bool {
        self.cover_redundant_for(
            cover_embedded,
            self.animated_cover && self.embed_animated_cover,
        )
    }

    /// Exact variant when the caller knows whether the embedded CoverFront was
    /// actually animated (`true`) or static (`false`).
    pub fn cover_redundant_for(&self, cover_embedded: bool, embedded_is_animated: bool) -> bool {
        if !self.skip_cover_when_embedded || !cover_embedded {
            return false;
        }
        if embedded_is_animated
            && self.animated_cover_coexistence
                == crate::download::cover_embed::AnimatedCoverCoexistence::AnimatedInStaticOut
        {
            return false;
        }
        true
    }

    /// Política efectiva tras saber qué quedó incrustado: retira del permiso
    /// los sidecars redundantes (#760). El resto no cambia.
    pub fn without_embedded_duplicates(&self, lyrics_embedded: bool, cover_embedded: bool) -> Self {
        self.without_embedded_duplicates_with_cover(
            lyrics_embedded,
            cover_embedded,
            self.animated_cover && self.embed_animated_cover,
        )
    }

    /// Same as [`Self::without_embedded_duplicates`] with explicit knowledge of
    /// whether the embedded CoverFront is animated (ADR-0032).
    pub fn without_embedded_duplicates_with_cover(
        &self,
        lyrics_embedded: bool,
        cover_embedded: bool,
        embedded_is_animated: bool,
    ) -> Self {
        let mut effective = *self;
        if self.lrc_redundant(lyrics_embedded) {
            effective.lyrics_lrc = false;
        }
        if self.cover_redundant_for(cover_embedded, embedded_is_animated) {
            effective.cover_art = false;
        }
        effective
    }

    pub fn permits_sidecar(&self, name: &str) -> bool {
        if name.ends_with(".lrc") {
            self.lyrics_lrc
        } else if name == "cover.jpg" {
            self.cover_art
        } else if matches!(
            name,
            "cover.webp" | "cover.animated.webp" | "folder.webp" | "animated.webp"
        ) {
            self.animated_cover
        } else if name == "booklet.pdf" {
            self.booklet
        } else if matches!(
            name,
            "artist.nfo" | "biography.txt" | "fanart.jpg" | "artist.jpg"
        ) {
            self.artist_sidecars
        } else {
            false
        }
    }
}

/// Request to download a track with explicit source identity
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub item_id: String,
    #[serde(default)]
    pub canonical_track_id: Option<i64>,
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub operation_id: Option<String>,
    pub isrc: Option<String>,
    #[serde(default)]
    pub musicbrainz_recording_id: Option<String>,
    #[serde(default)]
    pub acoustid_fingerprint: Option<String>,
    pub spotify_id: Option<String>,
    pub service_name: Option<String>,
    pub service_track_id: Option<String>,
    pub service_album_id: Option<String>,
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub album_artist: Option<String>,
    pub duration_ms: i64,
    pub track_number: i32,
    pub disc_number: i32,
    pub total_tracks: i32,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub output_dir: String,
    pub quality: String,
    pub embed_lyrics: bool,
    pub embed_artwork: bool,
    #[serde(default)]
    pub artifact_policy: ArtifactPolicy,
    pub smart_studio_origin: bool,
    pub allow_fallback: bool,
    #[serde(default)]
    pub strict_quality: bool,
    /// WF-RES-01: la decisión única que esta petición lleva a los adaptadores.
    ///
    /// `None` significa «sin plan resuelto» (ruta ad-hoc legacy). Cuando está
    /// presente, los adaptadores ejecutan el candidato que se les da y NO pueden
    /// cambiar en silencio de cuenta, servicio, edición o calidad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_plan: Option<crate::download::DownloadPlan>,
}

impl Default for DownloadRequest {
    fn default() -> Self {
        Self {
            item_id: String::new(),
            canonical_track_id: None,
            queue_id: None,
            operation_id: None,
            isrc: None,
            musicbrainz_recording_id: None,
            acoustid_fingerprint: None,
            spotify_id: None,
            service_name: None,
            service_track_id: None,
            service_album_id: None,
            track_name: String::new(),
            artist_name: String::new(),
            album_name: String::new(),
            album_artist: None,
            duration_ms: 0,
            track_number: 1,
            disc_number: 1,
            total_tracks: 1,
            release_date: None,
            cover_url: None,
            output_dir: String::new(),
            quality: "HI_RES_LOSSLESS".to_string(),
            embed_lyrics: false,
            embed_artwork: false,
            artifact_policy: ArtifactPolicy::default(),
            smart_studio_origin: false,
            allow_fallback: false,
            strict_quality: false,
            resolution_plan: None,
        }
    }
}

impl Default for DownloadResult {
    fn default() -> Self {
        Self {
            file_path: String::new(),
            bit_depth: 16,
            sample_rate: 44100,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            release_date: None,
            track_number: 1,
            disc_number: 1,
            isrc: None,
            item_isrc: None,
            item_duration_secs: None,
            item_release_id: None,
            item_release_kind: Default::default(),
            item_service_track_id: None,
            service: String::new(),
            origin_service: None,
            origin_service_track_id: None,
            effective_service: None,
            effective_service_track_id: None,
            fallback_reason: None,
            match_method: None,
            match_confidence: None,
            phase_timings: None,
            quality_decision: None,
            channels: None,
            bitrate: None,
            account_id: None,
            unsaved_files: Vec::new(),
            physical_audio: None,
            edge_trim: None,
        }
    }
}

type ProgressEmitterFn = Arc<dyn Fn(&DownloadProgress) + Send + Sync>;

/// Global progress tracker
pub struct ProgressTracker {
    items: RwLock<HashMap<String, (DownloadProgress, Instant)>>,
    emitter: RwLock<Option<ProgressEmitterFn>>,
}

impl ProgressTracker {
    pub fn new() -> Self {
        Self {
            items: RwLock::new(HashMap::new()),
            emitter: RwLock::new(None),
        }
    }

    pub fn set_emitter<F>(&self, emitter: F)
    where
        F: Fn(&DownloadProgress) + Send + Sync + 'static,
    {
        let mut guard = match self.emitter.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(Arc::new(emitter));
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn clear_emitter(&self) {
        let mut guard = match self.emitter.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = None;
    }

    pub fn init(&self, item_id: &str) {
        let mut items = match self.items.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("ProgressTracker items lock poisoned, recovering");
                poisoned.into_inner()
            }
        };
        let p = DownloadProgress::new(item_id);
        items.insert(item_id.to_string(), (p.clone(), Instant::now()));

        let emitter_opt = match self.emitter.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if let Some(emitter) = emitter_opt {
            emitter(&p);
        }
    }

    pub fn update(&self, progress: DownloadProgress) {
        {
            let mut items = match self.items.write() {
                Ok(guard) => guard,
                Err(poisoned) => {
                    tracing::warn!("ProgressTracker items lock poisoned, recovering");
                    poisoned.into_inner()
                }
            };
            items.insert(progress.item_id.clone(), (progress.clone(), Instant::now()));
        }

        let emitter_opt = match self.emitter.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if let Some(emitter) = emitter_opt {
            emitter(&progress);
        }
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn get(&self, item_id: &str) -> Option<DownloadProgress> {
        let items = match self.items.read() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("ProgressTracker items lock poisoned, recovering");
                poisoned.into_inner()
            }
        };
        items.get(item_id).map(|(p, _)| p.clone())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn remove(&self, item_id: &str) {
        let mut items = match self.items.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("ProgressTracker items lock poisoned, recovering");
                poisoned.into_inner()
            }
        };
        items.remove(item_id);
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn clear_completed(&self) {
        let mut items = match self.items.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("ProgressTracker items lock poisoned, recovering");
                poisoned.into_inner()
            }
        };
        items.retain(|_, (p, _)| {
            p.status != DownloadStatus::Complete && p.status != DownloadStatus::Failed
        });
    }
}

impl Default for ProgressTracker {
    fn default() -> Self {
        Self::new()
    }
}

pub static PROGRESS_TRACKER: LazyLock<ProgressTracker> = LazyLock::new(ProgressTracker::new);

#[cfg(test)]
mod tests {
    use super::*;

    /// #760: los sidecars solo se omiten si el ajuste está activo Y lo
    /// incrustado existe de verdad; si no, el sidecar es la única copia.
    #[test]
    fn redundant_sidecars_are_dropped_only_when_opted_in_and_really_embedded() {
        // Por defecto nada cambia, aunque todo esté incrustado.
        let default = ArtifactPolicy::default();
        let unchanged = default.without_embedded_duplicates(true, true);
        assert!(unchanged.lyrics_lrc && unchanged.cover_art);

        let opted_in = ArtifactPolicy {
            skip_lrc_when_lyrics_embedded: true,
            skip_cover_when_embedded: true,
            ..ArtifactPolicy::default()
        };
        let both = opted_in.without_embedded_duplicates(true, true);
        assert!(!both.permits_sidecar("song.lrc") && !both.permits_sidecar("cover.jpg"));
        // Lo demás sigue permitido.
        assert!(both.permits_sidecar("booklet.pdf") && both.permits_sidecar("cover.webp"));

        // Sin letra incrustada (p. ej. sin letra o MP3) el .lrc se conserva.
        let cover_only = opted_in.without_embedded_duplicates(false, true);
        assert!(cover_only.permits_sidecar("song.lrc") && !cover_only.permits_sidecar("cover.jpg"));
        // Sin portada incrustada la portada aparte se conserva.
        let lyrics_only = opted_in.without_embedded_duplicates(true, false);
        assert!(
            !lyrics_only.permits_sidecar("song.lrc") && lyrics_only.permits_sidecar("cover.jpg")
        );

        // Los dos ajustes son independientes.
        let only_lrc = ArtifactPolicy {
            skip_lrc_when_lyrics_embedded: true,
            ..ArtifactPolicy::default()
        };
        let effective = only_lrc.without_embedded_duplicates(true, true);
        assert!(!effective.lyrics_lrc && effective.cover_art);
    }

    #[test]
    fn artifact_policy_keeps_embedding_independent_of_sidecars() {
        let policy = ArtifactPolicy {
            lyrics_lrc: false,
            cover_art: false,
            animated_cover: false,
            embed_animated_cover: false,
            animated_cover_coexistence:
                crate::download::cover_embed::AnimatedCoverCoexistence::AnimatedInStaticOut,
            booklet: false,
            artist_sidecars: false,
            skip_lrc_when_lyrics_embedded: false,
            skip_cover_when_embedded: false,
        };
        for name in [
            "song.lrc",
            "cover.jpg",
            "cover.webp",
            "booklet.pdf",
            "artist.jpg",
        ] {
            assert!(!policy.permits_sidecar(name));
            assert!(ArtifactPolicy::default().permits_sidecar(name));
        }
        let req = DownloadRequest {
            embed_artwork: true,
            embed_lyrics: true,
            artifact_policy: policy,
            ..Default::default()
        };
        assert!(req.embed_artwork && req.embed_lyrics);
        let serialized = serde_json::to_value(&req).unwrap();
        let restored: DownloadRequest = serde_json::from_value(serialized).unwrap();
        assert!(!restored.artifact_policy.cover_art);
        let legacy: ArtifactPolicy = serde_json::from_str("{}").unwrap();
        assert!(legacy.cover_art && legacy.lyrics_lrc);
        assert_eq!(
            legacy.animated_cover_coexistence,
            crate::download::cover_embed::AnimatedCoverCoexistence::AnimatedInStaticOut
        );
    }

    #[test]
    fn animated_in_static_out_preserves_cover_jpg_even_with_skip_cover_when_embedded() {
        use crate::download::cover_embed::AnimatedCoverCoexistence;

        // Default coexistence: animated embedded inside FLAC does NOT suppress cover.jpg
        // even when skip_cover_when_embedded is enabled.
        let policy = ArtifactPolicy {
            cover_art: true,
            animated_cover: true,
            embed_animated_cover: true,
            animated_cover_coexistence: AnimatedCoverCoexistence::AnimatedInStaticOut,
            skip_cover_when_embedded: true,
            ..ArtifactPolicy::default()
        };
        assert!(policy.without_embedded_duplicates(false, true).cover_art);
        assert!(
            policy
                .without_embedded_duplicates_with_cover(false, true, true)
                .cover_art
        );
        // When an album had no animated cover (static JPEG embedded), skip_cover_when_embedded still works.
        assert!(
            !policy
                .without_embedded_duplicates_with_cover(false, true, false)
                .cover_art
        );

        // User explicitly disabled folder cover art: MUST be respected.
        let folder_disabled = ArtifactPolicy {
            cover_art: false,
            ..policy
        };
        assert!(
            !folder_disabled
                .without_embedded_duplicates_with_cover(false, true, true)
                .cover_art
        );

        // BothEmbedded mode: static cover IS inside the FLAC, so skip_cover_when_embedded applies.
        let both_embedded = ArtifactPolicy {
            animated_cover_coexistence: AnimatedCoverCoexistence::BothEmbedded,
            ..policy
        };
        assert!(
            !both_embedded
                .without_embedded_duplicates_with_cover(false, true, true)
                .cover_art
        );
    }
}
