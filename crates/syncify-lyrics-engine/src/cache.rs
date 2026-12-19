//! Caché en memoria de resoluciones por identidad (artista, título, álbum);
//! pre-carga y limpieza solo para pruebas.

use std::collections::HashMap;
use std::sync::RwLock;

use syncify_lyrics_domain::LyricsResolution;

/// Identity-level in-memory lyrics cache guarded by a monotonically increasing
/// generation so in-flight resolutions started before invalidation never
/// repopulate the cache after a credential or settings change.
pub(crate) struct LyricsCacheStore {
    pub(crate) generation: u64,
    pub(crate) entries: Option<HashMap<String, (LyricsResolution, Option<String>)>>,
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
#[allow(dead_code)] // Cubierta por `tests/batch_cache_optimization_and_parity_test.rs`.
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
        cache.insert(cache_key, (resolution, sidecar));
    }
}
