//! Quality Classes, Stream Resolution models, and Quality Policy rules.

use serde::{Deserialize, Serialize};

/// High-level audio quality classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityClass {
    HiRes,
    Lossless,
    Lossy,
}

impl QualityClass {
    pub fn is_hires(&self) -> bool {
        matches!(self, QualityClass::HiRes)
    }

    pub fn is_lossless(&self) -> bool {
        matches!(self, QualityClass::HiRes | QualityClass::Lossless)
    }

    pub fn is_lossy(&self) -> bool {
        matches!(self, QualityClass::Lossy)
    }
}

impl std::fmt::Display for QualityClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QualityClass::HiRes => write!(f, "HiRes"),
            QualityClass::Lossless => write!(f, "Lossless"),
            QualityClass::Lossy => write!(f, "Lossy"),
        }
    }
}

/// Canonical audio format identifier enum for Hi-Res and Lossless tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormatId {
    Mp3_320,
    LosslessCd,
    HiRes96,
    HiResLossless,
}

impl FormatId {
    pub fn is_hires(&self) -> bool {
        matches!(self, FormatId::HiRes96 | FormatId::HiResLossless)
    }

    pub fn qobuz_id(&self) -> i32 {
        match self {
            FormatId::Mp3_320 => 5,
            FormatId::LosslessCd => 6,
            FormatId::HiRes96 => 7,
            FormatId::HiResLossless => 27,
        }
    }

    /// Qobuz `format_id` request parameter for this tier, as it goes on the wire.
    ///
    /// Single source of truth for the numeric mapping: `qobuz_id` and this method
    /// are asserted to agree for every variant (see `test_format_id_qobuz_wire_forms_agree`).
    pub fn qobuz_format_id(&self) -> &'static str {
        match self {
            FormatId::Mp3_320 => "5",
            FormatId::LosslessCd => "6",
            FormatId::HiRes96 => "7",
            FormatId::HiResLossless => "27",
        }
    }

    /// Parses a canonical Qobuz quality token into a format tier.
    ///
    /// Accepts both the human tokens the queue/pipeline carry (`"24-192"`,
    /// `"HI_RES_LOSSLESS"`, `"16-44.1"`, `"320KBPS"`, …) and the numeric Qobuz
    /// `format_id` values themselves. Returns `None` for anything else, so each
    /// caller keeps applying its own default instead of silently getting a tier.
    pub fn from_qobuz_quality_token(token: &str) -> Option<Self> {
        match token.trim().to_uppercase().as_str() {
            "27" | "HI_RES_LOSSLESS" | "24-192" | "24/192" => Some(FormatId::HiResLossless),
            "7" | "HI_RES" | "HIRES" | "24-96" | "24/96" => Some(FormatId::HiRes96),
            "6" | "LOSSLESS" | "16-44" | "16/44" | "16-44.1" | "16/44.1" => {
                Some(FormatId::LosslessCd)
            }
            "5" | "MP3" | "320" | "320KBPS" | "HIGH" => Some(FormatId::Mp3_320),
            _ => None,
        }
    }

    /// Downgrade cascade for this tier as Qobuz `format_id` request parameters,
    /// best quality first. Lossless tiers never include `Mp3_320` unless
    /// `allow_lossy_fallback` is set; `Mp3_320` is always the last resort.
    pub fn qobuz_cascade(&self, allow_lossy_fallback: bool) -> &'static [&'static str] {
        match (self, allow_lossy_fallback) {
            (FormatId::HiResLossless, true) => &["27", "7", "6", "5"],
            (FormatId::HiResLossless, false) => &["27", "7", "6"],
            (FormatId::HiRes96, true) => &["7", "6", "5"],
            (FormatId::HiRes96, false) => &["7", "6"],
            (FormatId::LosslessCd, true) => &["6", "5"],
            (FormatId::LosslessCd, false) => &["6"],
            (FormatId::Mp3_320, _) => &["5"],
        }
    }
}

/// Canonical audio tier classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioTier {
    Lossy,
    Lossless,
    HiRes,
}

impl AudioTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            AudioTier::Lossy => "lossy",
            AudioTier::Lossless => "lossless",
            AudioTier::HiRes => "hires",
        }
    }

    pub fn quality_class(&self) -> QualityClass {
        match self {
            AudioTier::Lossy => QualityClass::Lossy,
            AudioTier::Lossless | AudioTier::HiRes => QualityClass::Lossless,
        }
    }

    pub fn is_hires(&self) -> bool {
        matches!(self, AudioTier::HiRes)
    }

    pub fn is_lossless(&self) -> bool {
        matches!(self, AudioTier::Lossless | AudioTier::HiRes)
    }

    pub fn is_lossy(&self) -> bool {
        matches!(self, AudioTier::Lossy)
    }
}

impl std::fmt::Display for AudioTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for AudioTier {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "hires" | "hi_res" | "hi-res" | "hi_res_lossless" | "hires_lossless"
            | "high_resolution" | "max" | "24-192" | "24-96" => Ok(AudioTier::HiRes),
            "lossless" | "flac" | "cd" | "16-44" | "alac" | "wav" | "aiff" | "ape" => {
                Ok(AudioTier::Lossless)
            }
            "lossy" | "high" | "standard" | "low" | "normal" | "320" | "256" | "128" | "96"
            | "mp3" | "aac" | "ogg" | "opus" | "vorbis" | "m4a" | "wma" => Ok(AudioTier::Lossy),
            other => Err(format!("Unknown audio tier: {}", other)),
        }
    }
}

/// Canonical audio quality normalizer.
/// Maps any casing or legacy audio quality string into a canonical lowercase tier: `"lossless"`, `"hires"`, or `"lossy"`.
pub fn normalize_audio_quality(raw: &str) -> &'static str {
    match raw.trim().to_lowercase().as_str() {
        "hires" | "hi_res" | "hi-res" | "hi_res_lossless" | "hires_lossless"
        | "high_resolution" | "max" | "24-192" | "24-96" => "hires",
        "lossless" | "flac" | "cd" | "16-44" | "alac" | "wav" | "aiff" | "ape" => "lossless",
        "lossy" | "standard" | "high" | "low" | "normal" | "320" | "256" | "128" | "96" | "mp3"
        | "aac" | "ogg" | "opus" | "vorbis" | "m4a" | "wma" => "lossy",
        _ => classify_audio_tier(None, None, None, Some(raw)).as_str(),
    }
}

/// Canonical audio tier classifier based on physical audio attributes.
pub fn classify_audio_tier(
    bit_depth: Option<i32>,
    sample_rate: Option<i32>,
    bitrate: Option<i32>,
    codec: Option<&str>,
) -> AudioTier {
    let norm_codec = codec.map(|c| c.trim().to_uppercase());

    if let Some(ref c) = norm_codec {
        match c.as_str() {
            "MP3" | "AAC" | "M4A" | "OGG" | "OPUS" | "VORBIS" | "WMA" | "LOSSY" | "HIGH"
            | "STANDARD" | "LOW" | "NORMAL" | "320" | "256" | "128" | "96" => {
                return AudioTier::Lossy;
            }
            "HIRES" | "HI_RES" | "HI-RES" | "HI_RES_LOSSLESS" | "HIRES_LOSSLESS"
            | "HIGH_RESOLUTION" | "24-192" | "24-96" | "MAX" => {
                return AudioTier::HiRes;
            }
            _ => {}
        }
    }

    // Explicit bitrate without lossless indicator implies lossy compression
    if bitrate.is_some() && norm_codec.is_none() && bit_depth.is_none() {
        return AudioTier::Lossy;
    }

    let is_hires = bit_depth.is_some_and(|bd| bd > 16)
        || sample_rate.is_some_and(|sr| sr > 48000 || (sr > 48 && sr <= 384));

    if is_hires {
        return AudioTier::HiRes;
    }

    let is_lossless_codec = norm_codec.as_deref().is_some_and(|c| {
        matches!(
            c,
            "FLAC" | "ALAC" | "WAV" | "AIFF" | "APE" | "LOSSLESS" | "16-44" | "CD"
        )
    });

    let is_lossless = is_lossless_codec || bit_depth.is_some_and(|bd| bd >= 16);

    if is_lossless {
        AudioTier::Lossless
    } else {
        AudioTier::Lossy
    }
}

/// Source type of resolved audio stream.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum StreamSourceType {
    TidalOfficial,
    TidalProxy(String),
    QobuzOfficial,
    RequiresAuth,
    SourceUnavailable(String),
    Failed(String),
}

impl std::fmt::Display for StreamSourceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StreamSourceType::TidalOfficial => write!(f, "Tidal Official API"),
            StreamSourceType::TidalProxy(domain) => write!(f, "Tidal Proxy ({})", domain),
            StreamSourceType::QobuzOfficial => write!(f, "Qobuz Official API"),
            StreamSourceType::RequiresAuth => write!(f, "Requires Authentication"),
            StreamSourceType::SourceUnavailable(reason) => {
                write!(f, "Source Unavailable ({})", reason)
            }
            StreamSourceType::Failed(reason) => write!(f, "Failed ({})", reason),
        }
    }
}

/// Detailed stream resolution metrics for downloads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamResolution {
    pub url: String,
    pub source: StreamSourceType,
    pub source_name: String,
    pub requested_quality: String,
    pub obtained_quality: String,
    pub format_id_requested: String,
    pub format_id_obtained: String,
    pub quality_class_requested: QualityClass,
    pub quality_class_obtained: QualityClass,
    pub codec: String,
    pub container: String,
    pub extension: String,
    pub bit_depth: i32,
    pub sample_rate: f64,
    pub is_fallback: bool,
}

/// Canonical quality decision outcome variants
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityDecisionKind {
    ReadyExactQuality,
    ReadyProviderFallbackExactQuality,
    ReadyQualityFallback,
    CompletedExactQuality,
    CompletedWithProviderFallback,
    CompletedWithQualityFallback,
    CompletedWithQualityShortfall,
    RejectedQuality,
    NoDownloadProvider,
    UnavailableFromProvider,
    EntitlementDenied,
    AuthInvalid,
    RateLimited,
    TemporaryFailure,
}

impl QualityDecisionKind {
    pub fn is_success(&self) -> bool {
        matches!(
            self,
            QualityDecisionKind::ReadyExactQuality
                | QualityDecisionKind::ReadyProviderFallbackExactQuality
                | QualityDecisionKind::ReadyQualityFallback
                | QualityDecisionKind::CompletedExactQuality
                | QualityDecisionKind::CompletedWithProviderFallback
                | QualityDecisionKind::CompletedWithQualityFallback
                | QualityDecisionKind::CompletedWithQualityShortfall
        )
    }

    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            QualityDecisionKind::RateLimited | QualityDecisionKind::TemporaryFailure
        )
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            QualityDecisionKind::ReadyExactQuality => "ReadyExactQuality",
            QualityDecisionKind::ReadyProviderFallbackExactQuality => {
                "ReadyProviderFallbackExactQuality"
            }
            QualityDecisionKind::ReadyQualityFallback => "ReadyQualityFallback",
            QualityDecisionKind::CompletedExactQuality => "CompletedExactQuality",
            QualityDecisionKind::CompletedWithProviderFallback => "CompletedWithProviderFallback",
            QualityDecisionKind::CompletedWithQualityFallback => "CompletedWithQualityFallback",
            QualityDecisionKind::CompletedWithQualityShortfall => "CompletedWithQualityShortfall",
            QualityDecisionKind::RejectedQuality => "RejectedQuality",
            QualityDecisionKind::NoDownloadProvider => "NoDownloadProvider",
            QualityDecisionKind::UnavailableFromProvider => "UnavailableFromProvider",
            QualityDecisionKind::EntitlementDenied => "EntitlementDenied",
            QualityDecisionKind::AuthInvalid => "AuthInvalid",
            QualityDecisionKind::RateLimited => "RateLimited",
            QualityDecisionKind::TemporaryFailure => "TemporaryFailure",
        }
    }
}

impl std::fmt::Display for QualityDecisionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for QualityDecisionKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "ReadyExactQuality" | "ready_exact_quality" => {
                Ok(QualityDecisionKind::ReadyExactQuality)
            }
            "ReadyProviderFallbackExactQuality" | "ready_provider_fallback_exact_quality" => {
                Ok(QualityDecisionKind::ReadyProviderFallbackExactQuality)
            }
            "ReadyQualityFallback" | "ready_quality_fallback" => {
                Ok(QualityDecisionKind::ReadyQualityFallback)
            }
            "CompletedExactQuality" | "completed_exact_quality" => {
                Ok(QualityDecisionKind::CompletedExactQuality)
            }
            "CompletedWithProviderFallback" | "completed_with_provider_fallback" => {
                Ok(QualityDecisionKind::CompletedWithProviderFallback)
            }
            "CompletedWithQualityFallback" | "completed_with_quality_fallback" => {
                Ok(QualityDecisionKind::CompletedWithQualityFallback)
            }
            "CompletedWithQualityShortfall"
            | "completed_with_quality_shortfall"
            | "completed_with_shortfall"
            | "shortfall" => Ok(QualityDecisionKind::CompletedWithQualityShortfall),
            "RejectedQuality" | "rejected_quality" => Ok(QualityDecisionKind::RejectedQuality),
            "NoDownloadProvider" | "no_download_provider" => {
                Ok(QualityDecisionKind::NoDownloadProvider)
            }
            "UnavailableFromProvider" | "unavailable_from_provider" => {
                Ok(QualityDecisionKind::UnavailableFromProvider)
            }
            "EntitlementDenied" | "entitlement_denied" => {
                Ok(QualityDecisionKind::EntitlementDenied)
            }
            "AuthInvalid" | "auth_invalid" => Ok(QualityDecisionKind::AuthInvalid),
            "RateLimited" | "rate_limited" => Ok(QualityDecisionKind::RateLimited),
            "TemporaryFailure" | "temporary_failure" => Ok(QualityDecisionKind::TemporaryFailure),
            other => Err(format!("Unknown QualityDecisionKind: {}", other)),
        }
    }
}

/// Canonical observable decision struct for quality and fallback evaluation
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualityDecision {
    pub requested_quality: String,
    pub provider_available_quality: Option<String>,
    pub effective_quality: String,
    pub requested_format: String,
    pub effective_format: String,
    pub strict_quality: bool,
    pub allow_lossy_fallback: bool,
    pub provider_fallback_used: bool,
    pub quality_fallback_used: bool,
    pub decision: QualityDecisionKind,
    pub reason: Option<String>,
    pub retryable: bool,
    pub user_message: String,
}

/// Quality policy engine enforcing strict quality guarantees without I/O.
pub struct QualityPolicy;

impl QualityPolicy {
    /// Evaluate whether an obtained quality class should be rejected given requested quality class.
    ///
    /// Returns `Err(rejection_reason)` if requested was Lossless but obtained was Lossy and `allow_lossy_fallback` is false.
    pub fn evaluate_downgrade(
        requested: QualityClass,
        obtained: QualityClass,
        codec: &str,
        allow_lossy_fallback: bool,
    ) -> Result<(), String> {
        if requested.is_lossless() && obtained == QualityClass::Lossy && !allow_lossy_fallback {
            Err(format!(
                "Quality rejection: requested_lossless_but_received_{}",
                codec.to_lowercase()
            ))
        } else {
            Ok(())
        }
    }

    /// Map a codec string to its corresponding QualityClass.
    pub fn classify_codec(codec: &str) -> QualityClass {
        match codec.to_uppercase().as_str() {
            "FLAC" | "ALAC" | "WAV" | "AIFF" => QualityClass::Lossless,
            _ => QualityClass::Lossy,
        }
    }

    /// Canonical audio tier classifier delegating to `classify_audio_tier`.
    pub fn classify_audio_tier(
        bit_depth: Option<i32>,
        sample_rate: Option<i32>,
        bitrate: Option<i32>,
        codec: Option<&str>,
    ) -> AudioTier {
        classify_audio_tier(bit_depth, sample_rate, bitrate, codec)
    }

    /// Helper to determine if an available candidate quality is inferior to requested under strict policy.
    pub fn is_quality_inferior(
        requested_quality: Option<&str>,
        candidate_quality: Option<&str>,
        candidate_format: Option<&str>,
        candidate_bit_depth: Option<i64>,
    ) -> bool {
        let req = requested_quality.unwrap_or("lossless").to_lowercase();
        let cand_q = candidate_quality.unwrap_or("lossy").to_lowercase();
        let fmt = candidate_format.unwrap_or("").to_uppercase();
        let bd = candidate_bit_depth.unwrap_or(0);

        let req_rank = match req.as_str() {
            // #657: `DEFAULT_REQUEST` se persiste tal cual (`HI_RES_LOSSLESS`)
            // cuando la fila no trae preferencia; sin estas dos grafías caía en
            // `_ => 1` y el gate estricto aceptaba cualquier candidato.
            "hires" | "24-192" | "24-96" | "hi_res" | "hi-res" | "max" | "hi_res_lossless"
            | "hires_lossless" => 3,
            "lossless" | "flac" | "16-44" | "cd" => 2,
            _ => 1,
        };

        let is_lossy_codec = fmt == "AAC"
            || fmt == "MP3"
            || fmt == "M4A"
            || fmt == "OGG"
            || fmt == "OPUS"
            || cand_q == "lossy"
            || cand_q == "high"
            || cand_q == "320";

        let cand_rank = if is_lossy_codec {
            1
        } else if bd >= 24
            || cand_q == "hires"
            || cand_q == "hi_res_lossless"
            || cand_q == "hires_lossless"
        {
            3
        } else if fmt == "FLAC"
            || fmt == "ALAC"
            || fmt == "WAV"
            || fmt == "AIFF"
            || cand_q == "lossless"
            || cand_q == "flac"
            || cand_q == "cd"
            || bd >= 16
        {
            2
        } else {
            1
        };

        cand_rank < req_rank
    }

    /// Evaluate preflight quality and provider compatibility
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_preflight(
        requested_quality: &str,
        candidate_quality: Option<&str>,
        candidate_format: Option<&str>,
        candidate_bit_depth: Option<i64>,
        origin_service: &str,
        target_service: &str,
        strict_quality: bool,
        allow_fallback: bool,
    ) -> QualityDecision {
        let provider_fallback_used = !origin_service.eq_ignore_ascii_case(target_service);
        let cand_q_str = candidate_quality.unwrap_or("lossy");
        let cand_fmt_str = candidate_format.unwrap_or("FLAC");
        let is_inferior = Self::is_quality_inferior(
            Some(requested_quality),
            Some(cand_q_str),
            Some(cand_fmt_str),
            candidate_bit_depth,
        );

        let req_norm = requested_quality.to_lowercase();
        let req_format = if req_norm == "mp3" || req_norm == "high" || req_norm == "320" {
            "mp3".to_string()
        } else {
            "flac".to_string()
        };

        if is_inferior && (strict_quality || !allow_fallback) {
            let reason = format!(
                "Quality rejection: requested_{}_but_provider_available_is_{}",
                requested_quality, cand_q_str
            );
            return QualityDecision {
                requested_quality: requested_quality.to_string(),
                provider_available_quality: candidate_quality.map(|s| s.to_string()),
                effective_quality: cand_q_str.to_string(),
                requested_format: req_format,
                effective_format: cand_fmt_str.to_lowercase(),
                strict_quality,
                allow_lossy_fallback: allow_fallback,
                provider_fallback_used,
                quality_fallback_used: true,
                decision: QualityDecisionKind::RejectedQuality,
                reason: Some(reason.clone()),
                retryable: false,
                user_message: format!(
                    "Quality rejected: available format ({}) does not meet strict quality requirement ({})",
                    cand_q_str, requested_quality
                ),
            };
        }

        let quality_fallback_used = is_inferior && allow_fallback && !strict_quality;
        let decision_kind = if quality_fallback_used {
            QualityDecisionKind::ReadyQualityFallback
        } else if provider_fallback_used {
            QualityDecisionKind::ReadyProviderFallbackExactQuality
        } else {
            QualityDecisionKind::ReadyExactQuality
        };

        QualityDecision {
            requested_quality: requested_quality.to_string(),
            provider_available_quality: candidate_quality.map(|s| s.to_string()),
            effective_quality: if is_inferior {
                cand_q_str.to_string()
            } else {
                requested_quality.to_string()
            },
            requested_format: req_format,
            effective_format: cand_fmt_str.to_lowercase(),
            strict_quality,
            allow_lossy_fallback: allow_fallback,
            provider_fallback_used,
            quality_fallback_used,
            decision: decision_kind,
            reason: None,
            retryable: false,
            user_message: format!(
                "Ready for download via {} (Quality: {})",
                target_service,
                if is_inferior {
                    cand_q_str
                } else {
                    requested_quality
                }
            ),
        }
    }

    /// Check if a requested quality string indicates Hi-Res audio.
    pub fn is_hires_requested(requested_quality: &str) -> bool {
        let req_norm = requested_quality.trim().to_lowercase();
        if matches!(
            req_norm.as_str(),
            "hires"
                | "hi_res"
                | "hi-res"
                | "max"
                | "24-192"
                | "24-96"
                | "24/96"
                | "24/192"
                | "hires_lossless"
                | "hireslossless"
                | "hires lossless"
                | "hi-res lossless"
        ) || req_norm.contains("hires")
            || req_norm.contains("hi-res")
            || req_norm.contains("hi_res")
        {
            return true;
        }

        if let Ok(fid) = req_norm.parse::<i32>() {
            if fid >= 7 {
                return true;
            }
        }

        false
    }

    /// Check if a requested quality string indicates lossless (CD) or Hi-Res audio.
    pub fn is_lossless_or_hires(requested_quality: &str) -> bool {
        Self::is_hires_requested(requested_quality)
            || matches!(
                requested_quality.trim().to_uppercase().as_str(),
                "LOSSLESS"
                    | "FLAC"
                    | "16-44"
                    | "16/44"
                    | "16-44.1"
                    | "16/44.1"
                    | "CD"
                    | "6"
                    | "7"
                    | "27"
            )
    }

    /// Checks if a quality candidate is strictly below the minimum allowed floor of 320 kbps.
    /// Under the user fallback policy: "bajar a 320 — pero NUNCA por debajo."
    /// Rejects lossy streams below 320 kbps (such as "low", "medium", 96k, 128k, etc.).
    pub fn is_below_minimum_floor(
        quality: Option<&str>,
        _format: Option<&str>,
        bitrate_kbps: Option<i32>,
    ) -> bool {
        is_below_provider_floor("", false, bitrate_kbps, quality)
    }

    /// Evaluate post-stream-resolution quality outcome. The lossy floor is per
    /// provider (D05): the caller resolves it with [`provider_lossy_floor_kbps`]
    /// for the delivering service instead of a global constant.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_stream_resolution(
        requested_quality: &str,
        stream_quality: &str,
        stream_codec: &str,
        stream_bit_depth: i32,
        stream_sample_rate: f64,
        origin_service: &str,
        target_service: &str,
        strict_quality: bool,
        allow_fallback: bool,
        min_lossy_floor_kbps: i32,
    ) -> QualityDecision {
        let provider_fallback_used = !origin_service.eq_ignore_ascii_case(target_service);
        let req_class = match requested_quality.to_lowercase().as_str() {
            "mp3" | "high" | "320" | "lossy" => QualityClass::Lossy,
            "hires" | "hi_res" | "hi-res" | "max" | "24-192" | "24-96" => QualityClass::HiRes,
            _ => QualityClass::Lossless,
        };
        let obtained_class = Self::classify_codec(stream_codec);
        let quality_downgrade = req_class.is_lossless() && obtained_class == QualityClass::Lossy;

        let req_format = if req_class == QualityClass::Lossy {
            "mp3".to_string()
        } else {
            "flac".to_string()
        };
        let eff_format = stream_codec.to_lowercase();

        if quality_downgrade && (strict_quality || !allow_fallback) {
            let reason = format!(
                "Provider returned {}; lossy fallback is disabled",
                stream_codec.to_uppercase()
            );
            return QualityDecision {
                requested_quality: requested_quality.to_string(),
                provider_available_quality: Some(stream_quality.to_string()),
                effective_quality: stream_quality.to_string(),
                requested_format: req_format,
                effective_format: eff_format,
                strict_quality,
                allow_lossy_fallback: allow_fallback,
                provider_fallback_used,
                quality_fallback_used: true,
                decision: QualityDecisionKind::RejectedQuality,
                reason: Some(reason),
                retryable: false,
                user_message: format!(
                    "Quality rejection: stream format ({}) is lossy, but strict quality was requested",
                    stream_codec
                ),
            };
        }

        // FS-05 minimum lossy floor, now per provider (D05): the caller passes
        // the floor of the delivering service (SoundCloud 128, Deezer 128 on
        // free accounts, 320 for the lossless matrix otherwise). The bitrate
        // evidence comes from the physical quality string first ("MP3
        // 128kbps"); coarse vocabulary tokens without a number stay below
        // every floor above 128.
        let is_below_floor = match parse_bitrate_kbps(stream_quality) {
            Some(bitrate) => bitrate < min_lossy_floor_kbps,
            None => {
                matches!(
                    stream_quality.trim().to_lowercase().as_str(),
                    "low" | "medium" | "low_lossy"
                ) && min_lossy_floor_kbps > 128
            }
        };
        if quality_downgrade && is_below_floor {
            let reason = format!(
                "Provider returned quality '{}' ({}) which is below the minimum allowed floor of {} kbps",
                stream_quality,
                stream_codec.to_uppercase(),
                min_lossy_floor_kbps
            );
            return QualityDecision {
                requested_quality: requested_quality.to_string(),
                provider_available_quality: Some(stream_quality.to_string()),
                effective_quality: stream_quality.to_string(),
                requested_format: req_format,
                effective_format: eff_format,
                strict_quality,
                allow_lossy_fallback: allow_fallback,
                provider_fallback_used,
                quality_fallback_used: true,
                decision: QualityDecisionKind::RejectedQuality,
                reason: Some(reason.clone()),
                retryable: false,
                user_message: format!("Quality rejection: {}", reason),
            };
        }

        // F3.5: Detect Quality Shortfall when Hi-Res was requested but verified physical STREAMINFO is CD standard
        let req_is_hires =
            Self::is_hires_requested(requested_quality) || req_class == QualityClass::HiRes;
        let physical_tier = classify_audio_tier(
            if stream_bit_depth > 0 {
                Some(stream_bit_depth)
            } else {
                None
            },
            if stream_sample_rate > 0.0 {
                Some(stream_sample_rate as i32)
            } else {
                None
            },
            None,
            Some(stream_codec),
        );

        let is_hires_shortfall = req_is_hires
            && !physical_tier.is_hires()
            && !quality_downgrade
            && obtained_class.is_lossless();

        if is_hires_shortfall {
            let bd = if stream_bit_depth > 0 {
                stream_bit_depth
            } else {
                16
            };
            let sr = if stream_sample_rate > 0.0 {
                stream_sample_rate
            } else {
                44100.0
            };
            let reason = format!(
                "Quality shortfall: requested Hi-Res ({}), but STREAMINFO verified CD quality ({}bit/{:.1}kHz)",
                requested_quality, bd, sr / 1000.0
            );
            let effective_q = if stream_bit_depth > 0 && stream_sample_rate > 0.0 {
                format!("FLAC {}bit/{:.1}kHz", stream_bit_depth, sr / 1000.0)
            } else {
                stream_quality.to_string()
            };

            return QualityDecision {
                requested_quality: requested_quality.to_string(),
                provider_available_quality: Some(stream_quality.to_string()),
                effective_quality: effective_q,
                requested_format: req_format,
                effective_format: eff_format,
                strict_quality,
                allow_lossy_fallback: allow_fallback,
                provider_fallback_used,
                quality_fallback_used: true,
                decision: QualityDecisionKind::CompletedWithQualityShortfall,
                reason: Some(reason),
                retryable: false,
                user_message: format!(
                    "Successfully downloaded via {} with quality shortfall (requested Hi-Res, verified CD quality)",
                    target_service
                ),
            };
        }

        let decision_kind = if quality_downgrade {
            QualityDecisionKind::CompletedWithQualityFallback
        } else if provider_fallback_used {
            QualityDecisionKind::CompletedWithProviderFallback
        } else {
            QualityDecisionKind::CompletedExactQuality
        };

        let decision_reason = if quality_downgrade {
            Some(format!(
                "Provider returned {}; lossy fallback is enabled",
                stream_codec.to_uppercase()
            ))
        } else {
            None
        };

        QualityDecision {
            requested_quality: requested_quality.to_string(),
            provider_available_quality: Some(stream_quality.to_string()),
            effective_quality: stream_quality.to_string(),
            requested_format: req_format,
            effective_format: eff_format,
            strict_quality,
            allow_lossy_fallback: allow_fallback,
            provider_fallback_used,
            quality_fallback_used: quality_downgrade,
            decision: decision_kind,
            reason: decision_reason,
            retryable: false,
            user_message: format!(
                "Successfully downloaded via {} with {}",
                target_service,
                if quality_downgrade {
                    "quality fallback"
                } else {
                    "exact quality"
                }
            ),
        }
    }
}

/// Parses the first numeric bitrate (kbps) embedded in a quality string
/// ("MP3 128kbps" → 128, "320" → 320, "AAC 256" → 256, "96k" → 96). Returns
/// `None` when the string carries no numeric bitrate evidence, so each caller
/// keeps its own fallback instead of silently inventing one.
pub fn parse_bitrate_kbps(quality: &str) -> Option<i32> {
    let q = quality.trim().to_lowercase();
    // Contrato de etiquetas (#338):
    //   1. token con unidad: "128kbps" / "96k" / "320 kbps";
    //   2. token numérico sin unidad: "AAC 256" / "320" (el número ES kbps);
    //   3. sin token numérico: "lossless", "low", "FLAC 24-bit / 96.0kHz" → None.
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let numeric = tokens
        .iter()
        .find(|t| {
            t.chars().next().is_some_and(|c| c.is_ascii_digit())
                && (t.ends_with("kbps") || t.ends_with('k'))
        })
        .or_else(|| {
            tokens
                .iter()
                .find(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
        });
    let token = numeric.copied().unwrap_or(q.as_str());
    let digits: String = token.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i32>().ok().filter(|br| *br > 0)
}

/// D05 (#117): lossy bitrate floor per provider, in kbps. The floor replaces
/// the global hard-coded 320: SoundCloud delivers MP3 128 and Deezer serves
/// 128 on free accounts, while the lossless matrix of Qobuz/Tidal/Amazon
/// bottoms out at 320 (Qobuz format_id 5, Tidal HIGH, Amazon 256/320). An
/// unknown service inherits the conservative 320 floor. Consumed by the
/// quality reconciliation (quality_reconcile) and by the D11/D12 adapters;
/// never duplicated per adapter.
pub fn provider_lossy_floor_kbps(service: &str, account_free: bool) -> i32 {
    match service.trim().to_ascii_lowercase().as_str() {
        "soundcloud" => 128,
        "deezer" if account_free => 128,
        _ => 320,
    }
}

/// D05: is the delivered lossy quality below the provider's floor? The
/// bitrate evidence is physical first (`bitrate_kbps`), then the numeric
/// bitrate embedded in the quality string ("MP3 128kbps"). Coarse vocabulary
/// tokens without a number ("low", "medium") stay below every floor above
/// 128: a provider with a 128 floor declares its real bitrate, so the token
/// only rejects when the floor is 320.
pub fn is_below_provider_floor(
    service: &str,
    account_free: bool,
    bitrate_kbps: Option<i32>,
    quality: Option<&str>,
) -> bool {
    let floor = provider_lossy_floor_kbps(service, account_free);
    let observed = bitrate_kbps
        .filter(|br| *br > 0)
        .or_else(|| quality.and_then(parse_bitrate_kbps));
    match observed {
        Some(bitrate) => bitrate < floor,
        None => {
            quality.is_some_and(|q| {
                matches!(
                    q.trim().to_lowercase().as_str(),
                    "low" | "medium" | "low_lossy"
                )
            }) && floor > 128
        }
    }
}

/// Standard loudness normalization targets
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LoudnessStandard {
    /// EBU R128 (-23.0 LUFS)
    EbuR128,
    /// ReplayGain 2.0 (-18.0 LUFS / 89 dB SPL)
    ReplayGain2,
    /// Streaming standard (Spotify / YouTube -14.0 LUFS)
    Streaming,
}

impl LoudnessStandard {
    pub fn target_lufs(&self) -> f64 {
        match self {
            LoudnessStandard::EbuR128 => -23.0,
            LoudnessStandard::ReplayGain2 => -18.0,
            LoudnessStandard::Streaming => -14.0,
        }
    }
}

/// Extracted loudness metrics for an audio file
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioLoudnessMetrics {
    pub integrated_lufs: f64,
    pub true_peak_dbfs: f64,
    pub loudness_range_lu: f64,
}

impl AudioLoudnessMetrics {
    /// Compute recommended track gain delta in dB for a given standard
    pub fn calculate_gain_delta(&self, standard: LoudnessStandard) -> f64 {
        standard.target_lufs() - self.integrated_lufs
    }

    /// Format the gain delta toward an explicit reference loudness in standard
    /// ReplayGain format ("-X.XX dB").
    ///
    /// This is the primitive both `format_replaygain_track_gain` and callers with
    /// a caller-chosen reference loudness go through, so the tag string is produced
    /// in exactly one place.
    pub fn format_replaygain_gain_for_target(&self, target_lufs: f64) -> String {
        format!("{:+.2} dB", target_lufs - self.integrated_lufs)
    }

    /// Format gain in standard ReplayGain format ("-X.XX dB")
    pub fn format_replaygain_track_gain(&self) -> String {
        self.format_replaygain_gain_for_target(LoudnessStandard::ReplayGain2.target_lufs())
    }

    /// Format gain in EBU R128 format ("-X.XX LU")
    pub fn format_r128_track_gain(&self) -> String {
        let gain = self.calculate_gain_delta(LoudnessStandard::EbuR128);
        format!("{:+.2} LU", gain)
    }

    /// True peak as a linear ratio clamped to `[0, 1]`.
    ///
    /// `-inf` (digital silence) maps to `0.0` and a `NaN` reading — which carries
    /// no measurement at all — also maps to `0.0` rather than propagating into the
    /// tag as `NaN`.
    pub fn replaygain_peak_ratio(&self) -> f64 {
        if self.true_peak_dbfs.is_nan() {
            return 0.0;
        }
        10.0_f64.powf(self.true_peak_dbfs / 20.0).clamp(0.0, 1.0)
    }

    /// Format true peak as standard ReplayGain ratio string ("0.XXXXXX")
    pub fn format_replaygain_track_peak(&self) -> String {
        format!("{:.6}", self.replaygain_peak_ratio())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quality_policy_rejection() {
        // Lossless requested, Lossy obtained -> Reject
        let res = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            QualityClass::Lossy,
            "AAC",
            false,
        );
        assert!(res.is_err());
        assert_eq!(
            res.unwrap_err(),
            "Quality rejection: requested_lossless_but_received_aac"
        );

        // Lossless requested, Lossy obtained, but allow_lossy_fallback=true -> Accept
        let res_fallback = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            QualityClass::Lossy,
            "AAC",
            true,
        );
        assert!(res_fallback.is_ok());

        // Lossless requested, Lossless obtained -> Accept
        let res_lossless = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            QualityClass::Lossless,
            "FLAC",
            false,
        );
        assert!(res_lossless.is_ok());

        // Lossy requested, Lossy obtained -> Accept
        let res_lossy = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossy,
            QualityClass::Lossy,
            "MP3",
            false,
        );
        assert!(res_lossy.is_ok());
    }

    #[test]
    fn test_loudness_metrics_gain_deltas_and_custom_targets() {
        let metrics = AudioLoudnessMetrics {
            integrated_lufs: -11.5,
            true_peak_dbfs: -0.1,
            loudness_range_lu: 6.2,
        };

        // (target, esperado): el target por defecto de ReplayGain 2.0 (-18.0)
        // da -6.50 dB y una referencia elegida por el llamante se respeta.
        for (target, expected) in [
            (LoudnessStandard::ReplayGain2.target_lufs(), "-6.50 dB"),
            (-14.0, "-2.50 dB"),
            (-23.0, "-11.50 dB"),
        ] {
            assert_eq!(
                metrics.format_replaygain_gain_for_target(target),
                expected,
                "target {target}"
            );
        }

        // (estándar, delta esperado): ReplayGain2 -6.50, EBU R128 -11.50,
        // Streaming -2.50 sobre las mismas métricas.
        for (standard, expected) in [
            (LoudnessStandard::ReplayGain2, -6.50),
            (LoudnessStandard::EbuR128, -11.50),
            (LoudnessStandard::Streaming, -2.50),
        ] {
            let delta = metrics.calculate_gain_delta(standard);
            assert!((delta - expected).abs() < 1e-6, "{standard:?}");
        }

        assert_eq!(metrics.format_replaygain_track_gain(), "-6.50 dB");
        assert_eq!(metrics.format_r128_track_gain(), "-11.50 LU");
        // The ReplayGain 2.0 reference loudness is the default target.
        assert_eq!(
            metrics.format_replaygain_gain_for_target(LoudnessStandard::ReplayGain2.target_lufs()),
            metrics.format_replaygain_track_gain()
        );
        // Peak linear ratio
        assert!(!metrics.format_replaygain_track_peak().is_empty());
    }

    #[test]
    fn test_replaygain_peak_ratio_edge_cases() {
        let silence = AudioLoudnessMetrics {
            integrated_lufs: f64::NEG_INFINITY,
            true_peak_dbfs: f64::NEG_INFINITY,
            loudness_range_lu: 0.0,
        };
        // Digital silence must serialize as a valid ratio, never "-inf" or "NaN".
        assert_eq!(silence.replaygain_peak_ratio(), 0.0);
        assert_eq!(silence.format_replaygain_track_peak(), "0.000000");

        let unmeasured = AudioLoudnessMetrics {
            integrated_lufs: -14.0,
            true_peak_dbfs: f64::NAN,
            loudness_range_lu: 0.0,
        };
        assert_eq!(unmeasured.replaygain_peak_ratio(), 0.0);
        assert_eq!(unmeasured.format_replaygain_track_peak(), "0.000000");

        // Full scale (0 dBFS) stays clamped at the 1.0 ratio.
        let full_scale = AudioLoudnessMetrics {
            integrated_lufs: -7.0,
            true_peak_dbfs: 0.0,
            loudness_range_lu: 1.0,
        };
        assert_eq!(full_scale.replaygain_peak_ratio(), 1.0);
        assert_eq!(full_scale.format_replaygain_track_peak(), "1.000000");

        // -0.1 dBFS is the ffmpeg ebur128 default floor reported by the inspector.
        let typical = AudioLoudnessMetrics {
            integrated_lufs: -9.0,
            true_peak_dbfs: -0.1,
            loudness_range_lu: 4.0,
        };
        assert_eq!(typical.format_replaygain_track_peak(), "0.988553");
    }

    #[test]
    fn test_format_id_qobuz_wire_forms_agree() {
        for format in [
            FormatId::Mp3_320,
            FormatId::LosslessCd,
            FormatId::HiRes96,
            FormatId::HiResLossless,
        ] {
            let wire = format.qobuz_format_id();
            assert_eq!(
                format.qobuz_id().to_string(),
                wire,
                "{}: numeric and wire format_id must agree",
                wire
            );
        }
    }

    #[test]
    fn test_format_id_from_qobuz_quality_token() {
        assert_eq!(
            FormatId::from_qobuz_quality_token("24-192"),
            Some(FormatId::HiResLossless)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("hi_res_lossless"),
            Some(FormatId::HiResLossless)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("27"),
            Some(FormatId::HiResLossless)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("24-96"),
            Some(FormatId::HiRes96)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("HiRes"),
            Some(FormatId::HiRes96)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("16-44.1"),
            Some(FormatId::LosslessCd)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("LOSSLESS"),
            Some(FormatId::LosslessCd)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("320KBPS"),
            Some(FormatId::Mp3_320)
        );
        assert_eq!(
            FormatId::from_qobuz_quality_token("HIGH"),
            Some(FormatId::Mp3_320)
        );
        // Unknown tokens stay unknown so each caller keeps its own default.
        assert_eq!(FormatId::from_qobuz_quality_token(""), None);
        assert_eq!(FormatId::from_qobuz_quality_token("24-192-ULTRA"), None);
    }

    #[test]
    fn test_format_id_qobuz_cascade() {
        assert_eq!(
            FormatId::HiResLossless.qobuz_cascade(true),
            &["27", "7", "6", "5"]
        );
        assert_eq!(
            FormatId::HiResLossless.qobuz_cascade(false),
            &["27", "7", "6"]
        );
        assert_eq!(FormatId::HiRes96.qobuz_cascade(true), &["7", "6", "5"]);
        assert_eq!(FormatId::HiRes96.qobuz_cascade(false), &["7", "6"]);
        assert_eq!(FormatId::LosslessCd.qobuz_cascade(true), &["6", "5"]);
        assert_eq!(FormatId::LosslessCd.qobuz_cascade(false), &["6"]);
        assert_eq!(FormatId::Mp3_320.qobuz_cascade(true), &["5"]);
        assert_eq!(FormatId::Mp3_320.qobuz_cascade(false), &["5"]);

        // Every cascade starts at its own tier and never offers a better one.
        for start in [
            FormatId::Mp3_320,
            FormatId::LosslessCd,
            FormatId::HiRes96,
            FormatId::HiResLossless,
        ] {
            let cascade = start.qobuz_cascade(true);
            assert_eq!(cascade[0], start.qobuz_format_id());
            let start_id = start.qobuz_id();
            for wire in cascade {
                let id: i32 = wire.parse().expect("cascade entries are numeric");
                assert!(
                    id <= start_id,
                    "cascade {} must not exceed {}",
                    wire,
                    start_id
                );
            }
        }
    }

    #[test]
    fn test_is_quality_inferior_recognizes_hi_res_lossless() {
        // #657: sin preferencia en la fila, `DEFAULT_REQUEST` persiste
        // `HI_RES_LOSSLESS` como `requested_quality`. El gate estricto debe
        // leerlo como Hi-Res y no como rank lossy, que aceptaba todo.
        for requested in ["HI_RES_LOSSLESS", "hires_lossless"] {
            assert!(
                QualityPolicy::is_quality_inferior(
                    Some(requested),
                    Some("lossless"),
                    Some("FLAC"),
                    Some(16)
                ),
                "{requested} debe rechazar un lossless de 16 bits"
            );
            assert!(
                QualityPolicy::is_quality_inferior(
                    Some(requested),
                    Some("lossy"),
                    Some("AAC"),
                    Some(16)
                ),
                "{requested} debe rechazar un lossy"
            );
            assert!(
                !QualityPolicy::is_quality_inferior(
                    Some(requested),
                    Some("hires"),
                    Some("FLAC"),
                    Some(24)
                ),
                "{requested} debe aceptar un Hi-Res de 24 bits"
            );
        }
    }

    #[test]
    fn test_is_quality_inferior_recognizes_hi_res_lossless_candidate() {
        // #657: el fallback Qobuz→Tidal pasa `HI_RES_LOSSLESS` como calidad y
        // formato del candidato, sin bit depth. La rama Hi-Res debe reconocerlo;
        // hoy cae en rank 1 y se marca inferior a una petición lossless.
        for candidate in ["HI_RES_LOSSLESS", "hires_lossless"] {
            assert!(
                !QualityPolicy::is_quality_inferior(
                    Some("hires"),
                    Some(candidate),
                    Some(candidate),
                    None
                ),
                "{candidate} satisface una petición Hi-Res"
            );
            assert!(
                !QualityPolicy::is_quality_inferior(
                    Some("lossless"),
                    Some(candidate),
                    Some(candidate),
                    None
                ),
                "{candidate} satisface una petición lossless"
            );
            // El códec lossy declarado manda sobre la etiqueta: sigue inferior.
            assert!(
                QualityPolicy::is_quality_inferior(
                    Some("hires"),
                    Some(candidate),
                    Some("AAC"),
                    None
                ),
                "un AAC con etiqueta Hi-Res sigue siendo lossy"
            );
        }
    }

    #[test]
    fn test_quality_policy_evaluate_preflight_matrix() {
        // 1. Exact quality matching
        let d1 = QualityPolicy::evaluate_preflight(
            "lossless",
            Some("lossless"),
            Some("FLAC"),
            Some(16),
            "qobuz",
            "qobuz",
            true,
            false,
        );
        assert_eq!(d1.decision, QualityDecisionKind::ReadyExactQuality);
        assert!(!d1.provider_fallback_used);
        assert!(!d1.quality_fallback_used);

        // 2. Provider fallback with exact quality
        let d2 = QualityPolicy::evaluate_preflight(
            "lossless",
            Some("lossless"),
            Some("FLAC"),
            Some(16),
            "spotify",
            "qobuz",
            true,
            false,
        );
        assert_eq!(
            d2.decision,
            QualityDecisionKind::ReadyProviderFallbackExactQuality
        );
        assert!(d2.provider_fallback_used);
        assert!(!d2.quality_fallback_used);

        // 3. Strict quality rejection of inferior candidate
        let d3 = QualityPolicy::evaluate_preflight(
            "lossless",
            Some("lossy"),
            Some("AAC"),
            Some(16),
            "tidal",
            "tidal",
            true,
            false,
        );
        assert_eq!(d3.decision, QualityDecisionKind::RejectedQuality);
        assert!(!d3.retryable);
        assert!(d3.reason.is_some());

        // 4. Quality fallback opt-in allowed
        let d4 = QualityPolicy::evaluate_preflight(
            "lossless",
            Some("lossy"),
            Some("AAC"),
            Some(16),
            "tidal",
            "tidal",
            false,
            true,
        );
        assert_eq!(d4.decision, QualityDecisionKind::ReadyQualityFallback);
        assert!(d4.quality_fallback_used);
    }

    #[test]
    fn test_quality_policy_evaluate_stream_resolution_matrix() {
        // 1. Exact lossless FLAC
        let s1 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "lossless", "FLAC", 16, 44100.0, "qobuz", "qobuz", true, false, 320,
        );
        assert_eq!(s1.decision, QualityDecisionKind::CompletedExactQuality);
        assert_eq!(s1.effective_format, "flac");

        // 2. Strict rejection of AAC stream
        let s2 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "lossy", "AAC", 16, 44100.0, "tidal", "tidal", true, false, 320,
        );
        assert_eq!(s2.decision, QualityDecisionKind::RejectedQuality);
        assert!(!s2.retryable);
        assert_eq!(
            s2.reason.as_deref(),
            Some("Provider returned AAC; lossy fallback is disabled")
        );

        // 3. Opt-in quality fallback AAC stream
        let s3 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "lossy", "AAC", 16, 44100.0, "tidal", "tidal", false, true, 320,
        );
        assert_eq!(
            s3.decision,
            QualityDecisionKind::CompletedWithQualityFallback
        );
        assert!(s3.quality_fallback_used);
        assert_eq!(s3.effective_format, "aac");

        // 4. Provider fallback + exact quality
        let s4 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "lossless", "FLAC", 16, 44100.0, "spotify", "qobuz", true, false, 320,
        );
        assert_eq!(
            s4.decision,
            QualityDecisionKind::CompletedWithProviderFallback
        );
        assert!(s4.provider_fallback_used);
        assert!(!s4.quality_fallback_used);

        // 5. Hi-Res requested, but 16/44.1 CD-quality FLAC delivered -> CompletedWithQualityShortfall
        let s5 = QualityPolicy::evaluate_stream_resolution(
            "hires", "lossless", "FLAC", 16, 44100.0, "qobuz", "qobuz", true, false, 320,
        );
        assert_eq!(
            s5.decision,
            QualityDecisionKind::CompletedWithQualityShortfall
        );
        assert!(s5.quality_fallback_used);
        assert!(s5.reason.as_deref().unwrap().contains("Quality shortfall"));

        // 6. Hi-Res requested with format_id "7", 24/96 delivered -> CompletedExactQuality
        let s6 = QualityPolicy::evaluate_stream_resolution(
            "7", "hires", "FLAC", 24, 96000.0, "qobuz", "qobuz", true, false, 320,
        );
        assert_eq!(s6.decision, QualityDecisionKind::CompletedExactQuality);
        assert!(!s6.quality_fallback_used);

        // 7. FS-05 Minimum floor: "low" (96k/128k) rejected even with allow_fallback=true
        let s7 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "low", "AAC", 16, 44100.0, "tidal", "tidal", false, true, 320,
        );
        assert_eq!(s7.decision, QualityDecisionKind::RejectedQuality);
        assert!(s7
            .reason
            .as_deref()
            .unwrap()
            .contains("below the minimum allowed floor of 320 kbps"));

        // 8. FS-05 Minimum floor: "medium" rejected even with allow_fallback=true
        let s8 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "medium", "MP3", 16, 44100.0, "qobuz", "qobuz", false, true, 320,
        );
        assert_eq!(s8.decision, QualityDecisionKind::RejectedQuality);
        assert!(s8
            .reason
            .as_deref()
            .unwrap()
            .contains("below the minimum allowed floor of 320 kbps"));

        // 9. FS-05 Minimum floor: "high" (320 kbps) accepted with allow_fallback=true
        let s9 = QualityPolicy::evaluate_stream_resolution(
            "lossless", "high", "AAC", 16, 44100.0, "tidal", "tidal", false, true, 320,
        );
        assert_eq!(
            s9.decision,
            QualityDecisionKind::CompletedWithQualityFallback
        );
        assert!(s9.quality_fallback_used);
    }

    #[test]
    fn test_parse_bitrate_kbps_accepts_numeric_and_suffixless_evidence() {
        // #338: el contrato cubre el número con sufijo, sin sufijo y con
        // espacio; una resolución, una etiqueta cualitativa, la cadena vacía o
        // un 0 no son bitrate.
        for (label, expected) in [
            ("MP3 128kbps", Some(128)),
            ("AAC 96k", Some(96)),
            ("320", Some(320)),
            ("lossless", None),
            ("low", None),
            ("", None),
            ("0kbps", None),
            ("AAC 256", Some(256)),
            ("MP3 320", Some(320)),
            ("320 kbps", Some(320)),
            ("FLAC 24-bit / 96.0kHz", None),
        ] {
            assert_eq!(parse_bitrate_kbps(label), expected, "{label:?}");
        }
    }

    #[test]
    fn test_stream_resolution_floor_is_provider_aware() {
        enum Expected {
            Rejected { check_reason: bool },
            Fallback { check_format: bool },
        }

        // (caso, proveedor, free, piso explícito, esperado). Un piso `None` es
        // el que resuelve el proveedor para esa cuenta.
        let cases = [
            (
                "deezer free: MP3 128 está en su piso de 128",
                "deezer",
                true,
                None,
                Expected::Fallback {
                    check_format: false,
                },
            ),
            (
                "deezer premium: el mismo MP3 128 queda bajo 320",
                "deezer",
                false,
                None,
                Expected::Rejected {
                    check_reason: false,
                },
            ),
            (
                "soundcloud con el piso legado 320 lo rechaza",
                "soundcloud",
                false,
                Some(320),
                Expected::Rejected { check_reason: true },
            ),
            (
                "soundcloud con su piso 128 lo acepta declarando la caída",
                "soundcloud",
                false,
                None,
                Expected::Fallback { check_format: true },
            ),
            (
                "deezer con piso explícito 320 rechaza con motivo",
                "deezer",
                false,
                Some(320),
                Expected::Rejected { check_reason: true },
            ),
        ];

        for (name, provider, free, floor, expected) in cases {
            let floor = floor.unwrap_or_else(|| provider_lossy_floor_kbps(provider, free));
            let status = QualityPolicy::evaluate_stream_resolution(
                "lossless",
                "MP3 128kbps",
                "MP3",
                16,
                44_100.0,
                provider,
                provider,
                false,
                true,
                floor,
            );
            match expected {
                Expected::Fallback { check_format } => {
                    assert_eq!(
                        status.decision,
                        QualityDecisionKind::CompletedWithQualityFallback,
                        "{name}"
                    );
                    assert!(status.quality_fallback_used, "{name}");
                    if check_format {
                        assert_eq!(status.effective_format, "mp3", "{name}");
                    }
                }
                Expected::Rejected { check_reason } => {
                    assert_eq!(
                        status.decision,
                        QualityDecisionKind::RejectedQuality,
                        "{name}"
                    );
                    if check_reason {
                        assert!(
                            status
                                .reason
                                .as_deref()
                                .unwrap()
                                .contains("below the minimum allowed floor of 320 kbps"),
                            "{name}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_provider_lossy_floor_matrix() {
        // D05 matrix: SoundCloud 128; Deezer 320 (128 free); the lossless
        // providers and every unknown service inherit 320.
        assert_eq!(provider_lossy_floor_kbps("soundcloud", false), 128);
        assert_eq!(provider_lossy_floor_kbps("SoundCloud", true), 128);
        assert_eq!(provider_lossy_floor_kbps("deezer", false), 320);
        assert_eq!(provider_lossy_floor_kbps("deezer", true), 128);
        assert_eq!(provider_lossy_floor_kbps("qobuz", false), 320);
        assert_eq!(provider_lossy_floor_kbps("tidal", true), 320);
        assert_eq!(provider_lossy_floor_kbps("amazon", false), 320);
        assert_eq!(provider_lossy_floor_kbps("unknown-service", false), 320);
        assert_eq!(provider_lossy_floor_kbps("", false), 320);
    }

    #[test]
    fn test_is_below_provider_floor_uses_numeric_evidence() {
        // SoundCloud 128: an MP3 128kbps delivery is at the floor, not below.
        assert!(!is_below_provider_floor(
            "soundcloud",
            false,
            Some(128),
            None
        ));
        assert!(!is_below_provider_floor(
            "soundcloud",
            false,
            None,
            Some("MP3 128kbps")
        ));
        assert!(is_below_provider_floor(
            "soundcloud",
            false,
            Some(96),
            Some("MP3 96kbps")
        ));
        // Deezer: 128 only passes on free accounts.
        assert!(is_below_provider_floor("deezer", false, Some(128), None));
        assert!(!is_below_provider_floor("deezer", true, Some(128), None));
        assert!(!is_below_provider_floor("deezer", false, Some(320), None));
        // Lossless matrix: below 320 rejects, 320 passes.
        assert!(is_below_provider_floor("tidal", false, Some(256), None));
        assert!(!is_below_provider_floor("qobuz", false, Some(320), None));
        // Coarse tokens without a number stay below a 320 floor and pass a
        // 128 floor (a 128-floor provider declares its real bitrate).
        assert!(is_below_provider_floor("tidal", false, None, Some("low")));
        assert!(is_below_provider_floor(
            "qobuz",
            false,
            None,
            Some("medium")
        ));
        assert!(!is_below_provider_floor(
            "soundcloud",
            false,
            None,
            Some("low")
        ));
        // No evidence at all is not a violation.
        assert!(!is_below_provider_floor("qobuz", false, None, None));
        assert!(!is_below_provider_floor(
            "qobuz",
            false,
            None,
            Some("lossless")
        ));
    }

    #[test]
    fn test_classify_audio_tier() {
        // 24-bit FLAC -> HiRes
        assert_eq!(
            classify_audio_tier(Some(24), Some(96000), None, Some("FLAC")),
            AudioTier::HiRes
        );
        assert_eq!(
            classify_audio_tier(Some(24), Some(44100), None, Some("FLAC")),
            AudioTier::HiRes
        );
        // 16-bit 96kHz FLAC -> HiRes
        assert_eq!(
            classify_audio_tier(Some(16), Some(96000), None, Some("FLAC")),
            AudioTier::HiRes
        );
        // 16-bit 44.1kHz FLAC -> Lossless
        assert_eq!(
            classify_audio_tier(Some(16), Some(44100), None, Some("FLAC")),
            AudioTier::Lossless
        );
        // FLAC with no bit depth / sample rate -> Lossless
        assert_eq!(
            classify_audio_tier(None, None, None, Some("FLAC")),
            AudioTier::Lossless
        );
        // MP3 320kbps -> Lossy
        assert_eq!(
            classify_audio_tier(Some(16), Some(44100), Some(320), Some("MP3")),
            AudioTier::Lossy
        );
        // SoundCloud MP3 128kbps -> Lossy (even if bitrate is 128)
        assert_eq!(
            classify_audio_tier(None, None, Some(128), Some("MP3")),
            AudioTier::Lossy
        );
        // Apple Music AAC 256kbps -> Lossy
        assert_eq!(
            classify_audio_tier(Some(16), Some(44100), Some(256), Some("AAC")),
            AudioTier::Lossy
        );
        // Default when nothing provided -> Lossy
        assert_eq!(
            classify_audio_tier(None, None, None, None),
            AudioTier::Lossy
        );
        // Tidal labels
        assert_eq!(
            classify_audio_tier(None, None, None, Some("HI_RES_LOSSLESS")),
            AudioTier::HiRes
        );
        assert_eq!(
            classify_audio_tier(None, None, None, Some("LOSSLESS")),
            AudioTier::Lossless
        );
        assert_eq!(
            classify_audio_tier(None, None, None, Some("HIGH")),
            AudioTier::Lossy
        );
        assert_eq!(
            classify_audio_tier(None, None, None, Some("STANDARD")),
            AudioTier::Lossy
        );
        assert_eq!(
            "hi_res_lossless".parse::<AudioTier>().unwrap(),
            AudioTier::HiRes
        );
        assert_eq!(
            "hires_lossless".parse::<AudioTier>().unwrap(),
            AudioTier::HiRes
        );
        assert_eq!(
            "lossless".parse::<AudioTier>().unwrap(),
            AudioTier::Lossless
        );
        assert_eq!("standard".parse::<AudioTier>().unwrap(), AudioTier::Lossy);
        // Ordering: Lossy < Lossless < HiRes
        assert!(AudioTier::Lossy < AudioTier::Lossless);
        assert!(AudioTier::Lossless < AudioTier::HiRes);
        // AudioTier string and quality class mapping
        assert_eq!(AudioTier::HiRes.as_str(), "hires");
        assert_eq!(AudioTier::Lossless.as_str(), "lossless");
        assert_eq!(AudioTier::Lossy.as_str(), "lossy");
        assert_eq!(AudioTier::HiRes.quality_class(), QualityClass::Lossless);
        assert_eq!(AudioTier::Lossless.quality_class(), QualityClass::Lossless);
        assert_eq!(AudioTier::Lossy.quality_class(), QualityClass::Lossy);

        // TASK-145: normalize_audio_quality verification
        assert_eq!(normalize_audio_quality("lossless"), "lossless");
        assert_eq!(normalize_audio_quality("LOSSLESS"), "lossless");
        assert_eq!(normalize_audio_quality("flac"), "lossless");
        assert_eq!(normalize_audio_quality("FLAC"), "lossless");
        assert_eq!(normalize_audio_quality("hires"), "hires");
        assert_eq!(normalize_audio_quality("HIRES"), "hires");
        assert_eq!(normalize_audio_quality("HI_RES"), "hires");
        assert_eq!(normalize_audio_quality("hi-res"), "hires");
        assert_eq!(normalize_audio_quality("HI_RES_LOSSLESS"), "hires");
        assert_eq!(normalize_audio_quality("standard"), "lossy");
        assert_eq!(normalize_audio_quality("STANDARD"), "lossy");
        assert_eq!(normalize_audio_quality("HIGH"), "lossy");
        assert_eq!(normalize_audio_quality("high"), "lossy");
        assert_eq!(normalize_audio_quality("LOW"), "lossy");
        assert_eq!(normalize_audio_quality("low"), "lossy");
        assert_eq!(normalize_audio_quality("normal"), "lossy");
        assert_eq!(normalize_audio_quality("mp3"), "lossy");
        assert_eq!(normalize_audio_quality("aac"), "lossy");
        assert_eq!(normalize_audio_quality("  LOSSLESS \n"), "lossless");
        assert_eq!(normalize_audio_quality("  standard \t"), "lossy");
        assert_eq!(normalize_audio_quality("unknown_fallback"), "lossy");
    }

    /// `tidal_pipeline` guarda `decision.to_string()` en la BD: cada nombre
    /// tiene que volver a leerse como la misma decisión.
    #[test]
    fn quality_decision_kind_round_trips_and_classifies_outcomes() {
        use QualityDecisionKind::*;
        let successes = [
            ReadyExactQuality,
            ReadyProviderFallbackExactQuality,
            ReadyQualityFallback,
            CompletedExactQuality,
            CompletedWithProviderFallback,
            CompletedWithQualityFallback,
            CompletedWithQualityShortfall,
        ];
        let failures = [
            RejectedQuality,
            NoDownloadProvider,
            UnavailableFromProvider,
            EntitlementDenied,
            AuthInvalid,
            RateLimited,
            TemporaryFailure,
        ];
        for kind in successes.into_iter().chain(failures) {
            assert_eq!(kind.to_string(), kind.as_str());
            assert_eq!(kind.as_str().parse::<QualityDecisionKind>(), Ok(kind));
            assert_eq!(kind.is_success(), successes.contains(&kind), "{kind:?}");
            // Solo se reintenta lo transitorio: cuota y fallos temporales.
            assert_eq!(
                kind.is_retryable(),
                matches!(kind, RateLimited | TemporaryFailure),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn quality_class_tier_and_format_predicates() {
        // El manifiesto guarda el nombre de la clase tal cual.
        assert_eq!(QualityClass::HiRes.to_string(), "HiRes");
        assert_eq!(QualityClass::Lossless.to_string(), "Lossless");
        assert_eq!(QualityClass::Lossy.to_string(), "Lossy");
        let classes = [
            (QualityClass::HiRes, (true, true, false)),
            (QualityClass::Lossless, (false, true, false)),
            (QualityClass::Lossy, (false, false, true)),
        ];
        for (class, expected) in classes {
            let got = (class.is_hires(), class.is_lossless(), class.is_lossy());
            assert_eq!(got, expected, "{class:?}");
        }
        let tiers = [
            (AudioTier::HiRes, (true, true, false)),
            (AudioTier::Lossless, (false, true, false)),
            (AudioTier::Lossy, (false, false, true)),
        ];
        for (tier, expected) in tiers {
            let got = (tier.is_hires(), tier.is_lossless(), tier.is_lossy());
            assert_eq!(got, expected, "{tier:?}");
            assert_eq!(tier.to_string().parse::<AudioTier>(), Ok(tier));
        }
        let formats = [
            (FormatId::Mp3_320, false),
            (FormatId::LosslessCd, false),
            (FormatId::HiRes96, true),
            (FormatId::HiResLossless, true),
        ];
        for (format, hires) in formats {
            assert_eq!(format.is_hires(), hires, "{format:?}");
        }
    }

    #[test]
    fn classify_audio_tier_boundaries_between_cd_and_hires() {
        // 48 kHz no es Hi-Res; por encima sí, también en kHz.
        let cases = [
            (
                Some(16),
                Some(48_000),
                None,
                Some("FLAC"),
                AudioTier::Lossless,
            ),
            (Some(16), Some(48), None, Some("FLAC"), AudioTier::Lossless),
            (None, Some(96), None, Some("FLAC"), AudioTier::HiRes),
            (None, Some(96_000), None, None, AudioTier::HiRes),
            // 16 bits bastan para lossless aunque falte el códec.
            (Some(16), None, None, None, AudioTier::Lossless),
            // El atajo «hay bitrate ⇒ lossy» es solo sin códec ni profundidad.
            (
                Some(16),
                Some(44_100),
                Some(1_411),
                Some("FLAC"),
                AudioTier::Lossless,
            ),
        ];
        for (bit_depth, sample_rate, bitrate, codec, expected) in cases {
            assert_eq!(
                classify_audio_tier(bit_depth, sample_rate, bitrate, codec),
                expected,
                "{bit_depth:?} {sample_rate:?} {bitrate:?} {codec:?}"
            );
        }
    }

    /// Forma de los fallbacks entre servicios: la etiqueta del proveedor llega
    /// como calidad y como formato a la vez, sin profundidad de bits.
    #[test]
    fn is_quality_inferior_ranks_every_provider_label() {
        let inferior = |requested: &str, label: &str| {
            QualityPolicy::is_quality_inferior(Some(requested), Some(label), Some(label), None)
        };
        for label in [
            "HIGH", "LOW", "LOSSY", "320", "AAC", "MP3", "M4A", "OGG", "OPUS",
        ] {
            assert!(inferior("lossless", label), "{label} no llega a lossless");
        }
        for label in ["LOSSLESS", "FLAC", "ALAC", "WAV", "AIFF", "CD"] {
            assert!(!inferior("lossless", label), "{label} es lossless");
            assert!(inferior("hires", label), "{label} no llega a Hi-Res");
        }
        for label in ["HIRES", "HI_RES_LOSSLESS"] {
            assert!(!inferior("hires", label), "{label} es Hi-Res");
        }
        // 24 bits verificados son Hi-Res aunque la etiqueta diga lossless.
        assert!(!QualityPolicy::is_quality_inferior(
            Some("hires"),
            Some("lossless"),
            Some("FLAC"),
            Some(24)
        ));
        // Un contenedor lossy manda sobre una etiqueta lossless (Tidal sirve
        // AAC etiquetado LOSSLESS a cuentas sin Hi-Res).
        for format in ["AAC", "MP3", "M4A", "OGG", "OPUS"] {
            assert!(
                QualityPolicy::is_quality_inferior(
                    Some("lossless"),
                    Some("lossless"),
                    Some(format),
                    Some(16)
                ),
                "{format}"
            );
        }
        // Y una etiqueta lossy manda sobre la profundidad: 16 bits no hacen
        // lossless un stream etiquetado LOSSY, HIGH o 320.
        for label in ["LOSSY", "HIGH", "320"] {
            assert!(
                QualityPolicy::is_quality_inferior(Some("lossless"), Some(label), None, Some(16)),
                "{label}"
            );
        }
    }

    #[test]
    fn evaluate_preflight_rejects_unless_fallback_is_allowed_and_not_strict() {
        let inferior_candidate = |strict: bool, allow: bool| {
            QualityPolicy::evaluate_preflight(
                "lossless",
                Some("lossy"),
                Some("AAC"),
                Some(16),
                "tidal",
                "tidal",
                strict,
                allow,
            )
            .decision
        };
        assert_eq!(
            inferior_candidate(true, true),
            QualityDecisionKind::RejectedQuality
        );
        assert_eq!(
            inferior_candidate(false, false),
            QualityDecisionKind::RejectedQuality
        );
        assert_eq!(
            inferior_candidate(false, true),
            QualityDecisionKind::ReadyQualityFallback
        );

        // Sin inferioridad, la política relajada no inventa un fallback.
        let exact = QualityPolicy::evaluate_preflight(
            "lossless",
            Some("lossless"),
            Some("FLAC"),
            Some(16),
            "tidal",
            "tidal",
            false,
            true,
        );
        assert_eq!(exact.decision, QualityDecisionKind::ReadyExactQuality);
        assert!(!exact.quality_fallback_used);
        assert_eq!(exact.effective_quality, "lossless");

        // Formato pedido: mp3 para las peticiones lossy, flac para el resto.
        for (requested, format) in [
            ("MP3", "mp3"),
            ("high", "mp3"),
            ("320", "mp3"),
            ("lossless", "flac"),
            ("hires", "flac"),
        ] {
            let decision = QualityPolicy::evaluate_preflight(
                requested,
                Some("lossy"),
                Some("MP3"),
                None,
                "tidal",
                "tidal",
                false,
                true,
            );
            assert_eq!(decision.requested_format, format, "{requested}");
        }
    }

    #[test]
    fn requested_quality_predicates_cover_labels_and_qobuz_format_ids() {
        for requested in [
            "hires",
            "HI_RES",
            "Hi-Res",
            "max",
            "24-192",
            "24/96",
            "HiRes Lossless",
            "Hi-Res 24/192",
            "HI_RES (MQA)",
            "7",
            "27",
        ] {
            assert!(QualityPolicy::is_hires_requested(requested), "{requested}");
            assert!(
                QualityPolicy::is_lossless_or_hires(requested),
                "{requested}"
            );
        }
        for requested in ["lossless", "FLAC", "CD", "16/44.1", "6"] {
            assert!(!QualityPolicy::is_hires_requested(requested), "{requested}");
            assert!(
                QualityPolicy::is_lossless_or_hires(requested),
                "{requested}"
            );
        }
        for requested in ["high", "5", "mp3", ""] {
            assert!(!QualityPolicy::is_hires_requested(requested), "{requested}");
            assert!(
                !QualityPolicy::is_lossless_or_hires(requested),
                "{requested}"
            );
        }
    }

    #[test]
    fn minimum_floor_reads_bitrate_evidence_and_ignores_a_zero_bitrate() {
        assert!(QualityPolicy::is_below_minimum_floor(
            Some("MP3 128kbps"),
            None,
            None
        ));
        assert!(QualityPolicy::is_below_minimum_floor(None, None, Some(256)));
        assert!(!QualityPolicy::is_below_minimum_floor(
            Some("320"),
            None,
            None
        ));
        assert!(!QualityPolicy::is_below_minimum_floor(
            Some("lossless"),
            None,
            None
        ));
        // Un bitrate 0 es «desconocido», no 0 kbps: manda la etiqueta.
        assert!(!is_below_provider_floor(
            "qobuz",
            false,
            Some(0),
            Some("320")
        ));
    }

    #[test]
    fn evaluate_stream_resolution_policy_edges() {
        use QualityDecisionKind::*;
        let resolve = |requested: &str, quality: &str, codec: &str, bd: i32, sr: f64| {
            QualityPolicy::evaluate_stream_resolution(
                requested, quality, codec, bd, sr, "tidal", "tidal", true, false, 320,
            )
        };
        // Una petición lossy servida en AAC es exacta, no un fallback.
        let lossy = resolve("high", "high", "AAC", 0, 0.0);
        assert_eq!(lossy.decision, CompletedExactQuality);
        assert_eq!(lossy.requested_format, "mp3");
        // 24 bits a 44.1 kHz y 16 bits a 96 kHz ya son Hi-Res: sin déficit.
        assert_eq!(
            resolve("hires", "hires", "FLAC", 24, 44_100.0).decision,
            CompletedExactQuality
        );
        assert_eq!(
            resolve("hires", "hires", "FLAC", 16, 96_000.0).decision,
            CompletedExactQuality
        );
        // Un format_id Hi-Res de Qobuz servido a 16/44.1 es déficit.
        assert_eq!(
            resolve("27", "lossless", "FLAC", 16, 44_100.0).decision,
            CompletedWithQualityShortfall
        );

        // strict manda aunque se permita el fallback.
        let strict_with_fallback = QualityPolicy::evaluate_stream_resolution(
            "lossless", "lossy", "AAC", 16, 44_100.0, "tidal", "tidal", true, true, 320,
        );
        assert_eq!(strict_with_fallback.decision, RejectedQuality);
        // Con suelo 128 la etiqueta gruesa «low» no basta para rechazar.
        let coarse_low = QualityPolicy::evaluate_stream_resolution(
            "lossless",
            "low",
            "AAC",
            0,
            0.0,
            "soundcloud",
            "soundcloud",
            false,
            true,
            128,
        );
        assert_eq!(coarse_low.decision, CompletedWithQualityFallback);
    }

    #[test]
    fn hires_shortfall_reports_the_verified_format_only_when_it_is_known() {
        let shortfall = |bd: i32, sr: f64| {
            let decision = QualityPolicy::evaluate_stream_resolution(
                "hires", "LOSSLESS", "FLAC", bd, sr, "qobuz", "qobuz", true, false, 320,
            );
            assert_eq!(
                decision.decision,
                QualityDecisionKind::CompletedWithQualityShortfall
            );
            (decision.effective_quality, decision.reason.expect("reason"))
        };
        let (effective, reason) = shortfall(16, 48_000.0);
        assert_eq!(effective, "FLAC 16bit/48.0kHz");
        assert!(reason.ends_with("(16bit/48.0kHz)"), "{reason}");
        // Sin STREAMINFO completo se conserva la etiqueta del proveedor, y el
        // motivo asume CD para lo que falte.
        for (bd, sr) in [(0, 0.0), (0, 44_100.0), (16, 0.0)] {
            let (effective, reason) = shortfall(bd, sr);
            assert_eq!(effective, "LOSSLESS", "{bd}/{sr}");
            assert!(reason.ends_with("(16bit/44.1kHz)"), "{reason}");
        }
    }
}
