//! Issue #665 — `services.supports_download` refleja el adaptador real
//! (ADR-0009). La semilla de 0002 dejó Deezer y SoundCloud en 1 sin adaptador
//! de descarga; la migración 0138 los baja a 0 hasta que el adaptador aterrice.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade.
//! El fixture aplica las migraciones REALES anteriores a 0138 sobre una BD
//! limpia y después la 0138.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const NEW_VERSION: i64 = 138;

async fn apply_migrations(pool: &Pool<Sqlite>, keep: impl Fn(i64) -> bool) {
    for migration in MIGRATOR.iter().filter(|m| keep(m.version)) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

async fn supports_download(pool: &Pool<Sqlite>, service: &str) -> i64 {
    sqlx::query_scalar("SELECT supports_download FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|e| panic!("servicio {service}: {e}"))
}

#[tokio::test]
async fn el_upgrade_a_0138_retira_la_descarga_de_deezer_y_soundcloud() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");

    apply_migrations(&pool, |version| version < NEW_VERSION).await;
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

    apply_migrations(&pool, |version| (NEW_VERSION..160).contains(&version)).await;

    assert_eq!(supports_download(&pool, "deezer").await, 0);
    assert_eq!(supports_download(&pool, "soundcloud").await, 0);
    // Los proveedores con adaptador siguen descargables.
    assert_eq!(supports_download(&pool, "qobuz").await, 1);
    assert_eq!(supports_download(&pool, "tidal").await, 1);

    // 0160 (D12, #124): el adaptador de SoundCloud aterriza y solo él vuelve.
    apply_migrations(&pool, |version| version >= 160).await;
    assert_eq!(supports_download(&pool, "soundcloud").await, 1);
    assert_eq!(supports_download(&pool, "deezer").await, 0);
}
