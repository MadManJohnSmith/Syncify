//! Reparación de datos ya guardados (#81 y #890): ISRC en forma canónica,
//! fechas de publicación imposibles y entradas de Apple Music sin fuente.
//!
//! Misma forma que `library_dedup`: la vista previa solo lee; aplicar lo pide
//! la persona, copia antes la base entera y no borra ninguna fila. Volver a
//! aplicar no cambia nada. Fusionar duplicados no es de aquí: eso se confirma
//! grupo a grupo en `track_duplicates` y `library_dedup`.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};

use crate::services::library_values::{canonical_isrc, release_date};

/// Lo que hay por arreglar. `*_fixable` es lo que aplicar cambia; el resto se
/// informa.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRepairReport {
    /// ISRC con guiones, espacios o minúsculas que se pueden reescribir.
    pub isrc_fixable: i64,
    /// Mismo caso, pero otra pista ya tiene ese código: salen en Duplicates.
    pub isrc_conflicts: i64,
    pub dates_fixable: i64,
    /// Pistas de Apple Music sin fuente que recuperan la suya.
    pub apple_fixable: i64,
    /// Pistas de Apple Music sin fuente y sin id de Apple que poner.
    pub apple_unresolved: i64,
    pub tracks_without_isrc: i64,
    /// Grupos de duplicados pendientes de una decisión.
    pub duplicate_groups: i64,
}

impl LibraryRepairReport {
    pub fn fixable(&self) -> i64 {
        self.isrc_fixable + self.dates_fixable + self.apple_fixable
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRepairApplied {
    pub before: LibraryRepairReport,
    pub after: LibraryRepairReport,
    /// Copia de la base previa a los cambios; `None` si no había nada que hacer.
    pub backup: Option<String>,
}

#[derive(Debug, Default)]
struct Plan {
    isrc: Vec<(i64, Option<String>)>,
    isrc_conflicts: i64,
    dates: Vec<(i64, Option<String>)>,
    /// (pista, servicio, id de Apple).
    apple: Vec<(i64, i64, String)>,
    apple_unresolved: i64,
}

async fn plan(conn: &mut SqliteConnection) -> Result<Plan, sqlx::Error> {
    let mut plan = Plan::default();

    let isrcs: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, isrc FROM tracks WHERE isrc IS NOT NULL ORDER BY id")
            .fetch_all(&mut *conn)
            .await?;
    let mut holders: HashMap<String, usize> = HashMap::new();
    for (_, raw) in &isrcs {
        if let Some(code) = canonical_isrc(Some(raw)) {
            *holders.entry(code).or_default() += 1;
        }
    }
    for (id, raw) in isrcs {
        let code = canonical_isrc(Some(&raw));
        if code.as_deref() == Some(raw.as_str()) {
            continue;
        }
        match &code {
            Some(value) if holders.get(value).copied().unwrap_or(0) > 1 => plan.isrc_conflicts += 1,
            _ => plan.isrc.push((id, code)),
        }
    }

    let dates: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, CAST(release_date AS TEXT) FROM albums WHERE release_date IS NOT NULL",
    )
    .fetch_all(&mut *conn)
    .await?;
    for (id, raw) in dates {
        let fixed = release_date(&raw);
        if fixed.as_deref() != Some(raw.as_str()) {
            plan.dates.push((id, fixed));
        }
    }

    // El id de biblioteca de Apple quedó en la pertenencia (L00, #97).
    let apple: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT e.track_id, s.id, \
                (SELECT NULLIF(TRIM(m.provider_item), '') FROM library_memberships m \
                   JOIN accounts ma ON ma.id = m.account_id AND ma.service_id = s.id \
                  WHERE m.track_id = e.track_id AND NULLIF(TRIM(m.provider_item), '') IS NOT NULL \
                  ORDER BY m.id LIMIT 1) \
           FROM (SELECT account_id, track_id FROM library_entries \
                 UNION SELECT account_id, track_id FROM library_memberships) e \
           JOIN accounts a ON a.id = e.account_id \
           JOIN services s ON s.id = a.service_id AND s.name = 'apple_music' \
          WHERE NOT EXISTS (SELECT 1 FROM track_sources ts \
                             WHERE ts.track_id = e.track_id AND ts.service_id = s.id) \
          GROUP BY e.track_id, s.id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut claimed: BTreeSet<(i64, String)> = sqlx::query_as::<_, (i64, String)>(
        "SELECT service_id, service_track_id FROM track_sources \
          WHERE service_id IN (SELECT id FROM services WHERE name = 'apple_music')",
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    for (track, service, item) in apple {
        match item {
            Some(item) if claimed.insert((service, item.clone())) => {
                plan.apple.push((track, service, item))
            }
            _ => plan.apple_unresolved += 1,
        }
    }
    Ok(plan)
}

async fn report(
    conn: &mut SqliteConnection,
    plan: &Plan,
) -> Result<LibraryRepairReport, sqlx::Error> {
    let tracks_without_isrc: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tracks WHERE NULLIF(TRIM(COALESCE(isrc, '')), '') IS NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    let duplicate_groups: i64 =
        sqlx::query_scalar("SELECT COUNT(DISTINCT cluster_id) FROM track_duplicate_clusters")
            .fetch_one(&mut *conn)
            .await?;
    Ok(LibraryRepairReport {
        isrc_fixable: plan.isrc.len() as i64,
        isrc_conflicts: plan.isrc_conflicts,
        dates_fixable: plan.dates.len() as i64,
        apple_fixable: plan.apple.len() as i64,
        apple_unresolved: plan.apple_unresolved,
        tracks_without_isrc,
        duplicate_groups,
    })
}

/// Qué se arreglaría. No escribe.
pub async fn preview(pool: &SqlitePool) -> Result<LibraryRepairReport, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| format!("data repair connection failed: {e}"))?;
    let plan = plan(&mut conn)
        .await
        .map_err(|e| format!("data repair lookup failed: {e}"))?;
    report(&mut conn, &plan)
        .await
        .map_err(|e| format!("data repair counts failed: {e}"))
}

/// Copia la base en `backup` y aplica los arreglos en una transacción. Sin
/// copia verificada no se escribe nada.
pub async fn apply(pool: &SqlitePool, backup: &Path) -> Result<LibraryRepairApplied, String> {
    let before = preview(pool).await?;
    if before.fixable() == 0 {
        return Ok(LibraryRepairApplied {
            before: before.clone(),
            after: before,
            backup: None,
        });
    }
    crate::services::orphan_albums::backup_and_verify(pool, backup).await?;

    let failed = |e: sqlx::Error| format!("data repair failed: {e}");
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    let plan = plan(&mut tx).await.map_err(failed)?;
    for (id, isrc) in &plan.isrc {
        sqlx::query("UPDATE tracks SET isrc = ? WHERE id = ?")
            .bind(isrc)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
    }
    for (id, date) in &plan.dates {
        sqlx::query("UPDATE albums SET release_date = ? WHERE id = ?")
            .bind(date)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
    }
    for (track, service, item) in &plan.apple {
        sqlx::query(
            "INSERT OR IGNORE INTO track_sources \
                 (track_id, service_id, service_track_id, format, bitrate, available) \
             VALUES (?, ?, ?, 'AAC', 256, 1)",
        )
        .bind(track)
        .bind(service)
        .bind(item)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    }
    tx.commit().await.map_err(failed)?;

    Ok(LibraryRepairApplied {
        before,
        after: preview(pool).await?,
        backup: Some(backup.to_string_lossy().into_owned()),
    })
}

#[cfg(test)]
#[path = "library_data_repair_tests.rs"]
mod tests;
