//! #762 — migración 0144: `lyrics_config.tidal_native_enabled`.
//!
//! Mina de AGENTS: una BD recién migrada no demuestra que el upgrade funcione.
//! El fixture aplica las migraciones REALES hasta la anterior, deja una
//! `lyrics_config` con elecciones del usuario y después aplica 0144 con el
//! `MIGRATOR` completo.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const NEW_VERSION: i64 = 144;

fn migrator_through(max_version: i64) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version <= max_version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

#[tokio::test]
async fn upgrade_keeps_the_user_choices_and_turns_the_tidal_toggle_on() {
    let uri = format!(
        "sqlite:file:ly762_upgrade_{}?mode=memory&cache=shared",
        uuid::Uuid::new_v4().simple()
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&uri)
        .await
        .unwrap();
    migrator_through(NEW_VERSION - 1).run(&pool).await.unwrap();

    let before: Result<i64, _> =
        sqlx::query_scalar("SELECT tidal_native_enabled FROM lyrics_config WHERE id = 1")
            .fetch_one(&pool)
            .await;
    assert!(before.is_err(), "el esquema anterior no tiene la columna");

    sqlx::query(
        "UPDATE lyrics_config SET storage_format = 'database', auto_fetch_on_import = 0, \
         retry_failed = 0, retry_frequency = 'daily' WHERE id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();

    MIGRATOR.run(&pool).await.unwrap();

    let row: (String, i64, i64, String, i64) = sqlx::query_as(
        "SELECT storage_format, auto_fetch_on_import, retry_failed, retry_frequency, tidal_native_enabled \
         FROM lyrics_config WHERE id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, ("database".to_string(), 0, 0, "daily".to_string(), 1));
}

// ---------------------------------------------------------------------------
// #792 — migración 0150: el idioma preferido por defecto pasa de 'en' a
// 'original'. Mismo molde: migraciones REALES hasta la 0149, datos del usuario
// y después el `MIGRATOR` completo.
// ---------------------------------------------------------------------------

const LANGUAGE_VERSION: i64 = 150;

async fn pool_before_language_migration() -> sqlx::SqlitePool {
    let uri = format!(
        "sqlite:file:ly792_language_{}?mode=memory&cache=shared",
        uuid::Uuid::new_v4().simple()
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&uri)
        .await
        .unwrap();
    migrator_through(LANGUAGE_VERSION - 1)
        .run(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn upgrade_turns_the_old_default_language_into_original_and_keeps_explicit_choices() {
    for (before, after) in [
        ("en", "original"),
        ("es", "es"),
        ("match", "match"),
        ("multi", "multi"),
        ("original", "original"),
    ] {
        let pool = pool_before_language_migration().await;
        let stored: String =
            sqlx::query_scalar("SELECT preferred_language FROM lyrics_config WHERE id = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored, "en", "la 0014 sembraba 'en' como valor por defecto");

        sqlx::query(
            "UPDATE lyrics_config SET preferred_language = ?, storage_format = 'database' WHERE id = 1",
        )
        .bind(before)
        .execute(&pool)
        .await
        .unwrap();

        MIGRATOR.run(&pool).await.unwrap();

        let row: (String, String) = sqlx::query_as(
            "SELECT preferred_language, storage_format FROM lyrics_config WHERE id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row, (after.to_string(), "database".to_string()), "{before}");
    }
}

#[tokio::test]
async fn upgrade_drops_only_the_negative_cache_evidence_that_stopped_being_true() {
    let pool = pool_before_language_migration().await;
    sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
        .execute(&pool)
        .await
        .unwrap();
    for (provider, reason) in [
        ("lyricsplus", "failed"),
        ("kugou", "policy_rejected"),
        ("musixmatch_richsync", "requires_auth"),
        ("lrclib_synced", "not_found"),
        ("lrclib_plain", "not_found"),
    ] {
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, expires_at) \
             VALUES (1, ?, ?, datetime('now', '+7 days'))",
        )
        .bind(provider)
        .bind(reason)
        .execute(&pool)
        .await
        .unwrap();
    }

    MIGRATOR.run(&pool).await.unwrap();

    let left: Vec<String> = sqlx::query_scalar(
        "SELECT provider_id FROM lyrics_resolution_failures ORDER BY provider_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        left,
        ["lrclib_plain"],
        "0150 y 0153 invalidan los fallos de LyricsPlus, política de idioma, \
         LRCLIB synced (nuevo retry por título) y fuentes mejoradas o con credenciales ya cableadas; \
         el fallo de LRCLIB plain sigue valiendo"
    );
}

#[tokio::test]
async fn migration_0153_swaps_only_the_factory_pair_and_updates_sync_levels() {
    // 1. Default factory order swaps cleanly.
    let pool = pool_before_language_migration().await;
    MIGRATOR.run(&pool).await.unwrap();

    let rows: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT provider_id, priority, sync_level FROM lyrics_provider_settings \
         WHERE provider_id IN ('lyricsplus', 'lrclib_synced', 'kugou', 'netease_synced', 'spotify_color') \
         ORDER BY provider_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("kugou".into(), 8, "syllable".into()),
            ("lrclib_synced".into(), 10, "line".into()),
            ("lyricsplus".into(), 2, "syllable".into()),
            ("netease_synced".into(), 3, "syllable".into()),
            ("spotify_color".into(), 5, "syllable".into()),
        ]
    );

    // 2. Custom order preserves priorities while still updating LyricsPlus capability metadata.
    let custom_pool = pool_before_language_migration().await;
    sqlx::query("UPDATE lyrics_provider_settings SET priority = 2 WHERE provider_id = 'qqmusic'")
        .execute(&custom_pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE lyrics_provider_settings SET priority = 3 WHERE provider_id = 'lrclib_synced'",
    )
    .execute(&custom_pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE lyrics_provider_settings SET priority = 10 WHERE provider_id = 'lyricsplus'",
    )
    .execute(&custom_pool)
    .await
    .unwrap();
    MIGRATOR.run(&custom_pool).await.unwrap();

    let custom_rows: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT provider_id, priority, sync_level FROM lyrics_provider_settings \
         WHERE provider_id IN ('qqmusic', 'lrclib_synced', 'lyricsplus') \
         ORDER BY provider_id",
    )
    .fetch_all(&custom_pool)
    .await
    .unwrap();
    assert_eq!(
        custom_rows,
        vec![
            ("lrclib_synced".into(), 3, "line".into()),
            ("lyricsplus".into(), 10, "syllable".into()),
            ("qqmusic".into(), 2, "line".into()),
        ]
    );
}

#[tokio::test]
async fn a_fresh_install_and_a_settings_reset_both_start_on_original() {
    let uri = format!(
        "sqlite:file:ly792_fresh_{}?mode=memory&cache=shared",
        uuid::Uuid::new_v4().simple()
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&uri)
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();

    let stored: String =
        sqlx::query_scalar("SELECT preferred_language FROM lyrics_config WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, "original");
    assert_eq!(
        syncify_tauri_lib::models::LyricsConfig::default().preferred_language,
        "original",
        "restablecer ajustes escribe el mismo valor que una instalación nueva"
    );
}
