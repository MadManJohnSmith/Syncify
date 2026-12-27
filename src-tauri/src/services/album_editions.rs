//! Ediciones mezcladas por álbum (0167, `docs/features/track-browser.md`).
//!
//! La elección por álbum (una edición, mezcla o separadas) y la versión elegida
//! por hueco se guardan aparte de la biblioteca: un sync no las toca y ninguna
//! borra ficheros ni filas.
//!
//! Dos copias de ediciones distintas son la misma canción solo por ISRC, o por
//! huella acústica con título y duración (±3 s). Explícita y limpia nunca lo
//! son. Lo que no se puede confirmar va a Reviews (0115) y no se junta solo.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use sqlx::{QueryBuilder, Sqlite};

use crate::commands::full_album::{
    album_identity, base_title, local_edition_tracks, normalize, normalize_isrc_text, unmarked_key,
    FullAlbumTrack, LocalAlbumTrack, TrackVersion,
};
use crate::db::DbPool;
use crate::services::track_identity::{
    record_review_for, IdentityCandidate, IdentityRequest, REASON_CROSS_EDITION_UNCONFIRMED,
};

const DURATION_TOLERANCE_MS: i64 = 3_000;

pub const MODES: [&str; 4] = ["unified_auto", "single_edition", "mixed", "separate"];
pub const LAYOUTS: [&str; 2] = ["unified", "by_edition"];

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct EditionPreference {
    pub mode: String,
    pub base_album_id: Option<i64>,
    pub export_layout: String,
}

impl Default for EditionPreference {
    fn default() -> Self {
        Self {
            mode: "unified_auto".to_string(),
            base_album_id: None,
            export_layout: "unified".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EditionAlbum {
    pub album_id: i64,
    pub title: String,
    pub track_count: i64,
    /// El total que declaró el servicio, si lo hay.
    pub declared_tracks: i64,
    pub explicit: bool,
}

/// Una copia propia de cualquier edición del grupo.
#[derive(Debug, Clone)]
pub struct PoolTrack {
    pub track: LocalAlbumTrack,
    /// El álbum del que cuelga de verdad (la ficha puede listar pistas de una
    /// fila gemela por UPC).
    pub album_id: i64,
    pub album_title: String,
    pub fingerprint: Option<String>,
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongMatch {
    Same,
    /// Puede que sí: decide una persona.
    Doubtful,
    Different,
}

/// ¿Son `a` y `b` la misma canción? Nunca se cruza explícita con limpia.
pub fn same_song(a: &PoolTrack, b: &PoolTrack) -> SongMatch {
    if a.track.explicit != b.track.explicit {
        return SongMatch::Different;
    }
    let isrc = |t: &PoolTrack| {
        t.track
            .isrc
            .as_deref()
            .map(normalize_isrc_text)
            .filter(|s| !s.is_empty())
    };
    if isrc(a).is_some() && isrc(a) == isrc(b) {
        return SongMatch::Same;
    }
    let same_print = a.fingerprint.is_some() && a.fingerprint == b.fingerprint;
    let same_title = unmarked_key(&a.track.title) == unmarked_key(&b.track.title);
    let close = match (a.track.duration_ms, b.track.duration_ms) {
        (Some(x), Some(y)) => Some((x - y).abs() <= DURATION_TOLERANCE_MS),
        _ => None,
    };
    match (same_title, close, same_print) {
        (true, Some(true), true) => SongMatch::Same,
        (true, Some(true) | None, _) => SongMatch::Doubtful,
        (_, _, true) => SongMatch::Doubtful,
        _ => SongMatch::Different,
    }
}

/// Lo que hace falta para aplicar la elección de un álbum.
pub struct EditionContext {
    pub album_id: i64,
    pub group_key: String,
    pub preference: EditionPreference,
    pub editions: Vec<EditionAlbum>,
    /// Todas las copias propias del grupo.
    pub pool: Vec<PoolTrack>,
    /// `slot_key` → pista elegida.
    pub choices: HashMap<String, i64>,
}

fn db_error(e: sqlx::Error) -> String {
    format!("Database error reading album editions: {e}")
}

fn group_key(title: &str, artist: Option<&str>, album_id: i64) -> String {
    match artist.map(normalize).filter(|a| !a.is_empty()) {
        Some(artist) => format!("{artist}|{}", base_title(title)),
        // Sin artista no hay con qué reconocer otras ediciones.
        None => format!("album:{album_id}"),
    }
}

async fn editions_of(
    db: &DbPool,
    album_id: i64,
    title: &str,
    artist: Option<&str>,
) -> Result<Vec<EditionAlbum>, String> {
    let rows: Vec<(i64, String, i64, i64, i64)> = sqlx::query_as(
        r#"
        SELECT al.id, al.title,
               (SELECT COUNT(*) FROM tracks t WHERE t.album_id = al.id)
                 + (SELECT COUNT(*) FROM track_album_links l WHERE l.album_id = al.id),
               COALESCE(al.declared_total_tracks, 0),
               EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.explicit = 1)
        FROM albums al
        WHERE al.id = ?1 OR al.id IN (
            SELECT aa.album_id FROM album_artists aa
            JOIN artists ar ON ar.id = aa.artist_id
            WHERE LOWER(ar.name) = LOWER(?2))
        ORDER BY al.id
        "#,
    )
    .bind(album_id)
    .bind(artist.unwrap_or(""))
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let base = base_title(title);
    Ok(rows
        .into_iter()
        .filter(|row| row.0 == album_id || (row.2 > 0 && base_title(&row.1) == base))
        .map(|row| EditionAlbum {
            album_id: row.0,
            explicit: row.4 != 0
                || syncify_core_domain::library_signals::title_declares_explicit(&row.1),
            title: row.1,
            track_count: row.2,
            declared_tracks: row.3,
        })
        .collect())
}

/// Las copias propias de las ediciones del álbum, vistas desde `shown`.
async fn load_pool(db: &DbPool, shown: i64) -> Result<Vec<PoolTrack>, String> {
    let identity = album_identity(db, shown).await?;
    let local = local_edition_tracks(db, shown, &identity).await?;
    if local.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT t.id, t.album_id, al.title, NULLIF(TRIM(t.acoustid_fingerprint), ''), \
                (SELECT NULLIF(d.file_path, '') FROM downloads d \
                  WHERE d.track_id = t.id AND d.missing_since IS NULL) \
         FROM tracks t LEFT JOIN albums al ON al.id = t.album_id WHERE t.id IN (",
    );
    let mut ids = query.separated(", ");
    for track in &local {
        ids.push_bind(track.id);
    }
    query.push(")");
    type Row = (
        i64,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    let mut extra: HashMap<i64, Row> = rows.into_iter().map(|row| (row.0, row)).collect();
    Ok(local
        .into_iter()
        .filter_map(|track| {
            let (_, album_id, album_title, fingerprint, file_path) = extra.remove(&track.id)?;
            Some(PoolTrack {
                album_id: album_id.unwrap_or(track.album_id),
                album_title: album_title.unwrap_or_else(|| track.album_title.clone()),
                fingerprint,
                file_path,
                track,
            })
        })
        .collect())
}

pub async fn load_context(db: &DbPool, album_id: i64) -> Result<EditionContext, String> {
    let identity = album_identity(db, album_id).await?;
    let key = group_key(&identity.title, identity.artist.as_deref(), album_id);
    let preference: EditionPreference = sqlx::query_as(
        "SELECT mode, base_album_id, export_layout FROM album_edition_preferences \
         WHERE group_key = ?",
    )
    .bind(&key)
    .fetch_optional(db)
    .await
    .map_err(db_error)?
    .unwrap_or_default();
    let choices: Vec<(String, i64)> = sqlx::query_as(
        "SELECT slot_key, track_id FROM album_edition_track_choices WHERE group_key = ?",
    )
    .bind(&key)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let editions = editions_of(db, album_id, &identity.title, identity.artist.as_deref()).await?;
    let mut context = EditionContext {
        album_id,
        group_key: key,
        preference,
        editions,
        pool: Vec::new(),
        choices: choices.into_iter().collect(),
    };
    context.pool = load_pool(db, context.shown_album_id()).await?;
    Ok(context)
}

impl EditionContext {
    /// La edición elegida, si sigue existiendo.
    pub fn base_album_id(&self) -> Option<i64> {
        self.preference
            .base_album_id
            .filter(|id| self.editions.iter().any(|e| e.album_id == *id))
    }

    /// Álbum cuya edición se enseña al abrir este.
    pub fn shown_album_id(&self) -> i64 {
        match self.preference.mode.as_str() {
            "single_edition" => self.base_album_id().unwrap_or(self.album_id),
            _ => self.album_id,
        }
    }

    pub fn shows_one_edition(&self) -> bool {
        matches!(self.preference.mode.as_str(), "single_edition" | "separate")
    }

    /// La edición más completa; a igualdad, la explícita.
    pub fn most_complete_edition(&self) -> i64 {
        self.editions
            .iter()
            .max_by_key(|e| {
                (
                    e.declared_tracks.max(e.track_count),
                    e.explicit,
                    std::cmp::Reverse(e.album_id),
                )
            })
            .map_or(self.album_id, |e| e.album_id)
    }

    /// Copias entre las que se puede cambiar. «Separadas» no cruza ediciones.
    fn switchable(&self) -> Vec<&PoolTrack> {
        let shown = self.shown_album_id();
        self.pool
            .iter()
            .filter(|p| self.preference.mode != "separate" || p.track.album_id == shown)
            .collect()
    }

    /// Junta en cada hueco sus versiones y aplica las elegidas.
    pub fn apply(&self, rows: Vec<FullAlbumTrack>) -> Vec<FullAlbumTrack> {
        let pool = self.switchable();
        let by_id: HashMap<i64, &PoolTrack> = pool.iter().map(|p| (p.track.id, *p)).collect();
        let shown = self.shown_album_id();
        // Copias que ya son la pista de un hueco de la lista del servicio.
        let anchored: HashSet<i64> = rows
            .iter()
            .filter(|r| r.service_track_id.is_some())
            .filter_map(|r| r.library_track_id)
            .collect();

        let mut kept: Vec<FullAlbumTrack> = Vec::with_capacity(rows.len());
        let mut seen: HashMap<String, usize> = HashMap::new();
        for mut row in rows {
            let anchor = row.library_track_id.and_then(|id| by_id.get(&id).copied());
            // La copia confirmada de otra edición no se lista dos veces.
            if let Some(own) =
                anchor.filter(|p| row.service_track_id.is_none() && p.track.album_id != shown)
            {
                let duplicate = kept.iter().any(|earlier| {
                    earlier
                        .library_track_id
                        .and_then(|id| by_id.get(&id))
                        .is_some_and(|other| same_song(other, own) == SongMatch::Same)
                });
                if duplicate {
                    continue;
                }
            }
            let title = unmarked_key(&row.title);
            let count = seen.entry(title.clone()).or_insert(0);
            *count += 1;
            row.slot_key = format!("{title}#{count}");
            let versions: Vec<&PoolTrack> = pool
                .iter()
                .copied()
                .filter(|p| {
                    if Some(p.track.id) == row.library_track_id {
                        return true;
                    }
                    if anchor.is_some_and(|a| same_song(a, p) == SongMatch::Same) {
                        return true;
                    }
                    let length = match (row.duration_ms, p.track.duration_ms) {
                        (Some(x), Some(y)) => (x - y).abs() <= DURATION_TOLERANCE_MS,
                        _ => true,
                    };
                    !anchored.contains(&p.track.id)
                        && length
                        && unmarked_key(&p.track.title) == title
                })
                .collect();
            if versions.len() > 1 || (row.library_track_id.is_none() && !versions.is_empty()) {
                row.versions = versions
                    .iter()
                    .map(|p| TrackVersion {
                        track_id: p.track.id,
                        album_title: p.album_title.clone(),
                        title: p.track.title.clone(),
                        explicit: p.track.explicit,
                        duration_ms: p.track.duration_ms,
                        downloaded: p.file_path.is_some(),
                    })
                    .collect();
            }
            kept.push(row);
        }

        // Huecos que se quedaron con la copia elegida.
        let mut chosen_slots: HashMap<i64, String> = HashMap::new();
        for row in &mut kept {
            let chosen = self
                .choices
                .get(&row.slot_key)
                .filter(|id| row.versions.iter().any(|v| v.track_id == **id))
                .and_then(|id| by_id.get(id));
            let Some(own) = chosen else { continue };
            chosen_slots.insert(own.track.id, row.slot_key.clone());
            if row.library_track_id != Some(own.track.id) {
                row.library_track_id = Some(own.track.id);
                row.library_album_id = Some(own.track.album_id);
                row.library_album_title = Some(own.track.album_title.clone());
                row.matched_by = Some("choice".to_string());
                row.title = own.track.title.clone();
                row.duration_ms = own.track.duration_ms;
                row.isrc = own.track.isrc.clone();
                row.explicit = Some(own.track.explicit);
            }
        }
        // La copia elegida para un hueco no se repite en otra fila suelta.
        kept.retain(|row| {
            row.service_track_id.is_some()
                || row
                    .library_track_id
                    .and_then(|id| chosen_slots.get(&id))
                    .is_none_or(|slot| *slot == row.slot_key)
        });
        kept
    }

    /// Pares de ediciones distintas que solo una persona puede juntar. Una
    /// revisión ya cerrada no se reabre.
    pub async fn queue_doubtful_matches(&self, db: &DbPool) -> Result<usize, String> {
        if self.preference.mode == "separate" {
            return Ok(0);
        }
        let base = self
            .base_album_id()
            .unwrap_or_else(|| self.most_complete_edition());
        let mut pairs: Vec<(&PoolTrack, &PoolTrack)> = Vec::new();
        for (i, a) in self.pool.iter().enumerate() {
            for b in &self.pool[i + 1..] {
                if a.album_id != b.album_id && same_song(a, b) == SongMatch::Doubtful {
                    // Primero el que no es de la base: es el que se plegaría.
                    pairs.push(if a.album_id == base { (b, a) } else { (a, b) });
                }
            }
        }
        if pairs.is_empty() {
            return Ok(0);
        }

        let mut queued = 0;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
        // La cola identifica por ítem de proveedor: entra el lado que tenga
        // fuente; sin ninguna, las dos copias siguen separadas.
        let mut sources: HashMap<i64, (i64, String)> = HashMap::new();
        for track in &self.pool {
            let source: Option<(i64, String)> = sqlx::query_as(
                "SELECT service_id, service_track_id FROM track_sources \
                 WHERE track_id = ? ORDER BY id LIMIT 1",
            )
            .bind(track.track.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            if let Some(source) = source {
                sources.insert(track.track.id, source);
            }
        }
        let mut doubtful: HashMap<i64, Vec<&PoolTrack>> = HashMap::new();
        for (first, second) in pairs {
            let (incoming, candidate) = if sources.contains_key(&first.track.id) {
                (first, second)
            } else {
                (second, first)
            };
            doubtful
                .entry(incoming.track.id)
                .or_default()
                .push(candidate);
        }
        for incoming in &self.pool {
            let Some(partners) = doubtful.get(&incoming.track.id) else {
                continue;
            };
            let Some((service_id, service_track_id)) = sources.get(&incoming.track.id).cloned()
            else {
                continue;
            };
            let decided: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM track_identity_reviews \
                 WHERE service_id = ? AND service_track_id = ? AND reason = ?)",
            )
            .bind(service_id)
            .bind(&service_track_id)
            .bind(REASON_CROSS_EDITION_UNCONFIRMED)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            if decided {
                continue;
            }
            let artist = incoming.track.artist.as_deref().unwrap_or("");
            let request = IdentityRequest {
                service_id,
                service_track_id: &service_track_id,
                account_id: None,
                title: &incoming.track.title,
                artist,
                album: Some(&incoming.album_title),
                duration_ms: incoming.track.duration_ms,
                isrc: incoming.track.isrc.as_deref(),
                explicit: Some(incoming.track.explicit),
            };
            let candidates: Vec<IdentityCandidate> = partners
                .iter()
                .map(|p| IdentityCandidate {
                    track_id: p.track.id,
                    title: Some(p.track.title.clone()),
                    artist: p.track.artist.clone(),
                    album: Some(p.album_title.clone()),
                    duration_ms: p.track.duration_ms,
                    isrc: p.track.isrc.clone(),
                    duration_delta_ms: p
                        .track
                        .duration_ms
                        .zip(incoming.track.duration_ms)
                        .map(|(x, y)| (x - y).abs()),
                })
                .collect();
            record_review_for(
                &mut tx,
                &request,
                &candidates,
                REASON_CROSS_EDITION_UNCONFIRMED,
            )
            .await?;
            queued += 1;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(queued)
    }
}

/// Guarda la elección del álbum. No toca ningún fichero.
pub async fn save_preference(
    db: &DbPool,
    album_id: i64,
    preference: &EditionPreference,
) -> Result<(), String> {
    if !MODES.contains(&preference.mode.as_str()) {
        return Err(format!("Unknown edition mode: {}", preference.mode));
    }
    if !LAYOUTS.contains(&preference.export_layout.as_str()) {
        return Err(format!(
            "Unknown export layout: {}",
            preference.export_layout
        ));
    }
    let context = load_context(db, album_id).await?;
    let base = match preference.base_album_id {
        Some(base) if !context.editions.iter().any(|e| e.album_id == base) => {
            return Err("That edition does not belong to this album".to_string())
        }
        None if preference.mode == "single_edition" => Some(album_id),
        base => base,
    };
    sqlx::query(
        "INSERT INTO album_edition_preferences (group_key, mode, base_album_id, export_layout) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT(group_key) DO UPDATE SET mode = excluded.mode, \
             base_album_id = excluded.base_album_id, export_layout = excluded.export_layout, \
             updated_at = datetime('now')",
    )
    .bind(&context.group_key)
    .bind(&preference.mode)
    .bind(base)
    .bind(&preference.export_layout)
    .execute(db)
    .await
    .map_err(|e| format!("Database error saving the edition choice: {e}"))?;
    Ok(())
}

/// Elige (o, con `None`, suelta) la copia de un hueco. Elegir pasa el álbum a
/// «mezcla», salvo que las ediciones estén separadas.
pub async fn save_track_version(
    db: &DbPool,
    album_id: i64,
    slot_key: &str,
    track_id: Option<i64>,
) -> Result<(), String> {
    let context = load_context(db, album_id).await?;
    let save_error = |e: sqlx::Error| format!("Database error saving the track version: {e}");
    let Some(track_id) = track_id else {
        sqlx::query("DELETE FROM album_edition_track_choices WHERE group_key = ? AND slot_key = ?")
            .bind(&context.group_key)
            .bind(slot_key)
            .execute(db)
            .await
            .map_err(save_error)?;
        return Ok(());
    };
    if !context.pool.iter().any(|p| p.track.id == track_id) {
        return Err("That version is not in your library for this album".to_string());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(save_error)?;
    sqlx::query(
        "INSERT INTO album_edition_track_choices (group_key, slot_key, track_id) \
         VALUES (?, ?, ?) \
         ON CONFLICT(group_key, slot_key) DO UPDATE SET track_id = excluded.track_id, \
             updated_at = datetime('now')",
    )
    .bind(&context.group_key)
    .bind(slot_key)
    .bind(track_id)
    .execute(&mut *tx)
    .await
    .map_err(save_error)?;
    if context.preference.mode != "separate" {
        sqlx::query(
            "INSERT INTO album_edition_preferences (group_key, mode, base_album_id) \
             VALUES (?, 'mixed', ?) \
             ON CONFLICT(group_key) DO UPDATE SET mode = 'mixed', updated_at = datetime('now')",
        )
        .bind(&context.group_key)
        .bind(context.preference.base_album_id)
        .execute(&mut *tx)
        .await
        .map_err(save_error)?;
    }
    tx.commit().await.map_err(save_error)?;
    Ok(())
}
