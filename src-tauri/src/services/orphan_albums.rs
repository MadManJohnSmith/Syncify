//! Álbumes vacíos sin identidad (beta #42/#43).
//!
//! Causa comprobada en el código: las importaciones crean la fila del álbum
//! ANTES de saber si la pista ya existe (`ImportCache::get_or_create_album_*`,
//! `get_or_create_album` de cada servicio). Si la pista ya estaba en la base
//! (mismo `service_track_id`, `spotify_id` o ISRC), el UPSERT hace
//! `album_id = COALESCE(album_id, ?)` y la pista se queda en su álbum de
//! siempre: la fila recién creada queda sin pistas, sin UPC y sin ID de
//! servicio. Pasa con cada edición con otro título («Remastered 2024»,
//! «Deluxe») o cuando la pista se importó antes desde un single.
//!
//! La fila nueva nace con `is_stub = 0`: los disparadores de 0078 solo marcan
//! stub cuando una pista SALE de un álbum, y aquí la pista nunca entró. Las
//! filas vacías que ya existen salen con `is_stub = 1` porque la migración
//! 0151 marcó como stub TODOS los álbumes sin pistas, así que `is_stub` no
//! distingue un stub hecho a propósito. Los únicos stubs a propósito son los
//! álbumes favoritos (`favorites.rs`), y esos quedan fuera por `is_favorite`,
//! su UPC o su ID de servicio.
//!
//! [`ORPHAN_ALBUM_SQL`] es el criterio exacto de «vacío sin identidad»: el
//! mismo para la limpieza al cerrar una importación y para la limpieza única
//! (con copia de seguridad previa) que espera el sí del usuario.

use sqlx::SqlitePool;

/// Condición sobre `albums a`: sin pistas por ningún camino, sin UPC, sin ID
/// de ningún servicio ni de MusicBrainz, no favorito y sin pertenencia de
/// colección. No mira `is_stub` (ver arriba).
pub const ORPHAN_ALBUM_SQL: &str = "\
    NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id) \
    AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = a.id) \
    AND NOT EXISTS (SELECT 1 FROM library_memberships lm \
                    WHERE lm.collection_type = 'album' AND lm.collection_id = a.id) \
    AND NULLIF(TRIM(COALESCE(a.upc, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.musicbrainz_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.musicbrainz_release_group_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.spotify_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.tidal_id, '')), '') IS NULL \
    AND NULLIF(TRIM(COALESCE(a.qobuz_id, '')), '') IS NULL \
    AND COALESCE(a.is_favorite, 0) = 0";

/// Cuántos álbumes cumplen el criterio (solo lee).
pub async fn count_orphan_albums(db: &SqlitePool) -> Result<i64, String> {
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM albums a WHERE {ORPHAN_ALBUM_SQL}"
    ))
    .fetch_one(db)
    .await
    .map_err(|e| format!("orphan albums count error: {e}"))
}

/// Quita los álbumes vacíos sin identidad creados desde `since` (marca de
/// `CURRENT_TIMESTAMP`), es decir, los que dejó la misma importación. No
/// toca filas anteriores: esas esperan la limpieza única con copia previa.
/// Devuelve cuántos quitó.
pub async fn discard_orphans_created_since(db: &SqlitePool, since: &str) -> Result<u64, String> {
    // Decisión del usuario (23 dic): el barrido corre en cada arranque y al
    // cerrar cada importación, sin copia. Un número anormal lo detiene.
    let pending: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM albums a WHERE a.created_at >= ? AND {ORPHAN_ALBUM_SQL}"
    ))
    .bind(since)
    .fetch_one(db)
    .await
    .map_err(|e| format!("orphan albums count error: {e}"))?;
    if pending > SWEEP_MAX {
        tracing::warn!(
            pending,
            max = SWEEP_MAX,
            since,
            "empty album sweep skipped: abnormal number of new empty albums; nothing deleted"
        );
        return Ok(0);
    }
    let result = sqlx::query(&format!(
        "DELETE FROM albums WHERE id IN ( \
             SELECT a.id FROM albums a WHERE a.created_at >= ? AND {ORPHAN_ALBUM_SQL})"
    ))
    .bind(since)
    .execute(db)
    .await
    .map_err(|e| format!("orphan albums cleanup error: {e}"))?;
    let removed = result.rows_affected();
    tracing::info!(
        removed,
        since,
        "empty album sweep: removed new empty albums without tracks, UPC, service id or favorite"
    );
    Ok(removed)
}

/// Marca de tiempo de la base, en el mismo formato que `created_at`.
pub async fn db_now(db: &SqlitePool) -> Result<String, String> {
    sqlx::query_scalar("SELECT CURRENT_TIMESTAMP")
        .fetch_one(db)
        .await
        .map_err(|e| format!("db clock error: {e}"))
}

/// Limpieza al cerrar una importación directa (fuera de `sync_runs`). Igual que
/// al cerrar una corrida: nada si hay otra sincronización en marcha.
pub async fn discard_after_import(db: &SqlitePool, since: &str) {
    let running: Result<i64, _> =
        sqlx::query_scalar("SELECT COUNT(*) FROM sync_runs WHERE status = 'running'")
            .fetch_one(db)
            .await;
    if !matches!(running, Ok(0)) {
        return;
    }
    if let Err(e) = discard_orphans_created_since(db, since).await {
        tracing::warn!(error = %e, "could not remove empty albums left by the import");
    }
}

/// Tope del barrido de cada arranque y de cada importación: más de esto en una
/// sola ventana no es lo normal de una importación y no se borra nada.
pub const SWEEP_MAX: i64 = 1_000;

/// Marca de la limpieza única (beta #42/#43, sí del usuario el 22 dic).
pub const ONE_TIME_CLEANUP_KEY: &str = "orphan_albums_cleanup_v1";
/// Hasta cuándo se barrió; el barrido del arranque mira solo lo creado después.
pub const SWEEP_MARKER_KEY: &str = "orphan_albums_swept_at";
/// Tope de la limpieza única. El conteo revisado fue 2,988; si hay muchos más,
/// algo distinto pasó y no se borra nada sin volver a revisar.
pub const ONE_TIME_CLEANUP_MAX: i64 = 3_500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupCleanupOutcome {
    /// Limpieza única hecha ahora: cuántos se quitaron y dónde quedó la copia.
    Removed { count: u64, backup: String },
    /// Hay más de [`ONE_TIME_CLEANUP_MAX`]: no se borra nada.
    SkippedTooMany { count: i64 },
    /// No hay archivo de base (p. ej. en memoria): sin copia no se borra.
    SkippedNoBackup { count: i64 },
    /// La limpieza única ya corrió; se barrieron los creados desde la última vez.
    Swept { count: u64 },
}

async fn setting(db: &SqlitePool, key: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("settings read error: {e}"))
}

async fn set_setting(db: &SqlitePool, key: &str, value: &str) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, CURRENT_TIMESTAMP) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
    )
    .bind(key)
    .bind(value)
    .execute(db)
    .await
    .map_err(|e| format!("settings write error: {e}"))?;
    Ok(())
}

/// Ruta de la copia junto a la base viva, o `None` si la base no es un archivo.
pub async fn default_backup_path(db: &SqlitePool) -> Option<std::path::PathBuf> {
    let row: Option<(i64, String, String)> = sqlx::query_as("PRAGMA database_list")
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    let (_, _, file) = row?;
    if file.is_empty() || file == ":memory:" {
        return None;
    }
    let path = std::path::Path::new(&file);
    if !path.is_file() {
        return None;
    }
    let name = format!(
        "syncify_before_empty_album_cleanup_{}.db.bak",
        chrono::Utc::now().format("%Y%m%d_%H%M%S")
    );
    Some(
        path.parent()
            .unwrap_or(std::path::Path::new("."))
            .join(name),
    )
}

/// Copia completa con `VACUUM INTO` y verificación: el archivo existe, pasa
/// `quick_check` y tiene el mismo número de álbumes que la base viva.
async fn backup_and_verify(db: &SqlitePool, target: &std::path::Path) -> Result<(), String> {
    let escaped = target.to_string_lossy().replace('\'', "''");
    sqlx::query(&format!("VACUUM INTO '{escaped}'"))
        .execute(db)
        .await
        .map_err(|e| format!("backup failed: {e}"))?;
    let live_albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(db)
        .await
        .map_err(|e| format!("backup check failed: {e}"))?;
    let url = format!("sqlite://{}?mode=ro", target.to_string_lossy());
    let copy = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .map_err(|e| format!("backup check failed: cannot open the copy: {e}"))?;
    let check: String = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_one(&copy)
        .await
        .map_err(|e| format!("backup check failed: {e}"))?;
    let copy_albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&copy)
        .await
        .map_err(|e| format!("backup check failed: {e}"))?;
    copy.close().await;
    if check != "ok" || copy_albums != live_albums {
        return Err(format!(
            "backup check failed: quick_check={check}, albums copy={copy_albums} live={live_albums}"
        ));
    }
    Ok(())
}

/// Al arrancar. La primera vez hace la limpieza única aprobada: copia
/// completa verificada y, solo entonces, borra en una transacción los álbumes
/// que cumplen [`ORPHAN_ALBUM_SQL`]. Si la copia falla no borra nada. Después
/// de esa vez, en cada arranque quita solo los creados desde el último barrido,
/// para cubrir las importaciones que no abren `sync_runs`.
pub async fn run_startup_cleanup(
    db: &SqlitePool,
    backup_path: Option<std::path::PathBuf>,
) -> Result<StartupCleanupOutcome, String> {
    let now = db_now(db).await?;
    if setting(db, ONE_TIME_CLEANUP_KEY).await?.is_some() {
        // Con una sincronización en marcha no se barre ni se mueve la marca:
        // podría estar a punto de colgar una pista de un álbum recién creado.
        let running: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_runs WHERE status = 'running'")
                .fetch_one(db)
                .await
                .map_err(|e| format!("sync runs read error: {e}"))?;
        if running > 0 {
            return Ok(StartupCleanupOutcome::Swept { count: 0 });
        }
        let since = setting(db, SWEEP_MARKER_KEY)
            .await?
            .unwrap_or_else(|| now.clone());
        let count = discard_orphans_created_since(db, &since).await?;
        set_setting(db, SWEEP_MARKER_KEY, &now).await?;
        return Ok(StartupCleanupOutcome::Swept { count });
    }

    let count = count_orphan_albums(db).await?;
    if count > ONE_TIME_CLEANUP_MAX {
        tracing::warn!(
            count,
            max = ONE_TIME_CLEANUP_MAX,
            "empty album cleanup skipped: far more rows than the reviewed count; nothing deleted"
        );
        return Ok(StartupCleanupOutcome::SkippedTooMany { count });
    }
    let Some(target) = backup_path else {
        tracing::warn!(
            count,
            "empty album cleanup skipped: no database file to back up"
        );
        return Ok(StartupCleanupOutcome::SkippedNoBackup { count });
    };
    backup_and_verify(db, &target).await?;

    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("cleanup transaction error: {e}"))?;
    let removed = sqlx::query(&format!(
        "DELETE FROM albums WHERE id IN (SELECT a.id FROM albums a WHERE {ORPHAN_ALBUM_SQL})"
    ))
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("cleanup delete error: {e}"))?
    .rows_affected();
    let backup = target.to_string_lossy().to_string();
    for (key, value) in [
        (
            ONE_TIME_CLEANUP_KEY,
            format!("{now} removed={removed} backup={backup}"),
        ),
        (SWEEP_MARKER_KEY, now.clone()),
    ] {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, CURRENT_TIMESTAMP) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        )
        .bind(key)
        .bind(&value)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("cleanup marker error: {e}"))?;
    }
    tx.commit()
        .await
        .map_err(|e| format!("cleanup commit error: {e}"))?;
    tracing::info!(
        removed,
        backup = %backup,
        "empty album cleanup done: removed empty albums without tracks, UPC, service id or favorite; full copy kept"
    );
    Ok(StartupCleanupOutcome::Removed {
        count: removed,
        backup,
    })
}

/// Una clave con la que el importador reconoce una pista que ya existe, en el
/// mismo orden en que la prueba su `get_or_create_track`.
#[derive(Debug, Clone, Copy)]
pub enum ExistingTrackKey<'a> {
    /// `track_sources (service, service_track_id)`.
    Source {
        service: &'a str,
        service_track_id: &'a str,
    },
    /// `tracks.spotify_id`.
    SpotifyId(&'a str),
    /// `tracks.qobuz_id`.
    QobuzId(&'a str),
    /// `tracks.isrc`, comparado tal cual, como los importadores.
    Isrc(&'a str),
}

/// Beta #42/#43, corrección de la causa: antes de crear la fila del álbum, el
/// importador pregunta si la pista ya existe con las mismas claves y en el
/// mismo orden que su `get_or_create_track`. Si existe y ya tiene álbum,
/// devuelve ese álbum: la pista se queda en él (reglas #44: el sencillo y la
/// recopilación se quedan con el disco original) y no se crea una fila vacía.
/// `None` si la pista es nueva o aún no tiene álbum: entonces sí se crea.
pub async fn existing_track_album(
    db: &SqlitePool,
    keys: &[ExistingTrackKey<'_>],
) -> Result<Option<i64>, String> {
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("existing track lookup error: {e}"))?;
    existing_track_album_conn(&mut conn, keys).await
}

/// Lo mismo dentro de una transacción abierta (importadores de Tidal).
pub async fn existing_track_album_conn(
    conn: &mut sqlx::SqliteConnection,
    keys: &[ExistingTrackKey<'_>],
) -> Result<Option<i64>, String> {
    for key in keys {
        let row: Option<(i64, Option<i64>)> = match *key {
            ExistingTrackKey::Source {
                service,
                service_track_id,
            } => {
                if service_track_id.is_empty() {
                    continue;
                }
                sqlx::query_as(
                    "SELECT t.id, t.album_id FROM track_sources ts \
                     JOIN services s ON s.id = ts.service_id \
                     JOIN tracks t ON t.id = ts.track_id \
                     WHERE s.name = ? AND ts.service_track_id = ? LIMIT 1",
                )
                .bind(service)
                .bind(service_track_id)
                .fetch_optional(&mut *conn)
                .await
            }
            ExistingTrackKey::SpotifyId(id) => {
                if id.is_empty() {
                    continue;
                }
                sqlx::query_as("SELECT id, album_id FROM tracks WHERE spotify_id = ? LIMIT 1")
                    .bind(id)
                    .fetch_optional(&mut *conn)
                    .await
            }
            ExistingTrackKey::QobuzId(id) => {
                if id.is_empty() {
                    continue;
                }
                sqlx::query_as("SELECT id, album_id FROM tracks WHERE qobuz_id = ? LIMIT 1")
                    .bind(id)
                    .fetch_optional(&mut *conn)
                    .await
            }
            ExistingTrackKey::Isrc(isrc) => {
                if isrc.trim().is_empty() {
                    continue;
                }
                sqlx::query_as("SELECT id, album_id FROM tracks WHERE isrc = ? LIMIT 1")
                    .bind(isrc)
                    .fetch_optional(&mut *conn)
                    .await
            }
        }
        .map_err(|e| format!("existing track lookup error: {e}"))?;
        // La primera clave que encuentra pista decide, igual que en el importador.
        if let Some((_, album_id)) = row {
            return Ok(album_id);
        }
    }
    Ok(None)
}
