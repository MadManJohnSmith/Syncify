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

use crate::commands::accounts::INVALID_REASON_LOGGED_OUT;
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

/// Predicado SQL «la pista `track_alias` tiene al menos una pertenencia
/// viva», con la misma regla que [`library_tracks_base`]: una pertenencia de
/// `library_memberships` sin marca (y, si es de playlist, con su fuente viva);
/// las filas legacy (`library_entries`, `playlist_tracks`) solo sostienen la
/// pista cuando L00 todavía no tiene la pertenencia equivalente.
///
/// La comparten las consultas de la biblioteca (`commands/library_query.rs`)
/// para que el filtro de cuarentena no reimplemente la detección.
pub fn live_track_sql(track_alias: &str) -> String {
    let live = live_membership_sql("lm_live");
    format!(
        "(EXISTS (SELECT 1 FROM library_memberships lm_live \
                  WHERE lm_live.track_id = {track_alias}.id AND {live}) \
          OR EXISTS (SELECT 1 FROM library_entries le_live \
                     WHERE le_live.track_id = {track_alias}.id \
                       AND NOT EXISTS (SELECT 1 FROM library_memberships lm_legacy \
                                       WHERE lm_legacy.account_id = le_live.account_id \
                                         AND lm_legacy.track_id = le_live.track_id)) \
          OR EXISTS (SELECT 1 FROM playlist_tracks pt_live \
                     WHERE pt_live.track_id = {track_alias}.id \
                       AND NOT EXISTS (SELECT 1 FROM library_memberships lm_playlist \
                                       WHERE lm_playlist.track_id = pt_live.track_id \
                                         AND lm_playlist.collection_type = 'playlist' \
                                         AND lm_playlist.collection_id = pt_live.playlist_id)))"
    )
}

/// Predicado SQL «la pista `track_alias` ya no está»: no le queda ninguna
/// pertenencia viva y tiene al menos una pertenencia en cuarentena. Es el
/// modo «solo cuarentena» (el chip «ya no está»).
pub fn gone_track_sql(track_alias: &str) -> String {
    format!(
        "(NOT {} AND EXISTS (SELECT 1 FROM library_memberships lm_gone \
                             WHERE lm_gone.track_id = {track_alias}.id))",
        live_track_sql(track_alias)
    )
}

/// Predicado SQL de pertenencia de una pista según el modo de cuarentena.
/// `Live` oculta lo marcado; `Gone` deja solo lo que ya no está; `All` no
/// filtra y lo devuelve mezclado.
pub fn track_membership_sql(track_alias: &str, filter: QuarantineFilter) -> String {
    match filter {
        QuarantineFilter::Live => live_track_sql(track_alias),
        QuarantineFilter::Gone => gone_track_sql(track_alias),
        QuarantineFilter::All => format!(
            "(EXISTS (SELECT 1 FROM library_memberships lm_all \
                      WHERE lm_all.track_id = {track_alias}.id) \
              OR EXISTS (SELECT 1 FROM library_entries le_all \
                         WHERE le_all.track_id = {track_alias}.id) \
              OR EXISTS (SELECT 1 FROM playlist_tracks pt_all \
                         WHERE pt_all.track_id = {track_alias}.id))"
        ),
    }
}

/// Condición sobre una fila de `library_memberships` según el modo: viva,
/// en cuarentena o cualquiera. La usan los contadores por cuenta y el badge
/// de procedencia para que no cuenten pertenencias ocultas.
pub fn membership_matches_filter_sql(alias: &str, filter: QuarantineFilter) -> String {
    match filter {
        QuarantineFilter::Live => live_membership_sql(alias),
        QuarantineFilter::Gone => format!("NOT {}", live_membership_sql(alias)),
        QuarantineFilter::All => "1 = 1".to_string(),
    }
}

/// Condición sobre una entrada de `library_entries` (favorito legacy). Una
/// entrada cuenta como viva si no tiene una pertenencia de favorito marcada;
/// sin fila de L00 sigue siendo la evidencia de pertenencia.
pub fn favorite_entry_matches_filter_sql(entry_alias: &str, filter: QuarantineFilter) -> String {
    let dead = format!(
        "EXISTS (SELECT 1 FROM library_memberships lm_fav \
                 WHERE lm_fav.account_id = {entry_alias}.account_id \
                   AND lm_fav.track_id = {entry_alias}.track_id \
                   AND lm_fav.collection_type = 'favorite' \
                   AND NOT {})",
        live_membership_sql("lm_fav")
    );
    match filter {
        QuarantineFilter::Live => format!("NOT ({dead})"),
        QuarantineFilter::Gone => dead,
        QuarantineFilter::All => "1 = 1".to_string(),
    }
}

/// Predicado SQL «la fuente de `playlist_id_expr` para `account_expr` está
/// marcada como ausente».
pub fn playlist_source_gone_sql(playlist_id_expr: &str, account_expr: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM playlist_sources ps_gone \
                 JOIN sync_quarantine q_ps ON q_ps.playlist_source_id = ps_gone.id \
                 WHERE ps_gone.playlist_id = {playlist_id_expr} \
                   AND ps_gone.account_id = {account_expr})"
    )
}

/// Condición sobre una fila de `playlist_tracks` según el modo. La fila es
/// visible si no hay una fuente marcada y, cuando L00 ya tiene la pertenencia
/// de playlist, esa pertenencia está viva; sin pertenencia L00 la fila legacy
/// sigue siendo la evidencia. `Gone` deja solo las filas ocultas.
pub fn playlist_track_matches_filter_sql(
    playlist_alias: &str,
    track_alias: &str,
    filter: QuarantineFilter,
) -> String {
    let source_gone = playlist_source_gone_sql(
        &format!("{playlist_alias}.id"),
        &format!("{playlist_alias}.account_id"),
    );
    let membership = format!(
        "SELECT 1 FROM library_memberships lm_pt \
         WHERE lm_pt.collection_type = 'playlist' \
           AND lm_pt.collection_id = {playlist_alias}.id \
           AND lm_pt.account_id = {playlist_alias}.account_id \
           AND lm_pt.track_id = {track_alias}.track_id"
    );
    let live_membership = format!("EXISTS ({membership} AND {})", live_membership_sql("lm_pt"));
    let dead_membership = format!(
        "EXISTS ({membership} AND NOT {})",
        live_membership_sql("lm_pt")
    );
    match filter {
        QuarantineFilter::Live => {
            format!("(NOT ({source_gone}) AND (NOT EXISTS ({membership}) OR {live_membership}))")
        }
        QuarantineFilter::Gone => format!("(({source_gone}) OR {dead_membership})"),
        QuarantineFilter::All => "1 = 1".to_string(),
    }
}

/// Evidencia de cuarentena de una pista, una fila por marca que la afecta.
/// `track_id_expr` es la expresión SQL del id de la pista (`?1` o `t.id`).
///
/// Columnas: `reason`, `collection`, `collection_id`, `account_id`,
/// `service_name`, `collection_name` y `last_seen_at` (la fecha de la
/// evidencia, `quarantined_at`). Los motivos son estables y derivan del tipo
/// de entidad marcada, que es lo único que guarda `sync_quarantine`.
pub fn track_quarantine_evidence_sql(track_id_expr: &str) -> String {
    format!(
        "SELECT \
             CASE WHEN q.playlist_source_id IS NOT NULL THEN 'playlist_removed' \
                  WHEN lm.collection_type = 'favorite' THEN 'favorite_removed' \
                  WHEN lm.collection_type = 'playlist' THEN 'playlist_track_removed' \
                  ELSE COALESCE(lm.collection_type || '_removed', 'membership_removed') END AS reason, \
             COALESCE(lm.collection_type, 'playlist') AS collection, \
             COALESCE(lm.collection_id, ps.playlist_id) AS collection_id, \
             COALESCE(lm.account_id, ps.account_id) AS account_id, \
             sv.name AS service_name, \
             CASE COALESCE(lm.collection_type, 'playlist') \
                 WHEN 'playlist' THEN (SELECT p.name FROM playlists p \
                                       WHERE p.id = COALESCE(lm.collection_id, ps.playlist_id)) \
                 WHEN 'album' THEN (SELECT al.title FROM albums al WHERE al.id = lm.collection_id) \
                 WHEN 'artist' THEN (SELECT ar.name FROM artists ar WHERE ar.id = lm.collection_id) \
                 ELSE NULL END AS collection_name, \
             q.quarantined_at AS last_seen_at \
         FROM sync_quarantine q \
         LEFT JOIN library_memberships lm ON lm.id = q.membership_id \
         LEFT JOIN playlist_sources ps ON ps.id = q.playlist_source_id \
         LEFT JOIN accounts a ON a.id = COALESCE(lm.account_id, ps.account_id) \
         LEFT JOIN services sv ON sv.id = a.service_id \
         WHERE lm.track_id = {track_id_expr} \
            OR (ps.id IS NOT NULL AND EXISTS ( \
                SELECT 1 FROM playlist_tracks pt_q \
                WHERE pt_q.playlist_id = ps.playlist_id AND pt_q.track_id = {track_id_expr})) \
         UNION ALL \
         SELECT CASE WHEN a_e.invalid_reason = '{INVALID_REASON_LOGGED_OUT}' \
                     THEN 'account_unlinked' ELSE 'playlist_gone' END AS reason, \
             'playlist' AS collection, \
             ps_e.playlist_id AS collection_id, \
             ta_e.account_id AS account_id, \
             sv_e.name AS service_name, \
             (SELECT p.name FROM playlists p WHERE p.id = ps_e.playlist_id) AS collection_name, \
             CASE WHEN a_e.invalid_reason = '{INVALID_REASON_LOGGED_OUT}' \
                  THEN a_e.last_auth_error_at ELSE q_e.quarantined_at END AS last_seen_at \
         FROM track_appearances ta_e \
         JOIN playlist_sources ps_e ON ps_e.id = ta_e.playlist_source_id \
         JOIN accounts a_e ON a_e.id = ta_e.account_id \
         JOIN services sv_e ON sv_e.id = a_e.service_id \
         LEFT JOIN sync_quarantine q_e ON q_e.playlist_source_id = ta_e.playlist_source_id \
         WHERE ta_e.track_id = {track_id_expr} \
           AND (a_e.invalid_reason = '{INVALID_REASON_LOGGED_OUT}' OR (q_e.id IS NOT NULL \
                AND NOT EXISTS (SELECT 1 FROM playlist_tracks pt_e \
                                WHERE pt_e.playlist_id = ps_e.playlist_id \
                                  AND pt_e.track_id = ta_e.track_id)))"
    )
}

/// Una causa de cuarentena de una pista, ya resuelta para el panel de
/// detalle y los listados.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackQuarantine {
    /// Motivo estable: `favorite_removed`, `playlist_track_removed`,
    /// `playlist_removed`, `album_removed`, `artist_removed`, …
    pub reason: String,
    /// Tipo de la entidad: `favorite`, `playlist`, `album`, `artist`, …
    pub collection: String,
    pub collection_id: Option<i64>,
    pub account_id: Option<i64>,
    pub service_name: Option<String>,
    pub collection_name: Option<String>,
    /// Fecha de la evidencia (`sync_quarantine.quarantined_at`).
    pub last_seen_at: Option<String>,
}

/// Evidencias de cuarentena de una pista, la más reciente primero.
pub async fn list_track_quarantine(
    db: &SqlitePool,
    track_id: i64,
) -> Result<Vec<TrackQuarantine>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT reason, collection, collection_id, account_id, service_name, \
                collection_name, last_seen_at \
         FROM ({}) ORDER BY last_seen_at DESC, reason ASC",
        track_quarantine_evidence_sql("?1")
    ))
    .bind(track_id)
    .fetch_all(db)
    .await
}

/// Resultado de restaurar una pista: marcas retiradas por tipo. Restaurar es
/// una acción por pista; no existe un vaciado en bloque.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreTrackOutcome {
    pub memberships: u64,
    pub playlist_sources: u64,
}

/// Restaura UNA pista retirando las marcas de sus pertenencias. Si tras eso
/// la pista sigue oculta por una fuente de playlist ausente, retira también
/// esas fuentes (es la única forma de devolverla; la marca de fuente es la
/// evidencia de su origen). No borra Track, TrackSource, pertenencia ni
/// audio: solo filas de `sync_quarantine`.
pub async fn restore_track(
    db: &SqlitePool,
    track_id: i64,
) -> Result<RestoreTrackOutcome, sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;

    let memberships = sqlx::query(
        "DELETE FROM sync_quarantine WHERE membership_id IN ( \
             SELECT id FROM library_memberships WHERE track_id = ?1)",
    )
    .bind(track_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    // ¿Sigue sin pertenencia viva? Entonces la causa es una fuente de
    // playlist marcada: se retira solo la de las playlists que contienen la
    // pista. Si ya es visible, no se toca ninguna fuente (restaurar una
    // pista con una pertenencia viva no debe reabrir playlists ajenas).
    let live: Option<bool> = sqlx::query_scalar(&format!(
        "SELECT {} FROM tracks t WHERE t.id = ?1",
        live_track_sql("t")
    ))
    .bind(track_id)
    .fetch_optional(&mut *tx)
    .await?;
    let playlist_sources = if live == Some(false) {
        sqlx::query(
            "DELETE FROM sync_quarantine WHERE playlist_source_id IN ( \
                 SELECT ps.id FROM playlist_sources ps \
                 WHERE ps.playlist_id IN ( \
                     SELECT playlist_id FROM playlist_tracks WHERE track_id = ?1) \
                    OR ps.id IN ( \
                     SELECT playlist_source_id FROM track_appearances WHERE track_id = ?1))",
        )
        .bind(track_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
    } else {
        0
    };

    tx.commit().await?;
    Ok(RestoreTrackOutcome {
        memberships,
        playlist_sources,
    })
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
