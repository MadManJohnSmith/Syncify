//! Cuarentena del modo espejo (72a, issue #406; ADR-0006 decisiones 2, 6,
//! 12-13, 24 y 29).
//!
//! La cuarentena marca lo que el proveedor ya no devuelve sin borrar nada: la
//! marca vive en `sync_quarantine` (migración 0122) y apunta a una fila que
//! sigue existiendo. Este módulo es la única puerta de escritura de esa tabla
//! y la única definición de «vivo» frente a «ya no está» para listados y
//! contadores. No conoce el modo de sincronización: decidir CUÁNDO conciliar
//! (solo en el modo espejo y al final de un barrido completo) es del sync
//! (#413).
//!
//! ```text
//! entidad                 marca                         conjunto del proveedor
//! favorito desmarcado     library_memberships (favorite)  track ids favoritos
//! pista fuera de playlist library_memberships (playlist)  track ids de la playlist
//! baja de álbum/artista   library_memberships (album…)    track ids de la colección
//! playlist ausente        playlist_sources                service_playlist_id
//! ```
//!
//! Conciliar es una operación de conjuntos sobre UNA colección de UNA
//! cuenta: lo local que no está en el conjunto recibe la marca y lo que está
//! la pierde (la restauración de la regla derivada del ADR). Repetir la
//! conciliación con el mismo conjunto no cambia nada y conserva la fecha de
//! la primera ausencia.
//!
//! Visibilidad (sin marcas, todo lo que hoy se lista sigue listándose):
//! - una pertenencia está viva si no tiene marca y, si es de playlist, la
//!   fuente de esa playlist para su cuenta tampoco la tiene (decisión 29: la
//!   evidencia se va a cuarentena con su origen);
//! - una pista «ya no está» cuando tiene pertenencias y ninguna está viva, y
//!   nada más la sostiene (entrada de biblioteca o fila de playlist sin
//!   pertenencia);
//! - una playlist «ya no está» cuando tiene fuentes y todas están marcadas;
//!   las locales, sin fuente, nunca;
//! - una fila de playlist es un hueco cuando alguna cuenta marcó su
//!   pertenencia y ninguna la mantiene viva: la fila se conserva y se lista
//!   marcada.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sqlx::{Connection, FromRow, SqliteConnection, SqlitePool};

use crate::services::library_membership::MembershipCollection;

/// Qué parte de un listado se pide. El defecto oculta la cuarentena; `Gone`
/// es el filtro «ya no está»; `All` devuelve ambas con su marca.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineFilter {
    #[default]
    Live,
    Gone,
    All,
}

impl QuarantineFilter {
    /// Condición sobre la columna `gone` de las consultas base.
    fn gone_clause(self) -> &'static str {
        match self {
            QuarantineFilter::Live => "gone = 0",
            QuarantineFilter::Gone => "gone = 1",
            QuarantineFilter::All => "1 = 1",
        }
    }
}

/// Colección de una cuenta cuyo contenido se concilia. Los favoritos, las
/// compras y la biblioteca no tienen fila propia; playlist, álbum y artista
/// llevan su id LOCAL, el mismo que guarda `library_memberships.collection_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionScope {
    Favorites,
    Purchases,
    Library,
    Playlist(i64),
    Album(i64),
    Artist(i64),
}

impl CollectionScope {
    fn membership_key(self) -> (MembershipCollection, Option<i64>) {
        match self {
            CollectionScope::Favorites => (MembershipCollection::Favorite, None),
            CollectionScope::Purchases => (MembershipCollection::Purchase, None),
            CollectionScope::Library => (MembershipCollection::Library, None),
            CollectionScope::Playlist(id) => (MembershipCollection::Playlist, Some(id)),
            CollectionScope::Album(id) => (MembershipCollection::Album, Some(id)),
            CollectionScope::Artist(id) => (MembershipCollection::Artist, Some(id)),
        }
    }
}

/// Resultado de una conciliación: marcas nuevas y marcas retiradas. Lo que ya
/// estaba marcado y sigue ausente no cuenta como nuevo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconcileOutcome {
    pub quarantined: u64,
    pub restored: u64,
}

/// Una fila de playlist tal como se lista: la posición y la pista se
/// conservan aunque la pertenencia esté en cuarentena (`gone`).
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub position: i64,
    pub track_id: i64,
    pub gone: bool,
}

fn json_set<T: Serialize>(set: &BTreeSet<T>) -> Result<String, sqlx::Error> {
    serde_json::to_string(set).map_err(|e| sqlx::Error::Encode(Box::new(e)))
}

/// Concilia las pertenencias de `scope` de la cuenta contra el conjunto de
/// pistas que el proveedor devolvió en un barrido COMPLETO de esa colección.
/// Un conjunto vacío es una colección vacía y marca todo: el llamador no debe
/// conciliar una colección cuyo barrido quedó parcial.
///
/// Atómica: abre una transacción propia o un savepoint si el llamador ya
/// está dentro de una.
pub async fn reconcile_collection(
    conn: &mut SqliteConnection,
    account_id: i64,
    scope: CollectionScope,
    present_track_ids: &BTreeSet<i64>,
) -> Result<ReconcileOutcome, sqlx::Error> {
    let (collection, collection_id) = scope.membership_key();
    let present = json_set(present_track_ids)?;
    let mut tx = conn.begin().await?;

    let quarantined = sqlx::query(
        "INSERT INTO sync_quarantine (membership_id) \
         SELECT lm.id FROM library_memberships lm \
         WHERE lm.account_id = ?1 AND lm.collection_type = ?2 AND lm.collection_id IS ?3 \
           AND lm.track_id NOT IN (SELECT value FROM json_each(?4)) \
         ON CONFLICT DO NOTHING",
    )
    .bind(account_id)
    .bind(collection.as_str())
    .bind(collection_id)
    .bind(&present)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let restored = sqlx::query(
        "DELETE FROM sync_quarantine WHERE membership_id IN ( \
             SELECT lm.id FROM library_memberships lm \
             WHERE lm.account_id = ?1 AND lm.collection_type = ?2 AND lm.collection_id IS ?3 \
               AND lm.track_id IN (SELECT value FROM json_each(?4)))",
    )
    .bind(account_id)
    .bind(collection.as_str())
    .bind(collection_id)
    .bind(&present)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    tx.commit().await?;
    Ok(ReconcileOutcome {
        quarantined,
        restored,
    })
}

/// Concilia las playlists de la cuenta contra los `service_playlist_id` que
/// el proveedor devolvió en un barrido completo del listado de playlists.
/// Solo toca la marca de las fuentes; las pistas de una playlist ausente
/// dejan de contar por la regla de visibilidad, sin marcas propias, y
/// vuelven a contar al restaurarse la fuente.
pub async fn reconcile_playlists(
    conn: &mut SqliteConnection,
    account_id: i64,
    present_service_playlist_ids: &BTreeSet<String>,
) -> Result<ReconcileOutcome, sqlx::Error> {
    let present = json_set(present_service_playlist_ids)?;
    let mut tx = conn.begin().await?;

    let quarantined = sqlx::query(
        "INSERT INTO sync_quarantine (playlist_source_id) \
         SELECT ps.id FROM playlist_sources ps \
         WHERE ps.account_id = ?1 \
           AND ps.service_playlist_id NOT IN (SELECT value FROM json_each(?2)) \
         ON CONFLICT DO NOTHING",
    )
    .bind(account_id)
    .bind(&present)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let restored = sqlx::query(
        "DELETE FROM sync_quarantine WHERE playlist_source_id IN ( \
             SELECT ps.id FROM playlist_sources ps \
             WHERE ps.account_id = ?1 \
               AND ps.service_playlist_id IN (SELECT value FROM json_each(?2)))",
    )
    .bind(account_id)
    .bind(&present)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    tx.commit().await?;
    Ok(ReconcileOutcome {
        quarantined,
        restored,
    })
}

/// Marca UNA fuente de playlist como ausente (PL08 #161): el refresco manual
/// de una playlist sabe que el proveedor ya no la lista sin necesitar el
/// barrido completo de la cuenta. Devuelve `false` si la fuente no existe o ya
/// estaba marcada.
pub async fn mark_playlist_source_absent(
    db: &SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<bool, sqlx::Error> {
    let affected = sqlx::query(
        "INSERT INTO sync_quarantine (playlist_source_id) \
         SELECT ps.id FROM playlist_sources ps \
         WHERE ps.account_id = ?1 AND ps.service_playlist_id = ?2 \
         ON CONFLICT DO NOTHING",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .execute(db)
    .await?
    .rows_affected();
    Ok(affected > 0)
}

/// Retira la marca de ausencia de UNA fuente que el proveedor volvió a listar
/// (PL08 #161). Es la operación inversa de [`mark_playlist_source_absent`].
pub async fn mark_playlist_source_present(
    db: &SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<bool, sqlx::Error> {
    let affected = sqlx::query(
        "DELETE FROM sync_quarantine WHERE playlist_source_id IN ( \
             SELECT ps.id FROM playlist_sources ps \
             WHERE ps.account_id = ?1 AND ps.service_playlist_id = ?2)",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .execute(db)
    .await?
    .rows_affected();
    Ok(affected > 0)
}

/// Predicado SQL «la pertenencia `alias` está viva», para que los listados
/// de otros módulos compartan la misma definición en vez de reescribirla.
pub fn live_membership_sql(alias: &str) -> String {
    format!(
        "(NOT EXISTS (SELECT 1 FROM sync_quarantine qm WHERE qm.membership_id = {alias}.id) \
          AND NOT ({alias}.collection_type = 'playlist' AND EXISTS ( \
              SELECT 1 FROM playlist_sources qps \
              JOIN sync_quarantine qs ON qs.playlist_source_id = qps.id \
              WHERE qps.playlist_id = {alias}.collection_id AND qps.account_id = {alias}.account_id)))"
    )
}

/// Pistas de biblioteca con su marca. `?1` es la cuenta o NULL para todas.
/// Sin cuenta, las filas de playlist sin pertenencia (playlists locales)
/// sostienen la visibilidad igual que hoy.
fn library_tracks_base() -> String {
    let live = live_membership_sql("lm");
    format!(
        "SELECT t.id AS id, CASE \
             WHEN EXISTS (SELECT 1 FROM library_memberships lm \
                          WHERE lm.track_id = t.id AND (?1 IS NULL OR lm.account_id = ?1) AND {live}) THEN 0 \
             WHEN EXISTS (SELECT 1 FROM library_entries le \
                          WHERE le.track_id = t.id AND (?1 IS NULL OR le.account_id = ?1) \
                            AND NOT EXISTS (SELECT 1 FROM library_memberships lm \
                                            WHERE lm.account_id = le.account_id AND lm.track_id = le.track_id)) THEN 0 \
             WHEN ?1 IS NULL AND EXISTS (SELECT 1 FROM playlist_tracks pt \
                          WHERE pt.track_id = t.id \
                            AND NOT EXISTS (SELECT 1 FROM library_memberships lm \
                                            WHERE lm.track_id = pt.track_id AND lm.collection_type = 'playlist' \
                                              AND lm.collection_id = pt.playlist_id)) THEN 0 \
             WHEN EXISTS (SELECT 1 FROM library_memberships lm \
                          WHERE lm.track_id = t.id AND (?1 IS NULL OR lm.account_id = ?1)) THEN 1 \
             ELSE 0 END AS gone \
         FROM tracks t \
         WHERE EXISTS (SELECT 1 FROM library_memberships lm WHERE lm.track_id = t.id AND (?1 IS NULL OR lm.account_id = ?1)) \
            OR EXISTS (SELECT 1 FROM library_entries le WHERE le.track_id = t.id AND (?1 IS NULL OR le.account_id = ?1)) \
            OR (?1 IS NULL AND EXISTS (SELECT 1 FROM playlist_tracks pt WHERE pt.track_id = t.id))"
    )
}

/// Favoritos de una cuenta: la entrada `is_liked` de `library_entries` (la
/// que alimenta el contador de favoritos) con la marca de su pertenencia de
/// favorito. Retirar el favorito no retira la pista (decisión 24).
const FAVORITES_BASE: &str = "SELECT le.track_id AS id, CASE WHEN EXISTS ( \
         SELECT 1 FROM library_memberships lm JOIN sync_quarantine q ON q.membership_id = lm.id \
         WHERE lm.account_id = le.account_id AND lm.track_id = le.track_id \
           AND lm.collection_type = 'favorite') THEN 1 ELSE 0 END AS gone \
     FROM library_entries le WHERE le.account_id = ?1 AND le.is_liked = 1";

/// Playlists con su marca. `?1` es la cuenta o NULL para todas; con cuenta,
/// cuenta su fuente y no las de otras cuentas que compartan la playlist.
const PLAYLISTS_BASE: &str = "SELECT p.id AS id, CASE \
         WHEN EXISTS (SELECT 1 FROM playlist_sources ps \
                      WHERE ps.playlist_id = p.id AND (?1 IS NULL OR ps.account_id = ?1)) \
          AND NOT EXISTS (SELECT 1 FROM playlist_sources ps \
                          WHERE ps.playlist_id = p.id AND (?1 IS NULL OR ps.account_id = ?1) \
                            AND NOT EXISTS (SELECT 1 FROM sync_quarantine q WHERE q.playlist_source_id = ps.id)) \
         THEN 1 ELSE 0 END AS gone \
     FROM playlists p \
     WHERE p.deleted_at IS NULL \
       AND (?1 IS NULL OR p.account_id = ?1 \
            OR EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id AND ps.account_id = ?1))";

/// Filas de una playlist con la marca del hueco. `?1` es la playlist.
const PLAYLIST_ENTRIES_BASE: &str = "SELECT pt.position AS position, pt.track_id AS track_id, CASE \
         WHEN EXISTS (SELECT 1 FROM library_memberships lm JOIN sync_quarantine q ON q.membership_id = lm.id \
                      WHERE lm.collection_type = 'playlist' AND lm.collection_id = pt.playlist_id \
                        AND lm.track_id = pt.track_id) \
          AND NOT EXISTS (SELECT 1 FROM library_memberships lm \
                          WHERE lm.collection_type = 'playlist' AND lm.collection_id = pt.playlist_id \
                            AND lm.track_id = pt.track_id \
                            AND NOT EXISTS (SELECT 1 FROM sync_quarantine q WHERE q.membership_id = lm.id)) \
         THEN 1 ELSE 0 END AS gone \
     FROM playlist_tracks pt WHERE pt.playlist_id = ?1";

async fn list_ids(
    db: &SqlitePool,
    base: &str,
    key: Option<i64>,
    filter: QuarantineFilter,
) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT id FROM ({base}) WHERE {} ORDER BY id",
        filter.gone_clause()
    ))
    .bind(key)
    .fetch_all(db)
    .await
}

async fn count_rows(
    db: &SqlitePool,
    base: &str,
    key: Option<i64>,
    filter: QuarantineFilter,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM ({base}) WHERE {}",
        filter.gone_clause()
    ))
    .bind(key)
    .fetch_one(db)
    .await
}

/// Pistas de la biblioteca (de una cuenta o de todas) según el filtro.
pub async fn list_library_track_ids(
    db: &SqlitePool,
    account_id: Option<i64>,
    filter: QuarantineFilter,
) -> Result<Vec<i64>, sqlx::Error> {
    list_ids(db, &library_tracks_base(), account_id, filter).await
}

pub async fn count_library_tracks(
    db: &SqlitePool,
    account_id: Option<i64>,
    filter: QuarantineFilter,
) -> Result<i64, sqlx::Error> {
    count_rows(db, &library_tracks_base(), account_id, filter).await
}

/// Pistas favoritas de la cuenta según el filtro.
pub async fn list_favorite_track_ids(
    db: &SqlitePool,
    account_id: i64,
    filter: QuarantineFilter,
) -> Result<Vec<i64>, sqlx::Error> {
    list_ids(db, FAVORITES_BASE, Some(account_id), filter).await
}

pub async fn count_favorites(
    db: &SqlitePool,
    account_id: i64,
    filter: QuarantineFilter,
) -> Result<i64, sqlx::Error> {
    count_rows(db, FAVORITES_BASE, Some(account_id), filter).await
}

/// Playlists (de una cuenta o de todas) según el filtro; excluye las
/// borradas en local (`deleted_at`), que no se listan con ningún filtro.
pub async fn list_playlist_ids(
    db: &SqlitePool,
    account_id: Option<i64>,
    filter: QuarantineFilter,
) -> Result<Vec<i64>, sqlx::Error> {
    list_ids(db, PLAYLISTS_BASE, account_id, filter).await
}

pub async fn count_playlists(
    db: &SqlitePool,
    account_id: Option<i64>,
    filter: QuarantineFilter,
) -> Result<i64, sqlx::Error> {
    count_rows(db, PLAYLISTS_BASE, account_id, filter).await
}

/// Filas de una playlist en orden según el filtro. Con `All` el hueco
/// aparece en su posición con `gone = true`.
pub async fn list_playlist_entries(
    db: &SqlitePool,
    playlist_id: i64,
    filter: QuarantineFilter,
) -> Result<Vec<PlaylistEntry>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT position, track_id, gone FROM ({PLAYLIST_ENTRIES_BASE}) WHERE {} \
         ORDER BY position",
        filter.gone_clause()
    ))
    .bind(playlist_id)
    .fetch_all(db)
    .await
}

pub async fn count_playlist_entries(
    db: &SqlitePool,
    playlist_id: i64,
    filter: QuarantineFilter,
) -> Result<i64, sqlx::Error> {
    count_rows(db, PLAYLIST_ENTRIES_BASE, Some(playlist_id), filter).await
}

#[cfg(test)]
#[path = "sync_quarantine_tests.rs"]
mod tests;
