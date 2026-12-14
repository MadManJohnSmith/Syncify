//! Resumen de escucha del Dashboard: pistas y artistas más escuchados,
//! escuchado hace poco y «redescubrir».
//!
//! Solo lectura. La fuente es `tracks.play_count` / `tracks.last_played`
//! (migración 0091), que cuenta ÚNICAMENTE las escuchas locales de ficheros
//! descargados (`record_local_play`); el streaming de los servicios no pasa
//! por aquí. Una pista fusionada en otra (`track_merges` aplicado) no aparece:
//! su recuento ya vive en la pista destino.

use serde::Serialize;
use sqlx::SqlitePool;
use tauri::State;

use crate::services::track_duplicates::not_merged_sql;
use crate::AppState;

/// Elementos por lista cuando la UI no pide otro número.
const LISTENING_LIMIT_DEFAULT: i64 = 10;
/// Tope de elementos por lista.
const LISTENING_LIMIT_MAX: i64 = 50;
/// Días sin escuchar a partir de los cuales una pista entra en «redescubrir».
pub const REDISCOVER_AFTER_DAYS: i64 = 30;

/// Una pista con sus estadísticas de escucha local.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub struct ListeningTrack {
    pub track_id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub album_id: Option<i64>,
    pub album_title: Option<String>,
    pub cover_art_url: Option<String>,
    pub play_count: i64,
    pub last_played: Option<String>,
}

/// Un artista con la suma de escuchas locales de sus pistas como primario.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub struct ListeningArtist {
    pub artist_id: i64,
    pub name: String,
    pub image_url: Option<String>,
    pub play_count: i64,
    pub track_count: i64,
}

/// Las cuatro listas del panel de escucha y el total de escuchas.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListeningOverview {
    pub total_plays: i64,
    pub top_tracks: Vec<ListeningTrack>,
    pub top_artists: Vec<ListeningArtist>,
    pub recently_played: Vec<ListeningTrack>,
    pub rediscover: Vec<ListeningTrack>,
}

fn track_select() -> String {
    format!(
        "SELECT t.id AS track_id, t.title AS title, \
         (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
          WHERE ta.track_id = t.id AND ta.role = 'primary' ORDER BY ta.artist_id LIMIT 1) \
           AS artist_name, \
         t.album_id AS album_id, al.title AS album_title, al.cover_art_url AS cover_art_url, \
         t.play_count AS play_count, t.last_played AS last_played \
         FROM tracks t LEFT JOIN albums al ON al.id = t.album_id \
         WHERE t.play_count > 0 AND {}",
        not_merged_sql("t")
    )
}

/// Lee las cuatro listas. `limit` se acota a `1..=50` (10 por defecto).
/// «Redescubrir» son las pistas más escuchadas cuya última escucha tiene más
/// de `rediscover_after_days` días.
pub async fn perform_listening_overview(
    pool: &SqlitePool,
    limit: Option<i64>,
    rediscover_after_days: i64,
) -> Result<ListeningOverview, String> {
    let limit = limit
        .unwrap_or(LISTENING_LIMIT_DEFAULT)
        .clamp(1, LISTENING_LIMIT_MAX);
    let base = track_select();

    let total_plays: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(SUM(t.play_count), 0) FROM tracks t \
         WHERE t.play_count > 0 AND {}",
        not_merged_sql("t")
    ))
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;

    let top_tracks = sqlx::query_as::<_, ListeningTrack>(&format!(
        "{base} ORDER BY t.play_count DESC, t.last_played DESC, t.id ASC LIMIT ?"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let recently_played = sqlx::query_as::<_, ListeningTrack>(&format!(
        "{base} AND t.last_played IS NOT NULL \
         ORDER BY t.last_played DESC, t.id DESC LIMIT ?"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let cutoff = format!("-{} days", rediscover_after_days.max(0));
    let rediscover = sqlx::query_as::<_, ListeningTrack>(&format!(
        "{base} AND t.last_played IS NOT NULL AND t.last_played < datetime('now', ?) \
         ORDER BY t.play_count DESC, t.last_played ASC, t.id ASC LIMIT ?"
    ))
    .bind(&cutoff)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let top_artists = sqlx::query_as::<_, ListeningArtist>(&format!(
        "SELECT a.id AS artist_id, a.name AS name, a.image_url AS image_url, \
         SUM(t.play_count) AS play_count, COUNT(DISTINCT t.id) AS track_count \
         FROM tracks t \
         JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary' \
         JOIN artists a ON a.id = ta.artist_id \
         WHERE t.play_count > 0 AND {} \
         GROUP BY a.id, a.name, a.image_url \
         ORDER BY play_count DESC, a.name COLLATE NOCASE ASC, a.id ASC LIMIT ?",
        not_merged_sql("t")
    ))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(ListeningOverview {
        total_plays,
        top_tracks,
        top_artists,
        recently_played,
        rediscover,
    })
}

/// Resumen de escucha local para el Dashboard (solo lectura).
#[tauri::command]
pub async fn get_listening_overview(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<ListeningOverview, String> {
    perform_listening_overview(&state.db, limit, REDISCOVER_AFTER_DAYS).await
}
