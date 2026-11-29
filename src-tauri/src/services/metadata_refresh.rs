//! Relleno de huecos y detección de contradicciones (80b, issue #436;
//! ADR-0006 decisión 8).
//!
//! El refresco compara lo que publica el proveedor con el valor local de cada
//! campo material (artista, álbum y año) y decide una de tres cosas:
//!
//! ```text
//! local          proveedor        efecto
//! vacío          valor            rellena el hueco
//! valor          otro valor       abre/refresca `metadata_reviews`
//! valor          mismo valor      no toca nada
//! ```
//!
//! Reglas que fija:
//!
//!   * **Un valor no nulo nunca se pisa.** Los rellenos escriben con guardas
//!     `IS NULL`/`NOT EXISTS` sobre el catálogo; no hay un `UPDATE` ciego.
//!   * **Rellenar y marcar es una sola transacción.** Si abrir las revisiones
//!     falla, los rellenos de esa pista se revierten.
//!   * **Solo los campos materiales van a revisión.** El contrato de 80b es
//!     artista, álbum y año; título, portada u otros metadatos no generan
//!     contradicción.
//!   * **La evidencia es la del proveedor.** Se guarda el valor local con el
//!     que se comparó y el valor del proveedor, tal y como llegan del ítem; la
//!     resolución humana que aplica un valor al catálogo vive en
//!     `metadata_review` (#437).
//!
//! No hay migración: la cola es `metadata_reviews` (0126, #435). Este módulo
//! decide huecos y contradicciones; `metadata_review` sigue siendo la única
//! puerta de escritura de la cola.

use sqlx::{Connection, FromRow, SqliteConnection};

use crate::services::metadata_review::{
    open_reviews, MetadataConflict, MetadataField, OpenOutcome,
};

/// Clave del ítem del proveedor cuyo refresco se está aplicando.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderTrackKey {
    pub track_id: i64,
    pub service_id: i64,
    pub account_id: Option<i64>,
    pub service_track_id: String,
}

/// Valor local de los tres campos materiales de una pista.
#[derive(Debug, Clone, Default, PartialEq, Eq, FromRow)]
pub struct LocalMetadata {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<i32>,
}

/// Lo que publica el proveedor para el ítem. Un `None` (o un texto vacío) es
/// un dato que el proveedor no ofrece; no borra nada.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderMetadata {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<i32>,
}

/// Relleno concreto que el plan aplicará al catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataFill {
    pub field: MetadataField,
    pub value: String,
}

/// Decisión por campo, calculada antes de tocar la base.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetadataRefreshPlan {
    /// Campos vacíos que se rellenan con el valor del proveedor.
    pub fills: Vec<MetadataFill>,
    /// Valores no nulos que contradicen al proveedor; van a revisión.
    pub conflicts: Vec<MetadataConflict>,
    /// Valores no nulos que coinciden con el proveedor.
    pub unchanged: Vec<MetadataField>,
    /// Campos que el proveedor no publica.
    pub absent: Vec<MetadataField>,
}

/// Resultado de aplicar un plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshOutcome {
    /// Rellenos que de verdad se escribieron (las guardas pueden descartar
    /// alguno si el catálogo cambió desde que se leyó).
    pub filled: Vec<MetadataFill>,
    pub unchanged: Vec<MetadataField>,
    pub absent: Vec<MetadataField>,
    pub reviews: OpenOutcome,
}

/// Lee el valor local de los tres campos materiales. `None` si la pista no
/// existe.
pub async fn read_local_metadata(
    conn: &mut SqliteConnection,
    track_id: i64,
) -> Result<Option<LocalMetadata>, String> {
    sqlx::query_as(
        "SELECT \
             (SELECT a.name FROM track_artists ta \
              JOIN artists a ON a.id = ta.artist_id \
              WHERE ta.track_id = t.id AND COALESCE(ta.role, 'primary') = 'primary' \
              ORDER BY a.id LIMIT 1) AS artist, \
             (SELECT al.title FROM albums al WHERE al.id = t.album_id) AS album, \
             t.release_year AS year \
         FROM tracks t WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("metadata refresh local read failed: {e}"))
}

/// Decide qué rellenar y qué mandar a revisión. No escribe nada.
pub fn plan_refresh(
    key: &ProviderTrackKey,
    local: &LocalMetadata,
    provider: &ProviderMetadata,
) -> MetadataRefreshPlan {
    let mut plan = MetadataRefreshPlan::default();
    plan_text(
        &mut plan,
        key,
        MetadataField::Artist,
        local.artist.as_deref(),
        provider.artist.as_deref(),
    );
    plan_text(
        &mut plan,
        key,
        MetadataField::Album,
        local.album.as_deref(),
        provider.album.as_deref(),
    );
    plan_year(&mut plan, key, local.year, provider.year);
    plan
}

/// Aplica el refresco de una pista: rellena huecos y abre las revisiones de
/// las contradicciones en la misma transacción. Nunca sobrescribe un valor no
/// nulo.
pub async fn refresh_track(
    conn: &mut SqliteConnection,
    key: &ProviderTrackKey,
    provider: &ProviderMetadata,
) -> Result<RefreshOutcome, String> {
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("metadata refresh begin failed: {e}"))?;
    let local = read_local_metadata(&mut tx, key.track_id)
        .await?
        .ok_or_else(|| format!("metadata refresh: track {} not found", key.track_id))?;
    let plan = plan_refresh(key, &local, provider);

    let mut filled = Vec::new();
    for fill in &plan.fills {
        if apply_fill(&mut tx, key.track_id, fill).await? {
            filled.push(fill.clone());
        }
    }
    let reviews = open_reviews(&mut tx, &plan.conflicts).await?;

    tx.commit()
        .await
        .map_err(|e| format!("metadata refresh commit failed: {e}"))?;
    Ok(RefreshOutcome {
        filled,
        unchanged: plan.unchanged,
        absent: plan.absent,
        reviews,
    })
}

fn plan_text(
    plan: &mut MetadataRefreshPlan,
    key: &ProviderTrackKey,
    field: MetadataField,
    local: Option<&str>,
    provider: Option<&str>,
) {
    let local = trimmed(local);
    let provider = trimmed(provider);
    match (local, provider) {
        (None, Some(value)) => plan.fills.push(MetadataFill { field, value }),
        (Some(local), Some(provider)) if same_text(&local, &provider) => {
            plan.unchanged.push(field);
        }
        (Some(local), Some(provider)) => plan.conflicts.push(conflict(key, field, local, provider)),
        (Some(_), None) | (None, None) => plan.absent.push(field),
    }
}

fn plan_year(
    plan: &mut MetadataRefreshPlan,
    key: &ProviderTrackKey,
    local: Option<i32>,
    provider: Option<i32>,
) {
    let provider = provider.filter(|year| (1000..=9999).contains(year));
    match (local, provider) {
        (None, Some(year)) => plan.fills.push(MetadataFill {
            field: MetadataField::Year,
            value: year.to_string(),
        }),
        (Some(local), Some(provider)) if local == provider => {
            plan.unchanged.push(MetadataField::Year);
        }
        (Some(local), Some(provider)) => plan.conflicts.push(conflict(
            key,
            MetadataField::Year,
            local.to_string(),
            provider.to_string(),
        )),
        (Some(_), None) | (None, None) => plan.absent.push(MetadataField::Year),
    }
}

fn conflict(
    key: &ProviderTrackKey,
    field: MetadataField,
    local_value: String,
    provider_value: String,
) -> MetadataConflict {
    MetadataConflict {
        track_id: key.track_id,
        field,
        service_id: key.service_id,
        account_id: key.account_id,
        service_track_id: key.service_track_id.clone(),
        local_value,
        provider_value,
    }
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn same_text(left: &str, right: &str) -> bool {
    normalize_text(left) == normalize_text(right)
}

fn normalize_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

async fn apply_fill(
    conn: &mut SqliteConnection,
    track_id: i64,
    fill: &MetadataFill,
) -> Result<bool, String> {
    match fill.field {
        MetadataField::Artist => fill_artist(conn, track_id, &fill.value).await,
        MetadataField::Album => fill_album(conn, track_id, &fill.value).await,
        MetadataField::Year => fill_year(conn, track_id, &fill.value).await,
    }
}

async fn fill_artist(
    conn: &mut SqliteConnection,
    track_id: i64,
    name: &str,
) -> Result<bool, String> {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT a.id FROM track_artists ta \
         JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? AND COALESCE(ta.role, 'primary') = 'primary' \
         ORDER BY a.id LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("metadata refresh artist lookup failed: {e}"))?;
    if existing.is_some() {
        return Ok(false);
    }

    let artist_id = find_or_create_artist(conn, name).await?;
    let inserted = sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) \
         SELECT ?, ?, 'primary' \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM track_artists \
             WHERE track_id = ? AND COALESCE(role, 'primary') = 'primary' \
         )",
    )
    .bind(track_id)
    .bind(artist_id)
    .bind(track_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| format!("metadata refresh artist fill failed: {e}"))?;
    Ok(inserted.rows_affected() > 0)
}

async fn find_or_create_artist(conn: &mut SqliteConnection, name: &str) -> Result<i64, String> {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(TRIM(?)) ORDER BY id LIMIT 1",
    )
    .bind(name)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("metadata refresh artist lookup failed: {e}"))?;
    if let Some(id) = existing {
        return Ok(id);
    }
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| format!("metadata refresh artist insert failed: {e}"))
}

async fn fill_album(
    conn: &mut SqliteConnection,
    track_id: i64,
    title: &str,
) -> Result<bool, String> {
    let current: Option<Option<i64>> =
        sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("metadata refresh album lookup failed: {e}"))?;
    match current {
        None => return Err(format!("metadata refresh: track {track_id} not found")),
        Some(Some(_)) => return Ok(false),
        Some(None) => {}
    }

    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM albums WHERE LOWER(TRIM(title)) = LOWER(TRIM(?)) ORDER BY id LIMIT 1",
    )
    .bind(title)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("metadata refresh album lookup failed: {e}"))?;
    let album_id = match existing {
        Some(id) => id,
        None => sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| format!("metadata refresh album insert failed: {e}"))?,
    };

    let updated = sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ? AND album_id IS NULL")
        .bind(album_id)
        .bind(track_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("metadata refresh album fill failed: {e}"))?;
    Ok(updated.rows_affected() > 0)
}

async fn fill_year(
    conn: &mut SqliteConnection,
    track_id: i64,
    value: &str,
) -> Result<bool, String> {
    let year: i32 = value
        .parse()
        .map_err(|_| format!("metadata refresh: invalid year '{value}'"))?;
    let updated =
        sqlx::query("UPDATE tracks SET release_year = ? WHERE id = ? AND release_year IS NULL")
            .bind(year)
            .bind(track_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("metadata refresh year fill failed: {e}"))?;
    Ok(updated.rows_affected() > 0)
}

#[cfg(test)]
#[path = "metadata_refresh_tests.rs"]
mod tests;
