//! Suscripción y vigencia por cuenta (90a, issue #443; ADR-0007 decisión 8).
//!
//! Única puerta de escritura de `accounts.subscription_status`,
//! `subscription_valid_until`, `subscription_checked_at` (migración 0127) y
//! `subscription_plan` (migración 0134), y dueño del predicado que corta el
//! enrutado de descargas.
//!
//! ```text
//! estado     valid_until           ¿enruta descargas?
//! unknown    NULL                  sí  (default del upgrade: no sabemos)
//! unknown    futura                sí
//! active     NULL o futura         sí
//! cualquiera ya pasada             no  (la fecha manda sobre el estado)
//! expired    cualquiera            no
//! ```
//!
//! Reglas que fija:
//!
//!   * **No saber no es caducar.** Una cuenta sin estado leído sigue
//!     enrutando, igual que `streaming_entitled = -1`: el upgrade no puede
//!     dejar a nadie sin descargas.
//!   * **Caducar no oculta la cuenta.** El corte solo la saca del enrutado de
//!     descargas; la fila, su biblioteca y su ficha siguen. Registrar una
//!     suscripción renovada la devuelve al enrutado sin más pasos.
//!   * **Una fecha ilegible se rechaza.** Si se guardara, `julianday()` la
//!     leería como NULL y la cuenta pasaría por vigente sin fecha.
//!   * **El plan describe el producto, no la vigencia.** `subscription_plan`
//!     guarda el literal del proveedor (Spotify `premium`/`free`) y no
//!     interviene en el enrutado; un plan gratuito no es una caducidad.
//!
//! El refresco al sincronizar y al reautenticar (#444) vive en
//! `commands::account_subscription_refresh` y escribe por estas puertas. La
//! ficha consume [`accounts_subscription_validity`] por IPC aditivo y pinta el
//! aviso con la acción de reautenticar (#445).

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

/// Predicado SQL «esta cuenta enruta descargas por vigencia». Espera la tabla
/// `accounts` con el alias `a`. Es el único sitio donde se decide el corte:
/// lo usan `get_service_fallback_account_ids`, el resolver de descargas y la
/// descarga de catálogo, y [`subscription_validity`] lo devuelve tal cual.
pub const ROUTES_DOWNLOADS_SQL: &str = "(a.subscription_status <> 'expired' \
     AND (a.subscription_valid_until IS NULL \
          OR julianday(a.subscription_valid_until) > julianday('now')))";

/// Estado de suscripción leído del proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    /// Nunca leído, o el proveedor no lo dijo. Enruta.
    Unknown,
    /// El proveedor confirma una suscripción que permite transmitir y descargar.
    Active,
    /// El proveedor dice que la suscripción terminó. No enruta.
    Expired,
}

impl SubscriptionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SubscriptionStatus::Unknown => "unknown",
            SubscriptionStatus::Active => "active",
            SubscriptionStatus::Expired => "expired",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim() {
            "unknown" => Ok(Self::Unknown),
            "active" => Ok(Self::Active),
            "expired" => Ok(Self::Expired),
            other => Err(format!("estado de suscripción desconocido: {other:?}")),
        }
    }
}

/// Vigencia de una cuenta tal como la ve el enrutado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionValidity {
    pub account_id: i64,
    pub status: SubscriptionStatus,
    /// Instante UTC `YYYY-MM-DDTHH:MM:SSZ`; `None` = sin fecha del proveedor.
    pub valid_until: Option<String>,
    /// Última lectura del proveedor; `None` = nunca leída.
    pub checked_at: Option<String>,
    /// Plan publicado por el proveedor (p. ej. Spotify `premium`/`free`);
    /// `None` = no lo publicó o todavía no se consultó.
    pub plan: Option<String>,
    /// Resultado de [`ROUTES_DOWNLOADS_SQL`] en el momento de la consulta.
    pub routes_downloads: bool,
    /// Lleva [`PREVIEW_STREAK_ALERT`] pistas seguidas entregando fragmentos.
    pub serves_previews: bool,
}

/// Pistas distintas y seguidas con fragmentos de 30 s a partir de las que la
/// ficha avisa (#585). Una o dos pueden ser cosa de la pista.
const PREVIEW_STREAK_ALERT: i64 = 3;

#[derive(FromRow)]
struct ValidityRow {
    id: i64,
    subscription_status: String,
    subscription_valid_until: Option<String>,
    subscription_checked_at: Option<String>,
    subscription_plan: Option<String>,
    routes_downloads: bool,
    preview_streak: i64,
}

impl TryFrom<ValidityRow> for SubscriptionValidity {
    type Error = String;

    fn try_from(row: ValidityRow) -> Result<Self, String> {
        Ok(Self {
            account_id: row.id,
            status: SubscriptionStatus::parse(&row.subscription_status)?,
            valid_until: row.subscription_valid_until,
            checked_at: row.subscription_checked_at,
            plan: row.subscription_plan,
            routes_downloads: row.routes_downloads,
            serves_previews: row.preview_streak >= PREVIEW_STREAK_ALERT,
        })
    }
}

fn validity_select(filter: &str) -> String {
    format!(
        "SELECT a.id, a.subscription_status, a.subscription_valid_until, \
                a.subscription_checked_at, a.subscription_plan, a.preview_streak, \
                {ROUTES_DOWNLOADS_SQL} AS routes_downloads \
         FROM accounts a {filter}"
    )
}

/// #585: anota si la cuenta entregó `service_track_id` entera o solo un
/// fragmento. Una entrega completa borra la racha; repetir la misma pista no la
/// alarga.
pub async fn record_delivery(
    pool: &SqlitePool,
    account_id: i64,
    service_track_id: i64,
    preview: bool,
) {
    let query = if preview {
        sqlx::query(
            "UPDATE accounts SET preview_streak = preview_streak + 1, preview_last_track = ? \
             WHERE id = ? AND preview_last_track IS NOT ?",
        )
        .bind(service_track_id)
        .bind(account_id)
        .bind(service_track_id)
    } else {
        sqlx::query(
            "UPDATE accounts SET preview_streak = 0, preview_last_track = NULL \
             WHERE id = ? AND preview_streak > 0",
        )
        .bind(account_id)
    };
    let _ = crate::db::write_or_log("record_delivery", query.execute(pool)).await;
}

/// Guarda lo que el proveedor dijo de la suscripción de una cuenta y sella
/// `subscription_checked_at`. `valid_until` se normaliza a UTC; un texto que
/// SQLite no lee como instante se rechaza sin escribir nada.
pub async fn record_subscription(
    pool: &SqlitePool,
    account_id: i64,
    status: SubscriptionStatus,
    valid_until: Option<&str>,
) -> Result<SubscriptionValidity, String> {
    record_subscription_with_plan(pool, account_id, status, valid_until, None).await
}

/// Igual que [`record_subscription`], añadiendo el plan que publicó el
/// proveedor (p. ej. Spotify `premium`/`free`). `plan = None` deja el plan
/// tal como estaba: una lectura sin plan no borra el último conocido.
pub async fn record_subscription_with_plan(
    pool: &SqlitePool,
    account_id: i64,
    status: SubscriptionStatus,
    valid_until: Option<&str>,
    plan: Option<&str>,
) -> Result<SubscriptionValidity, String> {
    let normalized = match valid_until {
        None => None,
        Some(raw) => {
            let instant: Option<String> =
                sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ?)")
                    .bind(raw.trim())
                    .fetch_one(pool)
                    .await
                    .map_err(|e| format!("vigencia de suscripción: {e}"))?;
            Some(instant.ok_or_else(|| format!("fecha de vigencia ilegible: {raw:?}"))?)
        }
    };

    let updated = sqlx::query(
        "UPDATE accounts \
         SET subscription_status = ?, \
             subscription_valid_until = ?, \
             subscription_plan = COALESCE(?, subscription_plan), \
             subscription_checked_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') \
         WHERE id = ?",
    )
    .bind(status.as_str())
    .bind(normalized)
    .bind(plan.map(str::trim).filter(|value| !value.is_empty()))
    .bind(account_id)
    .execute(pool)
    .await
    .map_err(|e| format!("vigencia de suscripción: {e}"))?;
    if updated.rows_affected() == 0 {
        return Err(format!("la cuenta {account_id} no existe"));
    }

    subscription_validity(pool, account_id)
        .await?
        .ok_or_else(|| format!("la cuenta {account_id} no existe"))
}

/// Sella `subscription_checked_at` sin tocar estado ni fecha: el proveedor
/// respondió pero no dijo nada de la suscripción (#444). Así el refresco de
/// 24 h no le vuelve a preguntar en cada sync, y no saber sigue sin caducar.
pub async fn mark_subscription_checked(pool: &SqlitePool, account_id: i64) -> Result<(), String> {
    let updated = sqlx::query(
        "UPDATE accounts \
         SET subscription_checked_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') \
         WHERE id = ?",
    )
    .bind(account_id)
    .execute(pool)
    .await
    .map_err(|e| format!("vigencia de suscripción: {e}"))?;
    if updated.rows_affected() == 0 {
        return Err(format!("la cuenta {account_id} no existe"));
    }
    Ok(())
}

/// Vigencia de una cuenta, o `None` si la cuenta no existe.
pub async fn subscription_validity(
    pool: &SqlitePool,
    account_id: i64,
) -> Result<Option<SubscriptionValidity>, String> {
    let row: Option<ValidityRow> = sqlx::query_as(&validity_select("WHERE a.id = ?"))
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("vigencia de suscripción: {e}"))?;
    row.map(SubscriptionValidity::try_from).transpose()
}

/// Vigencia de todas las cuentas de un servicio, en orden de id. Incluye las
/// caducadas: dejar de enrutar no es desaparecer de la ficha.
pub async fn service_subscription_validity(
    pool: &SqlitePool,
    service_name: &str,
) -> Result<Vec<SubscriptionValidity>, String> {
    let rows: Vec<ValidityRow> = sqlx::query_as(&validity_select(
        "JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = LOWER(?) ORDER BY a.id",
    ))
    .bind(service_name)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("vigencia de suscripción: {e}"))?;
    rows.into_iter()
        .map(SubscriptionValidity::try_from)
        .collect()
}

/// Vigencia de todas las cuentas, en orden de id. Es la lectura que la ficha
/// usa para una sola llamada IPC (#445); incluye las cuentas caducadas porque
/// siguen visibles y se pueden renovar.
pub async fn accounts_subscription_validity(
    pool: &SqlitePool,
) -> Result<Vec<SubscriptionValidity>, String> {
    let rows: Vec<ValidityRow> = sqlx::query_as(&validity_select("ORDER BY a.id"))
        .fetch_all(pool)
        .await
        .map_err(|e| format!("vigencia de suscripción: {e}"))?;
    rows.into_iter()
        .map(SubscriptionValidity::try_from)
        .collect()
}

#[cfg(test)]
#[path = "account_subscription_tests.rs"]
mod tests;
