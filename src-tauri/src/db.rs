//! Database module for SQLite connection and queries
// RECOMPILE_TIMESTAMP: 2026-04-26 15:10

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteOwnedBuf, SqlitePoolOptions},
    Connection, Executor, Pool, Sqlite,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tauri::Manager;

/// Database connection pool
pub type DbPool = Pool<Sqlite>;

/// Migraciones embebidas en el binario (`sqlx::migrate!`).
///
/// ═══════════════════════════════════════════════════════════════════════
/// POLÍTICA DE MIGRACIONES (BD-8, auditoría post-mortem 2026-10)
///
/// UNA MIGRACIÓN YA APLICADA ES INMUTABLE. sqlx identifica cada migración por
/// (versión, checksum SHA-384 del archivo) y valida ese checksum en CADA
/// arranque contra lo registrado en `_sqlx_migrations`
/// (sqlx-core migrate/migrator.rs: `migration.checksum != applied.checksum`
/// → `VersionMismatch`). Editar un archivo ya aplicado, borrarlo y reusar su
/// número, o reordenar versiones rompe TODAS las BDs que registraron la
/// variante previa ("migration was previously applied but has been modified")
/// y la app deja de arrancar.
///
/// Por tanto: cualquier cambio de esquema o de datos correctivo → UNA
/// MIGRACIÓN NUEVA con el siguiente número libre. Si una migración ya
/// aplicada quedó mal, NO se corrige in situ: se añade otra que corrija su
/// efecto.
///
/// Histórico conocido de violaciones (cuya reparación de arranque vive en
/// `repair_recycled_migrations` / `apply_recycled_migration_effects`):
///   - 0042: la original (0042_add_qobuz_id_to_albums.sql) fue borrada y su
///     número reusado por 0042_fix_tidal_album_artwork_urls.sql en 19fa05d.
///   - 0064: editada in situ en eb7c7dd (se añadió la deduplicación de ISRCs).
///
/// ═══════════════════════════════════════════════════════════════════════
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Versiones cuya migración fue reciclada/editada después de que existieran
/// BDs que registraron la variante previa. SOLO estas versiones son
/// susceptibles de la reparación automática de checksum del arranque; un
/// mismatch en cualquier otra versión falla de forma explícita (nunca se
/// acepta en silencio reescribiendo checksums de migraciones desconocidas).
const RECYCLED_MIGRATION_VERSIONS: &[i64] = &[42, 64];

/// Initialize the database connection pool
pub async fn init_db(app_handle: &tauri::AppHandle) -> Result<DbPool, sqlx::Error> {
    let db_path = get_db_path(app_handle).await;
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    tracing::info!("Connecting to database: {}", db_path.display());

    let pool = connect_pool(&db_url).await?;

    // Run migrations if needed (con reparación de arranque BD-8; ver MIGRATOR)
    run_migrations(&pool)
        .await
        .map_err(|error| normalize_disk_full_error(error, Some(&db_path)))?;
    refresh_planner_stats(&pool).await;

    tracing::info!("Database initialized successfully");
    Ok(pool)
}

/// Estadísticas del planificador de SQLite (`sqlite_stat1`).
///
/// La BD nunca se había analizado: sin estadísticas, el planificador elegía
/// para el filtro «en una playlist» de la biblioteca el índice
/// `(collection_type, collection_id, track_id)` y recorría todas las
/// pertenencias de playlist por cada pista. Con la biblioteca real (27 918
/// pistas, 224 646 pertenencias) el recuento de la vista tardaba 23,7 s; con
/// estadísticas, 0,05 s. `PRAGMA optimize=0x10012` analiza lo que lo necesite
/// con un límite de filas por índice (bit 0x10) y no hace nada si las
/// estadísticas siguen vigentes. Un fallo solo se registra: no impide arrancar.
pub async fn refresh_planner_stats(pool: &DbPool) {
    let started = std::time::Instant::now();
    match sqlx::query("PRAGMA optimize=0x10012").execute(pool).await {
        Ok(_) => tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "SQLite planner statistics refreshed"
        ),
        Err(error) => tracing::warn!("PRAGMA optimize failed: {error}"),
    }
}

/// Pragmas de la app, aplicados a cada conexión del pool y a la sonda inicial.
async fn apply_connection_pragmas(conn: &mut sqlx::SqliteConnection) -> Result<(), sqlx::Error> {
    conn.execute("PRAGMA foreign_keys = ON;").await?;
    conn.execute("PRAGMA journal_mode = WAL;").await?; // Better concurrency
    conn.execute("PRAGMA synchronous = NORMAL;").await?; // Avoid per-commit fsync in WAL mode
    conn.execute("PRAGMA temp_store = MEMORY;").await?; // Keep temp B-trees for sorting/CTEs in memory
    conn.execute("PRAGMA cache_size = -65536;").await?; // 64 MiB per-connection page cache (allocated lazily)
    conn.execute("PRAGMA busy_timeout = 30000;").await?; // 30 second timeout for parallel imports
    conn.execute("PRAGMA wal_autocheckpoint = 1000;").await?; // Checkpoint every 1000 pages
    Ok(())
}

/// Pool con los pragmas de la app en cada conexión.
pub async fn connect_pool(db_url: &str) -> Result<DbPool, sqlx::Error> {
    // Sonda de una sola conexión antes de crear el pool: si un pragma falla
    // (p. ej. SQLITE_FULL al activar WAL con el disco lleno), el pool reintenta
    // `after_connect` hasta agotar `acquire_timeout` y solo devuelve un
    // `PoolTimedOut` genérico que oculta la causa real. Solo se adelanta el
    // error de disco lleno: un bloqueo (otra instancia migrando) sigue el
    // camino de reintentos del pool, como siempre.
    let options: SqliteConnectOptions = db_url.parse()?;
    let probe_path = options.get_filename().to_path_buf();
    match sqlx::SqliteConnection::connect_with(&options).await {
        Ok(mut probe) => {
            let pragmas = apply_connection_pragmas(&mut probe).await;
            let _ = probe.close().await;
            if let Err(error) = pragmas {
                let error = normalize_disk_full_error(error, Some(&probe_path));
                if is_disk_full_error(&error) {
                    return Err(error);
                }
            }
        }
        Err(error) => {
            let error = normalize_disk_full_error(error, Some(&probe_path));
            if is_disk_full_error(&error) {
                return Err(error);
            }
        }
    }

    SqlitePoolOptions::new()
        .max_connections(10) // Increase pool size for concurrent operations
        .acquire_timeout(std::time::Duration::from_secs(10)) // Timeout on pool acquire
        // Enable foreign key enforcement on EVERY connection
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                apply_connection_pragmas(conn).await?;
                tracing::debug!("SQLite pragmas enabled");
                Ok(())
            })
        })
        .connect(db_url)
        .await
}

/// Migraciones embebidas que la BD aún no registra como aplicadas. Lectura en
/// SOLO LECTURA y sin migrar; `None` si no se puede leer (el arranque normal
/// decidirá). Sirve para saber, antes de crear Tauri, si hay trabajo que
/// merezca una ventana de aviso.
pub async fn pending_migration_count(db_path: &Path) -> Option<usize> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true);
    let mut connection = sqlx::SqliteConnection::connect_with(&options).await.ok()?;
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(&mut connection)
            .await
            .unwrap_or_default();
    connection.close().await.ok();
    let applied: std::collections::HashSet<i64> = applied.into_iter().collect();
    Some(
        MIGRATOR
            .iter()
            .filter(|migration| !applied.contains(&migration.version))
            .count(),
    )
}

/// Aplica las migraciones pendientes de una BD existente antes de crear Tauri.
/// Mismo pool, pragmas y reparación BD-8 que `init_db`, que después ya no
/// tendrá nada que migrar.
pub async fn premigrate(db_path: &Path) -> Result<(), sqlx::Error> {
    let pool = connect_pool(&format!("sqlite:{}?mode=rw", db_path.display())).await?;
    let result = run_migrations(&pool).await;
    pool.close().await;
    result
}

/// Ejecuta las migraciones embebidas con reparación de arranque BD-8.
///
/// Flujo: `MIGRATOR.run` → si falla con `VersionMismatch`, repara los
/// checksums registrados de las versiones recicladas conocidas (42 y 64) y
/// re-registra 0063 si su efecto ya existía en la BD → reintenta `run` (que
/// valida de nuevo y aplica migraciones pendientes) → re-aplica de forma
/// idempotente los efectos de las versiones reparadas que una BD antigua aún
/// no tenga. Cualquier fallo posterior se propaga: el arranque falla de forma
/// explícita en lugar de arrancar con una BD en estado dudoso.
async fn run_migrations(pool: &DbPool) -> Result<(), sqlx::Error> {
    match MIGRATOR.run(pool).await {
        Ok(()) => Ok(()),
        Err(MigrateError::VersionMismatch(reported)) => {
            tracing::warn!(
                reported_version = reported,
                "BD-8: migración previamente aplicada tiene un checksum distinto al embebido — \
                 iniciando reparación de arranque por migración reciclada/editada"
            );
            let repaired = repair_recycled_migrations(pool).await?;
            if repaired.is_empty() {
                // Mismatch en una versión sin reparación conocida: por la
                // política documentada en `MIGRATOR` NO se acepta en silencio.
                return Err(MigrateError::VersionMismatch(reported).into());
            }
            // Segunda pasada: valida los checksums ya corregidos y aplica las
            // migraciones pendientes que antes no se podían alcanzar.
            MIGRATOR.run(pool).await?;
            // Efectos de las versiones reparadas que la BD antigua aún no
            // tiene (p. ej. la deduplicación de ISRCs añadida a 0064 en
            // eb7c7dd). Va DESPUÉS del re-run porque necesita el esquema
            // completo (albums.tidal_id de 0037, etc.).
            apply_recycled_migration_effects(pool, &repaired).await?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// Corrige el checksum registrado en `_sqlx_migrations` de las versiones
/// recicladas/editadas conocidas (BD-8) para que coincida con la migración
/// embebida actual. Devuelve la lista de versiones reparadas; vacío si el
/// mismatch pertenece a versiones desconocidas (el llamante fallará con el
/// `VersionMismatch` original). Cada corrección se loguea con ambos checksums.
async fn repair_recycled_migrations(pool: &DbPool) -> Result<Vec<i64>, sqlx::Error> {
    let applied: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await?;

    let mut repaired = Vec::new();
    for (version, recorded) in applied {
        let Some(embedded) = MIGRATOR.iter().find(|m| m.version == version) else {
            // Registrada pero ausente del árbol actual: el re-run de MIGRATOR
            // lo reportará como VersionMissing; no es reparable reescribiendo
            // checksums (implicaría aceptar el borrado de una migración).
            continue;
        };
        if embedded.checksum.as_ref() == recorded.as_slice() {
            continue;
        }
        if !RECYCLED_MIGRATION_VERSIONS.contains(&version) {
            tracing::error!(
                version,
                recorded_checksum = %hex_checksum(&recorded),
                "BD-8: versión de migración modificada SIN reparación conocida — no se \
                 reescribe su checksum (política: migración aplicada = inmutable; fallar \
                 explícito en vez de aceptación silenciosa)"
            );
            continue;
        }
        tracing::warn!(
            version,
            recorded_checksum = %hex_checksum(&recorded),
            embedded_checksum = %hex_checksum(embedded.checksum.as_ref()),
            "BD-8: corrigiendo checksum registrado de migración reciclada/editada"
        );
        sqlx::query("UPDATE _sqlx_migrations SET checksum = ?1 WHERE version = ?2")
            .bind(embedded.checksum.as_ref())
            .bind(version)
            .execute(pool)
            .await?;
        repaired.push(version);
    }

    if repaired.contains(&42) {
        ensure_qobuz_id_migration_recorded(pool).await?;
    }
    Ok(repaired)
}

/// Consecuencia directa de la 0042 reciclada: la variante original
/// (0042_add_qobuz_id_to_albums.sql) ya había creado `albums.qobuz_id`, pero
/// esas BDs nunca llegaron a registrar la 0063 actual (que añade la misma
/// columna). Sin este paso, el re-run de MIGRATOR fallaría en 0063 con
/// "duplicate column name: qobuz_id". Si el efecto real ya existe (la columna
/// está presente) y 0063 no está registrada: se crea su índice (IF NOT EXISTS,
/// mismo nombre y definición que declara 0063) y se registra 0063 como
/// aplicada, con el mismo INSERT que usa sqlx al aplicar una migración
/// (sqlx-sqlite 0.8.6 src/migrate.rs: INSERT INTO _sqlx_migrations(version,
/// description, success, checksum, execution_time) VALUES (..., TRUE, ..., -1)).
async fn ensure_qobuz_id_migration_recorded(pool: &DbPool) -> Result<(), sqlx::Error> {
    let column_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('albums') WHERE name = 'qobuz_id'",
    )
    .fetch_one(pool)
    .await?;
    if column_exists == 0 {
        // BD normal: la 0063 se aplicará normalmente durante el re-run.
        return Ok(());
    }
    let recorded: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE version = 63")
            .fetch_one(pool)
            .await?;
    if recorded > 0 {
        return Ok(());
    }

    let embedded = MIGRATOR
        .iter()
        .find(|m| m.version == 63)
        .expect("la migración 0063 está embebida en el binario");
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_albums_qobuz_id \
         ON albums(qobuz_id) WHERE qobuz_id IS NOT NULL",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (?1, ?2, TRUE, ?3, -1)",
    )
    .bind(63i64)
    .bind(embedded.description.as_ref())
    .bind(embedded.checksum.as_ref())
    .execute(pool)
    .await?;
    tracing::warn!(
        "BD-8: albums.qobuz_id ya existía (creado por la 0042 original reciclada) y 0063 no \
         estaba registrada — 0063 registrada como aplicada para evitar 'duplicate column'"
    );
    Ok(())
}

/// Re-aplica de forma idempotente los efectos de las versiones reparadas que
/// la BD aún no tenga. Solo se invoca tras un re-run exitoso de MIGRATOR, así
/// que el esquema completo ya existe.
async fn apply_recycled_migration_effects(
    pool: &DbPool,
    repaired: &[i64],
) -> Result<(), sqlx::Error> {
    if repaired.contains(&42) {
        apply_0042_effect(pool).await?;
    }
    if repaired.contains(&64) {
        apply_0064_effect(pool).await?;
    }
    Ok(())
}

/// Re-aplica de forma idempotente el efecto de la 0042 ACTUAL (normalización
/// de URLs de artwork de Tidal): la cláusula WHERE
/// (`cover_art_url NOT LIKE 'http%'`) la vuelve no-op sobre URLs ya
/// convertidas. Espeja el UPDATE de
/// migrations/0042_fix_tidal_album_artwork_urls.sql.
async fn apply_0042_effect(pool: &DbPool) -> Result<(), sqlx::Error> {
    let result = sqlx::query(
        "UPDATE albums \
         SET cover_art_url = \
           'https://resources.tidal.com/images/' || \
           REPLACE(cover_art_url, '-', '/') || \
           '/320x320.jpg' \
         WHERE tidal_id IS NOT NULL \
           AND cover_art_url IS NOT NULL \
           AND cover_art_url NOT LIKE 'http%'",
    )
    .execute(pool)
    .await?;
    tracing::info!(
        rows = result.rows_affected(),
        "BD-8: efecto de la 0042 re-aplicado idempotentemente (artwork Tidal normalizado)"
    );
    Ok(())
}

/// Efectos de la 0064 ACTUAL, verificados y re-aplicados de forma idempotente
/// para BDs que registraron la variante previa a eb7c7dd (que NO deduplicaba
/// ISRCs antes de crear el índice único NOCASE, y sí creó el resto: constraint
/// posicional de playlist_tracks, índice de track_sources y calidad de
/// SoundCloud). Todo en UNA transacción: si algo falla se revierte completo y
/// el arranque falla de forma explícita.
///
/// Las sentencias espejan 1:1
/// migrations/0064_pipeline_hardening_and_integrity.sql (secciones 1-4). La
/// deduplicación (sección 2) SOLO se ejecuta si existen colisiones reales
/// sobre el ISRC normalizado; sin colisiones sus DELETE masivos no tienen
/// nada que hacer y no se ejecutan en absoluto.
async fn apply_0064_effect(pool: &DbPool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;

    // ── Sección 1: UNIQUE(playlist_id, position) en playlist_tracks ──
    if !playlist_tracks_has_position_unique(&mut tx).await? {
        for stmt in PLAYLIST_TRACKS_REBUILD {
            sqlx::raw_sql(stmt).execute(&mut *tx).await?;
        }
        tracing::info!("BD-8: playlist_tracks reconstruida con UNIQUE(playlist_id, position)");
    }
    for stmt in PLAYLIST_TRACKS_INDEXES {
        sqlx::raw_sql(stmt).execute(&mut *tx).await?;
    }

    // ── Sección 2: deduplicación de ISRCs (solo si hay colisiones normalizadas) ──
    let collisions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ( \
           SELECT 1 FROM tracks WHERE isrc IS NOT NULL \
           GROUP BY UPPER(REPLACE(TRIM(isrc), '-', '')) HAVING COUNT(*) > 1 \
         )",
    )
    .fetch_one(&mut *tx)
    .await?;
    if collisions > 0 {
        tracing::warn!(
            collision_groups = collisions,
            "BD-8: colisiones de ISRC normalizado detectadas — aplicando la deduplicación de 0064"
        );
        for stmt in ISRC_DEDUP {
            sqlx::raw_sql(stmt).execute(&mut *tx).await?;
        }
    }
    for stmt in ISRC_NORMALIZE_AND_INDEX {
        sqlx::raw_sql(stmt).execute(&mut *tx).await?;
    }

    // ── Secciones 3 y 4: índice único de origen en track_sources y calidad SoundCloud ──
    for stmt in TRACK_SOURCES_UNIQUE_AND_SOUNDCLOUD {
        sqlx::raw_sql(stmt).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    tracing::info!("BD-8: efectos de la 0064 verificados/re-aplicados idempotentemente");
    Ok(())
}

/// true si playlist_tracks ya tiene una restricción UNIQUE (origin 'u', no
/// parcial) sobre exactamente (playlist_id, position) — el efecto de la
/// sección 1 de 0064.
async fn playlist_tracks_has_position_unique(
    conn: &mut sqlx::SqliteConnection,
) -> Result<bool, sqlx::Error> {
    let indexes: Vec<(String, String, i64)> = sqlx::query_as(
        r#"SELECT name, origin, "partial" FROM pragma_index_list('playlist_tracks')"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    for (name, origin, partial) in indexes {
        if origin != "u" || partial != 0 {
            continue;
        }
        let columns: Vec<String> =
            sqlx::query_as("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
                .bind(&name)
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .map(|(column,)| column)
                .collect();
        if columns == ["playlist_id", "position"] {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Sección 1 de 0064, verbatim: reconstrucción de playlist_tracks con
/// UNIQUE(playlist_id, position). Solo se ejecuta si la tabla aún no la tiene.
const PLAYLIST_TRACKS_REBUILD: &[&str] = &[
    "CREATE TABLE playlist_tracks_new (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        position INTEGER NOT NULL DEFAULT 0,
        added_at TEXT,
        UNIQUE(playlist_id, position)
    )",
    "INSERT OR IGNORE INTO playlist_tracks_new (id, playlist_id, track_id, position, added_at)
     SELECT id, playlist_id, track_id, position, added_at FROM playlist_tracks",
    "DROP TABLE playlist_tracks",
    "ALTER TABLE playlist_tracks_new RENAME TO playlist_tracks",
];

const PLAYLIST_TRACKS_INDEXES: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS idx_playlist_tracks_playlist ON playlist_tracks(playlist_id)",
    "CREATE INDEX IF NOT EXISTS idx_playlist_tracks_track ON playlist_tracks(track_id)",
    "CREATE INDEX IF NOT EXISTS idx_playlist_tracks_pos ON playlist_tracks(playlist_id, position)",
];

/// Sección 2 de 0064 (2..2l), verbatim: deduplicación y fusión de tracks que
/// colisionan por ISRC normalizado. Ejecutarla de nuevo tras haber corrido es
/// no-op (el mapa saldría vacío), pero igualmente se guarda tras la compuerta
/// de colisiones de `apply_0064_effect`.
const ISRC_DEDUP: &[&str] = &[
    "DROP TABLE IF EXISTS _isrc_dedup_map",
    "CREATE TEMP TABLE _isrc_dedup_map AS
     WITH ranked AS (
       SELECT
         id,
         spotify_id,
         UPPER(REPLACE(TRIM(isrc), '-', '')) AS norm_isrc,
         ROW_NUMBER() OVER (
           PARTITION BY UPPER(REPLACE(TRIM(isrc), '-', ''))
           ORDER BY
             (SELECT count(*) FROM downloads d WHERE d.track_id = tracks.id) DESC,
             (isrc = UPPER(REPLACE(TRIM(isrc), '-', ''))) DESC,
             (SELECT count(*) FROM track_sources ts WHERE ts.track_id = tracks.id) DESC,
             id ASC
         ) AS rn
       FROM tracks
       WHERE isrc IS NOT NULL
     )
     SELECT
       loser.id AS loser_id,
       winner.id AS winner_id,
       loser.spotify_id AS loser_spotify_id
     FROM ranked loser
     JOIN ranked winner ON loser.norm_isrc = winner.norm_isrc AND winner.rn = 1
     WHERE loser.rn > 1",
    // 2a. fusionar metadata y favoritos en la track ganadora
    "UPDATE tracks
     SET
       is_favorite = MAX(tracks.is_favorite, (SELECT COALESCE(MAX(l.is_favorite), 0) FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id)),
       favorite_at = COALESCE(tracks.favorite_at, (SELECT l.favorite_at FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.favorite_at IS NOT NULL ORDER BY l.favorite_at DESC LIMIT 1)),
       album_id = COALESCE(tracks.album_id, (SELECT l.album_id FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.album_id IS NOT NULL LIMIT 1)),
       musicbrainz_id = COALESCE(tracks.musicbrainz_id, (SELECT l.musicbrainz_id FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.musicbrainz_id IS NOT NULL LIMIT 1)),
       qobuz_id = COALESCE(tracks.qobuz_id, (SELECT l.qobuz_id FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.qobuz_id IS NOT NULL LIMIT 1)),
       genre = COALESCE(tracks.genre, (SELECT l.genre FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.genre IS NOT NULL LIMIT 1)),
       release_year = COALESCE(tracks.release_year, (SELECT l.release_year FROM tracks l JOIN _isrc_dedup_map m ON l.id = m.loser_id WHERE m.winner_id = tracks.id AND l.release_year IS NOT NULL LIMIT 1))
     WHERE id IN (SELECT winner_id FROM _isrc_dedup_map)",
    // 2b. anular campos únicos de las perdedoras
    "UPDATE tracks SET spotify_id = NULL, isrc = NULL WHERE id IN (SELECT loser_id FROM _isrc_dedup_map)",
    "UPDATE tracks
     SET spotify_id = (
       SELECT m.loser_spotify_id
       FROM _isrc_dedup_map m
       WHERE m.winner_id = tracks.id AND m.loser_spotify_id IS NOT NULL
       LIMIT 1
     )
     WHERE id IN (SELECT winner_id FROM _isrc_dedup_map)
       AND tracks.spotify_id IS NULL",
    // 2c. track_sources
    "DELETE FROM track_sources
     WHERE id NOT IN (
       SELECT MIN(ts.id)
       FROM track_sources ts
       LEFT JOIN _isrc_dedup_map m ON ts.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, ts.track_id), ts.service_id
     )",
    "UPDATE track_sources
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = track_sources.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2d. playlist_tracks
    "UPDATE playlist_tracks
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = playlist_tracks.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2e. library_entries
    "DELETE FROM library_entries
     WHERE id NOT IN (
       SELECT MIN(le.id)
       FROM library_entries le
       LEFT JOIN _isrc_dedup_map m ON le.track_id = m.loser_id
       GROUP BY le.account_id, COALESCE(m.winner_id, le.track_id)
     )",
    "UPDATE library_entries
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = library_entries.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2f. lyrics
    "DELETE FROM lyrics
     WHERE id NOT IN (
       SELECT MIN(l.id)
       FROM lyrics l
       LEFT JOIN _isrc_dedup_map m ON l.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, l.track_id), l.format
     )",
    "UPDATE lyrics
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = lyrics.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2f-bis. lyrics_versions (LY08b): el patrón documentado en 0121 —
    // UPDATE OR IGNORE mueve las versiones propias de la perdedora, deja en
    // ella la identidad compartida y el Pin que choca con el de la ganadora;
    // el DELETE retira lo que no pudo moverse. Sin abortar la transacción.
    "UPDATE OR IGNORE lyrics_versions
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = lyrics_versions.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    "DELETE FROM lyrics_versions WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2g. downloads
    "DELETE FROM downloads
     WHERE id NOT IN (
       SELECT MIN(d.id)
       FROM downloads d
       LEFT JOIN _isrc_dedup_map m ON d.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, d.track_id)
     )",
    "UPDATE downloads
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = downloads.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2h. track_artists
    "DELETE FROM track_artists
     WHERE rowid NOT IN (
       SELECT MIN(ta.rowid)
       FROM track_artists ta
       LEFT JOIN _isrc_dedup_map m ON ta.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, ta.track_id), ta.artist_id, COALESCE(ta.role, 'primary')
     )",
    "UPDATE track_artists
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = track_artists.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2i. track_credits
    "DELETE FROM track_credits
     WHERE rowid NOT IN (
       SELECT MIN(tc.rowid)
       FROM track_credits tc
       LEFT JOIN _isrc_dedup_map m ON tc.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, tc.track_id), tc.artist_id, tc.role
     )",
    "UPDATE track_credits
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = track_credits.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2j. download_queue
    "UPDATE download_queue
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = download_queue.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2k. enrichment_progress
    "DELETE FROM enrichment_progress
     WHERE id NOT IN (
       SELECT MIN(ep.id)
       FROM enrichment_progress ep
       LEFT JOIN _isrc_dedup_map m ON ep.track_id = m.loser_id
       GROUP BY COALESCE(m.winner_id, ep.track_id), ep.service
     )",
    "UPDATE enrichment_progress
     SET track_id = (SELECT m.winner_id FROM _isrc_dedup_map m WHERE m.loser_id = enrichment_progress.track_id)
     WHERE track_id IN (SELECT loser_id FROM _isrc_dedup_map)",
    // 2l. eliminar tracks perdedoras y soltar el mapa temporal
    "DELETE FROM tracks WHERE id IN (SELECT loser_id FROM _isrc_dedup_map)",
    "DROP TABLE IF EXISTS _isrc_dedup_map",
];

/// Secciones 2m y 2n de 0064, verbatim: normalizar todos los ISRCs restantes
/// y garantizar el índice único case-insensitive. Seguro tras la compuerta de
/// colisiones: si no quedan colisiones normalizadas, normalizar no puede
/// violar el índice.
const ISRC_NORMALIZE_AND_INDEX: &[&str] = &[
    "UPDATE tracks SET isrc = UPPER(REPLACE(TRIM(isrc), '-', '')) WHERE isrc IS NOT NULL",
    "DROP INDEX IF EXISTS idx_tracks_isrc_unique",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_tracks_isrc_unique ON tracks(isrc COLLATE NOCASE) WHERE isrc IS NOT NULL",
];

/// Secciones 3 y 4 de 0064, verbatim: dedup + índice único de origen en
/// track_sources y valores por defecto de SoundCloud. Idempotentes tal cual.
const TRACK_SOURCES_UNIQUE_AND_SOUNDCLOUD: &[&str] = &[
    "DELETE FROM track_sources WHERE id NOT IN (SELECT MIN(id) FROM track_sources GROUP BY service_id, service_track_id)",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_track_sources_service_track_unique ON track_sources(service_id, service_track_id)",
    "UPDATE services SET max_quality = 'lossy' WHERE name = 'soundcloud'",
    "UPDATE quality_preferences SET max_quality = 'lossy', preferred_format = 'mp3' WHERE service_name = 'soundcloud'",
];

fn hex_checksum(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Classifies SQLite "database is locked" failures (SQLITE_BUSY family, code 5) out of
/// stringified `sqlx::Error`s.
///
/// S195(c) — why this error class can STILL surface even though every pooled connection
/// runs `PRAGMA journal_mode = WAL` + `PRAGMA busy_timeout = 30000` (see `init_db`):
/// SQLite does NOT invoke the busy handler for `SQLITE_BUSY_SNAPSHOT`. That is exactly
/// what a DEFERRED transaction (`sqlx` `db.begin()`) gets when it reads first and writes
/// later while another writer commits in between — its read snapshot can no longer be
/// upgraded, so the statement fails immediately regardless of busy_timeout.
/// During a library import this races for real: the background `EnrichmentWorker`
/// (upserts into `enrichment_progress`, `UPDATE tracks SET enrichment_status = ...`)
/// and other pool writers interleave with import-time catalog upserts
/// (`enrich_and_persist_sync_track`: `BEGIN` → `SELECT artists` → `INSERT artists ...`).
/// A failed transaction rolls back completely, so retrying the WHOLE operation after a
/// short backoff is safe and removes the entire error class; see
/// `commands::service::enrich_persist_with_locked_retry`.
pub fn is_sqlite_locked_error(err: &str) -> bool {
    err.contains("database is locked")
        || err.contains("database table is locked")
        || err.contains("SQLITE_BUSY")
        || err.contains("(code: 5)")
}

/// #604: mensaje de usuario para un fallo de descarga por bloqueo de la base
/// de datos (código 5). Nunca expone el código ni el texto crudo del motor:
/// durante un sync de biblioteca la contención es esperada y la descarga se
/// reanuda sola cuando la sincronización libera la base de datos.
pub fn locked_db_user_message(sync_in_progress: bool) -> &'static str {
    if sync_in_progress {
        "No se puede descargar mientras se sincroniza la biblioteca; la descarga \
         quedó en cola y se reanudará automáticamente cuando termine la sincronización."
    } else {
        "La base de datos está ocupada; la descarga se reintentará automáticamente \
         en unos instantes."
    }
}

/// #609: aviso para un bloqueo al CREAR el job de encolado. Aquí no hay job ni
/// fila que reanudar, así que no puede prometer reintento automático: pide al
/// usuario que lo intente otra vez, y que espere al sync si hay uno activo.
pub fn locked_db_create_job_user_message(sync_in_progress: bool) -> &'static str {
    if sync_in_progress {
        "No se puede encolar mientras se sincroniza la biblioteca; cuando termine, \
         vuelve a intentarlo."
    } else {
        "La base de datos está ocupada; vuelve a intentarlo en unos instantes."
    }
}

/// #604: frontera de mensaje para errores de base de datos que llegan a la
/// UI. Los de bloqueo (código 5) se traducen al aviso claro de
/// [`locked_db_user_message`] según haya o no una sincronización en curso;
/// el resto pasa intacto.
pub async fn friendly_db_error_message(db: &DbPool, error: &str) -> String {
    if is_sqlite_locked_error(error) {
        let sync_in_progress = crate::sync::runs::has_any_running_run(db)
            .await
            .unwrap_or(false);
        locked_db_user_message(sync_in_progress).to_string()
    } else {
        error.to_string()
    }
}

/// #609: como [`friendly_db_error_message`], pero para el fallo al crear el
/// job: usa el aviso que pide reintentar en vez del que promete reanudación.
pub async fn friendly_db_create_job_error_message(db: &DbPool, error: &str) -> String {
    if is_sqlite_locked_error(error) {
        let sync_in_progress = crate::sync::runs::has_any_running_run(db)
            .await
            .unwrap_or(false);
        locked_db_create_job_user_message(sync_in_progress).to_string()
    } else {
        error.to_string()
    }
}

/// Ejecuta una escritura y registra el fallo sin propagarlo.
///
/// Esta es la frontera para los sitios que descartan el error con `let _ =`:
/// la política (qué se registra, con qué contexto y a qué nivel) vive aquí y
/// no se repite en cada llamada. El valor devuelto es `Some` si la escritura
/// se aplicó y `None` si falló, de modo que quien necesite saberlo pueda
/// consultarlo sin cambiar el flujo.
///
/// Cuando una escritura deba abortar la operación en vez de registrarse,
/// añade aquí la variante que propague: hoy no hay ningún llamador que la
/// necesite, así que no existe (YAGNI).
pub async fn write_or_log<T, E>(
    context: &'static str,
    result: impl std::future::Future<Output = Result<T, E>>,
) -> Option<T>
where
    E: std::fmt::Display,
{
    match result.await {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(
                context,
                error = %error,
                "escritura SQLx fallida (error no propagado)"
            );
            None
        }
    }
}

// ───────────────────────────────────────────────────────────────────────────
// Plantilla de BD migrada para tests
// ───────────────────────────────────────────────────────────────────────────
//
// Cada test que necesita el esquema completo arrancaba una BD `:memory:` y
// corría las ~140 migraciones: cientos de veces por suite y una vez por
// proceso bajo `cargo nextest` (que lanza CADA test en un proceso OS aparte).
// La plantilla se migra UNA vez y se clona por deserialización.
//
// Dos niveles de caché:
//
// 1. En proceso: `OnceLock<Arc<[u8]>>` con los bytes ya migrados. Instantáneo
//    cuando varios tests comparten binario (`cargo test`, doctests,
//    `batch_50_audit_test`).
// 2. Entre procesos (`nextest`): un fichero en el directorio temporal cuyo
//    nombre incluye el hash de todas las `(version, checksum)` embebidas. Así
//    una migración nueva (o editada) invalida la plantilla sola, sin limpiar a
//    mano. Se escribe a un `.tmp` y se renombra de forma atómica: si otro
//    proceso ganó la carrera se lee el fichero existente.
//
// Las utilidades son `pub` (no `#[cfg(test)]`) porque los integration tests de
// `src-tauri/tests/` compilan contra `syncify_tauri_lib` sin `cfg(test)`.

/// Bytes de la plantilla ya migrada, cacheados en el proceso.
static TEST_DB_TEMPLATE: OnceLock<Arc<[u8]>> = OnceLock::new();

/// Serializa la construcción de la plantilla dentro del proceso (la primera
/// tarea migra; las demás esperan y leen la caché).
static TEST_DB_TEMPLATE_INIT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Contador para dar un nombre único a cada `.tmp` de la carrera entre procesos.
static TEST_DB_TEMPLATE_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Huella de las migraciones embebidas: SHA-256 de `(version, checksum)` de
/// cada una, en orden. Cambia si se añade, borra o edita una migración.
fn migrations_fingerprint() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for migration in MIGRATOR.iter() {
        hasher.update(migration.version.to_le_bytes());
        hasher.update((migration.checksum.len() as u64).to_le_bytes());
        hasher.update(migration.checksum.as_ref());
    }
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Ruta de la plantilla compartida entre procesos.
fn test_db_template_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "syncify-test-db-template-v1-{}.sqlite",
        migrations_fingerprint()
    ))
}

/// Migra una BD `:memory:` desde cero y la serializa a bytes.
async fn build_test_db_template() -> Result<Vec<u8>, sqlx::Error> {
    let mut connection = sqlx::SqliteConnection::connect("sqlite::memory:").await?;
    MIGRATOR.run(&mut connection).await?;
    let serialized = connection.serialize(None).await?;
    connection.close().await.ok();
    Ok(serialized.as_ref().to_vec())
}

fn is_valid_sqlite_file(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SQLite format 3\0")
}

/// Lee la plantilla del disco o la construye y la publica de forma atómica.
async fn load_or_build_test_db_template() -> Arc<[u8]> {
    let path = test_db_template_path();
    if let Ok(bytes) = tokio::fs::read(&path).await {
        if is_valid_sqlite_file(&bytes) {
            return Arc::from(bytes);
        }
    }

    let built = match build_test_db_template().await {
        Ok(bytes) => bytes,
        Err(error) => panic!("no se pudo migrar la plantilla de BD de tests: {error}"),
    };

    let unique = TEST_DB_TEMPLATE_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), unique));
    if tokio::fs::write(&tmp, &built).await.is_ok() {
        match tokio::fs::rename(&tmp, &path).await {
            Ok(()) => {}
            Err(_) => {
                // Otro proceso publicó primero (p. ej. rename no reemplaza en
                // Windows). Preferimos el fichero ganador y descartamos el tmp.
                let _ = tokio::fs::remove_file(&tmp).await;
                if let Ok(existing) = tokio::fs::read(&path).await {
                    if is_valid_sqlite_file(&existing) {
                        return Arc::from(existing);
                    }
                }
            }
        }
    } else {
        let _ = tokio::fs::remove_file(&tmp).await;
    }

    Arc::from(built)
}

/// Bytes de la plantilla migrada (caché en proceso; primer acceso migra).
pub async fn test_db_template_bytes() -> Arc<[u8]> {
    if let Some(bytes) = TEST_DB_TEMPLATE.get() {
        return bytes.clone();
    }
    let _guard = TEST_DB_TEMPLATE_INIT.lock().await;
    if let Some(bytes) = TEST_DB_TEMPLATE.get() {
        return bytes.clone();
    }
    let bytes = load_or_build_test_db_template().await;
    let _ = TEST_DB_TEMPLATE.set(bytes.clone());
    bytes
}

/// Pool `:memory:` con el esquema completo, clonado de la plantilla.
///
/// Una sola conexión, sin `idle_timeout` ni `max_lifetime`: la conexión
/// deserializada nunca se recicla por una vacía.
async fn cloned_memory_pool(foreign_keys: bool) -> DbPool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect("sqlite::memory:")
        .await
        .expect("conectar SQLite en memoria para clonar la plantilla de tests");

    let bytes = test_db_template_bytes().await;
    let owned = SqliteOwnedBuf::try_from(bytes.as_ref())
        .expect("los bytes de la plantilla no pueden estar vacíos");
    let mut connection = pool
        .acquire()
        .await
        .expect("adquirir la conexión única del pool de tests");
    connection
        .deserialize(None, owned, false)
        .await
        .expect("deserializar la plantilla de BD de tests");
    if foreign_keys {
        connection
            .execute("PRAGMA foreign_keys = ON;")
            .await
            .expect("activar foreign_keys en el pool de tests");
    }
    drop(connection);
    pool
}

/// Pool `:memory:` con todas las migraciones aplicadas, clonado de la
/// plantilla. Sustituye al patrón «conectar a `:memory:` y correr
/// `sqlx::migrate!`» de los tests que solo quieren el esquema completo.
pub async fn test_migrated_memory_pool() -> DbPool {
    cloned_memory_pool(false).await
}

/// Igual que [`test_migrated_memory_pool`] pero con `PRAGMA foreign_keys = ON`
/// en la conexión, para los tests que verifican integridad referencial.
pub async fn test_migrated_memory_pool_with_foreign_keys() -> DbPool {
    cloned_memory_pool(true).await
}

/// Escribe la plantilla migrada en `path`, para tests que necesitan un fichero
/// (varias conexiones, `cache=shared`, WAL…) en vez de `:memory:`. Los pragmas
/// los configura después el propio test al abrir el fichero.
pub async fn populate_migrated_file_db(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let bytes = test_db_template_bytes().await;
    tokio::fs::write(path, bytes.as_ref()).await
}

/// Opciones SQLite rápidas solo para tests en disco (`journal_mode=MEMORY`,
/// `synchronous=OFF`). Evita flushes síncronos en NTFS al migrar o sembrar
/// bases desechables (incluidos los tests de upgrade paso a paso).
#[cfg(any(test, feature = "test-helpers"))]
pub fn test_fast_file_connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Memory)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Off)
}

/// Provisiona un fichero SQLite aislado en `path` desde la plantilla migrada y
/// abre un pool de 1 conexión con pragmas rápidos de test.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn test_migrated_file_pool(path: &Path) -> DbPool {
    populate_migrated_file_db(path)
        .await
        .expect("poblar plantilla de BD migrada en fichero");
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(test_fast_file_connect_options(path))
        .await
        .expect("abrir pool SQLite de test desde plantilla")
}

/// Migrador embebido compartido para tests que necesitan inspeccionar metadatos
/// de migraciones (p. ej. `description` o `version`) sin volver a expandir
/// `sqlx::migrate!`.
#[cfg(any(test, feature = "test-helpers"))]
pub fn test_migrator() -> &'static Migrator {
    &MIGRATOR
}

/// Construye un [`Migrator`] acotado hasta `max_version` (incluida), o con
/// todas las migraciones si `max_version` es `None`, a partir del
/// `static MIGRATOR` embebido.
#[cfg(any(test, feature = "test-helpers"))]
pub fn test_migrator_through(max_version: Option<i64>) -> Migrator {
    Migrator {
        migrations: std::borrow::Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| max_version.is_none_or(|max| migration.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

/// Aplica sobre `pool` (en memoria o en fichero) las migraciones reales hasta
/// `max_version` (incluida), o todas si es `None`.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_test_migrations_through(pool: &DbPool, max_version: Option<i64>) {
    if max_version.is_none() {
        MIGRATOR
            .run(pool)
            .await
            .expect("ejecutar todas las migraciones reales en pool de tests");
        return;
    }
    test_migrator_through(max_version)
        .run(pool)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "ejecutar migraciones reales hasta {:?} en pool de tests: {error}",
                max_version
            )
        });
}

/// Pool `:memory:` con migraciones reales aplicadas hasta `max_version`
/// (incluida).
///
/// Si `max_version` es `None`, delega en las plantillas cacheadas de esquema
/// completo ([`test_migrated_memory_pool`] /
/// [`test_migrated_memory_pool_with_foreign_keys`]). Si se indica un límite de
/// versión, crea una conexión única en memoria y aplica las migraciones reales
/// hasta esa versión.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn test_memory_pool_through(max_version: Option<i64>, foreign_keys: bool) -> DbPool {
    if max_version.is_none() {
        return if foreign_keys {
            test_migrated_memory_pool_with_foreign_keys().await
        } else {
            test_migrated_memory_pool().await
        };
    }
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect("sqlite::memory:")
        .await
        .expect("conectar SQLite en memoria para migración parcial de tests");
    if foreign_keys {
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await
            .expect("activar foreign_keys en el pool de tests");
    }
    run_test_migrations_through(&pool, max_version).await;
    pool
}

#[cfg(test)]
mod write_boundary_tests {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Arranque con splash: saber antes de crear Tauri si hay migraciones
    /// pendientes, y aplicarlas con el mismo camino que `init_db`.
    #[tokio::test]
    async fn premigrate_applies_only_what_is_pending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("syncify.db");
        assert_eq!(pending_migration_count(&db_path).await, None);
        assert!(!db_path.exists(), "la lectura no debe crear la BD");

        let options = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true);
        let connection = sqlx::SqliteConnection::connect_with(&options)
            .await
            .expect("create");
        connection.close().await.expect("close");
        // BD vacía sin tabla de migraciones: todo pendiente.
        assert_eq!(
            pending_migration_count(&db_path).await,
            Some(MIGRATOR.iter().count())
        );

        premigrate(&db_path).await.expect("premigrate");
        assert_eq!(pending_migration_count(&db_path).await, Some(0));

        // Simula una versión nueva del binario: la última migración sin aplicar.
        let last = MIGRATOR
            .iter()
            .map(|m| m.version)
            .max()
            .expect("migrations");
        let mut connection = sqlx::SqliteConnection::connect_with(&options)
            .await
            .expect("reopen");
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
            .bind(last)
            .execute(&mut connection)
            .await
            .expect("delete row");
        connection.close().await.expect("close");
        assert_eq!(pending_migration_count(&db_path).await, Some(1));
    }

    /// La plantilla clonada trae el esquema completo, `_sqlx_migrations` con
    /// todas las versiones aplicadas y una BD íntegra.
    #[tokio::test]
    async fn test_template_has_full_schema_and_migrations_table() {
        let pool = test_migrated_memory_pool().await;
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&pool)
                .await
                .expect("_sqlx_migrations");
        assert_eq!(applied as usize, MIGRATOR.iter().count());

        let tracks_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'tracks'",
        )
        .fetch_one(&pool)
        .await
        .expect("sqlite_master");
        assert_eq!(tracks_table, 1, "el esquema completo está presente");

        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await
            .expect("integrity_check");
        assert_eq!(integrity, "ok");
    }

    /// La copia en fichero es una BD completa y legible por un pool normal.
    #[tokio::test]
    async fn test_template_file_copy_is_a_complete_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("template.sqlite");
        populate_migrated_file_db(&path)
            .await
            .expect("poblar plantilla en fichero");

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&format!("sqlite:{}", path.display()))
            .await
            .expect("abrir la copia");
        let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .expect("_sqlx_migrations");
        assert_eq!(applied as usize, MIGRATOR.iter().count());
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await
            .expect("integrity_check");
        assert_eq!(integrity, "ok");
    }

    /// `test_migrated_file_pool` abre una copia aislada con el esquema completo
    /// y pragmas rápidos (`journal_mode=memory`, `synchronous=0`) para tests.
    #[tokio::test]
    async fn test_migrated_file_pool_is_complete_isolated_and_fast() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path_a = dir.path().join("a.sqlite");
        let path_b = dir.path().join("b.sqlite");

        let (pool_a, pool_b) = tokio::join!(
            test_migrated_file_pool(&path_a),
            test_migrated_file_pool(&path_b),
        );

        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&pool_a)
                .await
                .expect("_sqlx_migrations");
        assert_eq!(applied as usize, MIGRATOR.iter().count());

        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool_a)
            .await
            .expect("PRAGMA journal_mode");
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&pool_a)
            .await
            .expect("PRAGMA synchronous");
        assert_eq!(journal_mode.to_ascii_lowercase(), "memory");
        assert_eq!(synchronous, 0);

        sqlx::query("INSERT INTO tracks (title) VALUES ('solo en fichero A')")
            .execute(&pool_a)
            .await
            .expect("insert A");
        let in_b: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE title = 'solo en fichero A'")
                .fetch_one(&pool_b)
                .await
                .expect("count B");
        assert_eq!(in_b, 0, "pool_b debe estar aislado de pool_a");

        pool_a.close().await;
        pool_b.close().await;
    }

    /// `test_fast_file_connect_options` configura pragmas rápidos para upgrades
    /// paso a paso en disco.
    #[tokio::test]
    async fn test_fast_file_connect_options_sets_memory_journal_and_sync_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stepwise.sqlite");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(test_fast_file_connect_options(&path))
            .await
            .expect("connect fast file pool");

        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .expect("PRAGMA journal_mode");
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&pool)
            .await
            .expect("PRAGMA synchronous");
        assert_eq!(journal_mode.to_ascii_lowercase(), "memory");
        assert_eq!(synchronous, 0);
        pool.close().await;
    }

    /// Dos clones son BDs independientes: una escritura en A no existe en B.
    #[tokio::test]
    async fn test_template_clones_are_isolated() {
        let a = test_migrated_memory_pool().await;
        let b = test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (title) VALUES ('solo en A')")
            .execute(&a)
            .await
            .expect("insert A");
        let in_a: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE title = 'solo en A'")
            .fetch_one(&a)
            .await
            .expect("count A");
        let in_b: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE title = 'solo en A'")
            .fetch_one(&b)
            .await
            .expect("count B");
        assert_eq!(in_a, 1);
        assert_eq!(in_b, 0, "el clon B no ve la escritura de A");
    }

    /// La variante FK activa `PRAGMA foreign_keys` y lo hace cumplir.
    #[tokio::test]
    async fn test_template_foreign_keys_variant_enforces_pragma() {
        let pool = test_migrated_memory_pool_with_foreign_keys().await;
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .expect("pragma");
        assert_eq!(enabled, 1);

        let orphan = sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) \
             VALUES (999999, 999999, 0)",
        )
        .execute(&pool)
        .await;
        assert!(orphan.is_err(), "una FK huérfana debe rechazarse");
    }

    /// Clonar en paralelo es seguro (mismos bytes, BDs distintas).
    #[test]
    fn test_template_concurrent_clones_are_safe() {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| {
                    let runtime = tokio::runtime::Runtime::new().expect("runtime");
                    runtime.block_on(async {
                        let pool = test_migrated_memory_pool().await;
                        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM _sqlx_migrations")
                            .fetch_one(&pool)
                            .await
                            .expect("count migraciones")
                    })
                })
            })
            .collect();
        for handle in handles {
            assert!(handle.join().expect("join") > 0);
        }
    }

    /// #604: el aviso de bloqueo nunca expone el código ni el texto crudo del
    /// motor; con sync en curso nombra la sincronización y promete reanudar.
    #[test]
    fn s604_locked_db_user_message_never_shows_the_engine_code() {
        let generic = locked_db_user_message(false);
        let during_sync = locked_db_user_message(true);
        for message in [generic, during_sync] {
            assert!(
                !message.contains("code: 5") && !message.contains("código 5"),
                "el aviso no expone el código: {message}"
            );
            assert!(
                !message.contains("database is locked"),
                "el aviso no repite el texto del motor: {message}"
            );
            assert!(message.contains("reanudará") || message.contains("reintentará"));
        }
        assert!(
            during_sync.contains("sincroniza"),
            "con sync activo el aviso nombra la sincronización: {during_sync}"
        );
    }

    /// #609: al fallar la creación del job no hay job ni fila que reanudar,
    /// así que el aviso pide reintentar y, con sync activo, esperar a que
    /// termine; nunca promete reanudación automática.
    #[test]
    fn s609_create_job_lock_message_asks_to_retry_without_promising_requeue() {
        for message in [
            locked_db_create_job_user_message(false),
            locked_db_create_job_user_message(true),
        ] {
            assert!(
                message.contains("vuelve a intentarlo"),
                "el aviso pide reintentar: {message}"
            );
            assert!(
                !message.contains("reanudará") && !message.contains("quedó en cola"),
                "sin job ni fila no se puede prometer reanudación: {message}"
            );
            assert!(
                !message.contains("code: 5")
                    && !message.contains("código 5")
                    && !message.contains("database is locked"),
                "el aviso no expone el texto del motor: {message}"
            );
        }
        let during_sync = locked_db_create_job_user_message(true);
        assert!(
            during_sync.contains("sincroniza") && during_sync.contains("termine"),
            "con sync activo el aviso pide esperar a que termine: {during_sync}"
        );
    }

    #[test]
    fn s195_classifies_sqlite_locked_errors() {
        // Exact production signature from the S195 owner report (1 failure / ~8,974):
        assert!(is_sqlite_locked_error(
            "error returned from database: (code: 5) database is locked"
        ));
        assert!(is_sqlite_locked_error("database table is locked"));
        assert!(is_sqlite_locked_error("SQLITE_BUSY: pool busy"));

        // Non-locked failures must NOT be retried by callers of this classifier.
        assert!(!is_sqlite_locked_error(
            "error returned from database: (code: 2067) UNIQUE constraint failed: artists.name"
        ));
        assert!(!is_sqlite_locked_error(
            "Failed to insert artist 'X': column null"
        ));
    }

    /// #559: disco lleno (SQLITE_FULL / ENOSPC) no es corrupción ni bloqueo, y
    /// debe reconocerse también cuando llega envuelto en `MigrateError`.
    #[test]
    fn s559_classifies_disk_full_errors() {
        let io_full = || {
            sqlx::Error::Io(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "no space left on device",
            ))
        };
        assert!(is_disk_full_error(&io_full()));
        assert!(is_disk_full_error(&MigrateError::Execute(io_full()).into()));
        assert!(is_disk_full_message(
            "error returned from database: (code: 13) database or disk is full"
        ));
        assert!(is_disk_full_message(
            "SQLITE_FULL: database or disk is full"
        ));

        // Ni corrupción ni bloqueo: cada clase tiene su propio camino.
        assert!(!is_disk_full_error(&sqlx::Error::PoolTimedOut));
        assert!(!is_disk_full_error(&sqlx::Error::RowNotFound));
        assert!(!is_disk_full_error(&sqlx::Error::Protocol(
            "malformed database".to_string()
        )));
        assert!(!is_corruption_error(&io_full()));
    }

    /// #559: el aviso de disco lleno nombra la causa y la ruta de la BD.
    #[test]
    fn s559_disk_full_notice_names_the_cause_and_the_database_path() {
        let path = Path::new("/home/u/.local/share/com.syncify.app/syncify.db");
        let message = disk_full_error_description(path);
        assert!(
            message.contains(&path.display().to_string()),
            "el aviso debe incluir la ruta de la BD: {message}"
        );
        let lower = message.to_lowercase();
        assert!(
            lower.contains("disco") && lower.contains("espacio"),
            "el aviso debe nombrar el disco lleno / sin espacio: {message}"
        );
    }

    /// #559: los errores I/O genéricos de SQLite (como `SQLITE_IOERR_SHMSIZE = 4874`)
    /// no se clasifican solos como disco lleno, sino únicamente cuando el sistema
    /// de ficheros corrobora falta de espacio en el directorio de la BD.
    #[test]
    fn s559_sqlite_storage_io_errors_require_filesystem_corroboration() {
        assert!(!is_disk_full_error(&sqlx::Error::Protocol(
            "disk I/O error".to_string()
        )));
        assert!(!is_disk_full_message(
            "error returned from database: (code: 4874) disk I/O error"
        ));

        // #640: `SQLITE_CANTOPEN` (14) es lo que devuelve SQLite sin inodos
        // libres; la sonda de 64 KiB decide si es disco lleno.
        for code in ["4874", "4618", "5386", "778", "10", "14"] {
            assert!(
                is_sqlite_storage_io_error_code(Some(code)),
                "código I/O esperado: {code}"
            );
        }
        for code in ["11", "5", "13"] {
            assert!(
                !is_sqlite_storage_io_error_code(Some(code)),
                "no debe tratarse como I/O ambiguo: {code}"
            );
        }
        assert!(!is_sqlite_storage_io_error_code(None));

        let dir = tempfile::tempdir().expect("tempdir");
        let writable_db = dir.path().join("syncify.db");
        assert!(
            corroborate_disk_full_for_path(&writable_db).is_none(),
            "en un directorio con espacio no debe corroborar disco lleno"
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".syncify-space-probe-")
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "la sonda debe limpiar su temporal: {leftovers:?}"
        );
        assert!(corroborate_disk_full_for_path(Path::new(":memory:")).is_none());
    }

    #[tokio::test]
    async fn log04_read_only_persisted_settings_and_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("syncify.db");
        let missing = dir.path().join("missing.db");
        assert_eq!(read_persisted_logging_settings(&missing).await, None);
        assert!(!missing.exists(), "la lectura no debe crear la BD");

        let options = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true);
        let mut writer = sqlx::SqliteConnection::connect_with(&options)
            .await
            .expect("writer");
        sqlx::query("PRAGMA journal_mode = WAL")
            .execute(&mut writer)
            .await
            .expect("WAL de prueba");
        assert_eq!(read_persisted_logging_settings(&db_path).await, None);
        sqlx::query(
            "CREATE TABLE advanced_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                log_level TEXT NOT NULL DEFAULT 'info',
                log_to_file INTEGER NOT NULL DEFAULT 1
            )",
        )
        .execute(&mut writer)
        .await
        .expect("tabla como migración 0016");
        assert_eq!(read_persisted_logging_settings(&db_path).await, None);

        sqlx::query(
            "INSERT INTO advanced_settings (id, log_level, log_to_file) VALUES (1, 'debug', 1)",
        )
        .execute(&mut writer)
        .await
        .expect("seed true");
        assert_eq!(
            read_persisted_logging_settings(&db_path).await,
            Some((true, "debug".to_string()))
        );

        sqlx::query(
            "UPDATE advanced_settings SET log_to_file = 0, log_level = 'warn' WHERE id = 1",
        )
        .execute(&mut writer)
        .await
        .expect("seed false");
        assert_eq!(
            read_persisted_logging_settings(&db_path).await,
            Some((false, "warn".to_string()))
        );
        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut writer)
            .await
            .expect("journal mode");
        assert_eq!(journal_mode, "wal", "la lectura no altera journal_mode");
        writer.close().await.expect("close writer");
    }

    #[test]
    fn log04_native_bd_wins_over_legacy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let native = dir.path().join("native.db");
        let legacy = dir.path().join("legacy.db");
        std::fs::File::create(&native).expect("native");
        std::fs::File::create(&legacy).expect("legacy");
        assert_eq!(
            existing_db_path(native.clone(), Some(legacy)),
            Some(native),
            "si existe la BD nativa, se lee esa y no la legacy"
        );

        let missing_native = dir.path().join("nope.db");
        let legacy = dir.path().join("legacy.db");
        assert_eq!(
            existing_db_path(missing_native.clone(), Some(legacy.clone())),
            Some(legacy),
            "sin BD nativa se lee la legacy antes de que la migre get_db_path"
        );
        assert_eq!(
            existing_db_path(missing_native, None),
            None,
            "sin ninguna BD debe ser None"
        );
    }
}

/// Get the database file path, creating directories and migrating if necessary
pub async fn get_db_path(app_handle: &tauri::AppHandle) -> PathBuf {
    let db_dir = app_handle
        .path()
        .app_local_data_dir()
        .expect("No app local data dir available");

    tokio::fs::create_dir_all(&db_dir).await.ok();

    let new_db_path = db_dir.join("syncify.db");

    // Migration logic from legacy CWD/exe-based path to OS-native app data path
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()));

    let old_db_path = exe_dir.as_ref().map(|d| d.join("data").join("syncify.db"));

    if let Some(old_path) = old_db_path {
        if old_path.exists() && !new_db_path.exists() {
            tracing::info!("Migrating pre-existing legacy database to OS app data directory...");
            if let Err(e) = tokio::fs::rename(&old_path, &new_db_path).await {
                tracing::error!(
                    "Failed to migrate database (old path: {}): {}",
                    old_path.display(),
                    e
                );
            } else {
                tracing::info!(
                    "Database successfully migrated to {}",
                    new_db_path.display()
                );

                // Attempt to move WAL and SHM files if they exist
                if let Some(parent) = exe_dir {
                    let old_wal = parent.join("data").join("syncify.db-wal");
                    let old_shm = parent.join("data").join("syncify.db-shm");
                    let new_wal = db_dir.join("syncify.db-wal");
                    let new_shm = db_dir.join("syncify.db-shm");
                    let _ = tokio::fs::rename(&old_wal, &new_wal).await;
                    let _ = tokio::fs::rename(&old_shm, &new_shm).await;
                }
            }
        }
    }

    new_db_path
}

/// Localiza la BD a leer ANTES de inicializar el subscriber (LOG-04), sin
/// crear directorios ni mover ficheros. Misma ruta nativa y misma prioridad
/// que [`get_db_path`]; si la BD aún no se migró, lee la ruta legacy que
/// `get_db_path` migrará después de instalar el subscriber.
pub fn existing_db_path_for_logging(
    app_local_data_dir: PathBuf,
    exe_path: Option<PathBuf>,
) -> Option<PathBuf> {
    let native_path = app_local_data_dir.join("syncify.db");
    let legacy_path =
        exe_path.and_then(|exe| exe.parent().map(|dir| dir.join("data").join("syncify.db")));
    existing_db_path(native_path, legacy_path)
}

pub fn existing_db_path(native_path: PathBuf, legacy_path: Option<PathBuf>) -> Option<PathBuf> {
    if native_path.is_file() {
        Some(native_path)
    } else {
        legacy_path.filter(|path| path.is_file())
    }
}

/// Ruta de la BD de la app sin `AppHandle`, para comprobarla antes de crear
/// Tauri. Misma resolución que `existing_db_path_for_logging`.
pub fn existing_app_database_path() -> Option<PathBuf> {
    let data_dir = dirs::data_local_dir()?.join("com.syncify.app");
    existing_db_path_for_logging(data_dir, std::env::current_exe().ok())
}

/// Ruta donde vive (o se creará) la BD de la app sin `AppHandle`, para
/// coordinar `<db>.instance.lock` también en el primer arranque (#559, #560).
pub fn app_database_path() -> Option<PathBuf> {
    if let Some(existing) = existing_app_database_path() {
        return Some(existing);
    }
    Some(
        dirs::data_local_dir()?
            .join("com.syncify.app")
            .join("syncify.db"),
    )
}

/// `true` si la BD existente está dañada. Es una lectura: `quick_check` no
/// modifica el fichero. Si no se puede abrir o consultar por otro motivo
/// (bloqueo, permisos), devuelve `false` y el arranque normal decide.
pub async fn database_is_corrupt(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let mut connection = match sqlx::SqliteConnection::connect_with(&options).await {
        Ok(connection) => connection,
        Err(error) => return is_corruption_error(&error),
    };
    let result = sqlx::query_scalar::<_, String>("PRAGMA quick_check")
        .fetch_all(&mut connection)
        .await;
    connection.close().await.ok();
    match result {
        Ok(rows) => rows.iter().any(|row| !row.eq_ignore_ascii_case("ok")),
        Err(error) => is_corruption_error(&error),
    }
}

/// Reconoce el error de SQLite de un fichero dañado, también cuando sqlx lo
/// envuelve en `MigrateError` (el camino real de `init_db`).
pub fn is_corruption_error(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(database) => {
            let code = database.code().unwrap_or_default();
            let message = database.message().to_ascii_lowercase();
            code.as_ref() == "11"
                || message.contains("malformed")
                || message.contains("not a database")
                || message.contains("database disk image is malformed")
        }
        sqlx::Error::Migrate(migrate) => match migrate.as_ref() {
            MigrateError::Execute(inner) | MigrateError::ExecuteMigration(inner, _) => {
                is_corruption_error(inner)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Reconoce un fallo por falta de espacio (SQLITE_FULL, ENOSPC). El disco lleno
/// no es corrupción: la BD puede estar intacta y solo no admite escrituras.
pub fn is_disk_full_error(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(database) => {
            database.code().as_deref() == Some("13") || is_disk_full_message(database.message())
        }
        sqlx::Error::Io(io) => is_disk_full_io_error(io),
        sqlx::Error::Migrate(migrate) => match migrate.as_ref() {
            MigrateError::Execute(inner) | MigrateError::ExecuteMigration(inner, _) => {
                is_disk_full_error(inner)
            }
            _ => false,
        },
        other => is_disk_full_message(&other.to_string()),
    }
}

fn is_disk_full_io_error(error: &std::io::Error) -> bool {
    let disk_full_errno = match error.raw_os_error() {
        // ENOSPC en Unix y en el CRT de Windows.
        Some(28) => true,
        // ERROR_DISK_FULL en Win32 (en Linux errno 112 es EHOSTDOWN).
        #[cfg(windows)]
        Some(112) => true,
        _ => false,
    };
    error.kind() == std::io::ErrorKind::StorageFull
        || disk_full_errno
        || is_disk_full_message(&error.to_string())
}

/// Mensajes con los que SQLite y el sistema operativo informan de disco lleno.
fn is_disk_full_message(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("database or disk is full")
        || message.contains("disk is full")
        || message.contains("disk full")
        || message.contains("no space left on device")
        || message.contains("sqlite_full")
        || message.contains("(code: 13)")
}

static SPACE_PROBE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Códigos de error I/O de SQLite que pueden encubrir `ENOSPC`/`ERROR_DISK_FULL`
/// (p. ej. `SQLITE_IOERR_SHMSIZE = 4874` al recrear `-shm` en una BD en modo WAL).
/// Nunca se tratan como disco lleno por sí solos: solo disparan la corroboración
/// sobre el sistema de ficheros.
fn is_sqlite_storage_io_error_code(code: Option<&str>) -> bool {
    matches!(code, Some("4874" | "4618" | "5386" | "778" | "10" | "14"))
}

fn is_sqlite_storage_io_error(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(database) => {
            is_sqlite_storage_io_error_code(database.code().as_deref())
        }
        sqlx::Error::Migrate(migrate) => match migrate.as_ref() {
            MigrateError::Execute(inner) | MigrateError::ExecuteMigration(inner, _) => {
                is_sqlite_storage_io_error(inner)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Corrobora si el directorio de `db_path` está sin espacio intentando escribir
/// 64 KiB (2× la región inicial de `-shm`) en un fichero temporal que siempre se
/// elimina. Solo devuelve `Some(io_err)` cuando el SO confirma `StorageFull`/`ENOSPC`/
/// `ERROR_DISK_FULL`; errores de permisos o hardware devuelven `None`.
fn corroborate_disk_full_for_path(db_path: &Path) -> Option<std::io::Error> {
    if db_path.as_os_str().is_empty() || db_path == Path::new(":memory:") {
        return None;
    }
    let dir = match db_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let seq = SPACE_PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let probe_path = dir.join(format!(
        ".syncify-space-probe-{}-{}.tmp",
        std::process::id(),
        seq
    ));
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&probe_path)?;
        file.write_all(&[0u8; 64 * 1024])?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&probe_path);
    match write_result {
        Err(io_err) if is_disk_full_io_error(&io_err) => Some(io_err),
        _ => None,
    }
}

/// Si SQLite devolvió un error I/O de almacenamiento (como `SQLITE_IOERR_SHMSIZE`)
/// y el sistema de ficheros confirma falta de espacio, devuelve ese `io::Error`
/// real para que el arranque muestre el aviso de disco lleno. En cualquier otro
/// caso preserva el error original intacto.
fn normalize_disk_full_error(error: sqlx::Error, db_path: Option<&Path>) -> sqlx::Error {
    if is_disk_full_error(&error) {
        return error;
    }
    if is_sqlite_storage_io_error(&error) {
        if let Some(io_err) = db_path.and_then(corroborate_disk_full_for_path) {
            return sqlx::Error::Io(io_err);
        }
    }
    error
}

/// Resultado de apartar una BD dañada bajo bloqueo exclusivo entre lanzamientos.
#[derive(Debug, PartialEq, Eq)]
pub enum DamagedDbRecovery {
    /// La BD seguía dañada bajo el lock y se movió a la copia fechada.
    Renamed(PathBuf),
    /// La BD ya no estaba dañada al adquirir el lock (p. ej. otra instancia ya
    /// la recuperó y creó una BD nueva); no se toca el fichero.
    NoLongerDamaged,
}

/// Lock exclusivo sostenido en `<db>.instance.lock` durante toda la vida de
/// la instancia activa (#559, #560). Impide que un segundo lanzamiento
/// compruebe o recupere la BD mientras esta instancia corre.
#[derive(Debug)]
pub struct InstanceLock {
    _file: std::fs::File,
}

#[derive(Debug)]
enum InstanceLockAttempt {
    Acquired(InstanceLock),
    AlreadyHeld,
    Failed(std::io::Error),
}

fn try_acquire_instance_lock(path: &Path) -> InstanceLockAttempt {
    let lock_path = path_with_suffix(path, ".instance.lock");
    if let Some(parent) = lock_path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            return InstanceLockAttempt::Failed(error);
        }
    }
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(file) => file,
        Err(error) => return InstanceLockAttempt::Failed(error),
    };
    match file.try_lock() {
        Ok(()) => InstanceLockAttempt::Acquired(InstanceLock { _file: file }),
        Err(std::fs::TryLockError::WouldBlock) => InstanceLockAttempt::AlreadyHeld,
        Err(std::fs::TryLockError::Error(error)) => InstanceLockAttempt::Failed(error),
    }
}

/// Resultado de la comprobación previa a la ventana sobre la BD (#559, #560).
#[derive(Debug)]
pub enum StartupDbCheck {
    /// La comprobación pasó (o la BD dañada se apartó); el lock se mantiene
    /// vivo hasta cerrar el proceso.
    Proceed(Option<InstanceLock>),
    /// Otra instancia ya sostiene `<db>.instance.lock`: se omiten comprobación
    /// y recuperación para que `tauri-plugin-single-instance` reenvíe y salga.
    SkippedAnotherInstanceRunning,
    /// El usuario eligió salir sin tocar la BD (o ya no estaba dañada tras
    /// competir con otro lanzamiento): salir con código 0.
    ExitCancelled,
    /// El usuario eligió empezar de cero pero el bloqueo o el renombrado
    /// fallaron: mostrar error nativo y salir con código distinto de 0.
    ExitFailed { path: PathBuf, reason: String },
}

/// Decisión tras detectar una BD dañada y preguntar al usuario (#559).
#[derive(Debug, PartialEq, Eq)]
pub enum CorruptDbOutcome {
    /// El usuario eligió empezar de cero y la copia dañada se conservó.
    Recovered(PathBuf),
    /// El usuario eligió salir sin tocar la BD (código de salida 0).
    Cancelled,
    /// La BD ya no estaba dañada al adquirir el lock de recuperación (otra
    /// instancia la recuperó); no se toca el fichero.
    NoLongerDamaged,
    /// El usuario eligió empezar de cero pero el bloqueo o el renombrado
    /// fallaron; hay que mostrar un error y salir con código distinto de 0.
    Failed(String),
}

/// Comprueba si la BD está dañada antes de crear la ventana y adquiere
/// `<db>.instance.lock` para toda la vida del proceso (#559, #560).
pub fn check_database_before_window(rt: &tokio::runtime::Runtime, path: &Path) -> StartupDbCheck {
    check_database_before_window_with(
        rt,
        path,
        || prompt_corrupt_database_choice(path),
        |p| rt.block_on(recover_damaged_database(p)),
    )
}

fn check_database_before_window_with<F, R>(
    rt: &tokio::runtime::Runtime,
    path: &Path,
    choose_start_fresh: F,
    recover: R,
) -> StartupDbCheck
where
    F: FnOnce() -> bool,
    R: FnOnce(&Path) -> std::io::Result<DamagedDbRecovery>,
{
    let initial_lock = match try_acquire_instance_lock(path) {
        InstanceLockAttempt::AlreadyHeld => {
            eprintln!(
                "Syncify: otra instancia ya usa la base de datos; se omite la comprobación previa: {}",
                path.display()
            );
            return StartupDbCheck::SkippedAnotherInstanceRunning;
        }
        InstanceLockAttempt::Acquired(lock) => Some(lock),
        InstanceLockAttempt::Failed(error) => {
            eprintln!(
                "Syncify: no se pudo adquirir el lock de instancia ({}): {}",
                path.display(),
                error
            );
            None
        }
    };

    if let Err(error) = finish_interrupted_damaged_move(path) {
        return StartupDbCheck::ExitFailed {
            path: path.to_path_buf(),
            reason: format!("no se pudo terminar de apartar la BD dañada: {error}"),
        };
    }

    if !rt.block_on(database_is_corrupt(path)) {
        return StartupDbCheck::Proceed(initial_lock);
    }

    // Soltar el lock de instancia mientras el usuario decide en el diálogo:
    // todavía no existe el listener de instancia única de Tauri.
    drop(initial_lock);

    match handle_corrupt_database_with(path, choose_start_fresh, recover) {
        CorruptDbOutcome::Recovered(_) => match try_acquire_instance_lock(path) {
            InstanceLockAttempt::Acquired(lock) => StartupDbCheck::Proceed(Some(lock)),
            InstanceLockAttempt::AlreadyHeld => StartupDbCheck::SkippedAnotherInstanceRunning,
            InstanceLockAttempt::Failed(error) => {
                eprintln!(
                    "Syncify: no se pudo adquirir el lock de instancia tras recuperar ({}): {}",
                    path.display(),
                    error
                );
                StartupDbCheck::Proceed(None)
            }
        },
        CorruptDbOutcome::Cancelled | CorruptDbOutcome::NoLongerDamaged => {
            StartupDbCheck::ExitCancelled
        }
        CorruptDbOutcome::Failed(reason) => StartupDbCheck::ExitFailed {
            path: path.to_path_buf(),
            reason,
        },
    }
}

fn prompt_corrupt_database_choice(path: &Path) -> bool {
    let start_fresh = "Empezar con una base de datos nueva";
    let quit = "Salir";
    let description = format!(
        "La base de datos de Syncify está dañada y no se puede abrir:\n\n{}\n\n\
         El archivo dañado no se ha modificado. Si empiezas con una base de datos \
         nueva, se guardará una copia fechada junto al original.\n\n\
         ¿Qué quieres hacer?",
        path.display()
    );
    show_damaged_database_dialog(&description, start_fresh, quit)
}

/// Pregunta al usuario qué hacer con una BD dañada. Distingue recuperación
/// completada, cancelación («Salir»), BD ya sana y fallo de bloqueo/renombrado.
pub fn handle_corrupt_database(rt: &tokio::runtime::Runtime, path: &Path) -> CorruptDbOutcome {
    handle_corrupt_database_with(
        path,
        || prompt_corrupt_database_choice(path),
        |p| rt.block_on(recover_damaged_database(p)),
    )
}

fn handle_corrupt_database_with<F, R>(
    path: &Path,
    choose_start_fresh: F,
    recover: R,
) -> CorruptDbOutcome
where
    F: FnOnce() -> bool,
    R: FnOnce(&Path) -> std::io::Result<DamagedDbRecovery>,
{
    eprintln!(
        "Syncify: la base de datos está dañada y no se puede abrir: {}",
        path.display()
    );
    if !choose_start_fresh() {
        eprintln!("Syncify: se cierra sin tocar la base de datos dañada");
        return CorruptDbOutcome::Cancelled;
    }
    match recover(path) {
        Ok(DamagedDbRecovery::Renamed(backup)) => {
            eprintln!(
                "Syncify: base de datos dañada conservada como {}",
                backup.display()
            );
            CorruptDbOutcome::Recovered(backup)
        }
        Ok(DamagedDbRecovery::NoLongerDamaged) => {
            eprintln!(
                "Syncify: la base de datos ya no está dañada; se cancela el renombrado: {}",
                path.display()
            );
            CorruptDbOutcome::NoLongerDamaged
        }
        Err(error) => {
            eprintln!(
                "Syncify: no se pudo conservar la base de datos dañada ({}): {}",
                path.display(),
                error
            );
            CorruptDbOutcome::Failed(error.to_string())
        }
    }
}

/// Texto del diálogo nativo de error cuando falla la recuperación de la BD.
pub fn recovery_error_description(path: &Path, reason: &str) -> String {
    format!(
        "No se pudo apartar la base de datos dañada para empezar de cero:\n\n{}\n\n\
         Motivo: {}\n\n\
         Syncify se cerrará sin sobrescribir la base de datos.",
        path.display(),
        reason
    )
}

/// Texto del aviso cuando la BD no se puede abrir por falta de espacio.
pub fn disk_full_error_description(path: &Path) -> String {
    format!(
        "El disco está lleno (no queda espacio libre) y Syncify no puede abrir la base de datos:\n\n{}\n\n\
         Libera espacio en disco y vuelve a abrir la aplicación.",
        path.display()
    )
}

/// Aviso nativo de disco lleno al arrancar. Se muestra antes de salir de forma
/// limpia: sin él, el fallo de `init_db` cerraba la app sin explicar nada.
#[cfg(target_os = "linux")]
pub fn show_disk_full_error_dialog(path: &Path) {
    use gtk::prelude::*;

    if gtk::init().is_err() {
        return;
    }
    let description = disk_full_error_description(path);
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::Ok,
        &description,
    );
    dialog.set_title("Syncify: disco lleno");
    dialog.run();
    dialog.close();
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn show_disk_full_error_dialog(path: &Path) {
    let description = disk_full_error_description(path);
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Syncify: disco lleno")
        .set_description(&description)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Diálogo nativo de error cuando el usuario eligió empezar de cero pero el
/// bloqueo o el renombrado fallaron (#559).
#[cfg(target_os = "linux")]
pub fn show_recovery_error_dialog(path: &Path, reason: &str) {
    use gtk::prelude::*;

    if gtk::init().is_err() {
        return;
    }
    let description = recovery_error_description(path, reason);
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::Ok,
        &description,
    );
    dialog.set_title("Syncify: error al recuperar la base de datos");
    dialog.run();
    dialog.close();
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn show_recovery_error_dialog(path: &Path, reason: &str) {
    let description = recovery_error_description(path, reason);
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Syncify: error al recuperar la base de datos")
        .set_description(&description)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Causa, para el usuario, de que la BD no se pudiera abrir o actualizar al
/// arrancar (#651). Lo que no es un caso conocido lleva el error tal cual.
#[must_use]
pub fn startup_db_error_reason(error: &sqlx::Error) -> String {
    if let sqlx::Error::Migrate(migrate_error) = error {
        match migrate_error.as_ref() {
            MigrateError::VersionMissing(version) => {
                return format!(
                    "This library was last opened by a newer version of Syncify \
                     (database update {version}). Install the latest version and open it again."
                )
            }
            MigrateError::VersionMismatch(version) => {
                return format!(
                    "Database update {version} was applied by a different build of Syncify and \
                     does not match this one. Install the latest version and open it again."
                )
            }
            _ => {}
        }
    }
    let detail = error.to_string();
    if is_sqlite_locked_error(&detail) {
        return format!(
            "Another program is using the database. Close it and open Syncify again. ({detail})"
        );
    }
    detail
}

/// Texto del diálogo de arranque cuando la BD no se pudo abrir o actualizar.
#[must_use]
pub fn startup_db_error_description(path: &Path, reason: &str) -> String {
    format!(
        "Syncify could not open or update its database and has to close:\n\n{}\n\n\
         {}\n\n\
         Your library and your music files have not been deleted.",
        path.display(),
        reason
    )
}

/// Aviso nativo cuando `init_db` falla al arrancar por algo que no es disco
/// lleno ni BD dañada; típicamente una migración tras actualizar (#651). Sin
/// él, el `Err` del setup acababa en un panic sin explicación.
#[cfg(target_os = "linux")]
pub fn show_startup_db_error_dialog(path: &Path, reason: &str) {
    use gtk::prelude::*;

    if gtk::init().is_err() {
        return;
    }
    let description = startup_db_error_description(path, reason);
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::None,
        &description,
    );
    dialog.set_title(STARTUP_DB_ERROR_TITLE);
    if let Ok(area) = dialog.message_area().downcast::<gtk::Container>() {
        for child in area.children() {
            if let Ok(label) = child.downcast::<gtk::Label>() {
                label.set_selectable(true);
            }
        }
    }
    let copy = gtk::ResponseType::Other(1);
    dialog.add_button("Copy details", copy);
    dialog.add_button("Quit", gtk::ResponseType::Close);
    dialog.set_default_response(gtk::ResponseType::Close);
    while dialog.run() == copy {
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.set_text(&description);
        clipboard.store();
    }
    dialog.close();
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
}

/// En Windows el diálogo del sistema ya copia su texto con Ctrl+C.
#[cfg(not(target_os = "linux"))]
pub fn show_startup_db_error_dialog(path: &Path, reason: &str) {
    let description = startup_db_error_description(path, reason);
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(STARTUP_DB_ERROR_TITLE)
        .set_description(&description)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

const STARTUP_DB_ERROR_TITLE: &str = "Syncify: database could not be opened";

/// Lock exclusivo entre lanzamientos junto a la BD para serializar la
/// comprobación y el renombrado de recuperación (#559).
fn acquire_recovery_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let lock_path = path_with_suffix(path, ".recovery.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    file.lock()?;
    Ok(file)
}

/// Bajo bloqueo exclusivo junto a la BD, vuelve a verificar que el fichero
/// sigue dañado justo antes de renombrarlo. Si ya no está dañado (p. ej. otro
/// lanzamiento eligió empezar de cero y creó una BD viva), aborta el renombrado.
pub async fn recover_damaged_database(path: &Path) -> std::io::Result<DamagedDbRecovery> {
    let _lock = acquire_recovery_lock(path)?;
    if !database_is_corrupt(path).await {
        return Ok(DamagedDbRecovery::NoLongerDamaged);
    }
    let backup = rename_damaged_database(path)?;
    Ok(DamagedDbRecovery::Renamed(backup))
}

/// Diálogo nativo en el hilo principal. En Linux usa GTK directamente: `rfd`
/// deja su propio hilo iterando el contexto principal de GTK y después Tauri
/// no puede inicializarlo ("already acquired by another thread"). En el resto
/// de plataformas `rfd` no comparte contexto con Tauri.
#[cfg(target_os = "linux")]
fn show_damaged_database_dialog(description: &str, start_fresh: &str, quit: &str) -> bool {
    use gtk::prelude::*;

    if gtk::init().is_err() {
        return false;
    }
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::None,
        description,
    );
    dialog.set_title("Syncify: base de datos dañada");
    dialog.add_button(start_fresh, gtk::ResponseType::Ok);
    dialog.add_button(quit, gtk::ResponseType::Cancel);
    let response = dialog.run();
    dialog.close();
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
    response == gtk::ResponseType::Ok
}

#[cfg(not(target_os = "linux"))]
fn show_damaged_database_dialog(description: &str, start_fresh: &str, quit: &str) -> bool {
    let result = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Syncify: base de datos dañada")
        .set_description(description)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            start_fresh.to_string(),
            quit.to_string(),
        ))
        .show();
    matches!(
        &result,
        rfd::MessageDialogResult::Custom(button) if button.as_str() == start_fresh
    )
}

/// Mueve la BD dañada a `syncify.db.damaged-YYYYMMDD-HHMMSS` y, si existen,
/// sus sidecars `-wal`/`-shm`. Nunca borra ni sobrescribe: si el nombre ya
/// existe, añade un sufijo numérico. Si falla mover cualquier sidecar después
/// de mover la BD principal, restaura los ficheros ya movidos y devuelve error
/// para impedir que se cree una BD nueva junto a un WAL antiguo.
pub fn rename_damaged_database(path: &Path) -> std::io::Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    rename_damaged_database_with(path, &stamp, |src, dst| std::fs::rename(src, dst))
}

fn rename_damaged_database_with<F>(
    path: &Path,
    stamp: &str,
    mut rename_fn: F,
) -> std::io::Result<PathBuf>
where
    F: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "la BD no tiene nombre")
    })?;
    let base = format!("{}.damaged-{stamp}", file_name.to_string_lossy());
    let mut backup = path.with_file_name(&base);
    let mut suffix = 1u32;
    while backup.exists()
        || path_with_suffix(&backup, "-wal").exists()
        || path_with_suffix(&backup, "-shm").exists()
    {
        backup = path.with_file_name(format!("{base}-{suffix}"));
        suffix += 1;
    }

    let mut moves = vec![(path.to_path_buf(), backup.clone())];
    for sidecar in ["-wal", "-shm"] {
        let source = path_with_suffix(path, sidecar);
        if source.exists() {
            moves.push((source, path_with_suffix(&backup, sidecar)));
        }
    }

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(moves.len());
    for (source, target) in moves {
        if let Err(error) = rename_fn(&source, &target) {
            for (orig_source, orig_target) in moved.into_iter().rev() {
                if let Err(rollback_err) = std::fs::rename(&orig_target, &orig_source) {
                    tracing::error!(
                        source = %orig_target.display(),
                        target = %orig_source.display(),
                        error = %rollback_err,
                        "No se pudo restaurar el fichero tras fallar el renombrado de la BD dañada"
                    );
                }
            }
            return Err(error);
        }
        moved.push((source, target));
    }

    Ok(backup)
}

/// Termina un apartado de BD dañada que se cortó a medias (#595): si
/// `syncify.db` ya no existe pero quedan sus `-wal`/`-shm`, los lleva junto a
/// la copia dañada más reciente que aún no tenga los suyos. Sin eso, `init_db`
/// crearía una BD nueva junto al WAL viejo. Sin copia apartada no toca nada.
fn finish_interrupted_damaged_move(path: &Path) -> std::io::Result<()> {
    let orphaned = |path: &Path| {
        !path.exists()
            && ["-wal", "-shm"]
                .iter()
                .any(|sidecar| path_with_suffix(path, sidecar).exists())
    };
    if !orphaned(path) {
        return Ok(());
    }
    let _lock = acquire_recovery_lock(path)?;
    if !orphaned(path) {
        return Ok(());
    }
    let (Some(dir), Some(file_name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let prefix = format!("{}.damaged-", file_name.to_string_lossy());
    let latest_backup = std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.starts_with(&prefix) && !name.ends_with("-wal") && !name.ends_with("-shm")
        })
        .max();
    let Some(backup) = latest_backup.map(|name| dir.join(name)) else {
        return Ok(());
    };
    for sidecar in ["-wal", "-shm"] {
        let source = path_with_suffix(path, sidecar);
        let target = path_with_suffix(&backup, sidecar);
        if source.exists() && !target.exists() {
            std::fs::rename(&source, &target)?;
        }
    }
    Ok(())
}

fn path_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

/// Lee `advanced_settings(id=1)` desde un fichero existente en modo SOLO LECTURA.
/// No ejecuta migraciones, no crea DB, no cambia journal_mode/WAL: SQLx usa
/// `SQLITE_OPEN_READONLY` sin `PRAGMA journal_mode`. Cualquier error o ausencia
/// retorna None y preserva el fallback de `init_logging_system(None, None)`.
pub async fn read_persisted_logging_settings(db_path: &Path) -> Option<(bool, String)> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true);
    let mut connection = sqlx::SqliteConnection::connect_with(&options).await.ok()?;
    let row = sqlx::query_as::<_, (bool, String)>(
        "SELECT log_to_file, log_level FROM advanced_settings WHERE id = 1",
    )
    .fetch_optional(&mut connection)
    .await
    .ok()
    .flatten();
    connection.close().await.ok()?;
    row
}

/// S195-fix: lock de escritor POR SERVICIO+CUENTA basado en flock del SO.
///
/// Permite sincronizar servicios DISTINTOS en paralelo (qobuz + tidal + spotify
/// a la vez) pero impide dos syncs simultáneos del MISMO servicio+cuenta,
/// vengan de la misma ventana o de otra instancia de la app (el bug real de la
/// noche 2026-08-25: dos instancias vivas → tormenta SQLITE_BUSY que agotó los
/// reintentos y descartó pistas de playlists de Qobuz).
#[derive(Debug)]
pub struct SyncWriterLock {
    // El File se conserva vivo solo para que el flock persista hasta el Drop;
    // su valor nunca se lee directamente (de ahí el prefijo `_`).
    _file: std::fs::File,
}

impl SyncWriterLock {
    /// Intenta adquirir el lock `sync-<service>-<account>.writer.lock` junto a
    /// la base de datos. Reintenta ~4s (8 × 500ms) antes de rendirse; devuelve
    /// Err con mensaje accionable si otro sync idéntico sigue activo.
    /// `Ok(None)` si la BD es in-memory (sin contención multi-proceso posible).
    pub async fn acquire(
        db: &sqlx::SqlitePool,
        service_name: &str,
        account_id: i64,
    ) -> Result<Option<SyncWriterLock>, String> {
        let rows = sqlx::query("PRAGMA database_list")
            .fetch_all(db)
            .await
            .map_err(|e| format!("No pude resolver ruta de la BD para el lock: {}", e))?;
        let db_file: Option<String> = rows.iter().find_map(|row| {
            // PRAGMA database_list: (seq, name, file)
            let file: String = sqlx::Row::try_get(row, 2).ok()?;
            (!file.is_empty()).then_some(file)
        });
        let Some(db_file) = db_file else {
            tracing::debug!("[S195-fix] BD en memoria: lock de escritor omitido");
            return Ok(None);
        };
        let dir = std::path::Path::new(&db_file)
            .parent()
            .ok_or("La BD no tiene directorio padre")?
            .to_path_buf();
        let path = dir.join(format!("sync-{}-{}.writer.lock", service_name, account_id));

        for attempt in 0..8u32 {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&path)
                .map_err(|e| format!("No pude abrir {}: {}", path.display(), e))?;
            match f.try_lock() {
                Ok(()) => return Ok(Some(SyncWriterLock { _file: f })),
                Err(_) => {
                    if attempt == 7 {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            }
        }
        Err(format!(
            "Ya existe una sincronización de {} (cuenta {}) en curso — probablemente en otra \
             ventana o instancia de Syncify. Espera a que termine o ciérrala antes de reintentar.",
            service_name, account_id
        ))
    }
}

#[cfg(test)]
mod migration_repair_tests {
    use super::*;
    use sha2::{Digest, Sha384};

    /// Checksum SHA-384 de la variante ORIGINAL de la 0042
    /// (0042_add_qobuz_id_to_albums.sql, borrada y reciclada en 19fa05d):
    /// `git show 19fa05d^:src-tauri/migrations/0042_add_qobuz_id_to_albums.sql | sha384sum`
    const OLD_0042_CHECKSUM_HEX: &str = "cca03671e4c9a2cbe41377b8414cf498ef8241d137efdef8bba200d76968330e1adb2082fefe636adc1614366adaee45";
    /// Checksum SHA-384 de la variante de la 0064 previa a su edición in situ
    /// en eb7c7dd:
    /// `git show eb7c7dd^:src-tauri/migrations/0064_pipeline_hardening_and_integrity.sql | sha384sum`
    const OLD_0064_CHECKSUM_HEX: &str = "ed7fdca922e4e6a66412f5b51be315b1e9c4785a5dbc1933a2cef32562f1a62e1c385a3d976f57d3c87f2a9439c301ad";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex válido"))
            .collect()
    }

    /// BD en memoria con TODAS las migraciones actuales ya aplicadas (una sola
    /// conexión para que `sqlite::memory:` sea una única BD estable).
    async fn migrated_memory_pool() -> DbPool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool en memoria");
        MIGRATOR.run(&pool).await.expect("migraciones frescas");
        pool
    }

    async fn set_checksum(pool: &DbPool, version: i64, checksum: &[u8]) {
        sqlx::query("UPDATE _sqlx_migrations SET checksum = ?1 WHERE version = ?2")
            .bind(checksum)
            .bind(version)
            .execute(pool)
            .await
            .expect("corromper checksum registrado");
    }

    async fn stored_checksum(pool: &DbPool, version: i64) -> Vec<u8> {
        sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations WHERE version = ?1")
            .bind(version)
            .fetch_one(pool)
            .await
            .expect("fila en _sqlx_migrations")
    }

    /// BD-8 (regresión): una BD que registró las variantes previas de 0042 y
    /// 0064 no debe quedarse sin arrancar por checksum mismatch. El arranque
    /// debe reescribir los checksums al embebido actual, re-registrar 0063 si
    /// su efecto ya existía y re-aplicar los efectos que la BD antigua no
    /// tenía, dejando la BD usable.
    #[tokio::test]
    async fn repairs_recycled_migrations_and_boots() {
        let pool = migrated_memory_pool().await;

        // Estado realista de una BD que registró las variantes previas:
        //  - checksums de la 0042 y 0064 ORIGINALES (hoy reciclada/editada);
        //  - albums.qobuz_id ya existe (lo creó la 0042 vieja) pero la 0063
        //    actual no llegó a registrarse;
        //  - una fila con URL de artwork relativa (la 0042 actual nunca corrió);
        //  - dos tracks que colisionan por ISRC normalizado (la deduplicación
        //    añadida a 0064 en eb7c7dd nunca corrió; el índice NOCASE de la
        //    variante vieja de 0064 las permite coexistir).
        set_checksum(&pool, 42, &unhex(OLD_0042_CHECKSUM_HEX)).await;
        set_checksum(&pool, 64, &unhex(OLD_0064_CHECKSUM_HEX)).await;
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 63")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO albums (title, tidal_id, cover_art_url) VALUES ('T', 'tidal-1', 'abc-def-ghi')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO tracks (title, isrc) VALUES ('A', 'AB-12')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tracks (title, isrc) VALUES ('B', 'AB12')")
            .execute(&pool)
            .await
            .unwrap();

        // El arranque repara y funciona:
        run_migrations(&pool)
            .await
            .expect("el arranque debe reparar los checksums reciclados y funcionar");

        // Checksums reescritos al embebido actual (algoritmo sqlx: SHA-384 del
        // contenido del archivo — tripwire contra cambios silenciosos):
        assert_eq!(
            stored_checksum(&pool, 42).await,
            Sha384::digest(include_str!(
                "../migrations/0042_fix_tidal_album_artwork_urls.sql"
            ))
            .to_vec()
        );
        assert_eq!(
            stored_checksum(&pool, 64).await,
            Sha384::digest(include_str!(
                "../migrations/0064_pipeline_hardening_and_integrity.sql"
            ))
            .to_vec()
        );

        // 0063 re-registrada como aplicada (columna preexistente por la 0042 vieja):
        let (recorded_63,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM _sqlx_migrations WHERE version = 63 AND success = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(recorded_63, 1, "0063 debe quedar registrada como aplicada");

        // Efecto 0042 re-aplicado sobre datos reales: la URL relativa se
        // convierte a absoluta y el trigger de recurrencia de 0073
        // (trg_upgrade_album_cover_art_url_update) la eleva a high-res.
        let cover: String =
            sqlx::query_scalar("SELECT cover_art_url FROM albums WHERE tidal_id = 'tidal-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            cover,
            "https://resources.tidal.com/images/abc/def/ghi/1280x1280.jpg"
        );

        // Efecto 0064: las colisiones de ISRC normalizado se deduplican — la
        // perdedora ('A', 'AB-12') se elimina y la ganadora conserva el ISRC
        // ya normalizado:
        let (loser_rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks WHERE title = 'A'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(loser_rows, 0, "la track perdedora debe eliminarse");
        let winner_isrc: Option<String> =
            sqlx::query_scalar("SELECT isrc FROM tracks WHERE title = 'B'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(winner_isrc.as_deref(), Some("AB12"));

        // Resto de efectos 0064: constraint posicional presente e índices OK:
        let mut conn = pool.acquire().await.unwrap();
        assert!(playlist_tracks_has_position_unique(&mut conn)
            .await
            .unwrap());
        drop(conn);

        // Un segundo arranque es idempotente (ya no hay nada que reparar):
        run_migrations(&pool)
            .await
            .expect("segundo arranque tras la reparación");
    }

    /// Política BD-8: un checksum modificado en una versión SIN reparación
    /// conocida NO se acepta en silencio — el arranque falla con el error
    /// original y el checksum registrado queda intacto.
    #[tokio::test]
    async fn fails_loudly_on_unrecognized_checksum_modification() {
        let pool = migrated_memory_pool().await;
        set_checksum(&pool, 65, b"tampered-not-a-real-variant").await;

        let err = run_migrations(&pool)
            .await
            .expect_err("debe fallar de forma explícita");
        assert!(
            err.to_string()
                .contains("was previously applied but has been modified"),
            "error inesperado: {err}"
        );
        assert_eq!(
            stored_checksum(&pool, 65).await,
            b"tampered-not-a-real-variant".to_vec(),
            "no debe reescribirse el checksum de una versión desconocida"
        );
    }
}

#[cfg(test)]
mod startup_corruption_tests {
    use super::*;

    /// BD con varias páginas de datos: deja el esquema legible y permite
    /// corromper páginas intermedias como en el escenario e2e.
    async fn database_with_pages(path: &Path) {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true);
        let pool = sqlx::SqlitePool::connect_with(options)
            .await
            .expect("pool de prueba");
        sqlx::query("CREATE TABLE prueba (id INTEGER PRIMARY KEY, texto TEXT NOT NULL)")
            .execute(&pool)
            .await
            .expect("tabla de prueba");
        sqlx::query(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 2000) \
             INSERT INTO prueba(id, texto) SELECT x, printf('%0500d', x) FROM c",
        )
        .execute(&pool)
        .await
        .expect("filas de prueba");
        pool.close().await;
    }

    async fn corrupt_pages_two_to_four(path: &Path) -> Vec<u8> {
        let original = std::fs::read(path).expect("leer BD");
        assert!(
            original.len() > 4096 * 4,
            "la BD de prueba necesita varias páginas"
        );
        let mut damaged = original;
        for (offset, byte) in damaged.iter_mut().enumerate().skip(4096 * 2).take(4096 * 2) {
            *byte = (offset * 31) as u8;
        }
        std::fs::write(path, &damaged).expect("escribir BD dañada");
        damaged
    }

    async fn corrupt_schema_page(path: &Path) -> Vec<u8> {
        let original = std::fs::read(path).expect("leer BD");
        assert!(
            original.len() > 4096 * 2,
            "la BD de prueba necesita esquema"
        );
        let mut damaged = original;
        for (offset, byte) in damaged.iter_mut().enumerate().skip(4096).take(4096) {
            *byte = (offset * 31) as u8;
        }
        std::fs::write(path, &damaged).expect("escribir BD dañada");
        damaged
    }

    #[tokio::test]
    async fn detects_a_corrupt_database_without_modifying_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        database_with_pages(&path).await;
        let damaged = corrupt_pages_two_to_four(&path).await;

        assert!(
            database_is_corrupt(&path).await,
            "quick_check debe detectar las páginas sobrescritas"
        );
        assert_eq!(
            std::fs::read(&path).expect("releer BD"),
            damaged,
            "la comprobación no puede modificar el fichero dañado"
        );
    }

    #[tokio::test]
    async fn a_healthy_database_is_not_reported_as_corrupt() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        database_with_pages(&path).await;
        assert!(!database_is_corrupt(&path).await);
    }

    /// El error real de `init_db` llega envuelto en `MigrateError` (o como
    /// error de conexión): debe reconocerse como corrupción y no como un fallo
    /// genérico. Se reproduce leyendo una página dañada, que es lo que acaba
    /// haciendo una migración.
    #[tokio::test]
    async fn classifies_the_corruption_error_from_init_db() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        database_with_pages(&path).await;
        corrupt_schema_page(&path).await;

        let options = SqliteConnectOptions::new().filename(&path);
        let error = match sqlx::SqliteConnection::connect_with(&options).await {
            Ok(mut connection) => match sqlx::query("SELECT * FROM prueba")
                .fetch_all(&mut connection)
                .await
            {
                Ok(_) => panic!("leer el esquema dañado debe fallar"),
                Err(error) => error,
            },
            Err(error) => error,
        };
        assert!(
            is_corruption_error(&error),
            "error de corrupción no reconocido: {error}"
        );

        // `init_db` recibe el fallo de las migraciones envuelto así.
        let wrapped: sqlx::Error = MigrateError::Execute(error).into();
        assert!(
            is_corruption_error(&wrapped),
            "error envuelto no reconocido: {wrapped}"
        );
    }

    #[test]
    fn renames_the_damaged_database_to_a_dated_copy_with_its_sidecars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        std::fs::write(&path, b"contenido danado").expect("BD dañada");
        std::fs::write(path_with_suffix(&path, "-wal"), b"wal danado").expect("wal");
        std::fs::write(path_with_suffix(&path, "-shm"), b"shm danado").expect("shm");

        let backup = rename_damaged_database(&path).expect("renombrar");

        assert!(
            !path.exists(),
            "la BD original no puede quedarse en su sitio"
        );
        assert_eq!(
            std::fs::read(&backup).expect("leer copia"),
            b"contenido danado"
        );
        let name = backup.file_name().unwrap().to_string_lossy().to_string();
        let stamp = name
            .strip_prefix("syncify.db.damaged-")
            .expect("nombre syncify.db.damaged-YYYYMMDD-HHMMSS");
        assert_eq!(stamp.len(), "YYYYMMDD-HHMMSS".len());
        assert_eq!(stamp.as_bytes()[8], b'-');
        assert_eq!(
            std::fs::read(path_with_suffix(&backup, "-wal")).expect("wal movido"),
            b"wal danado"
        );
        assert_eq!(
            std::fs::read(path_with_suffix(&backup, "-shm")).expect("shm movido"),
            b"shm danado"
        );
        assert!(!path_with_suffix(&path, "-wal").exists());
    }

    #[test]
    fn never_overwrites_an_existing_dated_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        let fixed_stamp = "20261202-120000";

        std::fs::write(&path, b"primera").expect("primera BD");
        let first =
            rename_damaged_database_with(&path, fixed_stamp, |src, dst| std::fs::rename(src, dst))
                .expect("primer renombrado");

        std::fs::write(&path, b"segunda").expect("segunda BD");
        let second =
            rename_damaged_database_with(&path, fixed_stamp, |src, dst| std::fs::rename(src, dst))
                .expect("segundo renombrado");

        assert_ne!(first, second, "no puede reutilizarse el nombre ya ocupado");
        assert_eq!(
            first.file_name().unwrap().to_string_lossy(),
            "syncify.db.damaged-20261202-120000"
        );
        assert_eq!(
            second.file_name().unwrap().to_string_lossy(),
            "syncify.db.damaged-20261202-120000-1"
        );
        assert_eq!(std::fs::read(&first).expect("leer primera"), b"primera");
        assert_eq!(std::fs::read(&second).expect("leer segunda"), b"segunda");
    }

    #[test]
    fn restores_moved_files_and_fails_when_wal_rename_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        let wal = path_with_suffix(&path, "-wal");
        let shm = path_with_suffix(&path, "-shm");
        std::fs::write(&path, b"bd danada").expect("BD dañada");
        std::fs::write(&wal, b"wal antiguo").expect("wal");
        std::fs::write(&shm, b"shm antiguo").expect("shm");

        let fixed_stamp = "20261202-120000";
        let err = rename_damaged_database_with(&path, fixed_stamp, |src, dst| {
            if src == wal {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "fallo inyectado al mover -wal",
                ));
            }
            std::fs::rename(src, dst)
        })
        .expect_err("el fallo al mover -wal debe abortar la recuperación");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // Todos los ficheros originales deben seguir intactos en su sitio y no
        // puede quedar ninguna copia parcial.
        assert_eq!(std::fs::read(&path).expect("BD restaurada"), b"bd danada");
        assert_eq!(std::fs::read(&wal).expect("wal intacto"), b"wal antiguo");
        assert_eq!(std::fs::read(&shm).expect("shm intacto"), b"shm antiguo");
        let backup = dir.path().join("syncify.db.damaged-20261202-120000");
        assert!(
            !backup.exists(),
            "la copia principal debe haberse revertido"
        );
        assert!(!path_with_suffix(&backup, "-wal").exists());
        assert!(!path_with_suffix(&backup, "-shm").exists());
    }

    #[test]
    fn start_fresh_never_renames_a_healthy_database() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        rt.block_on(database_with_pages(&path));
        let original = std::fs::read(&path).expect("leer BD sana");

        // Simula una segunda instancia cuyo diálogo se responde «empezar de
        // cero» cuando la primera ya creó una BD sana en la misma ruta.
        assert_eq!(
            handle_corrupt_database_with(
                &path,
                || true,
                |p| rt.block_on(recover_damaged_database(p)),
            ),
            CorruptDbOutcome::NoLongerDamaged,
            "start-fresh debe abortar si la BD ya no está dañada"
        );
        assert_eq!(
            std::fs::read(&path).expect("la BD sana debe seguir en su ruta"),
            original
        );
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .expect("listar dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".damaged-"))
            .collect();
        assert!(
            backups.is_empty(),
            "no se puede renombrar una BD sana ni crear copias .damaged-: {backups:?}"
        );
    }

    #[test]
    fn start_fresh_waits_for_recovery_lock_and_aborts_if_first_launch_replaces_db() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        rt.block_on(database_with_pages(&path));
        rt.block_on(corrupt_pages_two_to_four(&path));

        // El primer lanzamiento retiene el lock de recuperación mientras aparta
        // la BD dañada y deja una BD sana nueva.
        let first_lock = acquire_recovery_lock(&path).expect("lock del primer lanzamiento");
        let second_path = path.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("runtime segundo");
            started_tx.send(()).expect("señal de arranque");
            rt.block_on(recover_damaged_database(&second_path))
        });
        started_rx.recv().expect("esperar al segundo lanzamiento");

        // Primer lanzamiento: aparta la dañada y crea una BD sana antes de soltar el lock.
        let first_backup = rename_damaged_database(&path).expect("primer renombrado");
        rt.block_on(database_with_pages(&path));
        let healthy_bytes = std::fs::read(&path).expect("leer BD sana nueva");
        drop(first_lock);

        let second_outcome = second
            .join()
            .expect("hilo del segundo lanzamiento")
            .expect("resultado de recuperación");
        assert_eq!(
            second_outcome,
            DamagedDbRecovery::NoLongerDamaged,
            "el segundo lanzamiento debe re-comprobar bajo el lock y abortar"
        );
        assert_eq!(
            std::fs::read(&path).expect("la BD viva del primer lanzamiento sigue intacta"),
            healthy_bytes
        );
        assert!(
            first_backup.exists(),
            "la copia del primer lanzamiento sigue ahí"
        );
    }

    #[test]
    fn pre_window_check_skips_recovery_when_instance_lock_is_held() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        rt.block_on(database_with_pages(&path));
        let damaged = rt.block_on(corrupt_pages_two_to_four(&path));

        // Otra instancia viva sostiene `<db>.instance.lock`.
        let held = match try_acquire_instance_lock(&path) {
            InstanceLockAttempt::Acquired(lock) => lock,
            other => panic!("esperaba adquirir el lock de instancia, obtenido: {other:?}"),
        };

        let outcome = check_database_before_window_with(
            &rt,
            &path,
            || panic!("no debe abrir el diálogo mientras otra instancia corre"),
            |_| panic!("no debe ejecutar recuperación mientras otra instancia corre"),
        );
        assert!(
            matches!(outcome, StartupDbCheck::SkippedAnotherInstanceRunning),
            "con el lock de instancia retenido debe omitirse la comprobación; obtenido: {outcome:?}"
        );
        assert_eq!(
            std::fs::read(&path).expect("la BD no debe modificarse"),
            damaged
        );
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .expect("listar dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".damaged-"))
            .collect();
        assert!(
            backups.is_empty(),
            "no debe renombrar nada mientras otra instancia corre: {backups:?}"
        );

        // Al liberar el lock de la primera instancia, una comprobación sobre
        // BD sana vuelve a adquirir `<db>.instance.lock` y lo retiene vivo.
        drop(held);
        let healthy_path = dir.path().join("healthy.db");
        rt.block_on(database_with_pages(&healthy_path));
        let acquired = check_database_before_window_with(
            &rt,
            &healthy_path,
            || panic!("una BD sana no abre diálogo"),
            |_| panic!("una BD sana no recupera"),
        );
        let _active_lock = match acquired {
            StartupDbCheck::Proceed(Some(lock)) => lock,
            other => panic!("esperaba Proceed(Some(lock)), obtenido: {other:?}"),
        };
        assert!(
            matches!(
                try_acquire_instance_lock(&healthy_path),
                InstanceLockAttempt::AlreadyHeld
            ),
            "la instancia activa debe mantener `<db>.instance.lock` retenido"
        );
    }

    /// #651: una migración aplicada cuyo checksum no es el embebido, y una BD
    /// de una versión más nueva, llegan al usuario con su causa y la ruta.
    #[tokio::test]
    async fn a_failed_startup_migration_is_explained_to_the_user() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        populate_migrated_file_db(&path).await.expect("BD migrada");
        let url = format!("sqlite:{}?mode=rw", path.display());

        let run = |sql: &'static str| {
            let url = url.clone();
            async move {
                let pool = connect_pool(&url).await.expect("abrir BD");
                sqlx::query(sql).execute(&pool).await.expect("alterar BD");
                pool.close().await;
            }
        };
        run("UPDATE _sqlx_migrations SET checksum = X'00' WHERE version = 100").await;
        let mismatch = premigrate(&path).await.expect_err("checksum alterado");
        let reason = startup_db_error_reason(&mismatch);
        assert!(reason.contains("Database update 100"), "{reason}");

        run("UPDATE _sqlx_migrations SET version = 999999 WHERE version = 100").await;
        let newer = premigrate(&path)
            .await
            .expect_err("BD de una versión más nueva");
        let reason = startup_db_error_reason(&newer);
        assert!(reason.contains("newer version of Syncify"), "{reason}");
        assert!(reason.contains("999999"), "{reason}");

        let description = startup_db_error_description(&path, &reason);
        assert!(description.contains(&path.display().to_string()));
        assert!(description.contains(&reason));
    }

    /// #595: el proceso murió tras apartar `syncify.db` y antes de mover sus
    /// sidecars. El siguiente arranque termina la copia antes de que `init_db`
    /// cree una BD nueva junto al WAL viejo.
    #[test]
    fn pre_window_check_finishes_an_interrupted_damaged_move() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        let backup = dir.path().join("syncify.db.damaged-20261201-101500");
        std::fs::write(&backup, b"bd apartada").expect("copia");
        std::fs::write(path_with_suffix(&path, "-wal"), b"wal viejo").expect("wal");
        std::fs::write(path_with_suffix(&path, "-shm"), b"shm viejo").expect("shm");

        let outcome = check_database_before_window_with(
            &rt,
            &path,
            || panic!("sin BD no hay diálogo"),
            |_| panic!("sin BD no hay recuperación"),
        );

        assert!(
            matches!(outcome, StartupDbCheck::Proceed(_)),
            "obtenido: {outcome:?}"
        );
        assert!(
            !path_with_suffix(&path, "-wal").exists(),
            "sin WAL huérfano"
        );
        assert!(
            !path_with_suffix(&path, "-shm").exists(),
            "sin SHM huérfano"
        );
        assert_eq!(
            std::fs::read(path_with_suffix(&backup, "-wal")).expect("WAL junto a su copia"),
            b"wal viejo"
        );
        assert_eq!(
            std::fs::read(path_with_suffix(&backup, "-shm")).expect("SHM junto a su copia"),
            b"shm viejo"
        );
        assert_eq!(
            std::fs::read(&backup).expect("copia intacta"),
            b"bd apartada"
        );
    }

    #[test]
    fn corrupt_db_decision_distinguishes_cancel_from_recovery_failure() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("syncify.db");
        rt.block_on(database_with_pages(&path));
        let damaged = rt.block_on(corrupt_pages_two_to_four(&path));

        // 1. Cancelación explícita («Salir»): no intenta recuperar y devuelve
        //    Cancelled / ExitCancelled (salida con código 0).
        let cancel_outcome = handle_corrupt_database_with(
            &path,
            || false,
            |_| panic!("«Salir» no puede intentar recuperar la BD"),
        );
        assert_eq!(cancel_outcome, CorruptDbOutcome::Cancelled);

        let pre_window_cancel = check_database_before_window_with(
            &rt,
            &path,
            || false,
            |_| panic!("«Salir» no puede intentar recuperar la BD"),
        );
        assert!(
            matches!(pre_window_cancel, StartupDbCheck::ExitCancelled),
            "cancelar debe devolver ExitCancelled; obtenido: {pre_window_cancel:?}"
        );

        // 2. Fallo al elegir «empezar de cero» (error de lock o renombrado):
        //    devuelve Failed / ExitFailed con la ruta y el motivo, distinto de cancelación.
        let fail_outcome = handle_corrupt_database_with(
            &path,
            || true,
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "permiso denegado al renombrar",
                ))
            },
        );
        match fail_outcome {
            CorruptDbOutcome::Failed(reason) => {
                assert!(
                    reason.contains("permiso denegado al renombrar"),
                    "el motivo debe conservar el error original: {reason}"
                );
            }
            other => panic!("esperaba CorruptDbOutcome::Failed, obtenido: {other:?}"),
        }

        let pre_window_fail = check_database_before_window_with(
            &rt,
            &path,
            || true,
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "lock de recuperación bloqueado",
                ))
            },
        );
        match pre_window_fail {
            StartupDbCheck::ExitFailed {
                path: failed_path,
                reason,
            } => {
                assert_eq!(failed_path, path);
                assert!(reason.contains("lock de recuperación bloqueado"));
                let message = recovery_error_description(&failed_path, &reason);
                assert!(
                    message.contains(&path.display().to_string()),
                    "el mensaje de error debe incluir la ruta de la BD: {message}"
                );
                assert!(
                    message.contains(&reason),
                    "el mensaje de error debe incluir el motivo: {message}"
                );
            }
            other => panic!("esperaba StartupDbCheck::ExitFailed, obtenido: {other:?}"),
        }

        assert_eq!(
            std::fs::read(&path).expect("la BD original sigue intacta"),
            damaged
        );
    }
}

#[cfg(test)]
mod pool_pragma_tests {
    use super::*;

    #[tokio::test]
    async fn connect_pool_applies_wal_performance_pragmas_on_every_connection() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pragmas.db");
        let url = format!("sqlite:{}?mode=rwc", path.display());

        let pool = connect_pool(&url).await.expect("connect_pool");

        // Hold multiple connections simultaneously so `after_connect` is verified
        // across distinct pooled connections rather than reusing a single one.
        let mut connections = Vec::with_capacity(3);
        for _ in 0..3 {
            connections.push(pool.acquire().await.expect("acquire connection"));
        }

        for (idx, conn) in connections.iter_mut().enumerate() {
            let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA journal_mode");
            let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA foreign_keys");
            let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA busy_timeout");
            let wal_autocheckpoint: i64 = sqlx::query_scalar("PRAGMA wal_autocheckpoint")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA wal_autocheckpoint");
            let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA synchronous");
            let temp_store: i64 = sqlx::query_scalar("PRAGMA temp_store")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA temp_store");
            let cache_size: i64 = sqlx::query_scalar("PRAGMA cache_size")
                .fetch_one(&mut **conn)
                .await
                .expect("PRAGMA cache_size");

            assert_eq!(
                journal_mode.to_ascii_lowercase(),
                "wal",
                "connection {idx}: expected journal_mode=wal"
            );
            assert_eq!(foreign_keys, 1, "connection {idx}: expected foreign_keys=1");
            assert_eq!(
                busy_timeout, 30000,
                "connection {idx}: expected busy_timeout=30000"
            );
            assert_eq!(
                wal_autocheckpoint, 1000,
                "connection {idx}: expected wal_autocheckpoint=1000"
            );
            assert_eq!(
                synchronous, 1,
                "connection {idx}: expected synchronous=1 (NORMAL)"
            );
            assert_eq!(
                temp_store, 2,
                "connection {idx}: expected temp_store=2 (MEMORY)"
            );
            assert_eq!(
                cache_size, -65536,
                "connection {idx}: expected cache_size=-65536"
            );
        }

        drop(connections);
        pool.close().await;
    }

    #[tokio::test]
    async fn partial_migration_helpers_slice_upgrade_and_preserve_foreign_keys() {
        assert!(test_migrator().iter().count() > 10);

        let sliced = test_migrator_through(Some(10));
        assert!(sliced.iter().all(|m| m.version <= 10));
        assert_eq!(sliced.iter().map(|m| m.version).max(), Some(10));

        let partial = test_memory_pool_through(Some(10), true).await;
        let fk_on: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&partial)
            .await
            .expect("PRAGMA foreign_keys");
        assert_eq!(fk_on, 1);
        let max_applied: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&partial)
            .await
            .expect("max applied");
        assert_eq!(max_applied, 10);

        run_test_migrations_through(&partial, None).await;
        let max_after_upgrade: i64 =
            sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
                .fetch_one(&partial)
                .await
                .expect("max after upgrade");
        let latest_version = test_migrator().iter().map(|m| m.version).max();
        assert_eq!(Some(max_after_upgrade), latest_version);

        // `test_memory_pool_through(None, false)` delega en `test_migrated_memory_pool()`,
        // que usa el pool de SQLx por defecto (`PRAGMA foreign_keys = ON` en `SqliteConnectOptions`).
        let full_default = test_memory_pool_through(None, false).await;
        let max_full_default: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&full_default)
            .await
            .expect("max version on full default pool");
        assert_eq!(Some(max_full_default), latest_version);
        let fk_default: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&full_default)
            .await
            .expect("PRAGMA foreign_keys default");
        let expected_fk_default: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&test_migrated_memory_pool().await)
            .await
            .expect("PRAGMA foreign_keys from test_migrated_memory_pool");
        assert_eq!(fk_default, expected_fk_default);

        let full_fk_on = test_memory_pool_through(None, true).await;
        let max_full_fk_on: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&full_fk_on)
            .await
            .expect("max version on full fk_on pool");
        assert_eq!(Some(max_full_fk_on), latest_version);
        let fk_on_full: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&full_fk_on)
            .await
            .expect("PRAGMA foreign_keys on");
        assert_eq!(fk_on_full, 1);
    }
}
