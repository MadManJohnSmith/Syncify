//! Fixture del catálogo Qobuz para los tests del worker.
//!
//! Todo corre sobre `sqlite::memory:` migrada, sin red y sin tocar datos
//! personales.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

/// BD en memoria con todas las migraciones del árbol, como la convención de
/// `db.rs`: una sola conexión para que el fixture y el worker compartan vista.
pub async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("fresh migrations");
    pool
}

/// Siembra `count` pistas deterministas (`1..=count`) con su fuente Qobuz y
/// devuelve los ids. Las fuentes se escriben en una sola sentencia porque el
/// criterio de lotes aplica al encolado, no al catálogo.
pub async fn seed_qobuz_catalog(pool: &SqlitePool, count: i64) -> Vec<i64> {
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
         INSERT INTO tracks (id, title, duration_ms, isrc) \
         SELECT i, 'Scale ' || i, 180000, printf('QZSCALE%07d', i) FROM n",
    )
    .bind(count)
    .execute(pool)
    .await
    .expect("tracks fixture");

    sqlx::query(
        "INSERT INTO track_sources \
         (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
         SELECT t.id, (SELECT id FROM services WHERE name = 'qobuz'), CAST(t.id AS TEXT), \
                'FLAC', 16, 44100, 100, 1 \
         FROM tracks t",
    )
    .execute(pool)
    .await
    .expect("track_sources fixture");

    (1..=count).collect()
}
