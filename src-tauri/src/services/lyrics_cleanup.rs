//! Limpia las letras ya guardadas con las mismas reglas que las nuevas
//! (ADR-0031): sin red, en la base de datos, el `.lrc` y las etiquetas del FLAC.
//!
//! No toca una pista cuya letra activa escribió o fijó el usuario, ni un fichero
//! con un texto distinto del guardado: ese texto no es nuestro. Una letra que se
//! quedaría sin versos se deja como está y se cuenta.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;
use syncify_lyrics_domain::{
    clean_lyrics_text, fits_the_audio, last_line_start_ms, lyrics_query, repair_word_times,
    strip_lrc_timestamps, without_word_times, VocalLyrics,
};

use crate::commands::lyrics::{
    acquire_lyrics_file_guard, acquire_lyrics_path_guards, is_user_chosen_version,
    lyrics_auto_blocked, read_embedded_flac_lyrics, write_flac_lyrics_tags,
};
use crate::services::lyrics_versions::{active_version, content_hash};

/// Pistas por llamada: la interfaz repite hasta el final y enseña el avance.
pub const CLEANUP_BATCH_LIMIT: i64 = 200;

/// Resultado de un lote. `next_after` es el cursor del siguiente; `None` al acabar.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LyricsCleanupReport {
    pub checked: u64,
    pub cleaned: u64,
    pub files_updated: u64,
    /// Había algo que limpiar, pero la letra es del usuario.
    pub kept_user: u64,
    /// Solo tenía créditos o avisos: limpiarla la dejaría vacía.
    pub kept_empty: u64,
    pub failed: u64,
    pub next_after: Option<i64>,
}

#[derive(Debug, sqlx::FromRow)]
struct TrackRow {
    id: i64,
    title: String,
    artists: Option<String>,
    duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Store {
    Version,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct StoredText {
    id: i64,
    format: String,
    sync_level: Option<String>,
    content: String,
    vocal_ttml: Option<String>,
    source: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Cleaned {
    Same,
    Changed(StoredText),
    Empty,
}

struct Change {
    store: Store,
    before: StoredText,
    after: StoredText,
}

#[derive(Default)]
struct Plan {
    changes: Vec<Change>,
    empty: bool,
}

fn has_verses(text: &str) -> bool {
    strip_lrc_timestamps(text)
        .lines()
        .any(|line| !line.to_ascii_lowercase().starts_with("[offset:"))
}

/// Aplica el saneado a una letra guardada. `fits` dice si un inicio de línea, en
/// ms, cabe en el audio.
fn clean_stored(
    stored: &StoredText,
    title: &str,
    artist: &str,
    fits: impl Fn(i64) -> bool,
) -> Cleaned {
    let mut after = stored.clone();
    let mut vocals = None;
    let ttml = match stored.format.as_str() {
        "ttml" => Some(stored.content.as_str()),
        _ => stored.vocal_ttml.as_deref(),
    };
    if let Some(before) = ttml.and_then(|ttml| VocalLyrics::parse_ttml(ttml).ok()) {
        let mut cleaned = before.clone();
        cleaned.clean(title, artist);
        if cleaned != before {
            let ttml = cleaned.to_ttml();
            if stored.format == "ttml" {
                after.content = ttml;
            } else {
                after.vocal_ttml = Some(ttml);
            }
        }
        vocals = Some(cleaned);
    }
    match stored.format.as_str() {
        "ttml" => {
            if vocals.is_some_and(|vocals| vocals.lines.is_empty()) {
                return Cleaned::Empty;
            }
        }
        "lrc" => {
            let (text, check) =
                repair_word_times(&clean_lyrics_text(&after.content, title, artist));
            after.content = text;
            if check.is_unreliable() {
                after.content = without_word_times(&after.content);
                after.sync_level = Some("line".to_string());
            }
            // Los tiempos son de otra grabación: queda el texto. Con un crédito
            // obligatorio no se puede, porque viaja en el TTML.
            let owes_credit = vocals.is_some_and(|vocals| vocals.credit.is_some());
            if !owes_credit && last_line_start_ms(&after.content).is_some_and(|at| !fits(at)) {
                after.content = strip_lrc_timestamps(&after.content);
                after.format = "plain".to_string();
                after.sync_level = Some("none".to_string());
                after.vocal_ttml = None;
            }
        }
        "plain" => after.content = clean_lyrics_text(&after.content, title, artist),
        _ => return Cleaned::Same,
    }
    if after == *stored {
        Cleaned::Same
    } else if has_verses(&after.content) {
        Cleaned::Changed(after)
    } else {
        Cleaned::Empty
    }
}

/// Duración según el propio FLAC; la de la base de datos puede ser de otra
/// edición.
fn flac_duration_sec(path: &Path) -> Option<f64> {
    let tag = metaflac::Tag::read_from_path(path).ok()?;
    let info = tag.get_streaminfo()?;
    (info.sample_rate > 0 && info.total_samples > 0)
        .then(|| info.total_samples as f64 / f64::from(info.sample_rate))
}

fn is_flac(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("flac"))
}

async fn track_files(db: &SqlitePool, track_id: i64) -> Result<Vec<PathBuf>, String> {
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT file_path FROM downloads WHERE track_id = ? AND file_path IS NOT NULL",
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics cleanup could not read the files: {e}"))?;
    Ok(paths
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .collect())
}

async fn plan_track(db: &SqlitePool, track: &TrackRow, files: &[PathBuf]) -> Result<Plan, String> {
    let query = lyrics_query(track.artists.as_deref().unwrap_or_default(), &track.title);
    let known_sec = track.duration_ms.unwrap_or(0) as f64 / 1000.0;
    // El FLAC solo se abre si la letra no cabe en la duración conocida.
    let fits = |last_start_ms: i64| {
        fits_the_audio(last_start_ms, known_sec)
            || files
                .iter()
                .filter_map(|path| flac_duration_sec(path))
                .any(|duration| fits_the_audio(last_start_ms, duration))
    };

    let mut plan = Plan::default();
    for (store, sql) in [
        (
            Store::Version,
            "SELECT id, format, sync_level, content, vocal_ttml, provider_id AS source \
             FROM lyrics_versions WHERE track_id = ?",
        ),
        (
            Store::Legacy,
            "SELECT id, lower(trim(format)) AS format, sync_level, content, \
                    NULL AS vocal_ttml, source \
             FROM lyrics WHERE track_id = ? AND content IS NOT NULL",
        ),
    ] {
        let rows: Vec<StoredText> = sqlx::query_as(sql)
            .bind(track.id)
            .fetch_all(db)
            .await
            .map_err(|e| format!("lyrics cleanup could not read the lyrics: {e}"))?;
        for before in rows {
            // Una versión escrita a mano que ahora no es la activa tampoco se toca.
            if matches!(before.source.as_deref(), Some("manual" | "manual_import")) {
                continue;
            }
            match clean_stored(&before, &query.title, &query.artist, fits) {
                Cleaned::Same => {}
                Cleaned::Empty => plan.empty = true,
                Cleaned::Changed(after) => {
                    // El usuario borró ese formato: no vuelve por esta vía.
                    if after.format != before.format
                        && lyrics_auto_blocked(db, track.id, &after.format).await?
                    {
                        continue;
                    }
                    plan.changes.push(Change {
                        store,
                        before,
                        after,
                    });
                }
            }
        }
    }
    Ok(plan)
}

/// El texto guardado es el que lleva el fichero. La copia plana de la etiqueta se
/// escribió sin su cabecera ([`syncify_lyrics_domain::strip_lyrics_header`]).
fn is_on_disk(stored: &str, on_disk: &str) -> bool {
    let on_disk = on_disk.trim();
    stored.trim() == on_disk || syncify_lyrics_domain::strip_lyrics_header(stored).trim() == on_disk
}

/// Limpia el `.lrc` y las etiquetas que llevan el texto guardado.
async fn clean_files(files: &[PathBuf], changes: &[Change]) -> Result<u64, String> {
    let mut updated = 0;
    for path in files {
        let sidecar = path.with_extension("lrc");
        match tokio::fs::read_to_string(&sidecar).await {
            Ok(on_disk) => {
                let change = changes
                    .iter()
                    .find(|change| is_on_disk(&change.before.content, &on_disk));
                if let Some(change) = change {
                    // Un `.lrc` sin tiempos no lo entiende ningún reproductor; el
                    // texto sigue en la base de datos y en la etiqueta.
                    let written = if change.after.format == "lrc" {
                        let target = sidecar.clone();
                        let content = change.after.content.clone();
                        tokio::task::spawn_blocking(move || {
                            crate::download::promotion::write_bytes_atomic_blocking(
                                &target,
                                content.as_bytes(),
                            )
                        })
                        .await
                        .map_err(|e| format!("{}: {e}", sidecar.display()))?
                    } else {
                        tokio::fs::remove_file(&sidecar).await
                    };
                    written.map_err(|e| format!("{}: {e}", sidecar.display()))?;
                    updated += 1;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", sidecar.display())),
        }

        if !is_flac(path) {
            continue;
        }
        let texts: Vec<(String, String, String)> = changes
            .iter()
            .map(|change| {
                (
                    change.before.content.clone(),
                    change.after.format.clone(),
                    change.after.content.clone(),
                )
            })
            .collect();
        let flac = path.clone();
        updated += crate::download::file_io::run_flac_write_blocking(move || {
            let Some((on_disk, _)) = read_embedded_flac_lyrics(&flac) else {
                return Ok(0);
            };
            let Some((_, format, content)) = texts
                .iter()
                .find(|(before, ..)| is_on_disk(before, &on_disk))
            else {
                return Ok(0);
            };
            write_flac_lyrics_tags(&flac, format, content)?;
            Ok(1)
        })
        .await?;
    }
    Ok(updated)
}

async fn save_changes(db: &SqlitePool, changes: &[Change]) -> Result<(), String> {
    let failed = |e: sqlx::Error| format!("lyrics cleanup could not be saved: {e}");
    let mut tx = db.begin().await.map_err(failed)?;
    for Change {
        store,
        before,
        after,
    } in changes
    {
        match store {
            Store::Version => {
                let hash = content_hash(&after.content);
                // La misma Fuente pudo guardar ya la versión limpia: entonces sobra
                // la sucia, y la buena hereda lo que supiera la otra.
                sqlx::query(
                    "UPDATE lyrics_versions AS kept SET \
                         embedded_in_file = MAX(kept.embedded_in_file, dirty.embedded_in_file), \
                         vocal_ttml = COALESCE(kept.vocal_ttml, ?) \
                     FROM lyrics_versions AS dirty \
                     WHERE dirty.id = ? AND kept.id <> dirty.id \
                       AND kept.track_id = dirty.track_id \
                       AND kept.provider_id = dirty.provider_id \
                       AND kept.language = dirty.language \
                       AND kept.format = ? AND kept.content_hash = ?",
                )
                .bind(&after.vocal_ttml)
                .bind(before.id)
                .bind(&after.format)
                .bind(&hash)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
                let updated = sqlx::query(
                    "UPDATE OR IGNORE lyrics_versions SET \
                         content = ?, content_hash = ?, format = ?, sync_level = ?, vocal_ttml = ? \
                     WHERE id = ?",
                )
                .bind(&after.content)
                .bind(&hash)
                .bind(&after.format)
                .bind(after.sync_level.as_deref().unwrap_or("none"))
                .bind(&after.vocal_ttml)
                .bind(before.id)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
                if updated.rows_affected() == 0 {
                    sqlx::query("DELETE FROM lyrics_versions WHERE id = ?")
                        .bind(before.id)
                        .execute(&mut *tx)
                        .await
                        .map_err(failed)?;
                }
            }
            Store::Legacy => {
                let updated = sqlx::query(
                    "UPDATE OR IGNORE lyrics SET content = ?, format = ?, sync_level = ? \
                     WHERE id = ?",
                )
                .bind(&after.content)
                .bind(&after.format)
                .bind(&after.sync_level)
                .bind(before.id)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
                // Ya había una letra plana de esta pista. La de tiempos ajenos solo
                // sobra si dice lo mismo; si no, se queda limpia: su `.lrc` ya no
                // está y este es el texto que se conserva.
                if updated.rows_affected() == 0 {
                    let removed = sqlx::query(
                        "DELETE FROM lyrics WHERE id = ?1 AND EXISTS ( \
                             SELECT 1 FROM lyrics AS kept WHERE kept.id <> ?1 \
                               AND kept.track_id = lyrics.track_id AND kept.format = ?2 \
                               AND TRIM(kept.content) = TRIM(?3))",
                    )
                    .bind(before.id)
                    .bind(&after.format)
                    .bind(&after.content)
                    .execute(&mut *tx)
                    .await
                    .map_err(failed)?;
                    if removed.rows_affected() == 0 {
                        sqlx::query(
                            "UPDATE lyrics SET content = ?, sync_level = 'none' WHERE id = ?",
                        )
                        .bind(&after.content)
                        .bind(before.id)
                        .execute(&mut *tx)
                        .await
                        .map_err(failed)?;
                    }
                }
            }
        }
    }
    tx.commit().await.map_err(failed)
}

/// El ledger describe los ficheros reescritos (tamaño y hash).
async fn refresh_fingerprints(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, file_path FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to read the downloads of track #{track_id}: {e}"))?;
    for (download_id, path) in rows {
        crate::services::enriched_file_tags::refresh_file_fingerprint(
            db,
            download_id,
            Path::new(&path),
        )
        .await;
    }
    Ok(())
}

async fn clean_track(
    db: &SqlitePool,
    track: &TrackRow,
    report: &mut LyricsCleanupReport,
) -> Result<(), String> {
    let files = track_files(db, track.id).await?;
    let plan = plan_track(db, track, &files).await?;
    if plan.changes.is_empty() {
        report.kept_empty += u64::from(plan.empty);
        return Ok(());
    }

    let paths: Vec<String> = files
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let _track_guard =
        acquire_lyrics_file_guard(Some(track.id), None, "clean_stored_lyrics").await?;
    let _path_guard = acquire_lyrics_path_guards(&paths, "clean_stored_lyrics").await?;
    // Con la pista ya reservada se vuelve a leer: pudo cambiar mientras tanto.
    if active_version(db, track.id)
        .await?
        .as_ref()
        .is_some_and(is_user_chosen_version)
    {
        report.kept_user += 1;
        return Ok(());
    }
    let changes = plan_track(db, track, &files).await?.changes;
    // Primero los ficheros: si uno falla, la base de datos sigue sucia y la
    // próxima pasada lo vuelve a intentar.
    let files_updated = clean_files(&files, &changes).await?;
    report.files_updated += files_updated;
    if files_updated > 0 {
        refresh_fingerprints(db, track.id).await?;
    }
    save_changes(db, &changes).await?;
    report.cleaned += u64::from(!changes.is_empty());
    Ok(())
}

/// Limpia hasta `limit` pistas con letra, desde la siguiente a `after`.
pub async fn clean_batch(
    db: &SqlitePool,
    after: i64,
    limit: i64,
) -> Result<LyricsCleanupReport, String> {
    let limit = limit.clamp(1, CLEANUP_BATCH_LIMIT);
    let tracks: Vec<TrackRow> = sqlx::query_as(
        "SELECT t.id, t.title, t.duration_ms, \
                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                 JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id) AS artists \
         FROM tracks t \
         WHERE t.id > ?1 AND (EXISTS (SELECT 1 FROM lyrics l WHERE l.track_id = t.id) \
                OR EXISTS (SELECT 1 FROM lyrics_versions v WHERE v.track_id = t.id)) \
         ORDER BY t.id LIMIT ?2",
    )
    .bind(after)
    .bind(limit)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics cleanup could not list the tracks: {e}"))?;

    let mut report = LyricsCleanupReport {
        next_after: tracks
            .last()
            .filter(|_| tracks.len() as i64 == limit)
            .map(|track| track.id),
        ..Default::default()
    };
    for track in &tracks {
        report.checked += 1;
        if let Err(error) = clean_track(db, track, &mut report).await {
            tracing::warn!(track_id = track.id, %error, "stored lyrics could not be cleaned");
            report.failed += 1;
        }
    }
    Ok(report)
}
