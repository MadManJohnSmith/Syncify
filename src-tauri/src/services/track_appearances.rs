//! Registro de apariciones (issue #77; ADR-0006 decisiones 26, 29 y 33).
//!
//! Una aparición es la evidencia de que una cuenta vio una pista en una de
//! sus playlists del proveedor: pista, cuenta, servicio, posición y fechas de
//! primera y última observación (migración 0125). El sync la escribe al
//! cerrar cada importación de playlist
//! ([`crate::services::playlist_canonical::finish_playlist_import`]) y el
//! enrutado de descargas del ADR-0005 la lee con [`list_valid_appearances`].
//!
//! Este módulo es la única puerta de escritura de `track_appearances` y la
//! única definición de «aparición válida».
//!
//! Cuarentena con su origen (decisión 29), derivada en lectura y sin marca
//! propia:
//!
//! ```text
//! motivo             condición                                     fecha
//! playlist_gone      la fuente de la playlist tiene marca          sync_quarantine.quarantined_at
//!                    en sync_quarantine (conciliación espejo)
//! account_unlinked   la cuenta cerró sesión                        accounts.last_auth_error_at
//!                    (invalid_reason = 'logged_out')
//! ```
//!
//! Cuando el origen reaparece (la conciliación retira la marca o la cuenta se
//! reautentica y limpia `invalid_reason`) la aparición vuelve a ser válida sin
//! tocar su fila. Desactivar o archivar una cuenta no la desvincula: conserva
//! todo (ADR-0007 decisión 3) y el enrutado ya la excluye por su estado.
//! Eliminar la cuenta borra su fuente y, con ella, su evidencia.
//!
//! Sin poda (decisión 33): nada aquí borra apariciones ni las invalida por
//! antigüedad; la vigencia temporal del derecho es de `download_entitlements`.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::commands::accounts::INVALID_REASON_LOGGED_OUT;
use crate::services::sync_quarantine::QuarantineFilter;

/// Motivo por el que una aparición no cuenta para el enrutado activo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceQuarantine {
    PlaylistGone,
    AccountUnlinked,
}

impl AppearanceQuarantine {
    fn from_db(value: &str) -> Option<Self> {
        match value {
            "playlist_gone" => Some(Self::PlaylistGone),
            "account_unlinked" => Some(Self::AccountUnlinked),
            _ => None,
        }
    }
}

/// Una aparición tal como la lee el enrutado. `quarantine` es `None` si la
/// aparición es válida; `quarantined_at` es la fecha de su origen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackAppearance {
    pub id: i64,
    pub track_id: i64,
    pub account_id: i64,
    pub service_name: String,
    pub playlist_id: i64,
    pub service_playlist_id: String,
    pub position: i64,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub quarantine: Option<AppearanceQuarantine>,
    pub quarantined_at: Option<String>,
}

#[derive(FromRow)]
struct AppearanceRow {
    id: i64,
    track_id: i64,
    account_id: i64,
    service_name: String,
    playlist_id: i64,
    service_playlist_id: String,
    position: i64,
    first_seen_at: String,
    last_seen_at: String,
    quarantine: Option<String>,
    quarantined_at: Option<String>,
}

impl From<AppearanceRow> for TrackAppearance {
    fn from(row: AppearanceRow) -> Self {
        Self {
            id: row.id,
            track_id: row.track_id,
            account_id: row.account_id,
            service_name: row.service_name,
            playlist_id: row.playlist_id,
            service_playlist_id: row.service_playlist_id,
            position: row.position,
            first_seen_at: row.first_seen_at,
            last_seen_at: row.last_seen_at,
            quarantine: row
                .quarantine
                .as_deref()
                .and_then(AppearanceQuarantine::from_db),
            quarantined_at: row.quarantined_at,
        }
    }
}

/// Registra las pistas que la cuenta vio en la playlist `service_playlist_id`,
/// en el orden del proveedor (posición 1-based). Una pista ya registrada en
/// ese origen refresca `last_seen_at` y, si la observación es completa, su
/// posición; nunca se duplica. Una pista repetida en la lista cuenta con su
/// primera posición.
///
/// Con una observación parcial (página caída, pista sin resolver) los índices
/// pueden estar corridos: se registran las pistas nuevas, pero no se mueve la
/// posición de las ya conocidas. Sin fuente para (cuenta, playlist) no hay
/// origen al que anclar la evidencia y no se escribe nada.
pub async fn record_playlist_appearances(
    db: &SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
    observed_track_ids: &[i64],
    observation_complete: bool,
) -> Result<(), sqlx::Error> {
    if observed_track_ids.is_empty() {
        return Ok(());
    }
    let observed =
        serde_json::to_string(observed_track_ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;

    sqlx::query(
        "INSERT INTO track_appearances \
             (track_id, playlist_source_id, account_id, service_id, position) \
         SELECT CAST(j.value AS INTEGER), ps.id, ps.account_id, ps.service_id, \
                MIN(CAST(j.key AS INTEGER)) + 1 \
         FROM playlist_sources ps, json_each(?3) j \
         WHERE ps.account_id = ?1 AND ps.service_playlist_id = ?2 \
         GROUP BY ps.id, CAST(j.value AS INTEGER) \
         ON CONFLICT (playlist_source_id, track_id) DO UPDATE SET \
             last_seen_at = CURRENT_TIMESTAMP, \
             position = CASE WHEN ?4 THEN excluded.position ELSE track_appearances.position END",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .bind(&observed)
    .bind(observation_complete)
    .execute(db)
    .await?;
    Ok(())
}

/// Apariciones con su motivo de cuarentena derivado del origen. `?1` es la
/// pista, `?2` el servicio o NULL y `?3` la marca de sesión cerrada.
const APPEARANCES_BASE: &str = "SELECT ta.id AS id, ta.track_id AS track_id, \
         ta.account_id AS account_id, s.name AS service_name, \
         ps.playlist_id AS playlist_id, ps.service_playlist_id AS service_playlist_id, \
         ta.position AS position, ta.first_seen_at AS first_seen_at, \
         ta.last_seen_at AS last_seen_at, \
         CASE WHEN a.invalid_reason = ?3 THEN 'account_unlinked' \
              WHEN q.id IS NOT NULL THEN 'playlist_gone' END AS quarantine, \
         CASE WHEN a.invalid_reason = ?3 THEN a.last_auth_error_at \
              WHEN q.id IS NOT NULL THEN q.quarantined_at END AS quarantined_at \
     FROM track_appearances ta \
     JOIN playlist_sources ps ON ps.id = ta.playlist_source_id \
     JOIN accounts a ON a.id = ta.account_id \
     JOIN services s ON s.id = ta.service_id \
     LEFT JOIN sync_quarantine q ON q.playlist_source_id = ta.playlist_source_id \
     WHERE ta.track_id = ?1 AND (?2 IS NULL OR LOWER(s.name) = LOWER(?2))";

/// Apariciones de una pista (de un servicio o de todos) según el filtro:
/// `Live` son las válidas, `Gone` las que están en cuarentena y `All` ambas.
/// Orden: la observación más reciente primero.
pub async fn list_track_appearances(
    db: &SqlitePool,
    track_id: i64,
    service_name: Option<&str>,
    filter: QuarantineFilter,
) -> Result<Vec<TrackAppearance>, sqlx::Error> {
    let clause = match filter {
        QuarantineFilter::Live => "quarantine IS NULL",
        QuarantineFilter::Gone => "quarantine IS NOT NULL",
        QuarantineFilter::All => "1 = 1",
    };
    let rows: Vec<AppearanceRow> = sqlx::query_as(&format!(
        "SELECT * FROM ({APPEARANCES_BASE}) WHERE {clause} \
         ORDER BY last_seen_at DESC, id DESC"
    ))
    .bind(track_id)
    .bind(service_name)
    .bind(INVALID_REASON_LOGGED_OUT)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(TrackAppearance::from).collect())
}

/// Lectura del enrutado: apariciones válidas de la pista en el servicio
/// (nombre sin distinguir mayúsculas), la más reciente primero.
pub async fn list_valid_appearances(
    db: &SqlitePool,
    track_id: i64,
    service_name: &str,
) -> Result<Vec<TrackAppearance>, sqlx::Error> {
    list_track_appearances(db, track_id, Some(service_name), QuarantineFilter::Live).await
}

// ==========================================================================
// Predicados SQL de pertenencia de playlist (#108)
// ==========================================================================

/// Condición SQL sobre UNA fila de `track_appearances` (alias `appearance`):
/// la aparición está viva si su fuente de playlist no está marcada en
/// `sync_quarantine` y la cuenta no está desvinculada por cierre de sesión.
/// Es la MISMA regla que [`TrackAppearance::quarantine`], pero en SQL para
/// que la biblioteca filtre y cuente sin reimplementarla.
fn live_appearance_row_sql(appearance: &str) -> String {
    format!(
        "(NOT EXISTS (SELECT 1 FROM sync_quarantine q_ta \
                      WHERE q_ta.playlist_source_id = {appearance}.playlist_source_id) \
          AND COALESCE((SELECT a_ta.invalid_reason FROM accounts a_ta \
                        WHERE a_ta.id = {appearance}.account_id), '') <> '{INVALID_REASON_LOGGED_OUT}')"
    )
}

/// Condición SQL «la pista `track_alias` tiene al menos una aparición viva».
/// Es la definición que consume la biblioteca (#108) para que una pista que
/// solo vive en una playlist aparezca y la cuarentena de #77 la excluya.
pub fn live_appearance_sql(track_alias: &str) -> String {
    let live = live_appearance_row_sql("ta_live");
    format!(
        "EXISTS (SELECT 1 FROM track_appearances ta_live \
                 WHERE ta_live.track_id = {track_alias}.id AND {live})"
    )
}

/// Condición SQL «la pista `track_alias` tiene alguna aparición registrada».
pub fn any_appearance_sql(track_alias: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM track_appearances ta_any \
                 WHERE ta_any.track_id = {track_alias}.id)"
    )
}

/// Condición SQL sobre una fila de `track_appearances` según el modo de
/// cuarentena. `Gone` es «tiene aparición y no está viva»: los dos motivos de
/// #77 (playlist ausente o cuenta desvinculada) son toda la cuarentena.
pub fn appearance_row_matches_filter_sql(appearance: &str, filter: QuarantineFilter) -> String {
    let live = live_appearance_row_sql(appearance);
    match filter {
        QuarantineFilter::Live => live,
        QuarantineFilter::Gone => format!("(NOT {live})"),
        QuarantineFilter::All => "1 = 1".to_string(),
    }
}

/// Condición SQL «la pista `track_alias` tiene alguna aparición que encaja con
/// el modo de cuarentena» (viva, en cuarentena o cualquiera). Es distinta de
/// [`appearance_row_matches_filter_sql`], que decide sobre UNA fila.
pub fn track_has_matching_appearance_sql(track_alias: &str, filter: QuarantineFilter) -> String {
    match filter {
        QuarantineFilter::Live => live_appearance_sql(track_alias),
        QuarantineFilter::Gone => format!(
            "({} AND NOT {})",
            any_appearance_sql(track_alias),
            live_appearance_sql(track_alias)
        ),
        QuarantineFilter::All => any_appearance_sql(track_alias),
    }
}

#[cfg(test)]
#[path = "track_appearances_tests.rs"]
mod tests;
