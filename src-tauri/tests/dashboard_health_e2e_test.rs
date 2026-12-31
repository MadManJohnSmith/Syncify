//! E2E Test Suite for Sprint S104: Dashboard de Estadísticas y Health Checks en Tiempo Real
//!
//! Validates real-time dashboard statistics aggregation, service breakdown,
//! audio quality distribution, lyrics & metadata enrichment coverage, and system health checks
//! using production commands and services.

use sqlx::sqlite::SqlitePool;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
#[cfg(unix)]
use syncify_tauri_lib::commands::{
    dashboard::run_diagnostics_with_probes, queue::run_health_check_with_probes,
};
use syncify_tauri_lib::{
    cmd_utils::{probe_tool_output, probe_tool_status},
    commands::{
        dashboard::{
            get_dashboard_stats, get_health_checks, perform_batch_health_check, run_diagnostics,
        },
        get_python_executable,
        queue::run_health_check,
    },
    worker::DownloadWorkerState,
    AppState, EnrichmentWorkerState,
};
use tauri::Manager;

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Seed services & default accounts
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active, credentials_invalid) VALUES (1, 1, 'Spotify User', 1, 0)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active, credentials_invalid) VALUES (2, 3, 'Tidal User', 1, 0)")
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

#[tokio::test]
async fn test_get_dashboard_stats_empty_and_populated() {
    let db = create_test_db().await;
    let app = create_test_app(db.clone());

    // 1. Empty state verification through production command
    let empty_stats = get_dashboard_stats(app.state::<AppState>())
        .await
        .expect("get_dashboard_stats should succeed on empty DB");
    assert_eq!(empty_stats.total_tracks, 0);
    assert_eq!(empty_stats.total_downloads, 0);
    assert_eq!(empty_stats.lyrics_coverage_percentage, 0.0);

    // 2. Populate 4 tracks
    // Track 1: With lyrics + enriched + downloaded + favorite
    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, musicbrainz_id, is_favorite, favorite_at) VALUES ('Track 1', 'mb-1', 1, '2026-08-15T12:00:00Z') RETURNING id"
    ).fetch_one(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', 'Some lyrics')",
    )
    .bind(t1)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, '/path/1.flac', 'FLAC')")
        .bind(t1).execute(&db).await.unwrap();

    // Track 2: With lyrics only
    let t2: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Track 2') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', 'More lyrics')",
    )
    .bind(t2)
    .execute(&db)
    .await
    .unwrap();

    // Track 3: Enriched only
    let _t3: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, musicbrainz_id) VALUES ('Track 3', 'mb-3') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    // Track 4: Plain
    let _t4: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Track 4') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();

    // 3. Re-query production stats command and assert calculated percentages
    let populated_stats = get_dashboard_stats(app.state::<AppState>())
        .await
        .expect("get_dashboard_stats should succeed on populated DB");

    assert_eq!(populated_stats.total_tracks, 4);
    assert_eq!(populated_stats.total_downloads, 1);
    assert_eq!(populated_stats.total_favorites, 1);
    assert!((populated_stats.lyrics_coverage_percentage - 50.0).abs() < f64::EPSILON);
    assert!((populated_stats.enriched_metadata_percentage - 50.0).abs() < f64::EPSILON);
}

#[tokio::test]
async fn test_dashboard_services_breakdown() {
    let db = create_test_db().await;

    let t1: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Song 1') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    let t2: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Song 2') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp_1')",
    )
    .bind(t1)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 3, 'td_2')",
    )
    .bind(t2)
    .execute(&db)
    .await
    .unwrap();

    let app = create_test_app(db);
    let stats = get_dashboard_stats(app.state::<AppState>())
        .await
        .expect("get_dashboard_stats should succeed");

    let sp_item = stats.services.iter().find(|s| s.service_name == "spotify");
    assert!(
        sp_item.is_some(),
        "Spotify must be present in services breakdown"
    );
    assert_eq!(sp_item.unwrap().track_count, 1);

    let td_item = stats.services.iter().find(|s| s.service_name == "tidal");
    assert!(
        td_item.is_some(),
        "Tidal must be present in services breakdown"
    );
    assert_eq!(td_item.unwrap().track_count, 1);
}

#[tokio::test]
async fn test_dashboard_quality_distribution() {
    let db = create_test_db().await;

    let t1: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('FLAC Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let t2: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('MP3 Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, '/path/1.flac', 'FLAC')")
        .bind(t1).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 1, '/path/2.mp3', 'MP3')")
        .bind(t2).execute(&db).await.unwrap();

    let app = create_test_app(db);
    let stats = get_dashboard_stats(app.state::<AppState>())
        .await
        .expect("get_dashboard_stats should succeed");

    assert_eq!(stats.total_downloads, 2);
    let flac_entry = stats
        .quality_distribution
        .iter()
        .find(|q| q.quality.to_uppercase() == "FLAC");
    assert!(
        flac_entry.is_some(),
        "FLAC quality must be present in distribution"
    );
    assert_eq!(flac_entry.unwrap().count, 1);

    let mp3_entry = stats
        .quality_distribution
        .iter()
        .find(|q| q.quality.to_uppercase() == "MP3");
    assert!(
        mp3_entry.is_some(),
        "MP3 quality must be present in distribution"
    );
    assert_eq!(mp3_entry.unwrap().count, 1);
}

#[tokio::test]
async fn test_dashboard_stats_propagates_sql_errors_instead_of_zeroes() {
    let db = create_test_db().await;
    let app = create_test_app(db.clone());

    sqlx::query("DROP TABLE tracks")
        .execute(&db)
        .await
        .expect("dropping tracks must succeed");

    let error = get_dashboard_stats(app.state::<AppState>())
        .await
        .expect_err("a broken counter query must surface as an error, not as zero tracks");

    assert!(
        error.contains("tracks"),
        "error must name the failing counter, got: {}",
        error
    );
}

#[tokio::test]
async fn test_health_checks_report_real_last_sync_instead_of_now() {
    let db = create_test_db().await;
    let app = create_test_app(db.clone());

    let before = get_health_checks(app.state::<AppState>())
        .await
        .expect("get_health_checks should succeed");
    let spotify_before = before
        .services
        .iter()
        .find(|s| s.service == "spotify")
        .expect("spotify health entry must exist");
    assert!(
        spotify_before.last_synced.is_none(),
        "an account that never synced must not report a last-synced timestamp"
    );

    sqlx::query("UPDATE accounts SET last_synced = '2026-01-02T03:04:05Z' WHERE id = 1")
        .execute(&db)
        .await
        .expect("updating last_synced must succeed");

    let after = get_health_checks(app.state::<AppState>())
        .await
        .expect("get_health_checks should succeed");
    let spotify_after = after
        .services
        .iter()
        .find(|s| s.service == "spotify")
        .expect("spotify health entry must exist");
    assert_eq!(
        spotify_after.last_synced.as_deref(),
        Some("2026-01-02T03:04:05Z"),
        "health checks must expose the stored last-synced value"
    );
}

#[tokio::test]
async fn test_batch_health_flags_invalid_download_path() {
    let db = create_test_db().await;
    let worker_state = DownloadWorkerState::new(2);

    // The configured path points at a file: it exists but is not a writable
    // directory, so the report cannot call it healthy.
    let file_path = std::env::temp_dir().join("syncify_not_a_folder_test");
    std::fs::write(&file_path, b"not a folder").expect("temp file must be writable");

    sqlx::query("INSERT OR REPLACE INTO folder_settings (id, base_folder) VALUES (1, ?)")
        .bind(file_path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .expect("seeding folder_settings must succeed");

    let report = perform_batch_health_check(&db, None, Some(&worker_state))
        .await
        .expect("perform_batch_health_check should succeed");

    assert!(
        !report.healthy,
        "an unusable download path must not be reported as healthy"
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.contains("Download path is not healthy")),
        "issues must flag the unusable path, got: {:?}",
        report.issues
    );

    let _ = std::fs::remove_file(&file_path);
}

#[tokio::test]
async fn test_batch_health_names_configured_path_when_resolution_fails() {
    let db = create_test_db().await;
    let worker_state = DownloadWorkerState::new(2);

    let configured = tempfile::tempdir().expect("temp dir must be creatable");
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('dl_download_path', ?)")
        .bind(configured.path().to_string_lossy().to_string())
        .execute(&db)
        .await
        .expect("seeding settings must succeed");

    // Without `folder_settings` the canonical resolution fails, and the report must
    // name the configured path instead of vouching for the default one.
    sqlx::query("DROP TABLE folder_settings")
        .execute(&db)
        .await
        .expect("dropping folder_settings must succeed");

    let report = perform_batch_health_check(&db, None, Some(&worker_state))
        .await
        .expect("perform_batch_health_check should succeed");

    assert_eq!(
        report.effective_download_path,
        configured.path().to_string_lossy().to_string(),
        "the report must name the configured path that failed to resolve"
    );
    assert!(
        !report.healthy,
        "an unresolved download path must not be reported as healthy"
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.contains("could not be resolved")),
        "issues must record the resolution failure, got: {:?}",
        report.issues
    );
}

#[tokio::test]
async fn test_batch_health_ignores_hidden_files_in_staging() {
    let db = create_test_db().await;
    let worker_state = DownloadWorkerState::new(2);

    let staging = tempfile::tempdir().expect("temp dir must be creatable");
    std::fs::write(staging.path().join(".nomedia"), b"").expect(".nomedia must be writable");
    std::fs::write(staging.path().join("partial.flac"), &[0u8; 2048])
        .expect("file must be writable");

    let report = perform_batch_health_check(&db, Some(staging.path()), Some(&worker_state))
        .await
        .expect("perform_batch_health_check should succeed");

    assert_eq!(
        report.staging_orphans_count, 1,
        "only the real leftover file counts as an orphan"
    );
    assert_eq!(report.staging_orphans_bytes, 2048);
}

#[tokio::test(flavor = "current_thread")]
async fn test_batch_health_check_does_not_block_single_threaded_runtime() {
    let db = create_test_db().await;
    let worker_state = DownloadWorkerState::new(2);

    let downloads_dir = tempfile::tempdir().expect("downloads tempdir must be creatable");
    let staging_dir = tempfile::tempdir().expect("staging tempdir must be creatable");

    // Seed 1,000 real files on disk and register them in `downloads`, plus 5 missing rows.
    const EXISTING_FILES: usize = 1_000;
    const MISSING_FILES: usize = 5;

    let mut tx = db.begin().await.expect("transaction must begin");
    for i in 0..EXISTING_FILES {
        let file_path = downloads_dir.path().join(format!("track_{i:04}.flac"));
        std::fs::write(&file_path, b"fLaC").expect("temp track file must be writable");
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Track {i}"))
                .fetch_one(&mut *tx)
                .await
                .expect("track insert must succeed");
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) \
             VALUES (?, 3, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(file_path.to_string_lossy().to_string())
        .execute(&mut *tx)
        .await
        .expect("download insert must succeed");
    }
    for i in 0..MISSING_FILES {
        let missing_path = downloads_dir.path().join(format!("missing_{i}.flac"));
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Missing {i}"))
                .fetch_one(&mut *tx)
                .await
                .expect("missing track insert must succeed");
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) \
             VALUES (?, 3, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(missing_path.to_string_lossy().to_string())
        .execute(&mut *tx)
        .await
        .expect("missing download insert must succeed");
    }
    tx.commit().await.expect("transaction must commit");

    // Seed staging with a hidden `.nomedia` marker (must be ignored) and one orphan file.
    std::fs::write(staging_dir.path().join(".nomedia"), b"").expect(".nomedia must be writable");
    std::fs::write(staging_dir.path().join("orphan.part"), &[0u8; 512])
        .expect("orphan file must be writable");

    // Spawn a 10ms ticker on the same current_thread runtime while the scan executes.
    let done = Arc::new(AtomicBool::new(false));
    let ticks = Arc::new(AtomicUsize::new(0));
    let done_clone = Arc::clone(&done);
    let ticks_clone = Arc::clone(&ticks);

    let ticker_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(10));
        // Consume the immediate t=0 tick so every counted tick reflects real elapsed time
        // while `perform_batch_health_check` is executing on the single-threaded runtime.
        interval.tick().await;
        while !done_clone.load(Ordering::Relaxed) {
            interval.tick().await;
            ticks_clone.fetch_add(1, Ordering::Relaxed);
        }
    });

    // Yield once so the ticker task starts and arms its first 10ms timer before the scan runs.
    tokio::task::yield_now().await;

    let report = perform_batch_health_check(&db, Some(staging_dir.path()), Some(&worker_state))
        .await
        .expect("perform_batch_health_check should succeed");

    done.store(true, Ordering::Relaxed);
    let _ = ticker_handle.await;

    let observed_ticks = ticks.load(Ordering::Relaxed);
    assert!(
        observed_ticks > 0,
        "10ms interval ticker must advance on a single-threaded runtime while batch health check runs (observed_ticks={observed_ticks})"
    );
    assert_eq!(
        report.downloads_total,
        (EXISTING_FILES + MISSING_FILES) as i64
    );
    assert_eq!(report.downloads_verified_on_disk, EXISTING_FILES as i64);
    assert_eq!(report.downloads_missing_on_disk, MISSING_FILES as i64);
    assert_eq!(report.staging_orphans_count, 1);
    assert_eq!(report.staging_orphans_bytes, 512);
}

#[tokio::test]
async fn test_probe_helpers_timeout_cleanly_on_sleeping_process() {
    let python_cmd = get_python_executable();
    let timeout = Duration::from_millis(150);

    let status_start = Instant::now();
    let status_ok =
        probe_tool_status(&python_cmd, &["-c", "import time; time.sleep(5)"], timeout).await;
    let status_elapsed = status_start.elapsed();

    assert!(
        !status_ok,
        "sleeping process must time out and return false"
    );
    assert!(
        status_elapsed < Duration::from_secs(2),
        "probe_tool_status must return promptly after timeout, took {:?}",
        status_elapsed
    );

    let output_start = Instant::now();
    let output =
        probe_tool_output(&python_cmd, &["-c", "import time; time.sleep(5)"], timeout).await;
    let output_elapsed = output_start.elapsed();

    assert!(
        output.is_none(),
        "sleeping process must time out and return None"
    );
    assert!(
        output_elapsed < Duration::from_secs(2),
        "probe_tool_output must return promptly after timeout, took {:?}",
        output_elapsed
    );
}

#[cfg(unix)]
fn write_executable_script(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("helper script must be writable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("helper script must be executable");
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn test_health_check_and_diagnostics_timeout_on_hung_binary() {
    let db = create_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir must be creatable");
    let sleeper = write_executable_script(dir.path(), "hung_tool", "#!/bin/sh\nexec sleep 5\n");
    let timeout = Duration::from_millis(150);

    let hc_start = Instant::now();
    let hc = run_health_check_with_probes(&db, &sleeper, &sleeper, &sleeper, timeout)
        .await
        .expect("run_health_check_with_probes must return Ok on timeout");
    let hc_elapsed = hc_start.elapsed();

    assert!(hc.database_ok);
    assert!(!hc.python_ok);
    assert!(!hc.ffmpeg_available);
    assert!(!hc.chromaprint_available);
    assert!(
        hc_elapsed < Duration::from_secs(2),
        "run_health_check_with_probes must not hang past timeout, took {:?}",
        hc_elapsed
    );

    let diag_start = Instant::now();
    let diag = run_diagnostics_with_probes(&db, &sleeper, &sleeper, timeout)
        .await
        .expect("run_diagnostics_with_probes must return Ok on timeout");
    let diag_elapsed = diag_start.elapsed();

    assert_eq!(diag.len(), 3);
    assert_eq!(diag[0].check_name, "Database Connection");
    assert_eq!(diag[0].status, "ok");
    assert_eq!(diag[1].check_name, "Python Runtime");
    assert_eq!(diag[1].status, "warning");
    assert_eq!(diag[1].message, "Python not found");
    assert_eq!(diag[2].check_name, "FFmpeg");
    assert_eq!(diag[2].status, "warning");
    assert_eq!(diag[2].message, "Not found");
    assert!(
        diag_elapsed < Duration::from_secs(2),
        "run_diagnostics_with_probes must not hang past timeout, took {:?}",
        diag_elapsed
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_health_check_and_diagnostics_run_probes_concurrently() {
    let db = create_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir must be creatable");
    let slow_ok = write_executable_script(
        dir.path(),
        "slow_ok_tool",
        "#!/bin/sh\nsleep 0.25\necho \"MockTool 1.0\"\n",
    );
    let timeout = Duration::from_secs(5);

    // 3 probes sleeping 250ms each: sequential >= 750ms, concurrent ~ 250ms.
    let hc_start = Instant::now();
    let hc = run_health_check_with_probes(&db, &slow_ok, &slow_ok, &slow_ok, timeout)
        .await
        .expect("concurrent health check must succeed");
    let hc_elapsed = hc_start.elapsed();

    assert!(hc.database_ok);
    assert!(hc.python_ok);
    assert!(hc.ffmpeg_available);
    assert!(hc.chromaprint_available);
    assert!(
        hc_elapsed < Duration::from_millis(650),
        "3 concurrent 250ms probes must complete faster than sequential 750ms, took {:?}",
        hc_elapsed
    );

    // 2 probes sleeping 250ms each: sequential >= 500ms, concurrent ~ 250ms.
    let diag_start = Instant::now();
    let diag = run_diagnostics_with_probes(&db, &slow_ok, &slow_ok, timeout)
        .await
        .expect("concurrent diagnostics must succeed");
    let diag_elapsed = diag_start.elapsed();

    assert_eq!(diag.len(), 3);
    assert_eq!(diag[0].check_name, "Database Connection");
    assert_eq!(diag[0].status, "ok");
    assert_eq!(diag[1].check_name, "Python Runtime");
    assert_eq!(diag[1].status, "ok");
    assert_eq!(diag[1].message, "MockTool 1.0");
    assert_eq!(diag[2].check_name, "FFmpeg");
    assert_eq!(diag[2].status, "ok");
    assert_eq!(diag[2].message, "Available");
    assert!(
        diag_elapsed < Duration::from_millis(480),
        "2 concurrent 250ms probes must complete faster than sequential 500ms, took {:?}",
        diag_elapsed
    );
}

#[tokio::test]
async fn test_real_run_health_check_and_run_diagnostics_commands() {
    let db = create_test_db().await;
    let app = create_test_app(db);

    let hc_start = Instant::now();
    let hc = run_health_check(app.state::<AppState>())
        .await
        .expect("run_health_check should succeed");
    let hc_elapsed = hc_start.elapsed();
    assert!(hc.database_ok);
    assert!(
        hc_elapsed < Duration::from_secs(6),
        "run_health_check took unexpectedly long: {:?}",
        hc_elapsed
    );

    let diag_start = Instant::now();
    let diag = run_diagnostics(app.state::<AppState>())
        .await
        .expect("run_diagnostics should succeed");
    let diag_elapsed = diag_start.elapsed();
    assert_eq!(diag.len(), 3);
    assert_eq!(diag[0].check_name, "Database Connection");
    assert_eq!(diag[0].status, "ok");
    assert_eq!(diag[1].check_name, "Python Runtime");
    assert_eq!(diag[2].check_name, "FFmpeg");
    assert!(
        diag_elapsed < Duration::from_secs(6),
        "run_diagnostics took unexpectedly long: {:?}",
        diag_elapsed
    );
}
