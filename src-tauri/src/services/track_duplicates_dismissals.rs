//! «No es duplicado» (DT-B, #516): descartes reversibles por par y clave.
//!
//! Las vistas de 0165 dejan de enlazar un par con descarte vigente, así que
//! clústeres, filtro y contadores lo respetan sin reglas en Rust. La
//! resolución automática y las propuestas no leen esas vistas: preguntan por
//! [`kept_apart`], que separa el par sea cual sea la clave.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

use super::{db_error, TrackMergeError};

/// Pistas que comparten una clave y que no son la misma canción. Un par es un
/// grupo de dos; un clúster de tres o más descarta todas sus parejas.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissalGroup {
    pub track_ids: Vec<i64>,
    pub reason: String,
    pub key_value: String,
}

/// Un descarte con lo que se sepa hoy de sus pistas (`None` si ya no existen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackDuplicateDismissal {
    pub id: i64,
    pub track_id: i64,
    pub linked_track_id: i64,
    pub reason: String,
    pub key_value: String,
    pub created_at: String,
    pub undone_at: Option<String>,
    pub track_title: Option<String>,
    pub track_artist: Option<String>,
    pub linked_track_title: Option<String>,
    pub linked_track_artist: Option<String>,
}

const SELECT_DISMISSALS: &str = "
    SELECT d.id, d.track_id, d.linked_track_id, d.reason, d.key_value, d.created_at, d.undone_at,
           a.title AS track_title,
           (SELECT ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
            WHERE ta.track_id = a.id
            ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, ar.name LIMIT 1)
               AS track_artist,
           b.title AS linked_track_title,
           (SELECT ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
            WHERE ta.track_id = b.id
            ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, ar.name LIMIT 1)
               AS linked_track_artist
    FROM track_duplicate_dismissals d
    LEFT JOIN tracks a ON a.id = d.track_id
    LEFT JOIN tracks b ON b.id = d.linked_track_id";

/// Descarta todas las parejas de cada grupo, todo o nada. Repetir un descarte
/// vigente no escribe nada. Devuelve cuántos descartes nuevos se guardaron.
pub async fn dismiss_duplicates(
    pool: &SqlitePool,
    groups: &[DismissalGroup],
) -> Result<usize, TrackMergeError> {
    if groups.is_empty() {
        return Err(TrackMergeError::Invalid("nothing to dismiss".to_string()));
    }
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("duplicate dismissal transaction failed"))?;
    let mut written = 0;
    for group in groups {
        let ids: BTreeSet<i64> = group.track_ids.iter().copied().collect();
        if ids.len() < 2 {
            return Err(TrackMergeError::Invalid(
                "a dismissal needs at least two different tracks".to_string(),
            ));
        }
        for track_id in &ids {
            let shares_key: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM track_duplicate_keys
                 WHERE track_id = ? AND reason = ? AND key_value = ?)",
            )
            .bind(track_id)
            .bind(&group.reason)
            .bind(&group.key_value)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error("duplicate key lookup failed"))?;
            if !shares_key {
                return Err(TrackMergeError::Invalid(format!(
                    "track {track_id} does not have that {} key any more",
                    group.reason
                )));
            }
        }
        for (index, low) in ids.iter().enumerate() {
            for high in ids.iter().skip(index + 1) {
                written += sqlx::query(
                    "INSERT INTO track_duplicate_dismissals
                         (track_id, linked_track_id, reason, key_value)
                     VALUES (?, ?, ?, ?)
                     ON CONFLICT (track_id, linked_track_id, reason, key_value)
                         WHERE undone_at IS NULL DO NOTHING",
                )
                .bind(low)
                .bind(high)
                .bind(&group.reason)
                .bind(&group.key_value)
                .execute(&mut *tx)
                .await
                .map_err(db_error("duplicate dismissal insert failed"))?
                .rows_affected() as usize;
            }
        }
    }
    tx.commit()
        .await
        .map_err(db_error("duplicate dismissal commit failed"))?;
    Ok(written)
}

/// Descartes, el más reciente primero; con `include_undone`, también los
/// deshechos.
pub async fn list_dismissals(
    pool: &SqlitePool,
    include_undone: bool,
) -> Result<Vec<TrackDuplicateDismissal>, TrackMergeError> {
    sqlx::query_as(&format!(
        "{SELECT_DISMISSALS} WHERE ?1 OR d.undone_at IS NULL ORDER BY d.id DESC"
    ))
    .bind(include_undone)
    .fetch_all(pool)
    .await
    .map_err(db_error("duplicate dismissal list failed"))
}

/// Deshace un descarte vigente y devuelve el par restaurado.
pub async fn undo_dismissal(
    pool: &SqlitePool,
    dismissal_id: i64,
) -> Result<TrackDuplicateDismissal, TrackMergeError> {
    let updated = sqlx::query(
        "UPDATE track_duplicate_dismissals SET undone_at = datetime('now')
         WHERE id = ? AND undone_at IS NULL",
    )
    .bind(dismissal_id)
    .execute(pool)
    .await
    .map_err(db_error("duplicate dismissal undo failed"))?
    .rows_affected();
    if updated == 0 {
        return Err(TrackMergeError::Invalid(format!(
            "dismissal {dismissal_id} does not exist or is already undone"
        )));
    }
    sqlx::query_as(&format!("{SELECT_DISMISSALS} WHERE d.id = ?"))
        .bind(dismissal_id)
        .fetch_one(pool)
        .await
        .map_err(db_error("duplicate dismissal lookup failed"))
}

/// Pares que una persona dijo que no son la misma canción.
#[derive(Debug, Default)]
pub struct KeptApart(HashSet<(i64, i64)>);

impl KeptApart {
    pub fn separates(&self, left: i64, right: i64) -> bool {
        self.0.contains(&(left.min(right), left.max(right)))
    }

    /// Reparte un grupo para que ningún reparto junte un par descartado, ni a
    /// través de una tercera pista. Cada pista va al primer reparto que la
    /// admite, por orden de id.
    pub fn partition(&self, mut track_ids: Vec<i64>) -> Vec<Vec<i64>> {
        track_ids.sort_unstable();
        let mut parts: Vec<Vec<i64>> = Vec::new();
        for id in track_ids {
            match parts
                .iter_mut()
                .find(|part| part.iter().all(|member| !self.separates(*member, id)))
            {
                Some(part) => part.push(id),
                None => parts.push(vec![id]),
            }
        }
        parts
    }
}

/// Descartes vigentes, seguidos a través de las fusiones aplicadas: lo que
/// no era A tampoco es la pista en la que A se plegó.
pub async fn kept_apart(conn: &mut SqliteConnection) -> Result<KeptApart, sqlx::Error> {
    let pairs: Vec<(i64, i64)> = sqlx::query_as(
        "WITH RECURSIVE holder(origin, id) AS (
             SELECT track_id, track_id FROM track_duplicate_dismissals WHERE undone_at IS NULL
             UNION
             SELECT linked_track_id, linked_track_id
             FROM track_duplicate_dismissals WHERE undone_at IS NULL
             UNION
             SELECT holder.origin, m.target_track_id
             FROM holder
             JOIN track_merges m ON m.source_track_id = holder.id AND m.status = 'applied'
         )
         SELECT a.id, b.id
         FROM track_duplicate_dismissals d
         JOIN holder a ON a.origin = d.track_id
         JOIN holder b ON b.origin = d.linked_track_id
         WHERE d.undone_at IS NULL AND a.id <> b.id",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(KeptApart(
        pairs
            .into_iter()
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect(),
    ))
}

/// Antes de borrar `loser` porque es `winner`: sus descartes vigentes pasan a
/// `winner`, que hereda lo que la persona separó.
pub async fn repoint_dismissals(
    conn: &mut SqliteConnection,
    loser: i64,
    winner: i64,
) -> Result<(), sqlx::Error> {
    for sql in [
        "UPDATE OR IGNORE track_duplicate_dismissals
         SET track_id = MIN(?1, linked_track_id), linked_track_id = MAX(?1, linked_track_id)
         WHERE track_id = ?2 AND linked_track_id <> ?1 AND undone_at IS NULL",
        "UPDATE OR IGNORE track_duplicate_dismissals
         SET track_id = MIN(track_id, ?1), linked_track_id = MAX(track_id, ?1)
         WHERE linked_track_id = ?2 AND track_id <> ?1 AND undone_at IS NULL",
    ] {
        sqlx::query(sql)
            .bind(winner)
            .bind(loser)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}
