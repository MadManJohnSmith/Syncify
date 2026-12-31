//! E2E Test Suite for Sprint S101: Backup & Restore de Biblioteca
//!
//! Validates manifest serialization, SHA-256 checksum hashing, cross-machine import,
//! deduplication idempotence, and transactional safety using production commands.

use sqlx::sqlite::SqlitePool;
use std::sync::Arc;
use syncify_tauri_lib::{
    commands::backup::{export_library_with_bases, import_library_with_bases},
    worker::DownloadWorkerState,
    AppState, EnrichmentWorkerState,
};
use tauri::Manager;

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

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
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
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
async fn test_backup_export_schema_and_checksum_integrity() {
    let db = create_test_db().await;

    // Seed test data
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name, favorite_at) VALUES ('David Bowie', '2026-08-15T12:00:00Z') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title, upc, release_date, favorite_at) VALUES ('Heroes', '012345678901', '1977-10-14', '2026-08-15T12:05:00Z') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let _ = sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc, duration_ms, track_number, disc_number, favorite_at) VALUES ('Heroes', ?, 'GBAYE7700037', 368000, 3, 1, '2026-08-15T12:10:00Z') RETURNING id"
    )
    .bind(album_id).fetch_one(&db).await.unwrap();
    let _ = sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
    )
    .bind(track_id)
    .bind(artist_id)
    .execute(&db)
    .await
    .unwrap();

    let app = create_test_app(db);
    let app_state = app.state::<AppState>();

    // Invoke production export_library command
    let backup = get_test_backup_path("test_backup_schema");
    let res =
        export_library_with_bases(app_state, Some(backup.path.clone()), &backup.allowed_bases)
            .await
            .expect("export_library must succeed");
    assert_eq!(res.tracks_count, 1);
    assert_eq!(res.albums_count, 1);
    assert_eq!(res.artists_count, 1);
    assert_eq!(
        res.checksum.len(),
        64,
        "SHA-256 hex string must be 64 characters"
    );

    let export_path = std::path::Path::new(&res.file_path);
    assert!(
        export_path.exists(),
        "Exported manifest file must exist on disk"
    );

    let raw = std::fs::read_to_string(export_path).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&raw).unwrap();
    // Manifest v2 (ADR-0020): el export lleva ajustes y metadatos de cuenta.
    assert_eq!(manifest["version"], "2.0.0");
    assert!(manifest["settings"].is_object());
    assert!(manifest["accounts"].is_array());
    assert_eq!(manifest["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["tracks"][0]["title"], "Heroes");

    let _ = std::fs::remove_file(export_path);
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
async fn test_backup_restore_idempotence_and_deduplication() {
    let source_db = create_test_db().await;

    let art_id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name, favorite_at) VALUES ('Led Zeppelin', '2026-08-15T10:00:00Z') RETURNING id"
    ).fetch_one(&source_db).await.unwrap();
    let alb_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Led Zeppelin IV', '075678263822') RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    let _ = sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(alb_id)
        .bind(art_id)
        .execute(&source_db)
        .await
        .unwrap();
    let trk_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Stairway to Heaven', ?, 'USAT20000001') RETURNING id"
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
    let backup = get_test_backup_path("test_backup_idempotence");
    let export_res = export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .unwrap();

    let target_db = create_test_db().await;
    let target_app = create_test_app(target_db.clone());

    // Import 1
    let res1 = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .unwrap();
    assert_eq!(res1.tracks_imported, 1);

    // Import 2 (idempotent replay)
    let res2 = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .unwrap();
    assert_eq!(res2.tracks_imported, 1);

    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks WHERE isrc = 'USAT20000001'")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(
        count.0, 1,
        "Idempotent import must not produce duplicate tracks"
    );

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

mod sql_capture {
    use std::sync::{Arc, Mutex, OnceLock};
    use tracing::field::{Field, Visit};
    use tracing::{Event, Subscriber};
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::Layer;

    #[derive(Clone, Default)]
    pub struct SqlCapture(Arc<Mutex<Vec<String>>>);

    static GLOBAL_CAPTURE: OnceLock<SqlCapture> = OnceLock::new();
    static CAPTURE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

    pub struct CaptureSession<'a> {
        _guard: tokio::sync::MutexGuard<'a, ()>,
        capture: SqlCapture,
    }

    impl CaptureSession<'_> {
        pub fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.capture.0.lock().unwrap())
        }
    }

    pub async fn start_session() -> CaptureSession<'static> {
        let guard = CAPTURE_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let capture = GLOBAL_CAPTURE
            .get_or_init(|| {
                let cap = SqlCapture::default();
                let subscriber = tracing_subscriber::registry().with(cap.clone());
                let _ = tracing::subscriber::set_global_default(subscriber);
                cap
            })
            .clone();
        // Clear any queries recorded prior to this session
        capture.0.lock().unwrap().clear();
        CaptureSession {
            _guard: guard,
            capture,
        }
    }

    #[derive(Default)]
    struct QueryLogFields {
        summary: Option<String>,
        statement: Option<String>,
    }

    impl Visit for QueryLogFields {
        fn record_str(&mut self, field: &Field, value: &str) {
            match field.name() {
                "summary" => self.summary = Some(value.to_string()),
                "db.statement" => self.statement = Some(value.to_string()),
                _ => {}
            }
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "summary" && self.summary.is_none() {
                self.summary = Some(format!("{value:?}"));
            }
        }
    }

    impl<S: Subscriber> Layer<S> for SqlCapture {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            if event.metadata().target() != "sqlx::query" {
                return;
            }
            let mut fields = QueryLogFields::default();
            event.record(&mut fields);
            if let Some(sql) = fields
                .statement
                .filter(|sql| !sql.trim().is_empty())
                .or(fields.summary)
            {
                self.0.lock().unwrap().push(sql);
            }
        }
    }
}

#[tokio::test]
async fn test_backup_export_100_playlists_runs_two_playlist_queries_and_matches_baseline() {
    use sha2::{Digest, Sha256};

    let db = create_test_db().await;

    // Seed 20 tracks with ISRCs + 5 tracks without ISRCs, and 100 playlists
    let mut seed_sql = String::from(
        "INSERT INTO artists (id, name) VALUES (1, 'Benchmark Artist');\n\
         INSERT INTO albums (id, title) VALUES (1, 'Benchmark Album');\n\
         INSERT INTO album_artists (album_id, artist_id) VALUES (1, 1);\n",
    );
    for i in 1..=20 {
        seed_sql.push_str(&format!(
            "INSERT INTO tracks (id, title, album_id, isrc, duration_ms) \
             VALUES ({i}, 'Track {i:03}', 1, 'USPL0000{i:04}', 180000);\n\
             INSERT INTO track_artists (track_id, artist_id, role) VALUES ({i}, 1, 'primary');\n"
        ));
    }
    for i in 21..=25 {
        seed_sql.push_str(&format!(
            "INSERT INTO tracks (id, title, album_id, isrc, duration_ms) \
             VALUES ({i}, 'No ISRC Track {i:03}', 1, NULL, 180000);\n\
             INSERT INTO track_artists (track_id, artist_id, role) VALUES ({i}, 1, 'primary');\n"
        ));
    }
    for p in 1..=100 {
        seed_sql.push_str(&format!(
            "INSERT INTO playlists (id, account_id, name, description) \
             VALUES ({p}, 1, 'Playlist {p:03}', 'Desc {p:03}');\n"
        ));
        // Leave every 10th playlist empty; include a NULL-ISRC track in odd playlists
        if p % 10 != 0 {
            for pos in 0..5 {
                let tid = ((p + pos) % 20) + 1;
                seed_sql.push_str(&format!(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position) \
                     VALUES ({p}, {tid}, {pos});\n"
                ));
            }
            if p % 2 == 1 {
                let null_tid = 21 + (p % 5);
                seed_sql.push_str(&format!(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position) \
                     VALUES ({p}, {null_tid}, 5);\n"
                ));
            }
        }
    }
    sqlx::raw_sql(&seed_sql).execute(&db).await.unwrap();

    let app = create_test_app(db);
    let backup = get_test_backup_path("test_100_playlists");

    let capture = sql_capture::start_session().await;
    let res = export_library_with_bases(
        app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .expect("export with 100 playlists must succeed");
    let queries = capture.take();
    drop(capture);

    let playlist_queries: Vec<&String> = queries
        .iter()
        .filter(|q| {
            let lower = q.to_ascii_lowercase();
            lower.contains("from playlists") || lower.contains("from playlist_tracks")
        })
        .collect();
    assert_eq!(
        playlist_queries.len(),
        2,
        "Expected exactly 2 playlist-related queries for 100 playlists, got {}: {:?}",
        playlist_queries.len(),
        playlist_queries
    );
    assert_eq!(res.playlists_count, 100);

    // Verify manifest structure, playlist ordering, track_isrcs ordering, and SHA-256 checksum
    let raw = std::fs::read_to_string(&res.file_path).unwrap();
    let manifest: syncify_tauri_lib::commands::backup::LibraryBackupManifest =
        serde_json::from_str(&raw).unwrap();
    assert_eq!(manifest.playlists.len(), 100);
    for (idx, pl) in manifest.playlists.iter().enumerate() {
        let p = idx + 1;
        assert_eq!(pl.name, format!("Playlist {p:03}"));
        assert_eq!(
            pl.description.as_deref(),
            Some(format!("Desc {p:03}").as_str())
        );
        if p % 10 == 0 {
            assert!(
                pl.track_isrcs.is_empty(),
                "Empty playlist {p} must have 0 ISRCs"
            );
        } else {
            let expected_isrcs: Vec<String> = (0..5)
                .map(|pos| format!("USPL0000{:04}", ((p + pos) % 20) + 1))
                .collect();
            assert_eq!(
                pl.track_isrcs, expected_isrcs,
                "Playlist {p} ISRCs must match position order and exclude NULL ISRCs"
            );
        }
    }

    // Recompute checksum on manifest without checksum_sha256 (byte-identical verification)
    let mut without_checksum = manifest.clone();
    without_checksum.checksum_sha256 = None;
    let canonical_raw = serde_json::to_string_pretty(&without_checksum).unwrap();
    let expected_hash = format!("{:x}", Sha256::digest(canonical_raw.as_bytes()));
    assert_eq!(res.checksum, expected_hash);
    assert_eq!(
        manifest.checksum_sha256.as_deref(),
        Some(expected_hash.as_str())
    );

    let _ = std::fs::remove_file(&res.file_path);
}

#[tokio::test]
async fn test_backup_large_library_query_count_and_benchmark() {
    use std::time::Instant;

    const ARTISTS: usize = 500;
    const ALBUMS: usize = 1_000;
    const TRACKS: usize = 10_000;
    const PLAYLISTS: usize = 100;
    const TRACKS_PER_PLAYLIST: usize = 50; // 5,000 playlist entries total

    let source_db = create_test_db().await;

    // Seed 500 artists, 1,000 albums, 10,000 tracks, 100 playlists (5,000 entries) using CTEs
    sqlx::raw_sql(&format!(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {ARTISTS})
           INSERT INTO artists (id, name, favorite_at)
           SELECT n, printf('Artist %04d', n), CASE WHEN n % 5 = 0 THEN '2026-01-01T00:00:00Z' ELSE NULL END FROM seq;
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {ALBUMS})
           INSERT INTO albums (id, title, upc, release_date, favorite_at)
           SELECT n, printf('Album %04d', n), printf('000000%06d', n), '2025-01-01',
                  CASE WHEN n % 4 = 0 THEN '2026-01-02T00:00:00Z' ELSE NULL END FROM seq;
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {ALBUMS})
           INSERT INTO album_artists (album_id, artist_id)
           SELECT n, ((n - 1) % {ARTISTS}) + 1 FROM seq;
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {TRACKS})
           INSERT INTO tracks (id, title, album_id, duration_ms, track_number, disc_number, isrc, explicit, favorite_at)
           SELECT n, printf('Track %05d', n), ((n - 1) % {ALBUMS}) + 1, 210000, ((n - 1) % 10) + 1, 1,
                  printf('USBENCH%05d', n), 0,
                  CASE WHEN n % 10 = 0 THEN '2026-01-03T00:00:00Z' ELSE NULL END FROM seq;
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {TRACKS})
           INSERT INTO track_artists (track_id, artist_id, role)
           SELECT n, ((n - 1) % {ARTISTS}) + 1, 'primary' FROM seq;
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {PLAYLISTS})
           INSERT INTO playlists (id, account_id, name, description)
           SELECT n, 1, printf('Bench Playlist %03d', n), printf('Playlist #%03d', n) FROM seq;
         WITH RECURSIVE
           pl(p) AS (SELECT 1 UNION ALL SELECT p + 1 FROM pl WHERE p < {PLAYLISTS}),
           pos(k) AS (SELECT 0 UNION ALL SELECT k + 1 FROM pos WHERE k + 1 < {TRACKS_PER_PLAYLIST})
           INSERT INTO playlist_tracks (playlist_id, track_id, position)
           SELECT p, (((p - 1) * {TRACKS_PER_PLAYLIST} + k) % {TRACKS}) + 1, k FROM pl CROSS JOIN pos;"
    ))
    .execute(&source_db)
    .await
    .unwrap();

    let source_app = create_test_app(source_db);
    let backup = get_test_backup_path("test_backup_10k_benchmark");

    let capture = sql_capture::start_session().await;

    let export_start = Instant::now();
    let export_res = export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup.path.clone()),
        &backup.allowed_bases,
    )
    .await
    .expect("10k export must succeed");
    let export_elapsed = export_start.elapsed();
    let export_queries = capture.take();

    let export_playlist_queries = export_queries
        .iter()
        .filter(|q| {
            let lower = q.to_ascii_lowercase();
            lower.contains("from playlists") || lower.contains("from playlist_tracks")
        })
        .count();
    assert_eq!(export_playlist_queries, 2);
    assert_eq!(export_res.artists_count, ARTISTS);
    assert_eq!(export_res.albums_count, ALBUMS);
    assert_eq!(export_res.tracks_count, TRACKS);
    assert_eq!(export_res.playlists_count, PLAYLISTS);

    // Import into a clean target database and count every SQLite statement
    let target_db = create_test_db().await;
    let target_app = create_test_app(target_db.clone());
    let _ = capture.take(); // clear migration & seed queries

    let import_start = Instant::now();
    let import_res = import_library_with_bases(
        target_app.state::<AppState>(),
        export_res.file_path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .expect("10k import must succeed");
    let import_elapsed = import_start.elapsed();
    let import_queries = capture.take();
    drop(capture);

    let entity_select_queries: Vec<&String> = import_queries
        .iter()
        .filter(|q| {
            let lower = q.to_ascii_lowercase();
            lower.trim_start().starts_with("select ")
                && (lower.contains("from artists")
                    || lower.contains("from albums")
                    || lower.contains("from tracks")
                    || lower.contains("from playlist_tracks"))
        })
        .collect();

    eprintln!(
        "[backup benchmark] export: {} playlists in {:?} ({} playlist queries, {} total queries); \
         import: {} artists, {} albums, {} tracks, {} playlist entries in {:?} \
         ({} total SQLite statements vs ~64,550 baseline; {} entity preload SELECTs)",
        PLAYLISTS,
        export_elapsed,
        export_playlist_queries,
        export_queries.len(),
        ARTISTS,
        ALBUMS,
        TRACKS,
        PLAYLISTS * TRACKS_PER_PLAYLIST,
        import_elapsed,
        import_queries.len(),
        entity_select_queries.len()
    );

    // Zero per-row SELECTs inside import loops: only the 3 preload SELECTs
    assert_eq!(
        entity_select_queries.len(),
        3,
        "Expected exactly 3 preload SELECTs for artists/albums/tracks, got {}: {:?}",
        entity_select_queries.len(),
        entity_select_queries
    );
    assert!(
        import_queries.len() < 500,
        "Expected < 500 total SQLite statements on 10k-track import (vs ~64,550 baseline), got {}",
        import_queries.len()
    );

    // Verify exact ImportLibraryResult counts
    assert_eq!(import_res.artists_imported, ARTISTS as i64);
    assert_eq!(import_res.albums_imported, ALBUMS as i64);
    assert_eq!(import_res.tracks_imported, TRACKS as i64);
    assert_eq!(import_res.playlists_imported, PLAYLISTS as i64);
    // Favorites: 500/5 = 100 artists + 1000/4 = 250 albums + 10000/10 = 1000 tracks = 1350
    assert_eq!(import_res.favorites_restored, 1_350);

    // Verify database state matches 1:1
    let (artists_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (albums_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM albums")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (tracks_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (aa_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM album_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (ta_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM track_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (pl_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playlists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (pt_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playlist_tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();

    assert_eq!(artists_cnt, ARTISTS as i64);
    assert_eq!(albums_cnt, ALBUMS as i64);
    assert_eq!(tracks_cnt, TRACKS as i64);
    assert_eq!(aa_cnt, ALBUMS as i64);
    assert_eq!(ta_cnt, TRACKS as i64);
    assert_eq!(pl_cnt, PLAYLISTS as i64);
    assert_eq!(pt_cnt, (PLAYLISTS * TRACKS_PER_PLAYLIST) as i64);

    let _ = std::fs::remove_file(&export_res.file_path);
}

#[tokio::test]
async fn test_backup_restore_duplicates_sentinels_and_reimport_regression() {
    use sha2::{Digest, Sha256};
    use syncify_tauri_lib::commands::backup::{
        BackupAlbumDto, BackupArtistDto, BackupPlaylistDto, BackupTrackDto, LibraryBackupManifest,
    };

    let target_db = create_test_db().await;
    let target_app = create_test_app(target_db.clone());
    let backup = get_test_backup_path("test_backup_edge_cases");

    let mut manifest = LibraryBackupManifest {
        version: "2.0.0".to_string(),
        schema_version: 1,
        exported_at: "2026-08-15T12:00:00Z".to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        checksum_sha256: None,
        artists: vec![
            // Duplicate artist with mixed favorite_at (latest non-None wins)
            BackupArtistDto {
                name: "Pink Floyd".to_string(),
                favorite_at: Some("2026-01-01T00:00:00Z".to_string()),
            },
            BackupArtistDto {
                name: "Pink Floyd".to_string(),
                favorite_at: None,
            },
            BackupArtistDto {
                name: "Pink Floyd".to_string(),
                favorite_at: Some("2026-06-01T00:00:00Z".to_string()),
            },
            // Sentinel / garbage artist names that migration 0079 rejects
            BackupArtistDto {
                name: "Unknown Artist".to_string(),
                favorite_at: Some("2026-01-01T00:00:00Z".to_string()),
            },
            BackupArtistDto {
                name: "unknown".to_string(),
                favorite_at: None,
            },
            BackupArtistDto {
                name: "   ".to_string(),
                favorite_at: None,
            },
            BackupArtistDto {
                name: "\\p".to_string(),
                favorite_at: None,
            },
        ],
        albums: vec![
            // Duplicate album with two different artists (second creates album-only artist & sets favorite_at)
            BackupAlbumDto {
                title: "Dark Side of the Moon".to_string(),
                artist: "Pink Floyd".to_string(),
                upc: Some("111111111111".to_string()),
                release_date: Some("1973-03-01".to_string()),
                favorite_at: None,
            },
            BackupAlbumDto {
                title: "Dark Side of the Moon".to_string(),
                artist: "Album Only Artist".to_string(),
                upc: Some("222222222222".to_string()),
                release_date: Some("1999-01-01".to_string()),
                favorite_at: Some("2026-07-01T00:00:00Z".to_string()),
            },
            // Album with Unknown Artist sentinel (must still create album, without artist link)
            BackupAlbumDto {
                title: "Orphan Album".to_string(),
                artist: "Unknown Artist".to_string(),
                upc: None,
                release_date: None,
                favorite_at: None,
            },
        ],
        tracks: vec![
            // Duplicate ISRC tracks (second links Track Only Artist and sets favorite_at)
            BackupTrackDto {
                isrc: Some("GBAYE7300001".to_string()),
                title: "Time".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("Dark Side of the Moon".to_string()),
                track_number: Some(4),
                disc_number: Some(1),
                duration_ms: Some(413000),
                explicit: Some(0),
                favorite_at: None,
                service: None,
                service_track_id: None,
                downloaded_format: None,
            },
            BackupTrackDto {
                isrc: Some("GBAYE7300001".to_string()),
                title: "Time".to_string(),
                artist: "Track Only Artist".to_string(),
                album: Some("Dark Side of the Moon".to_string()),
                track_number: Some(4),
                disc_number: Some(1),
                duration_ms: Some(413000),
                explicit: Some(0),
                favorite_at: Some("2026-08-01T00:00:00Z".to_string()),
                service: None,
                service_track_id: None,
                downloaded_format: None,
            },
            // Title-only track matching the already-pending ISRC track by (title, album_id)
            BackupTrackDto {
                isrc: None,
                title: "Time".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("Dark Side of the Moon".to_string()),
                track_number: Some(4),
                disc_number: Some(1),
                duration_ms: Some(413000),
                explicit: Some(0),
                favorite_at: None,
                service: None,
                service_track_id: None,
                downloaded_format: None,
            },
            // Duplicate title-only track without album and with Unknown Artist sentinel
            BackupTrackDto {
                isrc: None,
                title: "Untitled Demo".to_string(),
                artist: "Unknown Artist".to_string(),
                album: None,
                track_number: None,
                disc_number: None,
                duration_ms: Some(120000),
                explicit: None,
                favorite_at: None,
                service: None,
                service_track_id: None,
                downloaded_format: None,
            },
            BackupTrackDto {
                isrc: None,
                title: "Untitled Demo".to_string(),
                artist: "Unknown Artist".to_string(),
                album: None,
                track_number: None,
                disc_number: None,
                duration_ms: Some(120000),
                explicit: None,
                favorite_at: Some("2026-08-02T00:00:00Z".to_string()),
                service: None,
                service_track_id: None,
                downloaded_format: None,
            },
        ],
        playlists: vec![BackupPlaylistDto {
            name: "Edge Playlist".to_string(),
            description: Some("Regression check".to_string()),
            track_isrcs: vec!["GBAYE7300001".to_string(), "NONEXISTENT_ISRC".to_string()],
            track_added_at: Vec::new(),
        }],
        settings: None,
        accounts: None,
    };

    let raw_no_checksum = serde_json::to_string_pretty(&manifest).unwrap();
    manifest.checksum_sha256 = Some(format!("{:x}", Sha256::digest(raw_no_checksum.as_bytes())));
    std::fs::write(
        &backup.path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    // First import
    let res1 = import_library_with_bases(
        target_app.state::<AppState>(),
        backup.path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .expect("first import must succeed");

    // 3 restorable artist entries (4 garbage skipped), 3 album entries, 5 track entries, 1 playlist
    assert_eq!(res1.artists_imported, 3);
    assert_eq!(res1.albums_imported, 3);
    assert_eq!(res1.tracks_imported, 5);
    assert_eq!(res1.playlists_imported, 1);
    // Favorites: 2 restorable artist favs + 1 album fav + 2 track favs = 5
    assert_eq!(res1.favorites_restored, 5);

    // Verify deduplicated DB rows
    let (artists_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    // Pink Floyd, Album Only Artist, Track Only Artist (sentinels excluded)
    assert_eq!(artists_cnt, 3);

    let (pf_fav,): (Option<String>,) =
        sqlx::query_as("SELECT favorite_at FROM artists WHERE name = 'Pink Floyd'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(pf_fav.as_deref(), Some("2026-06-01T00:00:00Z"));

    let (albums_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM albums")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(albums_cnt, 2); // Dark Side of the Moon + Orphan Album

    let (dsotm_upc, dsotm_fav): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT upc, favorite_at FROM albums WHERE title = 'Dark Side of the Moon'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(dsotm_upc.as_deref(), Some("111111111111"));
    assert_eq!(dsotm_fav.as_deref(), Some("2026-07-01T00:00:00Z"));

    let (aa_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM album_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(aa_cnt, 2); // Pink Floyd + Album Only Artist linked to Dark Side of the Moon

    let (tracks_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(tracks_cnt, 2); // Time + Untitled Demo

    let (time_fav,): (Option<String>,) =
        sqlx::query_as("SELECT favorite_at FROM tracks WHERE isrc = 'GBAYE7300001'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(time_fav.as_deref(), Some("2026-08-01T00:00:00Z"));

    let (demo_fav,): (Option<String>,) =
        sqlx::query_as("SELECT favorite_at FROM tracks WHERE title = 'Untitled Demo'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(demo_fav.as_deref(), Some("2026-08-02T00:00:00Z"));

    let (ta_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM track_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(ta_cnt, 2); // Pink Floyd + Track Only Artist on Time (none on Untitled Demo)

    let (pt_cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playlist_tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(pt_cnt, 1);

    // Second import (idempotent replay)
    let res2 = import_library_with_bases(
        target_app.state::<AppState>(),
        backup.path.clone(),
        None,
        &backup.allowed_bases,
    )
    .await
    .expect("second import must succeed");
    assert_eq!(res2.artists_imported, res1.artists_imported);
    assert_eq!(res2.albums_imported, res1.albums_imported);
    assert_eq!(res2.tracks_imported, res1.tracks_imported);
    assert_eq!(res2.playlists_imported, res1.playlists_imported);
    assert_eq!(res2.favorites_restored, res1.favorites_restored);

    // Verify no duplicate entities or junctions were created on replay
    let (artists_cnt2,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (albums_cnt2,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM albums")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (tracks_cnt2,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (aa_cnt2,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM album_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    let (ta_cnt2,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM track_artists")
        .fetch_one(&target_db)
        .await
        .unwrap();
    assert_eq!(artists_cnt2, 3);
    assert_eq!(albums_cnt2, 2);
    assert_eq!(tracks_cnt2, 2);
    assert_eq!(aa_cnt2, 2);
    assert_eq!(ta_cnt2, 2);

    let _ = std::fs::remove_file(&backup.path);
}
