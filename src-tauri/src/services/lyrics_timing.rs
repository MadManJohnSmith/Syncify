//! Las letras sincronizadas de una pista van a los tiempos de su fichero
//! descargado (ADR-0030). Si el recorte quita silencio del inicio, todo lo que
//! sigue suena antes, y las letras guardadas y el `.lrc` se adelantan igual (la
//! etiqueta del audio la adelanta el propio recorte). El TTML con voces de una
//! versión va siempre a los mismos tiempos que su LRC.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use sqlx::{SqliteConnection, SqlitePool};
use syncify_lyrics_domain::{shift_lrc_timestamps, shift_ttml_timestamps};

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
    sidecar: PathBuf,
}

impl PreviousTiming {
    /// Antes de descargar `track_id`: lo que diga su fila de `downloads`, esté o
    /// no el fichero todavía en su sitio.
    pub async fn of_track(db: &SqlitePool, track_id: i64) -> Result<Self, sqlx::Error> {
        let audio: Option<Option<String>> =
            sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ?")
                .bind(track_id)
                .fetch_optional(db)
                .await?;
        match audio.flatten() {
            Some(audio) => {
                let sidecar = Path::new(&audio).with_extension("lrc");
                Self::read(db, track_id, &sidecar).await
            }
            None => Ok(Self::default()),
        }
    }

    /// La descarga no terminó en entrega y queda el fichero anterior: las letras
    /// que alcanzó a guardar, a sus tiempos.
    pub async fn restore(&self, db: &SqlitePool, track_id: i64) -> Result<(), String> {
        follow_delivered_file(db, track_id, &self.sidecar, self, self.start_ms).await
    }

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
        Ok(Self {
            start_ms,
            texts,
            sidecar: sidecar.to_path_buf(),
        })
    }

    /// Lo que hay que mover `text` para llevarlo a un fichero sin `start_ms`.
    fn delta(&self, text: &str, start_ms: i64) -> i64 {
        let already = if self.texts.contains(text) {
            self.start_ms
        } else {
            0
        };
        already - start_ms
    }

    fn shift(&self, text: &str, start_ms: i64) -> String {
        shift_lrc_timestamps(text, self.delta(text, start_ms))
    }
}

fn shift_vocals(ttml: String, delta_ms: i64) -> String {
    shift_ttml_timestamps(&ttml, delta_ms).unwrap_or_else(|error| {
        tracing::warn!(%error, "Cannot move the times of a lyric with voices; it keeps the ones it had");
        ttml
    })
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
    shift_versions(&mut tx, track_id, previous, start_ms).await?;
    tx.commit().await
}

#[derive(sqlx::FromRow)]
struct Version {
    id: i64,
    provider_id: String,
    language: String,
    content: String,
    vocal_ttml: Option<String>,
    pinned: bool,
}

async fn shift_versions(
    tx: &mut SqliteConnection,
    track_id: i64,
    previous: &PreviousTiming,
    start_ms: i64,
) -> Result<(), sqlx::Error> {
    let stored: Vec<Version> = sqlx::query_as(
        "SELECT id, provider_id, language, content, vocal_ttml, pinned_at IS NOT NULL AS pinned \
         FROM lyrics_versions WHERE track_id = ? AND format = 'lrc' ORDER BY id",
    )
    .bind(track_id)
    .fetch_all(&mut *tx)
    .await?;
    // La misma letra puede estar dos veces, una a los tiempos del fichero
    // anterior y otra recién bajada: a los nuevos son una sola versión. Todo se
    // calcula sobre lo guardado antes de escribir nada.
    let mut moved: BTreeMap<(String, String, String), Vec<Version>> = BTreeMap::new();
    for mut version in stored {
        let delta = previous.delta(&version.content, start_ms);
        version.content = shift_lrc_timestamps(&version.content, delta);
        version.vocal_ttml = version.vocal_ttml.map(|ttml| shift_vocals(ttml, delta));
        let key = (
            version.provider_id.clone(),
            version.language.clone(),
            content_hash(&version.content),
        );
        moved.entry(key).or_default().push(version);
    }
    let mut kept = Vec::with_capacity(moved.len());
    for ((_, _, hash), mut twins) in moved {
        // El TTML de la observación más reciente que lo traiga.
        let vocal_ttml = twins.iter().rev().find_map(|twin| twin.vocal_ttml.clone());
        let survivor = twins.iter().position(|twin| twin.pinned).unwrap_or(0);
        let mut survivor = twins.swap_remove(survivor);
        survivor.vocal_ttml = vocal_ttml;
        for twin in twins {
            sqlx::query("DELETE FROM lyrics_versions WHERE id = ?")
                .bind(twin.id)
                .execute(&mut *tx)
                .await?;
        }
        kept.push((survivor, hash));
    }
    // Un hash provisional: el nuevo de una versión puede ser el viejo de otra.
    for (version, _) in &kept {
        sqlx::query("UPDATE lyrics_versions SET content_hash = printf('%064x', id) WHERE id = ?")
            .bind(version.id)
            .execute(&mut *tx)
            .await?;
    }
    for (version, hash) in kept {
        sqlx::query(
            "UPDATE lyrics_versions SET content = ?, content_hash = ?, vocal_ttml = ? WHERE id = ?",
        )
        .bind(version.content)
        .bind(hash)
        .bind(version.vocal_ttml)
        .bind(version.id)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Una letra de un proveedor va a los tiempos de la grabación entera: la ajusta,
/// con su TTML de voces, al fichero descargado de la pista antes de guardarla.
pub async fn fit_to_download(
    db: &SqlitePool,
    track_id: i64,
    text: &mut String,
    vocal_ttml: &mut Option<String>,
) {
    match trimmed_start_ms(db, track_id).await {
        Ok(0) => {}
        Ok(start_ms) => {
            *text = shift_lrc_timestamps(text, -start_ms);
            *vocal_ttml = vocal_ttml.take().map(|ttml| shift_vocals(ttml, -start_ms));
        }
        Err(error) => {
            tracing::warn!(track_id, %error, "Cannot read how much of the file was trimmed; the lyrics keep the provider's times");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::lyrics_versions::{
        list_versions, pin_version, record_legacy_observation,
        record_legacy_observation_with_vocals,
    };
    use syncify_lyrics_domain::VocalLyrics;

    const ORIGINAL: &str = "[00:10.00]Line";

    async fn fitted(db: &SqlitePool, text: &str) -> String {
        let mut text = text.to_string();
        fit_to_download(db, 1, &mut text, &mut None).await;
        text
    }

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

    const DUET: &str = "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
        xmlns:ttm=\"http://www.w3.org/ns/ttml#metadata\"><body><div>\
        <p begin=\"10.000\" end=\"12.000\" ttm:agent=\"v1\">Line</p>\
        <p begin=\"13.000\" end=\"14.000\" ttm:agent=\"v2\">Other</p></div></body></tt>";

    fn starts(ttml: &str) -> Vec<i64> {
        VocalLyrics::parse_ttml(ttml)
            .unwrap()
            .lines
            .iter()
            .map(|line| line.begin_ms)
            .collect()
    }

    async fn save_duet(db: &SqlitePool, text: &str, ttml: &str) -> i64 {
        record_legacy_observation_with_vocals(
            db,
            1,
            "lrclib",
            None,
            "lrc",
            Some("line"),
            text,
            false,
            Some(ttml),
        )
        .await
        .unwrap()
        .id
    }

    async fn only_version_ttml(db: &SqlitePool) -> String {
        let stored: Vec<Option<String>> =
            sqlx::query_scalar("SELECT vocal_ttml FROM lyrics_versions WHERE track_id = 1")
                .fetch_all(db)
                .await
                .unwrap();
        assert_eq!(stored.len(), 1, "one version per lyric");
        stored[0].clone().expect("the lyric keeps its voices")
    }

    /// Una pista recortada 3 s con su dueto guardado a esos tiempos.
    async fn trimmed_duet(db: &SqlitePool, file: &Path) {
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Invented song')")
            .execute(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, trimmed_start_ms) VALUES (1, ?, 3000)",
        )
        .bind(file.to_str())
        .execute(db)
        .await
        .unwrap();
        let mut text = ORIGINAL.to_string();
        let mut ttml = Some(DUET.to_string());
        fit_to_download(db, 1, &mut text, &mut ttml).await;
        save_duet(db, &text, ttml.as_deref().unwrap()).await;
    }

    /// Sin el fichero anterior, sus tiempos se saben igual por la fila.
    #[tokio::test]
    async fn a_downloaded_again_duet_is_moved_once() {
        for start_ms in [0, 3000, 5000] {
            let db = crate::db::test_migrated_memory_pool().await;
            let dir = tempfile::tempdir().unwrap();
            let audio = dir.path().join("deleted.flac");
            trimmed_duet(&db, &audio).await;
            let previous = PreviousTiming::of_track(&db, 1).await.unwrap();
            save_duet(&db, ORIGINAL, DUET).await;

            follow_delivered_file(&db, 1, &audio, &previous, start_ms)
                .await
                .unwrap();

            assert_eq!(
                starts(&only_version_ttml(&db).await),
                [10_000 - start_ms, 13_000 - start_ms],
                "trim of {start_ms} ms"
            );
        }
    }

    #[tokio::test]
    async fn joining_twin_versions_keeps_the_voices() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.flac");
        trimmed_duet(&db, &audio).await;
        let previous = PreviousTiming::of_track(&db, 1).await.unwrap();
        // La descarga vuelve a traer la letra, esta vez sin voces.
        let fresh = save(&db, "lrclib", ORIGINAL).await;
        pin_version(&db, 1, fresh).await.unwrap();

        follow_delivered_file(&db, 1, &audio, &previous, 3000)
            .await
            .unwrap();

        assert_eq!(starts(&only_version_ttml(&db).await), [7_000, 10_000]);
    }

    #[tokio::test]
    async fn a_failed_download_leaves_the_lyrics_at_the_old_files_times() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        trimmed_duet(&db, &dir.path().join("song.flac")).await;
        let previous = PreviousTiming::of_track(&db, 1).await.unwrap();
        save_duet(&db, ORIGINAL, DUET).await;

        previous.restore(&db, 1).await.unwrap();

        assert_eq!(starts(&only_version_ttml(&db).await), [7_000, 10_000]);
    }

    #[tokio::test]
    async fn a_lyric_fetched_later_fits_the_trimmed_file() {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Invented song')")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(fitted(&db, ORIGINAL).await, ORIGINAL);
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, trimmed_start_ms) VALUES (1, 'x', 3000)",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(fitted(&db, ORIGINAL).await, "[00:07.00]Line");
    }
}
