//! #891: el fichero bueno que ya había cuando se vuelve a descargar una pista.
//!
//! Las rutas de descarga promueven encima del fichero anterior y el gate
//! verifica después (D05): si rechazaba la entrega, la cuarentena se llevaba el
//! fichero nuevo y el bueno ya no existía, ni su fila de `downloads`. Aquí se
//! guarda antes de descargar y se devuelve si la entrega no sale adelante.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use super::promotion::{copy_verified_uncancelled, move_verified_blocking};
use super::staging::StagingDir;
use crate::services::lyrics_timing::PreviousTiming;

/// Copia de seguridad de la entrega anterior de una pista. Se borra al soltarla.
#[derive(Debug)]
pub struct PreviousDelivery {
    track_id: i64,
    /// `(ruta en la biblioteca, copia guardada)`: el audio y su `.lrc`.
    files: Vec<(PathBuf, PathBuf)>,
    ledger_row: Option<LedgerRow>,
    lyrics_timing: PreviousTiming,
    _dir: StagingDir,
}

/// Fila de `downloads` como lista de columnas y de literales SQL.
#[derive(Debug)]
struct LedgerRow {
    columns: String,
    values: String,
}

impl PreviousDelivery {
    /// `None` si la pista no tiene un fichero en disco o no se pudo guardar.
    pub async fn protect(db: &SqlitePool, library_root: &Path, track_id: i64) -> Option<Self> {
        let audio: Option<String> =
            sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ?")
                .bind(track_id)
                .fetch_optional(db)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(track_id, %error, "Cannot look up the previous file of a track");
                    None
                });
        let audio = PathBuf::from(audio?);
        if !tokio::fs::try_exists(&audio).await.unwrap_or(false) {
            return None;
        }
        match Self::save(db, library_root, track_id, audio).await {
            Ok(previous) => Some(previous),
            Err(error) => {
                tracing::warn!(track_id, error = %format!("{error:#}"), "The previous file of a track could not be set aside before downloading it again");
                None
            }
        }
    }

    async fn save(
        db: &SqlitePool,
        library_root: &Path,
        track_id: i64,
        audio: PathBuf,
    ) -> anyhow::Result<Self> {
        let ledger_row = LedgerRow::read(db, track_id).await?;
        let lyrics_timing =
            PreviousTiming::read(db, track_id, &audio.with_extension("lrc")).await?;
        let dir = StagingDir::create(library_root, "previous").await?;
        let target = dir.path().to_path_buf();
        let files = tokio::task::spawn_blocking(move || {
            let lyrics = audio.with_extension("lrc");
            let mut files = Vec::new();
            for (name, original) in [("audio", audio), ("lyrics", lyrics)] {
                if original.is_file() {
                    let saved = target.join(name);
                    // El enlace no ocupa ni tarda; hay volúmenes que no los admiten.
                    std::fs::hard_link(&original, &saved)
                        .or_else(|_| copy_verified_uncancelled(&original, &saved))?;
                    files.push((original, saved));
                }
            }
            anyhow::Ok(files)
        })
        .await??;
        Ok(Self {
            track_id,
            files,
            ledger_row,
            lyrics_timing,
            _dir: dir,
        })
    }

    /// Las letras que había y a qué tiempos iban.
    pub fn lyrics_timing(&self) -> &PreviousTiming {
        &self.lyrics_timing
    }

    /// Dónde estaba el audio anterior en la biblioteca.
    pub fn audio_path(&self) -> Option<String> {
        self.files
            .iter()
            .find(|(_, saved)| saved.ends_with("audio"))
            .map(|(original, _)| original.to_string_lossy().into_owned())
    }

    /// Devuelve a la biblioteca lo que ya no está en su sitio. `true` si
    /// devolvió algo.
    pub fn restore_files_blocking(&self) -> bool {
        let mut restored = false;
        for (original, saved) in &self.files {
            if original.exists() || !saved.exists() {
                continue;
            }
            let moved = original
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(anyhow::Error::from)
                .and_then(|()| move_verified_blocking(saved, original));
            match moved {
                Ok(()) => restored = true,
                Err(error) => {
                    tracing::error!(path = %original.display(), error = %format!("{error:#}"), "The previous file of a track could not be put back")
                }
            }
        }
        restored
    }

    /// Fichero y fila, tras una descarga que no terminó en entrega.
    pub async fn restore(self: std::sync::Arc<Self>, db: &SqlitePool) {
        let files = self.clone();
        if let Err(error) =
            tokio::task::spawn_blocking(move || files.restore_files_blocking()).await
        {
            tracing::error!(track_id = self.track_id, %error, "Restoring the previous file did not finish");
        }
        self.restore_ledger(db).await;
    }

    /// Repone la fila de `downloads` si la entrega rechazada se la llevó.
    pub async fn restore_ledger(&self, db: &SqlitePool) {
        let (Some(row), Some((audio, _))) = (&self.ledger_row, self.files.first()) else {
            return;
        };
        if !tokio::fs::try_exists(audio).await.unwrap_or(false) {
            return;
        }
        // Los nombres salen del esquema y los valores de `quote()`. `OR IGNORE`:
        // si la pista ya tiene fila, esa manda.
        let sql = format!(
            "INSERT OR IGNORE INTO downloads ({}) VALUES ({})",
            row.columns, row.values
        );
        if let Err(error) = sqlx::query(&sql).execute(db).await {
            tracing::error!(track_id = self.track_id, %error, "The ledger row of the previous file could not be put back");
        }
    }
}

impl LedgerRow {
    async fn read(db: &SqlitePool, track_id: i64) -> Result<Option<Self>, sqlx::Error> {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT '\"' || name || '\"' FROM pragma_table_info('downloads')")
                .fetch_all(db)
                .await?;
        let quoted = columns
            .iter()
            .map(|column| format!("quote({column})"))
            .collect::<Vec<_>>()
            .join(" || ',' || ");
        let values: Option<String> = sqlx::query_scalar(&format!(
            "SELECT {quoted} FROM downloads WHERE track_id = ?"
        ))
        .bind(track_id)
        .fetch_optional(db)
        .await?;
        Ok(values.map(|values| Self {
            columns: columns.join(","),
            values,
        }))
    }
}
