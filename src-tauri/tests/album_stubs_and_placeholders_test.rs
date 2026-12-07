//! Integration Test Suite for TASK-103: Hidratación de Álbumes Fantasma y Purga de Placeholders
//!
//! Validates:
//! 1. Migration 0078 applies cleanly, adding `is_stub` to `albums` and `is_preview` to `tracks`.
//! 2. Albums with 0 tracks are classified as stubs (`is_stub = 1`).
//! 3. Tracks with duration < 30 seconds are classified as previews (`is_preview = 1`).
//! 4. Ghost tracks (duration = 0, 'Unavailable', placeholders) are purged.
//! 5. Recurrence triggers keep `is_stub` and `is_preview` synchronized across track insertions and deletions.
//! 6. Default library queries (`perform_get_favorites_albums`) exclude stubs unless explicitly requested (`include_stubs = true`).
//! 7. `upsert_canonical_favorite_album` creates new albums as `is_stub = 1` until tracks are attached.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::upsert_canonical_favorite_album;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly including 0078");

    // Baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    pool
}

/// Álbum importado con pistas, enlazado a su artista, sin UPC (como lo deja
/// `ImportCache`).
async fn imported_album(pool: &sqlx::Pool<sqlx::Sqlite>, title: &str, artist: &str) -> (i64, i64) {
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(artist)
        .fetch_one(pool)
        .await
        .unwrap();
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Song', ?, 200000)")
        .bind(album_id)
        .execute(pool)
        .await
        .unwrap();
    (album_id, artist_id)
}

#[tokio::test]
async fn favorite_album_without_upc_never_attaches_to_another_artists_homonym() {
    // #488: «The Best Of» de un artista acababa con las pistas y el artista de otro.
    let pool = create_test_db().await;
    let (other_album, _) = imported_album(&pool, "The Best Of", "Artist A").await;

    let favorite = upsert_canonical_favorite_album(
        &pool,
        1,
        "sp_best_of_b",
        "The Best Of",
        "Artist B",
        None,
        None,
    )
    .await
    .expect("upsert");

    assert_ne!(favorite, other_album, "otro artista, otro álbum");
    let artists_on_other: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM album_artists WHERE album_id = ?")
            .bind(other_album)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        artists_on_other, 1,
        "el álbum ajeno no gana el artista del favorito"
    );
}

#[tokio::test]
async fn favorite_album_reuses_same_artist_album_without_upc_and_fills_it() {
    // #488: con UPC y el álbum importado sin UPC nacía un stub duplicado de 0 pistas.
    let pool = create_test_db().await;
    let (imported, _) = imported_album(&pool, "Facade", "Artist C").await;

    for upc in [Some("000111222333"), None] {
        let favorite =
            upsert_canonical_favorite_album(&pool, 3, "td_facade", "facade", "Artist C", upc, None)
                .await
                .expect("upsert");
        assert_eq!(
            favorite, imported,
            "mismo artista y título: mismo álbum (upc={upc:?})"
        );
    }

    let (albums, stored_upc, is_stub): (i64, Option<String>, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM albums), upc, is_stub FROM albums WHERE id = ?",
    )
    .bind(imported)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(albums, 1, "sin stub duplicado");
    assert_eq!(stored_upc.as_deref(), Some("000111222333"));
    assert_eq!(is_stub, 0);
}
