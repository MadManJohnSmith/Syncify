//! Issue #665 — `services.supports_download` refleja el adaptador real
//! (ADR-0009). La semilla de 0002 dejó Deezer y SoundCloud en 1 sin adaptador
//! de descarga; la migración 0138 los baja a 0 hasta que el adaptador aterrice.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade.
//! El fixture aplica las migraciones REALES anteriores a 0138 sobre una BD
//! limpia y después la 0138.

use sqlx::{Pool, Sqlite};

const NEW_VERSION: i64 = 138;

async fn supports_download(pool: &Pool<Sqlite>, service: &str) -> i64 {
    sqlx::query_scalar("SELECT supports_download FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|e| panic!("servicio {service}: {e}"))
}

#[tokio::test]
async fn el_upgrade_a_0138_retira_la_descarga_de_deezer_y_soundcloud() {
    let pool = syncify_tauri_lib::db::test_memory_pool_through(Some(NEW_VERSION - 1), false).await;
    assert_eq!(
        supports_download(&pool, "deezer").await,
        1,
        "semilla previa"
    );
    assert_eq!(
        supports_download(&pool, "soundcloud").await,
        1,
        "semilla previa"
    );

    syncify_tauri_lib::db::run_test_migrations_through(&pool, Some(155)).await;

    assert_eq!(supports_download(&pool, "deezer").await, 0);
    assert_eq!(supports_download(&pool, "soundcloud").await, 0);
    // Los proveedores con adaptador siguen descargables.
    assert_eq!(supports_download(&pool, "qobuz").await, 1);
    assert_eq!(supports_download(&pool, "tidal").await, 1);

    // 0159 (D12, #124): el adaptador de SoundCloud aterriza y solo él vuelve.
    syncify_tauri_lib::db::run_test_migrations_through(&pool, None).await;
    assert_eq!(supports_download(&pool, "soundcloud").await, 1);
    assert_eq!(supports_download(&pool, "deezer").await, 0);
}
