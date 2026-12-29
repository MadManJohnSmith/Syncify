//! Las letras sincronizadas de una pista van a los tiempos de su fichero
//! descargado (ADR-0030). Si el recorte quita silencio del inicio, todo lo que
//! sigue suena antes, y las letras guardadas y el `.lrc` se adelantan igual (la
//! etiqueta del audio la adelanta el propio recorte).

use std::collections::HashSet;
use std::path::Path;

use sqlx::SqlitePool;
use syncify_lyrics_domain::shift_lrc_timestamps;

use super::lyrics_versions::content_hash;

/// Lo quitado del inicio del fichero descargado de la pista; 0 sin descarga.
async fn trimmed_start_ms(db: &SqlitePool, track_id: i64) -> Result<i64, sqlx::Error> {
    let start: Option<Option<i64>> =
        sqlx::query_scalar("SELECT trimmed_start_ms FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_optional(db)
            .await?;
    Ok(start.flatten().unwrap_or(0))
}

/// Cómo estaban las letras antes de volver a descargar la pista. Distingue las
/// que ya iban a los tiempos del fichero anterior de las que trae la descarga.
#[derive(Debug, Default)]
pub struct PreviousTiming {
    start_ms: i64,
    texts: HashSet<String>,
}

impl PreviousTiming {
    pub async fn read(db: &SqlitePool, track_id: i64, sidecar: &Path) -> Result<Self, sqlx::Error> {
        let start_ms = trimmed_start_ms(db, track_id).await?;
        if start_ms == 0 {
            // Todas van a los tiempos del original: no hay nada que distinguir.
            return Ok(Self::default());
        }
        let mut texts: HashSet<String> = sqlx::query_scalar(
            "SELECT content FROM lyrics WHERE track_id = ?1 AND format = 'lrc' \
             UNION SELECT content FROM lyrics_versions WHERE track_id = ?1 AND format = 'lrc'",
        )
        .bind(track_id)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect();
        texts.extend(tokio::fs::read_to_string(sidecar).await.ok());
        Ok(Self { start_ms, texts })
    }

    fn shift(&self, text: &str, start_ms: i64) -> String {
        let already = if self.texts.contains(text) {
            self.start_ms
        } else {
            0
        };
        shift_lrc_timestamps(text, already - start_ms)
    }
}

/// Lleva las letras guardadas y el `.lrc` de `audio` a los tiempos del fichero
/// recién entregado, al que se le quitaron `start_ms` del inicio.
pub async fn follow_delivered_file(
    db: &SqlitePool,
    track_id: i64,
    audio: &Path,
    previous: &PreviousTiming,
    start_ms: i64,
) -> Result<(), String> {
    if previous.start_ms == 0 && start_ms == 0 {
        return Ok(());
    }
    shift_stored(db, track_id, previous, start_ms)
        .await
        .map_err(|e| format!("Could not shift the stored lyrics: {e}"))?;

    let sidecar = audio.with_extension("lrc");
    let text = match tokio::fs::read_to_string(&sidecar).await {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Could not read {}: {e}", sidecar.display())),
    };
    // Un fichero nuevo, no escribir encima: la copia de seguridad de la entrega
    // anterior puede ser un enlace al mismo.
    let shifted = audio.with_extension("lrc.tmp");
    let replaced = match tokio::fs::write(&shifted, previous.shift(&text, start_ms)).await {
        Ok(()) => tokio::fs::rename(&shifted, &sidecar).await,
        Err(e) => Err(e),
    };
    replaced.map_err(|e| format!("Could not shift {}: {e}", sidecar.display()))
}

async fn shift_stored(
    db: &SqlitePool,
    track_id: i64,
    previous: &PreviousTiming,
    start_ms: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let stored: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, content FROM lyrics WHERE track_id = ? AND format = 'lrc'")
            .bind(track_id)
            .fetch_all(&mut *tx)
            .await?;
    for (id, text) in stored {
        sqlx::query("UPDATE lyrics SET content = ? WHERE id = ?")
            .bind(previous.shift(&text, start_ms))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    let versions: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT id, content, pinned_at IS NOT NULL FROM lyrics_versions \
         WHERE track_id = ? AND format = 'lrc' ORDER BY pinned_at IS NOT NULL, id",
    )
    .bind(track_id)
    .fetch_all(&mut *tx)
    .await?;
    for (id, text, pinned) in versions {
        let shifted = previous.shift(&text, start_ms);
        let hash = content_hash(&shifted);
        // La misma letra puede estar dos veces, una a los tiempos del fichero
        // anterior y otra recién bajada: a los nuevos son una sola versión.
        let twin: Option<i64> = sqlx::query_scalar(
            "SELECT o.id FROM lyrics_versions v JOIN lyrics_versions o \
             ON o.track_id = v.track_id AND o.provider_id = v.provider_id \
             AND o.language = v.language AND o.format = v.format AND o.id != v.id \
             WHERE v.id = ? AND o.content_hash = ?",
        )
        .bind(id)
        .bind(&hash)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(twin) = twin {
            sqlx::query("DELETE FROM lyrics_versions WHERE id = ?")
                .bind(if pinned { twin } else { id })
                .execute(&mut *tx)
                .await?;
            if !pinned {
                continue;
            }
        }
        sqlx::query("UPDATE lyrics_versions SET content = ?, content_hash = ? WHERE id = ?")
            .bind(&shifted)
            .bind(&hash)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// Una letra de un proveedor va a los tiempos de la grabación entera: la ajusta
/// al fichero descargado de la pista antes de guardarla.
pub async fn fit_to_download(db: &SqlitePool, track_id: i64, text: &str) -> String {
    match trimmed_start_ms(db, track_id).await {
        Ok(0) => text.to_string(),
        Ok(start_ms) => shift_lrc_timestamps(text, -start_ms),
        Err(error) => {
            tracing::warn!(track_id, %error, "Cannot read how much of the file was trimmed; the lyrics keep the provider's times");
            text.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::lyrics_versions::{list_versions, pin_version, record_legacy_observation};

    const ORIGINAL: &str = "[00:10.00]Line";

    async fn save(db: &SqlitePool, source: &str, text: &str) -> i64 {
        record_legacy_observation(db, 1, source, None, "lrc", Some("line"), text, false)
            .await
            .unwrap()
            .id
    }

    /// La pista tenía 3 s recortados y la editó el usuario; se baja otra vez,
    /// ahora entera, y el proveedor vuelve a dar su letra.
    #[tokio::test]
    async fn lyrics_of_a_trimmed_file_go_back_when_the_new_one_is_whole() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.flac");
        let sidecar = audio.with_extension("lrc");
        for sql in [
            "INSERT INTO tracks (id, title) VALUES (1, 'Invented song')",
            "INSERT INTO downloads (track_id, file_path, trimmed_start_ms) VALUES (1, 'x', 3000)",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let fetched = save(&db, "lrclib", "[00:07.00]Line").await;
        save(&db, "manual", "[00:06.50]Mine").await;
        pin_version(&db, 1, fetched).await.unwrap();
        std::fs::write(&sidecar, "[00:06.50]Mine").unwrap();
        let previous = PreviousTiming::read(&db, 1, &sidecar).await.unwrap();
        save(&db, "lrclib", ORIGINAL).await;

        follow_delivered_file(&db, 1, &audio, &previous, 0)
            .await
            .unwrap();

        let mut versions: Vec<_> = list_versions(&db, 1)
            .await
            .unwrap()
            .into_iter()
            .map(|version| {
                (
                    version.provider_id,
                    version.content,
                    version.pinned_at.is_some(),
                )
            })
            .collect();
        versions.sort();
        assert_eq!(
            versions,
            [
                ("lrclib_synced".to_string(), ORIGINAL.to_string(), true),
                ("manual".to_string(), "[00:09.50]Mine".to_string(), false),
            ]
        );
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), "[00:09.50]Mine");
    }

    #[tokio::test]
    async fn a_lyric_fetched_later_fits_the_trimmed_file() {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Invented song')")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(fit_to_download(&db, 1, ORIGINAL).await, ORIGINAL);
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, trimmed_start_ms) VALUES (1, 'x', 3000)",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(fit_to_download(&db, 1, ORIGINAL).await, "[00:07.00]Line");
    }
}
