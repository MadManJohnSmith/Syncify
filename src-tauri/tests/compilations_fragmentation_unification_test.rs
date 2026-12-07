//! TASK-136: Integration and Regression Test Suite for Compilations Fragmentation Unification
//!
//! Validates:
//! 1. Import Gate compilation deduplication:
//!    - Multiple tracks of a compilation with different artists collapse into a single
//!      album record under canonical "Various Artists" with `is_compilation = 1`.
//! 2. Homonymous mono-artist albums isolation:
//!    - Legitimate mono-artist albums with identical titles (e.g. Queen "Greatest Hits" vs
//!      The Cure "Greatest Hits") are NEVER merged and preserve `is_compilation = 0`.
//! 3. Service struct compilation detection:
//!    - `SpotifyAlbum` and `TidalAlbum` correctly identify compilation releases via
//!      `album_type == "compilation"`, multiple artists, or Various Artists variants.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_core_domain::metadata::CANONICAL_VARIOUS_ARTISTS;
use syncify_tauri_lib::import_cache::ImportCache;
use syncify_tauri_lib::services::spotify::{SpotifyAlbum, SpotifyArtist};
use syncify_tauri_lib::services::tidal::{TidalAlbum, TidalArtist};

#[tokio::test]
async fn test_import_cache_compilation_deduplication() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory SQLite database");

    sqlx::query("PRAGMA foreign_keys = ON;")
        .execute(&pool)
        .await
        .expect("Enable foreign keys");

    // Apply all canonical migrations
    let migrator = sqlx::migrate!("./migrations");
    migrator
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    let mut cache = ImportCache::new();

    // 1. Create two individual artists that are part of the same compilation
    let artist_a = cache
        .get_or_create_artist(&pool, "Royksopp")
        .await
        .expect("Create Royksopp");
    let artist_b = cache
        .get_or_create_artist(&pool, "Moby")
        .await
        .expect("Create Moby");

    assert_ne!(artist_a, artist_b, "Artists must be distinct");

    // 2. Import first track of compilation 'Late Night Tales'
    let album_title = "Late Night Tales";
    let key_a = format!("{}:{}", artist_a, album_title);
    let album_id_1 = cache
        .get_or_create_album_with_compilation(
            &pool,
            &key_a,
            album_title,
            artist_a,
            Some("2002-01-01"),
            None,
            true, // Marked as compilation
        )
        .await
        .expect("Create compilation album track 1");

    // Verify album properties
    let (is_comp, title): (i64, String) =
        sqlx::query_as("SELECT is_compilation, title FROM albums WHERE id = ?")
            .bind(album_id_1)
            .fetch_one(&pool)
            .await
            .expect("Fetch album row");
    assert_eq!(is_comp, 1, "Album must be marked as compilation");
    assert_eq!(title, album_title);

    // Verify album artist is canonical Various Artists
    let va_artist_name: String = sqlx::query_scalar(
        "SELECT ar.name FROM album_artists aa
         JOIN artists ar ON ar.id = aa.artist_id
         WHERE aa.album_id = ? AND aa.is_primary = 1",
    )
    .bind(album_id_1)
    .fetch_one(&pool)
    .await
    .expect("Fetch primary album artist");
    assert_eq!(
        va_artist_name, CANONICAL_VARIOUS_ARTISTS,
        "Primary album artist must be Various Artists"
    );

    // 3. Import second track of compilation 'Late Night Tales' with different artist
    let key_b = format!("{}:{}", artist_b, album_title);
    let album_id_2 = cache
        .get_or_create_album_with_compilation(
            &pool,
            &key_b,
            album_title,
            artist_b,
            Some("2002-01-01"),
            None,
            true, // Also marked as compilation
        )
        .await
        .expect("Create compilation album track 2");

    assert_eq!(
        album_id_1, album_id_2,
        "Compilation tracks with different artists must collapse into the exact same album ID"
    );

    // Verify only ONE album exists with this title
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE LOWER(title) = LOWER(?)")
            .bind(album_title)
            .fetch_one(&pool)
            .await
            .expect("Count albums");
    assert_eq!(
        count, 1,
        "Only one album record must exist for this compilation"
    );
}

#[tokio::test]
async fn test_mono_artist_homonymous_albums_not_merged() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory SQLite database");

    sqlx::query("PRAGMA foreign_keys = ON;")
        .execute(&pool)
        .await
        .expect("Enable foreign keys");

    let migrator = sqlx::migrate!("./migrations");
    migrator
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    let mut cache = ImportCache::new();

    let queen_id = cache
        .get_or_create_artist(&pool, "Queen")
        .await
        .expect("Create Queen");
    let cure_id = cache
        .get_or_create_artist(&pool, "The Cure")
        .await
        .expect("Create The Cure");

    // Album 1: Queen - 'Greatest Hits'
    let album_title = "Greatest Hits";
    let key_queen = format!("{}:{}", queen_id, album_title);
    let queen_album_id = cache
        .get_or_create_album_with_compilation(
            &pool,
            &key_queen,
            album_title,
            queen_id,
            Some("1981-10-26"),
            None,
            false, // Mono-artist release
        )
        .await
        .expect("Create Queen Greatest Hits");

    // Album 2: The Cure - 'Greatest Hits'
    let key_cure = format!("{}:{}", cure_id, album_title);
    let cure_album_id = cache
        .get_or_create_album_with_compilation(
            &pool,
            &key_cure,
            album_title,
            cure_id,
            Some("2001-11-13"),
            None,
            false, // Mono-artist release
        )
        .await
        .expect("Create Cure Greatest Hits");

    // Verify albums remain distinct!
    assert_ne!(
        queen_album_id, cure_album_id,
        "Homonymous mono-artist albums must NEVER merge into the same album ID"
    );

    // Verify Queen album is linked to Queen and is_compilation = 0
    let (queen_is_comp, queen_artist): (i64, String) = sqlx::query_as(
        "SELECT a.is_compilation, ar.name FROM albums a
         JOIN album_artists aa ON aa.album_id = a.id AND aa.is_primary = 1
         JOIN artists ar ON ar.id = aa.artist_id
         WHERE a.id = ?",
    )
    .bind(queen_album_id)
    .fetch_one(&pool)
    .await
    .expect("Query Queen album");
    assert_eq!(queen_is_comp, 0, "Queen album must not be compilation");
    assert_eq!(queen_artist, "Queen");

    // Verify Cure album is linked to The Cure and is_compilation = 0
    let (cure_is_comp, cure_artist): (i64, String) = sqlx::query_as(
        "SELECT a.is_compilation, ar.name FROM albums a
         JOIN album_artists aa ON aa.album_id = a.id AND aa.is_primary = 1
         JOIN artists ar ON ar.id = aa.artist_id
         WHERE a.id = ?",
    )
    .bind(cure_album_id)
    .fetch_one(&pool)
    .await
    .expect("Query Cure album");
    assert_eq!(cure_is_comp, 0, "The Cure album must not be compilation");
    assert_eq!(cure_artist, "The Cure");
}

#[test]
fn test_spotify_and_tidal_compilation_detection() {
    // 1. SpotifyAlbum: compilation via album_type
    let mut spotify_comp = SpotifyAlbum::default();
    spotify_comp.name = "Rock Now".to_string();
    spotify_comp.album_type = Some("compilation".to_string());
    assert!(spotify_comp.is_compilation());

    // 2. SpotifyAlbum: compilation via multiple artists
    let mut spotify_multi = SpotifyAlbum::default();
    spotify_multi.name = "50 najlepszych polskich piosenek".to_string();
    spotify_multi.artists = vec![
        SpotifyArtist {
            id: "1".to_string(),
            name: "Artist 1".to_string(),
        },
        SpotifyArtist {
            id: "2".to_string(),
            name: "Artist 2".to_string(),
        },
    ];
    assert!(spotify_multi.is_compilation());

    // 3. SpotifyAlbum: compilation via Various Artists
    let mut spotify_va = SpotifyAlbum::default();
    spotify_va.artists = vec![SpotifyArtist {
        id: "1".to_string(),
        name: "Various Artists".to_string(),
    }];
    assert!(spotify_va.is_compilation());

    // 4. SpotifyAlbum: standard mono-artist
    let mut spotify_mono = SpotifyAlbum::default();
    spotify_mono.album_type = Some("album".to_string());
    spotify_mono.artists = vec![SpotifyArtist {
        id: "1".to_string(),
        name: "Queen".to_string(),
    }];
    assert!(!spotify_mono.is_compilation());

    // 5. TidalAlbum: compilation via album_type
    let tidal_comp = TidalAlbum {
        tidal_id: 100,
        title: "Top Hits".to_string(),
        cover: None,
        release_date: None,
        total_tracks: Some(20),
        artist: None,
        artists: None,
        album_type: Some("COMPILATION".to_string()),
        upc: None,
        label: None,
    };
    assert!(tidal_comp.is_compilation());

    // 6. TidalAlbum: compilation via Various Artists
    let tidal_va = TidalAlbum {
        tidal_id: 101,
        title: "Summer 2025".to_string(),
        cover: None,
        release_date: None,
        total_tracks: Some(15),
        artist: Some(TidalArtist {
            id: 999,
            name: "Various Artists".to_string(),
        }),
        artists: None,
        album_type: None,
        upc: None,
        label: None,
    };
    assert!(tidal_va.is_compilation());

    // 7. TidalAlbum: mono-artist
    let tidal_mono = TidalAlbum {
        tidal_id: 102,
        title: "A Night at the Opera".to_string(),
        cover: None,
        release_date: None,
        total_tracks: Some(12),
        artist: Some(TidalArtist {
            id: 42,
            name: "Queen".to_string(),
        }),
        artists: None,
        album_type: Some("ALBUM".to_string()),
        upc: None,
        label: None,
    };
    assert!(!tidal_mono.is_compilation());

    // 8. #488: «best of» de un solo artista marcado `compilation` por el
    //    proveedor: NO es Various Artists (fundía todos los «The Best Of»).
    let mut spotify_best_of = SpotifyAlbum::default();
    spotify_best_of.name = "The Best Of".to_string();
    spotify_best_of.album_type = Some("compilation".to_string());
    spotify_best_of.artists = vec![SpotifyArtist {
        id: "1".to_string(),
        name: "Single Artist".to_string(),
    }];
    assert!(!spotify_best_of.is_compilation());

    let tidal_best_of = TidalAlbum {
        tidal_id: 103,
        title: "The Best Of".to_string(),
        cover: None,
        release_date: None,
        total_tracks: Some(18),
        artist: Some(TidalArtist {
            id: 7,
            name: "Single Artist".to_string(),
        }),
        artists: None,
        album_type: Some("COMPILATION".to_string()),
        upc: None,
        label: None,
    };
    assert!(!tidal_best_of.is_compilation());
}
