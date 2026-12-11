//! #673 — upgrade real de los ajustes de escritura de etiquetas enriquecidas.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade. El fixture
//! aplica los ficheros REALES de migración hasta 0138 (el esquema anterior), toca la fila
//! de preferencias como lo haría una persona y después aplica 0146: la fila se conserva y
//! los dos ajustes nuevos aterrizan en su valor de fábrica.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const BASE_VERSION: i64 = 138;
const NEW_VERSION: i64 = 146;

#[tokio::test]
async fn el_upgrade_conserva_la_fila_y_aplica_los_defaults_del_dueno() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    for m in MIGRATOR.iter().filter(|m| m.version <= BASE_VERSION) {
        sqlx::raw_sql(&m.sql)
            .execute(&pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {e}", m.version));
    }

    let before = sqlx::query("SELECT write_enriched_tags_to_downloads FROM metadata_preferences")
        .fetch_one(&pool)
        .await;
    assert!(before.is_err(), "las columnas no existen antes de 0146");

    sqlx::query("UPDATE metadata_preferences SET write_label = 0, weight_genre = 7 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0146 existe");
    sqlx::raw_sql(&migration.sql)
        .execute(&pool)
        .await
        .expect("0146 aplica sobre el esquema anterior");

    let (downloads, external, write_label, weight_genre): (bool, bool, bool, i64) = sqlx::query_as(
        "SELECT write_enriched_tags_to_downloads, write_enriched_tags_to_external,
                write_label, weight_genre FROM metadata_preferences WHERE id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(downloads, "descargas de Syncify: activado por defecto");
    assert!(!external, "ficheros externos: apagado por defecto");
    assert!(!write_label, "una elección previa de la persona no se toca");
    assert_eq!(weight_genre, 7);

    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
}
