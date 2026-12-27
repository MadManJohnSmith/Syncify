//! Adaptador Deezer para el contrato de sincronización (seam 2): favoritos vía
//! `LibrarySource` y páginas de álbumes, artistas, playlists y pistas de
//! playlist para el recorrido completo (ADR-0006, decisiones 11-12 y 14).
//!
//! El total de cada colección lo publica la API en **cada** página; el
//! adaptador lo expone tal cual y el recorrido compartido
//! ([`super::collection`]) lo asigna una sola vez. Sumarlo por página
//! sobrecontaba el reporte de cobertura (#405).
//!
//! Errores: los clientes devuelven `Result<_, String>`; aquí se traducen a la
//! taxonomía del contrato con el mismo criterio que T02. `401/403` (y el
//! prefijo `RequiresAuth`) son `AuthExpired`; `400/404/422` son `Permanent`;
//! un `429` que el cliente ya reintentó respetando `Retry-After`, un `5xx` o
//! un fallo de transporte son `Retryable`.
//!
//! La cuota de aplicación (50 peticiones/5 s) la comparten todas las cuentas
//! del servicio: el limitador global de `rate_limiter` la aplica por servicio,
//! y las corridas de cuentas del mismo servicio se serializan en
//! `concurrency_manager::acquire_service_sync_gate`.

use super::source::{
    classify_provider_error, serialize_source_items, source_error_from_message, CollectionPage,
    FavoritesPage, LibrarySource, SourceError, SourceErrorKind,
};

/// Tamaño de página del adaptador: el mismo valor que usaba el brazo de sync
/// antes de mover la lectura al adaptador, para que la cuota no cambie.
pub const DEEZER_PAGE_SIZE: i64 = 100;

/// Taxonomía del contrato para los errores del cliente Deezer.
pub fn classify_deezer_error(message: &str) -> SourceErrorKind {
    classify_provider_error(message, "Deezer API error (", &[])
}

pub struct DeezerLibrarySource<'a> {
    client: &'a crate::services::DeezerClient,
}

impl<'a> DeezerLibrarySource<'a> {
    pub fn new(client: &'a crate::services::DeezerClient) -> Self {
        Self { client }
    }

    /// El listado público exige el id numérico que `init()` resolvió; sin él
    /// la sesión no sirve para leer la colección (mismo veredicto que el brazo
    /// de sync: RequiresAuth).
    fn user_id(&self) -> Result<String, SourceError> {
        self.client.user_id().ok_or_else(|| {
            SourceError::auth_expired("Deezer user id unavailable (session not initialized)")
        })
    }

    /// Página de álbumes favoritos (`/user/{id}/albums`).
    pub async fn fetch_albums_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let user_id = self.user_id()?;
        let (albums, total) = self
            .client
            .get_user_albums_public(&user_id, offset as i32, DEEZER_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_deezer_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Deezer", albums)?,
            reported_total: (total > 0).then_some(total),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }

    /// Página de artistas seguidos (`/user/{id}/artists`).
    pub async fn fetch_artists_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let user_id = self.user_id()?;
        let (artists, total) = self
            .client
            .get_user_artists_public(&user_id, offset as i32, DEEZER_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_deezer_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Deezer", artists)?,
            reported_total: (total > 0).then_some(total),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }

    #[allow(dead_code)]
    // Huella de playlist: la cubren los tests de #405 y el brazo de playlists
    // la adoptará al mover su recorrido al adaptador; el bin aún no la llama.
    /// Página de playlists de la cuenta. El listado público no publica
    /// `mod_date`; la huella disponible es el conteo de pistas que declara
    /// cada playlist, igual que en Tidal y Qobuz.
    pub async fn fetch_playlists_page(&self, offset: i64) -> Result<CollectionPage, SourceError> {
        let user_id = self.user_id()?;
        let (playlists, total) = self
            .client
            .get_user_playlists_public(&user_id, offset as i32, DEEZER_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_deezer_error))?;
        let fingerprints = playlists
            .iter()
            .map(|playlist| playlist.nb_tracks.map(|count| count.max(0).to_string()))
            .collect();
        Ok(CollectionPage {
            items: serialize_source_items("Deezer", playlists)?,
            reported_total: (total > 0).then_some(total),
            fingerprints,
            next_cursor: None,
        })
    }

    #[allow(dead_code)]
    // Cubierta por los tests de #405; el recorrido de playlists del bin la
    // adoptará cuando mueva su expansión al adaptador.
    /// Página de pistas de una playlist (`/playlist/{id}/tracks`).
    pub async fn fetch_playlist_tracks_page(
        &self,
        playlist_id: &str,
        offset: i64,
    ) -> Result<CollectionPage, SourceError> {
        let (tracks, total) = self
            .client
            .get_playlist_tracks_public(playlist_id, offset as i32, DEEZER_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_deezer_error))?;
        Ok(CollectionPage {
            items: serialize_source_items("Deezer", tracks)?,
            reported_total: (total > 0).then_some(total),
            fingerprints: Vec::new(),
            next_cursor: None,
        })
    }
}

impl LibrarySource for DeezerLibrarySource<'_> {
    fn service_name(&self) -> &str {
        "deezer"
    }

    fn favorites_page_size(&self) -> i64 {
        DEEZER_PAGE_SIZE
    }

    async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
        let user_id = self.user_id()?;
        let (tracks, total) = self
            .client
            .get_favorites_public(&user_id, offset as i32, DEEZER_PAGE_SIZE as i32)
            .await
            .map_err(|e| source_error_from_message(e, classify_deezer_error))?;
        Ok(FavoritesPage {
            items: serialize_source_items("Deezer", tracks)?,
            // `0` significa «no publicado», no «colección vacía»: la cobertura
            // queda `unknown` en vez de inventar un 100 %.
            reported_total: (total > 0).then_some(total as i64),
        })
    }
}
