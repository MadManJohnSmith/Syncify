use super::{
    get_or_refresh_spotify_token, load_service_credentials, load_service_credentials_for_account,
    set_favorite, QueueTrackRow,
};
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};
// Favorites Commands - submodule of crate::commands
// Supports Tidal, Qobuz, and Spotify with SQLite persistence and caching

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FavoriteTrackItem {
    pub id: i64,
    pub service_track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub cover_art_url: Option<String>,
    pub service: String,
    pub favorited_at: Option<String>,
    /// L-67: servicios donde es favorito (tabla `favorites`), en minúsculas.
    #[sqlx(skip)]
    #[serde(default)]
    pub favorite_services: Vec<String>,
    /// L-65: favorito que ningún servicio aceptó ("Local favorite").
    #[sqlx(skip)]
    #[serde(default)]
    pub local_only: bool,
    /// C-43: la pista es explícita.
    #[serde(default)]
    pub explicit: bool,
    /// L-85: duración en milisegundos para la fila de Favoritos.
    #[serde(default)]
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FavoriteAlbumItem {
    pub id: i64,
    pub service_album_id: String,
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub cover_art_url: Option<String>,
    pub service: String,
    pub total_tracks: Option<i32>,
    pub release_date: Option<String>,
    pub favorited_at: Option<String>,
    #[sqlx(skip)]
    #[serde(default)]
    pub favorite_services: Vec<String>,
    #[sqlx(skip)]
    #[serde(default)]
    pub local_only: bool,
    /// L-74: pistas del álbum que hay en la biblioteca (frente a `total_tracks`
    /// del lanzamiento).
    #[serde(default)]
    pub library_tracks: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FavoriteArtistItem {
    pub id: i64,
    pub service_artist_id: String,
    pub name: String,
    pub image_url: Option<String>,
    pub service: String,
    pub favorited_at: Option<String>,
    #[sqlx(skip)]
    #[serde(default)]
    pub favorite_services: Vec<String>,
    #[sqlx(skip)]
    #[serde(default)]
    pub local_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoritesSyncResult {
    pub service: String,
    pub item_type: String,
    pub total_found: i64,
    pub imported: i64,
    pub cached: i64,
    pub message: String,
    /// Favoritos que el servicio devolvió y no se pudieron guardar.
    #[serde(default)]
    pub failed: Vec<crate::sync::batch::FavoriteSaveFailure>,
}

/// Predicado «la pista favorita sigue viva» (L-66, L-69): no está plegada en
/// otra y su favorito no quedó solo en cuarentena (el servicio ya no lo
/// tiene). Un "Local favorite" se queda aunque el servicio lo haya quitado.
fn favorite_track_live_sql(alias: &str) -> String {
    let live = crate::services::sync_quarantine::live_membership_sql("lm_fl");
    format!(
        "({not_merged} AND (\
            EXISTS (SELECT 1 FROM favorite_local_overrides o_fl \
                    WHERE o_fl.entity_type = 'track' AND o_fl.entity_id = {alias}.id AND o_fl.is_favorite = 1) \
            OR NOT EXISTS (SELECT 1 FROM library_memberships lm_fq \
                           WHERE lm_fq.track_id = {alias}.id AND lm_fq.collection_type = 'favorite') \
            OR EXISTS (SELECT 1 FROM library_memberships lm_fl \
                       WHERE lm_fl.track_id = {alias}.id AND lm_fl.collection_type = 'favorite' AND {live})))",
        not_merged = crate::services::track_duplicates::not_merged_sql(alias),
    )
}

/// Servicio que la fila enseña: el primero donde es favorito y, si no, el
/// primero donde tiene id (C-21: ya no una fila cualquiera del GROUP BY).
const TRACK_SERVICE_SQL: &str = "COALESCE(
        (SELECT LOWER(s2.name) FROM favorites f2
           JOIN track_sources ts2 ON ts2.service_id = f2.service_id AND ts2.service_track_id = f2.service_item_id
           JOIN services s2 ON s2.id = f2.service_id
          WHERE ts2.track_id = t.id AND f2.item_type = 'track'
          ORDER BY s2.name LIMIT 1),
        (SELECT LOWER(s3.name) FROM track_sources ts3 JOIN services s3 ON s3.id = ts3.service_id
          WHERE ts3.track_id = t.id AND LOWER(s3.name) <> 'local'
          ORDER BY s3.name LIMIT 1),
        'local')";

fn specific_service(service: Option<&str>) -> Option<&str> {
    match service {
        None | Some("all") => None,
        Some(svc) if svc.eq_ignore_ascii_case("local") => None,
        Some(svc) => Some(svc),
    }
}

fn sql_placeholders(start_index: usize, count: usize) -> String {
    (start_index..start_index + count)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn favorites_tracks_service_where(service: Option<&str>) -> &'static str {
    match service {
        None | Some("all") => "",
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            "AND NOT EXISTS (SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
             WHERE ts.track_id = t.id AND LOWER(s.name) <> 'local')"
        }
        Some(_) => {
            "AND EXISTS (SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
             WHERE ts.track_id = t.id AND LOWER(s.name) = LOWER(?1))"
        }
    }
}

fn favorites_tracks_select_exprs(service: Option<&str>) -> (&'static str, &'static str) {
    match service {
        None | Some("all") => (
            "COALESCE((SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
                        WHERE ts.track_id = t.id AND LOWER(s.name) <> 'local' ORDER BY s.name LIMIT 1), \
                      CAST(t.id AS TEXT))",
            TRACK_SERVICE_SQL,
        ),
        Some(svc) if svc.eq_ignore_ascii_case("local") => ("CAST(t.id AS TEXT)", "'local'"),
        Some(_) => (
            "(SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
               WHERE ts.track_id = t.id AND LOWER(s.name) = LOWER(?1) LIMIT 1)",
            "LOWER(?1)",
        ),
    }
}

fn favorites_albums_service_where(service: Option<&str>, svc_param: &str) -> String {
    match service {
        None | Some("all") => String::new(),
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            "AND al.spotify_id IS NULL AND al.tidal_id IS NULL AND al.qobuz_id IS NULL \
             AND NOT EXISTS ( \
                 SELECT 1 FROM tracks t \
                 JOIN track_sources ts ON ts.track_id = t.id \
                 JOIN services s ON ts.service_id = s.id \
                 WHERE t.album_id = al.id AND LOWER(s.name) NOT IN ('local') \
             )"
            .to_string()
        }
        Some(_) => format!(
            "AND ( \
                 (LOWER({svc_param}) = 'spotify' AND al.spotify_id IS NOT NULL) \
                 OR (LOWER({svc_param}) = 'tidal' AND al.tidal_id IS NOT NULL) \
                 OR (LOWER({svc_param}) = 'qobuz' AND al.qobuz_id IS NOT NULL) \
                 OR EXISTS ( \
                     SELECT 1 FROM tracks t \
                     JOIN track_sources ts ON ts.track_id = t.id \
                     JOIN services s ON ts.service_id = s.id \
                     WHERE t.album_id = al.id AND LOWER(s.name) = LOWER({svc_param}) \
                 ) \
             )"
        ),
    }
}

fn favorites_artists_service_where(service: Option<&str>, svc_param: &str) -> String {
    match service {
        None | Some("all") => String::new(),
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            "AND a.spotify_id IS NULL AND a.tidal_id IS NULL AND a.qobuz_id IS NULL \
             AND NOT EXISTS ( \
                 SELECT 1 FROM track_artists ta \
                 JOIN track_sources ts ON ts.track_id = ta.track_id \
                 JOIN services s ON ts.service_id = s.id \
                 WHERE ta.artist_id = a.id AND LOWER(s.name) NOT IN ('local') \
             )"
            .to_string()
        }
        Some(_) => format!(
            "AND ( \
                 (LOWER({svc_param}) = 'spotify' AND a.spotify_id IS NOT NULL) \
                 OR (LOWER({svc_param}) = 'tidal' AND a.tidal_id IS NOT NULL) \
                 OR (LOWER({svc_param}) = 'qobuz' AND a.qobuz_id IS NOT NULL) \
                 OR EXISTS ( \
                     SELECT 1 FROM track_artists ta \
                     JOIN track_sources ts ON ts.track_id = ta.track_id \
                     JOIN services s ON ts.service_id = s.id \
                     WHERE ta.artist_id = a.id AND LOWER(s.name) = LOWER({svc_param}) \
                 ) \
                 OR EXISTS ( \
                     SELECT 1 FROM album_artists aa \
                     JOIN albums al ON al.id = aa.album_id \
                     JOIN tracks t ON t.album_id = al.id \
                     JOIN track_sources ts ON ts.track_id = t.id \
                     JOIN services s ON ts.service_id = s.id \
                     WHERE aa.artist_id = a.id AND LOWER(s.name) = LOWER({svc_param}) \
                 ) \
             )"
        ),
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct FavoriteTrackProjection {
    id: i64,
    title: String,
    artist: String,
    album: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct FavoriteAlbumProjection {
    id: i64,
    title: String,
    artist: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct FavoriteArtistProjection {
    id: i64,
    name: String,
}

async fn count_favorites_tracks(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
) -> Result<i64, String> {
    let live = favorite_track_live_sql("t");
    let service_filter = favorites_tracks_service_where(service);
    let sql = format!(
        "SELECT COUNT(*) FROM tracks t WHERE t.is_favorite = 1 AND {live} {service_filter}"
    );
    let mut query = sqlx::query_scalar::<_, i64>(&sql);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_one(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn count_favorites_albums(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    include_stubs: bool,
) -> Result<i64, String> {
    let include_stubs_int = if include_stubs { 1i64 } else { 0i64 };
    let service_filter = favorites_albums_service_where(service, "?2");
    let sql = format!(
        "SELECT COUNT(*) FROM albums al \
         WHERE al.is_favorite = 1 \
           AND (?1 = 1 OR al.is_stub = 0) \
           {service_filter}"
    );
    let mut query = sqlx::query_scalar::<_, i64>(&sql).bind(include_stubs_int);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_one(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn count_favorites_artists(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
) -> Result<i64, String> {
    let service_filter = favorites_artists_service_where(service, "?1");
    let sql = format!("SELECT COUNT(*) FROM artists a WHERE a.is_favorite = 1 {service_filter}");
    let mut query = sqlx::query_scalar::<_, i64>(&sql);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_one(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn load_favorites_track_projections(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    ordered: bool,
) -> Result<Vec<FavoriteTrackProjection>, String> {
    let live = favorite_track_live_sql("t");
    let service_filter = favorites_tracks_service_where(service);
    let order_clause = if ordered {
        "ORDER BY t.favorite_at DESC NULLS LAST, t.id DESC"
    } else {
        ""
    };
    let sql = format!(
        r#"
        SELECT
            t.id,
            t.title,
            COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1), 'Unknown Artist') as artist,
            al.title as album
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.is_favorite = 1
          AND {live}
          {service_filter}
        {order_clause}
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteTrackProjection>(&sql);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn load_favorites_album_projections(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    include_stubs: bool,
    ordered: bool,
) -> Result<Vec<FavoriteAlbumProjection>, String> {
    let include_stubs_int = if include_stubs { 1i64 } else { 0i64 };
    let service_filter = favorites_albums_service_where(service, "?2");
    let order_clause = if ordered {
        "ORDER BY al.favorite_at DESC NULLS LAST, al.id DESC"
    } else {
        ""
    };
    let sql = format!(
        r#"
        SELECT
            al.id,
            al.title,
            COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist') as artist
        FROM albums al
        WHERE al.is_favorite = 1
          AND (?1 = 1 OR al.is_stub = 0)
          {service_filter}
        {order_clause}
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteAlbumProjection>(&sql).bind(include_stubs_int);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn load_favorites_artist_projections(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    ordered: bool,
) -> Result<Vec<FavoriteArtistProjection>, String> {
    let service_filter = favorites_artists_service_where(service, "?1");
    let order_clause = if ordered {
        "ORDER BY a.favorite_at DESC NULLS LAST, a.id DESC"
    } else {
        ""
    };
    let sql = format!(
        r#"
        SELECT
            a.id,
            a.name
        FROM artists a
        WHERE a.is_favorite = 1
          {service_filter}
        {order_clause}
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteArtistProjection>(&sql);
    if let Some(svc) = specific_service(service) {
        query = query.bind(svc);
    }
    query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))
}

async fn hydrate_favorites_tracks_by_ids(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    page_ids: &[i64],
) -> Result<Vec<FavoriteTrackItem>, String> {
    if page_ids.is_empty() {
        return Ok(Vec::new());
    }
    let (service_id_expr, service_expr) = favorites_tracks_select_exprs(service);
    let specific = specific_service(service);
    let start_idx = if specific.is_some() { 2 } else { 1 };
    let placeholders = sql_placeholders(start_idx, page_ids.len());
    let sql = format!(
        r#"
        SELECT
            t.id,
            {service_id_expr} as service_track_id,
            t.title,
            COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1), 'Unknown Artist') as artist,
            al.title as album,
            t.isrc,
            al.cover_art_url,
            {service_expr} as service,
            t.favorite_at as favorited_at,
            COALESCE(t.explicit, 0) <> 0 as explicit,
            t.duration_ms
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.id IN ({placeholders})
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteTrackItem>(&sql);
    if let Some(svc) = specific {
        query = query.bind(svc);
    }
    for &id in page_ids {
        query = query.bind(id);
    }
    let mut items = query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    if !items.is_empty() {
        let mut origins = favorite_origins(db, "track", page_ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }

    let mut by_id: std::collections::HashMap<i64, FavoriteTrackItem> =
        items.into_iter().map(|item| (item.id, item)).collect();
    Ok(page_ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

async fn hydrate_favorites_albums_by_ids(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    page_ids: &[i64],
) -> Result<Vec<FavoriteAlbumItem>, String> {
    if page_ids.is_empty() {
        return Ok(Vec::new());
    }
    let (service_id_expr, service_expr) = match service {
        None | Some("all") => (
            "COALESCE(al.tidal_id, al.spotify_id, al.qobuz_id, CAST(al.id AS TEXT))",
            "COALESCE(
                CASE
                    WHEN al.tidal_id IS NOT NULL THEN 'tidal'
                    WHEN al.spotify_id IS NOT NULL THEN 'spotify'
                    WHEN al.qobuz_id IS NOT NULL THEN 'qobuz'
                    ELSE (
                        SELECT s.name FROM tracks t
                        JOIN track_sources ts ON ts.track_id = t.id
                        JOIN services s ON ts.service_id = s.id
                        WHERE t.album_id = al.id LIMIT 1
                    )
                END,
                'local'
            )",
        ),
        Some(svc) if svc.eq_ignore_ascii_case("local") => ("CAST(al.id AS TEXT)", "'local'"),
        Some(_) => (
            "CAST(COALESCE(
                CASE
                    WHEN LOWER(?1) = 'spotify' THEN al.spotify_id
                    WHEN LOWER(?1) = 'tidal' THEN al.tidal_id
                    WHEN LOWER(?1) = 'qobuz' THEN al.qobuz_id
                    ELSE NULL
                END,
                (
                    SELECT ts.service_track_id FROM tracks t
                    JOIN track_sources ts ON ts.track_id = t.id
                    JOIN services s ON ts.service_id = s.id
                    WHERE t.album_id = al.id AND LOWER(s.name) = LOWER(?1)
                    LIMIT 1
                ),
                CAST(al.id AS TEXT)
            ) AS TEXT)",
            "CAST(?1 AS TEXT)",
        ),
    };
    let specific = specific_service(service);
    let start_idx = if specific.is_some() { 2 } else { 1 };
    let placeholders = sql_placeholders(start_idx, page_ids.len());
    let sql = format!(
        r#"
        SELECT
            al.id,
            {service_id_expr} as service_album_id,
            al.title,
            COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist') as artist,
            al.upc,
            al.cover_art_url,
            {service_expr} as service,
            al.total_tracks,
            al.release_date,
            al.favorite_at as favorited_at,
            (SELECT COUNT(*) FROM tracks lt WHERE lt.album_id = al.id AND NOT EXISTS (SELECT 1 FROM track_merges tm WHERE tm.source_track_id = lt.id AND tm.status = 'applied')) as library_tracks
        FROM albums al
        WHERE al.id IN ({placeholders})
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteAlbumItem>(&sql);
    if let Some(svc) = specific {
        query = query.bind(svc);
    }
    for &id in page_ids {
        query = query.bind(id);
    }
    let mut items = query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    if !items.is_empty() {
        let mut origins = favorite_origins(db, "album", page_ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }

    let mut by_id: std::collections::HashMap<i64, FavoriteAlbumItem> =
        items.into_iter().map(|item| (item.id, item)).collect();
    Ok(page_ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

async fn hydrate_favorites_artists_by_ids(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<&str>,
    page_ids: &[i64],
) -> Result<Vec<FavoriteArtistItem>, String> {
    if page_ids.is_empty() {
        return Ok(Vec::new());
    }
    let (service_id_expr, service_expr) = match service {
        None | Some("all") => (
            "COALESCE(a.tidal_id, a.spotify_id, a.qobuz_id, CAST(a.id AS TEXT))",
            "COALESCE(
                CASE
                    WHEN a.tidal_id IS NOT NULL THEN 'tidal'
                    WHEN a.spotify_id IS NOT NULL THEN 'spotify'
                    WHEN a.qobuz_id IS NOT NULL THEN 'qobuz'
                    ELSE (
                        SELECT s.name FROM track_artists ta
                        JOIN track_sources ts ON ts.track_id = ta.track_id
                        JOIN services s ON ts.service_id = s.id
                        WHERE ta.artist_id = a.id LIMIT 1
                    )
                END,
                'local'
            )",
        ),
        Some(svc) if svc.eq_ignore_ascii_case("local") => ("CAST(a.id AS TEXT)", "'local'"),
        Some(_) => (
            "CAST(COALESCE(
                CASE
                    WHEN LOWER(?1) = 'spotify' THEN a.spotify_id
                    WHEN LOWER(?1) = 'tidal' THEN a.tidal_id
                    WHEN LOWER(?1) = 'qobuz' THEN a.qobuz_id
                    ELSE NULL
                END,
                CAST(a.id AS TEXT)
            ) AS TEXT)",
            "CAST(?1 AS TEXT)",
        ),
    };
    let specific = specific_service(service);
    let start_idx = if specific.is_some() { 2 } else { 1 };
    let placeholders = sql_placeholders(start_idx, page_ids.len());
    let sql = format!(
        r#"
        SELECT
            a.id,
            {service_id_expr} as service_artist_id,
            a.name,
            a.image_url as image_url,
            {service_expr} as service,
            a.favorite_at as favorited_at
        FROM artists a
        WHERE a.id IN ({placeholders})
        "#
    );
    let mut query = sqlx::query_as::<_, FavoriteArtistItem>(&sql);
    if let Some(svc) = specific {
        query = query.bind(svc);
    }
    for &id in page_ids {
        query = query.bind(id);
    }
    let mut items = query
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    if !items.is_empty() {
        let mut origins = favorite_origins(db, "artist", page_ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }

    let mut by_id: std::collections::HashMap<i64, FavoriteArtistItem> =
        items.into_iter().map(|item| (item.id, item)).collect();
    Ok(page_ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

pub async fn perform_get_favorites_tracks(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<FavoriteTrackItem>, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500);

    tracing::info!(
        "perform_get_favorites_tracks called: service={:?}, offset={}, limit={}",
        service,
        offset,
        limit
    );

    let live = favorite_track_live_sql("t");
    // L-68: "local" es no tener id en ningún servicio, no "tener una fuente local".
    let service_filter = favorites_tracks_service_where(service.as_deref());
    let (service_id_expr, service_expr) = favorites_tracks_select_exprs(service.as_deref());
    let sql = format!(
        r#"
        SELECT
            t.id,
            {service_id_expr} as service_track_id,
            t.title,
            COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1), 'Unknown Artist') as artist,
            al.title as album,
            t.isrc,
            al.cover_art_url,
            {service_expr} as service,
            t.favorite_at as favorited_at,
            COALESCE(t.explicit, 0) <> 0 as explicit,
            t.duration_ms
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.is_favorite = 1
          AND {live}
          {service_filter}
        ORDER BY t.favorite_at DESC NULLS LAST, t.id DESC
        LIMIT ?2 OFFSET ?3
        "#
    );
    let mut items = sqlx::query_as::<_, FavoriteTrackItem>(&sql)
        .bind(service.clone().unwrap_or_default())
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    if !items.is_empty() {
        let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        let mut origins = favorite_origins(db, "track", &ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }
    Ok(items)
}

const FAVORITE_ORIGINS_CHUNK_SIZE: usize = 500;

#[cfg(any(test, feature = "test-helpers"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavoriteOriginsCall {
    pub entity_type: String,
    pub ids: Vec<i64>,
}

#[cfg(any(test, feature = "test-helpers"))]
tokio::task_local! {
    static FAVORITE_ORIGINS_RECORDER: std::sync::Mutex<Vec<FavoriteOriginsCall>>;
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn record_favorite_origins_calls<F, T>(fut: F) -> (T, Vec<FavoriteOriginsCall>)
where
    F: std::future::Future<Output = T>,
{
    FAVORITE_ORIGINS_RECORDER
        .scope(std::sync::Mutex::new(Vec::new()), async move {
            let result = fut.await;
            let calls = FAVORITE_ORIGINS_RECORDER
                .with(|rec| rec.lock().expect("favorite origins recorder lock").clone());
            (result, calls)
        })
        .await
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn favorite_origins_for_test(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, (Vec<String>, bool)>, String> {
    favorite_origins(db, entity_type, ids).await
}

/// L-65/L-67: por id, servicios donde la entidad es favorita y si es un
/// favorito solo local.
pub(crate) async fn favorite_origins(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, (Vec<String>, bool)>, String> {
    #[cfg(any(test, feature = "test-helpers"))]
    let _ = FAVORITE_ORIGINS_RECORDER.try_with(|rec| {
        rec.lock()
            .expect("favorite origins recorder lock")
            .push(FavoriteOriginsCall {
                entity_type: entity_type.to_string(),
                ids: ids.to_vec(),
            });
    });

    let mut out: std::collections::HashMap<i64, (Vec<String>, bool)> =
        std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    if !matches!(entity_type, "track" | "album" | "artist") {
        return Err(format!("Unsupported favorite type: {}", entity_type));
    }

    let mut seen = std::collections::HashSet::with_capacity(ids.len());
    let unique_ids: Vec<i64> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();

    for chunk in unique_ids.chunks(FAVORITE_ORIGINS_CHUNK_SIZE) {
        let placeholders = sql_placeholders(1, chunk.len());
        let origin_sql = match entity_type {
            "track" => format!(
                "SELECT DISTINCT ts.track_id, LOWER(s.name) FROM favorites f
                   JOIN track_sources ts ON ts.service_id = f.service_id AND ts.service_track_id = f.service_item_id
                   JOIN services s ON s.id = f.service_id
                  WHERE f.item_type = 'track' AND ts.track_id IN ({placeholders})
                  ORDER BY 2"
            ),
            "album" | "artist" => {
                let table = if entity_type == "album" {
                    "albums"
                } else {
                    "artists"
                };
                let apple = if entity_type == "album" {
                    " OR (LOWER(s.name) = 'apple_music'
                           AND LOWER(TRIM(f.title)) = LOWER(TRIM(e.title))
                           AND EXISTS (SELECT 1 FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id
                                       WHERE aa.album_id = e.id AND LOWER(TRIM(ar.name)) = LOWER(TRIM(f.artist_name))))"
                } else {
                    ""
                };
                format!(
                    "SELECT DISTINCT e.id, LOWER(s.name) FROM {table} e
                       JOIN favorites f ON f.item_type = '{entity_type}'
                       JOIN services s ON s.id = f.service_id
                      WHERE e.id IN ({placeholders})
                        AND ((LOWER(s.name) = 'qobuz' AND f.service_item_id = e.qobuz_id)
                          OR (LOWER(s.name) = 'tidal' AND f.service_item_id = e.tidal_id)
                          OR (LOWER(s.name) = 'spotify' AND f.service_item_id = e.spotify_id){apple})
                      ORDER BY 2"
                )
            }
            _ => unreachable!("entity_type validated above"),
        };
        let mut origin_query = sqlx::query_as::<_, (i64, String)>(&origin_sql);
        for &id in chunk {
            origin_query = origin_query.bind(id);
        }
        let rows: Vec<(i64, String)> = origin_query
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;
        for (id, service) in rows {
            out.entry(id).or_default().0.push(service);
        }

        let override_placeholders = sql_placeholders(2, chunk.len());
        let override_sql = format!(
            "SELECT entity_id FROM favorite_local_overrides
              WHERE entity_type = ?1 AND is_favorite = 1 AND local_only = 1 AND entity_id IN ({override_placeholders})"
        );
        let mut override_query = sqlx::query_scalar::<_, i64>(&override_sql).bind(entity_type);
        for &id in chunk {
            override_query = override_query.bind(id);
        }
        let local: Vec<i64> = override_query
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;
        for id in local {
            out.entry(id).or_default().1 = true;
        }
    }
    Ok(out)
}

/// Búsqueda y orden de Favoritos sobre TODOS los favoritos, no solo la
/// página cargada (C-51, X-13, L-76).
#[derive(Debug, Clone, Default)]
pub struct FavoritesFilter {
    pub search: Option<String>,
    /// `title` | `artist`; cualquier otro valor: favorito más reciente primero.
    pub sort: Option<String>,
}

impl FavoritesFilter {
    fn needle(&self) -> String {
        fold_text(self.search.as_deref().unwrap_or_default().trim())
    }

    fn sort_key(&self) -> Option<&str> {
        self.sort
            .as_deref()
            .filter(|s| matches!(*s, "title" | "artist"))
    }

    fn is_plain(&self) -> bool {
        self.needle().is_empty() && self.sort_key().is_none()
    }
}

/// La misma regla que `foldText` en la interfaz: sin mayúsculas ni tildes.
fn fold_text(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

trait FavoriteRow {
    fn title(&self) -> &str;
    fn artist(&self) -> &str;
    fn album(&self) -> &str {
        ""
    }
}

impl FavoriteRow for FavoriteTrackItem {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
    fn album(&self) -> &str {
        self.album.as_deref().unwrap_or_default()
    }
}

impl FavoriteRow for FavoriteTrackProjection {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
    fn album(&self) -> &str {
        self.album.as_deref().unwrap_or_default()
    }
}

impl FavoriteRow for QueueTrackRow {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        self.artist_name.as_deref().unwrap_or_default()
    }
    fn album(&self) -> &str {
        self.album_name.as_deref().unwrap_or_default()
    }
}

impl FavoriteRow for FavoriteAlbumItem {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
}

impl FavoriteRow for FavoriteAlbumProjection {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
}

impl FavoriteRow for FavoriteArtistItem {
    fn title(&self) -> &str {
        &self.name
    }
    fn artist(&self) -> &str {
        &self.name
    }
}

impl FavoriteRow for FavoriteArtistProjection {
    fn title(&self) -> &str {
        &self.name
    }
    fn artist(&self) -> &str {
        &self.name
    }
}

fn matches_needle<T: FavoriteRow>(row: &T, needle: &str) -> bool {
    [row.title(), row.artist(), row.album()]
        .iter()
        .any(|field| fold_text(field).contains(needle))
}

fn count_matching_rows<T: FavoriteRow>(rows: &[T], needle: &str) -> i64 {
    rows.iter()
        .filter(|row| matches_needle(*row, needle))
        .count() as i64
}

fn narrow<T: FavoriteRow>(mut rows: Vec<T>, filter: &FavoritesFilter) -> Vec<T> {
    let needle = filter.needle();
    if !needle.is_empty() {
        rows.retain(|row| matches_needle(row, &needle));
    }
    match filter.sort_key() {
        Some("title") => rows.sort_by_cached_key(|row| fold_text(row.title())),
        Some("artist") => rows.sort_by_cached_key(|row| fold_text(row.artist())),
        _ => {}
    }
    rows
}

fn page_of<T>(rows: Vec<T>, offset: Option<i64>, limit: Option<i64>) -> Vec<T> {
    let offset = offset.unwrap_or(0).max(0) as usize;
    let limit = limit.unwrap_or(100).clamp(0, 500) as usize;
    rows.into_iter().skip(offset).take(limit).collect()
}

pub async fn perform_search_favorites_tracks(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    filter: &FavoritesFilter,
) -> Result<Vec<FavoriteTrackItem>, String> {
    if filter.is_plain() {
        return perform_get_favorites_tracks(db, service, offset, limit).await;
    }
    let projections = load_favorites_track_projections(db, service.as_deref(), true).await?;
    let page_ids: Vec<i64> = page_of(narrow(projections, filter), offset, limit)
        .into_iter()
        .map(|row| row.id)
        .collect();
    hydrate_favorites_tracks_by_ids(db, service.as_deref(), &page_ids).await
}

pub async fn perform_search_favorites_albums(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    include_stubs: bool,
    filter: &FavoritesFilter,
) -> Result<Vec<FavoriteAlbumItem>, String> {
    if filter.is_plain() {
        return perform_get_favorites_albums_with_options(
            db,
            service,
            offset,
            limit,
            include_stubs,
        )
        .await;
    }
    let projections =
        load_favorites_album_projections(db, service.as_deref(), include_stubs, true).await?;
    let page_ids: Vec<i64> = page_of(narrow(projections, filter), offset, limit)
        .into_iter()
        .map(|row| row.id)
        .collect();
    hydrate_favorites_albums_by_ids(db, service.as_deref(), &page_ids).await
}

pub async fn perform_search_favorites_artists(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    filter: &FavoritesFilter,
) -> Result<Vec<FavoriteArtistItem>, String> {
    if filter.is_plain() {
        return perform_get_favorites_artists(db, service, offset, limit).await;
    }
    let projections = load_favorites_artist_projections(db, service.as_deref(), true).await?;
    let page_ids: Vec<i64> = page_of(narrow(projections, filter), offset, limit)
        .into_iter()
        .map(|row| row.id)
        .collect();
    hydrate_favorites_artists_by_ids(db, service.as_deref(), &page_ids).await
}

/// Totales exactos de cada pestaña con el mismo filtro que sus listas (C-21).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoritesCounts {
    pub tracks: i64,
    pub albums: i64,
    pub artists: i64,
}

pub async fn perform_get_favorites_counts(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    search: Option<String>,
    include_stubs: bool,
) -> Result<FavoritesCounts, String> {
    let filter = FavoritesFilter { search, sort: None };
    let needle = filter.needle();
    if needle.is_empty() {
        let (tracks, albums, artists) = tokio::try_join!(
            count_favorites_tracks(db, service.as_deref()),
            count_favorites_albums(db, service.as_deref(), include_stubs),
            count_favorites_artists(db, service.as_deref()),
        )?;
        return Ok(FavoritesCounts {
            tracks,
            albums,
            artists,
        });
    }

    let (tracks, albums, artists) = tokio::try_join!(
        load_favorites_track_projections(db, service.as_deref(), false),
        load_favorites_album_projections(db, service.as_deref(), include_stubs, false),
        load_favorites_artist_projections(db, service.as_deref(), false),
    )?;
    Ok(FavoritesCounts {
        tracks: count_matching_rows(&tracks, &needle),
        albums: count_matching_rows(&albums, &needle),
        artists: count_matching_rows(&artists, &needle),
    })
}

#[tauri::command]
pub async fn get_favorites_counts(
    state: State<'_, AppState>,
    service: Option<String>,
    search: Option<String>,
    include_stubs: Option<bool>,
) -> Result<FavoritesCounts, String> {
    perform_get_favorites_counts(&state.db, service, search, include_stubs.unwrap_or(false)).await
}

/// Fetch favorite tracks with multi-service support and pagination
#[tauri::command]
pub async fn get_favorites_tracks(
    state: State<'_, AppState>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    search: Option<String>,
    sort: Option<String>,
) -> Result<Vec<FavoriteTrackItem>, String> {
    let filter = FavoritesFilter { search, sort };
    perform_search_favorites_tracks(&state.db, service, offset, limit, &filter).await
}

/// Lightweight full-collection favorite tracks query for Play All / Shuffle.
/// Preserves `favorite_track_live_sql`, service filtering, search, and sort
/// without pagination caps or per-page `favorite_origins` follow-ups.
pub async fn perform_get_favorite_queue_tracks(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    filter: &FavoritesFilter,
) -> Result<Vec<QueueTrackRow>, String> {
    let live = favorite_track_live_sql("t");
    let service_filter = match service.as_deref() {
        None | Some("all") => String::new(),
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            "AND NOT EXISTS (SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
             WHERE ts.track_id = t.id AND LOWER(s.name) <> 'local')"
                .to_string()
        }
        Some(_) => {
            "AND EXISTS (SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
             WHERE ts.track_id = t.id AND LOWER(s.name) = LOWER(?1))"
                .to_string()
        }
    };

    let sql = format!(
        r#"
        SELECT
            t.id,
            t.title,
            t.display_title,
            COALESCE(
                (SELECT a.name FROM track_artists ta
                 JOIN artists a ON a.id = ta.artist_id
                 WHERE ta.track_id = t.id AND ta.role = 'primary'
                 LIMIT 1),
                'Unknown Artist'
            ) as artist_name,
            (SELECT a.id FROM track_artists ta
             JOIN artists a ON a.id = ta.artist_id
             WHERE ta.track_id = t.id AND ta.role = 'primary'
             LIMIT 1) as artist_id,
            al.title as album_name,
            al.id as album_id,
            al.cover_art_url as cover_art_url,
            t.duration_ms,
            COALESCE(
                (SELECT d.file_format FROM downloads d
                 WHERE d.track_id = t.id AND d.missing_since IS NULL
                 LIMIT 1),
                (SELECT ts.format FROM track_sources ts
                 WHERE ts.track_id = t.id
                 LIMIT 1)
            ) as quality,
            t.explicit
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.is_favorite = 1
          AND {live}
          {service_filter}
        ORDER BY t.favorite_at DESC NULLS LAST, t.id DESC
        "#
    );

    let rows = sqlx::query_as::<_, QueueTrackRow>(&sql)
        .bind(service.unwrap_or_default())
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    if filter.is_plain() {
        Ok(rows)
    } else {
        Ok(narrow(rows, filter))
    }
}

/// Fetch all matching favorite tracks as lightweight queue rows in one call.
#[tauri::command]
pub async fn get_favorite_queue_tracks(
    state: State<'_, AppState>,
    service: Option<String>,
    search: Option<String>,
    sort: Option<String>,
) -> Result<Vec<QueueTrackRow>, String> {
    let filter = FavoritesFilter { search, sort };
    perform_get_favorite_queue_tracks(&state.db, service, &filter).await
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn perform_get_favorites_albums(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<FavoriteAlbumItem>, String> {
    perform_get_favorites_albums_with_options(db, service, offset, limit, false).await
}

pub async fn perform_get_favorites_albums_with_options(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    include_stubs: bool,
) -> Result<Vec<FavoriteAlbumItem>, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500);
    let include_stubs_int = if include_stubs { 1i64 } else { 0i64 };

    tracing::info!(
        "perform_get_favorites_albums called: service={:?}, offset={}, limit={}, include_stubs={}",
        service,
        offset,
        limit,
        include_stubs
    );

    let items = match service.as_deref() {
        None | Some("all") => {
            sqlx::query_as::<_, FavoriteAlbumItem>(
                r#"
                SELECT
                    al.id,
                    COALESCE(al.tidal_id, al.spotify_id, al.qobuz_id, CAST(al.id AS TEXT)) as service_album_id,
                    al.title,
                    COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist') as artist,
                    al.upc,
                    al.cover_art_url,
                    COALESCE(
                        CASE
                            WHEN al.tidal_id IS NOT NULL THEN 'tidal'
                            WHEN al.spotify_id IS NOT NULL THEN 'spotify'
                            WHEN al.qobuz_id IS NOT NULL THEN 'qobuz'
                            ELSE (
                                SELECT s.name FROM tracks t
                                JOIN track_sources ts ON ts.track_id = t.id
                                JOIN services s ON ts.service_id = s.id
                                WHERE t.album_id = al.id LIMIT 1
                            )
                        END,
                        'local'
                    ) as service,
                    al.total_tracks,
                    al.release_date,
                    al.favorite_at as favorited_at,
                    (SELECT COUNT(*) FROM tracks lt WHERE lt.album_id = al.id AND NOT EXISTS (SELECT 1 FROM track_merges tm WHERE tm.source_track_id = lt.id AND tm.status = 'applied')) as library_tracks
                FROM albums al
                WHERE al.is_favorite = 1
                  AND (?1 = 1 OR al.is_stub = 0)
                ORDER BY al.favorite_at DESC NULLS LAST, al.id DESC
                LIMIT ?2 OFFSET ?3
                "#
            )
            .bind(include_stubs_int)
            .bind(limit)
            .bind(offset)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            sqlx::query_as::<_, FavoriteAlbumItem>(
                r#"
                SELECT
                    al.id,
                    CAST(al.id AS TEXT) as service_album_id,
                    al.title,
                    COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist') as artist,
                    al.upc,
                    al.cover_art_url,
                    'local' as service,
                    al.total_tracks,
                    al.release_date,
                    al.favorite_at as favorited_at,
                    (SELECT COUNT(*) FROM tracks lt WHERE lt.album_id = al.id AND NOT EXISTS (SELECT 1 FROM track_merges tm WHERE tm.source_track_id = lt.id AND tm.status = 'applied')) as library_tracks
                FROM albums al
                WHERE al.is_favorite = 1
                  AND (?1 = 1 OR al.is_stub = 0)
                  AND al.spotify_id IS NULL AND al.tidal_id IS NULL AND al.qobuz_id IS NULL
                  AND NOT EXISTS (
                        SELECT 1 FROM tracks t
                        JOIN track_sources ts ON ts.track_id = t.id
                        JOIN services s ON ts.service_id = s.id
                        WHERE t.album_id = al.id AND LOWER(s.name) NOT IN ('local')
                  )
                ORDER BY al.favorite_at DESC NULLS LAST, al.id DESC
                LIMIT ?2 OFFSET ?3
                "#
            )
            .bind(include_stubs_int)
            .bind(limit)
            .bind(offset)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
        Some(svc) => {
            sqlx::query_as::<_, FavoriteAlbumItem>(
                r#"
                SELECT
                    al.id,
                    CAST(COALESCE(
                        CASE
                            WHEN LOWER(?1) = 'spotify' THEN al.spotify_id
                            WHEN LOWER(?1) = 'tidal' THEN al.tidal_id
                            WHEN LOWER(?1) = 'qobuz' THEN al.qobuz_id
                            ELSE NULL
                        END,
                        (
                            SELECT ts.service_track_id FROM tracks t
                            JOIN track_sources ts ON ts.track_id = t.id
                            JOIN services s ON ts.service_id = s.id
                            WHERE t.album_id = al.id AND LOWER(s.name) = LOWER(?1)
                            LIMIT 1
                        ),
                        CAST(al.id AS TEXT)
                    ) AS TEXT) as service_album_id,
                    al.title,
                    COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist') as artist,
                    al.upc,
                    al.cover_art_url,
                    CAST(?1 AS TEXT) as service,
                    al.total_tracks,
                    al.release_date,
                    al.favorite_at as favorited_at,
                    (SELECT COUNT(*) FROM tracks lt WHERE lt.album_id = al.id AND NOT EXISTS (SELECT 1 FROM track_merges tm WHERE tm.source_track_id = lt.id AND tm.status = 'applied')) as library_tracks
                FROM albums al
                WHERE al.is_favorite = 1
                  AND (?4 = 1 OR al.is_stub = 0)
                  AND (
                    (LOWER(?1) = 'spotify' AND al.spotify_id IS NOT NULL)
                    OR (LOWER(?1) = 'tidal' AND al.tidal_id IS NOT NULL)
                    OR (LOWER(?1) = 'qobuz' AND al.qobuz_id IS NOT NULL)
                    OR EXISTS (
                        SELECT 1 FROM tracks t
                        JOIN track_sources ts ON ts.track_id = t.id
                        JOIN services s ON ts.service_id = s.id
                        WHERE t.album_id = al.id AND LOWER(s.name) = LOWER(?1)
                    )
                  )
                ORDER BY al.favorite_at DESC NULLS LAST, al.id DESC
                LIMIT ?2 OFFSET ?3
                "#
            )
            .bind(svc)
            .bind(limit)
            .bind(offset)
            .bind(include_stubs_int)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
    };

    let mut items = items;
    if !items.is_empty() {
        let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        let mut origins = favorite_origins(db, "album", &ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }
    Ok(items)
}

/// Fetch favorite albums with multi-service support and pagination
#[tauri::command]
pub async fn get_favorites_albums(
    state: State<'_, AppState>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    include_stubs: Option<bool>,
    search: Option<String>,
) -> Result<Vec<FavoriteAlbumItem>, String> {
    let filter = FavoritesFilter { search, sort: None };
    perform_search_favorites_albums(
        &state.db,
        service,
        offset,
        limit,
        include_stubs.unwrap_or(false),
        &filter,
    )
    .await
}

pub async fn perform_get_favorites_artists(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<FavoriteArtistItem>, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(100).min(500);

    tracing::info!(
        "perform_get_favorites_artists called: service={:?}, offset={}, limit={}",
        service,
        offset,
        limit
    );

    let items = match service.as_deref() {
        None | Some("all") => {
            sqlx::query_as::<_, FavoriteArtistItem>(
                r#"
                SELECT
                    a.id,
                    COALESCE(a.tidal_id, a.spotify_id, a.qobuz_id, CAST(a.id AS TEXT)) as service_artist_id,
                    a.name,
                    a.image_url as image_url,
                    COALESCE(
                        CASE
                            WHEN a.tidal_id IS NOT NULL THEN 'tidal'
                            WHEN a.spotify_id IS NOT NULL THEN 'spotify'
                            WHEN a.qobuz_id IS NOT NULL THEN 'qobuz'
                            ELSE (
                                SELECT s.name FROM track_artists ta
                                JOIN track_sources ts ON ts.track_id = ta.track_id
                                JOIN services s ON ts.service_id = s.id
                                WHERE ta.artist_id = a.id LIMIT 1
                            )
                        END,
                        'local'
                    ) as service,
                    a.favorite_at as favorited_at
                FROM artists a
                WHERE a.is_favorite = 1
                ORDER BY a.favorite_at DESC NULLS LAST, a.id DESC
                LIMIT ? OFFSET ?
                "#
            )
            .bind(limit)
            .bind(offset)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
        Some(svc) if svc.eq_ignore_ascii_case("local") => {
            sqlx::query_as::<_, FavoriteArtistItem>(
                r#"
                SELECT
                    a.id,
                    CAST(a.id AS TEXT) as service_artist_id,
                    a.name,
                    a.image_url as image_url,
                    'local' as service,
                    a.favorite_at as favorited_at
                FROM artists a
                WHERE a.is_favorite = 1
                  AND a.spotify_id IS NULL AND a.tidal_id IS NULL AND a.qobuz_id IS NULL
                  AND NOT EXISTS (
                        SELECT 1 FROM track_artists ta
                        JOIN track_sources ts ON ts.track_id = ta.track_id
                        JOIN services s ON ts.service_id = s.id
                        WHERE ta.artist_id = a.id AND LOWER(s.name) NOT IN ('local')
                  )
                ORDER BY a.favorite_at DESC NULLS LAST, a.id DESC
                LIMIT ? OFFSET ?
                "#
            )
            .bind(limit)
            .bind(offset)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
        Some(svc) => {
            sqlx::query_as::<_, FavoriteArtistItem>(
                r#"
                SELECT
                    a.id,
                    CAST(COALESCE(
                        CASE
                            WHEN LOWER(?1) = 'spotify' THEN a.spotify_id
                            WHEN LOWER(?1) = 'tidal' THEN a.tidal_id
                            WHEN LOWER(?1) = 'qobuz' THEN a.qobuz_id
                            ELSE NULL
                        END,
                        CAST(a.id AS TEXT)
                    ) AS TEXT) as service_artist_id,
                    a.name,
                    a.image_url as image_url,
                    CAST(?1 AS TEXT) as service,
                    a.favorite_at as favorited_at
                FROM artists a
                WHERE a.is_favorite = 1
                  AND (
                    (LOWER(?1) = 'spotify' AND a.spotify_id IS NOT NULL)
                    OR (LOWER(?1) = 'tidal' AND a.tidal_id IS NOT NULL)
                    OR (LOWER(?1) = 'qobuz' AND a.qobuz_id IS NOT NULL)
                    OR EXISTS (
                        SELECT 1 FROM track_artists ta
                        JOIN track_sources ts ON ts.track_id = ta.track_id
                        JOIN services s ON ts.service_id = s.id
                        WHERE ta.artist_id = a.id AND LOWER(s.name) = LOWER(?1)
                    )
                    OR EXISTS (
                        SELECT 1 FROM album_artists aa
                        JOIN albums al ON al.id = aa.album_id
                        JOIN tracks t ON t.album_id = al.id
                        JOIN track_sources ts ON ts.track_id = t.id
                        JOIN services s ON ts.service_id = s.id
                        WHERE aa.artist_id = a.id AND LOWER(s.name) = LOWER(?1)
                    )
                  )
                ORDER BY a.favorite_at DESC NULLS LAST, a.id DESC
                LIMIT ?2 OFFSET ?3
                "#
            )
            .bind(svc)
            .bind(limit)
            .bind(offset)
            .fetch_all(db)
            .await
            .map_err(|e| format!("DB error: {}", e))?
        }
    };

    let mut items = items;
    if !items.is_empty() {
        let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        let mut origins = favorite_origins(db, "artist", &ids).await?;
        for item in &mut items {
            let (services, local_only) = origins.remove(&item.id).unwrap_or_default();
            item.favorite_services = services;
            item.local_only = local_only;
        }
    }
    Ok(items)
}

/// Fetch favorite artists with multi-service support and pagination
#[tauri::command]
pub async fn get_favorites_artists(
    state: State<'_, AppState>,
    service: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    search: Option<String>,
) -> Result<Vec<FavoriteArtistItem>, String> {
    let filter = FavoritesFilter { search, sort: None };
    perform_search_favorites_artists(&state.db, service, offset, limit, &filter).await
}

/// Invierte el favorito de un álbum. Desde L-65 pasa por [`set_favorite`]:
/// fija el estado contrario al guardado y lo lleva a los servicios.
#[tauri::command]
pub async fn toggle_album_favorite(
    state: State<'_, AppState>,
    album_id: i64,
) -> Result<bool, String> {
    toggle_entity_favorite(state, "album", album_id).await
}

/// Invierte el favorito de un artista (ver [`toggle_album_favorite`]).
#[tauri::command]
pub async fn toggle_artist_favorite(
    state: State<'_, AppState>,
    artist_id: i64,
) -> Result<bool, String> {
    toggle_entity_favorite(state, "artist", artist_id).await
}

pub(crate) async fn toggle_entity_favorite(
    state: State<'_, AppState>,
    entity_type: &str,
    entity_id: i64,
) -> Result<bool, String> {
    if entity_id <= 0 {
        return Err(format!("Invalid {}_id: {}", entity_type, entity_id));
    }
    let table = match entity_type {
        "track" => "tracks",
        "album" => "albums",
        _ => "artists",
    };
    let current: Option<i64> =
        sqlx::query_scalar(&format!("SELECT is_favorite FROM {} WHERE id = ?", table))
            .bind(entity_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| format!("Failed to read favorite: {}", e))?;
    let current = current.ok_or_else(|| format!("{} {} not found", entity_type, entity_id))?;
    set_favorite(state, entity_type.to_string(), entity_id, current == 0)
        .await
        .map(|r| r.is_favorite)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushFavoriteResponse {
    pub service: String,
    pub item_type: String,
    pub service_item_id: String,
    pub is_favorite: bool,
    pub status: String,
    pub message: String,
}

/// Push a favorite modification (add or remove) to a streaming service (Tidal,
/// Qobuz, Spotify, Deezer, SoundCloud, Apple Music)
#[tauri::command]
pub async fn push_favorite_to_service(
    state: State<'_, AppState>,
    service: String,
    item_type: String,
    service_item_id: String,
    is_favorite: bool,
) -> Result<PushFavoriteResponse, String> {
    perform_push_favorite_to_service(
        &state.db,
        &service,
        &item_type,
        &service_item_id,
        is_favorite,
    )
    .await
}

/// Provider half of [`push_favorite_to_service`]: propagate the change to the
/// remote service, then mirror it into the local `favorites` table.
///
/// Split from the command so each per-service arm is reachable without a Tauri
/// `State`; `db` is all the state these arms need.
pub async fn perform_push_favorite_to_service(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: &str,
    item_type: &str,
    service_item_id: &str,
    is_favorite: bool,
) -> Result<PushFavoriteResponse, String> {
    perform_push_favorite_to_account(db, service, item_type, service_item_id, is_favorite, None)
        .await
}

/// [`perform_push_favorite_to_service`] sobre una cuenta concreta (`None`: la
/// activa).
pub(crate) async fn perform_push_favorite_to_account(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: &str,
    item_type: &str,
    service_item_id: &str,
    is_favorite: bool,
    account: Option<i64>,
) -> Result<PushFavoriteResponse, String> {
    let service_lower = service.to_lowercase();
    let item_type_lower = item_type.to_lowercase();
    let service_item_id = service_item_id.to_string();

    tracing::info!(
        "push_favorite_to_service: service={}, type={}, id={}, is_fav={}",
        service_lower,
        item_type_lower,
        service_item_id,
        is_favorite
    );

    let (account_id, creds) = match account {
        Some(id) => load_service_credentials_for_account(db, &service_lower, id).await?,
        None => load_service_credentials(db, &service_lower).await?,
    };
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(&service_lower)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Service {} not registered: {}", service_lower, e))?;

    match service_lower.as_str() {
        "tidal" => {
            let access_token = creds["access_token"]
                .as_str()
                .ok_or("Missing access token for Tidal")?;
            let user_id = creds["user_id"]
                .as_str()
                .or_else(|| creds["user"]["userId"].as_str())
                .unwrap_or("0");
            let country = creds["country_code"]
                .as_str()
                .or_else(|| creds["user"]["countryCode"].as_str())
                .unwrap_or("US");

            let client = crate::services::TidalClient::new(access_token.to_string())
                .with_user(user_id.to_string(), country.to_string());

            let id_num = service_item_id
                .parse::<i64>()
                .map_err(|_| format!("Invalid Tidal ID format: {}", service_item_id))?;

            match item_type_lower.as_str() {
                "track" => {
                    if is_favorite {
                        client.add_favorite_track(id_num).await?;
                    } else {
                        client.remove_favorite_track(id_num).await?;
                    }
                }
                "album" => {
                    if is_favorite {
                        client.add_favorite_album(id_num).await?;
                    } else {
                        client.remove_favorite_album(id_num).await?;
                    }
                }
                "artist" => {
                    if is_favorite {
                        client.add_favorite_artist(id_num).await?;
                    } else {
                        client.remove_favorite_artist(id_num).await?;
                    }
                }
                _ => return Err(format!("Unsupported item_type: {}", item_type)),
            }
        }
        "qobuz" => {
            let app_id = std::env::var("QOBUZ_APP_ID")
                .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
            let app_secret = std::env::var("QOBUZ_APP_SECRET")
                .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
            let user_auth_token = creds["user_auth_token"]
                .as_str()
                .or_else(|| creds["auth_token"].as_str())
                .or_else(|| creds["access_token"].as_str())
                .ok_or("Missing user auth token for Qobuz")?;

            let client = crate::services::QobuzClient::new_with_token(
                app_id,
                app_secret,
                user_auth_token.to_string(),
            );

            match item_type_lower.as_str() {
                "track" => {
                    let id_num = service_item_id
                        .parse::<i64>()
                        .map_err(|_| format!("Invalid Qobuz track ID: {}", service_item_id))?;
                    if is_favorite {
                        client.add_favorite_track(id_num).await?;
                    } else {
                        client.remove_favorite_track(id_num).await?;
                    }
                }
                "album" => {
                    if is_favorite {
                        client.add_favorite_album(&service_item_id).await?;
                    } else {
                        client.remove_favorite_album(&service_item_id).await?;
                    }
                }
                "artist" => {
                    let id_num = service_item_id
                        .parse::<i64>()
                        .map_err(|_| format!("Invalid Qobuz artist ID: {}", service_item_id))?;
                    if is_favorite {
                        client.add_favorite_artist(id_num).await?;
                    } else {
                        client.remove_favorite_artist(id_num).await?;
                    }
                }
                _ => return Err(format!("Unsupported item_type: {}", item_type)),
            }
        }
        "spotify" => {
            if item_type_lower == "artist" && !crate::services::spotify::spotify_can_follow(&creds)
            {
                return Err(SPOTIFY_FOLLOW_SCOPE_MISSING.to_string());
            }
            let access_token = get_or_refresh_spotify_token(db, account_id, &creds).await?;
            let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());
            let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
            let client =
                crate::services::SpotifyClient::new(access_token, refresh_token, expires_at);

            match item_type_lower.as_str() {
                "track" => {
                    if is_favorite {
                        client.save_track(&service_item_id).await?;
                    } else {
                        client.remove_saved_track(&service_item_id).await?;
                    }
                }
                "album" => {
                    if is_favorite {
                        client.save_album(&service_item_id).await?;
                    } else {
                        client.remove_saved_album(&service_item_id).await?;
                    }
                }
                "artist" => {
                    if is_favorite {
                        client.follow_artist(&service_item_id).await?;
                    } else {
                        client.unfollow_artist(&service_item_id).await?;
                    }
                }
                _ => return Err(format!("Unsupported item_type: {}", item_type)),
            }
        }
        "deezer" => {
            // Reject what Deezer cannot express before opening a session.
            if item_type_lower != "track" {
                return Err(format!(
                    "Deezer only propagates track favorites (got '{}')",
                    item_type_lower
                ));
            }

            let arl = creds["arl"]
                .as_str()
                .or_else(|| creds["access_token"].as_str())
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .ok_or("Missing Deezer ARL in stored credentials")?;

            let mut client = crate::services::DeezerClient::new(arl.to_string());
            // The gw-light write endpoints need the api_token that `init()`
            // negotiates; without it there is nothing to send.
            client.init().await.map_err(|e| {
                format!(
                    "RequiresAuth: Deezer session could not be initialised: {}",
                    e
                )
            })?;

            if is_favorite {
                client.add_to_favorites(&service_item_id).await?;
            } else {
                client.remove_from_favorites(&service_item_id).await?;
            }
        }
        "soundcloud" => {
            let oauth_token = creds["oauth_token"]
                .as_str()
                .or_else(|| creds["access_token"].as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing SoundCloud OAuth token in stored credentials")?;
            let user_id = creds["user_id"]
                .as_i64()
                .or_else(|| creds["user"]["id"].as_i64())
                .ok_or("Missing SoundCloud user_id in stored credentials")?;

            let client = crate::services::SoundCloudClient::new(oauth_token.to_string())
                .with_user_id(user_id);

            match item_type_lower.as_str() {
                "track" => {
                    if is_favorite {
                        client.add_to_favorites(&service_item_id).await?;
                    } else {
                        client.remove_from_favorites(&service_item_id).await?;
                    }
                }
                other => {
                    return Err(format!(
                        "SoundCloud only exposes track likes (got '{}')",
                        other
                    ))
                }
            }
        }
        "apple_music" => {
            let developer_token = creds["developer_token"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing Apple Music developer_token in stored credentials")?;
            let music_user_token = creds["music_user_token"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing Apple Music music_user_token in stored credentials")?;

            let client = crate::services::AppleMusicClient::from_credentials(
                developer_token.to_string(),
                music_user_token.to_string(),
                &creds,
            );

            match item_type_lower.as_str() {
                "track" => {
                    if is_favorite {
                        client.add_to_favorites(&service_item_id).await?;
                    } else {
                        client.remove_from_favorites(&service_item_id).await?;
                    }
                }
                "album" => {
                    if is_favorite {
                        client.add_album_to_library(&service_item_id).await?;
                    } else {
                        client.remove_album_from_library(&service_item_id).await?;
                    }
                }
                other => {
                    return Err(format!(
                        "Apple Music library holds no artist favorites (got '{}')",
                        other
                    ))
                }
            }
        }
        _ => return Err(format!("Unsupported service for push: {}", service)),
    }

    perform_push_favorite_sync(
        db,
        account_id,
        service_id,
        &service_lower,
        &item_type_lower,
        &service_item_id,
        is_favorite,
    )
    .await?;

    Ok(PushFavoriteResponse {
        service: service_lower,
        item_type: item_type_lower,
        service_item_id,
        is_favorite,
        status: "success".to_string(),
        message: format!("Successfully propagated favorite state to {}", service),
    })
}

const SPOTIFY_FOLLOW_SCOPE_MISSING: &str =
    "RequiresAuth: Spotify has not allowed following artists. Reconnect Spotify in Accounts (missing permission user-follow-modify).";

pub async fn perform_push_favorite_sync(
    db: &sqlx::Pool<sqlx::Sqlite>,
    account_id: i64,
    service_id: i64,
    service_name: &str,
    item_type: &str,
    service_item_id: &str,
    is_favorite: bool,
) -> Result<(), String> {
    let service_lower = service_name.to_lowercase();
    let item_type_lower = item_type.to_lowercase();

    // Atomic SQLite synchronization
    if is_favorite {
        let _ = sqlx::query(
            r#"
            INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at)
            VALUES (?, ?, ?, ?, 'Favorite Item', datetime('now'))
            ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
                favorited_at = datetime('now')
            "#
        )
        .bind(account_id)
        .bind(service_id)
        .bind(&item_type_lower)
        .bind(service_item_id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to insert into favorites: {}", e))?;
    } else {
        let _ = sqlx::query(
            "DELETE FROM favorites WHERE account_id = ? AND item_type = ? AND service_item_id = ?",
        )
        .bind(account_id)
        .bind(&item_type_lower)
        .bind(service_item_id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to delete from favorites: {}", e))?;
    }

    match item_type_lower.as_str() {
        "track" => {
            let track_id_opt: Option<i64> = sqlx::query_scalar(
                "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ?",
            )
            .bind(service_id)
            .bind(service_item_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to resolve the favorite track: {}", e))?;

            if let Some(track_id) = track_id_opt {
                if is_favorite {
                    let _ = sqlx::query("UPDATE tracks SET is_favorite = 1, favorite_at = datetime('now') WHERE id = ?")
                        .bind(track_id)
                        .execute(db)
                        .await
                        .map_err(|e| format!("Failed to update track favorite: {}", e))?;

                    let _ = sqlx::query(
                        r#"
                        INSERT INTO library_entries (account_id, track_id, added_at, is_liked)
                        VALUES (?, ?, datetime('now'), 1)
                        ON CONFLICT(account_id, track_id) DO UPDATE SET is_liked = 1
                        "#,
                    )
                    .bind(account_id)
                    .bind(track_id)
                    .execute(db)
                    .await
                    .map_err(|e| format!("Failed to update library_entries: {}", e))?;

                    let _ = crate::db::write_or_log("perform_push_favorite_sync", sqlx::query(
                        "INSERT OR IGNORE INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)"
                    )
                    .bind(track_id)
                    .bind(service_id)
                    .bind(service_item_id)
                    .execute(db)).await;
                } else {
                    let _ = sqlx::query("UPDATE library_entries SET is_liked = 0 WHERE account_id = ? AND track_id = ?")
                        .bind(account_id)
                        .bind(track_id)
                        .execute(db)
                        .await
                        .map_err(|e| format!("Failed to update library_entries: {}", e))?;

                    let remaining_likes: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM library_entries WHERE track_id = ? AND is_liked = 1",
                    )
                    .bind(track_id)
                    .fetch_one(db)
                    .await
                    .map_err(|e| format!("Failed to count remaining likes: {}", e))?;

                    let remaining_favs: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM favorites f JOIN track_sources ts ON ts.service_id = f.service_id AND ts.service_track_id = f.service_item_id WHERE ts.track_id = ? AND f.item_type = 'track'"
                    )
                    .bind(track_id)
                    .fetch_one(db)
                    .await
                    .map_err(|e| format!("Failed to count remaining favorites: {}", e))?;

                    if remaining_likes == 0 && remaining_favs == 0 {
                        let _ = sqlx::query(
                            "UPDATE tracks SET is_favorite = 0, favorite_at = NULL WHERE id = ?",
                        )
                        .bind(track_id)
                        .execute(db)
                        .await
                        .map_err(|e| format!("Failed to clear track favorite: {}", e))?;
                    }
                }
            }
        }
        "album" => {
            let album_id_opt: Option<i64> = match service_lower.as_str() {
                "spotify" => sqlx::query_scalar("SELECT id FROM albums WHERE spotify_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                "tidal" => sqlx::query_scalar("SELECT id FROM albums WHERE tidal_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                "qobuz" => sqlx::query_scalar("SELECT id FROM albums WHERE qobuz_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                _ => None,
            };

            if let Some(album_id) = album_id_opt {
                if is_favorite {
                    let _ = sqlx::query(
                        "UPDATE albums SET is_favorite = 1, favorite_at = datetime('now'), \
                         is_stub = CASE WHEN (SELECT COUNT(*) FROM tracks WHERE album_id = albums.id) = 0 THEN 1 ELSE 0 END \
                         WHERE id = ?"
                    )
                    .bind(album_id)
                    .execute(db)
                    .await
                    .map_err(|e| format!("Failed to update album favorite: {}", e))?;
                } else {
                    let _ = sqlx::query(
                        "UPDATE albums SET is_favorite = 0, favorite_at = NULL WHERE id = ?",
                    )
                    .bind(album_id)
                    .execute(db)
                    .await
                    .map_err(|e| format!("Failed to clear album favorite: {}", e))?;
                }
            }
        }
        "artist" => {
            let mut artist_id_opt: Option<i64> = match service_lower.as_str() {
                "spotify" => sqlx::query_scalar("SELECT id FROM artists WHERE spotify_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                "tidal" => sqlx::query_scalar("SELECT id FROM artists WHERE tidal_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                "qobuz" => sqlx::query_scalar("SELECT id FROM artists WHERE qobuz_id = ?")
                    .bind(service_item_id)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                _ => None,
            };

            // Por nombre solo con ids que son nombres: un id numérico de
            // proveedor no es ni una fila local ni el artista «1975».
            if artist_id_opt.is_none() && service_item_id.trim().parse::<i64>().is_err() {
                let clean_item_id = service_item_id.trim();
                artist_id_opt = sqlx::query_scalar(
                    "SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(?) LIMIT 1",
                )
                .bind(clean_item_id)
                .fetch_optional(db)
                .await
                .unwrap_or(None);
            }

            if let Some(artist_id) = artist_id_opt {
                if is_favorite {
                    let _ = sqlx::query("UPDATE artists SET is_favorite = 1, favorite_at = datetime('now') WHERE id = ?")
                        .bind(artist_id)
                        .execute(db)
                        .await
                        .map_err(|e| format!("Failed to update artist favorite: {}", e))?;
                } else {
                    let _ = sqlx::query(
                        "UPDATE artists SET is_favorite = 0, favorite_at = NULL WHERE id = ?",
                    )
                    .bind(artist_id)
                    .execute(db)
                    .await
                    .map_err(|e| format!("Failed to clear artist favorite: {}", e))?;
                }
            }
        }
        _ => {}
    }

    Ok(())
}

struct FavoriteTrackSyncSpec<'a> {
    service_name: &'a str,
    service_id: i64,
    account_id: i64,
    service_track_id: &'a str,
    title: &'a str,
    artist_name: &'a str,
    album_name: Option<String>,
    isrc: Option<String>,
    duration_ms: Option<i64>,
}

/// F2-4: construye la entrada del MOTOR UNIFICADO para un favorito-track
/// (identidad canónica A→B→C, enriquecimiento y persistencia por lotes vía
/// [`crate::sync::batch::SyncTrackBatch`]).
fn build_favorite_track_sync_input(
    spec: FavoriteTrackSyncSpec<'_>,
) -> crate::services::enrichment::SyncTrackInput {
    crate::services::enrichment::SyncTrackInput {
        origin_meta: crate::services::enrichment::OriginTrackMetadata {
            title: Some(spec.title.to_string()),
            artist: Some(spec.artist_name.to_string()),
            album: spec.album_name.clone(),
            album_artist: spec
                .album_name
                .as_ref()
                .map(|_| spec.artist_name.to_string()),
            isrc: spec.isrc,
            source_name: spec.service_name.to_string(),
            ..Default::default()
        },
        service_track_id: spec.service_track_id.to_string(),
        service_name: spec.service_name.to_string(),
        service_id: spec.service_id,
        account_id: spec.account_id,
        is_favorite: true,
        format: Some("FLAC".to_string()),
        bit_depth: Some(16),
        sample_rate: Some(44100),
        duration_ms: spec.duration_ms,
        audio_quality: Some(
            syncify_core_domain::quality::classify_audio_tier(
                Some(16),
                Some(44100),
                None,
                Some("FLAC"),
            )
            .as_str()
            .to_string(),
        ),
        query_musicbrainz: false,
        ..Default::default()
    }
}

async fn flush_favorite_track_batch(
    batch: &mut crate::sync::batch::SyncTrackBatch<String>,
    engine: &crate::services::enrichment::EnrichmentEngine,
    db: &sqlx::Pool<sqlx::Sqlite>,
) {
    if batch.is_empty() {
        return;
    }
    let (flushed, _) = batch.flush(engine, db).await;
    for item in flushed {
        if let Err(e) = item.result {
            tracing::warn!(
                context = "persist_favorite_track_via_engine",
                track_id = %item.context,
                error = %e,
                "SQLite write failed (non-fatal)"
            );
        }
    }
}

async fn flush_favorites_batch(
    batch: &mut crate::sync::batch::FavoritesBatch,
    db: &sqlx::Pool<sqlx::Sqlite>,
    saved: &mut crate::sync::batch::FavoritesBatchFlushReport,
) {
    if !batch.is_empty() {
        saved.add(batch.flush(db).await);
    }
}

/// Indexed SQL for matching an album by case-insensitive title scoped to an
/// artist, breaking ties by track count (most tracks first, then lowest id).
///
/// Starts from `idx_album_artists_artist`, so only the artist's albums are
/// compared. The title is trimmed on both sides: rows stored with stray spaces
/// must match instead of getting a duplicate album.
pub const FIND_ALBUM_BY_TITLE_AND_ARTIST_SQL: &str = "SELECT a.id
 FROM albums a
 JOIN album_artists aa ON aa.album_id = a.id
 WHERE LOWER(TRIM(a.title)) = LOWER(TRIM(?1)) AND aa.artist_id = ?2
 GROUP BY a.id
 ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) DESC, a.id ASC
 LIMIT 1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderIdColumn {
    Tidal,
    Spotify,
    Qobuz,
}

impl ProviderIdColumn {
    fn from_service_name(service_name: Option<&str>) -> Option<Self> {
        let svc = service_name?;
        if svc.eq_ignore_ascii_case("tidal") {
            Some(Self::Tidal)
        } else if svc.eq_ignore_ascii_case("spotify") {
            Some(Self::Spotify)
        } else if svc.eq_ignore_ascii_case("qobuz") {
            Some(Self::Qobuz)
        } else {
            None
        }
    }
}

pub(crate) fn canonical_artist_lookup_name(artist_name: &str) -> String {
    let clean = syncify_core_domain::metadata::sanitize_artist_name(artist_name);
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        artist_name.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

/// Álbum con el mismo título (sin distinguir mayúsculas) enlazado al artista;
/// si hay varios, el que más pistas tiene. `None` si el artista no tiene
/// ninguno con ese título.
async fn find_album_by_title_and_artist_in_tx(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    artist_id: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let trimmed = title.trim();
    let target_title = if trimmed.is_empty() { title } else { trimmed };
    sqlx::query_scalar::<_, i64>(FIND_ALBUM_BY_TITLE_AND_ARTIST_SQL)
        .bind(target_title)
        .bind(artist_id)
        .fetch_optional(&mut *conn)
        .await
}

/// Input for [`upsert_canonical_favorite_album_in_tx`].
pub(crate) struct CanonicalFavoriteAlbumInput<'a> {
    pub service_name: Option<&'a str>,
    pub service_album_id: &'a str,
    pub title: &'a str,
    pub artist_name: &'a str,
    pub upc: Option<&'a str>,
    pub image_url: Option<&'a str>,
}

/// Transactional canonical favorite album upsert.
///
/// Runs inside the caller's connection/transaction with zero `services` table
/// lookups, an indexed album title+artist match, and merged `is_stub` +
/// provider-ID updates. Returns `(album_id, artist_id)`.
pub(crate) async fn upsert_canonical_favorite_album_in_tx(
    conn: &mut sqlx::SqliteConnection,
    input: CanonicalFavoriteAlbumInput<'_>,
    cached_artist_id: Option<i64>,
) -> Result<(i64, i64), sqlx::Error> {
    let CanonicalFavoriteAlbumInput {
        service_name,
        service_album_id,
        title,
        artist_name,
        upc,
        image_url,
    } = input;
    let target_artist = canonical_artist_lookup_name(artist_name);
    let artist_id: i64 = if let Some(aid) = cached_artist_id {
        aid
    } else if let Some((aid,)) = sqlx::query_as::<_, (i64,)>(
        "SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(?) LIMIT 1",
    )
    .bind(&target_artist)
    .fetch_optional(&mut *conn)
    .await?
    {
        aid
    } else {
        sqlx::query_scalar(
            "INSERT INTO artists (name) VALUES (?)
             ON CONFLICT (name COLLATE NOCASE) DO UPDATE SET id = id
             RETURNING id",
        )
        .bind(&target_artist)
        .fetch_one(&mut *conn)
        .await?
    };

    // #488: la identidad del álbum favorito es UPC o título + artista; nunca
    // el título solo (pegaba el favorito al primer álbum homónimo de otro
    // artista y le añadía este artista). Con UPC sin coincidencia se intenta
    // título + artista antes de crear un stub vacío.
    let upc_val = upc.map(str::trim).filter(|s| !s.is_empty());
    let by_upc = match upc_val {
        Some(code) => {
            sqlx::query_scalar::<_, i64>("SELECT id FROM albums WHERE upc = ? LIMIT 1")
                .bind(code)
                .fetch_optional(&mut *conn)
                .await?
        }
        None => None,
    };
    let existing = match by_upc {
        Some(aid) => Some(aid),
        None => find_album_by_title_and_artist_in_tx(&mut *conn, title, artist_id).await?,
    };

    let trimmed_title = title.trim();
    let target_title = if trimmed_title.is_empty() {
        title
    } else {
        trimmed_title
    };
    let provider_col = ProviderIdColumn::from_service_name(service_name);
    let provider_id = (!service_album_id.trim().is_empty()).then_some(service_album_id);

    let album_id: i64 = if let Some(aid) = existing {
        match (provider_col, provider_id) {
            (Some(ProviderIdColumn::Tidal), Some(pid)) => {
                sqlx::query(
                    "UPDATE albums
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         cover_art_url = COALESCE(cover_art_url, ?2),
                         upc = COALESCE(upc, ?3),
                         is_stub = CASE WHEN EXISTS (SELECT 1 FROM tracks WHERE album_id = ?1) THEN 0 ELSE 1 END,
                         tidal_id = CASE
                             WHEN (tidal_id IS NULL OR tidal_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM albums other WHERE other.tidal_id = ?4 AND other.id != ?1)
                             THEN ?4
                             ELSE tidal_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(image_url)
                .bind(upc_val)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            (Some(ProviderIdColumn::Spotify), Some(pid)) => {
                sqlx::query(
                    "UPDATE albums
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         cover_art_url = COALESCE(cover_art_url, ?2),
                         upc = COALESCE(upc, ?3),
                         is_stub = CASE WHEN EXISTS (SELECT 1 FROM tracks WHERE album_id = ?1) THEN 0 ELSE 1 END,
                         spotify_id = CASE
                             WHEN (spotify_id IS NULL OR spotify_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM albums other WHERE other.spotify_id = ?4 AND other.id != ?1)
                             THEN ?4
                             ELSE spotify_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(image_url)
                .bind(upc_val)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            (Some(ProviderIdColumn::Qobuz), Some(pid)) => {
                sqlx::query(
                    "UPDATE albums
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         cover_art_url = COALESCE(cover_art_url, ?2),
                         upc = COALESCE(upc, ?3),
                         is_stub = CASE WHEN EXISTS (SELECT 1 FROM tracks WHERE album_id = ?1) THEN 0 ELSE 1 END,
                         qobuz_id = CASE
                             WHEN (qobuz_id IS NULL OR qobuz_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM albums other WHERE other.qobuz_id = ?4 AND other.id != ?1)
                             THEN ?4
                             ELSE qobuz_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(image_url)
                .bind(upc_val)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            _ => {
                sqlx::query(
                    "UPDATE albums
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         cover_art_url = COALESCE(cover_art_url, ?2),
                         upc = COALESCE(upc, ?3),
                         is_stub = CASE WHEN EXISTS (SELECT 1 FROM tracks WHERE album_id = ?1) THEN 0 ELSE 1 END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(image_url)
                .bind(upc_val)
                .execute(&mut *conn)
                .await?;
            }
        }
        aid
    } else {
        match (provider_col, provider_id) {
            (Some(ProviderIdColumn::Tidal), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO albums (title, upc, cover_art_url, is_favorite, favorite_at, is_stub, tidal_id)
                     VALUES (
                         ?1, ?2, ?3, 1, datetime('now'), 1,
                         CASE WHEN NOT EXISTS (SELECT 1 FROM albums other WHERE other.tidal_id = ?4) THEN ?4 ELSE NULL END
                     )
                     RETURNING id",
                )
                .bind(target_title)
                .bind(upc_val)
                .bind(image_url)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            (Some(ProviderIdColumn::Spotify), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO albums (title, upc, cover_art_url, is_favorite, favorite_at, is_stub, spotify_id)
                     VALUES (
                         ?1, ?2, ?3, 1, datetime('now'), 1,
                         CASE WHEN NOT EXISTS (SELECT 1 FROM albums other WHERE other.spotify_id = ?4) THEN ?4 ELSE NULL END
                     )
                     RETURNING id",
                )
                .bind(target_title)
                .bind(upc_val)
                .bind(image_url)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            (Some(ProviderIdColumn::Qobuz), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO albums (title, upc, cover_art_url, is_favorite, favorite_at, is_stub, qobuz_id)
                     VALUES (
                         ?1, ?2, ?3, 1, datetime('now'), 1,
                         CASE WHEN NOT EXISTS (SELECT 1 FROM albums other WHERE other.qobuz_id = ?4) THEN ?4 ELSE NULL END
                     )
                     RETURNING id",
                )
                .bind(target_title)
                .bind(upc_val)
                .bind(image_url)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            _ => {
                sqlx::query_scalar(
                    "INSERT INTO albums (title, upc, cover_art_url, is_favorite, favorite_at, is_stub)
                     VALUES (?1, ?2, ?3, 1, datetime('now'), 1)
                     RETURNING id",
                )
                .bind(target_title)
                .bind(upc_val)
                .bind(image_url)
                .fetch_one(&mut *conn)
                .await?
            }
        }
    };

    sqlx::query(
        "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
    )
    .bind(album_id)
    .bind(artist_id)
    .execute(&mut *conn)
    .await?;

    Ok((album_id, artist_id))
}

pub async fn upsert_canonical_favorite_album(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service_id: i64,
    service_album_id: &str,
    title: &str,
    artist_name: &str,
    upc: Option<&str>,
    image_url: Option<&str>,
) -> Result<i64, sqlx::Error> {
    let service_name: Option<String> = sqlx::query_scalar("SELECT name FROM services WHERE id = ?")
        .bind(service_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

    let mut conn = db.acquire().await?;
    let (album_id, _) = upsert_canonical_favorite_album_in_tx(
        &mut conn,
        CanonicalFavoriteAlbumInput {
            service_name: service_name.as_deref(),
            service_album_id,
            title,
            artist_name,
            upc,
            image_url,
        },
        None,
    )
    .await?;
    Ok(album_id)
}

/// Transactional canonical favorite artist upsert.
///
/// Runs inside the caller's connection/transaction with zero `services` table
/// lookups and merged provider-ID updates.
pub(crate) async fn upsert_canonical_favorite_artist_in_tx(
    conn: &mut sqlx::SqliteConnection,
    service_name: Option<&str>,
    service_artist_id: &str,
    name: &str,
) -> Result<i64, sqlx::Error> {
    let target_name = canonical_artist_lookup_name(name);
    let provider_col = ProviderIdColumn::from_service_name(service_name);
    let provider_id = (!service_artist_id.trim().is_empty()).then_some(service_artist_id);

    let existing: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(?) LIMIT 1")
            .bind(&target_name)
            .fetch_optional(&mut *conn)
            .await?;

    let artist_id: i64 = if let Some((aid,)) = existing {
        match (provider_col, provider_id) {
            (Some(ProviderIdColumn::Tidal), Some(pid)) => {
                sqlx::query(
                    "UPDATE artists
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         tidal_id = CASE
                             WHEN (tidal_id IS NULL OR tidal_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.tidal_id = ?2 AND other.id != ?1)
                             THEN ?2
                             ELSE tidal_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            (Some(ProviderIdColumn::Spotify), Some(pid)) => {
                sqlx::query(
                    "UPDATE artists
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         spotify_id = CASE
                             WHEN (spotify_id IS NULL OR spotify_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.spotify_id = ?2 AND other.id != ?1)
                             THEN ?2
                             ELSE spotify_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            (Some(ProviderIdColumn::Qobuz), Some(pid)) => {
                sqlx::query(
                    "UPDATE artists
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now')),
                         qobuz_id = CASE
                             WHEN (qobuz_id IS NULL OR qobuz_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.qobuz_id = ?2 AND other.id != ?1)
                             THEN ?2
                             ELSE qobuz_id
                         END
                     WHERE id = ?1",
                )
                .bind(aid)
                .bind(pid)
                .execute(&mut *conn)
                .await?;
            }
            _ => {
                sqlx::query(
                    "UPDATE artists
                     SET is_favorite = 1,
                         favorite_at = COALESCE(favorite_at, datetime('now'))
                     WHERE id = ?1",
                )
                .bind(aid)
                .execute(&mut *conn)
                .await?;
            }
        }
        aid
    } else {
        match (provider_col, provider_id) {
            (Some(ProviderIdColumn::Tidal), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO artists (name, is_favorite, favorite_at, tidal_id)
                     VALUES (
                         ?1, 1, datetime('now'),
                         CASE WHEN NOT EXISTS (SELECT 1 FROM artists other WHERE other.tidal_id = ?2) THEN ?2 ELSE NULL END
                     )
                     ON CONFLICT (name COLLATE NOCASE) DO UPDATE SET
                         is_favorite = 1,
                         favorite_at = COALESCE(artists.favorite_at, datetime('now')),
                         tidal_id = CASE
                             WHEN (artists.tidal_id IS NULL OR artists.tidal_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.tidal_id = ?2 AND other.id != artists.id)
                             THEN ?2
                             ELSE artists.tidal_id
                         END
                     RETURNING id",
                )
                .bind(&target_name)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            (Some(ProviderIdColumn::Spotify), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO artists (name, is_favorite, favorite_at, spotify_id)
                     VALUES (
                         ?1, 1, datetime('now'),
                         CASE WHEN NOT EXISTS (SELECT 1 FROM artists other WHERE other.spotify_id = ?2) THEN ?2 ELSE NULL END
                     )
                     ON CONFLICT (name COLLATE NOCASE) DO UPDATE SET
                         is_favorite = 1,
                         favorite_at = COALESCE(artists.favorite_at, datetime('now')),
                         spotify_id = CASE
                             WHEN (artists.spotify_id IS NULL OR artists.spotify_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.spotify_id = ?2 AND other.id != artists.id)
                             THEN ?2
                             ELSE artists.spotify_id
                         END
                     RETURNING id",
                )
                .bind(&target_name)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            (Some(ProviderIdColumn::Qobuz), Some(pid)) => {
                sqlx::query_scalar(
                    "INSERT INTO artists (name, is_favorite, favorite_at, qobuz_id)
                     VALUES (
                         ?1, 1, datetime('now'),
                         CASE WHEN NOT EXISTS (SELECT 1 FROM artists other WHERE other.qobuz_id = ?2) THEN ?2 ELSE NULL END
                     )
                     ON CONFLICT (name COLLATE NOCASE) DO UPDATE SET
                         is_favorite = 1,
                         favorite_at = COALESCE(artists.favorite_at, datetime('now')),
                         qobuz_id = CASE
                             WHEN (artists.qobuz_id IS NULL OR artists.qobuz_id = '')
                                  AND NOT EXISTS (SELECT 1 FROM artists other WHERE other.qobuz_id = ?2 AND other.id != artists.id)
                             THEN ?2
                             ELSE artists.qobuz_id
                         END
                     RETURNING id",
                )
                .bind(&target_name)
                .bind(pid)
                .fetch_one(&mut *conn)
                .await?
            }
            _ => {
                sqlx::query_scalar(
                    "INSERT INTO artists (name, is_favorite, favorite_at)
                     VALUES (?1, 1, datetime('now'))
                     ON CONFLICT (name COLLATE NOCASE) DO UPDATE SET
                         is_favorite = 1,
                         favorite_at = COALESCE(artists.favorite_at, datetime('now'))
                     RETURNING id",
                )
                .bind(&target_name)
                .fetch_one(&mut *conn)
                .await?
            }
        }
    };

    Ok(artist_id)
}

pub async fn upsert_canonical_favorite_artist(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service_id: i64,
    service_artist_id: &str,
    name: &str,
) -> Result<i64, sqlx::Error> {
    let service_name: Option<String> = sqlx::query_scalar("SELECT name FROM services WHERE id = ?")
        .bind(service_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

    let mut conn = db.acquire().await?;
    upsert_canonical_favorite_artist_in_tx(
        &mut conn,
        service_name.as_deref(),
        service_artist_id,
        name,
    )
    .await
}

/// Page size used by the Apple Music favorites sync (its library endpoints cap
/// a page at 100 items).
const APPLE_MUSIC_FAV_PAGE: i32 = 100;

/// Synchronize favorites from a streaming service (Tidal, Qobuz, Spotify,
/// Deezer, SoundCloud, Apple Music) into SQLite
///
/// Multi-cuenta: `account_id` elige QUÉ cuenta se sincroniza. `None` conserva el
/// contrato histórico ("la cuenta activa"), que es lo que usan los llamadores
/// que no tienen contexto de cuenta.
#[tauri::command]
pub async fn sync_favorites(
    state: State<'_, AppState>,
    window: tauri::Window,
    service: String,
    fav_type: Option<String>,
    account_id: Option<i64>,
) -> Result<FavoritesSyncResult, String> {
    super::retry_pending_favorites_before_sync(&state.db, &service).await;
    let result =
        perform_sync_favorites(&state.db, &service, fav_type.as_deref(), account_id).await?;

    let _ = window.emit(
        "syncify:favorites_sync_completed",
        serde_json::json!({
            "service": result.service,
            "item_type": result.item_type,
            "total": result.total_found,
            "imported": result.imported
        }),
    );

    // «Download new favorites automatically» (apagada al inicio): tras una
    // sync que trajo algo, se bajan las canciones favoritas que falten. Si ya
    // está todo en cola, no se crea nada.
    if result.imported > 0
        && crate::commands::download_jobs::auto_download_new_favorites_enabled(&state.db).await
    {
        let request = crate::commands::download_jobs::missing_favorite_tracks_request();
        if let Err(error) = crate::commands::download_jobs::start_download_job(
            tauri::Manager::app_handle(&window).clone(),
            state.db.clone(),
            state.worker_state.clone(),
            request,
        )
        .await
        {
            tracing::info!("[sync_favorites] auto-download of new favorites skipped: {error}");
        }
    }

    Ok(result)
}

/// Provider half of [`sync_favorites`]: resolve the account, walk the liked
/// collections the service actually exposes and persist them.
///
/// Split from the command so each per-service arm is reachable without a Tauri
/// window; `db` is all the state these arms need.
///
/// Multi-cuenta: `account_id` = Some(id) resuelve las credenciales de ESA cuenta
/// (validando que pertenezca al servicio); None = la cuenta activa, como antes.
/// Sin este parámetro el `accountId` que pase la UI se ignoraría y el sync de
/// favoritos seguiría anclado a la activa.
pub async fn perform_sync_favorites(
    db: &sqlx::Pool<sqlx::Sqlite>,
    service: &str,
    fav_type: Option<&str>,
    account_id: Option<i64>,
) -> Result<FavoritesSyncResult, String> {
    let service_lower = service.to_lowercase();
    let type_filter = fav_type.unwrap_or("all").to_lowercase();

    tracing::info!(
        "sync_favorites called for service '{}', type '{}', account {:?}",
        service_lower,
        type_filter,
        account_id
    );

    // #405: mismo contrato que el sync de biblioteca — dos cuentas del mismo
    // servicio comparten cuota de aplicación y se serializan; servicios
    // distintos siguen en paralelo.
    let _service_sync_guard =
        crate::services::concurrency_manager::acquire_service_sync_gate(&service_lower).await;

    let (account_id, creds) = match account_id {
        Some(aid) => load_service_credentials_for_account(db, &service_lower, aid).await?,
        None => load_service_credentials(db, &service_lower).await?,
    };
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(&service_lower)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Service {} not registered: {}", service_lower, e))?;

    let mut flushed = crate::sync::batch::FavoritesBatchFlushReport::default();
    let mut total_found = 0i64;

    // F2-4: un solo motor por invocación para todos los servicios.
    let enrichment_engine = crate::services::enrichment::EnrichmentEngine::with_db(db.clone());

    match service_lower.as_str() {
        "tidal" => {
            let access_token = creds["access_token"]
                .as_str()
                .ok_or("Missing access token for Tidal")?;
            let user_id = creds["user_id"]
                .as_str()
                .or_else(|| creds["user"]["userId"].as_str())
                .unwrap_or("0");
            let country = creds["country_code"]
                .as_str()
                .or_else(|| creds["user"]["countryCode"].as_str())
                .unwrap_or("US");

            let client = crate::services::TidalClient::new(access_token.to_string())
                .with_user(user_id.to_string(), country.to_string());

            if type_filter == "all" || type_filter == "tracks" {
                // F2-4: paginación completa (antes solo la página 0).
                let mut offset: i32 = 0;
                let mut reported_total: Option<i64> = None;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let page = client.get_favorites(offset, 100).await?;
                    if reported_total.is_none() && page.total > 0 {
                        reported_total = Some(page.total as i64);
                    }
                    let items_len = page.items.len();
                    for item in page.items {
                        let track = item.item;
                        let track_id_str = track.id.to_string();
                        let title = track.title.clone();
                        let duration_ms =
                            (track.duration > 0).then(|| i64::from(track.duration) * 1000);
                        if track.duration <= 0
                            && crate::services::import_pagination::is_placeholder_title(&title)
                        {
                            tracing::warn!(
                                "Skipping ghost/placeholder track '{}' ({})",
                                title,
                                track_id_str
                            );
                            continue;
                        }
                        let artist_name = track
                            .artist
                            .as_ref()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let album_name = track.album.as_ref().map(|a| a.title.clone());
                        let isrc = track.isrc.clone();
                        let favorited_at: Option<String> = None;

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url: None,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        // F2-4: identidad canónica vía EnrichmentEngine (por lote)
                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "tidal",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms,
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }
                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    match crate::services::import_pagination::next_offset(
                        offset,
                        items_len as i32,
                        100,
                        reported_total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
                if let Some(total) = reported_total {
                    total_found += total;
                }
            }
            if type_filter == "all" || type_filter == "albums" {
                let source = crate::sync::tidal_source::TidalLibrarySource::new(&client);
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::tidal_source::TIDAL_PAGE_SIZE,
                    |offset| source.fetch_albums_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let item: crate::services::tidal::TidalFavoriteAlbumItem =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Tidal album decode error: {}", e));
                            }
                        };
                    let album = item.item;
                    let Some(album_id) = album.id else {
                        continue;
                    };
                    let album_id_str = album_id.to_string();
                    let title = album.title.clone();
                    let artist_name = album
                        .artist
                        .as_ref()
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "Unknown Artist".to_string());
                    let upc = album.upc.clone();
                    let image_url = album.cover_url();
                    let favorited_at: Option<String> = None;

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "album",
                        service_item_id: album_id_str.clone(),
                        title: title.clone(),
                        artist_name: Some(artist_name.clone()),
                        album_name: Some(title.clone()),
                        isrc: None,
                        upc: upc.clone(),
                        image_url: image_url.clone(),
                        favorited_at,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Album {
                            service_album_id: album_id_str,
                            title,
                            artist_name,
                            upc,
                            image_url,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
            if type_filter == "all" || type_filter == "artists" {
                let source = crate::sync::tidal_source::TidalLibrarySource::new(&client);
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::tidal_source::TIDAL_PAGE_SIZE,
                    |offset| source.fetch_artists_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let item: crate::services::tidal::TidalFavoriteArtistItem =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Tidal artist decode error: {}", e));
                            }
                        };
                    let artist = item.item;
                    let Some(artist_id) = artist.id else {
                        continue;
                    };
                    let artist_id_str = artist_id.to_string();
                    let name = artist.name.clone();
                    let image_url: Option<String> = None;
                    let favorited_at: Option<String> = None;

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "artist",
                        service_item_id: artist_id_str.clone(),
                        title: name.clone(),
                        artist_name: Some(name.clone()),
                        album_name: None,
                        isrc: None,
                        upc: None,
                        image_url,
                        favorited_at,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Artist {
                            service_artist_id: artist_id_str,
                            name,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
        }
        "qobuz" => {
            let app_id = std::env::var("QOBUZ_APP_ID")
                .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
            let app_secret = std::env::var("QOBUZ_APP_SECRET")
                .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
            let user_auth_token = creds["user_auth_token"]
                .as_str()
                .or_else(|| creds["auth_token"].as_str())
                .or_else(|| creds["access_token"].as_str())
                .ok_or("Missing user auth token for Qobuz")?;

            let client = crate::services::QobuzClient::new_with_token(
                app_id,
                app_secret,
                user_auth_token.to_string(),
            );

            if type_filter == "all" || type_filter == "tracks" {
                // F2-4: paginación completa (antes solo la página 0).
                let mut offset: i32 = 0;
                let mut reported_total: Option<i64> = None;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let page = client.get_favorites(offset, 100).await?;
                    if reported_total.is_none() && page.tracks.total > 0 {
                        reported_total = Some(page.tracks.total as i64);
                    }
                    let items_len_q = page.tracks.items.len();
                    for track in page.tracks.items {
                        let track_id_str = track.id.to_string();
                        let title = track.title.unwrap_or_else(|| "Unknown Track".to_string());
                        let duration_ms = (track.duration > 0).then(|| track.duration * 1000);
                        if track.duration <= 0
                            && crate::services::import_pagination::is_placeholder_title(&title)
                        {
                            tracing::warn!(
                                "Skipping ghost/placeholder track '{}' ({})",
                                title,
                                track_id_str
                            );
                            continue;
                        }
                        let artist_name = track
                            .performer
                            .as_ref()
                            .and_then(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let album_name = track.album.as_ref().and_then(|al| al.title.clone());
                        let isrc = track.isrc.clone();
                        let image_url = track.album.as_ref().and_then(|al| {
                            al.image
                                .as_ref()
                                .and_then(|img| img.large.clone().or_else(|| img.small.clone()))
                        });

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url,
                            favorited_at: None,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        // F2-4: identidad canónica vía EnrichmentEngine (por lote)
                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "qobuz",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms,
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }
                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    match crate::services::import_pagination::next_offset(
                        offset,
                        items_len_q as i32,
                        100,
                        reported_total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
                if let Some(total) = reported_total {
                    total_found += total;
                }
            }

            if type_filter == "all" || type_filter == "albums" {
                let source = crate::sync::qobuz_source::QobuzLibrarySource::new(&client);
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::qobuz_source::QOBUZ_FAVORITES_PAGE_SIZE,
                    |offset| source.fetch_albums_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let album: crate::services::qobuz::QobuzAlbum =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Qobuz album decode error: {}", e));
                            }
                        };
                    let album_id_str = album.id.clone();
                    let title = album.title.unwrap_or_else(|| "Unknown Album".to_string());
                    let artist_name = album
                        .artist
                        .as_ref()
                        .and_then(|a| a.name.clone())
                        .unwrap_or_else(|| "Unknown Artist".to_string());
                    let upc = album.upc.clone();
                    let image_url = album
                        .image
                        .as_ref()
                        .and_then(|img| img.large.clone().or_else(|| img.small.clone()));

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "album",
                        service_item_id: album_id_str.clone(),
                        title: title.clone(),
                        artist_name: Some(artist_name.clone()),
                        album_name: Some(title.clone()),
                        isrc: None,
                        upc: upc.clone(),
                        image_url: image_url.clone(),
                        favorited_at: None,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Album {
                            service_album_id: album_id_str,
                            title,
                            artist_name,
                            upc,
                            image_url,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
            if type_filter == "all" || type_filter == "artists" {
                let source = crate::sync::qobuz_source::QobuzLibrarySource::new(&client);
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::qobuz_source::QOBUZ_FAVORITES_PAGE_SIZE,
                    |offset| source.fetch_artists_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let artist: crate::services::qobuz::QobuzArtist =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Qobuz artist decode error: {}", e));
                            }
                        };
                    let artist_id_str = artist.id.map(|n| n.to_string()).unwrap_or_default();
                    let name = artist.name.unwrap_or_else(|| "Unknown Artist".to_string());

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "artist",
                        service_item_id: artist_id_str.clone(),
                        title: name.clone(),
                        artist_name: Some(name.clone()),
                        album_name: None,
                        isrc: None,
                        upc: None,
                        image_url: None,
                        favorited_at: None,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Artist {
                            service_artist_id: artist_id_str,
                            name,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
        }
        "spotify" => {
            let access_token = get_or_refresh_spotify_token(db, account_id, &creds).await?;
            let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());
            let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
            let client =
                crate::services::SpotifyClient::new(access_token, refresh_token, expires_at);

            if type_filter == "all" || type_filter == "tracks" {
                // F2-4: paginación completa (antes solo la página 0).
                let mut offset: i32 = 0;
                let mut reported_total: Option<i64> = None;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Overwrite,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let page = client.get_saved_tracks(offset, 50).await?;
                    if reported_total.is_none() && page.total > 0 {
                        reported_total = Some(page.total as i64);
                    }
                    let items_len_s = page.items.len();
                    for saved in page.items {
                        let track = saved.track;
                        let track_id_str = track.id.clone();
                        let title = track.name.clone();
                        let duration_ms = (track.duration_ms > 0).then_some(track.duration_ms);
                        if track.duration_ms <= 0
                            && crate::services::import_pagination::is_placeholder_title(&title)
                        {
                            tracing::warn!(
                                "Skipping ghost/placeholder track '{}' ({})",
                                title,
                                track_id_str
                            );
                            continue;
                        }
                        let artist_name = track
                            .artists
                            .first()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let album_name = track.album.as_ref().map(|al| al.name.clone());
                        let isrc = track.external_ids.as_ref().and_then(|e| e.isrc.clone());
                        let image_url = track
                            .album
                            .as_ref()
                            .and_then(|al| al.images.first().map(|i| i.url.clone()));
                        let favorited_at = Some(saved.added_at);

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        // F2-4: identidad canónica vía EnrichmentEngine (por lote)
                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "spotify",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms,
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }
                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    match crate::services::import_pagination::next_offset(
                        offset,
                        items_len_s as i32,
                        50,
                        reported_total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
                if let Some(total) = reported_total {
                    total_found += total;
                }
            }

            if type_filter == "all" || type_filter == "albums" {
                let source = crate::sync::spotify_source::SpotifyLibrarySource::new(&client);
                let collected = crate::sync::collection::collect_all_pages(50, |offset| {
                    source.fetch_albums_page(offset)
                })
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Overwrite,
                );
                for item in collected.items {
                    let saved: crate::services::spotify::SpotifySavedAlbum =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Spotify album decode error: {}", e));
                            }
                        };
                    let album = saved.album;
                    let album_id_str = album.id.clone();
                    let title = album.name.clone();
                    let artist_name = album.favorite_artist_name();
                    let upc = album.external_ids.as_ref().and_then(|e| e.upc.clone());
                    let image_url = album.images.first().map(|i| i.url.clone());
                    let favorited_at = Some(saved.added_at);

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "album",
                        service_item_id: album_id_str.clone(),
                        title: title.clone(),
                        artist_name: Some(artist_name.clone()),
                        album_name: Some(title.clone()),
                        isrc: None,
                        upc: upc.clone(),
                        image_url: image_url.clone(),
                        favorited_at,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Album {
                            service_album_id: album_id_str,
                            title,
                            artist_name,
                            upc,
                            image_url,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
            if type_filter == "all" || type_filter == "artists" {
                let source = crate::sync::spotify_source::SpotifyLibrarySource::new(&client);
                let source = &source;
                let collected =
                    crate::sync::collection::collect_cursor_pages(50, |after| async move {
                        source.fetch_artists_page(after.as_deref()).await
                    })
                    .await
                    .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let artist: crate::services::spotify::SpotifyArtist =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Spotify artist decode error: {}", e));
                            }
                        };
                    let artist_id_str = artist.id.clone();
                    let name = artist.name.clone();

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "artist",
                        service_item_id: artist_id_str.clone(),
                        title: name.clone(),
                        artist_name: Some(name.clone()),
                        album_name: None,
                        isrc: None,
                        upc: None,
                        image_url: None,
                        favorited_at: None,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Artist {
                            service_artist_id: artist_id_str,
                            name,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
        }
        "deezer" => {
            let arl = creds["arl"]
                .as_str()
                .or_else(|| creds["access_token"].as_str())
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .ok_or("Missing Deezer ARL in stored credentials")?;

            let mut client = crate::services::DeezerClient::new(arl.to_string());
            // `init()` resolves the user id and the api_token the write
            // endpoints need; the read path still works with a stored user_id
            // if the ARL has gone stale, so a failure here is not fatal.
            if let Err(e) = client.init().await {
                tracing::warn!("Deezer init failed during favorites sync: {}", e);
            }
            let user_id = client
                .user_id()
                .or_else(|| creds["user_id"].as_str().map(|s| s.to_string()))
                .ok_or("Deezer User ID not found. Please re-login.")?;

            const DEEZER_PAGE: i32 = crate::sync::deezer_source::DEEZER_PAGE_SIZE as i32;
            // #405: una sola implementación del recorrido y del total por
            // colección (el patrón que T02 adoptó en los otros servicios).
            // Antes, álbumes y artistas sumaban el total del proveedor en cada
            // página y el reporte crecía con la paginación.
            let source = crate::sync::deezer_source::DeezerLibrarySource::new(&client);

            if type_filter == "all" || type_filter == "tracks" {
                let mut offset: i32 = 0;
                let mut reported_total: Option<i64> = None;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let (page, total) = client
                        .get_favorites_public(&user_id, offset, DEEZER_PAGE)
                        .await?;
                    // Deezer repite el total de la biblioteca en cada página:
                    // se asigna una vez y las páginas siguientes no lo pisan.
                    crate::sync::collection::assign_total(
                        &mut reported_total,
                        (total > 0).then_some(total as i64),
                    );
                    let items_len = page.len() as i32;

                    for track in page {
                        let track_id_str = track.id.clone();
                        let title = track.title.clone();
                        let artist_name = track
                            .artist_name
                            .clone()
                            .filter(|a| !a.trim().is_empty())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let album_name = track.album_title.clone();
                        let isrc = track.isrc.clone();
                        let duration_ms = track.duration.parse::<i64>().ok().filter(|d| *d > 0);

                        let favorited_at: Option<String> = None;

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url: None,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "deezer",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms: duration_ms.map(|s| s * 1000),
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }

                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    match crate::services::import_pagination::next_offset(
                        offset,
                        items_len,
                        DEEZER_PAGE,
                        reported_total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
                if let Some(total) = reported_total {
                    total_found += total;
                }
            }

            if type_filter == "all" || type_filter == "albums" {
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::deezer_source::DEEZER_PAGE_SIZE,
                    |offset| source.fetch_albums_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let album: crate::services::deezer::DeezerAlbumSummary =
                        match serde_json::from_value(item) {
                            Ok(decoded) => decoded,
                            Err(e) => {
                                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                                return Err(format!("Deezer album decode error: {}", e));
                            }
                        };
                    let album_id_str = album.id.clone();
                    let title = album.title.clone();
                    let artist_name = album
                        .artist_name
                        .clone()
                        .filter(|a| !a.trim().is_empty())
                        .unwrap_or_else(|| "Unknown Artist".to_string());
                    let image_url = album.cover.clone();
                    let favorited_at: Option<String> = None;

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "album",
                        service_item_id: album_id_str.clone(),
                        title: title.clone(),
                        artist_name: Some(artist_name.clone()),
                        album_name: Some(title.clone()),
                        isrc: None,
                        upc: None,
                        image_url: image_url.clone(),
                        favorited_at,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Album {
                            service_album_id: album_id_str,
                            title,
                            artist_name,
                            upc: None,
                            image_url,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }

            if type_filter == "all" || type_filter == "artists" {
                let collected = crate::sync::collection::collect_all_pages(
                    crate::sync::deezer_source::DEEZER_PAGE_SIZE,
                    |offset| source.fetch_artists_page(offset),
                )
                .await
                .map_err(|error| error.message)?;
                if let Some(total) = collected.reported_total {
                    total_found += total;
                }
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                for item in collected.items {
                    let (artist_id_str, name): (String, String) = match serde_json::from_value(item)
                    {
                        Ok(decoded) => decoded,
                        Err(e) => {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                            return Err(format!("Deezer artist decode error: {}", e));
                        }
                    };
                    let image_url: Option<String> = None;
                    let favorited_at: Option<String> = None;

                    fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                        item_type: "artist",
                        service_item_id: artist_id_str.clone(),
                        title: name.clone(),
                        artist_name: Some(name.clone()),
                        album_name: None,
                        isrc: None,
                        upc: None,
                        image_url,
                        favorited_at,
                        canonical: crate::sync::batch::FavoriteCanonicalOp::Artist {
                            service_artist_id: artist_id_str,
                            name,
                        },
                    });
                    if fav_batch.is_full() {
                        flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    }
                }
                flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
            }
        }
        "soundcloud" => {
            let oauth_token = creds["oauth_token"]
                .as_str()
                .or_else(|| creds["access_token"].as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing SoundCloud OAuth token in stored credentials")?;
            let user_id = creds["user_id"]
                .as_i64()
                .or_else(|| creds["user"]["id"].as_i64())
                .ok_or("Missing SoundCloud user_id in stored credentials")?;

            let client = crate::services::SoundCloudClient::new(oauth_token.to_string())
                .with_user_id(user_id);

            if type_filter == "all" || type_filter == "tracks" {
                // SoundCloud exposes exactly one liked collection (tracks), so
                // there is nothing to fetch for the albums/artists filters.
                let mut next: Option<String> = None;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Overwrite,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let page = client.get_likes(next.as_deref()).await?;
                    let items_len = page.collection.len() as i32;
                    total_found += items_len as i64;
                    let has_next = page.next_href.is_some();

                    for like in page.collection {
                        let track_id_str = match like.track.as_ref() {
                            Some(t) => t.id.to_string(),
                            None => continue,
                        };
                        let track = like.track.expect("checked above");
                        let title = track.title.clone();
                        let duration_ms = (track.duration > 0).then_some(track.duration);
                        if track.duration <= 0
                            && crate::services::import_pagination::is_placeholder_title(&title)
                        {
                            tracing::warn!(
                                "Skipping ghost/placeholder SoundCloud track '{}' ({})",
                                title,
                                track_id_str
                            );
                            continue;
                        }
                        // Mismo criterio de atribución que el import: el sello
                        // cuando existe, la cuenta que subió el audio si no.
                        let artist_name = track
                            .attributed_artist()
                            .map(str::trim)
                            .filter(|a| !a.is_empty())
                            .unwrap_or("Unknown Artist")
                            .to_string();
                        let album_name = track.album_title().map(|a| a.to_string());
                        let isrc = track.isrc().map(|i| i.to_string());
                        let image_url = track.cover_art_url();
                        let favorited_at = like.created_at.clone();

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "soundcloud",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms,
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }

                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    if !has_next {
                        break;
                    }
                    next = page.next_href;
                }
            } else {
                tracing::warn!(
                    "SoundCloud only exposes liked tracks: ignoring fav_type '{}'",
                    type_filter
                );
            }
        }
        "apple_music" => {
            let developer_token = creds["developer_token"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing Apple Music developer_token in stored credentials")?;
            let music_user_token = creds["music_user_token"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Missing Apple Music music_user_token in stored credentials")?;

            let client = crate::services::AppleMusicClient::from_credentials(
                developer_token.to_string(),
                music_user_token.to_string(),
                &creds,
            );

            if type_filter == "all" || type_filter == "tracks" {
                let mut offset: i32 = 0;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_tracks(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Overwrite,
                );
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                loop {
                    let page = client
                        .get_library_songs(offset, APPLE_MUSIC_FAV_PAGE)
                        .await?;
                    let items = page.data.clone().unwrap_or_default();
                    let items_len = items.len() as i32;
                    if let Some(meta) = &page.meta {
                        if let Some(total) = meta.total {
                            total_found = total;
                        }
                    }
                    let next_url = page.next.clone();

                    for track in items {
                        let attrs = track.attributes.clone().unwrap_or_default();
                        let track_id_str = track.id.clone();
                        let title = attrs.name.clone();
                        let duration_ms = attrs.duration_in_millis.filter(|d| *d > 0);
                        if attrs.duration_in_millis.unwrap_or(0) <= 0
                            && crate::services::import_pagination::is_placeholder_title(&title)
                        {
                            tracing::warn!(
                                "Skipping ghost/placeholder Apple Music track '{}' ({})",
                                title,
                                track_id_str
                            );
                            continue;
                        }
                        let artist_name = if attrs.artist_name.trim().is_empty() {
                            "Unknown Artist".to_string()
                        } else {
                            attrs.artist_name.clone()
                        };
                        let album_name = attrs.album_name.clone();
                        let isrc = attrs.isrc.clone();
                        let favorited_at = attrs.date_added.clone();

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "track",
                            service_item_id: track_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: album_name.clone(),
                            isrc: isrc.clone(),
                            upc: None,
                            image_url: None,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::None,
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }

                        track_batch.push(
                            build_favorite_track_sync_input(FavoriteTrackSyncSpec {
                                service_name: "apple_music",
                                service_id,
                                account_id,
                                service_track_id: &track_id_str,
                                title: &title,
                                artist_name: &artist_name,
                                album_name,
                                isrc,
                                duration_ms,
                            }),
                            track_id_str,
                        );
                        if track_batch.is_full() {
                            flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db)
                                .await;
                        }
                    }

                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    flush_favorite_track_batch(&mut track_batch, &enrichment_engine, db).await;
                    let total = page.meta.as_ref().and_then(|m| m.total);
                    match crate::services::import_pagination::next_apple_music_offset(
                        offset,
                        items_len,
                        APPLE_MUSIC_FAV_PAGE,
                        next_url.as_deref(),
                        total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
            }

            if type_filter == "all" || type_filter == "albums" {
                let mut offset: i32 = 0;
                let mut fav_batch = crate::sync::batch::FavoritesBatch::for_canonical(
                    account_id,
                    service_id,
                    &service_lower,
                    crate::sync::batch::FavoritedAtConflictPolicy::Coalesce,
                );
                loop {
                    let page = client
                        .get_library_albums(offset, APPLE_MUSIC_FAV_PAGE)
                        .await?;
                    let albums = page.data.clone().unwrap_or_default();
                    let items_len = albums.len() as i32;
                    let total = page.meta.as_ref().and_then(|m| m.total);
                    let next_url = page.next.clone();

                    for album in albums {
                        let attrs = album.attributes.clone().unwrap_or_default();
                        let album_id_str = album.id.clone();
                        let title = attrs.name.clone();
                        let artist_name = if attrs.artist_name.trim().is_empty() {
                            "Unknown Artist".to_string()
                        } else {
                            attrs.artist_name.clone()
                        };
                        let upc = attrs.upc.clone();
                        let favorited_at = attrs.date_added.clone();

                        fav_batch.push(crate::sync::batch::FavoriteBatchItem {
                            item_type: "album",
                            service_item_id: album_id_str.clone(),
                            title: title.clone(),
                            artist_name: Some(artist_name.clone()),
                            album_name: Some(title.clone()),
                            isrc: None,
                            upc: upc.clone(),
                            image_url: None,
                            favorited_at,
                            canonical: crate::sync::batch::FavoriteCanonicalOp::Album {
                                service_album_id: album_id_str,
                                title,
                                artist_name,
                                upc,
                                image_url: None,
                            },
                        });
                        if fav_batch.is_full() {
                            flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                        }
                    }

                    flush_favorites_batch(&mut fav_batch, db, &mut flushed).await;
                    match crate::services::import_pagination::next_apple_music_offset(
                        offset,
                        items_len,
                        APPLE_MUSIC_FAV_PAGE,
                        next_url.as_deref(),
                        total,
                    ) {
                        Some(next) => offset = next,
                        None => break,
                    }
                }
            }
        }
        _ => {
            return Err(format!(
                "Unsupported service for favorites sync: {}",
                service
            ))
        }
    }

    // Update favorites_cache
    let _ = crate::db::write_or_log(
        "perform_sync_favorites",
        sqlx::query(
            r#"
        INSERT INTO favorites_cache (service_name, item_type, total_count, last_synced_at)
        VALUES (?, ?, ?, datetime('now'))
        ON CONFLICT(service_name, item_type) DO UPDATE SET
            total_count = excluded.total_count,
            last_synced_at = datetime('now')
        "#,
        )
        .bind(&service_lower)
        .bind(&type_filter)
        .bind(total_found)
        .execute(db),
    )
    .await;

    let mut message = format!(
        "Synchronized {} favorites for {}",
        flushed.imported, service
    );
    if !flushed.failed.is_empty() {
        message.push_str(&format!("; {} could not be saved", flushed.failed.len()));
    }
    Ok(FavoritesSyncResult {
        service: service_lower,
        item_type: type_filter,
        total_found,
        imported: flushed.imported,
        cached: total_found,
        message,
        failed: flushed.failed,
    })
}
