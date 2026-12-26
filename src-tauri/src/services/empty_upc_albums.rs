//! Cola de Reviews de álbumes vacíos con UPC (ADR-0027 §6, ADR-0028 §4).
//!
//! La cola se calcula al leer (`library_dedup::empty_upc_candidates`); lo único
//! que se guarda es la decisión «conservar» o «descartar» (migración 0166).
//! Nada de este módulo borra un álbum: ligarlo a su gemelo es la fusión de
//! `library_dedup`, con copia previa de la base.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::services::library_dedup::{empty_upc_candidates, AlbumRef, UpcTwinClass};

/// Álbumes por página si la UI no pide otra cosa.
const DEFAULT_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumReviewDecision {
    Kept,
    Dismissed,
}

impl AlbumReviewDecision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Dismissed => "dismissed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyUpcAlbumDecision {
    pub id: i64,
    pub album_id: i64,
    pub decision: AlbumReviewDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyUpcAlbum {
    pub album: AlbumRef,
    pub class: UpcTwinClass,
    pub twins: Vec<AlbumRef>,
    /// Solo en las filas ya decididas.
    pub decision: Option<EmptyUpcAlbumDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyUpcAlbumList {
    /// Por decidir, primero las que se pueden ligar; como mucho `limit`.
    pub albums: Vec<EmptyUpcAlbum>,
    pub total_pending: usize,
    /// Vacía salvo con `include_decided`.
    pub decided: Vec<EmptyUpcAlbum>,
    pub decided_count: usize,
}

/// Decisiones vigentes por (álbum, UPC visto).
async fn active_decisions(
    db: &SqlitePool,
) -> Result<HashMap<(i64, String), EmptyUpcAlbumDecision>, String> {
    let rows: Vec<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT id, album_id, upc_key, decision FROM empty_upc_album_decisions \
         WHERE undone_at IS NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("empty album decisions lookup failed: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(id, album_id, upc_key, decision)| {
            let decision = if decision == "kept" {
                AlbumReviewDecision::Kept
            } else {
                AlbumReviewDecision::Dismissed
            };
            (
                (album_id, upc_key),
                EmptyUpcAlbumDecision {
                    id,
                    album_id,
                    decision,
                },
            )
        })
        .collect())
}

/// La cola tal como está la biblioteca ahora. No escribe.
pub async fn list(
    db: &SqlitePool,
    include_decided: bool,
    limit: Option<usize>,
) -> Result<EmptyUpcAlbumList, String> {
    let candidates = {
        let mut conn = db
            .acquire()
            .await
            .map_err(|e| format!("empty album connection failed: {e}"))?;
        empty_upc_candidates(&mut conn, None)
            .await
            .map_err(|e| format!("empty album lookup failed: {e}"))?
    };
    let mut decisions = active_decisions(db).await?;
    let (mut albums, mut decided) = (Vec::new(), Vec::new());
    for candidate in candidates {
        let decision = decisions.remove(&(candidate.album.id, candidate.upc_key));
        let row = EmptyUpcAlbum {
            album: candidate.album,
            class: candidate.class,
            twins: candidate.twins,
            decision,
        };
        if row.decision.is_some() {
            decided.push(row);
        } else {
            albums.push(row);
        }
    }
    let order = |row: &EmptyUpcAlbum| {
        (
            row.class.as_str() != "linkable",
            row.class.as_str() != "ambiguous",
            row.album.title.to_lowercase(),
            row.album.id,
        )
    };
    albums.sort_by_cached_key(order);
    decided.sort_by_cached_key(order);
    let (total_pending, decided_count) = (albums.len(), decided.len());
    albums.truncate(limit.unwrap_or(DEFAULT_LIMIT));
    if !include_decided {
        decided.clear();
    }
    Ok(EmptyUpcAlbumList {
        albums,
        total_pending,
        decided,
        decided_count,
    })
}

/// Guarda «conservar» o «descartar». Falla si el álbum ya no es un vacío con
/// UPC o ya tiene una decisión vigente.
pub async fn decide(
    db: &SqlitePool,
    album_id: i64,
    decision: AlbumReviewDecision,
) -> Result<EmptyUpcAlbumDecision, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("empty album decision failed: {e}"))?;
    let candidate = empty_upc_candidates(&mut tx, Some(album_id))
        .await
        .map_err(|e| format!("empty album lookup failed: {e}"))?
        .pop()
        .ok_or_else(|| "this album is no longer waiting for a review".to_string())?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO empty_upc_album_decisions (album_id, upc_key, decision, reason) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(album_id)
    .bind(&candidate.upc_key)
    .bind(decision.as_str())
    .bind(candidate.class.as_str())
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("empty album decision failed: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("empty album decision failed: {e}"))?;
    Ok(EmptyUpcAlbumDecision {
        id,
        album_id,
        decision,
    })
}

/// Retira una decisión vigente.
pub async fn undo(db: &SqlitePool, decision_id: i64) -> Result<(), String> {
    let undone = sqlx::query(
        "UPDATE empty_upc_album_decisions SET undone_at = datetime('now') \
         WHERE id = ? AND undone_at IS NULL",
    )
    .bind(decision_id)
    .execute(db)
    .await
    .map_err(|e| format!("empty album decision undo failed: {e}"))?;
    if undone.rows_affected() == 0 {
        return Err("this decision was already undone or does not exist".to_string());
    }
    Ok(())
}
