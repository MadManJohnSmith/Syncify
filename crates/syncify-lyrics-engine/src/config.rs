//! Configuración del motor de letras y política de fuentes en orden de usuario.

use serde::{Deserialize, Serialize};

/// Configuration for the lyrics download engine
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsEngineConfig {
    pub min_sync_level: String,
    pub preferred_language: String,
    pub storage_format: String,
    pub auto_fetch_on_import: bool,
    pub retry_failed: bool,
    pub retry_frequency: String,
    /// Tidal's own lyrics endpoint competes inside the Tidal download pipeline
    /// (ADR-0017 decision 4). It is not a catalog source: the user can only
    /// switch it on or off.
    #[serde(default = "default_true")]
    pub tidal_native_enabled: bool,
    /// Stable source variants in user priority order. Empty means no network sources.
    #[serde(default = "default_lyrics_sources")]
    pub sources: Vec<LyricsSourceSetting>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsSourceSetting {
    pub provider_id: String,
    pub enabled: bool,
    pub priority: i64,
}

pub const LYRICS_SOURCE_IDS: &[&str] = &[
    "apple_music_ttml",
    "spotify_color",
    "musixmatch_richsync",
    "ultrastar",
    "kugou",
    "qqmusic",
    "netease_synced",
    "lyricsplus",
    "lrclib_synced",
    "musixmatch_plain",
    "lrclib_plain",
    "tekstowo_plain",
];

fn default_true() -> bool {
    true
}

/// Which files the automatic writers (download pipelines and the on-demand
/// resolution that has an audio file) may create for a resolved lyric.
/// Derived from `storage_format`; the database copy is never switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsStoragePolicy {
    /// Write the `.lrc` sidecar next to the audio file.
    pub write_sidecar: bool,
    /// Embed the lyrics in the audio file's tags.
    pub embed_in_tags: bool,
}

fn default_lyrics_sources() -> Vec<LyricsSourceSetting> {
    LYRICS_SOURCE_IDS
        .iter()
        .enumerate()
        .map(|(i, id)| LyricsSourceSetting {
            provider_id: (*id).to_string(),
            enabled: true,
            priority: i as i64 + 1,
        })
        .collect()
}

impl LyricsEngineConfig {
    /// `lrc` (and the retired `ttml`, CFGL-03): sidecar and tags. `embedded`:
    /// tags only. `database`: no file is touched. Unknown values keep the
    /// historical behaviour (`lrc`) so a bad row never silently drops lyrics.
    pub fn storage_policy(&self) -> LyricsStoragePolicy {
        match self.storage_format.trim().to_ascii_lowercase().as_str() {
            "embedded" => LyricsStoragePolicy {
                write_sidecar: false,
                embed_in_tags: true,
            },
            "database" => LyricsStoragePolicy {
                write_sidecar: false,
                embed_in_tags: false,
            },
            _ => LyricsStoragePolicy {
                write_sidecar: true,
                embed_in_tags: true,
            },
        }
    }
}

impl Default for LyricsEngineConfig {
    fn default() -> Self {
        Self {
            min_sync_level: "line".to_string(),
            preferred_language: "original".to_string(), // Default = ORIGINAL language, not english
            storage_format: "lrc".to_string(),          // LRC only, no TTML for compatibility
            auto_fetch_on_import: true,
            retry_failed: true,
            retry_frequency: "weekly".to_string(),
            tidal_native_enabled: true,
            sources: default_lyrics_sources(),
        }
    }
}
