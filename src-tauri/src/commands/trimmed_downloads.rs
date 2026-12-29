//! ADR-0030: canciones descargadas a las que se les recortó el audio. Solo las
//! encuentra; volver a descargarlas es la acción de siempre (`redownload`), que
//! conserva el fichero actual hasta que el nuevo pasa la verificación.

use std::path::Path;

use syncify_flac_writer::silence_trim::{read_flac_cut_trace, FlacCutTrace};

use super::*;

/// Cuántas se listan; el resto solo se cuenta.
const LISTED: usize = 200;

/// El recorte anterior quitaba siempre cerca de 2 s o más. Por debajo de esto la
/// diferencia puede ser redondeo de la duración del catálogo.
const MIN_MISSING_MS: i64 = 1_000;

#[derive(Debug, Serialize)]
pub struct TrimmedDownload {
    pub track_id: i64,
    pub title: String,
    pub artist: Option<String>,
    /// Lo que falta, inicio y final juntos.
    pub missing_ms: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct TrimmedDownloads {
    /// Todas las pistas afectadas, para volver a descargarlas.
    pub track_ids: Vec<i64>,
    pub listed: Vec<TrimmedDownload>,
    /// Ficheros que no se pudieron leer: no se sabe si están recortados.
    pub unreadable: u64,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    track_id: i64,
    title: String,
    artist: Option<String>,
    file_path: String,
    catalog_ms: Option<i64>,
    trimmed_start_ms: Option<i64>,
    trimmed_end_ms: Option<i64>,
}

/// Lo que le falta a un fichero según la huella del recorte anterior, o `None`
/// si no está recortado. Un inicio cortado se ve en el propio fichero. Un final
/// cortado deja una huella que también se da por azar, así que cuenta solo si
/// además el audio es más corto que en el catálogo.
fn missing_ms(trace: FlacCutTrace, catalog_ms: Option<i64>) -> Option<i64> {
    let short_by = catalog_ms.map_or(0, |catalog| catalog - trace.duration_ms);
    let end_cut = trace.ends_on_whole_block && short_by - trace.start_ms >= MIN_MISSING_MS;
    match (trace.start_ms > 0, end_cut) {
        (_, true) => Some(short_by),
        (true, false) => Some(trace.start_ms),
        (false, false) => None,
    }
}

/// Las descargas recortadas. Las posteriores a la migración 0177 llevan anotado
/// lo que se les quitó; con el recorte activo no se ofrecen, porque volverían
/// igual. A las anteriores se les mira la cabecera, sin decodificar.
pub async fn perform_find_trimmed_downloads(
    db: &crate::DbPool,
) -> Result<TrimmedDownloads, String> {
    let failed = |e: sqlx::Error| format!("Could not read the downloads: {e}");
    let trimming = crate::services::silence_trimmer::is_enabled(db)
        .await
        .map_err(failed)?;
    // Un fichero importado del disco no lo recortó Syncify ni sabría de dónde
    // volver a bajarlo. Lo que ya está en la cola se está resolviendo.
    let candidates: Vec<Candidate> = sqlx::query_as(
        "SELECT d.track_id, t.title, \
                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                 JOIN artists a ON a.id = ta.artist_id \
                 WHERE ta.track_id = t.id AND ta.role = 'primary') AS artist, \
                d.file_path, t.duration_ms AS catalog_ms, d.trimmed_start_ms, d.trimmed_end_ms \
         FROM downloads d JOIN tracks t ON t.id = d.track_id \
         WHERE d.missing_since IS NULL AND LOWER(d.file_path) LIKE '%.flac' \
           AND COALESCE(d.effective_service, d.origin_service, d.source_service_id) IS NOT NULL \
           AND (d.trimmed_start_ms IS NULL \
                OR (NOT ? AND d.trimmed_start_ms + d.trimmed_end_ms > 0)) \
           AND NOT EXISTS (SELECT 1 FROM download_queue q WHERE q.track_id = d.track_id \
                           AND q.status IN ('queued', 'downloading')) \
         ORDER BY d.file_path",
    )
    .bind(trimming)
    .fetch_all(db)
    .await
    .map_err(failed)?;

    tokio::task::spawn_blocking(move || {
        let mut found = TrimmedDownloads::default();
        for candidate in candidates {
            let recorded = candidate.trimmed_start_ms.zip(candidate.trimmed_end_ms);
            let missing = match recorded {
                Some((start, end)) => Some(start + end),
                None => match read_flac_cut_trace(Path::new(&candidate.file_path)) {
                    Ok(trace) => missing_ms(trace, candidate.catalog_ms),
                    Err(error) => {
                        tracing::debug!(track_id = candidate.track_id, %error, "Cannot tell if a download was trimmed");
                        found.unreadable += 1;
                        None
                    }
                },
            };
            let Some(missing_ms) = missing else {
                continue;
            };
            found.track_ids.push(candidate.track_id);
            if found.listed.len() < LISTED {
                found.listed.push(TrimmedDownload {
                    track_id: candidate.track_id,
                    title: candidate.title,
                    artist: candidate.artist,
                    missing_ms,
                });
            }
        }
        found
    })
    .await
    .map_err(|e| format!("Could not check the downloaded files: {e}"))
}

#[tauri::command]
pub async fn find_trimmed_downloads(
    state: State<'_, AppState>,
) -> Result<TrimmedDownloads, String> {
    perform_find_trimmed_downloads(&state.db).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(start_ms: i64, ends_on_whole_block: bool, duration_ms: i64) -> FlacCutTrace {
        FlacCutTrace {
            start_ms,
            ends_on_whole_block,
            duration_ms,
        }
    }

    #[test]
    fn a_short_file_is_trimmed_only_with_the_mark_of_the_cut() {
        assert_eq!(
            missing_ms(trace(0, true, 190_000), Some(200_000)),
            Some(10_000)
        );
        // Otra edición más corta, sin la huella: no la recortó Syncify.
        assert_eq!(missing_ms(trace(0, false, 190_000), Some(200_000)), None);
        // La huella sola puede ser azar, y sin duración no se confirma.
        assert_eq!(missing_ms(trace(0, true, 199_600), Some(200_000)), None);
        assert_eq!(missing_ms(trace(0, true, 190_000), None), None);
    }

    #[test]
    fn a_cut_start_needs_no_catalog_duration() {
        assert_eq!(missing_ms(trace(3_300, false, 190_000), None), Some(3_300));
        assert_eq!(
            missing_ms(trace(3_300, true, 190_000), Some(200_000)),
            Some(10_000)
        );
        assert_eq!(
            missing_ms(trace(3_300, true, 196_700), Some(200_000)),
            Some(3_300)
        );
    }
}
