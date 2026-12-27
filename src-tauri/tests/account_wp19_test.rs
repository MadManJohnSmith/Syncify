//! QA WP-19 (Cuentas) y L-66.
//!
//! - L-66: borrar, quitar o resetear una cuenta apaga los favoritos que solo
//!   venían de ella; respeta a las demás cuentas y la decisión local.
//! - S-38: no se borra ni resetea una cuenta mientras la sync la escribe.
//! - S-34: las colecciones del perfil de la cuenta llegan a las preferencias.
//! - S-33: las carpetas de la biblioteca local se guardan.

use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::accounts::{
    perform_delete_account, perform_delete_account_cancelling, perform_remove_account,
    perform_reset_account_sync_data,
};
use syncify_tauri_lib::commands::{
    perform_add_library_root, perform_list_library_roots, perform_remove_library_root,
};
use syncify_tauri_lib::db::{test_migrated_memory_pool, SyncWriterLock};
use syncify_tauri_lib::sync::profile::{
    apply_account_collections, save_account_profile, SyncCollections, SyncProfileUpdate,
};

async fn service_id(pool: &Pool<Sqlite>, service: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado por las migraciones")
}

async fn account(pool: &Pool<Sqlite>, service: &str, email: &str, active: i64) -> i64 {
    let service_id = service_id(pool, service).await;
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, email, is_active) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(service_id)
    .bind(email)
    .bind(active)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

struct Favorites {
    track: i64,
    album: i64,
    artist: i64,
}

/// Pista, álbum y artista favoritos con ids de Qobuz `t1`, `al1` y `ar1`.
async fn favorite_entities(pool: &Pool<Sqlite>) -> Favorites {
    let track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, is_favorite, favorite_at) \
         VALUES ('Song', 1, '2026-01-01') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, 't1')",
    )
    .bind(track)
    .bind(service_id(pool, "qobuz").await)
    .execute(pool)
    .await
    .unwrap();
    let album: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, qobuz_id, is_favorite) VALUES ('Album', 'al1', 1) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let artist: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name, qobuz_id, is_favorite) VALUES ('Band', 'ar1', 1) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    Favorites {
        track,
        album,
        artist,
    }
}

async fn declare(pool: &Pool<Sqlite>, account_id: i64) {
    let service_id = service_id(pool, "qobuz").await;
    for (item_type, item_id) in [("track", "t1"), ("album", "al1"), ("artist", "ar1")] {
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title) \
             VALUES (?, ?, ?, ?, 'x')",
        )
        .bind(account_id)
        .bind(service_id)
        .bind(item_type)
        .bind(item_id)
        .execute(pool)
        .await
        .unwrap();
    }
}

async fn flags(pool: &Pool<Sqlite>, favorites: &Favorites) -> [bool; 3] {
    let mut out = [false; 3];
    for (slot, (table, id)) in out.iter_mut().zip([
        ("tracks", favorites.track),
        ("albums", favorites.album),
        ("artists", favorites.artist),
    ]) {
        *slot = sqlx::query_scalar(&format!("SELECT is_favorite FROM {table} WHERE id = ?"))
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    }
    out
}

#[tokio::test]
async fn deleting_the_only_account_releases_its_favorites() {
    let pool = test_migrated_memory_pool().await;
    let only = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let entities = favorite_entities(&pool).await;
    declare(&pool, only).await;
    // Sin procedencia: no lo puso esta cuenta, no se toca.
    let orphan: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, is_favorite) VALUES ('Manual', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    perform_delete_account(&pool, only, false).await.unwrap();

    assert_eq!(flags(&pool, &entities).await, [false, false, false]);
    let kept: bool = sqlx::query_scalar("SELECT is_favorite FROM tracks WHERE id = ?")
        .bind(orphan)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(kept);
}

#[tokio::test]
async fn another_account_keeps_the_favorite_even_when_it_is_not_the_active_one() {
    let pool = test_migrated_memory_pool().await;
    let leaving = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let staying = account(&pool, "qobuz", "b@example.invalid", 0).await;
    let entities = favorite_entities(&pool).await;
    declare(&pool, leaving).await;
    declare(&pool, staying).await;

    perform_delete_account(&pool, leaving, false).await.unwrap();
    assert_eq!(flags(&pool, &entities).await, [true, true, true]);

    perform_remove_account(&pool, staying).await.unwrap();
    assert_eq!(flags(&pool, &entities).await, [false, false, false]);
}

#[tokio::test]
async fn another_services_account_keeps_the_favorite() {
    let pool = test_migrated_memory_pool().await;
    let leaving = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let staying = account(&pool, "tidal", "b@example.invalid", 1).await;
    let tidal = service_id(&pool, "tidal").await;
    let entities = favorite_entities(&pool).await;
    declare(&pool, leaving).await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, 'tt')",
    )
    .bind(entities.track)
    .bind(tidal)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE albums SET tidal_id = 'tal' WHERE id = ?")
        .bind(entities.album)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE artists SET tidal_id = 'tar' WHERE id = ?")
        .bind(entities.artist)
        .execute(&pool)
        .await
        .unwrap();
    for (item_type, item_id) in [("track", "tt"), ("album", "tal"), ("artist", "tar")] {
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title) \
             VALUES (?, ?, ?, ?, 'x')",
        )
        .bind(staying)
        .bind(tidal)
        .bind(item_type)
        .bind(item_id)
        .execute(&pool)
        .await
        .unwrap();
    }

    perform_delete_account(&pool, leaving, false).await.unwrap();

    assert_eq!(flags(&pool, &entities).await, [true, true, true]);
}

#[tokio::test]
async fn a_local_favorite_survives_the_account() {
    let pool = test_migrated_memory_pool().await;
    let only = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let entities = favorite_entities(&pool).await;
    declare(&pool, only).await;
    sqlx::query(
        "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) \
         VALUES ('track', ?, 1, 1), ('album', ?, 1, 0)",
    )
    .bind(entities.track)
    .bind(entities.album)
    .execute(&pool)
    .await
    .unwrap();

    perform_delete_account(&pool, only, false).await.unwrap();

    assert_eq!(flags(&pool, &entities).await, [true, true, false]);
}

#[tokio::test]
async fn resetting_an_account_releases_memberships_and_likes() {
    let pool = test_migrated_memory_pool().await;
    let only = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let entities = favorite_entities(&pool).await;
    sqlx::query("INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (?, ?, 1)")
        .bind(only)
        .bind(entities.track)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id) \
         VALUES (?, ?, 'artist', ?)",
    )
    .bind(only)
    .bind(entities.track)
    .bind(entities.artist)
    .execute(&pool)
    .await
    .unwrap();

    perform_reset_account_sync_data(&pool, only).await.unwrap();

    // El álbum no tiene procedencia de la cuenta: se queda.
    assert_eq!(flags(&pool, &entities).await, [false, true, false]);
}

/// Las pertenencias de una cuenta reseteada no pueden sostener un favorito
/// cuando después se borra la otra cuenta que lo declaraba.
#[tokio::test]
async fn a_reset_account_leaves_no_memberships_to_keep_a_favorite_alive() {
    let pool = test_migrated_memory_pool().await;
    let reset = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let other = account(&pool, "qobuz", "b@example.invalid", 0).await;
    let entities = favorite_entities(&pool).await;
    declare(&pool, other).await;
    for kind in ["favorite", "artist"] {
        sqlx::query(
            "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(reset)
        .bind(entities.track)
        .bind(kind)
        .bind((kind == "artist").then_some(entities.artist))
        .execute(&pool)
        .await
        .unwrap();
    }

    perform_reset_account_sync_data(&pool, reset).await.unwrap();
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_memberships WHERE account_id = ?")
            .bind(reset)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
    perform_delete_account(&pool, other, false).await.unwrap();

    assert_eq!(flags(&pool, &entities).await, [false, false, false]);
}

#[tokio::test]
async fn an_account_being_synced_is_not_deleted_nor_reset() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lock.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&path)
        .await
        .unwrap();
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    let busy = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let guard = SyncWriterLock::acquire(&pool, "qobuz", busy).await.unwrap();

    let cancellations = syncify_tauri_lib::download::CancellationRegistry::new();
    let job: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Queued') RETURNING id")
        .fetch_one(&pool)
        .await
        .unwrap();
    let job: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, resolved_account_id) \
         VALUES (?, 'downloading', ?) RETURNING id",
    )
    .bind(job)
    .bind(busy)
    .fetch_one(&pool)
    .await
    .unwrap();
    let token = cancellations.register(job);

    assert!(
        perform_delete_account_cancelling(&pool, busy, false, Some(&cancellations))
            .await
            .is_err()
    );
    assert!(!token.is_cancelled(), "a refused delete cancels nothing");
    assert!(perform_delete_account(&pool, busy, false).await.is_err());
    assert!(perform_reset_account_sync_data(&pool, busy).await.is_err());
    assert!(perform_remove_account(&pool, busy).await.is_err());
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?")
        .bind(busy)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    drop(guard);
    perform_delete_account_cancelling(&pool, busy, false, Some(&cancellations))
        .await
        .unwrap();
    assert!(token.is_cancelled());
}

#[tokio::test]
async fn account_collections_override_the_service_preferences() {
    let pool = test_migrated_memory_pool().await;
    let account_id = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let base = syncify_tauri_lib::commands::perform_get_service_import_preferences(&pool, "qobuz")
        .await
        .unwrap();

    let mut untouched = base.clone();
    apply_account_collections(&pool, account_id, &mut untouched)
        .await
        .unwrap();
    assert_eq!(untouched.playlists, base.playlists);

    save_account_profile(
        &pool,
        account_id,
        &SyncProfileUpdate {
            enabled: true,
            mode: None,
            interval_hours: None,
            collections: Some(SyncCollections {
                favorites: true,
                playlists: false,
                albums: false,
                artists: true,
            }),
        },
    )
    .await
    .unwrap();
    let mut effective = base.clone();
    apply_account_collections(&pool, account_id, &mut effective)
        .await
        .unwrap();
    assert_eq!(
        [
            effective.favorite_tracks,
            effective.playlists,
            effective.favorite_albums,
            effective.favorite_artists
        ],
        [true, false, false, true]
    );
}

#[tokio::test]
async fn saving_other_fields_keeps_collections_and_reset_returns_to_preferences() {
    let pool = test_migrated_memory_pool().await;
    let account_id = account(&pool, "qobuz", "a@example.invalid", 1).await;
    let update = |enabled, collections| SyncProfileUpdate {
        enabled,
        mode: None,
        interval_hours: None,
        collections,
    };
    let playlists_off = SyncCollections {
        playlists: false,
        ..SyncCollections::all()
    };
    let set_playlists = |value: bool| {
        sqlx::query(
            "UPDATE service_sync_settings SET sync_playlists = ? WHERE LOWER(service_name) = 'qobuz'",
        )
        .bind(value)
        .execute(&pool)
    };

    // Pausar sin tocar colecciones: las preferencias posteriores siguen mandando.
    set_playlists(true).await.unwrap();
    save_account_profile(&pool, account_id, &update(false, None))
        .await
        .unwrap();
    assert_eq!(set_playlists(false).await.unwrap().rows_affected(), 1);
    let profile = save_account_profile(&pool, account_id, &update(true, None))
        .await
        .unwrap();
    assert!(!profile.collections.playlists);

    // Override explícito: sobrevive a otro guardado aunque coincida con el default.
    set_playlists(true).await.unwrap();
    save_account_profile(&pool, account_id, &update(true, Some(playlists_off)))
        .await
        .unwrap();
    set_playlists(false).await.unwrap();
    save_account_profile(&pool, account_id, &update(false, Some(playlists_off)))
        .await
        .unwrap();
    set_playlists(true).await.unwrap();
    let profile = syncify_tauri_lib::sync::profile::load_sync_profile(&pool, account_id)
        .await
        .unwrap();
    assert!(!profile.collections.playlists);

    // Reset: vuelven las preferencias del servicio.
    let profile = save_account_profile(&pool, account_id, &update(true, None))
        .await
        .unwrap();
    assert!(profile.collections.playlists);
}

#[tokio::test]
async fn library_folders_are_stored_counted_and_removed() {
    let pool = test_migrated_memory_pool().await;
    let qobuz = service_id(&pool, "qobuz").await;
    for (index, path) in ["/music/a/one.flac", "/music/a/two.flac", "/music/ab/x.flac"]
        .iter()
        .enumerate()
    {
        let track: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("t{index}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path) VALUES (?, ?, ?)",
        )
        .bind(track)
        .bind(qobuz)
        .bind(path)
        .execute(&pool)
        .await
        .unwrap();
    }

    perform_add_library_root(&pool, "/music/a/").await.unwrap();
    let roots = perform_list_library_roots(&pool, Some("/downloads"))
        .await
        .unwrap();
    let seen: Vec<(&str, i64, bool)> = roots
        .iter()
        .map(|r| (r.path.as_str(), r.tracks, r.last_scan.is_some()))
        .collect();
    assert_eq!(seen, [("/downloads", 0, false), ("/music/a", 2, true)]);

    perform_remove_library_root(&pool, "/downloads")
        .await
        .unwrap();
    perform_remove_library_root(&pool, "/music/a")
        .await
        .unwrap();
    assert!(perform_list_library_roots(&pool, Some("/downloads"))
        .await
        .unwrap()
        .is_empty());
}
