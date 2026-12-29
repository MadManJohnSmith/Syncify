//! #673 — upgrade real de los ajustes de escritura de etiquetas enriquecidas.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade. El fixture
//! aplica los ficheros REALES de migración hasta 0138 (el esquema anterior), toca la fila
//! de preferencias como lo haría una persona y después aplica 0146: la fila se conserva y
//! los dos ajustes nuevos aterrizan en su valor de fábrica.

use syncify_tauri_lib::db::{run_test_migrations_through, test_memory_pool_through};

const BASE_VERSION: i64 = 138;
const NEW_VERSION: i64 = 146;

#[tokio::test]
async fn el_upgrade_conserva_la_fila_y_aplica_los_defaults_del_dueno() {
    let pool = test_memory_pool_through(Some(BASE_VERSION), false).await;

    let before = sqlx::query("SELECT write_enriched_tags_to_downloads FROM metadata_preferences")
        .fetch_one(&pool)
        .await;
    assert!(before.is_err(), "las columnas no existen antes de 0146");

    sqlx::query("UPDATE metadata_preferences SET write_label = 0, weight_genre = 7 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    run_test_migrations_through(&pool, Some(NEW_VERSION)).await;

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
