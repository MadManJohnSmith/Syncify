//! Lo que una fusión lleva fuera de `track_merge_items`, cuyo `CHECK` de
//! tablas no admite más sin migración: la decisión local de corazón (0163) y
//! las revisiones de descarga (0157). Se anota en `evidence_json.carried`.

use serde::{Deserialize, Serialize};

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, FromRow)]
struct Choice {
    is_favorite: bool,
    local_only: bool,
    updated_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Carried {
    source_favorite: Option<Choice>,
    target_favorite: Option<Choice>,
    /// La decisión que quedó en el destino.
    written: Option<Choice>,
    #[serde(default)]
    download_reviews: Vec<i64>,
}

async fn choice(
    conn: &mut SqliteConnection,
    track_id: i64,
) -> Result<Option<Choice>, TrackMergeError> {
    sqlx::query_as(
        "SELECT is_favorite, local_only, updated_at FROM favorite_local_overrides
         WHERE entity_type = 'track' AND entity_id = ?",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error("track merge favorite choice lookup failed"))
}

/// Deja `value` como decisión de la pista; `None` la borra.
async fn set_choice(
    conn: &mut SqliteConnection,
    track_id: i64,
    value: Option<&Choice>,
) -> Result<(), TrackMergeError> {
    let query = match value {
        Some(value) => sqlx::query(
            "INSERT OR REPLACE INTO favorite_local_overrides
                 (entity_type, entity_id, is_favorite, local_only, updated_at)
             VALUES ('track', ?, ?, ?, ?)",
        )
        .bind(track_id)
        .bind(value.is_favorite)
        .bind(value.local_only)
        .bind(&value.updated_at),
        None => sqlx::query(
            "DELETE FROM favorite_local_overrides WHERE entity_type = 'track' AND entity_id = ?",
        )
        .bind(track_id),
    };
    query
        .execute(&mut *conn)
        .await
        .map_err(db_error("track merge favorite choice write failed"))?;
    Ok(())
}

/// Antes de combinar las pistas, para que los disparadores de 0163 respeten
/// la decisión que gana. Lo elegido a mano manda; entre dos, la más reciente,
/// y a igualdad la que enciende (ADR-0029).
pub(super) async fn carry(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
) -> Result<(), TrackMergeError> {
    let mut carried = Carried::default();
    if let Some(from) = choice(conn, source).await? {
        let into = choice(conn, target).await?;
        let written = match &into {
            Some(into)
                if (&into.updated_at, into.is_favorite) >= (&from.updated_at, from.is_favorite) =>
            {
                into.clone()
            }
            _ => from.clone(),
        };
        set_choice(conn, target, Some(&written)).await?;
        set_choice(conn, source, None).await?;
        carried.source_favorite = Some(from);
        carried.target_favorite = into;
        carried.written = Some(written);
    }

    carried.download_reviews =
        sqlx::query_scalar("SELECT id FROM download_reviews WHERE track_id = ? ORDER BY id")
            .bind(source)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_error("track merge download review lookup failed"))?;
    sqlx::query("UPDATE download_reviews SET track_id = ? WHERE track_id = ?")
        .bind(target)
        .bind(source)
        .execute(&mut *conn)
        .await
        .map_err(db_error("track merge download review move failed"))?;

    if carried.written.is_none() && carried.download_reviews.is_empty() {
        return Ok(());
    }
    let json = serde_json::to_string(&carried)
        .map_err(|e| TrackMergeError::Database(format!("track merge carry encoding: {e}")))?;
    sqlx::query(
        "UPDATE track_merges SET evidence_json = json_set(evidence_json, '$.carried', json(?))
         WHERE id = ?",
    )
    .bind(json)
    .bind(merge_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge carry record failed"))?;
    Ok(())
}

pub(super) fn carried(evidence_json: &str) -> Result<Carried, TrackMergeError> {
    let mut evidence = parse_object(evidence_json)?;
    match evidence.remove("carried") {
        Some(value) => serde_json::from_value(value)
            .map_err(|e| TrackMergeError::Database(format!("track merge carry decoding: {e}"))),
        None => Ok(Carried::default()),
    }
}

/// Antes de reponer las pistas: retira la decisión que la fusión escribió en
/// el destino, para que no anule las columnas restauradas. Devuelve `false` si
/// la persona decidió otra cosa después, y entonces se respeta.
pub(super) async fn release(
    conn: &mut SqliteConnection,
    carried: &Carried,
    target: i64,
) -> Result<bool, TrackMergeError> {
    if carried.written.is_none() || choice(conn, target).await? != carried.written {
        return Ok(false);
    }
    set_choice(conn, target, None).await?;
    Ok(true)
}

/// Con las pistas repuestas: devuelve cada decisión y revisión a su sitio.
pub(super) async fn restore(
    conn: &mut SqliteConnection,
    carried: &Carried,
    source: i64,
    target: i64,
    released: bool,
) -> Result<(), TrackMergeError> {
    if released {
        set_choice(conn, target, carried.target_favorite.as_ref()).await?;
    }
    if let Some(from) = &carried.source_favorite {
        if choice(conn, source).await?.is_none() {
            set_choice(conn, source, Some(from)).await?;
        }
    }
    for review_id in &carried.download_reviews {
        sqlx::query("UPDATE download_reviews SET track_id = ? WHERE id = ? AND track_id = ?")
            .bind(source)
            .bind(review_id)
            .bind(target)
            .execute(&mut *conn)
            .await
            .map_err(db_error("track merge download review restore failed"))?;
    }
    Ok(())
}
