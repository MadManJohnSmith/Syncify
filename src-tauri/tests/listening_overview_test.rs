//! Resumen de escucha del Dashboard (`perform_listening_overview`).
//!
//! Qué fija este archivo:
//!   1. Solo cuentan pistas con escuchas locales (`play_count > 0`).
//!   2. Más escuchadas: orden por escuchas, con artista primario y portada del
//!      álbum; una pista fusionada (merge aplicado) no aparece.
//!   3. Artistas: suma de escuchas de sus pistas como primario; un artista
//!      solo invitado (`featured`) no suma.
//!   4. Escuchado hace poco: orden por `last_played` descendente.
//!   5. Redescubrir: solo pistas cuya última escucha es más antigua que el
//!      umbral, las más escuchadas primero.
//!   6. El límite se acota y una biblioteca sin escuchas da listas vacías.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

use syncify_tauri_lib::commands::listening::perform_listening_overview;

async fn migrated_pool() -> SqlitePool {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("cadena de conexión en memoria")
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .expect("pool en memoria");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones frescas");
    pool
}

async fn artist(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("artista")
}

async fn album(pool: &SqlitePool, title: &str, cover: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO albums (title, cover_art_url) VALUES (?, ?) RETURNING id")
        .bind(title)
        .bind(cover)
        .fetch_one(pool)
        .await
        .expect("álbum")
}

/// Pista con escuchas; `days_ago` fija `last_played` relativo a ahora.
async fn track(
    pool: &SqlitePool,
    title: &str,
    album_id: Option<i64>,
    plays: i64,
    days_ago: Option<i64>,
) -> i64 {
    let last_played = days_ago.map(|d| format!("-{d} days"));
    sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, play_count, last_played) \
         VALUES (?, ?, ?, CASE WHEN ? IS NULL THEN NULL ELSE datetime('now', ?) END) \
         RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(plays)
    .bind(&last_played)
    .bind(&last_played)
    .fetch_one(pool)
    .await
    .expect("pista")
}

async fn credit(pool: &SqlitePool, track_id: i64, artist_id: i64, role: &str) {
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, ?)")
        .bind(track_id)
        .bind(artist_id)
        .bind(role)
        .execute(pool)
        .await
        .expect("crédito");
}

#[tokio::test]
async fn empty_library_gives_empty_lists() {
    let pool = migrated_pool().await;
    track(&pool, "Sin escuchar", None, 0, None).await;

    let overview = perform_listening_overview(&pool, None, 30).await.unwrap();

    assert_eq!(overview.total_plays, 0);
    assert!(overview.top_tracks.is_empty());
    assert!(overview.top_artists.is_empty());
    assert!(overview.recently_played.is_empty());
    assert!(overview.rediscover.is_empty());
}

#[tokio::test]
async fn lists_are_ordered_and_scoped_to_local_plays() {
    let pool = migrated_pool().await;
    let ana = artist(&pool, "Ana").await;
    let beto = artist(&pool, "Beto").await;
    let invitada = artist(&pool, "Invitada").await;
    let disco = album(&pool, "Disco", "https://img.example/disco.jpg").await;

    let a1 = track(&pool, "A1", Some(disco), 9, Some(60)).await;
    let a2 = track(&pool, "A2", Some(disco), 4, Some(1)).await;
    let b1 = track(&pool, "B1", None, 7, Some(0)).await;
    let nunca = track(&pool, "Nunca", None, 0, None).await;
    credit(&pool, a1, ana, "primary").await;
    credit(&pool, a2, ana, "primary").await;
    credit(&pool, b1, beto, "primary").await;
    credit(&pool, a1, invitada, "featured").await;
    credit(&pool, nunca, invitada, "primary").await;

    let overview = perform_listening_overview(&pool, None, 30).await.unwrap();

    assert_eq!(overview.total_plays, 20);

    let top: Vec<_> = overview
        .top_tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(top, ["A1", "B1", "A2"]);
    let first = &overview.top_tracks[0];
    assert_eq!(first.artist_name.as_deref(), Some("Ana"));
    assert_eq!(first.album_title.as_deref(), Some("Disco"));
    assert_eq!(
        first.cover_art_url.as_deref(),
        Some("https://img.example/disco.jpg")
    );
    assert_eq!(first.play_count, 9);

    let artists: Vec<_> = overview
        .top_artists
        .iter()
        .map(|a| (a.name.as_str(), a.play_count, a.track_count))
        .collect();
    assert_eq!(artists, [("Ana", 13, 2), ("Beto", 7, 1)]);

    let recent: Vec<_> = overview
        .recently_played
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(recent, ["B1", "A2", "A1"]);

    let rediscover: Vec<_> = overview
        .rediscover
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(rediscover, ["A1"]);
}

#[tokio::test]
async fn merged_tracks_are_left_out() {
    let pool = migrated_pool().await;
    let source = track(&pool, "Fusionada", None, 50, Some(2)).await;
    let target = track(&pool, "Destino", None, 3, Some(2)).await;
    sqlx::query(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json) \
         VALUES (?, ?, 'isrc', '{}')",
    )
    .bind(source)
    .bind(target)
    .execute(&pool)
    .await
    .expect("merge aplicado");

    let overview = perform_listening_overview(&pool, None, 30).await.unwrap();

    let top: Vec<_> = overview
        .top_tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(top, ["Destino"]);
    assert_eq!(overview.total_plays, 3);
}

#[tokio::test]
async fn limit_is_clamped() {
    let pool = migrated_pool().await;
    for i in 0..3 {
        track(&pool, &format!("T{i}"), None, i + 1, Some(1)).await;
    }

    let one = perform_listening_overview(&pool, Some(0), 30)
        .await
        .unwrap();
    assert_eq!(one.top_tracks.len(), 1);
    assert_eq!(one.top_tracks[0].title, "T2");

    let all = perform_listening_overview(&pool, Some(500), 30)
        .await
        .unwrap();
    assert_eq!(all.top_tracks.len(), 3);
}
