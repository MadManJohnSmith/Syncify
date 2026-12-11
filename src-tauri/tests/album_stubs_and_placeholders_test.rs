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

use syncify_tauri_lib::commands::upsert_canonical_favorite_album;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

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

// ==========================================================================
// #742: el álbum guardado no tiene pistas propias porque la misma grabación ya
// vivía bajo otra fila del lanzamiento (otro servicio).
// ==========================================================================

async fn release(
    pool: &sqlx::Pool<sqlx::Sqlite>,
    title: &str,
    artist_id: i64,
    upc: Option<&str>,
    declared: i64,
) -> i64 {
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc, total_tracks) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(upc)
    .bind(declared)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();
    album_id
}

async fn artist(pool: &sqlx::Pool<sqlx::Sqlite>, name: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn track_on(
    pool: &sqlx::Pool<sqlx::Sqlite>,
    album_id: i64,
    artist_id: i64,
    title: &str,
    number: i64,
) -> i64 {
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, track_number, duration_ms) \
         VALUES (?, ?, ?, 200000) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(number)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();
    track_id
}

async fn listed(pool: &sqlx::Pool<sqlx::Sqlite>, album_id: i64) -> Vec<String> {
    let detail = syncify_tauri_lib::commands::fetch_album(pool, album_id)
        .await
        .expect("fetch_album");
    assert_eq!(detail.track_count, detail.tracks.len() as i64);
    assert_eq!(
        detail.total_duration_ms,
        200000 * detail.tracks.len() as i64
    );
    detail.tracks.into_iter().map(|t| t.title).collect()
}

#[tokio::test]
async fn album_sin_pistas_propias_lista_las_del_mismo_upc() {
    let pool = create_test_db().await;
    let a = artist(&pool, "Artist A").await;
    // El UPC llega con distinto relleno de ceros según el proveedor.
    let saved = release(&pool, "Record", a, Some("0075679621146"), 2).await;
    let other = release(&pool, "Record (Remastered)", a, Some("075679621146"), 2).await;
    track_on(&pool, other, a, "Two", 2).await;
    track_on(&pool, other, a, "One", 1).await;

    assert_eq!(listed(&pool, saved).await, ["One", "Two"]);
}

#[tokio::test]
async fn album_sin_upc_comun_usa_titulo_y_artista_nunca_un_homonimo() {
    let pool = create_test_db().await;
    let a = artist(&pool, "Artist A").await;
    let b = artist(&pool, "Artist B").await;
    let homonym = release(&pool, "The Best Of", b, Some("111"), 2).await;
    track_on(&pool, homonym, b, "Not Mine", 1).await;
    let saved = release(&pool, "The Best Of", a, Some("222"), 2).await;
    assert!(listed(&pool, saved).await.is_empty(), "otro artista");

    // Dos ediciones del mismo artista: gana la que cuadra con lo declarado.
    let deluxe = release(&pool, "the best of", a, Some("333"), 3).await;
    for (n, title) in [(1, "D1"), (2, "D2"), (3, "D3")] {
        track_on(&pool, deluxe, a, title, n).await;
    }
    let standard = release(&pool, "The Best Of", a, Some("444"), 2).await;
    track_on(&pool, standard, a, "S1", 1).await;
    track_on(&pool, standard, a, "S2", 2).await;

    assert_eq!(listed(&pool, saved).await, ["S1", "S2"]);
}

#[tokio::test]
async fn single_deduplicado_dentro_de_un_album_se_encuentra_por_titulo_y_artista() {
    let pool = create_test_db().await;
    let a = artist(&pool, "Artist A").await;
    let full = release(&pool, "Long Play", a, Some("111"), 2).await;
    track_on(&pool, full, a, "Hit", 1).await;
    track_on(&pool, full, a, "Filler", 2).await;
    let single = release(&pool, "Hit", a, Some("222"), 1).await;

    assert_eq!(listed(&pool, single).await, ["Hit"]);
}

#[tokio::test]
async fn album_parcial_se_completa_con_las_pistas_del_mismo_upc() {
    let pool = create_test_db().await;
    let a = artist(&pool, "Artist A").await;
    let saved = release(&pool, "Record", a, Some("555"), 3).await;
    track_on(&pool, saved, a, "Own Two", 2).await;
    let other = release(&pool, "Record", a, Some("555"), 3).await;
    track_on(&pool, other, a, "One", 1).await;
    track_on(&pool, other, a, "Three", 3).await;

    assert_eq!(listed(&pool, saved).await, ["One", "Own Two", "Three"]);
}
