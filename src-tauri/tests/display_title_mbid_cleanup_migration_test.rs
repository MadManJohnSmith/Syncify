//! #716 — upgrade real de la limpieza de `display_title` escrito con el MBID
//! (fallo de #712).
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade.
//! El fixture ejecuta los ficheros REALES de migración hasta 0134, siembra
//! filas malas y legítimas y después aplica 0137. Solo cae lo demostrable:
//! `display_title` idéntico a `TRIM(title) || ' (' || <MBID o centinela> || ')'`.
//! `file_disambiguator`, `downloads` y el disco no se tocan.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const BASE_VERSION: i64 = 134;
const NEW_VERSION: i64 = 137;

const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";
const OTHER_MBID: &str = "0f3c7b4e-2a1d-4c8e-9b6f-1d2e3f4a5b6c";

async fn apply_migrations_through(pool: &Pool<Sqlite>, max_version: i64) {
    for migration in MIGRATOR.iter().filter(|m| m.version <= max_version) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

async fn apply_migration(pool: &Pool<Sqlite>, version: i64) {
    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == version)
        .unwrap_or_else(|| panic!("la migración {version} no existe"));
    sqlx::raw_sql(&migration.sql)
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("migración {} falló: {}", version, e));
}

async fn display_title(pool: &Pool<Sqlite>, id: i64) -> Option<String> {
    sqlx::query_scalar("SELECT display_title FROM tracks WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("leer display_title")
}

#[tokio::test]
async fn el_upgrade_limpia_solo_el_display_title_derivado_del_mbid() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    apply_migrations_through(&pool, BASE_VERSION).await;

    // Malas: el MBID vigente o un centinela como sufijo exacto.
    // Legítimas: versión real, sin sufijo, MBID que ya no es el de la pista,
    // y un título que lleva el texto del MBID en el propio `title`.
    sqlx::query(
        "INSERT INTO tracks (id, title, musicbrainz_id, display_title, file_disambiguator) VALUES \
         (1, 'Heroes', ?1, 'Heroes (' || ?1 || ')', ?1), \
         (2, '  Heroes ', ?1, 'Heroes (' || ?1 || ')', NULL), \
         (3, 'Low', 'NOT_FOUND', 'Low (NOT_FOUND)', NULL), \
         (4, 'Station', 'MISMATCH', 'Station (MISMATCH)', NULL), \
         (5, 'Heroes', ?1, 'Heroes (Live)', 'Live'), \
         (6, 'Heroes', ?1, NULL, NULL), \
         (7, 'Heroes', ?2, 'Heroes (' || ?1 || ')', NULL), \
         (8, 'Sound and Vision', NULL, 'Sound and Vision (Remastered)', 'Remastered'), \
         (9, 'Heroes (' || ?1 || ')', ?1, 'Heroes (' || ?1 || ')', NULL)",
    )
    .bind(MBID)
    .bind(OTHER_MBID)
    .execute(&pool)
    .await
    .expect("sembrar pistas");

    apply_migration(&pool, NEW_VERSION).await;

    assert_eq!(
        display_title(&pool, 1).await,
        None,
        "MBID vigente como sufijo"
    );
    assert_eq!(display_title(&pool, 2).await, None, "con espacios en title");
    assert_eq!(display_title(&pool, 3).await, None, "centinela NOT_FOUND");
    assert_eq!(display_title(&pool, 4).await, None, "centinela MISMATCH");

    assert_eq!(
        display_title(&pool, 5).await.as_deref(),
        Some("Heroes (Live)")
    );
    assert_eq!(display_title(&pool, 6).await, None);
    let stale = format!("Heroes ({MBID})");
    assert_eq!(
        display_title(&pool, 7).await.as_deref(),
        Some(stale.as_str()),
        "un MBID que ya no es el de la pista no es demostrable"
    );
    assert_eq!(
        display_title(&pool, 8).await.as_deref(),
        Some("Sound and Vision (Remastered)")
    );
    assert_eq!(
        display_title(&pool, 9).await.as_deref(),
        Some(stale.as_str()),
        "el título original no lleva sufijo añadido"
    );

    let file_disambiguator: Option<String> =
        sqlx::query_scalar("SELECT file_disambiguator FROM tracks WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("leer file_disambiguator");
    assert_eq!(
        file_disambiguator.as_deref(),
        Some(MBID),
        "file_disambiguator queda para el plan inverso con baseline"
    );

    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("integrity_check");
    assert_eq!(integrity, "ok");
}
