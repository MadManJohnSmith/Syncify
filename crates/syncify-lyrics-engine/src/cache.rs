//! Caché en memoria de resoluciones por identidad (artista, título, álbum);
//! pre-carga y limpieza solo para pruebas.

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use syncify_lyrics_domain::LyricsResolution;

use crate::failures::LyricsSourceFailure;

/// Cuánto se recuerda un «no hay letra» debido a un fallo temporal. Evita
/// repetir la búsqueda dentro de una misma descarga sin callarla después.
const TEMPORARY_FAILURE_TTL: Duration = Duration::from_secs(10 * 60);

/// Lo que se resolvió para una identidad, con lo que contestó cada Fuente.
#[derive(Debug, Clone)]
pub(crate) struct CachedLyrics {
    pub(crate) resolution: LyricsResolution,
    pub(crate) sidecar: Option<String>,
    pub(crate) failures: Vec<LyricsSourceFailure>,
    /// `None`: vale mientras viva el proceso.
    pub(crate) expires_at: Option<Instant>,
}

impl CachedLyrics {
    pub(crate) fn new(
        resolution: LyricsResolution,
        sidecar: Option<String>,
        failures: Vec<LyricsSourceFailure>,
    ) -> Self {
        let temporary = resolution.status != syncify_lyrics_domain::ResolutionStatus::Resolved
            && failures.iter().any(|failure| failure.kind.is_temporary());
        Self {
            resolution,
            sidecar,
            failures,
            expires_at: temporary.then(|| Instant::now() + TEMPORARY_FAILURE_TTL),
        }
    }

    pub(crate) fn is_fresh(&self) -> bool {
        self.expires_at.is_none_or(|at| Instant::now() < at)
    }
}

/// Identity-level in-memory lyrics cache guarded by a monotonically increasing
/// generation so in-flight resolutions started before invalidation never
/// repopulate the cache after a credential or settings change.
pub(crate) struct LyricsCacheStore {
    pub(crate) generation: u64,
    pub(crate) entries: Option<HashMap<String, CachedLyrics>>,
}

pub(crate) static LYRICS_CACHE: RwLock<LyricsCacheStore> = RwLock::new(LyricsCacheStore {
    generation: 0,
    entries: None,
});

/// Clear in-memory lyrics cache and advance its invalidation generation.
pub fn clear_lyrics_cache() {
    if let Ok(mut guard) = LYRICS_CACHE.write() {
        guard.generation = guard.generation.wrapping_add(1);
        guard.entries = Some(HashMap::new());
    }
}

/// Pre-seed lyrics cache (useful for testing)
pub fn set_cached_lyrics(
    artist: &str,
    title: &str,
    album: Option<&str>,
    resolution: LyricsResolution,
    sidecar: Option<String>,
) {
    let cache_key = format!(
        "{}:::{}:::{}",
        artist.to_lowercase().trim(),
        title.to_lowercase().trim(),
        album.unwrap_or("").to_lowercase().trim()
    );
    if let Ok(mut guard) = LYRICS_CACHE.write() {
        let cache = guard.entries.get_or_insert_with(HashMap::new);
        cache.insert(
            cache_key,
            CachedLyrics::new(resolution, sidecar, Vec::new()),
        );
    }
}
