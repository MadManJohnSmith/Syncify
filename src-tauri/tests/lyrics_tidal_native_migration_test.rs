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
