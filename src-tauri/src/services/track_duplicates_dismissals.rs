//! «No es duplicado» (DT-B, #516): descartes reversibles por par y clave.
//!
//! Las vistas de 0165 dejan de enlazar un par con descarte vigente, así que
//! clústeres, filtro y contadores lo respetan sin reglas en Rust.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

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
