//! Pistas parecidas a una semilla: la base del autoplay y de la radio de
//! canción.
//!
//! Solo lectura y solo metadatos locales (artista principal, género, año, BPM
//! y favorito): no analiza audio ni llama a ningún servicio. Una pista sin
//! metadatos en común puede entrar como relleno, para que la reproducción no
//! se detenga en una biblioteca poco enriquecida.

use std::collections::{HashMap, HashSet};

use sqlx::SqlitePool;
use tauri::State;
use unicode_normalization::UnicodeNormalization;

use crate::commands::library_query::library_membership_sql;
use crate::commands::listening::ListeningTrack;
use crate::services::streaming::ELIGIBLE_STREAMING_ACCOUNT_SQL;
use crate::services::sync_quarantine::QuarantineFilter;
use crate::services::track_duplicates::not_merged_sql;
use crate::AppState;

const SIMILAR_LIMIT_DEFAULT: i64 = 10;
const SIMILAR_LIMIT_MAX: i64 = 50;
/// Máximo de pistas de un mismo artista en una tanda.
const MAX_PER_ARTIST: usize = 3;
/// Candidatas que se traen de la base antes de repartir por artista.
const CANDIDATE_POOL: i64 = 400;

/// Clave de título para no repetir canción: en Rust y no con `lower()` de
/// SQLite (solo pliega ASCII), y en NFC para que «Á» compuesta y descompuesta
/// sean la misma.
fn title_key(title: &str) -> String {
    title.nfc().collect::<String>().to_lowercase()
}

/// Devuelve hasta `limit` pistas parecidas a `seed_id`, sin la semilla, sin
/// `exclude` y sin repetir título y artista. Solo las que pueden sonar: con
/// descarga local, o con una fuente Qobuz/Tidal disponible (el mismo filtro
/// que el streaming) y una cuenta apta de ese servicio. Las pistas en
/// cuarentena («ya no está», como en la biblioteca) no suenan. Primero las que comparten más;
/// dentro de cada nivel el orden varía entre llamadas.
pub async fn perform_similar_tracks(
    pool: &SqlitePool,
    seed_id: i64,
    exclude: &[i64],
    limit: Option<i64>,
) -> Result<Vec<ListeningTrack>, String> {
    let limit = limit
        .unwrap_or(SIMILAR_LIMIT_DEFAULT)
        .clamp(1, SIMILAR_LIMIT_MAX) as usize;
    let mut excluded: Vec<i64> = exclude.to_vec();
    excluded.push(seed_id);
    let excluded = serde_json::to_string(&excluded).map_err(|e| e.to_string())?;
    let primary = |alias: &str| {
        format!(
            "(SELECT ta.artist_id FROM track_artists ta WHERE ta.track_id = {alias}.id \
             AND ta.role = 'primary' ORDER BY ta.artist_id LIMIT 1)"
        )
    };

    // Las pistas ya excluidas tampoco vuelven con otra ficha (mismo título y
    // artista en otro álbum).
    let heard: Vec<(String, Option<i64>)> = sqlx::query_as(&format!(
        "SELECT t.title, {} FROM tracks t \
         WHERE t.id IN (SELECT value FROM json_each(?))",
        primary("t")
    ))
    .bind(&excluded)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut seen: HashSet<(String, Option<i64>)> = heard
        .into_iter()
        .map(|(title, artist_id)| (title_key(&title), artist_id))
        .collect();

    let sql = format!(
        "WITH seed AS (SELECT t.id, t.genre, t.genre_family, t.release_year, t.bpm, \
                              {seed_artist} AS artist_id \
                       FROM tracks t WHERE t.id = ?1) \
         SELECT t.id AS track_id, t.title AS title, a.name AS artist_name, \
                t.album_id AS album_id, al.title AS album_title, \
                al.cover_art_url AS cover_art_url, t.play_count AS play_count, \
                t.last_played AS last_played, a.id AS artist_id \
         FROM seed \
         JOIN tracks t ON t.id != seed.id \
         LEFT JOIN albums al ON al.id = t.album_id \
         LEFT JOIN artists a ON a.id = {cand_artist} \
         WHERE t.id NOT IN (SELECT value FROM json_each(?2)) \
           AND t.is_preview = 0 AND {not_merged} AND NOT {gone} \
           AND (EXISTS (SELECT 1 FROM track_sources ts \
                        JOIN services s ON s.id = ts.service_id \
                        JOIN accounts a ON a.service_id = s.id \
                        WHERE ts.track_id = t.id AND LOWER(s.name) IN ('qobuz', 'tidal') \
                          AND ts.available = 1 \
                          AND ts.availability_status IN ('available', 'unknown_unchecked') \
                          AND {ELIGIBLE_STREAMING_ACCOUNT_SQL}) \
                OR EXISTS (SELECT 1 FROM downloads d \
                           WHERE d.track_id = t.id AND d.file_path IS NOT NULL \
                             AND d.missing_since IS NULL)) \
         ORDER BY \
           COALESCE(a.id = seed.artist_id, 0) * 4 \
           + COALESCE(t.genre_family = seed.genre_family, 0) * 3 \
           + COALESCE(lower(t.genre) = lower(seed.genre), 0) * 2 \
           + COALESCE(abs(t.release_year - seed.release_year) <= 5, 0) \
           + COALESCE(t.bpm > 0 AND abs(t.bpm - seed.bpm) <= seed.bpm * 0.08, 0) \
           + t.is_favorite \
           + (abs(random()) % 200) / 100.0 DESC \
         LIMIT ?3",
        seed_artist = primary("t"),
        cand_artist = primary("t"),
        not_merged = not_merged_sql("t"),
        gone = library_membership_sql("t", QuarantineFilter::Gone),
    );
    let rows = sqlx::query(&sql)
        .bind(seed_id)
        .bind(&excluded)
        .bind(CANDIDATE_POOL)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;

    let mut per_artist: HashMap<i64, usize> = HashMap::new();
    let mut picked = Vec::new();
    let mut overflow = Vec::new();
    for row in rows {
        use sqlx::{FromRow, Row};
        let track = ListeningTrack::from_row(&row).map_err(|e| e.to_string())?;
        let artist_id: Option<i64> = row.try_get("artist_id").map_err(|e| e.to_string())?;
        if !seen.insert((title_key(&track.title), artist_id)) {
            continue;
        }
        let count = per_artist.entry(artist_id.unwrap_or_default()).or_default();
        if artist_id.is_some() && *count >= MAX_PER_ARTIST {
            overflow.push(track);
            continue;
        }
        *count += 1;
        picked.push(track);
        if picked.len() == limit {
            break;
        }
    }
    // Biblioteca con pocos artistas: mejor repetir artista que quedarse corto.
    let missing = limit - picked.len();
    picked.extend(overflow.into_iter().take(missing));
    Ok(picked)
}

/// Pistas parecidas para el autoplay y la radio de canción (solo lectura).
#[tauri::command]
pub async fn get_similar_tracks(
    state: State<'_, AppState>,
    track_id: i64,
    exclude_ids: Option<Vec<i64>>,
    limit: Option<i64>,
) -> Result<Vec<ListeningTrack>, String> {
    perform_similar_tracks(
        &state.db,
        track_id,
        exclude_ids.as_deref().unwrap_or_default(),
        limit,
    )
    .await
}
