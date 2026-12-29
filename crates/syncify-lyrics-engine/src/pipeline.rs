//! Servicio de integración para los pipelines de descarga (Qobuz / Tidal):
//! resolución + sidecar con caché por identidad. La fachada aporta el
//! constructor que consume la configuración persistida.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use syncify_lyrics_domain::{
    lyrics_query, native_candidate_wins, LyricsResolution, RecordingKind, ResolutionStatus,
    SyncLevel,
};

use crate::cache::{CachedLyrics, LYRICS_CACHE};
use crate::client::{response_sync_level, LyricsClient};
use crate::config::{LyricsEngineConfig, LyricsStoragePolicy};
use crate::failures::LyricsSourceFailure;
use crate::native::{fetch_tidal_native_lyrics, TidalNativeAccess};
use crate::refine::restore_censored_resolution;
use crate::types::{LyricsResponse, ReleaseHints};

/// Generate sidecar `.lrc` file content (only for valid synced lyrics)
pub fn generate_sidecar_lrc(resolution: &LyricsResolution) -> Option<String> {
    resolution.generate_sidecar_lrc()
}

/// Lo que una descarga recibe del motor: la letra (o por qué no la hay), el `.lrc`
/// si el formato de guardado lo pide, y qué falló en cada Fuente.
#[derive(Debug, Clone)]
pub struct LyricsDelivery {
    pub resolution: LyricsResolution,
    pub sidecar: Option<String>,
    pub failures: Vec<LyricsSourceFailure>,
}

/// Explicit integration interface for audio download pipelines (Qobuz / Tidal)
pub struct LyricsPipelineService {
    client: LyricsClient,
}

impl LyricsPipelineService {
    /// Motor con cliente y hooks ya inyectados por la fachada.
    pub fn with_client(client: LyricsClient) -> Self {
        Self { client }
    }

    /// Which files the caller may write for the resolved lyric (`storage_format`).
    pub fn storage_policy(&self) -> LyricsStoragePolicy {
        self.client.config().storage_policy()
    }

    /// The sidecar content only leaves the service when the storage format
    /// asks for a `.lrc` file. The identity cache keeps the unfiltered value.
    fn apply_storage_policy(&self, mut delivery: LyricsDelivery) -> LyricsDelivery {
        delivery.sidecar = delivery
            .sidecar
            .filter(|_| self.storage_policy().write_sidecar);
        delivery
    }

    /// Resolve lyrics and extract optional sidecar LRC content without touching audio files.
    pub async fn resolve_lyrics_and_sidecar<'a>(
        &self,
        artist: &str,
        title: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
    ) -> Result<LyricsDelivery, String> {
        self.resolve_generic(artist, title, release.into(), duration_sec)
            .await
            .map(|resolved| self.apply_storage_policy(resolved))
    }

    /// Tidal download pipeline entry point: asks Tidal's own lyrics endpoint
    /// (unless the user switched it off) and lets the candidate compete with
    /// the generic engine. A failed or empty request is logged and the generic
    /// result stands, so enabling the native source can never cost a lyric.
    pub async fn resolve_lyrics_and_sidecar_with_tidal<'a>(
        &self,
        access: &TidalNativeAccess,
        artist: &str,
        title: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
    ) -> Result<LyricsDelivery, String> {
        // Una instrumental no pregunta a nadie, tampoco al propio servicio.
        let sings = lyrics_query(artist, title).kind != RecordingKind::Instrumental;
        let native = if sings && self.client.config().tidal_native_enabled {
            let request = fetch_tidal_native_lyrics(&self.client.client, access);
            match tokio::time::timeout(std::time::Duration::from_secs(10), request).await {
                Ok(Ok(candidate)) => candidate,
                Ok(Err(error)) => {
                    tracing::info!(error = %error, "[LyricsPipeline] Tidal native lyrics unavailable");
                    None
                }
                Err(_) => {
                    tracing::info!("[LyricsPipeline] Tidal native lyrics request timed out");
                    None
                }
            }
        } else {
            None
        };
        self.resolve_lyrics_and_sidecar_competing(artist, title, release, duration_sec, native)
            .await
    }

    /// Resolve with a provider-native candidate competing against the generic
    /// engine (ADR-0017 decision 4, LY14/#192).
    ///
    /// The caller fetches the candidate through its own gateway and hands over
    /// the parsed payload: the Tidal pipeline has the track id and the account
    /// token, and the engine never reaches for them on its own. (That gateway
    /// stays unwired until the LY13/#182 spike confirms the endpoint.) The
    /// candidate is judged like any other Fuente — the same validity and
    /// language policy — and then wins only if its **Nivel de sincronía** is
    /// strictly finer than the accepted generic result; on a tie the generic
    /// source keeps its priority. `None`, a policy rejection or a coarser
    /// payload yields exactly what `resolve_lyrics_and_sidecar` returns, so a
    /// provider without a confirmed native endpoint cannot change resolution.
    pub async fn resolve_lyrics_and_sidecar_competing<'a>(
        &self,
        artist: &str,
        title: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
        native: Option<LyricsResponse>,
    ) -> Result<LyricsDelivery, String> {
        let LyricsDelivery {
            resolution: generic,
            failures,
            ..
        } = self
            .resolve_generic(artist, title, release.into(), duration_sec)
            .await?;
        let native = native.map(|mut lyrics| {
            lyrics.refine(artist, title, duration_sec);
            lyrics
        });
        // La que pierde puede decir las palabras tapadas de la que gana.
        let texts = [
            native.as_ref().map(LyricsResponse::full_text),
            (generic.status == ResolutionStatus::Resolved)
                .then(|| resolution_text(&generic))
                .flatten(),
        ];
        let mut winner = compete_with_native(&self.client.config(), title, generic, native);
        if winner.status == ResolutionStatus::Resolved {
            for text in texts.iter().flatten() {
                restore_censored_resolution(&mut winner, text);
            }
        }
        let sidecar = if winner.status == ResolutionStatus::Resolved {
            winner.generate_sidecar_lrc()
        } else {
            None
        };
        Ok(self.apply_storage_policy(LyricsDelivery {
            resolution: winner,
            sidecar,
            failures,
        }))
    }

    /// Generic cascade with the identity cache. The cache stores this outcome
    /// only, so an offered native candidate is re-judged on every call instead
    /// of being frozen into the cached identity.
    async fn resolve_generic(
        &self,
        artist: &str,
        title: &str,
        release: ReleaseHints<'_>,
        duration_sec: f64,
    ) -> Result<LyricsDelivery, String> {
        let cache_key = format!(
            "{}:::{}:::{}",
            artist.to_lowercase().trim(),
            title.to_lowercase().trim(),
            release.album.unwrap_or("").to_lowercase().trim()
        );

        // Check identity cache and snapshot generation before any async probe.
        let generation = match LYRICS_CACHE.read() {
            Ok(guard) => {
                if let Some(ref cache) = guard.entries {
                    if let Some(cached) = cache.get(&cache_key).filter(|c| c.is_fresh()) {
                        tracing::debug!(
                            "[LyricsPipeline] Reusing cached lyrics for '{} - {}'",
                            artist,
                            title
                        );
                        return Ok(LyricsDelivery {
                            resolution: cached.resolution.clone(),
                            sidecar: cached.sidecar.clone(),
                            failures: cached.failures.clone(),
                        });
                    }
                }
                guard.generation
            }
            Err(_) => 0,
        };

        let report = self
            .client
            .orchestrate_resolution_reporting(artist, title, release, duration_sec, &HashSet::new())
            .await;
        let resolution = report.resolution;

        let sidecar_content = if resolution.status == ResolutionStatus::Resolved {
            resolution.generate_sidecar_lrc()
        } else {
            None
        };

        let delivery = LyricsDelivery {
            resolution,
            sidecar: sidecar_content,
            failures: report.failures,
        };

        // Only populate the cache if no invalidation occurred while probing.
        if let Ok(mut guard) = LYRICS_CACHE.write() {
            if guard.generation == generation {
                let cache = guard.entries.get_or_insert_with(HashMap::new);
                cache.insert(
                    cache_key,
                    CachedLyrics::new(
                        delivery.resolution.clone(),
                        delivery.sidecar.clone(),
                        delivery.failures.clone(),
                    ),
                );
            }
        }

        Ok(delivery)
    }
}

/// Lyric text of a resolution, whichever copy it carries.
fn resolution_text(resolution: &LyricsResolution) -> Option<String> {
    resolution
        .synced_content
        .clone()
        .or_else(|| resolution.plain_text.clone())
        .or_else(|| {
            let lines: Vec<&str> = resolution.lines.iter().map(|l| l.words.as_str()).collect();
            (!lines.is_empty()).then(|| lines.join("\n"))
        })
}

/// Chooses between the accepted generic resolution and an optional
/// provider-native candidate. Pure: no I/O, no cache, no network.
///
/// Policy first (a native payload that is not genuine lyrics or does not match
/// the preferred language is dropped, exactly as the cascade drops a Fuente),
/// then the sync level, then source priority (the tie keeps the generic
/// result). It never lowers the accepted level, so a native probe cannot
/// degrade what the generic engine already resolved.
pub fn compete_with_native(
    config: &LyricsEngineConfig,
    title: &str,
    generic: LyricsResolution,
    native: Option<LyricsResponse>,
) -> LyricsResolution {
    let Some(native) = native else {
        return generic;
    };
    if !LyricsClient::content_matches_policy(&native, title, config) {
        tracing::debug!(
            "[LyricsPipeline] Provider-native candidate rejected by the lyrics policy; keeping the generic result"
        );
        return generic;
    }

    let generic_level = (generic.status == ResolutionStatus::Resolved)
        .then(|| SyncLevel::from_sync_type(&generic.sync_type));
    let native_level = response_sync_level(&native);
    if !native_candidate_wins(native_level, generic_level) {
        tracing::debug!(
            native = ?native_level,
            generic = ?generic_level,
            "[LyricsPipeline] Provider-native candidate did not beat the generic result"
        );
        return generic;
    }

    tracing::info!(
        native = ?native_level,
        generic = ?generic_level,
        "[LyricsPipeline] Provider-native lyrics won the quality comparison"
    );
    native.to_domain_resolution()
}
