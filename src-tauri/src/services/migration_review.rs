//! M04 (#169): revisión de dudosos y match manual antes de arrancar.
//!
//! El motor de migración ya aplica un umbral (`MigrationOptions.match_threshold`)
//! y un match manual persistido en `migration_items`, pero ese match solo puede
//! adjuntarse cuando un job ya corrió. Esta pieza adelanta la revisión: recorre
//! el origen por páginas, busca el match automático de cada pista y devuelve
//! **solo** los ítems por debajo del umbral o sin match. El resto no entra en la
//! cola y el job lo procesa automático, como hasta ahora.
//!
//! La decisión de la persona (aceptar un destino u omitir el ítem) vive en
//! `migration_review_decisions` (0128), en el ámbito exacto servicio/cuenta de
//! origen → servicio/cuenta de destino. El job la lee en
//! [`decisions_for_job`] y `run_track_collection` la aplica como si fuera el
//! match manual de siempre: un `match` fija el destino y un `skip` deja el ítem
//! omitido sin escribir nada.
//!
//! La búsqueda es side-effect free: el trait [`TrackMatchGateway`] es el mismo
//! seam que usan los tests con gateway falso y el adaptador real solo lee del
//! destino. El preview y los conteos no cambian por abrir la revisión.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::commands::migration::{
    fetch_migration_source_tracks_page, prefetch_isrc_map, prefetch_local_destination_matches,
    MigrationSourceTrack,
};
use crate::models::DestinationTrackMatch;
use crate::services::migration_preview::count_migration_source_tracks;

/// Filas de origen que escanea una página de revisión si no se pide otra cosa.
pub const DEFAULT_REVIEW_SCAN: u32 = 50;
/// Techo de filas escaneadas por respuesta IPC.
pub const MAX_REVIEW_SCAN: u32 = 200;

/// Acción que acepta un destino concreto para el ítem.
pub const REVIEW_ACTION_MATCH: &str = "match";
/// Acción que omite el ítem sin escribir en el destino.
pub const REVIEW_ACTION_SKIP: &str = "skip";
/// Acción de comando que borra una decisión previa.
pub const REVIEW_ACTION_CLEAR: &str = "clear";

/// Colección que cubre esta revisión. Las demás colecciones se revisarán
/// cuando tengan su propio matcher y su propia cola; el esquema ya las admite.
pub const REVIEW_COLLECTION: &str = "tracks";

/// El par origen → destino al que pertenece una decisión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReviewScope {
    pub source_service: String,
    pub source_account_id: Option<i64>,
    pub destination_service: String,
    pub destination_account_id: Option<i64>,
}

impl MigrationReviewScope {
    pub fn new(
        source_service: impl Into<String>,
        source_account_id: Option<i64>,
        destination_service: impl Into<String>,
        destination_account_id: Option<i64>,
    ) -> Self {
        Self {
            source_service: source_service.into(),
            source_account_id,
            destination_service: destination_service.into(),
            destination_account_id,
        }
    }
}

/// Todo lo que necesita una página de revisión. `playlist_ids` conserva la
/// selección del wizard; `threshold` es el mismo umbral que usará el job.
#[derive(Debug, Clone, PartialEq)]
pub struct MigrationReviewRequest {
    pub scope: MigrationReviewScope,
    pub playlist_ids: Option<Vec<String>>,
    pub threshold: f64,
}

/// Una decisión ya persistida para un ítem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReviewDecision {
    pub source_external_id: String,
    pub action: String,
    pub destination_track_id: Option<String>,
}

/// Una decisión nueva que el comando valida antes de escribir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMigrationReviewDecision {
    pub scope: MigrationReviewScope,
    pub source_external_id: String,
    pub action: String,
    pub destination_track_id: Option<String>,
}

/// Resultado completo de una búsqueda de match de pista, conservando los
/// metadatos del candidato de destino cuando el proveedor los devuelve.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackMatchOutcome {
    pub confidence: f64,
    pub method: &'static str,
    pub destination_track_id: Option<String>,
    pub error: Option<String>,
    pub suggested_destination: Option<DestinationTrackMatch>,
}

impl TrackMatchOutcome {
    pub fn matched(
        confidence: f64,
        method: &'static str,
        suggested: DestinationTrackMatch,
    ) -> Self {
        Self {
            confidence,
            method,
            destination_track_id: Some(suggested.track_id.clone()),
            error: None,
            suggested_destination: Some(suggested),
        }
    }

    pub fn unmatched() -> Self {
        Self {
            confidence: 0.0,
            method: "none",
            destination_track_id: None,
            error: None,
            suggested_destination: None,
        }
    }

    pub fn with_error(confidence: f64, method: &'static str, error: String) -> Self {
        Self {
            confidence,
            method,
            destination_track_id: None,
            error: Some(error),
            suggested_destination: None,
        }
    }

    pub fn without_metadata(
        confidence: f64,
        method: &'static str,
        destination_track_id: Option<String>,
        error: Option<String>,
    ) -> Self {
        Self {
            confidence,
            method,
            destination_track_id,
            error,
            suggested_destination: None,
        }
    }

    pub fn into_tuple(self) -> (f64, &'static str, Option<String>, Option<String>) {
        (
            self.confidence,
            self.method,
            self.destination_track_id,
            self.error,
        )
    }
}

/// Un ítem dudoso de la página. `suggested_destination_track_id` y
/// `suggested_destination` exponen el mejor match automático (aunque esté por
/// debajo del umbral) para compararlo y aceptarlo de un clic; `decision`
/// refleja lo que la persona ya eligió, si eligió algo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationReviewItem {
    pub source_external_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub playlist_id: Option<String>,
    pub playlist_name: Option<String>,
    pub match_confidence: f64,
    pub match_method: String,
    pub suggested_destination_track_id: Option<String>,
    pub suggested_destination: Option<DestinationTrackMatch>,
    pub decision_action: Option<String>,
    pub decision_destination_track_id: Option<String>,
}

/// Página de dudosos. `scanned` y `total` permiten a la vista decir qué parte
/// del origen cubre la revisión sin inventar un recuento global de dudosos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationReviewQueue {
    pub items: Vec<MigrationReviewItem>,
    pub scanned: u32,
    pub total: i64,
    pub threshold: f64,
    pub next_offset: Option<u32>,
}

/// Seam de matching para la revisión: solo lee del destino, nunca escribe.
pub trait TrackMatchGateway: Send + Sync {
    fn match_track(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> impl std::future::Future<Output = TrackMatchOutcome> + Send;
}

/// Recorta el tamaño de escaneo pedido a un rango que una respuesta IPC puede
/// sostener. El cero no es una página válida: se normaliza a uno.
pub fn normalized_review_limit(limit: Option<u32>) -> u32 {
    limit
        .unwrap_or(DEFAULT_REVIEW_SCAN)
        .clamp(1, MAX_REVIEW_SCAN)
}

fn sorted_decisions(
    decisions: Vec<MigrationReviewDecision>,
) -> HashMap<String, MigrationReviewDecision> {
    decisions
        .into_iter()
        .map(|decision| (decision.source_external_id.clone(), decision))
        .collect()
}

/// Decisiones de un ámbito exacto. `None` en las cuentas es un ámbito real
/// (origen service-wide o destino por defecto), por eso se compara con `IS` y
/// no con `=`.
pub async fn decisions_for_scope(
    db: &SqlitePool,
    scope: &MigrationReviewScope,
) -> Result<Vec<MigrationReviewDecision>, String> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        r#"SELECT source_external_id, action, destination_id
           FROM migration_review_decisions
           WHERE source_service = ?
             AND source_account_id IS ?
             AND destination_service = ?
             AND destination_account_id IS ?
             AND collection = ?
           ORDER BY id"#,
    )
    .bind(&scope.source_service)
    .bind(scope.source_account_id)
    .bind(&scope.destination_service)
    .bind(scope.destination_account_id)
    .bind(REVIEW_COLLECTION)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read migration review decisions: {e}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(source_external_id, action, destination_track_id)| MigrationReviewDecision {
                source_external_id,
                action,
                destination_track_id,
            },
        )
        .collect())
}

/// Decisiones que aplican al job: las del ámbito exacto de su fila
/// `migration_jobs`. Un job con cuenta nula no hereda la decisión de una
/// cuenta concreta ni al revés.
pub async fn decisions_for_job(
    db: &SqlitePool,
    job_id: &str,
) -> Result<Vec<MigrationReviewDecision>, String> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        r#"SELECT d.source_external_id, d.action, d.destination_id
           FROM migration_review_decisions d
           JOIN migration_jobs mj ON mj.id = ?
           WHERE d.source_service = mj.source_service
             AND d.source_account_id IS mj.source_account_id
             AND d.destination_service = mj.destination_service
             AND d.destination_account_id IS mj.destination_account_id
             AND d.collection = ?
           ORDER BY d.id"#,
    )
    .bind(job_id)
    .bind(REVIEW_COLLECTION)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read migration review decisions for job {job_id}: {e}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(source_external_id, action, destination_track_id)| MigrationReviewDecision {
                source_external_id,
                action,
                destination_track_id,
            },
        )
        .collect())
}

/// Separa las decisiones en los dos mapas que consume el motor: el match
/// manual (id externo → id de destino) y los ítems omitidos.
pub fn split_decisions(
    decisions: Vec<MigrationReviewDecision>,
) -> (HashMap<String, String>, HashSet<String>) {
    let mut matches = HashMap::new();
    let mut skips = HashSet::new();
    for decision in decisions {
        match decision.action.as_str() {
            REVIEW_ACTION_MATCH => {
                if let Some(destination) = decision.destination_track_id {
                    matches.insert(decision.source_external_id, destination);
                }
            }
            REVIEW_ACTION_SKIP => {
                skips.insert(decision.source_external_id);
            }
            _ => {}
        }
    }
    (matches, skips)
}

/// Valida y escribe una decisión. El reemplazo es transaccional para que dos
/// revisiones concurrentes no dejen dos filas del mismo ítem. Una acción
/// desconocida o un `match` sin destino no toca la BD.
pub async fn record_decision(
    db: &SqlitePool,
    new_decision: NewMigrationReviewDecision,
) -> Result<MigrationReviewDecision, String> {
    if new_decision.scope.source_service.trim().is_empty()
        || new_decision.scope.destination_service.trim().is_empty()
        || new_decision.source_external_id.trim().is_empty()
    {
        return Err(
            "A migration review decision needs a source, a destination and an item id".to_string(),
        );
    }
    let destination_track_id = match new_decision.action.as_str() {
        REVIEW_ACTION_MATCH => Some(
            new_decision
                .destination_track_id
                .as_deref()
                .map(str::trim)
                .filter(|destination| !destination.is_empty())
                .ok_or_else(|| "A manual migration match needs a destination track id".to_string())?
                .to_string(),
        ),
        REVIEW_ACTION_SKIP => None,
        other => {
            return Err(format!(
                "Unknown migration review action '{other}'; use 'match' or 'skip'"
            ))
        }
    };

    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to begin migration review decision: {e}"))?;
    sqlx::query(
        r#"DELETE FROM migration_review_decisions
           WHERE source_service = ? AND source_account_id IS ?
             AND destination_service = ? AND destination_account_id IS ?
             AND collection = ? AND source_external_id = ?"#,
    )
    .bind(&new_decision.scope.source_service)
    .bind(new_decision.scope.source_account_id)
    .bind(&new_decision.scope.destination_service)
    .bind(new_decision.scope.destination_account_id)
    .bind(REVIEW_COLLECTION)
    .bind(&new_decision.source_external_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to replace migration review decision: {e}"))?;
    sqlx::query(
        r#"INSERT INTO migration_review_decisions
               (source_service, source_account_id, destination_service,
                destination_account_id, collection, source_external_id, action, destination_id)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(&new_decision.scope.source_service)
    .bind(new_decision.scope.source_account_id)
    .bind(&new_decision.scope.destination_service)
    .bind(new_decision.scope.destination_account_id)
    .bind(REVIEW_COLLECTION)
    .bind(&new_decision.source_external_id)
    .bind(&new_decision.action)
    .bind(&destination_track_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to store migration review decision: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit migration review decision: {e}"))?;

    Ok(MigrationReviewDecision {
        source_external_id: new_decision.source_external_id,
        action: new_decision.action,
        destination_track_id,
    })
}

/// Borra la decisión de un ítem. Es idempotente: borrar algo que no existe no
/// es un error.
pub async fn clear_decision(
    db: &SqlitePool,
    scope: &MigrationReviewScope,
    source_external_id: &str,
) -> Result<(), String> {
    sqlx::query(
        r#"DELETE FROM migration_review_decisions
           WHERE source_service = ? AND source_account_id IS ?
             AND destination_service = ? AND destination_account_id IS ?
             AND collection = ? AND source_external_id = ?"#,
    )
    .bind(&scope.source_service)
    .bind(scope.source_account_id)
    .bind(&scope.destination_service)
    .bind(scope.destination_account_id)
    .bind(REVIEW_COLLECTION)
    .bind(source_external_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to clear migration review decision: {e}"))?;
    Ok(())
}

/// Recorre una página del origen y devuelve solo los dudosos. El escaneo es
/// `limit + 1` filas para saber si queda cola; la respuesta nunca lleva más
/// que `limit` ítems y no materializa el universo de 30k.
pub async fn collect_review_page<G: TrackMatchGateway>(
    db: &SqlitePool,
    request: &MigrationReviewRequest,
    gateway: &G,
    offset: u32,
    limit: Option<u32>,
) -> Result<MigrationReviewQueue, String> {
    let limit = normalized_review_limit(limit);
    let total = count_migration_source_tracks(
        db,
        &request.scope.source_service,
        request.scope.source_account_id,
        request.playlist_ids.as_deref(),
    )
    .await?;

    let rows = fetch_migration_source_tracks_page(
        db,
        &request.scope.source_service,
        request.playlist_ids.as_deref(),
        request.scope.source_account_id,
        offset as i64,
        (limit + 1) as i64,
    )
    .await?;
    let has_more = rows.len() > limit as usize;
    let page: Vec<MigrationSourceTrack> = rows.into_iter().take(limit as usize).collect();

    let isrc_map = prefetch_isrc_map(db, &page).await;
    let local_matches =
        prefetch_local_destination_matches(db, &request.scope.destination_service, &page).await;
    let decisions = sorted_decisions(decisions_for_scope(db, &request.scope).await?);

    let mut items = Vec::new();
    for track in &page {
        let (confidence, method, suggested_id, suggested_destination) =
            if let Some(destination) = local_matches.get(&track.external_id) {
                (1.0, "isrc".to_string(), Some(destination.clone()), None)
            } else {
                let outcome = gateway
                    .match_track(
                        isrc_map.get(&track.external_id).map(String::as_str),
                        &track.title,
                        &track.artist,
                    )
                    .await;
                (
                    outcome.confidence,
                    outcome.method.to_string(),
                    outcome.destination_track_id,
                    outcome.suggested_destination,
                )
            };
        // Solo los unmatched o por debajo del umbral entran a revisión; el
        // resto sigue siendo automático.
        if suggested_id.is_some() && confidence >= request.threshold {
            continue;
        }
        let decision = decisions.get(&track.external_id);
        items.push(MigrationReviewItem {
            source_external_id: track.external_id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration_ms: track.duration_ms.filter(|&d| d > 0),
            playlist_id: track.playlist_id.clone(),
            playlist_name: track.playlist_name.clone(),
            match_confidence: confidence,
            match_method: method,
            suggested_destination_track_id: suggested_id,
            suggested_destination,
            decision_action: decision.map(|decision| decision.action.clone()),
            decision_destination_track_id: decision
                .and_then(|decision| decision.destination_track_id.clone()),
        });
    }

    Ok(MigrationReviewQueue {
        items,
        scanned: page.len() as u32,
        total,
        threshold: request.threshold,
        next_offset: has_more.then_some(offset + limit),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn match_without_destination_is_rejected_before_touching_the_database() {
        let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool");
        let error = record_decision(
            &pool,
            NewMigrationReviewDecision {
                scope: MigrationReviewScope::new("spotify", Some(1), "qobuz", Some(2)),
                source_external_id: "sp-1".to_string(),
                action: REVIEW_ACTION_MATCH.to_string(),
                destination_track_id: Some("   ".to_string()),
            },
        )
        .await
        .expect_err("a match without a destination must be rejected");
        assert!(error.contains("destination track id"), "{error}");
    }

    #[test]
    fn review_item_serializes_suggested_destination_and_source_duration() {
        let item = MigrationReviewItem {
            source_external_id: "sp-1".to_string(),
            title: "Breathe (In the Air)".to_string(),
            artist: "Pink Floyd".to_string(),
            album: Some("The Dark Side of the Moon".to_string()),
            duration_ms: Some(169_000),
            playlist_id: None,
            playlist_name: None,
            match_confidence: 0.78,
            match_method: "metadata".to_string(),
            suggested_destination_track_id: Some("qb-1".to_string()),
            suggested_destination: Some(DestinationTrackMatch {
                track_id: "qb-1".to_string(),
                title: "Breathe (In the Air) - Live at Wembley 1974".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("The Dark Side of the Moon (Live)".to_string()),
                duration_ms: 182_000,
                quality: Some("24-bit FLAC".to_string()),
                confidence: 0.78,
            }),
            decision_action: None,
            decision_destination_track_id: None,
        };

        let value = serde_json::to_value(&item).expect("serialize review item");
        assert_eq!(value["duration_ms"], 169_000);
        assert_eq!(value["suggested_destination_track_id"], "qb-1");
        assert_eq!(value["suggested_destination"]["track_id"], "qb-1");
        assert_eq!(
            value["suggested_destination"]["title"],
            "Breathe (In the Air) - Live at Wembley 1974"
        );
        assert_eq!(value["suggested_destination"]["artist"], "Pink Floyd");
        assert_eq!(
            value["suggested_destination"]["album"],
            "The Dark Side of the Moon (Live)"
        );
        assert_eq!(value["suggested_destination"]["duration_ms"], 182_000);
        assert_eq!(value["suggested_destination"]["quality"], "24-bit FLAC");

        let roundtrip: MigrationReviewItem =
            serde_json::from_value(value).expect("deserialize review item");
        assert_eq!(roundtrip, item);
    }

    #[test]
    fn review_item_serializes_null_suggested_destination_when_unmatched() {
        let item = MigrationReviewItem {
            source_external_id: "sp-2".to_string(),
            title: "Nude (Early Demo)".to_string(),
            artist: "Radiohead".to_string(),
            album: None,
            duration_ms: None,
            playlist_id: None,
            playlist_name: None,
            match_confidence: 0.0,
            match_method: "none".to_string(),
            suggested_destination_track_id: None,
            suggested_destination: None,
            decision_action: None,
            decision_destination_track_id: None,
        };

        let value = serde_json::to_value(&item).expect("serialize unmatched item");
        assert!(value["duration_ms"].is_null());
        assert!(value["suggested_destination_track_id"].is_null());
        assert!(value["suggested_destination"].is_null());

        let roundtrip: MigrationReviewItem =
            serde_json::from_value(value).expect("deserialize unmatched item");
        assert_eq!(roundtrip, item);
    }
}
