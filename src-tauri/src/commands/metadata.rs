use super::LibraryTrack;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;
// Metadata Commands - submodule of crate::commands

use sqlx::{Acquire, Row}; // Required for .get() and savepoint .begin()

use crate::services::metadata_review::{
    self, MetadataResolution, MetadataReview, ResolvedReview, ReviewStatusFilter,
};

// ==============================================
// STRUCTS
// ==============================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTrackMetadata {
    pub title: Option<String>,
    pub album_name: Option<String>,
    pub artist_name: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub isrc: Option<String>,
    pub explicit: Option<bool>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    // MBIDs
    pub mb_track_id: Option<String>,
    pub _mb_release_id: Option<String>,
    pub _upc: Option<String>,
    pub _copyright: Option<String>,
    pub _composer: Option<String>,
    pub label: Option<String>,
    pub subgenre: Option<String>,
    pub cover_art_url: Option<String>,
    /// PL-18: campos que el usuario vació a propósito. Un campo ausente no se
    /// toca; uno nombrado aquí se pone a NULL.
    #[serde(default)]
    pub clear: Vec<String>,
}

/// Columna de `tracks` que se puede vaciar desde el editor (PL-18).
fn columna_vaciable(campo: &str) -> Option<&'static str> {
    match campo {
        "genre" => Some("genre"),
        "subgenre" => Some("subgenre"),
        "isrc" => Some("isrc"),
        "year" => Some("release_year"),
        "bpm" => Some("bpm"),
        "musicalKey" => Some("musical_key"),
        "mbTrackId" => Some("musicbrainz_id"),
        "label" => Some("record_label"),
        "trackNumber" => Some("track_number"),
        "discNumber" => Some("disc_number"),
        _ => None,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataStats {
    pub total_tracks: i64,
    pub with_isrc: i64,
    pub with_musicbrainz_id: i64,
    pub with_album: i64,
    pub with_year: i64,
    pub with_genre: i64,
    pub with_art: i64,
    pub average_completeness: f64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataMatch {
    pub recording_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub release_date: Option<String>,
    pub score: i32,
    pub source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSearchParams {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub _duration_ms: Option<i64>,
    pub _isrc: Option<String>,
}

/// Una decisión de la UI para `resolve_metadata_reviews`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataReviewDecision {
    pub review_id: i64,
    pub resolution: String,
}

// ==============================================
// COMMANDS
// ==============================================

/// Qué hacer con el artista que llega del formulario de edición.
#[derive(Debug, PartialEq, Eq)]
enum ArtistaDeEdicion {
    /// El campo vino vacío: no se toca el artista actual y se guarda el resto.
    SinCambios,
    Usar(String),
}

fn artista_de_edicion(nombre: &str) -> Result<ArtistaDeEdicion, String> {
    let limpio = syncify_core_domain::metadata::sanitize_artist_name(nombre);
    if limpio.trim().is_empty() {
        return Ok(ArtistaDeEdicion::SinCambios);
    }
    if crate::services::enrichment::es_artista_no_utilizable(&limpio) {
        return Err("The artist can't be named \"Unknown\" or \"Unknown Artist\".".to_string());
    }
    Ok(ArtistaDeEdicion::Usar(limpio))
}

/// Los campos que una persona puede corregir, para el registro de decisiones.
async fn manual_fields(
    conn: &mut sqlx::SqliteConnection,
    track_id: i64,
) -> Result<serde_json::Value, String> {
    let row: Option<String> = sqlx::query_scalar(
        "SELECT json_object('title', t.title, 'genre', t.genre, 'year', t.release_year,
             'explicit', t.explicit,
             'album', (SELECT al.title FROM albums al WHERE al.id = t.album_id),
             'artist', (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                        WHERE ta.track_id = t.id ORDER BY ta.role = 'primary' DESC, ta.rowid LIMIT 1))
         FROM tracks t WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(conn)
    .await
    .map_err(|e| e.to_string())?;
    row.map_or(Ok(serde_json::Value::Null), |json| {
        serde_json::from_str(&json).map_err(|e| e.to_string())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTrackMetadataUpdate {
    pub track_id: i64,
    pub metadata: UpdateTrackMetadata,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchTrackMetadataError {
    pub track_id: i64,
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchMetadataUpdateResult {
    pub updated: usize,
    pub failed: usize,
    pub errors: Vec<BatchTrackMetadataError>,
}

fn has_metadata_updates(metadata: &UpdateTrackMetadata) -> bool {
    metadata.title.is_some()
        || metadata.track_number.is_some()
        || metadata.disc_number.is_some()
        || metadata.isrc.is_some()
        || metadata.explicit.is_some()
        || metadata.genre.is_some()
        || metadata.year.is_some()
        || metadata.bpm.is_some()
        || metadata.musical_key.is_some()
        || metadata.mb_track_id.is_some()
        || metadata.label.is_some()
        || metadata.subgenre.is_some()
        || !metadata.clear.is_empty()
        || metadata.artist_name.is_some()
        || metadata.album_name.is_some()
        || metadata.cover_art_url.is_some()
}

/// Applies all metadata mutations for a single track inside an open SQLite
/// transaction or savepoint, preserving every domain rule and recording a
/// `decision_log` entry when any manual field changed.
async fn apply_track_metadata_update(
    conn: &mut sqlx::SqliteConnection,
    track_id: i64,
    metadata: &UpdateTrackMetadata,
) -> Result<(), String> {
    let before = manual_fields(conn, track_id).await?;

    // 1. Update basic track fields
    let mut has_updates = false;
    let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new("UPDATE tracks SET ");
    {
        let mut separated = qb.separated(", ");

        if let Some(ref t) = metadata.title {
            // PL-49: a `display_title` that only mirrored the title follows it;
            // a disambiguated one stays. SQLite reads the old row on the right.
            separated.push("display_title = CASE WHEN display_title = title THEN ");
            separated.push_bind_unseparated(t);
            separated.push_unseparated(" ELSE display_title END");
            separated.push("title = ");
            separated.push_bind_unseparated(t);
            has_updates = true;
        }
        if let Some(n) = metadata.track_number {
            separated.push("track_number = ");
            separated.push_bind_unseparated(n);
            has_updates = true;
        }
        if let Some(n) = metadata.disc_number {
            separated.push("disc_number = ");
            separated.push_bind_unseparated(n);
            has_updates = true;
        }
        if let Some(ref i) = metadata.isrc {
            separated.push("isrc = ");
            separated.push_bind_unseparated(i);
            has_updates = true;
        }
        if let Some(e) = metadata.explicit {
            separated.push("explicit = ");
            separated.push_bind_unseparated(if e { 1 } else { 0 });
            has_updates = true;
        }
        if let Some(ref g) = metadata.genre {
            separated.push("genre = ");
            separated.push_bind_unseparated(g);
            has_updates = true;
        }
        if let Some(y) = metadata.year {
            separated.push("release_year = ");
            separated.push_bind_unseparated(y);
            has_updates = true;
        }
        if let Some(b) = metadata.bpm {
            separated.push("bpm = ");
            separated.push_bind_unseparated(b);
            has_updates = true;
        }
        if let Some(ref k) = metadata.musical_key {
            separated.push("musical_key = ");
            separated.push_bind_unseparated(k);
            has_updates = true;
        }
        if let Some(ref mbid) = metadata.mb_track_id {
            separated.push("musicbrainz_id = ");
            separated.push_bind_unseparated(mbid);
            has_updates = true;
        }
        if let Some(ref l) = metadata.label {
            separated.push("record_label = ");
            separated.push_bind_unseparated(l);
            has_updates = true;
        }
        if let Some(ref sg) = metadata.subgenre {
            separated.push("subgenre = ");
            separated.push_bind_unseparated(sg);
            has_updates = true;
        }
        for campo in &metadata.clear {
            match columna_vaciable(campo) {
                Some(columna) => {
                    separated.push(format!("{columna} = NULL"));
                    has_updates = true;
                }
                None => return Err(format!("The field \"{campo}\" can't be cleared.")),
            }
        }
    }

    if has_updates {
        qb.push(" WHERE id = ").push_bind(track_id);
        qb.build()
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("Failed to update track fields: {}", e))?;
    }

    // 2. Handle Artist Change
    if let Some(ref raw_artist_name) = metadata.artist_name {
        // Un campo vacío no es un artista nuevo: se guarda el resto y se deja
        // el artista actual. Antes abortaba dentro del trigger de 0079.
        let artist_name = match artista_de_edicion(raw_artist_name)? {
            ArtistaDeEdicion::SinCambios => String::new(),
            ArtistaDeEdicion::Usar(nombre) => nombre,
        };
        if !artist_name.is_empty() {
            // Find or create artist
            let artist_id: i64 = match sqlx::query_scalar(
                "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
            )
            .bind(&artist_name)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("DB error: {}", e))?
            {
                Some(id) => id,
                None => sqlx::query(
                    "INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id=id RETURNING id",
                )
                .bind(&artist_name)
                .fetch_one(&mut *conn)
                .await
                .map_err(|e| format!("Failed to insert artist: {}", e))?
                .get(0),
            };

            // PL-01 (#58): solo cambia el artista PRINCIPAL. Antes se borraban
            // todas las filas (también los invitados) y se insertaba el rol
            // 'main', que el resto de la app no lee ('primary'): la pista
            // pasaba a «Unknown Artist» y el siguiente guardado fallaba. Si el
            // principal ya es ese artista, no se toca nada.
            let current_primary: Option<i64> = sqlx::query_scalar(
                "SELECT artist_id FROM track_artists \
                 WHERE track_id = ? AND role IN ('primary', 'main') \
                 ORDER BY role = 'primary' DESC, rowid LIMIT 1",
            )
            .bind(track_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;

            if current_primary != Some(artist_id) {
                sqlx::query(
                    "DELETE FROM track_artists WHERE track_id = ? AND role IN ('primary', 'main')",
                )
                .bind(track_id)
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;

                sqlx::query(
                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
                )
                .bind(track_id)
                .bind(artist_id)
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
            }
        }
    }

    // 3. Handle Album Change
    // PL-02 (#58): un título vacío o igual al del álbum actual no mueve la
    // pista. Un título distinto se busca entre los álbumes del artista
    // principal de la pista (no en toda la biblioteca, donde el mismo título
    // puede ser de otro artista). Si no existe, se crea con ese artista y con
    // el año editado, o sin fecha: nunca con un año inventado.
    if let Some(ref raw_album_name) = metadata.album_name {
        let album_name = raw_album_name.trim().to_string();
        let current_title: Option<String> = sqlx::query_scalar(
            "SELECT al.title FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
        )
        .bind(track_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
        let unchanged = current_title
            .as_deref()
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(&album_name));

        if !album_name.is_empty() && !unchanged {
            let primary_artist: Option<i64> = sqlx::query_scalar(
                "SELECT artist_id FROM track_artists WHERE track_id = ? AND role = 'primary' \
                 ORDER BY rowid LIMIT 1",
            )
            .bind(track_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;

            let existing: Option<i64> = match primary_artist {
                Some(artist_id) => sqlx::query_scalar(
                    "SELECT al.id FROM albums al \
                     JOIN album_artists aa ON aa.album_id = al.id \
                     WHERE al.title = ? COLLATE NOCASE AND aa.artist_id = ? \
                     ORDER BY al.id LIMIT 1",
                )
                .bind(&album_name)
                .bind(artist_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(|e| e.to_string())?,
                None => None,
            };

            let album_id: i64 = match existing {
                Some(id) => id,
                None => {
                    let release_date = metadata.year.map(|y| format!("{}-01-01", y));
                    let id: i64 = sqlx::query(
                        "INSERT INTO albums (title, release_date) VALUES (?, ?) RETURNING id",
                    )
                    .bind(&album_name)
                    .bind(release_date)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(|e| e.to_string())?
                    .get(0);
                    if let Some(artist_id) = primary_artist {
                        sqlx::query(
                            "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
                        )
                        .bind(id)
                        .bind(artist_id)
                        .execute(&mut *conn)
                        .await
                        .map_err(|e| e.to_string())?;
                    }
                    id
                }
            };

            sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ?")
                .bind(album_id)
                .bind(track_id)
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
        }
    }

    // 4. Persist an explicitly selected album cover for the track's current album.
    if let Some(ref raw_cover_art_url) = metadata.cover_art_url {
        let cover_art_url = raw_cover_art_url.trim();
        if !(cover_art_url.starts_with("https://") || cover_art_url.starts_with("http://")) {
            return Err("Album cover must use an http:// or https:// URL".to_string());
        }
        let updated = sqlx::query(
            "UPDATE albums SET cover_art_url = ? WHERE id = (SELECT album_id FROM tracks WHERE id = ?)",
        )
        .bind(cover_art_url)
        .bind(track_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to update album cover: {}", e))?;
        if updated.rows_affected() == 0 {
            return Err("Track has no album to receive cover art".to_string());
        }
    }

    // Corrección a mano: queda lo que había y lo que la persona puso.
    let after = manual_fields(conn, track_id).await?;
    if after != before {
        crate::services::decision_log::record(
            conn,
            "manual_edit",
            track_id,
            "corrected",
            &serde_json::json!({ "before": before, "after": after }),
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[tauri::command]
pub async fn update_track_metadata(
    state: State<'_, AppState>,
    track_id: i64,
    metadata: UpdateTrackMetadata,
) -> Result<LibraryTrack, String> {
    tracing::info!("Updating metadata for track {}: {:?}", track_id, metadata);

    if !has_metadata_updates(&metadata) {
        return get_track_details(&state.db, track_id)
            .await
            .map_err(|e| e.to_string());
    }

    let mut tx = state
        .db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    apply_track_metadata_update(&mut tx, track_id, &metadata).await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit changes: {}", e))?;

    // Title, artist and album are the identity the lyrics cascade resolves
    // against; any of them changing makes a previous `not_found` stale. The
    // cache is derived data, so a failure to invalidate is logged, never an
    // error that would report the metadata save as failed after committing it.
    if let Err(error) =
        crate::services::lyrics_negative_cache::clear_for_track(&state.db, track_id).await
    {
        tracing::warn!(
            track_id,
            error = %error,
            "no se pudo invalidar la caché negativa de letras tras editar metadatos"
        );
    }

    // Return updated track
    get_track_details(&state.db, track_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn batch_update_track_metadata(
    state: State<'_, AppState>,
    items: Vec<BatchTrackMetadataUpdate>,
) -> Result<BatchMetadataUpdateResult, String> {
    tracing::info!("Batch updating metadata for {} tracks", items.len());
    batch_update_track_metadata_with_pool(&state.db, items).await
}

/// Core implementation of `batch_update_track_metadata` against a `SqlitePool`.
pub async fn batch_update_track_metadata_with_pool(
    db: &sqlx::SqlitePool,
    items: Vec<BatchTrackMetadataUpdate>,
) -> Result<BatchMetadataUpdateResult, String> {
    if !items
        .iter()
        .any(|item| has_metadata_updates(&item.metadata))
    {
        return Ok(BatchMetadataUpdateResult {
            updated: 0,
            failed: 0,
            errors: Vec::new(),
        });
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let mut updated = 0usize;
    let mut errors = Vec::new();
    let mut modified_track_ids = Vec::new();

    for item in items {
        if !has_metadata_updates(&item.metadata) {
            continue;
        }

        let mut sp = tx
            .begin()
            .await
            .map_err(|e| format!("Failed to start savepoint: {}", e))?;

        match apply_track_metadata_update(&mut sp, item.track_id, &item.metadata).await {
            Ok(()) => {
                sp.commit()
                    .await
                    .map_err(|e| format!("Failed to release savepoint: {}", e))?;
                updated += 1;
                modified_track_ids.push(item.track_id);
            }
            Err(error) => {
                if let Err(rb_error) = sp.rollback().await {
                    tracing::warn!(
                        track_id = item.track_id,
                        error = %rb_error,
                        "no se pudo revertir el savepoint tras error de metadatos"
                    );
                }
                errors.push(BatchTrackMetadataError {
                    track_id: item.track_id,
                    error,
                });
            }
        }
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit changes: {}", e))?;

    if !modified_track_ids.is_empty() {
        if let Err(error) =
            crate::services::lyrics_negative_cache::clear_for_tracks(db, &modified_track_ids).await
        {
            tracing::warn!(
                count = modified_track_ids.len(),
                error = %error,
                "no se pudo invalidar la caché negativa de letras tras editar metadatos en lote"
            );
        }
    }

    Ok(BatchMetadataUpdateResult {
        updated,
        failed: errors.len(),
        errors,
    })
}

/// Aggregated metadata coverage together with lossless/hi-res counts folded
/// into the single `tracks LEFT JOIN albums` scan for `get_dashboard_snapshot`.
#[derive(Debug)]
pub struct MetadataStatsWithAudioQuality {
    pub metadata: MetadataStats,
    pub tracks_lossless: i64,
    pub tracks_hires: i64,
}

/// SQL for `metadata_stats_with_audio_quality` given a `metadata_score`
/// expression over `tracks t` and `albums al`. Exposed for `EXPLAIN QUERY PLAN`
/// regression tests.
pub fn metadata_stats_with_audio_quality_sql(score: &str) -> String {
    format!(
        r#"
        SELECT
            AVG({score}) as avg_score,
            COUNT(*) as total,
            COUNT(CASE WHEN t.isrc IS NOT NULL AND t.isrc != '' THEN 1 END) as with_isrc,
            COUNT(CASE WHEN t.musicbrainz_id IS NOT NULL AND t.musicbrainz_id NOT IN ('NOT_FOUND', 'MISMATCH') THEN 1 END) as with_mbid,
            COUNT(t.album_id) as with_album,
            COUNT(CASE WHEN t.release_year IS NOT NULL AND t.release_year > 0 THEN 1 END) as with_year,
            COUNT(CASE WHEN t.genre IS NOT NULL AND t.genre != '' THEN 1 END) as with_genre,
            COUNT(CASE WHEN al.cover_art_url IS NOT NULL AND al.cover_art_url != '' THEN 1 END) as with_art,
            COALESCE(SUM(CASE WHEN t.audio_quality = 'lossless' THEN 1 ELSE 0 END), 0) as tracks_lossless,
            COALESCE(SUM(CASE WHEN t.audio_quality = 'hires' THEN 1 ELSE 0 END), 0) as tracks_hires
        FROM tracks t
        LEFT JOIN albums al ON t.album_id = al.id
        "#
    )
}

#[tauri::command]
pub async fn get_metadata_stats(state: State<'_, AppState>) -> Result<MetadataStats, String> {
    tracing::info!("Fetching metadata stats");
    metadata_stats(&state.db).await
}

/// Cuerpo de `get_metadata_stats` sobre un pool, sin Tauri.
pub async fn metadata_stats(db: &sqlx::SqlitePool) -> Result<MetadataStats, String> {
    metadata_stats_with_audio_quality(db)
        .await
        .map(|stats| stats.metadata)
}

/// Computes `MetadataStats` and `tracks.audio_quality` (`lossless`, `hires`)
/// counts in a single `tracks LEFT JOIN albums` scan.
pub async fn metadata_stats_with_audio_quality(
    db: &sqlx::SqlitePool,
) -> Result<MetadataStatsWithAudioQuality, String> {
    // La media sale de la misma expresión por pista que muestra la biblioteca (#886).
    let score = crate::services::metadata_score::joined_score_sql(db).await;
    let sql = metadata_stats_with_audio_quality_sql(&score);
    let stats = sqlx::query(&sql)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to fetch stats: {}", e))?;

    let stats_total: i64 = stats.get("total");
    let with_isrc: i64 = stats.get("with_isrc");
    let with_mbid: i64 = stats.get("with_mbid");
    let with_album: i64 = stats.get("with_album");
    let with_year: i64 = stats.get("with_year");
    let with_genre: i64 = stats.get("with_genre");
    let with_art: i64 = stats.get("with_art");
    let tracks_lossless: i64 = stats.get("tracks_lossless");
    let tracks_hires: i64 = stats.get("tracks_hires");

    // Sin pistas, `AVG` da NULL.
    let avg: f64 = stats.get::<Option<f64>, _>("avg_score").unwrap_or(0.0);

    Ok(MetadataStatsWithAudioQuality {
        metadata: MetadataStats {
            total_tracks: stats_total,
            with_isrc,
            with_musicbrainz_id: with_mbid,
            with_album,
            with_year,
            with_genre,
            with_art,
            average_completeness: avg,
        },
        tracks_lossless,
        tracks_hires,
    })
}

#[tauri::command]
pub async fn get_tracks_needing_metadata(
    state: State<'_, AppState>,
    limit: i32,
) -> Result<Vec<LibraryTrack>, String> {
    let limit = limit.min(100);
    let sql = r#"
        SELECT
            t.id, t.title,
            ar.name as artist_name,
            ar.id as artist_id,
            al.title as album_name,
            t.album_id,
            t.duration_ms,
            t.isrc,
            -- Same row shape as `get_library`: the editor reads all of it and
            -- «Save Changes» writes it back to the file.
            (SELECT GROUP_CONCAT(DISTINCT s.name) FROM track_sources ts_s
             JOIN services s ON s.id = ts_s.service_id WHERE ts_s.track_id = t.id) as services,
            (SELECT GROUP_CONCAT(DISTINCT s_imp.name) FROM library_entries le
             JOIN accounts acc ON acc.id = le.account_id
             JOIN services s_imp ON s_imp.id = acc.service_id
             WHERE le.track_id = t.id) as imported_from,
            COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
            (SELECT GROUP_CONCAT(DISTINCT s_av.name) FROM track_sources ts_av
             JOIN services s_av ON s_av.id = ts_av.service_id
             WHERE ts_av.track_id = t.id AND ts_av.availability_status = 'available') as available_services,
            (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
             FROM track_sources ts_all JOIN services s_all ON s_all.id = ts_all.service_id
             WHERE ts_all.track_id = t.id) as availability_summary,
            COALESCE(d.file_format, ts.format) as quality,
            CASE WHEN d.file_path IS NOT NULL THEN 'downloaded' ELSE 'not_downloaded' END as download_status,
            {metadata_score} as metadata_score,
            CAST(NULL as TEXT) as lyrics_type,
            al.cover_art_url,
            CAST(NULL as TEXT) as spotify_track_id,
            t.track_number,
            t.disc_number,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            t.explicit,
            t.is_favorite,
            t.favorite_at,
            t.musicbrainz_id,
            (SELECT a_al.name FROM album_artists aa_al
             JOIN artists a_al ON a_al.id = aa_al.artist_id
             WHERE aa_al.album_id = t.album_id
             ORDER BY aa_al.is_primary DESC, aa_al.rowid LIMIT 1) as album_artist_name,
            t.subgenre,
            t.record_label,
            (SELECT GROUP_CONCAT(a_cr.name, ', ') FROM track_credits tc_cr
             JOIN artists a_cr ON a_cr.id = tc_cr.artist_id
             WHERE tc_cr.track_id = t.id AND tc_cr.role = 'composer') as composer,
            al.upc as album_upc,
            COALESCE(al.musicbrainz_id, d.musicbrainz_release_id) as album_musicbrainz_id,
            t.energy,
            t.danceability,
            t.valence,
            d.file_path,
            d.file_format as file_format,
            d.file_size_bytes as file_size_bytes,
            d.bit_depth as file_bit_depth,
            d.sample_rate as file_sample_rate,
            t.display_title,
            COALESCE(t.source_title, t.title) as source_title,
            COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator
        FROM tracks t
        LEFT JOIN albums al ON t.album_id = al.id
        -- PL-01: el artista principal es 'primary' (import) o 'main' (antiguo).
        LEFT JOIN track_artists ta ON ta.rowid = (
            SELECT ta2.rowid FROM track_artists ta2
            WHERE ta2.track_id = t.id AND ta2.role IN ('primary', 'main')
            ORDER BY ta2.role = 'primary' DESC, ta2.rowid LIMIT 1)
        LEFT JOIN artists ar ON ta.artist_id = ar.id
        LEFT JOIN track_sources ts ON t.id = ts.track_id
        LEFT JOIN downloads d ON d.track_id = t.id AND d.missing_since IS NULL
        WHERE (t.musicbrainz_id IS NULL OR t.musicbrainz_id = 'NOT_FOUND')
        GROUP BY t.id
        ORDER BY t.id DESC
        LIMIT ?
        "#
    .replace(
        "{metadata_score}",
        &crate::services::metadata_score::joined_score_sql(&state.db).await,
    );
    let mut tracks = sqlx::query_as::<_, LibraryTrack>(&sql)
        .bind(limit)
        .fetch_all(&state.db)
        .await
        .map_err(|e| format!("Failed to fetch tracks: {}", e))?;

    crate::commands::library::verify_page_files(&mut tracks).await?;
    Ok(tracks)
}

#[tauri::command]
pub async fn match_musicbrainz(
    state: State<'_, AppState>,
    params: MetadataSearchParams,
) -> Result<Vec<MetadataMatch>, String> {
    let client = crate::services::musicbrainz::MusicBrainzClient::with_db(state.db.clone());

    // Use title and artist for search
    let results = client
        .search_recordings(&params.title, &params.artist, params.album.as_deref(), 5)
        .await
        .map_err(|e| e.to_string())?;

    let mut matches: Vec<MetadataMatch> = results
        .into_iter()
        .map(|r| {
            let artist_credit = r.artist_credit.clone().unwrap_or_default();
            let artist_name = artist_credit
                .first()
                .map(|ac| ac.name.clone())
                .unwrap_or_default();

            // PL-06: la versión que coincide con el álbum buscado, si la hay.
            let release = r.releases.as_ref().and_then(|rels| {
                params
                    .album
                    .as_deref()
                    .and_then(|album| {
                        rels.iter().find(|rel| {
                            normalizar_para_puntuar(&rel.title) == normalizar_para_puntuar(album)
                        })
                    })
                    .or_else(|| rels.first())
            });
            let album_title = release.map(|rel| rel.title.clone());
            let release_date = release
                .and_then(|rel| rel.date.clone())
                .filter(|d| !d.is_empty());
            let score =
                puntuar_coincidencia(&params, &r.title, &artist_name, album_title.as_deref());

            MetadataMatch {
                recording_id: r.id,
                title: r.title,
                artist: artist_name,
                album: album_title,
                release_date,
                score,
                source: "musicbrainz".to_string(),
            }
        })
        .collect();
    matches.sort_by_key(|m| std::cmp::Reverse(m.score));

    Ok(matches)
}

fn normalizar_para_puntuar(texto: &str) -> String {
    texto
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parecido 0-100 entre dos textos: proporción de palabras compartidas.
fn parecido(a: &str, b: &str) -> f64 {
    let a = normalizar_para_puntuar(a);
    let b = normalizar_para_puntuar(b);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let pa: std::collections::HashSet<&str> = a.split(' ').collect();
    let pb: std::collections::HashSet<&str> = b.split(' ').collect();
    let comunes = pa.intersection(&pb).count() as f64;
    comunes / pa.len().max(pb.len()) as f64
}

/// PL-06: puntuación real de una coincidencia frente a lo que se buscó
/// (título 60, artista 30, álbum 10). Sin álbum buscado, título 65 y artista 35.
fn puntuar_coincidencia(
    params: &MetadataSearchParams,
    titulo: &str,
    artista: &str,
    album: Option<&str>,
) -> i32 {
    let t = parecido(&params.title, titulo);
    let a = parecido(&params.artist, artista);
    let total = match params.album.as_deref().filter(|al| !al.trim().is_empty()) {
        Some(buscado) => t * 60.0 + a * 30.0 + parecido(buscado, album.unwrap_or("")) * 10.0,
        None => t * 65.0 + a * 35.0,
    };
    total.round().clamp(0.0, 100.0) as i32
}

#[tauri::command]
pub async fn apply_musicbrainz_match(
    state: State<'_, AppState>,
    track_id: i64,
    recording_id: String,
    only_if_missing: Option<bool>,
) -> Result<bool, String> {
    // PL-07: an unattended batch only fills gaps (lookup sentinels included).
    let updated = sqlx::query(
        "UPDATE tracks SET musicbrainz_id = ? WHERE id = ? AND (? = 0 \
         OR musicbrainz_id IS NULL OR TRIM(musicbrainz_id) IN ('', 'NOT_FOUND', 'MISMATCH'))",
    )
    .bind(recording_id)
    .bind(track_id)
    .bind(only_if_missing.unwrap_or(false))
    .execute(&state.db)
    .await
    .map_err(|e| format!("Failed to update track: {}", e))?;

    Ok(updated.rows_affected() > 0)
}

// ==============================================
// HELPERS
// ==============================================

async fn get_track_details(
    db: &sqlx::SqlitePool,
    track_id: i64,
) -> Result<LibraryTrack, sqlx::Error> {
    let sql = r#"
        SELECT
            t.id, t.title,
            ar.name as artist_name,
            ar.id as artist_id,
            al.title as album_name,
            t.album_id,
            t.duration_ms,
            t.isrc,
            CAST(NULL as TEXT) as services,
            -- S201 audit: these four are REQUIRED (no #[sqlx(default)]) on LibraryTrack;
            -- omitting them made live routes fail with
            -- "no column found for name: imported_from".
            CAST(NULL as TEXT) as imported_from,
            CAST(NULL as TEXT) as downloaded_from,
            CAST(NULL as TEXT) as available_services,
            CAST(NULL as TEXT) as availability_summary,
            ts.format as quality,
            CAST(NULL as TEXT) as download_status,
            {metadata_score} as metadata_score,
            CAST(NULL as TEXT) as lyrics_type,
            al.cover_art_url,
            CAST(NULL as TEXT) as spotify_track_id,
            t.track_number,
            t.disc_number,
            t.genre,
            t.bpm,
            t.musical_key,
            t.release_year,
            t.explicit,
            t.is_favorite,
            t.favorite_at,
            CAST(NULL as TEXT) as file_path
        FROM tracks t
        LEFT JOIN albums al ON t.album_id = al.id
        -- PL-01: el artista principal es 'primary' (import) o 'main' (antiguo).
        LEFT JOIN track_artists ta ON ta.rowid = (
            SELECT ta2.rowid FROM track_artists ta2
            WHERE ta2.track_id = t.id AND ta2.role IN ('primary', 'main')
            ORDER BY ta2.role = 'primary' DESC, ta2.rowid LIMIT 1)
        LEFT JOIN artists ar ON ta.artist_id = ar.id
        LEFT JOIN track_sources ts ON t.id = ts.track_id
        WHERE t.id = ?
        LIMIT 1
        "#
    .replace(
        "{metadata_score}",
        &crate::services::metadata_score::joined_score_sql(db).await,
    );
    let track: Option<LibraryTrack> = sqlx::query_as::<_, LibraryTrack>(&sql)
        .bind(track_id)
        .fetch_optional(db)
        .await?;

    track.ok_or(sqlx::Error::RowNotFound)
}

/// S158: Query rich non-mutating dry-run repair audit items for all corrupt Tidal downloads.
#[tauri::command]
pub async fn get_tidal_repair_dry_run(
    state: State<'_, AppState>,
) -> Result<Vec<crate::services::tidal_pipeline::DownloadRepairDryRunItem>, String> {
    crate::services::tidal_pipeline::compute_download_repair_dry_run(&state.db).await
}

/// S163: Query persistent, append-only historical audit records of applied repairs (read-only).
#[tauri::command]
pub async fn get_repair_history(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<syncify_core_domain::repair::RepairHistoryRecord>, String> {
    crate::services::repair_history::fetch_repair_history(&state.db, limit, offset).await
}

/// S165: Read-only audit across 16 categories of catalog and physical consistency.
#[tauri::command]
pub async fn audit_catalog_identity(
    state: State<'_, AppState>,
) -> Result<crate::services::catalog_identity_audit::CatalogIdentityAuditReport, String> {
    crate::services::catalog_identity_audit::audit_catalog_identity(&state.db, None).await
}

/// S165: Generate a non-mutating Dry-Run plan for catalog repair.
#[tauri::command]
pub async fn plan_catalog_identity_repair(
    state: State<'_, AppState>,
) -> Result<crate::services::catalog_identity_repair::CatalogRepairPlan, String> {
    crate::services::catalog_identity_repair::plan_catalog_identity_repair(&state.db, None).await
}

/// S165: Apply catalog repair plan with strict confirmation, automatic SQLite backup, and append-only audit trail.
#[tauri::command]
pub async fn apply_catalog_identity_repair(
    state: State<'_, AppState>,
    plan: crate::services::catalog_identity_repair::CatalogRepairPlan,
    confirmed: bool,
) -> Result<crate::services::catalog_identity_repair::CatalogRepairExecutionReport, String> {
    let backup_dir = dirs::data_local_dir().map(|p| p.join("com.syncify.app").join("backups"));
    crate::services::catalog_identity_repair::apply_catalog_identity_repair(
        &state.db,
        &plan,
        confirmed,
        backup_dir.as_deref(),
    )
    .await
}

/// S143B/S159: Generate a non-mutating dry-run plan for retroactive track version
/// disambiguation repair (audio + sidecar LRC renames with SHA-256 baselines).
#[tauri::command]
pub async fn plan_disambiguation_repair(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<crate::services::disambiguation_repair::DisambiguationRepairReport, String> {
    crate::services::disambiguation_repair::plan_disambiguation_repair_with_app(
        &state.db,
        Some(&app),
    )
    .await
}

/// #885: para el cálculo del plan de reparación en curso (botón Cancel del modal).
#[tauri::command]
pub async fn cancel_disambiguation_plan() -> Result<(), String> {
    crate::services::disambiguation_repair::cancel_disambiguation_plan();
    Ok(())
}

/// #885: pide parar la ejecución de reparación en curso antes de la siguiente pista.
#[tauri::command]
pub async fn cancel_disambiguation_repair() -> Result<(), String> {
    crate::services::disambiguation_repair::cancel_disambiguation_repair();
    Ok(())
}

/// S143B/S159: Execute the disambiguation repair plan produced by
/// `plan_disambiguation_repair`: coordinated audio/LRC renames verified bit-for-bit
/// by SHA-256, atomically committed to SQLite with filesystem rollback on failure.
/// Requires explicit confirmation, mirroring `apply_catalog_identity_repair`.
#[tauri::command]
pub async fn execute_disambiguation_repair(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    plan: crate::services::disambiguation_repair::DisambiguationRepairReport,
    confirmed: bool,
) -> Result<crate::services::disambiguation_repair::DisambiguationRepairReport, String> {
    if !confirmed {
        return Err(
            "execute_disambiguation_repair: execution requires explicit confirmation (confirmed: true)"
                .to_string(),
        );
    }
    crate::services::disambiguation_repair::execute_disambiguation_repair_with_app(
        &state.db,
        plan,
        Some(&app),
    )
    .await
}

/// #716: lista, sin tocar nada, los ficheros que el fallo de #712 renombró a
/// `NN - Título [<uuid>].ext`.
#[tauri::command]
pub async fn plan_uuid_rename_revert(
    state: State<'_, AppState>,
) -> Result<crate::services::uuid_rename_revert::UuidRenameRevertReport, String> {
    crate::services::uuid_rename_revert::plan_uuid_rename_revert(&state.db).await
}

/// #716: restaura los renombrados que la persona confirmó (audio + `.lrc` hermano),
/// con baseline SHA-256 y vuelta atrás si algo falla a mitad. Exige `confirmed: true`.
#[tauri::command]
pub async fn execute_uuid_rename_revert(
    state: State<'_, AppState>,
    plan: crate::services::uuid_rename_revert::UuidRenameRevertReport,
    confirmed: bool,
) -> Result<crate::services::uuid_rename_revert::UuidRenameRevertReport, String> {
    if !confirmed {
        return Err(
            "execute_uuid_rename_revert: execution requires explicit confirmation (confirmed: true)"
                .to_string(),
        );
    }
    crate::services::uuid_rename_revert::execute_uuid_rename_revert(&state.db, plan).await
}

/// S167: Query aggregate post-crash recovery audit summary and details.
#[tauri::command]
pub async fn get_recovery_audit_summary(
    state: State<'_, AppState>,
) -> Result<syncify_core_domain::RecoveryAuditSummary, String> {
    crate::services::operation_recovery::get_recovery_audit_summary(&state.db).await
}

/// S167: Trigger manual/startup post-crash reconciliation.
#[tauri::command]
pub async fn trigger_startup_reconciliation(
    state: State<'_, AppState>,
) -> Result<syncify_core_domain::RecoveryAuditSummary, String> {
    let summary =
        crate::services::operation_recovery::reconcile_startup_operations(&state.db, None).await;
    state.storage_stats_cache.invalidate_all();
    summary
}

/// S168: Get concurrency statistics summary (contention, timeouts, active count)
#[tauri::command]
pub async fn get_concurrency_stats_summary(
    state: State<'_, AppState>,
) -> Result<syncify_core_domain::ConcurrencyStatsSummary, String> {
    Ok(state.concurrency_manager.get_stats_summary().await)
}

/// S168: Get active redacted concurrency lock hashes
#[tauri::command]
pub async fn get_active_concurrency_locks(
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    Ok(state.concurrency_manager.get_active_locks().await)
}

// ==============================================
// COVER ART BACKFILL (MusicBrainz + Cover Art Archive)
// ==============================================

/// Summary of a cover-art backfill run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverArtBackfillResult {
    pub checked: i64,
    pub updated: i64,
    pub skipped: i64,
    pub failed: i64,
}

/// Backfills `albums.cover_art_url` for albums shown without artwork.
///
/// Resolution path per affected track: ISRC → MusicBrainz recording → first
/// release with a release-group → Cover Art Archive `front-500` URL verified
/// with a HEAD request before it is persisted. Tracks without ISRC or whose
/// release group carries no front image are counted as skipped/failed so the
/// UI can report honest numbers.
#[tauri::command]
pub async fn fetch_missing_cover_art(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<CoverArtBackfillResult, String> {
    use crate::services::MusicBrainzClient;

    let limit = limit.unwrap_or(100).clamp(1, 500);
    let client = MusicBrainzClient::with_db(state.db.clone());

    // One candidate per album that currently lacks artwork.
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        r#"
        SELECT al.id,
               MAX(t.isrc) AS any_isrc
        FROM tracks t
        JOIN albums al ON al.id = t.album_id
        WHERE t.album_id IS NOT NULL
          AND (al.cover_art_url IS NULL OR al.cover_art_url = '')
        GROUP BY al.id
        LIMIT ?
        "#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to list albums missing art: {}", e))?;

    let mut result = CoverArtBackfillResult {
        checked: 0,
        updated: 0,
        skipped: 0,
        failed: 0,
    };

    for (album_id, isrc) in rows {
        result.checked += 1;
        let Some(isrc) = isrc.filter(|s| !s.trim().is_empty()) else {
            result.skipped += 1;
            continue;
        };

        let recording = match client.lookup_by_isrc(&isrc).await {
            Ok(rec) => rec,
            Err(e) => {
                tracing::warn!(
                    "Cover art backfill: MB lookup failed for ISRC {}: {}",
                    isrc,
                    e
                );
                result.failed += 1;
                continue;
            }
        };

        let rg_id = recording
            .as_ref()
            .and_then(|rec| rec.releases.as_ref())
            .and_then(|rels| rels.iter().find_map(|rel| rel.release_group.as_ref()))
            .map(|rg| rg.id.clone());

        let Some(rg_id) = rg_id else {
            result.skipped += 1;
            continue;
        };

        // Verify the CAA front image actually exists before persisting.
        let url = format!(
            "https://coverartarchive.org/release-group/{}/front-500",
            rg_id
        );
        let head = client_head_check(&url).await;
        match head {
            Ok(true) => {
                sqlx::query("UPDATE albums SET cover_art_url = ? WHERE id = ?")
                    .bind(&url)
                    .bind(album_id)
                    .execute(&state.db)
                    .await
                    .map_err(|e| format!("Failed to update album cover: {}", e))?;
                result.updated += 1;
            }
            Ok(false) => result.skipped += 1,
            Err(e) => {
                tracing::warn!("Cover art backfill: HEAD check failed for {}: {}", url, e);
                result.failed += 1;
            }
        }
    }

    tracing::info!(
        "fetch_missing_cover_art: checked={} updated={} skipped={} failed={}",
        result.checked,
        result.updated,
        result.skipped,
        result.failed
    );
    Ok(result)
}

/// Lightweight HEAD probe against Cover Art Archive (follows redirects).
async fn client_head_check(url: &str) -> Result<bool, String> {
    let client = crate::download::http_client::create_http_client();
    let response = client
        .head(url)
        .header("User-Agent", "Syncify/1.0 (cover art backfill)")
        .send()
        .await
        .map_err(|e| format!("CAA request failed: {}", e))?;
    Ok(response.status().is_success())
}

/// Reconcile physical FLAC Vorbis comments (MUSICBRAINZ_TRACKID) with SQLite `tracks.musicbrainz_id` (TASK-84).
#[tauri::command]
pub async fn reconcile_musicbrainz_tags(
    state: State<'_, AppState>,
    path_override: Option<String>,
) -> Result<crate::services::musicbrainz::MusicBrainzTagReconciliationReport, String> {
    let p = path_override.as_deref().map(std::path::Path::new);
    crate::services::musicbrainz::reconcile_musicbrainz_from_physical_flacs(&state.db, p).await
}

/// Revisiones de contradicciones de metadatos (`metadata_reviews`, 0126).
/// Sin `status` solo devuelve las pendientes.
pub async fn list_metadata_reviews_core(
    db: &crate::db::DbPool,
    status: Option<&str>,
    track_id: Option<i64>,
) -> Result<Vec<MetadataReview>, String> {
    let filter = match status {
        Some(value) => ReviewStatusFilter::parse(value)?,
        None => ReviewStatusFilter::Pending,
    };
    metadata_review::list_reviews(db, filter, track_id).await
}

/// Cierra el lote de revisiones y aplica al catálogo los valores aceptados.
pub async fn resolve_metadata_reviews_core(
    db: &crate::db::DbPool,
    decisions: &[MetadataReviewDecision],
) -> Result<Vec<ResolvedReview>, String> {
    let parsed = decisions
        .iter()
        .map(|decision| {
            Ok((
                decision.review_id,
                MetadataResolution::parse(&decision.resolution)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("metadata review resolve connection failed: {e}"))?;
    metadata_review::resolve_reviews(&mut conn, &parsed).await
}

/// Lista revisiones de contradicciones; `status` es `pending`, `closed` o
/// `all`, y `trackId` acota a una pista. Leer no decide nada.
#[tauri::command]
pub async fn list_metadata_reviews(
    state: State<'_, AppState>,
    status: Option<String>,
    track_id: Option<i64>,
) -> Result<Vec<MetadataReview>, String> {
    list_metadata_reviews_core(&state.db, status.as_deref(), track_id).await
}

/// Cierra revisiones con `keep_local`, `accept_provider` o `dismiss`.
/// `accept_provider` escribe el valor elegido en el catálogo y la fila de la
/// revisión queda como rastro (`resolved_value`, `resolved_at`). El lote es
/// todo o nada.
#[tauri::command]
pub async fn resolve_metadata_reviews(
    state: State<'_, AppState>,
    decisions: Vec<MetadataReviewDecision>,
) -> Result<Vec<ResolvedReview>, String> {
    resolve_metadata_reviews_core(&state.db, &decisions).await
}

#[cfg(test)]
mod tests {
    use super::{
        artista_de_edicion, columna_vaciable, puntuar_coincidencia, ArtistaDeEdicion,
        MetadataSearchParams,
    };

    fn busqueda(title: &str, artist: &str, album: Option<&str>) -> MetadataSearchParams {
        MetadataSearchParams {
            title: title.into(),
            artist: artist.into(),
            album: album.map(Into::into),
            _duration_ms: None,
            _isrc: None,
        }
    }

    /// PL-06: la puntuación mide el parecido con lo buscado; ya no es 90 fijo.
    #[test]
    fn la_puntuacion_de_musicbrainz_mide_el_parecido() {
        let q = busqueda("Bohemian Rhapsody", "Queen", Some("A Night at the Opera"));
        let exacta = puntuar_coincidencia(
            &q,
            "Bohemian Rhapsody",
            "Queen",
            Some("A Night at the Opera"),
        );
        let otro_album =
            puntuar_coincidencia(&q, "Bohemian Rhapsody", "Queen", Some("Greatest Hits"));
        let otra = puntuar_coincidencia(&q, "Under Pressure", "Queen & David Bowie", None);
        assert_eq!(exacta, 100);
        assert_eq!(otro_album, 90);
        assert!(otra < otro_album && otra < 50, "{otra}");
    }

    /// PL-18: solo se vacían columnas conocidas del editor.
    #[test]
    fn solo_se_vacian_campos_del_editor() {
        assert_eq!(columna_vaciable("year"), Some("release_year"));
        assert_eq!(columna_vaciable("mbTrackId"), Some("musicbrainz_id"));
        assert_eq!(columna_vaciable("title"), None);
    }

    /// Un campo vacío no crea un artista y un nombre que el esquema rechaza se
    /// explica antes de tocar la base (antes el vacío abortaba dentro del
    /// trigger de la migración 0079 y bloqueaba cualquier edición).
    #[test]
    fn un_artista_de_edicion_se_valida_antes_de_tocar_la_base() {
        let cases: &[(&str, Result<ArtistaDeEdicion, &str>)] = &[
            ("", Ok(ArtistaDeEdicion::SinCambios)),
            ("   ", Ok(ArtistaDeEdicion::SinCambios)),
            ("Unknown Artist", Err("\"Unknown Artist\"")),
            ("Unknown", Err("Unknown")),
        ];
        for (input, expected) in cases {
            match (artista_de_edicion(input), expected) {
                (Ok(got), Ok(want)) => assert_eq!(&got, want, "«{input}»"),
                (Err(msg), Err(fragment)) => {
                    assert!(msg.contains(fragment), "«{input}»: motivo claro: {msg}")
                }
                (got, want) => panic!("«{input}»: esperaba {want:?}, obtuve {got:?}"),
            }
        }
    }
}
