//! L-65 (decisión 1 del usuario): un corazón lleva el cambio al servicio donde
//! su API lo permite; si ningún servicio lo acepta, queda como "Local
//! favorite" y el "off" local se recuerda entre syncs.
//!
//! El estado local se fija de forma idempotente (C-01: nunca un toggle a
//! ciegas) y la decisión local vive en `favorite_local_overrides`, cuyos
//! triggers (migración 0163) impiden que una sync la deshaga.

use super::{perform_push_favorite_to_account, AppState};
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

/// Fallos seguidos tras los que se deja de insistir (sin red, servicio caído):
/// lo pendiente lo recoge el siguiente reintento.
const PUSH_GIVE_UP_AFTER: usize = 5;

/// Álbumes de Apple Music: `albums` no guarda su id; sale de los favoritos
/// importados con el mismo título y artista principal.
const APPLE_ALBUM_IDS_SQL: &str = "SELECT DISTINCT f.service_item_id FROM favorites f
     JOIN services s ON s.id = f.service_id
     JOIN albums al ON al.id = ?
     WHERE LOWER(s.name) = 'apple_music' AND f.item_type = 'album'
       AND LOWER(TRIM(f.title)) = LOWER(TRIM(al.title))
       AND EXISTS (SELECT 1 FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id
                   WHERE aa.album_id = al.id AND LOWER(TRIM(ar.name)) = LOWER(TRIM(f.artist_name)))";

/// Ids de proveedor de la entidad en servicios con una cuenta activa.
async fn favorite_push_targets(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
) -> Result<Vec<(String, String)>, String> {
    let mut raw: Vec<(String, String)> = match entity_type {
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

    if entity_type == "album" {
        let apple: Vec<String> = sqlx::query_scalar(APPLE_ALBUM_IDS_SQL)
            .bind(entity_id)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to read Apple Music album ids: {}", e))?;
        raw.extend(apple.into_iter().map(|id| ("apple_music".to_string(), id)));
    }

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
        // La fecha es la de la elección del usuario: un reintento de la
        // misma elección no la mueve (la fusión de entidades decide por ella).
        Some((is_favorite, local_only)) => sqlx::query(
            "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only, updated_at)
             VALUES (?, ?, ?, ?, datetime('now'))
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                 updated_at = CASE WHEN favorite_local_overrides.is_favorite = excluded.is_favorite
                                   THEN favorite_local_overrides.updated_at
                                   ELSE excluded.updated_at END,
                 is_favorite = excluded.is_favorite,
                 local_only = excluded.local_only",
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

    // Decisión provisional, pendiente de envío: mientras se habla con los
    // servicios (o si la app se cierra a medias) la sync no puede llevar la
    // contraria al usuario, y el reintento la recoge.
    write_override(db, entity_type, entity_id, Some((is_favorite, false))).await?;

    let mut pushed: Vec<String> = Vec::new();
    let mut failed: Vec<FavoritePushFailure> = Vec::new();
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
    // `(on, local_only = 0)` y `(off, local_only = 0)` quedan pendientes de
    // reintento; `(off, 1)` ya no tiene nada más que enviar.
    let final_override = if is_favorite {
        if local_only {
            Some((true, true))
        } else {
            (!failed.is_empty()).then_some((true, false))
        }
    } else if local_only || !failed.is_empty() {
        Some((false, false))
    } else {
        (!unsupported.is_empty()).then_some((false, true))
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

/// Resumen de llevar varios corazones a los servicios.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FavoritePushTally {
    /// Entidades aceptadas por al menos un servicio.
    pub pushed: i64,
    /// Entidades con algún envío fallido o sin intentar: quedan pendientes.
    pub failed: i64,
    /// Entidades sin ningún servicio que las acepte.
    pub local_only: i64,
    /// Motivos distintos de fallo (como mucho tres).
    pub errors: Vec<String>,
}

async fn has_push_target(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    entity_id: i64,
    service: Option<&str>,
) -> Result<bool, String> {
    Ok(favorite_push_targets(db, entity_type, entity_id)
        .await?
        .iter()
        .any(|(svc, _)| {
            service_supports_favorite_push(svc, entity_type)
                && service.is_none_or(|wanted| wanted.eq_ignore_ascii_case(svc))
        }))
}

/// Lleva a los servicios, una a una, decisiones ya tomadas por el usuario.
async fn push_decisions<P, Fut>(
    db: &sqlx::Pool<sqlx::Sqlite>,
    decisions: Vec<(String, i64, bool)>,
    push: &P,
) -> FavoritePushTally
where
    P: Fn(String, String, String, bool) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let mut tally = FavoritePushTally::default();
    let mut failures_in_a_row = 0;
    let note = |tally: &mut FavoritePushTally, message: String| {
        if tally.errors.len() < 3 && !tally.errors.contains(&message) {
            tally.errors.push(message);
        }
    };
    for (entity_type, entity_id, is_favorite) in decisions {
        if failures_in_a_row >= PUSH_GIVE_UP_AFTER {
            match has_push_target(db, &entity_type, entity_id, None).await {
                Ok(true) => tally.failed += 1,
                Ok(false) => tally.local_only += 1,
                Err(error) => {
                    tally.failed += 1;
                    note(&mut tally, error);
                }
            }
            continue;
        }
        match perform_set_favorite(db, &entity_type, entity_id, is_favorite, push).await {
            Ok(result) => {
                if !result.pushed.is_empty() {
                    tally.pushed += 1;
                }
                if result.failed.is_empty() {
                    if result.pushed.is_empty() {
                        tally.local_only += 1;
                    } else {
                        failures_in_a_row = 0;
                    }
                } else {
                    tally.failed += 1;
                    failures_in_a_row += 1;
                    for failure in result.failed {
                        note(
                            &mut tally,
                            format!("{}: {}", failure.service, failure.message),
                        );
                    }
                }
            }
            Err(error) => {
                tracing::warn!(
                    "favorite push: {} {} skipped: {}",
                    entity_type,
                    entity_id,
                    error
                );
                tally.failed += 1;
                note(&mut tally, error);
            }
        }
    }
    tally
}

/// Lleva a los servicios un corazón masivo ya guardado en local.
pub async fn push_bulk_favorites<P, Fut>(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    ids: &[i64],
    is_favorite: bool,
    push: &P,
) -> FavoritePushTally
where
    P: Fn(String, String, String, bool) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let decisions = ids
        .iter()
        .map(|id| (entity_type.to_string(), *id, is_favorite))
        .collect();
    push_decisions(db, decisions, push).await
}

/// Reintenta los corazones que no llegaron a su servicio (fallo de red,
/// credenciales, cuenta conectada después). La elección local no se toca si
/// vuelve a fallar. Con `service`, solo lo que ese servicio puede recibir.
pub async fn retry_pending_favorite_pushes<P, Fut>(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    push: &P,
) -> Result<FavoritePushTally, String>
where
    P: Fn(String, String, String, bool) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    // Orden aleatorio: unos pocos que fallan siempre no tapan al resto.
    let rows: Vec<(String, i64, bool)> = sqlx::query_as(
        "SELECT entity_type, entity_id, is_favorite FROM favorite_local_overrides
         WHERE is_favorite = 1 OR local_only = 0
         ORDER BY RANDOM()",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read pending favorites: {}", e))?;

    let mut pending = Vec::new();
    for (entity_type, entity_id, is_favorite) in rows {
        if has_push_target(db, &entity_type, entity_id, service).await? {
            pending.push((entity_type, entity_id, is_favorite));
        }
    }
    Ok(push_decisions(db, pending, push).await)
}

/// El envío real: a todas las cuentas activas del servicio.
pub(crate) fn production_favorite_push(
    db: sqlx::Pool<sqlx::Sqlite>,
) -> impl Fn(String, String, String, bool) -> PushFuture {
    move |service, kind, item_id, on| {
        let db = db.clone();
        Box::pin(async move {
            push_favorite_to_active_accounts(&db, &service, |account_id| {
                let (db, service, kind, item_id) =
                    (db.clone(), service.clone(), kind.clone(), item_id.clone());
                async move {
                    perform_push_favorite_to_account(
                        &db,
                        &service,
                        &kind,
                        &item_id,
                        on,
                        Some(account_id),
                    )
                    .await
                    .map(|_| ())
                }
            })
            .await
        })
    }
}

pub(crate) type PushFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;

/// Repite `push` en cada cuenta activa del servicio. Las marcadas para volver
/// a conectar solo se usan si no hay otra, para que el aviso salga.
pub async fn push_favorite_to_active_accounts<P, Fut>(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: &str,
    push: P,
) -> Result<(), String>
where
    P: Fn(i64) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let accounts: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT a.id, COALESCE(a.credentials_invalid, 0) <> 0 FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = LOWER(?) AND a.is_active = 1
         ORDER BY a.id",
    )
    .bind(service)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read accounts: {}", e))?;
    if accounts.is_empty() {
        return Err(format!("{} account not connected", service));
    }
    let any_valid = accounts.iter().any(|(_, invalid)| !invalid);
    let mut errors = Vec::new();
    for (account_id, invalid) in accounts {
        if invalid && any_valid {
            continue;
        }
        if let Err(error) = push(account_id).await {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Antes de traer favoritos de un servicio se le mandan los que quedaron
/// pendientes. Un fallo aquí no impide la sync.
pub(crate) async fn retry_pending_favorites_before_sync(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: &str,
) {
    let push = production_favorite_push(db.clone());
    match retry_pending_favorite_pushes(db, Some(service), &push).await {
        Ok(tally) if tally.failed > 0 => tracing::warn!(
            "favorite retry on {}: {} sent, {} still pending: {}",
            service,
            tally.pushed,
            tally.failed,
            tally.errors.join("; ")
        ),
        Ok(_) => {}
        Err(error) => tracing::warn!("favorite retry on {} failed: {}", service, error),
    }
}

/// Ids de `ids` que son favoritos ahora: con esto la interfaz mantiene a la
/// par todos sus corazones.
pub async fn perform_get_favorite_ids(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    ids: &[i64],
) -> Result<Vec<i64>, String> {
    let table = entity_table(normalize_entity_type(entity_type)?);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = ids
        .iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(",");
    sqlx::query_scalar(&format!(
        "SELECT id FROM {table} WHERE is_favorite = 1 AND id IN ({list})"
    ))
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read favorites: {}", e))
}

#[tauri::command]
pub async fn get_favorite_ids(
    state: State<'_, AppState>,
    entity_type: String,
    ids: Vec<i64>,
) -> Result<Vec<i64>, String> {
    perform_get_favorite_ids(&state.db, &entity_type, &ids).await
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
    let push = production_favorite_push(state.db.clone());
    perform_set_favorite(&state.db, &entity_type, entity_id, is_favorite, push).await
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
