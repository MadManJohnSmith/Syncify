//! Medida de escala de la Biblioteca (#622, #626, #656): una BD sintética con
//! la forma de la del propietario (≈27 400 pistas, ≈42 000 pertenencias,
//! ≈25 000 filas de playlist y apariciones, cuarentena parcial) y los tiempos
//! de la página, los contadores y las pestañas de álbumes y artistas.
//!
//! `#[ignore]`: es un banco, no una puerta (el reloj depende de la máquina y
//! del perfil de compilación). Las puertas de forma viven en
//! `library_query_shape_test.rs`. Ejecución:
//!
//! ```text
//! cargo nextest run -p syncify-tauri --test library_scale_bench_test --run-ignored only --no-capture
//! ```

use std::time::{Duration, Instant};

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_albums::{query_library_albums_inner, LibraryAlbumQuery};
use syncify_tauri_lib::commands::library_artists::{
    query_library_artists_inner, LibraryArtistQuery,
};
use syncify_tauri_lib::commands::library_query::{
    query_library, query_library_counts, LibraryQuery,
};

const SEED_SQL: &str = "
WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<4000)
  INSERT INTO artists (id, name) SELECT n, printf('Artist %04d', n) FROM seq;
WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<3000)
  INSERT INTO albums (id, title) SELECT n, printf('Album %04d', n) FROM seq;
WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<27400)
  INSERT INTO tracks (id, title, album_id, is_favorite, created_at, library_added_at)
  SELECT n, printf('Track %05d', (n*7919)%27400), (n%3000)+1, n%5=0, '2026-01-01',
         printf('2025-%02d-%02dT00:00:00Z', (n%12)+1, (n%28)+1) FROM seq;
INSERT INTO track_artists (track_id, artist_id, role) SELECT id, (id%4000)+1, 'primary' FROM tracks;
INSERT INTO track_sources (track_id, service_id, service_track_id) SELECT id, 1, 'sp-'||id FROM tracks;
INSERT INTO track_sources (track_id, service_id, service_track_id) SELECT id, 2, 'qb-'||id FROM tracks WHERE id%3=0;
INSERT INTO library_entries (account_id, track_id, added_at) SELECT 1, id, '2025-01-01' FROM tracks WHERE id%2=0;
INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, added_at)
  SELECT 1, id, 'favorite', NULL, '2025-01-01' FROM tracks WHERE id%2=0;
INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, added_at)
  SELECT 2, id, 'album', album_id, '2025-01-01' FROM tracks WHERE id%4<>1;
WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<150)
  INSERT INTO playlists (id, account_id, service_playlist_id, name)
  SELECT n, CASE WHEN n%3=0 THEN 3 ELSE 1 END, 'pl'||n, 'PL '||n FROM seq;
INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
  SELECT id, account_id, CASE account_id WHEN 1 THEN 1 ELSE 3 END, 'pl'||id FROM playlists;
INSERT INTO playlist_tracks (playlist_id, track_id, position)
  SELECT (id%150)+1, id, id FROM tracks WHERE id%10<9;
INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, added_at)
  SELECT pl.account_id, pt.track_id, 'playlist', pl.id, '2025-01-01'
  FROM playlist_tracks pt JOIN playlists pl ON pl.id = pt.playlist_id WHERE pt.track_id%3=0;
INSERT INTO track_appearances (track_id, playlist_source_id, account_id, service_id, position)
  SELECT pt.track_id, ps.id, ps.account_id, ps.service_id, pt.position
  FROM playlist_tracks pt JOIN playlist_sources ps ON ps.playlist_id = pt.playlist_id;
INSERT INTO sync_quarantine (membership_id) SELECT id FROM library_memberships WHERE id%50=0;
INSERT INTO sync_quarantine (playlist_source_id) SELECT id FROM playlist_sources WHERE id%40=0;
INSERT INTO downloads (track_id, file_path, file_format)
  SELECT id, '/nonexistent/syncify-bench/'||id||'.flac', 'FLAC' FROM tracks WHERE id%3=1;
";

async fn seed_owner_scale() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x'), (3, 3, 'A3', 'a3@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(SEED_SQL).execute(&pool).await.unwrap();
    // La app ejecuta `PRAGMA optimize` al arrancar (db.rs): con estadísticas.
    sqlx::raw_sql("ANALYZE").execute(&pool).await.unwrap();
    pool
}

async fn time<F, T>(label: &str, runs: u32, mut f: impl FnMut() -> F) -> Duration
where
    F: std::future::Future<Output = T>,
{
    let _ = f().await; // caliente
    let mut samples = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let _ = f().await;
        samples.push(start.elapsed());
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    println!("{label:<40} mediana {median:>10.2?} (n={runs})");
    median
}

#[tokio::test]
#[ignore = "banco de escala: mide, no es puerta"]
async fn banco_de_escala_de_la_biblioteca() {
    let pool = seed_owner_scale().await;
    let page = |offset: i64| LibraryQuery {
        offset,
        limit: Some(100),
        ..LibraryQuery::default()
    };
    let first = query_library(&pool, page(0)).await.unwrap();
    println!("total visible: {}", first.total);

    time("query_library offset 0", 5, || {
        query_library(&pool, page(0))
    })
    .await;
    time("query_library offset 5000", 5, || {
        query_library(&pool, page(5000))
    })
    .await;
    time("query_library_counts", 3, || {
        query_library_counts(&pool, page(0))
    })
    .await;
    time("query_library_albums offset 0", 3, || {
        query_library_albums_inner(&pool, LibraryAlbumQuery::default())
    })
    .await;
    time("query_library_artists offset 0", 3, || {
        query_library_artists_inner(&pool, LibraryArtistQuery::default())
    })
    .await;
}
