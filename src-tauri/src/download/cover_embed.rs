//! #623: single decision for the FLAC CoverFront payload.
//!
//! Qobuz and the Tidal pipeline both resolve a static cover and, when the
//! animated-cover sidecar setting is on, an animated WebP. They used to repeat
//! the same branch ladder to decide what to embed. This module is the one place
//! that decides, so both providers can never drift:
//!
//! - `dl_embed_animated_cover` on + a valid animated WebP within 8 MB: embed the
//!   animated payload verbatim (`image/webp`, real canvas dimensions).
//! - otherwise: keep the historical static JPEG cover (the animated bytes are
//!   still usable as a source for the static conversion when no JPEG exists).
//! - an animated cover above 8 MB is discarded with a `tracing::warn!`.

use syncify_core_domain::byte_validators::WebpByteValidator;
use syncify_flac_writer::MAX_EMBEDDED_ANIMATED_WEBP_BYTES;

/// KV setting key controlling how animated and static covers coexist when
/// `dl_embed_animated_cover` is enabled (ADR-0032).
pub const ANIMATED_COVER_COEXISTENCE_KEY: &str = "dl_animated_cover_coexistence";

/// How animated and static artwork coexist when animated cover embedding is active (ADR-0032).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimatedCoverCoexistence {
    /// Default (Symfonium-compatible): FLAC carries ONLY the animated WebP as
    /// `CoverFront`; static cover is written outside as `cover.jpg` in the album folder.
    #[default]
    AnimatedInStaticOut,
    /// FLAC carries the animated WebP as `CoverFront` AND the static cover as a
    /// secondary `PictureType::Other` block (`Syncify Static Cover`).
    BothEmbedded,
}

impl AnimatedCoverCoexistence {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AnimatedInStaticOut => "animated_in_static_out",
            Self::BothEmbedded => "both_embedded",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "both_embedded" => Self::BothEmbedded,
            _ => Self::AnimatedInStaticOut,
        }
    }

    pub async fn load_from_db(db: &sqlx::SqlitePool) -> Self {
        sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
            .bind(ANIMATED_COVER_COEXISTENCE_KEY)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
            .map(|v| Self::parse(&v))
            .unwrap_or_default()
    }
}

/// The cover payload chosen for the FLAC PICTURE block(s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedFlacCover {
    pub cover_data: Option<Vec<u8>>,
    pub embed_animated_cover: bool,
    pub cover_source: Option<String>,
    /// Populated only in `BothEmbedded` mode when animated WebP is chosen for `CoverFront`.
    pub secondary_static_cover_data: Option<Vec<u8>>,
    /// Set in `AnimatedInStaticOut` mode when animated WebP is chosen for `CoverFront`
    /// so any prior secondary static PICTURE block is stripped (Symfonium invariant).
    pub clear_secondary_static_cover: bool,
}

fn is_valid_animated_webp(bytes: &[u8]) -> bool {
    WebpByteValidator::validate_animated_webp(bytes)
        .map(|info| info.is_animated && info.canvas_width > 0 && info.canvas_height > 0)
        .unwrap_or(false)
}

/// Choose the FLAC CoverFront payload using the default `AnimatedInStaticOut` coexistence mode.
///
/// `static_cover` is the provider JPEG/PNG; `animated_cover` is the Apple Music
/// WebP when it was downloaded. `embed_animated_cover` is the user setting.
pub fn select_flac_cover(
    static_cover: Option<&[u8]>,
    animated_cover: Option<&[u8]>,
    embed_animated_cover: bool,
    static_source: &str,
    animated_source: &str,
) -> SelectedFlacCover {
    select_flac_cover_with_mode(
        static_cover,
        animated_cover,
        embed_animated_cover,
        AnimatedCoverCoexistence::default(),
        static_source,
        animated_source,
    )
}

/// Choose the FLAC PICTURE payload(s) honouring both `embed_animated_cover` and
/// the user's [`AnimatedCoverCoexistence`] mode (ADR-0032).
pub fn select_flac_cover_with_mode(
    static_cover: Option<&[u8]>,
    animated_cover: Option<&[u8]>,
    embed_animated_cover: bool,
    coexistence: AnimatedCoverCoexistence,
    static_source: &str,
    animated_source: &str,
) -> SelectedFlacCover {
    let animated = animated_cover.filter(|bytes| is_valid_animated_webp(bytes));

    if embed_animated_cover {
        if let Some(bytes) = animated {
            if bytes.len() > MAX_EMBEDDED_ANIMATED_WEBP_BYTES {
                tracing::warn!(
                    size = bytes.len(),
                    limit = MAX_EMBEDDED_ANIMATED_WEBP_BYTES,
                    "Animated cover exceeds the 8 MB embed limit; using the static cover"
                );
            } else {
                let (secondary_static_cover_data, clear_secondary_static_cover) = match coexistence
                {
                    AnimatedCoverCoexistence::AnimatedInStaticOut => (None, true),
                    AnimatedCoverCoexistence::BothEmbedded => (
                        static_cover.filter(|b| !b.is_empty()).map(|b| b.to_vec()),
                        false,
                    ),
                };
                return SelectedFlacCover {
                    cover_data: Some(bytes.to_vec()),
                    embed_animated_cover: true,
                    cover_source: Some(animated_source.to_string()),
                    secondary_static_cover_data,
                    clear_secondary_static_cover,
                };
            }
        }
    }

    if let Some(bytes) = static_cover {
        return SelectedFlacCover {
            cover_data: Some(bytes.to_vec()),
            embed_animated_cover: false,
            cover_source: Some(static_source.to_string()),
            secondary_static_cover_data: None,
            clear_secondary_static_cover: false,
        };
    }

    // No static cover: fall back to the animated bytes so the historical
    // conversion path can still produce a bounded static JPEG.
    match animated {
        Some(bytes) => SelectedFlacCover {
            cover_data: Some(bytes.to_vec()),
            embed_animated_cover: false,
            cover_source: Some(animated_source.to_string()),
            secondary_static_cover_data: None,
            clear_secondary_static_cover: false,
        },
        None => SelectedFlacCover {
            cover_data: None,
            embed_animated_cover: false,
            cover_source: None,
            secondary_static_cover_data: None,
            clear_secondary_static_cover: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal valid animated WebP container of a chosen payload size.
    fn animated_webp(payload_len: usize) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02); // animation bit
        data.extend_from_slice(&[0, 0, 0]);
        data.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas width 16
        data.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas height 16
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(payload_len as u32).to_le_bytes());
        // Frame header of 16 bytes + a VP8L sub-chunk that fills the rest (>= 24 bytes).
        let mut frame = vec![0u8; payload_len];
        if payload_len >= 24 {
            frame[16..20].copy_from_slice(b"VP8L");
            frame[20..24].copy_from_slice(&((payload_len - 24) as u32).to_le_bytes());
        }
        data.extend_from_slice(&frame);
        data
    }

    const STATIC_JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0];

    #[test]
    fn setting_off_keeps_the_static_cover() {
        let animated = animated_webp(64);
        let selected = select_flac_cover(
            Some(STATIC_JPEG),
            Some(&animated),
            false,
            "Static",
            "Animated",
        );
        assert_eq!(selected.cover_data.as_deref(), Some(STATIC_JPEG));
        assert!(!selected.embed_animated_cover);
        assert_eq!(selected.cover_source.as_deref(), Some("Static"));
    }

    #[test]
    fn setting_on_embeds_a_valid_animated_cover_verbatim() {
        let animated = animated_webp(64);
        let selected = select_flac_cover(
            Some(STATIC_JPEG),
            Some(&animated),
            true,
            "Static",
            "Animated",
        );
        assert_eq!(selected.cover_data.as_deref(), Some(animated.as_slice()));
        assert!(selected.embed_animated_cover);
        assert_eq!(selected.cover_source.as_deref(), Some("Animated"));
    }

    #[test]
    fn setting_on_falls_back_when_the_animated_cover_exceeds_8_mb() {
        let oversized = animated_webp(MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        assert!(oversized.len() > MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        let selected = select_flac_cover(
            Some(STATIC_JPEG),
            Some(&oversized),
            true,
            "Static",
            "Animated",
        );
        assert_eq!(selected.cover_data.as_deref(), Some(STATIC_JPEG));
        assert!(!selected.embed_animated_cover);
        assert_eq!(selected.cover_source.as_deref(), Some("Static"));
    }

    #[test]
    fn setting_on_without_animated_cover_keeps_the_static_cover() {
        let selected = select_flac_cover(Some(STATIC_JPEG), None, true, "Static", "Animated");
        assert_eq!(selected.cover_data.as_deref(), Some(STATIC_JPEG));
        assert!(!selected.embed_animated_cover);
    }

    #[test]
    fn no_static_cover_uses_animated_as_conversion_source() {
        let animated = animated_webp(64);
        let selected = select_flac_cover(None, Some(&animated), false, "Static", "Animated");
        assert_eq!(selected.cover_data.as_deref(), Some(animated.as_slice()));
        assert!(!selected.embed_animated_cover);
        assert_eq!(selected.cover_source.as_deref(), Some("Animated"));
    }

    #[test]
    fn no_cover_at_all_yields_nothing() {
        let selected = select_flac_cover(None, None, true, "Static", "Animated");
        assert!(selected.cover_data.is_none());
        assert!(!selected.embed_animated_cover);
        assert!(selected.cover_source.is_none());
    }

    #[test]
    fn coexistence_modes_choose_secondary_static_only_in_both_embedded() {
        let animated = animated_webp(64);
        let default_mode = select_flac_cover_with_mode(
            Some(STATIC_JPEG),
            Some(&animated),
            true,
            AnimatedCoverCoexistence::AnimatedInStaticOut,
            "Static",
            "Animated",
        );
        assert!(default_mode.embed_animated_cover);
        assert!(default_mode.secondary_static_cover_data.is_none());
        assert!(default_mode.clear_secondary_static_cover);

        let both_mode = select_flac_cover_with_mode(
            Some(STATIC_JPEG),
            Some(&animated),
            true,
            AnimatedCoverCoexistence::BothEmbedded,
            "Static",
            "Animated",
        );
        assert!(both_mode.embed_animated_cover);
        assert_eq!(both_mode.cover_data.as_deref(), Some(animated.as_slice()));
        assert_eq!(
            both_mode.secondary_static_cover_data.as_deref(),
            Some(STATIC_JPEG)
        );
        assert!(!both_mode.clear_secondary_static_cover);
    }
}
