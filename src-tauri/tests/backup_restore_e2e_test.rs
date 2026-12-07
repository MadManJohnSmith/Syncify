//! E2E Test Suite for Sprint S101: Backup & Restore de Biblioteca
//!
//! Validates manifest serialization, SHA-256 checksum hashing, cross-machine import,
//! and transactional safety using production commands.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_tauri_lib::{
    commands::backup::{export_library_with_bases, import_library_with_bases},
    worker::DownloadWorkerState,
    AppState, EnrichmentWorkerState,
};
use tauri::Manager;

async fn create_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations through current must apply cleanly");

    // Seed services & default account
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) VALUES (1, 1, 'Test Account', 1)")
        .execute(&pool).await.unwrap();

    pool
}

fn create_test_app(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    let state = AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    };
    app.manage(state);
    app
}

struct TestBackupPath {
    _temp_dir: tempfile::TempDir,
    path: String,
    allowed_bases: Vec<std::path::PathBuf>,
}

fn get_test_backup_path(prefix: &str) -> TestBackupPath {
    let temp_dir = tempfile::tempdir().expect("create isolated backup directory");
    let base = temp_dir
        .path()
        .canonicalize()
        .expect("canonicalize isolated backup directory");
    let path = base
        .join(format!("{}_{}.json", prefix, uuid::Uuid::new_v4()))
        .to_string_lossy()
        .to_string();
    TestBackupPath {
        _temp_dir: temp_dir,
        path,
        allowed_bases: vec![base],
    }
}

#[tokio::test]
async fn test_backup_restore_on_clean_db_recreates_library_state() {
    let source_db = create_test_db().await;

    let art_id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name, favorite_at) VALUES ('Queen', '2026-08-15T10:00:00Z') RETURNING id"
    ).fetch_one(&source_db).await.unwrap();

    let alb_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc, release_date, favorite_at) VALUES ('A Night at the Opera', '0123456789', '1975-11-21', '2026-08-15T10:05:00Z') RETURNING id"
    ).fetch_one(&source_db).await.unwrap();
    let _ = sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(alb_id)
        .bind(art_id)
        .execute(&source_db)
        .await
        .unwrap();

    let trk_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc, duration_ms, track_number, disc_number, favorite_at) VALUES ('Bohemian Rhapsody', ?, 'GBUM71029604', 354000, 11, 1, '2026-08-15T10:10:00Z') RETURNING id"
    ).bind(alb_id).fetch_one(&source_db).await.unwrap();
    let _ = sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
    )
    .bind(trk_id)
    .bind(art_id)
    .execute(&source_db)
    .await
    .unwrap();

    let source_app = create_test_app(source_db);
    let backup = get_test_backup_path("test_backup_restore");
    let export_res = export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .unwrap();

    // Create fresh target DB and app
    let target_db = create_test_db().await;
    let track_count_before: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(track_count_before.0, 0);

    let target_app = create_test_app(target_db.clone());
    let import_res = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .expect("import_library must succeed");

    assert_eq!(import_res.tracks_imported, 1);
    assert_eq!(import_res.albums_imported, 1);
    assert_eq!(import_res.artists_imported, 1);
    assert_eq!(import_res.favorites_restored, 3); // artist, album, track

    // Verify recreated state in target DB
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks WHERE isrc = 'GBUM71029604'")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(count.0, 1);

    let fav: (Option<String>,) =
        sqlx::query_as("SELECT favorite_at FROM tracks WHERE isrc = 'GBUM71029604'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(fav.0, Some("2026-08-15T10:10:00Z".to_string()));

    let _ = std::fs::remove_file(&export_res.file_path);
}

#[tokio::test]
async fn test_backup_restore_corrupted_checksum_fails_safely() {
    let source_db = create_test_db().await;
    let aid: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('The Rolling Stones') RETURNING id")
            .fetch_one(&source_db)
            .await
            .unwrap();
    let tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('Original Song', 'GBTEST0001') RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(tid)
        .bind(aid)
        .execute(&source_db)
        .await
        .unwrap();

    let source_app = create_test_app(source_db);
    let backup = get_test_backup_path("test_backup_corrupt");
    let export_res = export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .unwrap();

    // Tamper with exported file content without updating checksum
    let raw = std::fs::read_to_string(&export_res.file_path).unwrap();
    let tampered = raw.replace("Original Song", "Malicious Injected Song");
    std::fs::write(&export_res.file_path, tampered).unwrap();

    let target_db = create_test_db().await;
    let target_app = create_test_app(target_db.clone());

    // Production import_library must detect checksum tampering and reject
    let import_result = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await;
    assert!(
        import_result.is_err(),
        "Tampered backup file must be rejected by checksum validation"
    );
    let err_msg = import_result.err().unwrap();
    assert!(
        err_msg.contains("checksum mismatch"),
        "Error must report checksum mismatch"
    );

    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(
        count.0, 0,
        "No tracks should be imported from a tampered manifest"
    );

    let _ = std::fs::remove_file(&export_res.file_path);
}

#[tokio::test]
async fn test_backup_restore_playlist_with_tracks() {
    let source_db = create_test_db().await;

    let aid: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('The Beatles') RETURNING id")
            .fetch_one(&source_db)
            .await
            .unwrap();
    let tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('Song A', 'ISRC001') RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(tid)
        .bind(aid)
        .execute(&source_db)
        .await
        .unwrap();

    let pid: i64 = sqlx::query_scalar("INSERT INTO playlists (account_id, name, description) VALUES (1, 'Rock Classics', 'Best hits') RETURNING id")
        .fetch_one(&source_db).await.unwrap();

    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0)")
        .bind(pid)
        .bind(tid)
        .execute(&source_db)
        .await
        .unwrap();

    let source_app = create_test_app(source_db);
    let backup = get_test_backup_path("test_backup_playlist");
    let export_res = export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .unwrap();
    assert_eq!(export_res.playlists_count, 1);

    let target_db = create_test_db().await;
    let target_app = create_test_app(target_db.clone());

    let import_res = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .unwrap();
    assert_eq!(import_res.playlists_imported, 1);
    assert_eq!(import_res.tracks_imported, 1);

    let pt_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playlist_tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(pt_count.0, 1, "Playlist track link must be restored");

    let _ = std::fs::remove_file(&export_res.file_path);
}
