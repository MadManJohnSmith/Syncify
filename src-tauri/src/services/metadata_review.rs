//! Cola `needs_review` de contradicciones de metadatos (80a, issue #435;
//! ADR-0006 decisión 8).
//!
//! El refresco de metadatos (#436) rellena huecos y nunca pisa un valor no
//! nulo; cuando el proveedor contradice un campo material (artista, álbum o
//! año) deja aquí la evidencia de ambos lados. Este módulo es la única puerta
//! de escritura de `metadata_reviews` (migración 0126).
//!
//! Tres operaciones de conjuntos, cada una atómica:
//!
//! ```text
//! operación        entrada                         efecto
//! open_reviews     contradicciones detectadas      abre o refresca `pending`
//! list_reviews     filtro de estado (+ pista)      evidencia de los dos lados
//! resolve_reviews  (revisión, decisión) por fila   cierra con valor elegido
//! ```
//!
//! Reglas que fija:
//!
//!   * **Marcar no toca el catálogo ni el audio.** Abrir y resolver solo
//!     escriben `metadata_reviews`. Aplicar el valor elegido a `tracks`,
//!     `albums` o `track_artists` es de la resolución con rastro (#437).
//!   * **Un hueco no es contradicción.** Una entrada con un lado vacío o con
//!     los dos valores iguales se rechaza: el relleno no pasa por revisión.
//!   * **Una decisión no se reabre sola.** Volver a detectar la misma
//!     evidencia (pista, campo, servicio, valor local y valor del proveedor)
//!     que una persona ya resolvió no abre otra revisión. Si el proveedor
//!     publica otro valor, es evidencia nueva y se abre.
//!   * **Resolver es todo o nada.** Si alguna revisión del lote no existe o ya
//!     está cerrada, no se cierra ninguna.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sqlx::{Connection, FromRow, SqliteConnection, SqlitePool};

/// Campo material del catálogo que el proveedor puede contradecir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataField {
    Artist,
    Album,
    Year,
}

impl MetadataField {
    pub fn as_str(self) -> &'static str {
        match self {
            MetadataField::Artist => "artist",
            MetadataField::Album => "album",
            MetadataField::Year => "year",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim() {
            "artist" => Ok(Self::Artist),
            "album" => Ok(Self::Album),
            "year" => Ok(Self::Year),
            other => Err(format!(
                "unknown metadata field '{other}'; expected artist, album or year"
            )),
        }
    }
}

/// Una contradicción detectada: el valor local no nulo frente al que publica
/// el proveedor para el mismo ítem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataConflict {
    pub track_id: i64,
    pub field: MetadataField,
    pub service_id: i64,
    pub account_id: Option<i64>,
    pub service_track_id: String,
    pub local_value: String,
    pub provider_value: String,
}

impl MetadataConflict {
    fn validate(&self) -> Result<(), String> {
        let label = format!("track {} field {}", self.track_id, self.field.as_str());
        if self.service_track_id.trim().is_empty() {
            return Err(format!("{label}: the provider item id is empty"));
        }
        if self.local_value.trim().is_empty() || self.provider_value.trim().is_empty() {
            return Err(format!(
                "{label}: a contradiction needs both values; an empty side is a gap to fill"
            ));
        }
        if self.local_value == self.provider_value {
            return Err(format!(
                "{label}: local and provider values are equal; nothing to review"
            ));
        }
        Ok(())
    }
}

/// Recuento de lo que hizo `open_reviews` con cada contradicción del lote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenOutcome {
    /// Revisiones `pending` nuevas.
    pub opened: u64,
    /// Revisiones `pending` existentes cuya evidencia cambió.
    pub refreshed: u64,
    /// Revisiones `pending` existentes con la misma evidencia.
    pub unchanged: u64,
    /// Contradicciones que una persona ya resolvió con esta misma evidencia.
    pub already_decided: u64,
}

/// Qué revisiones se listan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatusFilter {
    #[default]
    Pending,
    Closed,
    All,
}

impl ReviewStatusFilter {
    fn clause(self) -> &'static str {
        match self {
            ReviewStatusFilter::Pending => "r.status = 'pending'",
            ReviewStatusFilter::Closed => "r.status <> 'pending'",
            ReviewStatusFilter::All => "1 = 1",
        }
    }
}

/// Una revisión con la evidencia congelada de los dos lados.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct MetadataReview {
    pub id: i64,
    pub track_id: i64,
    pub field: String,
    pub service_id: i64,
    pub service_name: String,
    pub account_id: Option<i64>,
    pub account_name: Option<String>,
    pub service_track_id: String,
    pub local_value: String,
    pub provider_value: String,
    pub status: String,
    pub resolved_value: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub resolved_at: Option<String>,
}

/// Decisión humana sobre una revisión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataResolution {
    /// Se conserva el valor local; `resolved_value` copia `local_value`.
    KeepLocal,
    /// Se elige el valor del proveedor; `resolved_value` copia
    /// `provider_value`.
    AcceptProvider,
    /// La evidencia dejó de aplicar; no se elige valor.
    Dismiss,
}

impl MetadataResolution {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim() {
            "keep_local" => Ok(Self::KeepLocal),
            "accept_provider" => Ok(Self::AcceptProvider),
            "dismiss" => Ok(Self::Dismiss),
            other => Err(format!(
                "unknown metadata review resolution '{other}'; expected keep_local, accept_provider or dismiss"
            )),
        }
    }

    fn status(self) -> &'static str {
        match self {
            MetadataResolution::KeepLocal => "resolved_local",
            MetadataResolution::AcceptProvider => "resolved_provider",
            MetadataResolution::Dismiss => "dismissed",
        }
    }
}

/// Una revisión cerrada por `resolve_reviews`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct ResolvedReview {
    pub id: i64,
    pub track_id: i64,
    pub field: String,
    pub status: String,
    pub resolved_value: Option<String>,
}

#[derive(FromRow)]
struct PendingEvidence {
    id: i64,
    account_id: Option<i64>,
    service_track_id: String,
    local_value: String,
    provider_value: String,
}

/// Abre o refresca una revisión `pending` por cada contradicción del lote.
/// Valida el lote entero antes de escribir: una entrada que no es
/// contradicción (hueco o valores iguales) rechaza el lote sin abrir nada.
///
/// Atómica: abre una transacción propia o un savepoint si el llamador ya
/// está dentro de una.
pub async fn open_reviews(
    conn: &mut SqliteConnection,
    conflicts: &[MetadataConflict],
) -> Result<OpenOutcome, String> {
    for conflict in conflicts {
        conflict.validate()?;
    }
    let mut outcome = OpenOutcome::default();
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("metadata review open failed: {e}"))?;

    for conflict in conflicts {
        let field = conflict.field.as_str();
        let pending: Option<PendingEvidence> = sqlx::query_as(
            "SELECT id, account_id, service_track_id, local_value, provider_value \
             FROM metadata_reviews \
             WHERE track_id = ? AND field = ? AND service_id = ? AND status = 'pending'",
        )
        .bind(conflict.track_id)
        .bind(field)
        .bind(conflict.service_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("metadata review lookup failed: {e}"))?;

        if let Some(row) = pending {
            let same = row.account_id == conflict.account_id
                && row.service_track_id == conflict.service_track_id
                && row.local_value == conflict.local_value
                && row.provider_value == conflict.provider_value;
            if same {
                outcome.unchanged += 1;
                continue;
            }
            sqlx::query(
                "UPDATE metadata_reviews SET account_id = ?, service_track_id = ?, \
                 local_value = ?, provider_value = ?, updated_at = CURRENT_TIMESTAMP \
                 WHERE id = ?",
            )
            .bind(conflict.account_id)
            .bind(&conflict.service_track_id)
            .bind(&conflict.local_value)
            .bind(&conflict.provider_value)
            .bind(row.id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("metadata review refresh failed: {e}"))?;
            outcome.refreshed += 1;
            continue;
        }

        let decided: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM metadata_reviews \
             WHERE track_id = ? AND field = ? AND service_id = ? \
               AND status IN ('resolved_local', 'resolved_provider') \
               AND local_value = ? AND provider_value = ?)",
        )
        .bind(conflict.track_id)
        .bind(field)
        .bind(conflict.service_id)
        .bind(&conflict.local_value)
        .bind(&conflict.provider_value)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| format!("metadata review decision lookup failed: {e}"))?;
        if decided {
            outcome.already_decided += 1;
            continue;
        }

        sqlx::query(
            "INSERT INTO metadata_reviews \
             (track_id, field, service_id, account_id, service_track_id, local_value, provider_value) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(conflict.track_id)
        .bind(field)
        .bind(conflict.service_id)
        .bind(conflict.account_id)
        .bind(&conflict.service_track_id)
        .bind(&conflict.local_value)
        .bind(&conflict.provider_value)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("metadata review insert failed: {e}"))?;
        outcome.opened += 1;
    }

    tx.commit()
        .await
        .map_err(|e| format!("metadata review open commit failed: {e}"))?;
    Ok(outcome)
}

/// Revisiones según el filtro de estado, opcionalmente de una sola pista, de
/// la más reciente a la más antigua. Leer no decide nada.
pub async fn list_reviews(
    db: &SqlitePool,
    filter: ReviewStatusFilter,
    track_id: Option<i64>,
) -> Result<Vec<MetadataReview>, String> {
    sqlx::query_as(&format!(
        "SELECT r.id, r.track_id, r.field, r.service_id, s.name AS service_name, \
                r.account_id, a.display_name AS account_name, r.service_track_id, \
                r.local_value, r.provider_value, r.status, r.resolved_value, \
                r.created_at, r.updated_at, r.resolved_at \
         FROM metadata_reviews r \
         JOIN services s ON s.id = r.service_id \
         LEFT JOIN accounts a ON a.id = r.account_id \
         WHERE {} AND (?1 IS NULL OR r.track_id = ?1) \
         ORDER BY r.created_at DESC, r.id DESC",
        filter.clause()
    ))
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("metadata review list failed: {e}"))
}

/// Cierra cada revisión del lote con su decisión. Solo escribe
/// `metadata_reviews`: el catálogo queda como estaba.
///
/// Todo o nada: una revisión repetida en el lote, inexistente o ya cerrada
/// revierte el lote entero con un error que nombra cada una.
pub async fn resolve_reviews(
    conn: &mut SqliteConnection,
    decisions: &[(i64, MetadataResolution)],
) -> Result<Vec<ResolvedReview>, String> {
    let mut seen = BTreeSet::new();
    let repeated: BTreeSet<i64> = decisions
        .iter()
        .filter(|(id, _)| !seen.insert(*id))
        .map(|(id, _)| *id)
        .collect();
    if !repeated.is_empty() {
        return Err(format!(
            "metadata reviews appear more than once in the batch: {}",
            join_ids(&repeated)
        ));
    }

    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("metadata review resolve failed: {e}"))?;
    let mut resolved = Vec::with_capacity(decisions.len());
    let mut missing = BTreeSet::new();
    let mut closed = BTreeSet::new();

    for (review_id, resolution) in decisions {
        let row: Option<ResolvedReview> = sqlx::query_as(
            "UPDATE metadata_reviews SET status = ?1, \
                 resolved_value = CASE ?1 \
                     WHEN 'resolved_local' THEN local_value \
                     WHEN 'resolved_provider' THEN provider_value \
                 END, \
                 resolved_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP \
             WHERE id = ?2 AND status = 'pending' \
             RETURNING id, track_id, field, status, resolved_value",
        )
        .bind(resolution.status())
        .bind(review_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("metadata review resolve failed: {e}"))?;
        match row {
            Some(row) => resolved.push(row),
            None => {
                let exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM metadata_reviews WHERE id = ?)",
                )
                .bind(review_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| format!("metadata review lookup failed: {e}"))?;
                if exists {
                    closed.insert(*review_id);
                } else {
                    missing.insert(*review_id);
                }
            }
        }
    }

    if !missing.is_empty() || !closed.is_empty() {
        let mut reasons = Vec::new();
        if !missing.is_empty() {
            reasons.push(format!("not found: {}", join_ids(&missing)));
        }
        if !closed.is_empty() {
            reasons.push(format!("already closed: {}", join_ids(&closed)));
        }
        return Err(format!(
            "no metadata review was resolved; {}",
            reasons.join("; ")
        ));
    }

    tx.commit()
        .await
        .map_err(|e| format!("metadata review resolve commit failed: {e}"))?;
    Ok(resolved)
}

/// La fusión de identidad pliega `source` en `target`: las revisiones
/// abiertas comparaban los valores de la pista plegada, así que se
/// descartan; todas (con las decisiones ya tomadas) pasan a `target` para
/// conservar el rastro. Corre dentro de la transacción del merge.
pub(crate) async fn fold_track(
    conn: &mut SqliteConnection,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE metadata_reviews SET status = 'dismissed', \
             resolved_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP \
         WHERE track_id = ? AND status = 'pending'",
    )
    .bind(source_track_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| format!("identity review metadata_reviews dismiss failed: {e}"))?;
    sqlx::query("UPDATE metadata_reviews SET track_id = ? WHERE track_id = ?")
        .bind(target_track_id)
        .bind(source_track_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("identity review metadata_reviews merge failed: {e}"))?;
    Ok(())
}

fn join_ids(ids: &BTreeSet<i64>) -> String {
    ids.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
#[path = "metadata_review_tests.rs"]
mod tests;
