//! Adaptador Tidal para el contrato de sincronización (seam 2): favoritos vía
//! `LibrarySource` y páginas de playlists, álbumes y artistas para el
//! recorrido completo (ADR-0006, decisiones 11-12).
//!
//! Tidal no publica una versión por playlist: la huella disponible es el
//! conteo de pistas (`numberOfTracks`). Los ítems viajan crudos, como en los
//! demás adaptadores.
//!
//! Errores: el cliente ya marca 401/403 con `RequiresAuth:`; el adaptador lo
//! mapea a `AuthExpired`. Los 429 los reintenta el cliente respetando
//! `Retry-After` (con el techo de `rate_limiter`); si persiste, se devuelve
//! `Retryable` para el backoff del job.

use super::source::{
    classify_provider_error, serialize_source_items, source_error_from_message, CollectionPage,
    FavoritesPage, LibrarySource, SourceError, SourceErrorKind,
};

/// Tamaño de página del adaptador Tidal. La API acepta hasta 100; 50 mantiene
/// el mismo ritmo conservador que los demás brazos.
pub const TIDAL_PAGE_SIZE: i64 = 50;

/// Taxonomía del contrato para los errores de Tidal.
pub fn classify_tidal_error(message: &str) -> SourceErrorKind {
    classify_provider_error(message, "Tidal API error ", &["HTTP "])
}

pub struct TidalLibrarySource<'a> {
    client: &'a crate::services::TidalClient,
}

impl<'a> TidalLibrarySource<'a> {
    pub fn new(client: &'a crate::services::TidalClient) -> Self {
        Self { client }
    }

    /// Página de álbumes favoritos (`/users/{id}/favorites/albums`).
    pub async fn fetch_albums_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let page = self
            .client
            .get_favorite_albums(offset as i32, TIDAL_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_tidal_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Tidal", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }

    /// Página de artistas favoritos (`/users/{id}/favorites/artists`).
    pub async fn fetch_artists_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let page = self
            .client
            .get_favorite_artists(offset as i32, TIDAL_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_tidal_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Tidal", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }

    #[allow(dead_code)]
    // Huella de playlist: la cubren los tests de #66 y el sync de playlists la adoptará; el bin aún no la llama.
    /// Página de playlists. Tidal no expone `snapshot_id`: la huella es el
    /// conteo de pistas que declara cada playlist.
    pub async fn fetch_playlists_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let page = self
            .client
            .get_playlists(offset as i32, TIDAL_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_tidal_error))?;
        let fingerprints = page
            .items
            .iter()
            .map(|playlist| Some(playlist.track_count.to_string()))
            .collect();
        Ok(CollectionPage {
            items: serialize_source_items("Tidal", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
            fingerprints,
            next_cursor: None,
        })
    }
}

impl LibrarySource for TidalLibrarySource<'_> {
    fn service_name(&self) -> &str {
        "tidal"
    }

    fn favorites_page_size(&self) -> i64 {
        TIDAL_PAGE_SIZE
    }

    async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
        let page = self
            .client
            .get_favorites(offset as i32, TIDAL_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_tidal_error))?;
        Ok(FavoritesPage {
            items: serialize_source_items("Tidal", page.items)?,
            reported_total: (page.total >= 0).then_some(page.total as i64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_auth_statuses_and_requires_auth_to_auth_expired() {
        assert_eq!(
            classify_tidal_error("RequiresAuth: Tidal API authentication failed (HTTP 401)"),
            SourceErrorKind::AuthExpired
        );
        assert_eq!(
            classify_tidal_error("Tidal API error 403: forbidden"),
            SourceErrorKind::AuthExpired
        );
    }
}
