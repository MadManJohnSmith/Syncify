//! Regression tests for audit items 20 and 21 (BD-2, BD-5), migration 0088.
//!
//! BD-2 — 0086/0087 mirror a track when its service identity or its artist link
//! is written, but nothing mirrored the EDITS of an already mirrored track:
//! `tracks.title`, `tracks.album_id`, `tracks.duration_ms`,
//! `tracks.audio_quality` and `albums.title` corrections left the mirror with
//! the values the track had at import time, and both migration consumers
//! (preview/start migration and search_destination_track) read the mirror.
//!
//! BD-5 — the 0085 triggers overwrote `albums.total_tracks` with COUNT(*) on
//! every track write, so importing 3 of a 20-track release advertised 3. Now
//! `total_tracks` keeps the declared release total and
//! `albums.local_track_count` carries how many of them are imported here.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

/// Seeds services (1 = spotify) and returns an album id.
async fn seed_album(
    pool: &SqlitePool,
    title: &str,
    total_tracks: Option<i64>,
    is_stub: i64,
) -> i64 {
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz')")
        .execute(pool)
        .await
        .unwrap();

    sqlx::query_scalar(
        "INSERT INTO albums (title, total_tracks, is_stub) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(total_tracks)
    .bind(is_stub)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Inserts a track with its artist link and its spotify identity, i.e. a track
/// the 0086/0087 triggers mirror into `library_items`.
async fn seed_mirrored_track(pool: &SqlitePool, title: &str, album_id: Option<i64>) -> i64 {
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(format!("{} Artist", title))
        .fetch_one(pool)
        .await
        .unwrap();

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, audio_quality)
         VALUES (?, ?, 200000, 'lossless') RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available, quality_score)
         VALUES (?, 1, ?, 1, 100)",
    )
    .bind(track_id)
    .bind(format!("sp-{}", track_id))
    .execute(pool)
    .await
    .unwrap();

    track_id
}

async fn mirrored_row(
    pool: &SqlitePool,
    track_id: i64,
) -> Option<(String, String, Option<String>, i64, Option<String>)> {
    sqlx::query_as(
        "SELECT title, artist, album, duration_ms, quality FROM library_items WHERE id = ?",
    )
    .bind(track_id)
    .fetch_optional(pool)
    .await
    .unwrap()
}

async fn album_totals(pool: &SqlitePool, album_id: i64) -> (Option<i64>, Option<i64>) {
    sqlx::query_as("SELECT total_tracks, local_track_count FROM albums WHERE id = ?")
        .bind(album_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

// ============================================================================
// BD-2: catalog edits reach the mirror
// ============================================================================

#[tokio::test]
async fn test_track_title_correction_refreshes_the_mirror() {
    let pool = setup_test_db().await;
    let album = seed_album(&pool, "Mirror Album", None, 0).await;
    let track = seed_mirrored_track(&pool, "Old Title", Some(album)).await;

    assert_eq!(
        mirrored_row(&pool, track).await.unwrap().0,
        "Old Title",
        "fixture setup: the mirror starts with the imported title"
    );

    sqlx::query("UPDATE tracks SET title = 'Corrected Title' WHERE id = ?")
        .bind(track)
        .execute(&pool)
        .await
        .unwrap();

    let row = mirrored_row(&pool, track).await.unwrap();
    assert_eq!(
        row.0, "Corrected Title",
        "BD-2: a corrected title must reach library_items"
    );
    assert_eq!(
        row.1, "Old Title Artist",
        "BD-2: the artist link is untouched"
    );
    assert_eq!(row.2.as_deref(), Some("Mirror Album"));
    assert_eq!(row.3, 200000);
    assert_eq!(row.4.as_deref(), Some("lossless"));
}

// ============================================================================
// BD-5: declared release total vs imported track count
// ============================================================================

#[tokio::test]
async fn test_partial_import_keeps_the_declared_release_total() {
    let pool = setup_test_db().await;
    let album = seed_album(&pool, "Twenty Track Album", Some(20), 0).await;

    for n in 1..=3 {
        seed_mirrored_track(&pool, &format!("Track {}", n), Some(album)).await;
    }

    let (total, local) = album_totals(&pool, album).await;
    assert_eq!(
        total,
        Some(20),
        "BD-5: importing 3 of a 20-track release must keep the release total"
    );
    assert_eq!(local, Some(3), "BD-5: the imported count is tracked apart");
}
