//! L-66: un favorito que solo venía de la cuenta que se borra (o se resetea)
//! se apaga con ella.
//!
//! La procedencia sale de `favorites` (cuenta + id del proveedor), de las
//! pertenencias de la cuenta y de `library_entries.is_liked`. Se conserva el
//! favorito si otra cuenta que sigue existiendo (activa o no: solo una por
//! servicio está activa) lo tiene, o si el usuario lo fijó a mano
//! (`favorite_local_overrides`). Un favorito sin procedencia no se toca.
//!
//! Hay que llamarlo ANTES de borrar las filas de la cuenta y dentro de la
//! misma transacción.

use sqlx::SqliteConnection;

/// «Alguna cuenta `{who}` declara favorita la pista `tracks`».
fn track_evidence(who: &str) -> String {
    let live = crate::services::sync_quarantine::live_membership_sql("m");
    format!(
        "(EXISTS (SELECT 1 FROM favorites f JOIN track_sources ts \
                    ON ts.service_id = f.service_id AND ts.service_track_id = f.service_item_id \
                  WHERE f.item_type = 'track' AND ts.track_id = tracks.id AND f.account_id {who}) \
          OR EXISTS (SELECT 1 FROM library_memberships m \
                     WHERE m.track_id = tracks.id AND m.collection_type = 'favorite' \
                       AND m.account_id {who} AND {live}) \
          OR EXISTS (SELECT 1 FROM library_entries le \
                     WHERE le.track_id = tracks.id AND le.is_liked = 1 AND le.account_id {who}))"
    )
}

/// Álbum o artista: fila de `favorites` que casa por el id del proveedor y,
/// para los servicios sin columna de id, por `fallback`.
fn collection_evidence(table: &str, item_type: &str, fallback: &str, who: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM favorites f JOIN services s ON s.id = f.service_id \
                 WHERE f.item_type = '{item_type}' AND f.account_id {who} \
                   AND ((LOWER(s.name) = 'qobuz' AND f.service_item_id = {table}.qobuz_id) \
                     OR (LOWER(s.name) = 'tidal' AND f.service_item_id = {table}.tidal_id) \
                     OR (LOWER(s.name) = 'spotify' AND f.service_item_id = {table}.spotify_id) \
                     OR {fallback}))"
    )
}

fn album_evidence(who: &str) -> String {
    collection_evidence(
        "albums",
        "album",
        "(NULLIF(f.upc, '') = albums.upc \
          OR (LOWER(TRIM(f.title)) = LOWER(TRIM(albums.title)) AND EXISTS ( \
              SELECT 1 FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id \
              WHERE aa.album_id = albums.id \
                AND LOWER(TRIM(ar.name)) = LOWER(TRIM(f.artist_name)))))",
        who,
    )
}

fn artist_evidence(who: &str) -> String {
    format!(
        "({} OR EXISTS (SELECT 1 FROM library_memberships m \
                        WHERE m.collection_type = 'artist' AND m.collection_id = artists.id \
                          AND m.account_id {who}))",
        collection_evidence(
            "artists",
            "artist",
            "LOWER(TRIM(f.title)) = LOWER(TRIM(artists.name))",
            who
        )
    )
}

/// Apaga los favoritos que solo sostenía `account_id`. Devuelve cuántos.
pub async fn release_account_favorites(
    conn: &mut SqliteConnection,
    account_id: i64,
) -> Result<u64, sqlx::Error> {
    let mine = "= ?1";
    let others = "<> ?1";
    let targets = [
        (
            "tracks",
            "track",
            track_evidence(mine),
            track_evidence(others),
        ),
        (
            "albums",
            "album",
            album_evidence(mine),
            album_evidence(others),
        ),
        (
            "artists",
            "artist",
            artist_evidence(mine),
            artist_evidence(others),
        ),
    ];

    let mut released = 0;
    for (table, entity_type, from_account, from_others) in targets {
        let sql = format!(
            "UPDATE {table} SET is_favorite = 0, favorite_at = NULL \
             WHERE is_favorite = 1 AND {from_account} AND NOT {from_others} \
               AND NOT EXISTS (SELECT 1 FROM favorite_local_overrides o \
                               WHERE o.entity_type = '{entity_type}' \
                                 AND o.entity_id = {table}.id AND o.is_favorite = 1)"
        );
        released += sqlx::query(&sql)
            .bind(account_id)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    Ok(released)
}
