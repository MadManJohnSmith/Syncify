//! Integration Test Suite for TASK-82: Consolidación del Modelo de Favoritos y Filtros por Servicio
//!
//! Validates:
//! 1. `get_favorites_tracks` (via `perform_get_favorites_tracks`) filters correctly by streaming service
//!    (e.g., Spotify, Tidal) by joining canonical tracks with `track_sources` and `services`.
//! 2. Unfiltered and "all" favorites queries return all favorited tracks (`tracks.is_favorite = 1`).
//! 3. `get_favorites_albums` and `get_favorites_artists` filter by service and return canonical items.
//! 4. `push_favorite_to_service` (via `perform_push_favorite_sync`) updates canonical `tracks.is_favorite`,
//!    `library_entries.is_liked`, and the unified `favorites` table atomically.

use syncify_tauri_lib::commands::{
    perform_get_favorites_albums, perform_get_favorites_artists, perform_get_favorites_tracks,
    perform_push_favorite_sync,
};

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Accounts
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

/// Tabla por entidad (track/album/artist): cada fila siembra favoritos con
/// origen en distintos servicios y comprueba el filtrado por servicio.
#[tokio::test]
async fn test_get_favorites_service_filtering_by_entity() {
    enum Entity {
        Track,
        Album,
        Artist,
    }

    let db = create_test_db().await;

    for entity in [Entity::Track, Entity::Album, Entity::Artist] {
        match entity {
            Entity::Track => {
                // Track 1: Spotify favorite
                let t1_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Song Spotify', 'ISRC_SP_1', 1, datetime('now')) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
                sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp_track_1')")
        .bind(t1_id).execute(&db).await.unwrap();

                // Track 2: Tidal favorite
                let t2_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Song Tidal', 'ISRC_TI_2', 1, datetime('now')) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
                sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 3, 'ti_track_2')")
        .bind(t2_id).execute(&db).await.unwrap();

                // Track 3: Multi-service favorite (Spotify + Tidal)
                let t3_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Song Dual', 'ISRC_DUAL_3', 1, datetime('now')) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
                sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp_track_3')")
        .bind(t3_id).execute(&db).await.unwrap();
                sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 3, 'ti_track_3')")
        .bind(t3_id).execute(&db).await.unwrap();

                // Track 4: Spotify track, NOT favorite
                let t4_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Song NonFav', 'ISRC_NON_4', 0, NULL) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
                sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp_track_4')")
        .bind(t4_id).execute(&db).await.unwrap();

                // 1. Unfiltered query should return all 3 favorites (t1, t2, t3), excluding non-favorite (t4)
                let all_favs = perform_get_favorites_tracks(&db, None, None, None)
                    .await
                    .expect("query should succeed");
                assert_eq!(
                    all_favs.len(),
                    3,
                    "All 3 favorited tracks must be returned when no filter is provided"
                );
                let titles: Vec<&str> = all_favs.iter().map(|t| t.title.as_str()).collect();
                assert!(titles.contains(&"Song Spotify"));
                assert!(titles.contains(&"Song Tidal"));
                assert!(titles.contains(&"Song Dual"));
                assert!(!titles.contains(&"Song NonFav"));

                // 2. Filter "all" should return same 3 tracks
                let all_filter =
                    perform_get_favorites_tracks(&db, Some("all".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(all_filter.len(), 3);

                // 3. Filter "spotify" should return Song Spotify (t1) and Song Dual (t3)
                let spotify_favs =
                    perform_get_favorites_tracks(&db, Some("spotify".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(
                    spotify_favs.len(),
                    2,
                    "Spotify filter must return exactly 2 tracks"
                );
                let sp_titles: Vec<&str> = spotify_favs.iter().map(|t| t.title.as_str()).collect();
                assert!(sp_titles.contains(&"Song Spotify"));
                assert!(sp_titles.contains(&"Song Dual"));
                assert!(!sp_titles.contains(&"Song Tidal"));
                assert!(!sp_titles.contains(&"Song NonFav"));
                for item in &spotify_favs {
                    assert_eq!(item.service.to_lowercase(), "spotify");
                }

                // 4. Filter "tidal" should return Song Tidal (t2) and Song Dual (t3)
                let tidal_favs =
                    perform_get_favorites_tracks(&db, Some("tidal".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(
                    tidal_favs.len(),
                    2,
                    "Tidal filter must return exactly 2 tracks"
                );
                let ti_titles: Vec<&str> = tidal_favs.iter().map(|t| t.title.as_str()).collect();
                assert!(ti_titles.contains(&"Song Tidal"));
                assert!(ti_titles.contains(&"Song Dual"));
                assert!(!ti_titles.contains(&"Song Spotify"));
                for item in &tidal_favs {
                    assert_eq!(item.service.to_lowercase(), "tidal");
                }

                // 5. Filter "qobuz" should return 0 tracks since none have Qobuz sources
                let qobuz_favs =
                    perform_get_favorites_tracks(&db, Some("qobuz".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(qobuz_favs.len(), 0, "Qobuz filter must return 0 tracks");
            }
            Entity::Album => {
                // Seed albums
                sqlx::query("INSERT INTO albums (id, title, spotify_id, is_favorite, favorite_at) VALUES (1, 'Album Spotify', 'sp_alb_1', 1, datetime('now'))")
        .execute(&db).await.unwrap();
                sqlx::query("INSERT INTO albums (id, title, tidal_id, is_favorite, favorite_at) VALUES (2, 'Album Tidal', 'ti_alb_2', 1, datetime('now'))")
        .execute(&db).await.unwrap();
                sqlx::query("INSERT INTO albums (id, title, spotify_id, is_favorite, favorite_at) VALUES (3, 'Album NonFav', 'sp_alb_3', 0, NULL)")
        .execute(&db).await.unwrap();

                // Unfiltered albums
                let all_albums = perform_get_favorites_albums(&db, None, None, None)
                    .await
                    .expect("query should succeed");
                assert_eq!(all_albums.len(), 2, "Only favorited albums returned");

                // Spotify albums
                let sp_albums =
                    perform_get_favorites_albums(&db, Some("spotify".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(sp_albums.len(), 1);
                assert_eq!(sp_albums[0].title, "Album Spotify");
                assert_eq!(sp_albums[0].service, "spotify");

                // Tidal albums
                let ti_albums =
                    perform_get_favorites_albums(&db, Some("tidal".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(ti_albums.len(), 1);
                assert_eq!(ti_albums[0].title, "Album Tidal");
                assert_eq!(ti_albums[0].service, "tidal");
            }
            Entity::Artist => {
                // Seed artists
                sqlx::query("INSERT INTO artists (id, name, spotify_id, is_favorite, favorite_at) VALUES (1, 'Artist Spotify', 'sp_art_1', 1, datetime('now'))")
        .execute(&db).await.unwrap();
                sqlx::query("INSERT INTO artists (id, name, tidal_id, is_favorite, favorite_at) VALUES (2, 'Artist Tidal', 'ti_art_2', 1, datetime('now'))")
        .execute(&db).await.unwrap();
                sqlx::query("INSERT INTO artists (id, name, spotify_id, is_favorite, favorite_at) VALUES (3, 'Artist NonFav', 'sp_art_3', 0, NULL)")
        .execute(&db).await.unwrap();

                // Unfiltered artists
                let all_artists = perform_get_favorites_artists(&db, None, None, None)
                    .await
                    .expect("query should succeed");
                assert_eq!(all_artists.len(), 2);

                // Spotify artists
                let sp_artists =
                    perform_get_favorites_artists(&db, Some("spotify".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(sp_artists.len(), 1);
                assert_eq!(sp_artists[0].name, "Artist Spotify");
                assert_eq!(sp_artists[0].service, "spotify");

                // Tidal artists
                let ti_artists =
                    perform_get_favorites_artists(&db, Some("tidal".to_string()), None, None)
                        .await
                        .expect("query should succeed");
                assert_eq!(ti_artists.len(), 1);
                assert_eq!(ti_artists[0].name, "Artist Tidal");
                assert_eq!(ti_artists[0].service, "tidal");
            }
        }
    }
}

#[tokio::test]
async fn test_push_favorite_canonical_flags_and_library_entries() {
    let db = create_test_db().await;

    let account_id = 3i64; // Tidal account
    let service_id = 3i64;
    let service_track_id = "80654035";

    // 1. Create a track initially not favorited
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, is_favorite, favorite_at) VALUES ('Starman', 'GBAYE7200021', 0, NULL) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(service_track_id)
    .execute(&db)
    .await
    .unwrap();

    // 2. Perform atomic push favorite sync (add favorite)
    perform_push_favorite_sync(
        &db,
        account_id,
        service_id,
        "tidal",
        "track",
        service_track_id,
        true,
    )
    .await
    .expect("Push favorite sync add must succeed");

    // Check favorites table
    let fav_count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM favorites WHERE account_id = ? AND item_type = 'track' AND service_item_id = ?"
    )
    .bind(account_id).bind(service_track_id).fetch_one(&db).await.unwrap();
    assert_eq!(
        fav_count.0, 1,
        "Favorites row created in unified favorites table"
    );

    // Check canonical track flag
    let track_fav: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(track_fav.0, 1, "Canonical track is_favorite must be 1");
    assert!(track_fav.1.is_some(), "favorite_at timestamp must be set");

    // Check library_entries
    let entry: (i32,) = sqlx::query_as(
        "SELECT is_liked FROM library_entries WHERE account_id = ? AND track_id = ?",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(entry.0, 1, "library_entries.is_liked must be 1");

    // 3. Perform atomic push favorite sync (remove favorite)
    perform_push_favorite_sync(
        &db,
        account_id,
        service_id,
        "tidal",
        "track",
        service_track_id,
        false,
    )
    .await
    .expect("Push favorite sync remove must succeed");

    // Check favorites table deleted
    let fav_count_after: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM favorites WHERE account_id = ? AND item_type = 'track' AND service_item_id = ?"
    )
    .bind(account_id).bind(service_track_id).fetch_one(&db).await.unwrap();
    assert_eq!(fav_count_after.0, 0, "Favorites row removed");

    // Check library_entries is_liked = 0
    let entry_after: (i32,) = sqlx::query_as(
        "SELECT is_liked FROM library_entries WHERE account_id = ? AND track_id = ?",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(entry_after.0, 0, "library_entries.is_liked must be 0");

    // Check canonical track is_favorite = 0
    let track_fav_after: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        track_fav_after.0, 0,
        "Canonical track is_favorite must be reset to 0"
    );
    assert!(
        track_fav_after.1.is_none(),
        "favorite_at must be cleared to NULL"
    );
}

/// L-69: una pista fusionada en otra no sale en Favorites. L-68: «Local» es
/// sin ningún proveedor; una pista con fuente de Tidal y una fila local, o un
/// álbum o artista stub con id de Tidal, no salen bajo Local.
#[tokio::test]
async fn favorites_hide_merged_tracks_and_local_means_no_provider() {
    let db = create_test_db().await;
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (9, 'local', 0, 'lossless')")
        .execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, is_favorite, favorite_at) VALUES \
           (101, 'Kept', 1, '2026-12-01'), (102, 'Folded', 1, '2026-12-02'), \
           (103, 'Only local', 1, '2026-12-03'), (104, 'Tidal and local', 1, '2026-12-04'); \
         INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json) \
           VALUES (102, 101, 'isrc', '{}'); \
         INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES \
           (103, 9, 'file-103'), (104, 9, 'file-104'), (104, 3, 'td-104'); \
         INSERT INTO albums (id, title, tidal_id, is_favorite, is_stub) VALUES (201, 'Stub Tidal', 'td-alb', 1, 0); \
         INSERT INTO artists (id, name, tidal_id, is_favorite) VALUES (301, 'Stub Artist', 'td-art', 1);",
    )
    .execute(&db)
    .await
    .unwrap();

    let all = perform_get_favorites_tracks(&db, None, None, None)
        .await
        .unwrap();
    let ids: Vec<i64> = all.iter().map(|t| t.id).collect();
    assert!(ids.contains(&101));
    assert!(!ids.contains(&102), "la pista fusionada no sale: {ids:?}");

    let local = perform_get_favorites_tracks(&db, Some("local".into()), None, None)
        .await
        .unwrap();
    let local_ids: Vec<i64> = local.iter().map(|t| t.id).collect();
    assert!(local_ids.contains(&103));
    assert!(
        !local_ids.contains(&104),
        "con fuente de Tidal no es local: {local_ids:?}"
    );
    assert!(!local_ids.contains(&102));

    let local_albums = perform_get_favorites_albums(&db, Some("local".into()), None, None)
        .await
        .unwrap();
    assert!(
        local_albums.iter().all(|a| a.id != 201),
        "stub con tidal_id no es local"
    );
    let local_artists = perform_get_favorites_artists(&db, Some("local".into()), None, None)
        .await
        .unwrap();
    assert!(
        local_artists.iter().all(|a| a.id != 301),
        "artista con tidal_id no es local"
    );
}

/// L-67: cada fila trae los servicios donde de verdad es favorita, leídos de
/// la tabla `favorites` por el id del proveedor.
#[tokio::test]
async fn favorites_rows_carry_their_real_origins() {
    let db = create_test_db().await;
    sqlx::query(
        "INSERT INTO tracks (id, title, is_favorite) VALUES (111, 'Both', 1), (112, 'Heart only', 1); \
         INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES \
           (111, 2, 'qb-111'), (111, 3, 'td-111'), (112, 3, 'td-112'); \
         INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title) VALUES \
           (2, 2, 'track', 'qb-111', 'x'), (3, 3, 'track', 'td-111', 'x'), \
           (3, 3, 'album', 'td-alb-9', 'x'); \
         INSERT INTO albums (id, title, tidal_id, is_favorite, is_stub) VALUES (211, 'Album', 'td-alb-9', 1, 0);",
    )
    .execute(&db)
    .await
    .unwrap();

    let tracks = perform_get_favorites_tracks(&db, None, None, None)
        .await
        .unwrap();
    let both = tracks.iter().find(|t| t.id == 111).unwrap();
    assert_eq!(
        both.favorite_services,
        vec!["qobuz".to_string(), "tidal".to_string()]
    );
    let heart_only = tracks.iter().find(|t| t.id == 112).unwrap();
    assert!(
        heart_only.favorite_services.is_empty(),
        "sin fila en favorites no hay origen"
    );

    let albums = perform_get_favorites_albums(&db, None, None, None)
        .await
        .unwrap();
    let album = albums.iter().find(|a| a.id == 211).unwrap();
    assert_eq!(album.favorite_services, vec!["tidal".to_string()]);
}

/// C-43 / L-85: `perform_get_favorites_tracks` devuelve `explicit` y `duration_ms`.
#[tokio::test]
async fn favorites_tracks_expose_explicit_and_duration() {
    let db = create_test_db().await;
    sqlx::query(
        "INSERT INTO tracks (id, title, is_favorite, explicit, duration_ms) VALUES \
           (301, 'Explicit Fav', 1, 1, 215000), \
           (302, 'Clean Fav', 1, 0, 180500)",
    )
    .execute(&db)
    .await
    .unwrap();

    let tracks = perform_get_favorites_tracks(&db, None, None, None)
        .await
        .unwrap();
    let exp = tracks.iter().find(|t| t.id == 301).unwrap();
    assert!(exp.explicit);
    assert_eq!(exp.duration_ms, Some(215_000));
    let clean = tracks.iter().find(|t| t.id == 302).unwrap();
    assert!(!clean.explicit);
    assert_eq!(clean.duration_ms, Some(180_500));
}
