//! Upgrade real de las migraciones 0135 (`downloads.missing_since`, #647/#674)
//! y 0136 (índice del orden por defecto de la Biblioteca, #626).
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade.
//! Se aplican los ficheros REALES 0001–0134 sobre una BD limpia, se siembran
//! descargas y pistas del esquema vigente y después 0135 y 0136: las filas se
//! conservan sin marca, el trigger quita la marca al reescribir la ruta y el
//! índice existe.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn apply_migrations(pool: &Pool<Sqlite>, versions: std::ops::RangeInclusive<i64>) {
    for migration in MIGRATOR.iter().filter(|m| versions.contains(&m.version)) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

#[tokio::test]
async fn el_upgrade_a_0135_y_0136_conserva_las_descargas_y_crea_el_indice() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    apply_migrations(&pool, 1..=134).await;

    sqlx::raw_sql(
        "INSERT INTO tracks (id, title, library_added_at) VALUES \
           (1, 'Uno', '2026-01-01'), (2, 'Dos', NULL); \
         INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES \
           (1, '/music/a/01.flac', 'FLAC', 24, 96000), (2, '/music/a/02.flac', 'FLAC', 16, 44100);",
    )
    .execute(&pool)
    .await
    .unwrap();

    apply_migrations(&pool, 135..=136).await;

    let rows: Vec<(i64, String, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT track_id, file_path, bit_depth, missing_since FROM downloads ORDER BY track_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (1, "/music/a/01.flac".to_string(), Some(24), None),
            (2, "/music/a/02.flac".to_string(), Some(16), None),
        ],
        "las descargas existentes se conservan y nacen sin marca de ausencia"
    );

    // El trigger: reescribir la ruta de una fila marcada quita la marca.
    sqlx::query("UPDATE downloads SET missing_since = '2026-12-01' WHERE track_id = 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE downloads SET file_path = '/music/b/01.flac' WHERE track_id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let marked: Option<String> =
        sqlx::query_scalar("SELECT missing_since FROM downloads WHERE track_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(marked, None);

    let index: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_tracks_library_order'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert_eq!(index.as_deref(), Some("idx_tracks_library_order"));
}
