//! Lo que una persona decidió, guardado en `decision_log` (0162) sin depender de
//! ningún modelo, y el único punto por el que un modelo se enchufaría
//! ([`DecisionModel`]). Las colas de revisión escriben por trigger; aquí se
//! escriben las señales, las correcciones a mano y las muestras sin marcar.
//! Nada sale del equipo.

use std::collections::HashSet;

use serde_json::Value;
use sqlx::{SqliteConnection, SqlitePool};

/// Lo que un modelo puede decir de una señal. Solo ordena: nunca decide.
pub trait DecisionModel {
    /// La persona casi siempre descarta las señales de este tipo.
    fn usually_rejected(&self, code: &str) -> bool;
}

/// Con cuántas decisiones de un tipo se saca una conclusión.
const MIN_DECISIONS: i64 = 10;

/// El primer «modelo»: contar lo que siempre se rechaza.
pub struct RejectionCounts(HashSet<String>);

impl RejectionCounts {
    pub async fn learn(pool: &SqlitePool) -> Result<Self, sqlx::Error> {
        let codes: Vec<String> = sqlx::query_scalar(
            "SELECT substr(family, 8) FROM decision_log
             WHERE family LIKE 'signal:%' AND decision IS NOT NULL
             GROUP BY family
             HAVING COUNT(*) >= ?1 AND SUM(decision = 'dismissed') * 10 >= COUNT(*) * 9",
        )
        .bind(MIN_DECISIONS)
        .fetch_all(pool)
        .await?;
        Ok(Self(codes.into_iter().collect()))
    }
}

impl DecisionModel for RejectionCounts {
    fn usually_rejected(&self, code: &str) -> bool {
        self.0.contains(code)
    }
}

pub async fn record(
    conn: &mut SqliteConnection,
    family: &str,
    subject_id: i64,
    decision: &str,
    shown: &Value,
    rules_version: Option<i64>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO decision_log (family, subject_id, decision, shown, rules_version)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(family)
    .bind(subject_id)
    .bind(decision)
    .bind(shown.to_string())
    .bind(rules_version)
    .execute(conn)
    .await?;
    Ok(())
}

/// Borra el historial (botón de Settings). No cambia la biblioteca ni reabre
/// revisiones ya resueltas.
pub async fn clear(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM decision_log")
        .execute(pool)
        .await?
        .rows_affected())
}
