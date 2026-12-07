//! Security Test Suite for [TASK-90] / [SEC-006]
//! Restricción de Rutas y Confinamiento de Archivos en import_lyrics_file, write_m3u_to_disk y export_library
//!
//! Validates:
//! 1. `import_lyrics_file`: rejection of path traversal (`..`) and unauthorized locations.
//! 2. `write_m3u_to_disk`: rejection of path traversal (`..`), unauthorized locations, and valid `.m3u`/`.m3u8` writes.
//! 3. `export_library`: rejection of path traversal (`..`) and unauthorized destinations.

mod common;

use common::{render_ipc_string, resolve_sandbox_test_base};
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use syncify_tauri_lib::commands::{
    export_library, get_allowed_backup_export_directories, get_allowed_lyrics_read_directories,
    get_allowed_m3u_directories, import_lyrics_file, write_m3u_to_disk,
};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use syncify_tauri_lib::EnrichmentWorkerState;
use tauri::Manager;

/// Resolves a writable sandbox-compliant directory for test artifacts.
/// Each test receives its own isolated directory to avoid parallel test race conditions.
///
/// The base is derived from the production allowed-directory resolvers rather
/// than from `dirs::document_dir()`, which only reads
/// `$XDG_CONFIG_HOME/user-dirs.dirs` on Linux and returns `None` without it:
/// on the `ubuntu-latest` CI runner this helper used to panic in `expect`
/// before any confinement assertion ran.
fn resolve_writable_test_dir(test_name: &str) -> PathBuf {
    let base = resolve_sandbox_test_base(
        &[
            get_allowed_lyrics_read_directories(),
            get_allowed_m3u_directories(),
            get_allowed_backup_export_directories(),
        ],
        "syncify_sec006_e2e_tests",
    );
    let test_dir = base.join(test_name);
    let _ = fs::create_dir_all(&test_dir);
    test_dir
}

/// Helper struct that removes test directories upon drop.
struct TestDirGuard(PathBuf);
impl Drop for TestDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Sets up an in-memory database with migrations through current schema and returns initialized AppState.
async fn setup_test_context() -> (tauri::App<tauri::test::MockRuntime>, SqlitePool, i64) {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    // Seed services and default account
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) VALUES (1, 1, 'Test Account', 1)")
        .execute(&pool).await.unwrap();

    // Seed a sample artist, album, track
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Pink Floyd') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title) VALUES ('The Dark Side of the Moon') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let _ = sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Time', ?, 425000) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    let app = tauri::test::mock_app();
    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    };
    app.manage(state);

    (app, pool, track_id)
}

// =========================================================================
// 1. LYRICS IMPORT CONFINEMENT TESTS (import_lyrics_file)
// =========================================================================

#[tokio::test]
async fn test_lyrics_import_path_traversal_rejected() {
    let (app, _pool, track_id) = setup_test_context().await;
    let app_state = app.state::<AppState>();
    let test_dir = resolve_writable_test_dir("lyrics_traversal");
    let _guard = TestDirGuard(test_dir.clone());

    // STRING crudo (superficie real de IPC), sin prefijo verbatim: sobre
    // `\\?\` el parseo de components() no clasifica los `..` como ParentDir.
    let base = render_ipc_string(&test_dir);
    let traversal_cases = [
        format!("{base}/../.bashrc"),
        format!("{base}/../../etc/passwd"),
        format!("{base}/sub/../../.ssh/id_rsa.txt"),
    ];

    for path in traversal_cases {
        let res = import_lyrics_file(app_state.clone(), track_id, path.clone()).await;
        assert!(res.is_err(), "Path traversal '{}' must be rejected", path);
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Error must indicate sandbox violation: {}",
            err
        );
    }
}

#[tokio::test]
async fn test_lyrics_import_unauthorized_system_paths_rejected() {
    let (app, _pool, track_id) = setup_test_context().await;
    let app_state = app.state::<AppState>();

    let sensitive_paths = [
        "/etc/passwd",
        "/etc/shadow.txt",
        "/etc/hosts.lrc",
        "/var/log/syslog.txt",
        "/dev/random.txt",
        "/proc/cpuinfo.txt",
    ];

    for path in sensitive_paths {
        let res = import_lyrics_file(app_state.clone(), track_id, path.to_string()).await;
        assert!(
            res.is_err(),
            "Access to system sensitive path '{}' must be rejected",
            path
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation")
                || err.contains("Acceso denegado")
                || err.contains("no existe"),
            "Expected confinement rejection for '{}', got: {}",
            path,
            err
        );
    }
}

// =========================================================================
// 2. PLAYLIST M3U CONFINEMENT TESTS (write_m3u_to_disk)
// =========================================================================

#[test]
fn test_m3u_write_relative_and_traversal_paths_rejected() {
    let test_dir = resolve_writable_test_dir("m3u_traversal");
    let _guard = TestDirGuard(test_dir.clone());

    // STRING crudo (superficie real de IPC), sin prefijo verbatim: sobre
    // `\\?\` el parseo de components() no clasifica los `..` como ParentDir.
    let base = render_ipc_string(&test_dir);
    let invalid_cases = vec![
        "playlist.m3u".to_string(),
        "./playlist.m3u".to_string(),
        "../playlist.m3u".to_string(),
        "sub/playlist.m3u8".to_string(),
        "".to_string(),
        "   ".to_string(),
        format!("{base}/../escape.m3u"),
        format!("{base}/../../etc/cron.m3u"),
    ];

    for path in &invalid_cases {
        let res = write_m3u_to_disk(path, "#EXTM3U\n#EXTINF:100,Test\n/song.flac");
        assert!(
            res.is_err(),
            "Path '{}' must be rejected by write_m3u_to_disk",
            path
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Expected sandbox violation for '{}', got: {}",
            path,
            err
        );
    }
}

#[test]
fn test_m3u_write_unauthorized_destinations_rejected() {
    let sensitive_cases = [
        "/etc/malicious.m3u",
        "/etc/cron.d/test.m3u8",
        "/var/log/test.m3u",
        "/tmp/outside_user_dirs.m3u",
    ];

    for path in sensitive_cases {
        let res = write_m3u_to_disk(path, "#EXTM3U\n");
        assert!(
            res.is_err(),
            "Destination '{}' outside authorized user directories must be rejected",
            path
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Expected sandbox violation for '{}', got: {}",
            path,
            err
        );
    }
}

#[test]
fn test_m3u_write_legitimate_files_succeed() {
    let test_dir = resolve_writable_test_dir("m3u_legitimate");
    let _guard = TestDirGuard(test_dir.clone());

    // Test .m3u
    let m3u_path = test_dir.join("favorites.m3u");
    let m3u_content = "#EXTM3U\n#EXTINF:250,Artist - Title\nMusic/Artist/Album/01 Track.flac\n";
    let res_m3u = write_m3u_to_disk(m3u_path.to_str().unwrap(), m3u_content);
    assert!(
        res_m3u.is_ok(),
        "Writing legitimate .m3u must succeed: {:?}",
        res_m3u.err()
    );
    assert_eq!(fs::read_to_string(&m3u_path).unwrap(), m3u_content);

    // Test .m3u8
    let m3u8_path = test_dir.join("favorites_utf8.m3u8");
    let m3u8_content = "#EXTM3U\n#EXTINF:180,Café Tacvba - Eres\nMusic/Cafe Tacvba/Eres.flac\n";
    let res_m3u8 = write_m3u_to_disk(m3u8_path.to_str().unwrap(), m3u8_content);
    assert!(
        res_m3u8.is_ok(),
        "Writing legitimate .m3u8 must succeed: {:?}",
        res_m3u8.err()
    );
    assert_eq!(fs::read_to_string(&m3u8_path).unwrap(), m3u8_content);
}

// =========================================================================
// 3. BACKUP EXPORT CONFINEMENT TESTS (export_library)
// =========================================================================

#[tokio::test]
async fn test_backup_export_relative_and_traversal_paths_rejected() {
    let (app, _pool, _track_id) = setup_test_context().await;
    let app_state = app.state::<AppState>();
    let test_dir = resolve_writable_test_dir("backup_traversal");
    let _guard = TestDirGuard(test_dir.clone());

    // STRING crudo (superficie real de IPC), sin prefijo verbatim: sobre
    // `\\?\` el parseo de components() no clasifica los `..` como ParentDir.
    let base = render_ipc_string(&test_dir);
    let invalid_cases = vec![
        "backup.json".to_string(),
        "./backup.json".to_string(),
        "../backup.json".to_string(),
        "sub/backup.json".to_string(),
        "".to_string(),
        "   ".to_string(),
        format!("{base}/../escape.json"),
        format!("{base}/../../etc/backup.json"),
    ];

    for path in invalid_cases {
        let res = export_library(app_state.clone(), Some(path.clone())).await;
        assert!(
            res.is_err(),
            "export_library must reject invalid/traversal path '{}'",
            path
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Expected sandbox violation for '{}', got: {}",
            path,
            err
        );
    }
}

#[tokio::test]
async fn test_backup_export_unauthorized_destinations_rejected() {
    let (app, _pool, _track_id) = setup_test_context().await;
    let app_state = app.state::<AppState>();

    let sensitive_cases = [
        "/etc/backup.json",
        "/var/backups/backup.json",
        "/tmp/unconfined_backup.json",
    ];

    for path in sensitive_cases {
        let res = export_library(app_state.clone(), Some(path.to_string())).await;
        assert!(
            res.is_err(),
            "Destination '{}' outside authorized user directories must be rejected",
            path
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Expected sandbox violation for '{}', got: {}",
            path,
            err
        );
    }
}
