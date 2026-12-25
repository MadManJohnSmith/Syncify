//! L-65 (decisión 1 del usuario): un corazón lleva el cambio al servicio donde
//! su API lo permite; si ningún servicio lo acepta, queda como "Local
//! favorite" y el "off" local se recuerda entre syncs.
//!
//! El estado local se fija de forma idempotente (C-01: nunca un toggle a
//! ciegas) y la decisión local vive en `favorite_local_overrides`, cuyos
//! triggers (migración 0163) impiden que una sync la deshaga.

use super::{perform_push_favorite_to_service, AppState};
use serde::{Deserialize, Serialize};
use tauri::State;

use std::future::Future;

/// Resultado de llevar el corazón a un servicio.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FavoritePushFailure {
    pub service: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetFavoriteResult {
    pub entity_type: String,
    pub entity_id: i64,
    pub is_favorite: bool,
    /// Ningún servicio aceptó el cambio: es un favorito (o un "off") local.
    pub local_only: bool,
    /// Servicios que aceptaron el cambio.
    pub pushed: Vec<String>,
    /// Servicios enlazados que lo rechazaron (red, credenciales…).
    pub failed: Vec<FavoritePushFailure>,
    /// Servicios enlazados cuya API no admite este tipo (p. ej. álbumes en
    /// Deezer): el cambio no les llega.
    pub unsupported: Vec<String>,
}

/// Qué servicio admite qué tipo de favorito por API, según
/// `perform_push_favorite_to_service`.
pub fn service_supports_favorite_push(service: &str, entity_type: &str) -> bool {
    match service.to_ascii_lowercase().as_str() {
        "tidal" | "qobuz" | "spotify" => matches!(entity_type, "track" | "album" | "artist"),
        "apple_music" => matches!(entity_type, "track" | "album"),
        "deezer" | "soundcloud" => entity_type == "track",
        _ => false,
    }
}

fn normalize_entity_type(entity_type: &str) -> Result<&'static str, String> {
    match entity_type.to_ascii_lowercase().as_str() {
        "track" => Ok("track"),
        "album" => Ok("album"),
        "artist" => Ok("artist"),
        other => Err(format!("Unsupported favorite type: {}", other)),
    }
}

fn entity_table(entity_type: &str) -> &'static str {
    match entity_type {
        "track" => "tracks",
        "album" => "albums",
        _ => "artists",
    }
}

/// Ids de proveedor de la entidad en servicios con una cuenta activa.
async fn favorite_push_targets(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
) -> Result<Vec<(String, String)>, String> {
    let raw: Vec<(String, String)> = match entity_type {
        "track" => sqlx::query_as(
            "SELECT LOWER(s.name), ts.service_track_id
             FROM track_sources ts
             JOIN services s ON s.id = ts.service_id
             WHERE ts.track_id = ?",
        )
        .bind(entity_id)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to read track sources: {}", e))?,
        _ => {
            let row: Option<(Option<String>, Option<String>, Option<String>)> =
                sqlx::query_as(&format!(
                    "SELECT qobuz_id, tidal_id, spotify_id FROM {} WHERE id = ?",
                    entity_table(entity_type)
                ))
                .bind(entity_id)
                .fetch_optional(db)
                .await
                .map_err(|e| format!("Failed to read provider ids: {}", e))?;
            match row {
                Some((qobuz, tidal, spotify)) => {
                    [("qobuz", qobuz), ("tidal", tidal), ("spotify", spotify)]
                        .into_iter()
                        .filter_map(|(svc, id)| id.map(|id| (svc.to_string(), id)))
                        .collect()
                }
                None => Vec::new(),
            }
        }
    };

    let mut targets = Vec::new();
    for (service, item_id) in raw {
        let item_id = item_id.trim().to_string();
        if service == "local" || item_id.is_empty() {
            continue;
        }
        if targets
            .iter()
            .any(|(s, _): &(String, String)| s == &service)
        {
            continue;
        }
        let connected: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM accounts a JOIN services s ON s.id = a.service_id
                            WHERE LOWER(s.name) = ? AND a.is_active = 1)",
        )
        .bind(&service)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to read accounts: {}", e))?;
        if connected {
            targets.push((service, item_id));
        }
    }
    Ok(targets)
}

async fn write_override(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
    state: Option<(bool, bool)>,
) -> Result<(), String> {
    match state {
        Some((is_favorite, local_only)) => sqlx::query(
            "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only, updated_at)
             VALUES (?, ?, ?, ?, datetime('now'))
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                 is_favorite = excluded.is_favorite,
                 local_only = excluded.local_only,
                 updated_at = excluded.updated_at",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(i64::from(is_favorite))
        .bind(i64::from(local_only))
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| format!("Failed to save the local favorite: {}", e)),
        None => sqlx::query(
            "DELETE FROM favorite_local_overrides WHERE entity_type = ? AND entity_id = ?",
        )
        .bind(entity_type)
        .bind(entity_id)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| format!("Failed to clear the local favorite: {}", e)),
    }
}

/// Registra en `favorite_local_overrides` un cambio de corazón que no pasa
/// por los servicios. Lo usan las acciones masivas de Library, que no llaman
/// a cada servicio pista a pista: el cambio queda como decisión local.
/// Llamar ANTES del UPDATE de `is_favorite`, para que los triggers lo dejen pasar.
pub async fn record_local_favorite_decision(
    conn: &mut sqlx::SqliteConnection,
    entity_type: &str,
    ids: &[i64],
    is_favorite: bool,
) -> Result<(), String> {
    let entity_type = normalize_entity_type(entity_type)?;
    for id in ids {
        sqlx::query(
            "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only, updated_at)
             VALUES (?, ?, ?, ?, datetime('now'))
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                 is_favorite = excluded.is_favorite,
                 local_only = excluded.local_only,
                 updated_at = excluded.updated_at",
        )
        .bind(entity_type)
        .bind(id)
        .bind(i64::from(is_favorite))
        .bind(i64::from(is_favorite))
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to save the local favorite: {}", e))?;
    }
    Ok(())
}

/// Núcleo de [`set_favorite`]: `push` lleva el cambio a un servicio
/// `(service, entity_type, service_item_id, is_favorite)`. En producción es
/// `perform_push_favorite_to_service`; en los tests, un doble.
pub async fn perform_set_favorite<P, Fut>(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
    is_favorite: bool,
    push: P,
) -> Result<SetFavoriteResult, String>
where
    P: Fn(String, String, String, bool) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let entity_type = normalize_entity_type(entity_type)?;
    if entity_id <= 0 {
        return Err(format!("Invalid {} id: {}", entity_type, entity_id));
    }
    let table = entity_table(entity_type);
    let exists: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT 1 FROM {} WHERE id = ?)",
        table
    ))
    .bind(entity_id)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to read the {}: {}", entity_type, e))?;
    if !exists {
        return Err(format!("{} {} not found", entity_type, entity_id));
    }

    // Decisión provisional: mientras se habla con los servicios, la sync (o
    // el espejo local de cada push) no puede llevar la contraria al usuario.
    if is_favorite {
        write_override(db, entity_type, entity_id, None).await?;
    } else {
        write_override(db, entity_type, entity_id, Some((false, false))).await?;
    }

    let mut pushed = Vec::new();
    let mut failed = Vec::new();
    let mut unsupported = Vec::new();
    for (service, item_id) in favorite_push_targets(db, entity_type, entity_id).await? {
        if !service_supports_favorite_push(&service, entity_type) {
            unsupported.push(service);
            continue;
        }
        match push(
            service.clone(),
            entity_type.to_string(),
            item_id,
            is_favorite,
        )
        .await
        {
            Ok(()) => pushed.push(service),
            Err(message) => {
                tracing::warn!(
                    "set_favorite: {} {} not pushed to {}: {}",
                    entity_type,
                    entity_id,
                    service,
                    message
                );
                failed.push(FavoritePushFailure { service, message });
            }
        }
    }
    let local_only = pushed.is_empty();

    // Decisión final. Con el servicio al día no queda fila: manda él.
    let final_override = if is_favorite {
        local_only.then_some((true, true))
    } else if local_only || !failed.is_empty() || !unsupported.is_empty() {
        Some((false, false))
    } else {
        None
    };
    write_override(db, entity_type, entity_id, final_override).await?;

    let favorite_at = if is_favorite {
        "CASE WHEN is_favorite = 1 AND favorite_at IS NOT NULL THEN favorite_at ELSE datetime('now') END"
    } else {
        "NULL"
    };
    sqlx::query(&format!(
        "UPDATE {} SET is_favorite = ?, favorite_at = {} WHERE id = ?",
        table, favorite_at
    ))
    .bind(i64::from(is_favorite))
    .bind(entity_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to save the favorite: {}", e))?;

    Ok(SetFavoriteResult {
        entity_type: entity_type.to_string(),
        entity_id,
        is_favorite,
        local_only,
        pushed,
        failed,
        unsupported,
    })
}

/// Corazón de pista, álbum o artista: fija el estado pedido (idempotente),
/// lo lleva a los servicios enlazados y, si ninguno lo acepta, lo deja como
/// favorito local que la sync respeta.
#[tauri::command]
pub async fn set_favorite(
    state: State<'_, AppState>,
    entity_type: String,
    entity_id: i64,
    is_favorite: bool,
) -> Result<SetFavoriteResult, String> {
    let db = state.db.clone();
    perform_set_favorite(
        &state.db,
        &entity_type,
        entity_id,
        is_favorite,
        |service, kind, item_id, on| {
            let db = db.clone();
            async move {
                perform_push_favorite_to_service(&db, &service, &kind, &item_id, on)
                    .await
                    .map(|_| ())
            }
        },
    )
    .await
}

/// `true` si el favorito de la entidad es una decisión local (sin servicio).
pub async fn favorite_is_local_only(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM favorite_local_overrides
                        WHERE entity_type = ? AND entity_id = ? AND is_favorite = 1 AND local_only = 1)",
    )
    .bind(entity_type)
    .bind(entity_id)
    .fetch_one(db)
    .await
    .unwrap_or(false)
}
