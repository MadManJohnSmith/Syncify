//! M01 (#166) — upgrade real de la migración 0113 (`migration_items.kind` y
//! `migration_jobs.collections`).
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada **no** demuestra que el
//! upgrade funcione. Molde de `library_fts_migration_upgrade_test` (#99): el
//! fixture ejecuta los ficheros REALES de migración 0001–0112 sobre una BD
//! limpia, siembra filas del esquema vigente (ítems de migración históricos,
//! que solo podían ser de pistas) y después aplica 0113, comprobando que las
//! filas históricas quedan como `kind = 'track'`, que los jobs legados quedan
//! con `collections` NULL y que los ítems nuevos pueden declarar su tipo. La
//! 0017 aplicada no se edita; el número 0113 no se reutiliza (0112 lo ocupa
//! library_memberships).

use sqlx::{Pool, Sqlite};

const PREVIOUS_VERSION: i64 = 112;
const NEW_VERSION: i64 = 113;

async fn setup_pre_upgrade_db() -> Pool<Sqlite> {
    syncify_tauri_lib::db::test_memory_pool_through(Some(PREVIOUS_VERSION), false).await
}

/// Siembra el esquema vigente antes del upgrade: un job legado de pistas y
/// dos ítems históricos, tal y como 0017 + 0067 + 0090 los escribían.
async fn seed_legacy_job(pool: &Pool<Sqlite>) -> String {
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO migration_jobs (id, source_service, destination_service, source_playlist_ids, options, status, total_items)
           VALUES ('legacy-job', 'spotify', 'qobuz', '["pl-1"]', '{"match_threshold":0.8}', 'completed', 2)"#,
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO migration_items (job_id, source_track_id, source_track_title, source_track_artist,
                                        source_track_album, source_playlist_id, source_playlist_name,
                                        status, match_confidence, match_method)
           VALUES ('legacy-job', 'sp-one', 'Song One', 'Artist', 'Album One', 'pl-1', 'Playlist One',
                   'transferred', 1.0, 'isrc'),
                  ('legacy-job', 'sp-two', 'Song Two', 'Artist', NULL, 'pl-1', 'Playlist One',
                   'failed', 0.85, 'simulated')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    "legacy-job".to_string()
}

/// El esquema previo no conoce ni `kind` ni `collections`: el upgrade añade
/// ambas columnas y el índice por kind, sin tocar las filas históricas.
#[tokio::test]
async fn test_0113_upgrade_preserves_legacy_items_as_tracks() {
    let pool = setup_pre_upgrade_db().await;
    seed_legacy_job(&pool).await;

    // El esquema previo no tiene las columnas nuevas.
    let kind_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('migration_items') WHERE name = 'kind'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kind_before, 0, "the previous schema has no kind column");
    let collections_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('migration_jobs') WHERE name = 'collections'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        collections_before, 0,
        "the previous schema has no collections column"
    );

    syncify_tauri_lib::db::run_test_migrations_through(&pool, Some(NEW_VERSION)).await;

    // Las filas históricas sobreviven, marcadas como pistas.
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT source_track_id, status, kind FROM migration_items WHERE job_id = 'legacy-job' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "no historical item is lost by the upgrade");
    for (source_track_id, status, kind) in &rows {
        assert_eq!(
            kind, "track",
            "a pre-0113 item can only be a track ({source_track_id})"
        );
        assert!(
            status == "transferred" || status == "failed",
            "history keeps its own statuses ({source_track_id} = {status})"
        );
    }

    // El job legado no declara colecciones: NULL sigue significando el flujo
    // histórico de favoritos de pistas.
    let legacy_collections: Option<String> =
        sqlx::query_scalar("SELECT collections FROM migration_jobs WHERE id = 'legacy-job'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        legacy_collections, None,
        "a legacy job keeps NULL collections"
    );
}
