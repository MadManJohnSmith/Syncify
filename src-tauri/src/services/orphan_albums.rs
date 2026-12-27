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
    AND COALESCE(a.is_favorite, 0) = 0 \
    AND NOT EXISTS (SELECT 1 FROM favorite_local_overrides o \
                    WHERE o.entity_type = 'album' AND o.entity_id = a.id)";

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
    backup_path_beside(db, "empty_album_cleanup").await
}

/// Deja las `keep` copias más nuevas de `operation` junto a `latest` (el nombre
/// lleva la fecha, así que ordenar por nombre es ordenar por edad). No toca
/// ningún otro fichero; un borrado que falla solo se avisa.
pub(crate) fn prune_backups(latest: &std::path::Path, operation: &str, keep: usize) {
    let prefix = format!("syncify_before_{operation}_");
    let Some(entries) = latest.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return;
    };
    let mut backups: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(&prefix))
                .and_then(|rest| rest.strip_suffix(".db.bak"))
                .is_some_and(|stamp| stamp.chars().all(|c| c.is_ascii_digit() || c == '_'))
        })
        .collect();
    backups.sort();
    for old in backups.iter().rev().skip(keep) {
        if let Err(error) = std::fs::remove_file(old) {
            tracing::warn!(%error, "Could not remove an old database backup");
        }
    }
}

/// Igual, con el nombre de la operación que la pide.
pub(crate) async fn backup_path_beside(
    db: &SqlitePool,
    operation: &str,
) -> Option<std::path::PathBuf> {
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
        "syncify_before_{operation}_{}.db.bak",
        chrono::Utc::now().format("%Y%m%d_%H%M%S_%3f")
    );
    Some(
        path.parent()
            .unwrap_or(std::path::Path::new("."))
            .join(name),
    )
}

/// Copia completa con `VACUUM INTO` y verificación: el archivo existe, pasa
/// `quick_check` y tiene el mismo número de álbumes que la base viva.
pub(crate) async fn backup_and_verify(
    db: &SqlitePool,
    target: &std::path::Path,
) -> Result<(), String> {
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

/// Beta #42/#43, corrección de la causa. Se llama justo después de que el
/// importador resuelve la pista con el álbum que trae el servicio
/// (`incoming_album_id`). El UPSERT de la pista no la cambia de álbum si ya
/// tenía uno, y así el álbum recién creado quedaba vacío. Aquí:
///
/// - Si la pista ya está en ese álbum, no hay nada que hacer.
/// - Reglas #44, caso inverso: si llega el disco original
///   (`incoming_is_original`) y la pista está en su sencillo o en una
///   recopilación, pasa al original y el anterior se le queda ligado.
/// - Si no, la pista se queda donde estaba (el sencillo y la recopilación no le
///   quitan el disco original) y la edición que llegó se le liga con
///   `track_album_links`: no queda vacía y se conserva la relación con lo que
///   el usuario guardó.
pub async fn settle_imported_track_album(
    db: &SqlitePool,
    track_id: i64,
    incoming_album_id: i64,
    incoming_is_original: bool,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("track album settle error: {e}"))?;
    settle_imported_track_album_conn(&mut tx, track_id, incoming_album_id, incoming_is_original)
        .await?;
    tx.commit()
        .await
        .map_err(|e| format!("track album settle error: {e}"))
}

/// Lo mismo dentro de una transacción abierta (importadores de Tidal).
pub async fn settle_imported_track_album_conn(
    conn: &mut sqlx::SqliteConnection,
    track_id: i64,
    incoming_album_id: i64,
    incoming_is_original: bool,
) -> Result<(), String> {
    let row: Option<(Option<i64>, i64, i64)> = sqlx::query_as(
        "SELECT t.album_id, \
                COALESCE(a.is_compilation, 0), \
                CASE WHEN a.id IS NOT NULL \
                      AND (SELECT COUNT(*) FROM tracks o WHERE o.album_id = a.id) = 1 \
                      AND LOWER(TRIM(a.title)) = LOWER(TRIM(t.title)) THEN 1 ELSE 0 END \
         FROM tracks t LEFT JOIN albums a ON a.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("track album settle error: {e}"))?;
    let Some((current, is_compilation, is_single)) = row else {
        return Ok(());
    };
    // Una pista sin álbum (Apple Music la crea sin él) se queda en el que llegó.
    let Some(current) = current else {
        sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ? AND album_id IS NULL")
            .bind(incoming_album_id)
            .bind(track_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("track album settle error: {e}"))?;
        return Ok(());
    };
    if current == incoming_album_id {
        return Ok(());
    }
    let link = |album_id: i64| {
        sqlx::query(
            "INSERT OR IGNORE INTO track_album_links (track_id, album_id, track_number, disc_number) \
             SELECT id, ?, track_number, disc_number FROM tracks WHERE id = ?",
        )
        .bind(album_id)
        .bind(track_id)
    };
    if incoming_is_original && (is_compilation != 0 || is_single != 0) {
        link(current)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("track album settle error: {e}"))?;
        sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ? AND album_id = ?")
            .bind(incoming_album_id)
            .bind(track_id)
            .bind(current)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("track album settle error: {e}"))?;
        // El original ya tiene la pista: el enlace al original sobra.
        sqlx::query("DELETE FROM track_album_links WHERE track_id = ? AND album_id = ?")
            .bind(track_id)
            .bind(incoming_album_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("track album settle error: {e}"))?;
    } else {
        link(incoming_album_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("track album settle error: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod prune_tests {
    #[test]
    fn only_the_oldest_backups_of_that_operation_go() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            path
        };
        let old = file("syncify_before_empty_album_link_20260101_000000_000.db.bak");
        let kept = file("syncify_before_empty_album_link_20260102_000000_000.db.bak");
        let latest = file("syncify_before_empty_album_link_20260103_000000_000.db.bak");
        let other = file("syncify_before_reset_20250101_000000_000.db.bak");
        let manual = file("syncify_before_empty_album_link_mine.db.bak");

        super::prune_backups(&latest, "empty_album_link", 2);

        assert!(!old.exists());
        assert!(kept.exists() && latest.exists() && other.exists() && manual.exists());
    }
}
