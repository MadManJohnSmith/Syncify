//! Adaptador Spotify para el contrato de sincronización (seam 2): favoritos
//! vía `LibrarySource` y páginas de playlists, álbumes y artistas para el
//! recorrido completo del ADR-0006 (decisiones 11-12).
//!
//! Los ítems viajan crudos, igual que en el adaptador Qobuz: el importador
//! del servicio los decodifica con sus tipos. El adaptador solo decide el
//! tamaño de página, lee el total una vez y expone la huella por playlist
//! (`snapshot_id`, A-02).
//!
//! Errores: 401/403 → `AuthExpired` (detiene solo esa cuenta, decisión 20);
//! 429 lo reintenta el `HttpRetryPolicy` del cliente respetando `Retry-After`
//! con el techo de `rate_limiter`; el resto de fallos transitorios se
//! devuelven como `Retryable` para el backoff del job.

use super::source::{
    classify_provider_error, serialize_source_items, source_error_from_message, CollectionPage,
    FavoritesPage, LibrarySource, SourceError, SourceErrorKind,
};

/// Tamaño de página de Spotify para favoritos, álbumes y playlists (el máximo
/// que acepta la API; `/me/following` usa el mismo límite).
pub const SPOTIFY_PAGE_SIZE: i64 = 50;

/// Taxonomía del contrato para los errores de Spotify.
pub fn classify_spotify_error(message: &str) -> SourceErrorKind {
    classify_provider_error(message, "Spotify API error (", &[])
}

pub struct SpotifyLibrarySource<'a> {
    client: &'a crate::services::SpotifyClient,
}

impl<'a> SpotifyLibrarySource<'a> {
    pub fn new(client: &'a crate::services::SpotifyClient) -> Self {
        Self { client }
    }

    /// Página de álbumes guardados (`/me/albums`). Sin huella: Spotify no
    /// publica una versión por álbum guardado.
    pub async fn fetch_albums_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let page = self
            .client
            .get_saved_albums(offset as i32, SPOTIFY_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_spotify_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Spotify", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }

    /// Página de artistas seguidos (`/me/following`, cursor `after`).
    pub async fn fetch_artists_page(
        &self,
        after: Option<&str>,
    ) -> Result<CollectionPage, SourceError> {
        let response = self
            .client
            .get_followed_artists(after, SPOTIFY_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_spotify_error))?;
        let artists = response.artists;
        Ok(CollectionPage {
            items: serialize_source_items("Spotify", artists.items)?,
            reported_total: artists.total.map(i64::from),
            fingerprints: Vec::new(),
            next_cursor: artists.cursors.and_then(|cursor| cursor.after),
        })
    }

    #[allow(dead_code)]
    // Huella de playlist: la cubren los tests de #66 y el sync de playlists la adoptará; el bin aún no la llama.
    /// Página de playlists del usuario con su `snapshot_id` (A-02).
    pub async fn fetch_playlists_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let page = self
            .client
            .get_playlists(offset as i32, SPOTIFY_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_spotify_error))?;
        let fingerprints = page
            .items
            .iter()
            .map(|playlist| playlist.snapshot_id.clone())
            .collect();
        Ok(CollectionPage {
            items: serialize_source_items("Spotify", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
            fingerprints,
            next_cursor: None,
        })
    }
}

impl LibrarySource for SpotifyLibrarySource<'_> {
    fn service_name(&self) -> &str {
        "spotify"
    }

    fn favorites_page_size(&self) -> i64 {
        SPOTIFY_PAGE_SIZE
    }

    async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
        let page = self
            .client
            .get_saved_tracks(offset as i32, SPOTIFY_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_spotify_error))?;
        Ok(FavoritesPage {
            items: serialize_source_items("Spotify", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_requires_auth_and_three_digit_statuses() {
        assert_eq!(
            classify_spotify_error("RequiresAuth: Spotify token expired"),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_spotify_error("Spotify API error (401 Unauthorized): expired"),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_spotify_error("Spotify API error (404 Not Found): missing"),
            SourceErrorKind::Permanent
        );
        assert_eq!(
            classify_spotify_error("Spotify API error (4012): non-three-digit"),
            SourceErrorKind::Retryable
        );
        assert_eq!(
            classify_spotify_error("Spotify parse error: track 401"),
            SourceErrorKind::Retryable
        );
    }
}
