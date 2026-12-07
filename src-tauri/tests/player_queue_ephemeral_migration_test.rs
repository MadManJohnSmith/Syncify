//! Issue #134 — upgrade real de la migración 0119.
//!
//! Una BD recién migrada no demuestra que el rebuild conserve la cola: este test
//! ejecuta las migraciones REALES 0001–0118, siembra pendientes/historial/current
//! bajo el esquema anterior y después aplica 0119. Comprueba que el rebuild
//! conserva identidad, orden, timestamps e índices.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const NEW_VERSION: i64 = 119;

async fn apply_migrations_through(pool: &Pool<Sqlite>, max_version: i64) {
    for migration in MIGRATOR.iter().filter(|m| m.version <= max_version) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

async fn setup_pre_upgrade_db() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    pool
}

async fn apply_new_migration(pool: &Pool<Sqlite>) {
    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0119 está en el árbol");
    assert_eq!(
        migration.description, "player queue ephemeral entries",
        "0119 describe la identidad efímera de la cola"
    );
    sqlx::raw_sql(&migration.sql)
        .execute(pool)
        .await
        .expect("0119 aplica sobre la base 0118");
}

async fn seed_legacy_queue(pool: &Pool<Sqlite>) -> (i64, i64) {
    let track_a: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Pendiente legacy') RETURNING id")
            .fetch_one(pool)
            .await
            .expect("track pendiente");
    let track_b: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Historial legacy') RETURNING id")
            .fetch_one(pool)
            .await
            .expect("track historial");
    sqlx::query(
        "INSERT INTO player_queue_entries \
         (entry_id, track_id, kind, position, enqueued_at) VALUES \
         ('legacy-pending', ?, 'pending', 7, '2026-01-01T00:00:00Z'), \
         ('legacy-history', ?, 'history', 4, '2026-01-02T00:00:00Z'), \
         ('legacy-current', ?, 'current', 0, '2026-01-03T00:00:00Z')",
    )
    .bind(track_a)
    .bind(track_b)
    .bind(track_a)
    .execute(pool)
    .await
    .expect("cola legacy sembrada");
    (track_a, track_b)
}

#[tokio::test]
async fn upgrade_0119_conserva_la_cola_legacy_y_sus_indices() {
    let pool = setup_pre_upgrade_db().await;
    let (track_a, track_b) = seed_legacy_queue(&pool).await;

    apply_new_migration(&pool).await;

    let rows: Vec<(
        String,
        i64,
        String,
        i64,
        String,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT entry_id, track_id, kind, position, enqueued_at, service_id, \
                    service_track_id, listen_session_id, promotion_error \
             FROM player_queue_entries ORDER BY position, rowid",
    )
    .fetch_all(&pool)
    .await
    .expect("cola tras el upgrade");
    assert_eq!(
        rows,
        vec![
            (
                "legacy-current".into(),
                track_a,
                "current".into(),
                0,
                "2026-01-03T00:00:00Z".into(),
                None,
                None,
                None,
                None,
            ),
            (
                "legacy-history".into(),
                track_b,
                "history".into(),
                4,
                "2026-01-02T00:00:00Z".into(),
                None,
                None,
                None,
                None,
            ),
            (
                "legacy-pending".into(),
                track_a,
                "pending".into(),
                7,
                "2026-01-01T00:00:00Z".into(),
                None,
                None,
                None,
                None,
            ),
        ],
        "el rebuild conserva identidad, orden y timestamps"
    );

    let indexes: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM pragma_index_list('player_queue_entries') \
         WHERE name NOT LIKE 'sqlite_autoindex%'",
    )
    .fetch_all(&pool)
    .await
    .expect("índices de la cola");
    assert!(indexes.contains(&"idx_player_queue_entries_kind_position".into()));
    assert!(indexes.contains(&"idx_player_queue_entries_single_current".into()));

    let duplicate_current = sqlx::query(
        "INSERT INTO player_queue_entries (entry_id, track_id, kind, position) \
         VALUES ('otra-current', ?, 'current', 1)",
    )
    .bind(track_b)
    .execute(&pool)
    .await;
    assert!(
        duplicate_current.is_err(),
        "el índice parcial de current sigue siendo único"
    );

    sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(track_a)
        .execute(&pool)
        .await
        .expect("borrar track legacy");
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM player_queue_entries WHERE track_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .expect("entradas de biblioteca restantes");
    assert_eq!(remaining, 1, "ON DELETE CASCADE sigue activo");
}
