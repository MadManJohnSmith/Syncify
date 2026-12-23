//! Beta #42/#43: una importación deja un álbum vacío sin identidad cuando la
//! pista ya existía, y la limpieza de cierre quita solo lo que creó esa
//! importación con el criterio exacto.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::import_cache::ImportCache;
use syncify_tauri_lib::services::orphan_albums::{
    count_orphan_albums, db_now, discard_orphans_created_since,
};
use syncify_tauri_lib::services::spotify::SpotifyTrack;
use syncify_tauri_lib::services::SpotifyClient;

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

async fn tracks_in(pool: &SqlitePool, album_id: i64) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ?")
        .bind(album_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn importar_una_pista_existente_con_otro_titulo_de_album_deja_un_album_vacio() {
    let pool = fresh_pool().await;
    // Estado previo: la pista ya está en «Affection (Deluxe)» por ISRC.
    let artist: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name) VALUES ('Cigarettes After Sex') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let deluxe: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Affection (Deluxe)') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(deluxe)
        .bind(artist)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Affection', ?, 'USX9P1700001')",
    )
    .bind(deluxe)
    .execute(&pool)
    .await
    .unwrap();
    let before = db_now(&pool).await.unwrap();

    // La importación crea primero «Affection» (el título que trae Spotify)…
    let mut cache = ImportCache::new();
    let created = cache
        .get_or_create_album_with_compilation(
            &pool,
            &format!("{artist}:Affection"),
            "Affection",
            artist,
            Some("2017-01-01"),
            None,
            false,
        )
        .await
        .unwrap();
    assert_ne!(created, deluxe);

    // …y luego la pista se reconoce por ISRC y se queda en su álbum.
    let track: SpotifyTrack = serde_json::from_value(serde_json::json!({
        "id": "sp-affection",
        "name": "Affection",
        "duration_ms": 200000,
        "external_ids": { "isrc": "USX9P1700001" }
    }))
    .unwrap();
    let client = SpotifyClient::new("token".into(), None, 0);
    client
        .get_or_create_track(&pool, &track, Some("USX9P1700001"), Some(created))
        .await
        .unwrap();

    // Causa: el álbum recién creado queda sin pistas, sin UPC y sin ID.
    assert_eq!(tracks_in(&pool, created).await, 0);
    assert_eq!(tracks_in(&pool, deluxe).await, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 1);

    // Corrección: al cerrar la importación se quita solo lo que ella creó.
    let removed = discard_orphans_created_since(&pool, &before).await.unwrap();
    assert_eq!(removed, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 0);
    let deluxe_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE id = ?")
        .bind(deluxe)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(deluxe_left, 1);
}

#[tokio::test]
async fn el_criterio_respeta_upc_ids_favoritos_y_filas_anteriores_aunque_esten_marcadas_stub() {
    let pool = fresh_pool().await;
    // Fila vacía anterior a la importación: no se toca (espera la limpieza con copia).
    sqlx::query(
        "INSERT INTO albums (title, created_at) VALUES ('Old empty', '2026-12-11 02:56:38')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let since = db_now(&pool).await.unwrap();
    for sql in [
        "INSERT INTO albums (title, upc) VALUES ('With UPC', '0602557')",
        "INSERT INTO albums (title, qobuz_id) VALUES ('With Qobuz id', 'q1')",
        "INSERT INTO albums (title, is_favorite) VALUES ('Favorite', 1)",
        "INSERT INTO albums (title, is_stub, is_favorite) VALUES ('Favorite stub', 1, 1)",
        // Como las que marcó 0151: vacía y con is_stub = 1, sin identidad.
        "INSERT INTO albums (title, is_stub) VALUES ('New empty marked stub', 1)",
        "INSERT INTO albums (title) VALUES ('New empty')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    // «Old empty», «New empty» y «New empty marked stub» cumplen el criterio;
    // la limpieza de cierre solo quita las dos creadas desde `since`.
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 3);
    assert_eq!(
        discard_orphans_created_since(&pool, &since).await.unwrap(),
        2
    );
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM albums ORDER BY title")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!titles.contains(&"New empty".to_string()));
    assert!(!titles.contains(&"New empty marked stub".to_string()));
    for kept in [
        "Old empty",
        "With UPC",
        "With Qobuz id",
        "Favorite",
        "Favorite stub",
    ] {
        assert!(
            titles.contains(&kept.to_string()),
            "{kept} debe quedarse: {titles:?}"
        );
    }
}

// ==========================================================================
// Limpieza única del arranque (sí del usuario, 22 dic): copia primero
// ==========================================================================

use syncify_tauri_lib::services::orphan_albums::{
    default_backup_path, run_startup_cleanup, StartupCleanupOutcome, ONE_TIME_CLEANUP_KEY,
    ONE_TIME_CLEANUP_MAX,
};

async fn file_pool(dir: &tempfile::TempDir) -> SqlitePool {
    let path = dir.path().join("syncify.db");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

async fn seed_cleanup_cases(pool: &SqlitePool) {
    let artist: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES ('A') RETURNING id")
        .fetch_one(pool)
        .await
        .unwrap();
    let with_tracks: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Has tracks') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO tracks (title, album_id) VALUES ('T', ?)")
        .bind(with_tracks)
        .execute(pool)
        .await
        .unwrap();
    for sql in [
        "INSERT INTO albums (title, is_stub) VALUES ('Empty stub 1', 1)",
        "INSERT INTO albums (title, is_stub) VALUES ('Empty stub 2', 1)",
        "INSERT INTO albums (title, upc) VALUES ('Empty with UPC', '0602')",
        "INSERT INTO albums (title, spotify_id) VALUES ('Empty with Spotify id', 's1')",
        "INSERT INTO albums (title, musicbrainz_id) VALUES ('Empty with MBID', 'mb1')",
        "INSERT INTO albums (title, is_favorite, is_stub) VALUES ('Favorite stub', 1, 1)",
    ] {
        sqlx::query(sql).execute(pool).await.unwrap();
    }
    // Un álbum vacío con pertenencia de colección se queda.
    let in_collection: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('In collection') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let track: i64 = sqlx::query_scalar("SELECT id FROM tracks LIMIT 1")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO accounts (id, service_id, display_name) VALUES (1, 1, 'A1')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id) \
         VALUES (1, ?, 'album', ?)",
    )
    .bind(track)
    .bind(in_collection)
    .execute(pool)
    .await
    .unwrap();
    let _ = artist;
}

async fn titles(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT title FROM albums ORDER BY title")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn la_limpieza_unica_copia_la_base_y_borra_solo_lo_que_cumple() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(&dir).await;
    seed_cleanup_cases(&pool).await;
    let albums_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .unwrap();

    let backup = default_backup_path(&pool)
        .await
        .expect("file db has a backup path");
    let outcome = run_startup_cleanup(&pool, Some(backup.clone()))
        .await
        .unwrap();
    assert_eq!(
        outcome,
        StartupCleanupOutcome::Removed {
            count: 2,
            backup: backup.to_string_lossy().to_string()
        }
    );

    let left = titles(&pool).await;
    assert!(!left.contains(&"Empty stub 1".to_string()));
    assert!(!left.contains(&"Empty stub 2".to_string()));
    for kept in [
        "Has tracks",
        "Empty with UPC",
        "Empty with Spotify id",
        "Empty with MBID",
        "Favorite stub",
        "In collection",
    ] {
        assert!(
            left.contains(&kept.to_string()),
            "{kept} debe quedarse: {left:?}"
        );
    }

    // La copia tiene todos los álbumes de antes del borrado.
    let copy = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite://{}?mode=ro", backup.display()))
        .await
        .unwrap();
    let in_copy: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert_eq!(in_copy, albums_before);

    // Corre una sola vez: la siguiente solo barre lo creado desde entonces.
    let marker: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(ONE_TIME_CLEANUP_KEY)
        .fetch_optional(&pool)
        .await
        .unwrap();
    assert!(marker.unwrap().contains("removed=2"));
    let again = run_startup_cleanup(&pool, Some(backup)).await.unwrap();
    assert_eq!(again, StartupCleanupOutcome::Swept { count: 0 });
}

#[tokio::test]
async fn sin_copia_posible_no_borra_nada() {
    let pool = fresh_pool().await;
    seed_cleanup_cases(&pool).await;
    let before = titles(&pool).await;
    let outcome = run_startup_cleanup(&pool, None).await.unwrap();
    assert_eq!(outcome, StartupCleanupOutcome::SkippedNoBackup { count: 2 });
    assert_eq!(titles(&pool).await, before);
}

#[tokio::test]
async fn si_la_copia_falla_no_borra_nada() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(&dir).await;
    seed_cleanup_cases(&pool).await;
    let before = titles(&pool).await;
    let bad_target = dir.path().join("no-such-dir").join("copy.db.bak");
    assert!(run_startup_cleanup(&pool, Some(bad_target)).await.is_err());
    assert_eq!(titles(&pool).await, before);
}

#[tokio::test]
async fn con_muchos_mas_de_lo_revisado_no_borra_y_lo_avisa() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(&dir).await;
    sqlx::query(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {}) \
         INSERT INTO albums (title, is_stub) SELECT 'Empty ' || i, 1 FROM n",
        ONE_TIME_CLEANUP_MAX + 1
    ))
    .execute(&pool)
    .await
    .unwrap();
    let backup = default_backup_path(&pool).await;
    let outcome = run_startup_cleanup(&pool, backup).await.unwrap();
    assert_eq!(
        outcome,
        StartupCleanupOutcome::SkippedTooMany {
            count: ONE_TIME_CLEANUP_MAX + 1
        }
    );
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, ONE_TIME_CLEANUP_MAX + 1);
}

#[tokio::test]
async fn el_barrido_se_detiene_ante_un_numero_anormal() {
    use syncify_tauri_lib::services::orphan_albums::SWEEP_MAX;
    let pool = fresh_pool().await;
    let since = db_now(&pool).await.unwrap();
    sqlx::query(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {}) \
         INSERT INTO albums (title) SELECT 'New empty ' || i FROM n",
        SWEEP_MAX + 1
    ))
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        discard_orphans_created_since(&pool, &since).await.unwrap(),
        0
    );
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, SWEEP_MAX + 1);
}

// ==========================================================================
// Corrección de la causa: la importación no crea el álbum de una pista que
// ya existe con álbum (reglas #44: se queda en el disco original)
// ==========================================================================

use syncify_tauri_lib::services::spotify::SpotifySavedTrack;

async fn album_count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn importar_una_pista_repetida_no_deja_un_album_vacio() {
    let pool = fresh_pool().await;
    sqlx::query("INSERT INTO accounts (id, service_id, email, is_active) VALUES (1, 1, 'a@x', 1)")
        .execute(&pool)
        .await
        .unwrap();
    // La pista ya está en el disco original por ISRC.
    let original: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Life For Rent') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('White Flag', ?, 'GBARL0300512')",
    )
    .bind(original)
    .execute(&pool)
    .await
    .unwrap();
    let albums_before = album_count(&pool).await;

    // Se importa la misma grabación desde el sencillo, y una pista nueva.
    let items: Vec<SpotifySavedTrack> = serde_json::from_value(serde_json::json!([
        {
            "added_at": "2026-12-11T02:56:38Z",
            "track": {
                "id": "sp-white-flag-single",
                "name": "White Flag",
                "duration_ms": 241000,
                "external_ids": { "isrc": "GBARL0300512" },
                "artists": [{ "id": "dido", "name": "Dido" }],
                "album": { "id": "sp-single", "name": "White Flag", "album_type": "single", "release_date": "2003-08-28" }
            }
        },
        {
            "added_at": "2026-12-11T02:56:39Z",
            "track": {
                "id": "sp-new",
                "name": "Thank You",
                "duration_ms": 218000,
                "external_ids": { "isrc": "GBARL9800123" },
                "artists": [{ "id": "dido", "name": "Dido" }],
                "album": { "id": "sp-no-angel", "name": "No Angel", "album_type": "album", "release_date": "1999-06-01" }
            }
        }
    ]))
    .unwrap();
    let client = SpotifyClient::new("token".into(), None, 0);
    client
        .process_spotify_import_batch(&pool, 1, &items)
        .await
        .unwrap();

    // La pista se queda en el disco original; el sencillo que llegó se le liga
    // (se conserva lo que el usuario guardó) y no queda vacío.
    assert_eq!(album_count(&pool).await, albums_before + 2);
    let single_links: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_album_links l JOIN albums a ON a.id = l.album_id \
         WHERE a.title = 'White Flag'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(single_links, 1);
    assert_eq!(tracks_in(&pool, original).await, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 0);
    let new_album_tracks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tracks t JOIN albums a ON a.id = t.album_id WHERE a.title = 'No Angel'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(new_album_tracks, 1);
}

fn saved(
    track_id: &str,
    isrc: &str,
    album_id: &str,
    album: &str,
    album_type: &str,
) -> SpotifySavedTrack {
    serde_json::from_value(serde_json::json!({
        "added_at": "2026-12-11T02:56:38Z",
        "track": {
            "id": track_id,
            "name": "White Flag",
            "duration_ms": 241000,
            "external_ids": { "isrc": isrc },
            "artists": [{ "id": "dido", "name": "Dido" }],
            "album": { "id": album_id, "name": album, "album_type": album_type, "release_date": "2003-08-28",
                       "artists": [{ "id": "dido", "name": "Dido" }] }
        }
    }))
    .unwrap()
}

async fn album_of(pool: &SqlitePool, isrc: &str) -> String {
    sqlx::query_scalar(
        "SELECT a.title FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.isrc = ?",
    )
    .bind(isrc)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn spotify_pool() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query("INSERT INTO accounts (id, service_id, email, is_active) VALUES (1, 1, 'a@x', 1)")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn reglas_44_primero_el_disco_y_despues_el_sencillo() {
    let pool = spotify_pool().await;
    let client = SpotifyClient::new("token".into(), None, 0);
    let album = saved("sp-1", "GBARL0300512", "sp-lfr", "Life For Rent", "album");
    let single = saved("sp-2", "GBARL0300512", "sp-wf", "White Flag", "single");
    client
        .process_spotify_import_batch(&pool, 1, &[album])
        .await
        .unwrap();
    client
        .process_spotify_import_batch(&pool, 1, &[single])
        .await
        .unwrap();

    // El sencillo no le quita el disco original; se le liga y no queda vacío.
    assert_eq!(album_of(&pool, "GBARL0300512").await, "Life For Rent");
    let linked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_album_links l JOIN albums a ON a.id = l.album_id \
         WHERE a.title = 'White Flag'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 0);
}

#[tokio::test]
async fn reglas_44_primero_el_sencillo_y_despues_el_disco() {
    let pool = spotify_pool().await;
    let client = SpotifyClient::new("token".into(), None, 0);
    let single = saved("sp-2", "GBARL0300512", "sp-wf", "White Flag", "single");
    let album = saved("sp-1", "GBARL0300512", "sp-lfr", "Life For Rent", "album");
    client
        .process_spotify_import_batch(&pool, 1, &[single])
        .await
        .unwrap();
    assert_eq!(album_of(&pool, "GBARL0300512").await, "White Flag");
    client
        .process_spotify_import_batch(&pool, 1, &[album])
        .await
        .unwrap();

    // La pista pasa al disco original; el sencillo se queda ligado a ella, sin
    // quedar vacío, porque el usuario guardó los dos.
    assert_eq!(album_of(&pool, "GBARL0300512").await, "Life For Rent");
    let linked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_album_links l JOIN albums a ON a.id = l.album_id \
         WHERE a.title = 'White Flag'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 0);
}
