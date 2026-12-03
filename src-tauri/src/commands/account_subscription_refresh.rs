//! Refresco de la suscripción por cuenta (90b, issue #444; ADR-0007
//! decisión 8).
//!
//! Lee del proveedor si la cuenta puede transmitir y descargar y hasta
//! cuándo, y lo guarda por las puertas de `services::account_subscription`
//! (#443), que deciden el corte de enrutado. Dos disparadores:
//!
//! ```text
//! disparador   ¿cuándo pregunta?                         enganche
//! Sync         si la última lectura tiene >= 24 h        accounts::ensure_account_can_sync
//! Reauth       siempre                                   auth::save_auth_result
//! ```
//!
//! Reglas que fija:
//!
//!   * **Una caída del proveedor no es una caducidad** (decisión 12). Un
//!     fallo de lectura no escribe nada: la cuenta sigue como estaba y el
//!     siguiente sync vuelve a preguntar.
//!   * **No decir nada no es caducar.** Si el proveedor responde sin datos
//!     de suscripción, solo se sella `subscription_checked_at`, para no
//!     volver a preguntarle en cada sync.
//!   * **El aviso es de la cuenta implicada.** Cuando una lectura saca a la
//!     cuenta del enrutado se registra un `warn` y se emite
//!     `auth-state-updated` con `action = "subscription_expired"` y su
//!     `account_id`; las hermanas no se tocan.
//!   * **El refresco nunca falla el sync ni el login.** Los enganches lo
//!     llaman en modo best effort y solo registran el error.

use std::future::Future;
use std::pin::Pin;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::services::account_subscription::{
    mark_subscription_checked, record_subscription_with_plan, subscription_validity,
    SubscriptionStatus, SubscriptionValidity,
};

/// Intervalo por defecto entre lecturas del proveedor al sincronizar.
pub const DEFAULT_REFRESH_INTERVAL: chrono::Duration = chrono::Duration::hours(24);

/// Qué disparó el refresco.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshTrigger {
    /// Un sync de la cuenta: respeta [`DEFAULT_REFRESH_INTERVAL`].
    Sync,
    /// Un login que guardó credenciales: pregunta siempre.
    Reauth,
}

/// Lo que el proveedor dijo de la suscripción.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionReading {
    pub status: SubscriptionStatus,
    /// Instante que SQLite lee (`record_subscription` lo normaliza a UTC).
    pub valid_until: Option<String>,
    /// Nombre del plan que publica el proveedor (Spotify: `premium`/`free`).
    /// `None` = no lo publicó; no se inventa.
    pub plan: Option<String>,
}

/// `Ok(None)` = el proveedor respondió sin datos de suscripción, o el
/// servicio no los publica; `Err` = proveedor no disponible.
pub type ReadResult = Result<Option<SubscriptionReading>, String>;

/// Lector de suscripción: recibe las credenciales DESCIFRADAS de la cuenta.
/// Producción usa [`ProductionSubscriptionReader`]; los tests inyectan uno
/// falso. El futuro va encajonado y `Send` por la misma razón que el
/// transporte de `account_refresh`: los enganches viven en comandos Tauri.
pub trait SubscriptionReader: Send + Sync {
    fn read<'a>(
        &'a self,
        service: &'a str,
        credentials: &'a Value,
    ) -> Pin<Box<dyn Future<Output = ReadResult> + Send + 'a>>;
}

/// Resultado de un refresco.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubscriptionRefresh {
    /// Sync con una lectura de hace menos del intervalo: no se preguntó.
    NotDue,
    /// La cuenta no tiene credenciales legibles: no se preguntó.
    NoCredentials,
    /// El proveedor no está disponible: no se escribió nada.
    Unavailable(String),
    /// El proveedor no dijo nada: solo se selló `subscription_checked_at`.
    ProviderSilent,
    /// Se guardó la lectura. `expired_now` = la cuenta enrutaba descargas y
    /// tras esta lectura deja de hacerlo (se avisó).
    Recorded {
        validity: SubscriptionValidity,
        expired_now: bool,
    },
}

/// ¿Toca preguntar al proveedor? Una lectura nunca hecha o ilegible, sí.
pub fn refresh_due(
    checked_at: Option<&str>,
    now: DateTime<Utc>,
    interval: chrono::Duration,
) -> bool {
    let Some(checked) = checked_at
        .and_then(|raw| NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%dT%H:%M:%SZ").ok())
    else {
        return true;
    };
    now.naive_utc() - checked >= interval
}

/// ¿La fecha de fin de Qobuz ya pasó? La fecha manda sobre el flag de
/// entitlement, igual que en `ROUTES_DOWNLOADS_SQL`: SQLite normaliza
/// `YYYY-MM-DD` a las 00:00 UTC de ese día, así que ese día ya no enruta.
fn qobuz_end_date_is_past(raw: &str, now: DateTime<Utc>) -> bool {
    let raw = raw.trim();
    if let Ok(instant) = DateTime::parse_from_rfc3339(raw) {
        return instant.with_timezone(&Utc) <= now;
    }
    if let Ok(instant) = DateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f%z") {
        return instant.with_timezone(&Utc) <= now;
    }
    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map(|date| date <= now.date_naive())
        .unwrap_or(false)
}

/// Lectura de un objeto de usuario de Qobuz (`user/get` o `user/login`).
///
/// `subscription.end_date` da la fecha; una fecha ya pasada corta por sí
/// sola (la fecha manda en `ROUTES_DOWNLOADS_SQL`). Los flags de
/// `credential` (o `credential.parameters`) dicen si la cuenta puede
/// transmitir: sin ninguno no hay evidencia y la respuesta es `None`.
pub fn qobuz_subscription_reading(payload: &Value) -> Option<SubscriptionReading> {
    let user = payload.get("user").unwrap_or(payload);
    let entitled = crate::commands::accounts::qobuz_streaming_entitlement(user).or_else(|| {
        let parameters = user.pointer("/credential/parameters")?;
        crate::commands::accounts::qobuz_streaming_entitlement(
            &serde_json::json!({ "credential": parameters }),
        )
    });
    let end_date = user
        .pointer("/subscription/end_date")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let expired_by_date = end_date
        .as_deref()
        .is_some_and(|date| qobuz_end_date_is_past(date, Utc::now()));
    if expired_by_date && entitled == Some(true) {
        tracing::warn!(
            end_date = end_date.as_deref().unwrap_or_default(),
            "qobuz subscription says entitled but end_date is in the past; the date wins"
        );
    }

    let status = if expired_by_date || entitled == Some(false) {
        SubscriptionStatus::Expired
    } else {
        match (entitled, &end_date) {
            (Some(true), _) | (None, Some(_)) => SubscriptionStatus::Active,
            _ => return None,
        }
    };
    Some(SubscriptionReading {
        status,
        valid_until: end_date,
        plan: None,
    })
}

/// Lectura de `GET /users/{id}/subscription` de Tidal.
///
/// `status` `ACTIVE` o `CANCELLED` (cancelada pero pagada hasta
/// `validUntil`) es vigente; `EXPIRED`/`INACTIVE`/`TERMINATED`, caducada.
/// `validUntil` llega como `2026-12-01T10:00:00.000+0000`, que SQLite no
/// lee: se normaliza aquí a UTC. Una fecha ilegible se descarta.
pub fn tidal_subscription_reading(body: &Value) -> Option<SubscriptionReading> {
    let valid_until = body
        .get("validUntil")
        .and_then(Value::as_str)
        .and_then(normalize_provider_instant);
    let status = match body
        .get("status")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .as_deref()
    {
        Some("ACTIVE") | Some("CANCELLED") | Some("CANCELED") => SubscriptionStatus::Active,
        Some("EXPIRED") | Some("INACTIVE") | Some("TERMINATED") => SubscriptionStatus::Expired,
        _ if valid_until.is_some() => SubscriptionStatus::Unknown,
        _ => return None,
    };
    Some(SubscriptionReading {
        status,
        valid_until,
        plan: None,
    })
}

/// Lectura de `GET /v1/me` de Spotify.
///
/// El campo `product` es el plan (`premium`/`free`). Spotify puede omitirlo
/// para apps en modo desarrollo: sin `product` no hay lectura y la respuesta
/// es `None` (el refresco sella la consulta; la ficha dice que el proveedor
/// no informa del plan, en vez de «not checked yet»).
///
/// Un plan gratuito es un plan real, no una caducidad: se guarda el nombre y
/// el estado queda `Unknown`, porque Spotify no publica aquí una fecha de
/// vigencia ni entitlement de descargas.
pub fn spotify_subscription_reading(profile: &Value) -> Option<SubscriptionReading> {
    let plan = profile
        .get("product")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_ascii_lowercase();
    let status = if plan == "premium" {
        SubscriptionStatus::Active
    } else {
        SubscriptionStatus::Unknown
    };
    Some(SubscriptionReading {
        status,
        valid_until: None,
        plan: Some(plan),
    })
}

fn normalize_provider_instant(raw: &str) -> Option<String> {
    let raw = raw.trim();
    DateTime::parse_from_rfc3339(raw)
        .or_else(|_| DateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .ok()
        .map(|dt| {
            dt.with_timezone(&Utc)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        })
}

fn credential_str<'a>(credentials: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| credentials.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Lector de producción: Qobuz (`user/get`) y Tidal (`/subscription`). Los
/// demás servicios no publican vigencia y responden `Ok(None)` sin red.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProductionSubscriptionReader;

impl SubscriptionReader for ProductionSubscriptionReader {
    fn read<'a>(
        &'a self,
        service: &'a str,
        credentials: &'a Value,
    ) -> Pin<Box<dyn Future<Output = ReadResult> + Send + 'a>> {
        Box::pin(async move {
            match service.to_ascii_lowercase().as_str() {
                "qobuz" => {
                    let Some(token) = credential_str(
                        credentials,
                        &["user_auth_token", "auth_token", "access_token"],
                    ) else {
                        return Ok(None);
                    };
                    let client = crate::services::qobuz::QobuzClient::new_with_token(
                        crate::services::qobuz::get_qobuz_app_id(),
                        crate::services::qobuz::get_qobuz_app_secret(),
                        token.to_string(),
                    );
                    let user = client.get_user_raw().await?;
                    Ok(qobuz_subscription_reading(&user))
                }
                "spotify" => {
                    let Some(token) = credential_str(credentials, &["access_token", "accessToken"])
                    else {
                        return Ok(None);
                    };
                    let client =
                        crate::services::spotify::SpotifyClient::new(token.to_string(), None, 0);
                    let profile = client.get_me_raw().await?;
                    Ok(spotify_subscription_reading(&profile))
                }
                "tidal" => {
                    let Some(token) = credential_str(credentials, &["access_token"]) else {
                        return Ok(None);
                    };
                    let user_id = credentials.get("user_id").and_then(|v| {
                        v.as_str()
                            .map(|s| s.trim().to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    });
                    let Some(user_id) = user_id.filter(|id| !id.is_empty()) else {
                        return Ok(None);
                    };
                    let country = credential_str(credentials, &["country_code"]).unwrap_or("US");
                    let client = crate::services::TidalClient::new(token.to_string())
                        .with_user(user_id, country.to_string());
                    let body = client.get_subscription().await?;
                    Ok(tidal_subscription_reading(&body))
                }
                _ => Ok(None),
            }
        })
    }
}

struct AccountForRefresh {
    service: String,
    checked_at: Option<String>,
    credentials: Option<Value>,
}

async fn load_account(pool: &SqlitePool, account_id: i64) -> Result<AccountForRefresh, String> {
    let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT s.name, a.credentials_json, a.subscription_checked_at \
         FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("refresco de suscripción: {e}"))?;
    let (service, encrypted, checked_at) =
        row.ok_or_else(|| format!("la cuenta {account_id} no existe"))?;
    // Una credencial ausente, indescifrable o que no es JSON no deja
    // preguntar: su reautenticación es de otra puerta (decisión 10).
    let credentials = encrypted
        .filter(|e| !e.trim().is_empty())
        .and_then(|e| crate::crypto::decrypt(&e).ok())
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
        .filter(Value::is_object);
    Ok(AccountForRefresh {
        service,
        checked_at,
        credentials,
    })
}

/// Refresca la suscripción de UNA cuenta. El reloj va inyectado (`now`)
/// para la decisión de intervalo; los sellos los pone SQLite.
pub async fn refresh_account_subscription(
    pool: &SqlitePool,
    account_id: i64,
    trigger: RefreshTrigger,
    reader: &dyn SubscriptionReader,
    now: DateTime<Utc>,
) -> Result<SubscriptionRefresh, String> {
    let account = load_account(pool, account_id).await?;
    if trigger == RefreshTrigger::Sync
        && !refresh_due(account.checked_at.as_deref(), now, DEFAULT_REFRESH_INTERVAL)
    {
        return Ok(SubscriptionRefresh::NotDue);
    }
    let Some(credentials) = account.credentials else {
        return Ok(SubscriptionRefresh::NoCredentials);
    };

    let reading = match reader.read(&account.service, &credentials).await {
        Ok(reading) => reading,
        Err(error) => {
            tracing::info!(
                account_id,
                service = %account.service,
                "subscription refresh: provider unavailable, nothing written: {error}"
            );
            return Ok(SubscriptionRefresh::Unavailable(error));
        }
    };
    let Some(reading) = reading else {
        mark_subscription_checked(pool, account_id).await?;
        return Ok(SubscriptionRefresh::ProviderSilent);
    };

    let routed_before = subscription_validity(pool, account_id)
        .await?
        .is_some_and(|v| v.routes_downloads);
    let validity = record_subscription_with_plan(
        pool,
        account_id,
        reading.status,
        reading.valid_until.as_deref(),
        reading.plan.as_deref(),
    )
    .await?;
    let expired_now = routed_before && !validity.routes_downloads;
    if expired_now {
        tracing::warn!(
            account_id,
            service = %account.service,
            "subscription expired: downloads are no longer routed to this account"
        );
        crate::commands::emit_auth_state_updated_for_account(
            &account.service,
            "subscription_expired",
            Some(account_id),
            validity.valid_until.as_deref(),
        );
    } else if !routed_before && validity.routes_downloads {
        tracing::info!(
            account_id,
            service = %account.service,
            "subscription renewed: downloads are routed to this account again"
        );
    }
    Ok(SubscriptionRefresh::Recorded {
        validity,
        expired_now,
    })
}

/// Enganche best effort: refresca con el lector de producción y nunca
/// propaga el error, porque ni el sync ni el login deben fallar por esto.
pub async fn refresh_subscription_best_effort(
    pool: &SqlitePool,
    account_id: i64,
    trigger: RefreshTrigger,
    reader: &dyn SubscriptionReader,
) {
    if let Err(error) =
        refresh_account_subscription(pool, account_id, trigger, reader, Utc::now()).await
    {
        tracing::warn!(account_id, ?trigger, "subscription refresh failed: {error}");
    }
}

#[cfg(test)]
#[path = "account_subscription_refresh_tests.rs"]
mod tests;
