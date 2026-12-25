//! Auditoría de Metadata (WP-14).
//! - PL-01: la migración 0160 repara pistas guardadas con el rol 'main', que
//!   el resto de la app no lee.
//! - PL-13: los filtros de huecos se evalúan sobre toda la biblioteca.

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, LibraryQuery, MetadataIssueFilter,
};

async fn seed() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Ana'), (2, 'Bea')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'First')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, isrc, genre, release_year) VALUES \
         (1, 'Has all', 1, 'ISRC1', 'Rock', 2001), \
         (2, 'No isrc', 1, NULL, 'Rock', 2002), \
         (3, 'No genre', 1, 'ISRC3', NULL, 2003)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

#[tokio::test]
async fn la_migracion_0160_pasa_main_a_primary_sin_duplicar() {
    let pool = seed().await;
    // Pista 1: solo 'main' (debe pasar a 'primary'). Pista 2: 'primary' y un
    // 'main' sobrante del mismo artista (debe desaparecer).
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'main'), (2, 2, 'primary'), (2, 1, 'main')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let sql = include_str!("../migrations/0160_track_artists_main_to_primary.sql");
    sqlx::raw_sql(sql).execute(&pool).await.unwrap();

    let rows: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT track_id, artist_id, role FROM track_artists ORDER BY track_id, artist_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![(1, 1, "primary".to_string()), (2, 2, "primary".to_string())]
    );
}

#[tokio::test]
async fn los_filtros_de_huecos_miran_toda_la_biblioteca() {
    let pool = seed().await;
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'primary'), (2, 1, 'primary'), (3, 2, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Pertenencia viva: sin ella la pista no sale en la biblioteca.
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES (1, 1, 'A1', 'a1@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (1, 1, 1), (1, 2, 1), (1, 3, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let ids = |result: &syncify_tauri_lib::commands::library_query::LibraryQueryResult| {
        let mut ids: Vec<i64> = result.tracks.iter().map(|t| t.id).collect();
        ids.sort();
        ids
    };
    let all = query_library(&pool, LibraryQuery::default()).await.unwrap();
    assert_eq!(ids(&all), vec![1, 2, 3], "sin filtro");
    let missing_isrc = query_library(
        &pool,
        LibraryQuery {
            metadata_issues: vec![MetadataIssueFilter::MissingIsrc],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&missing_isrc), vec![2]);

    let either = query_library(
        &pool,
        LibraryQuery {
            metadata_issues: vec![
                MetadataIssueFilter::MissingIsrc,
                MetadataIssueFilter::MissingGenre,
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&either), vec![2, 3]);
}
