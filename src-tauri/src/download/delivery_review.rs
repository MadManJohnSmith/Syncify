//! #939 (puntos 3 y 4): descargas que el gate de entrega no puede confirmar y
//! que una persona decide en Reviews.
//!
//! El worker ya cuarentena el fichero rechazado. Cuando el veredicto es una duda
//! y no un fichero malo —otra edición de la misma grabación (`edition_variant`)
//! o una revisión por identidad (`identity_conflict`)— y no queda otro
//! candidato, la fila de la cola falla con la clase `needs_review` y aquí queda
//! una revisión con el fichero en cuarentena, su destino y el resultado de la
//! descarga.
//!
//! - **Keep anyway** devuelve el fichero a su destino y completa la fila con el
//!   mismo camino que una entrega verificada (`mark_complete`).
//! - **Reject** borra el fichero de la cuarentena. La fila sigue fallida.
//!
//! Nada se decide solo: el gate no se afloja, solo deja de tirar lo que una
//! persona puede querer conservar.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::SqlitePool;

use crate::download::DownloadResult;

/// Por qué una entrega rechazada va a Reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewKind {
    /// Misma pista en otra edición o master (ISRC o duración del catálogo
    /// distintos, el fichero dura lo que la API declara).
    EditionVariant,
    /// El gate pidió revisión por identidad (ED-04).
    IdentityConflict,
}

impl ReviewKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EditionVariant => "edition_variant",
            Self::IdentityConflict => "identity_conflict",
        }
    }
}

/// Prefijo con el que el worker publica un veredicto `EditionVariant`.
pub const EDITION_VARIANT_PREFIX: &str = "EditionVariant: ";
/// Prefijo con el que el worker publica un veredicto `NeedsReview`.
pub const NEEDS_REVIEW_PREFIX: &str = "IdentityConflict: delivery needs manual review: ";
/// Marca del error final de una fila cuya entrega quedó en Reviews.
pub const SENT_TO_REVIEWS: &str = "SentToReviews";

/// El veredicto del gate (el texto que produce el propio worker) es una duda
/// que una persona puede resolver.
pub fn reviewable_kind(reason: &str) -> Option<ReviewKind> {
    if reason.starts_with(EDITION_VARIANT_PREFIX) {
        Some(ReviewKind::EditionVariant)
    } else if reason.starts_with(NEEDS_REVIEW_PREFIX) {
        Some(ReviewKind::IdentityConflict)
    } else {
        None
    }
}

/// Una entrega en cuarentena que puede acabar en Reviews si la fila no
/// encuentra un candidato que pase el gate.
#[derive(Debug, Clone)]
pub struct HeldReview {
    pub kind: ReviewKind,
    pub evidence: String,
    pub quarantined_path: PathBuf,
    pub result: DownloadResult,
}

/// Abre la revisión de una fila. Una revisión anterior aún abierta de la misma
/// fila queda `superseded` (otro intento acabó en otra duda); su fichero sigue
/// en la cuarentena hasta su límite.
pub async fn open_review(
    db: &SqlitePool,
    queue_id: i64,
    track_id: i64,
    title: &str,
    artist: &str,
    held: &HeldReview,
) -> Result<i64, String> {
    let result_json = serde_json::to_string(&held.result).map_err(|e| e.to_string())?;
    let service = held
        .result
        .effective_service
        .clone()
        .unwrap_or_else(|| held.result.service.clone());
    let service_track_id = held
        .result
        .item_service_track_id
        .clone()
        .or_else(|| held.result.effective_service_track_id.clone());
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE download_reviews SET status = 'superseded', resolved_at = CURRENT_TIMESTAMP \
         WHERE queue_id = ? AND status = 'pending'",
    )
    .bind(queue_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO download_reviews (queue_id, track_id, kind, title, artist, service, \
         service_track_id, evidence, quarantined_path, destination_path, download_result) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(queue_id)
    .bind(track_id)
    .bind(held.kind.as_str())
    .bind(title)
    .bind(artist)
    .bind(service)
    .bind(service_track_id)
    .bind(&held.evidence)
    .bind(held.quarantined_path.to_string_lossy().into_owned())
    .bind(&held.result.file_path)
    .bind(result_json)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(id)
}

/// Una revisión abierta tal como la muestra Reviews.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DownloadReview {
    pub id: i64,
    pub queue_id: i64,
    pub track_id: i64,
    pub kind: String,
    pub title: String,
    pub artist: String,
    pub service: Option<String>,
    pub service_track_id: Option<String>,
    pub evidence: String,
    pub quarantined_path: String,
    pub destination_path: String,
    pub created_at: String,
    /// El fichero sigue en la cuarentena (el límite de retención o el usuario
    /// pueden haberlo borrado).
    #[sqlx(skip)]
    pub file_present: bool,
}

/// Revisiones abiertas cuya fila sigue fallida. Si la fila se reintentó y se
/// completó, o se borró, la duda ya no aplica y no se muestra.
pub async fn list_pending(db: &SqlitePool) -> Result<Vec<DownloadReview>, String> {
    let mut rows = sqlx::query_as::<_, DownloadReview>(
        "SELECT r.id, r.queue_id, r.track_id, r.kind, r.title, r.artist, r.service, \
         r.service_track_id, r.evidence, r.quarantined_path, r.destination_path, r.created_at \
         FROM download_reviews r JOIN download_queue q ON q.id = r.queue_id \
         WHERE r.status = 'pending' AND q.status = 'failed' \
         ORDER BY r.created_at DESC, r.id DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for row in &mut rows {
        row.file_present = Path::new(&row.quarantined_path).is_file();
    }
    Ok(rows)
}

#[derive(sqlx::FromRow)]
struct PendingRow {
    queue_id: i64,
    quarantined_path: String,
    destination_path: String,
    download_result: String,
    queue_status: Option<String>,
}

async fn load_pending(db: &SqlitePool, review_id: i64) -> Result<PendingRow, String> {
    sqlx::query_as::<_, PendingRow>(
        "SELECT r.queue_id, r.quarantined_path, r.destination_path, r.download_result, \
         q.status AS queue_status \
         FROM download_reviews r LEFT JOIN download_queue q ON q.id = r.queue_id \
         WHERE r.id = ? AND r.status = 'pending'",
    )
    .bind(review_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "This review is no longer open.".to_string())
}

async fn close_review(db: &SqlitePool, review_id: i64, status: &str) -> Result<(), String> {
    sqlx::query(
        "UPDATE download_reviews SET status = ?, resolved_at = CURRENT_TIMESTAMP \
         WHERE id = ? AND status = 'pending'",
    )
    .bind(status)
    .bind(review_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Solo se toca un fichero que está dentro de la cuarentena de rechazos.
fn quarantined_file(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    if !syncify_core_domain::layout::is_rejection_quarantine(&path) {
        return Err(format!(
            "'{}' is not in the rejected downloads folder; nothing was changed.",
            path.display()
        ));
    }
    Ok(path)
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| format!("file task did not finish: {e}"))?
}

/// **Keep anyway**: el fichero vuelve a su destino y la fila se completa como
/// una entrega verificada. Si algo impide completarla, el fichero vuelve a la
/// cuarentena y la fila queda fallida, como estaba.
pub async fn keep(
    db: &SqlitePool,
    worker_state: &crate::worker::DownloadWorkerState,
    review_id: i64,
) -> Result<(), String> {
    let row = load_pending(db, review_id).await?;
    match row.queue_status.as_deref() {
        Some("failed") => {}
        Some(other) => {
            return Err(format!(
                "The download is now '{other}', so this review no longer applies."
            ))
        }
        None => return Err("The download is no longer in the queue.".to_string()),
    }
    let quarantined = quarantined_file(&row.quarantined_path)?;
    let destination = PathBuf::from(&row.destination_path);
    let mut result: DownloadResult =
        serde_json::from_str(&row.download_result).map_err(|e| e.to_string())?;
    result.file_path = row.destination_path.clone();

    {
        let (from, to) = (quarantined.clone(), destination.clone());
        blocking(move || {
            if !from.is_file() {
                return Err(format!(
                    "The rejected file is no longer at '{}'.",
                    from.display()
                ));
            }
            if to.exists() {
                return Err(format!(
                    "'{}' already exists; nothing was replaced.",
                    to.display()
                ));
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            crate::download::promotion::move_verified_blocking(&from, &to)
                .map_err(|e| format!("{e:#}"))
        })
        .await?;
    }

    let put_back = |reason: String| {
        let (from, to) = (destination.clone(), quarantined.clone());
        async move {
            let moved = blocking(move || {
                crate::download::promotion::move_verified_blocking(&from, &to)
                    .map_err(|e| format!("{e:#}"))
            })
            .await;
            match moved {
                Ok(()) => reason,
                Err(error) => format!("{reason} The file stays at its destination: {error}"),
            }
        }
    };

    let claimed = sqlx::query(
        "UPDATE download_queue SET status = 'downloading' WHERE id = ? AND status = 'failed'",
    )
    .bind(row.queue_id)
    .execute(db)
    .await;
    match claimed {
        Ok(done) if done.rows_affected() == 1 => {}
        Ok(_) => return Err(put_back("The download changed while keeping it.".to_string()).await),
        Err(e) => return Err(put_back(e.to_string()).await),
    }

    let worker = crate::worker::DownloadWorker::new(db.clone(), worker_state.clone());
    let _ = worker.mark_complete(row.queue_id, &result).await;

    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
            .bind(row.queue_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    if status.as_deref() != Some("complete") {
        crate::db::write_or_log(
            "download review keep: put the row back to failed",
            sqlx::query(
                "UPDATE download_queue SET status = 'failed' WHERE id = ? AND status != 'complete'",
            )
            .bind(row.queue_id)
            .execute(db),
        )
        .await;
        return Err(put_back("The download could not be completed.".to_string()).await);
    }
    close_review(db, review_id, "kept").await
}

/// **Reject**: el fichero sale de la cuarentena. La fila sigue fallida.
pub async fn reject(db: &SqlitePool, review_id: i64) -> Result<(), String> {
    let row = load_pending(db, review_id).await?;
    let quarantined = quarantined_file(&row.quarantined_path)?;
    blocking(move || match std::fs::remove_file(&quarantined) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot delete '{}': {e}", quarantined.display())),
    })
    .await?;
    close_review(db, review_id, "rejected").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_gate_doubts_are_reviewable() {
        assert_eq!(
            reviewable_kind("EditionVariant: isrc mismatch: delivered item 'A' vs catalog 'B'"),
            Some(ReviewKind::EditionVariant)
        );
        assert_eq!(
            reviewable_kind("IdentityConflict: delivery needs manual review: title differs"),
            Some(ReviewKind::IdentityConflict)
        );
        assert_eq!(
            reviewable_kind("duration out of tolerance: physical 30.0s"),
            None
        );
        assert_eq!(
            reviewable_kind("IdentityConflict: forbidden fallback"),
            None
        );
        assert_eq!(reviewable_kind("RejectedQuality: requested hires"), None);
    }

    #[test]
    fn a_path_outside_the_quarantine_is_never_touched() {
        assert!(quarantined_file("/music/Artist/Album/01 Song.flac").is_err());
        let inside = syncify_core_domain::layout::rejection_quarantine_dir(Path::new("/music"))
            .join("01 Song.rejected-q7.flac");
        assert!(quarantined_file(&inside.to_string_lossy()).is_ok());
    }
}
