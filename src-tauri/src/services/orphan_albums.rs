//! Álbumes vacíos sin identidad (beta #42/#43).
//!
//! Causa comprobada en el código: las importaciones crean la fila del álbum
//! ANTES de saber si la pista ya existe (`ImportCache::get_or_create_album_*`,
//! `get_or_create_album` de cada servicio). Si la pista ya estaba en la base
//! (mismo `service_track_id`, `spotify_id` o ISRC), el UPSERT hace
//! `album_id = COALESCE(album_id, ?)` y la pista se queda en su álbum de
//! siempre: la fila recién creada queda sin pistas, sin UPC y sin ID de
//! servicio. Pasa con cada edición con otro título («Remastered 2024»,
//! «Deluxe») o cuando la pista se importó antes desde un single.
//!
//! La fila nueva nace con `is_stub = 0`: los disparadores de 0078 solo marcan
//! stub cuando una pista SALE de un álbum, y aquí la pista nunca entró. Las
//! filas vacías que ya existen salen con `is_stub = 1` porque la migración
//! 0151 marcó como stub TODOS los álbumes sin pistas, así que `is_stub` no
//! distingue un stub hecho a propósito. Los únicos stubs a propósito son los
//! álbumes favoritos (`favorites.rs`), y esos quedan fuera por `is_favorite`,
//! su UPC o su ID de servicio.
//!
//! [`ORPHAN_ALBUM_SQL`] es el criterio exacto de «vacío sin identidad»: el
//! mismo para la limpieza al cerrar una importación y para la limpieza única
//! (con copia de seguridad previa) que espera el sí del usuario.

use sqlx::SqlitePool;

/// Condición sobre `albums a`: sin pistas por ningún camino, sin UPC, sin ID
/// de ningún servicio ni de MusicBrainz, no favorito y sin pertenencia de
/// colección. No mira `is_stub` (ver arriba).
pub const ORPHAN_ALBUM_SQL: &str = "\
    NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id) \
    AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = a.id) \
    AND NOT EXISTS (SELECT 1 FROM library_memberships lm \
                    WHERE lm.collection_type = 'album' AND lm.collection_id = a.id) \
    AND NULLIF(TRIM(COALESCE(a.upc, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.musicbrainz_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.musicbrainz_release_group_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.spotify_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.tidal_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.qobuz_id, '')), '') IS NULL \
    AND COALESCE(a.is_favorite, 0) = 0";

/// Cuántos álbumes cumplen el criterio (solo lee).
pub async fn count_orphan_albums(db: &SqlitePool) -> Result<i64, String> {
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM albums a WHERE {ORPHAN_ALBUM_SQL}"
    ))
    .fetch_one(db)
    .await
    .map_err(|e| format!("orphan albums count error: {e}"))
}

/// Quita los álbumes vacíos sin identidad creados desde `since` (marca de
/// `CURRENT_TIMESTAMP`), es decir, los que dejó la misma importación. No
/// toca filas anteriores: esas esperan la limpieza única con copia previa.
/// Devuelve cuántos quitó.
pub async fn discard_orphans_created_since(db: &SqlitePool, since: &str) -> Result<u64, String> {
    let result = sqlx::query(&format!(
        "DELETE FROM albums WHERE id IN ( \
             SELECT a.id FROM albums a WHERE a.created_at >= ? AND {ORPHAN_ALBUM_SQL})"
    ))
    .bind(since)
    .execute(db)
    .await
    .map_err(|e| format!("orphan albums cleanup error: {e}"))?;
    let removed = result.rows_affected();
    if removed > 0 {
        tracing::info!(
            removed,
            since,
            "import left empty album rows without identity; removed the ones it created"
        );
    }
    Ok(removed)
}

/// Marca de tiempo de la base, en el mismo formato que `created_at`.
pub async fn db_now(db: &SqlitePool) -> Result<String, String> {
    sqlx::query_scalar("SELECT CURRENT_TIMESTAMP")
        .fetch_one(db)
        .await
        .map_err(|e| format!("db clock error: {e}"))
}

/// Limpieza al cerrar una importación directa (fuera de `sync_runs`). Igual que
/// al cerrar una corrida: nada si hay otra sincronización en marcha.
pub async fn discard_after_import(db: &SqlitePool, since: &str) {
    let running: Result<i64, _> =
        sqlx::query_scalar("SELECT COUNT(*) FROM sync_runs WHERE status = 'running'")
            .fetch_one(db)
            .await;
    if !matches!(running, Ok(0)) {
        return;
    }
    if let Err(e) = discard_orphans_created_since(db, since).await {
        tracing::warn!(error = %e, "could not remove empty albums left by the import");
    }
}
