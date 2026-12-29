//! ADR-0031 — migración 0174: `lyrics_versions.vocal_ttml` y la Fuente Unison.
//!
//! El fixture aplica las migraciones REALES hasta la 0173, deja datos del
//! usuario y después aplica la 0174.

use sqlx::SqlitePool;
use syncify_tauri_lib::db::{run_test_migrations_through, test_memory_pool_through};
use syncify_tauri_lib::services::lyrics_versions::{
    active_version, list_unified_versions, pin_version,
};

const NEW_VERSION: i64 = 174;

async fn pool_before() -> SqlitePool {
    test_memory_pool_through(Some(NEW_VERSION - 1), false).await
}

async fn run(pool: &SqlitePool, sql: &str) {
    sqlx::query(sql).execute(pool).await.expect(sql);
}

async fn unison(pool: &SqlitePool) -> (i64, i64, String) {
    sqlx::query_as(
        "SELECT enabled, priority, sync_level FROM lyrics_provider_settings \
         WHERE provider_id = 'unison'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn order(pool: &SqlitePool) -> Vec<(String, i64, i64)> {
    sqlx::query_as(
        "SELECT provider_id, priority, enabled FROM lyrics_provider_settings \
         WHERE provider_id <> 'unison' ORDER BY provider_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn upgrade_keeps_stored_lyrics_and_the_pin() {
    let pool = pool_before().await;
    run(
        &pool,
        "INSERT INTO tracks (id, title) VALUES (1, 'Paper Boats')",
    )
    .await;
    run(
        &pool,
        "INSERT INTO lyrics (track_id, format, sync_level, source, content) \
         VALUES (1, 'plain', 'none', 'manual', 'Mine')",
    )
    .await;
    let (pinned_hash, finer_hash) = ("a".repeat(64), "b".repeat(64));
    run(
        &pool,
        &format!(
            "INSERT INTO lyrics_versions \
                 (id, track_id, provider_id, format, sync_level, content, content_hash, pinned_at) \
             VALUES (7, 1, 'lrclib_synced', 'lrc', 'line', '[00:01.00]Pinned', '{pinned_hash}', '2026-12-01'), \
                    (8, 1, 'lyricsplus', 'lrc', 'word', '[00:01.00]<00:01.00>Finer', '{finer_hash}', NULL)"
        ),
    )
    .await;

    run_test_migrations_through(&pool, Some(NEW_VERSION)).await;

    let versions = list_unified_versions(&pool, 1).await.unwrap();
    assert_eq!(versions.len(), 3);
    assert!(versions
        .iter()
        .all(|v| v.vocal_ttml.is_none() && !v.vocal_roles));
    let active = active_version(&pool, 1).await.unwrap().unwrap();
    assert_eq!(
        (active.id, active.content.as_str()),
        (7, "[00:01.00]Pinned")
    );
    pin_version(&pool, 1, 8).await.unwrap();
    assert_eq!(active_version(&pool, 1).await.unwrap().unwrap().id, 8);
}

#[tokio::test]
async fn unison_joins_the_cascade_without_moving_the_user_order() {
    let factory = pool_before().await;
    let before = order(&factory).await;
    run_test_migrations_through(&factory, Some(NEW_VERSION)).await;
    assert_eq!(unison(&factory).await, (1, 4, "syllable".into()));
    assert_eq!(order(&factory).await, before);

    // El hueco 4 está ocupado: va al final.
    let custom = pool_before().await;
    run(
        &custom,
        "UPDATE lyrics_provider_settings SET priority = 4 WHERE provider_id = 'kugou'",
    )
    .await;
    let before = order(&custom).await;
    let last = before
        .iter()
        .map(|(_, priority, _)| *priority)
        .max()
        .unwrap();
    run_test_migrations_through(&custom, Some(NEW_VERSION)).await;
    assert_eq!(unison(&custom).await, (1, last + 1, "syllable".into()));
    assert_eq!(order(&custom).await, before);

    // Todas las Fuentes apagadas: entra apagada.
    let off = pool_before().await;
    run(&off, "UPDATE lyrics_provider_settings SET enabled = 0").await;
    run_test_migrations_through(&off, Some(NEW_VERSION)).await;
    assert_eq!(unison(&off).await.0, 0);
}

#[tokio::test]
async fn only_the_lyricsplus_misses_are_forgotten() {
    let pool = pool_before().await;
    run(&pool, "INSERT INTO tracks (id, title) VALUES (1, 'Song')").await;
    run(
        &pool,
        "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, expires_at) \
         VALUES (1, 'lyricsplus', 'not_found', datetime('now', '+7 days')), \
                (1, 'lrclib_plain', 'not_found', datetime('now', '+7 days'))",
    )
    .await;

    run_test_migrations_through(&pool, Some(NEW_VERSION)).await;

    let left: Vec<String> =
        sqlx::query_scalar("SELECT provider_id FROM lyrics_resolution_failures")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left, ["lrclib_plain"]);
}
