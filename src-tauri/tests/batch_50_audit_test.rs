//! Integration tests for the batch diagnostic `perform_batch_health_check` over a
//! sandboxed library: a clean state, staging orphans and download rows whose file is gone.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::path::Path;
use std::time::Duration;
use syncify_tauri_lib::commands::{perform_batch_health_check, BatchHealthReport};
use syncify_tauri_lib::worker::DownloadWorkerState;
use tempfile::TempDir;
use tokio::time::timeout;

/// Deadline for a single SQLite round-trip (SYNC-AUD-060).
///
/// Every statement of this suite runs under it on purpose. sqlx-sqlite answers a
/// locked shared-cache database with `sqlite3_unlock_notify` and parks the calling
/// thread on a Condvar until the holder unlocks. The fixture no longer allows such a
/// lock to outlive its statement, so this is a backstop that turns any future
/// regression into a failure naming the statement instead of a silent hang.
const DB_DEADLINE: Duration = Duration::from_secs(30);

/// Deadline for a whole `perform_batch_health_check` audit (SYNC-AUD-060).
const HEALTH_DEADLINE: Duration = Duration::from_secs(60);

/// Runs one `INSERT ... RETURNING` and returns the single generated id.
///
/// Draining the statement with `fetch_all` instead of `fetch_one` is necessary but not
/// sufficient. SQLite commits the implicit write transaction when the statement is
/// reset or finalized, **not** when it reaches `SQLITE_DONE`, and sqlx only resets a
/// cached statement when the same SQL runs again on that connection. `create_test_db`
/// is what actually closes the hole, by dropping the statement cache and keeping a
/// single connection; see the note there. With that in place, every statement here is
/// finalized as soon as it finishes, so no write transaction can outlive it
/// (SYNC-AUD-060).
macro_rules! insert_returning_id {
    ($db:expr, $sql:expr $(, $bind:expr)* $(,)?) => {{
        let mut ids = timeout(
            DB_DEADLINE,
            sqlx::query_scalar::<_, i64>($sql)
                $(.bind($bind))*
                .fetch_all($db),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "{}: INSERT ... RETURNING did not answer within {:?}; a pooled \
                 connection is most likely holding an open write transaction",
                $sql, DB_DEADLINE
            )
        })
        .unwrap_or_else(|e| panic!("{}: {}", $sql, e));
        assert_eq!(ids.len(), 1, "{} must return exactly one id", $sql);
        ids.remove(0)
    }};
}

/// Confines the paths the batch diagnostics resolve to the test's own `TempDir`.
///
/// `perform_batch_health_check` calls `resolve_effective_download_paths`, which reads
/// `folder_settings.base_folder`; when that is empty it falls back to
/// `default_download_path()`, whose `ensure_writable_dir` does `create_dir_all` and
/// writes a probe file on the first candidate that answers, today `~/Audio/Syncify` or
/// `~/Music/Syncify` of the real user. The suite then depends on the host filesystem
/// and leaves directories behind in the home (SYNC-AUD-061).
async fn seed_paths_inside(db: &SqlitePool, library_root: &Path, staging_root: &Path) {
    let library = library_root.to_string_lossy().into_owned();
    let staging = staging_root.to_string_lossy().into_owned();

    let updated = sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(&library)
        .execute(db)
        .await
        .expect("folder_settings must be seedable");
    assert_eq!(
        updated.rows_affected(),
        1,
        "folder_settings must hold its singleton row for the test to be hermetic"
    );

    for (key, value) in [("dl_download_path", &library), ("dl_temp_dir", &staging)] {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .unwrap_or_else(|e| panic!("settings.{} must be seedable: {}", key, e));
    }
}

/// Runs one full batch diagnostic under a deadline (SYNC-AUD-060).
async fn health_check(
    db: &SqlitePool,
    staging_dir: &Path,
    worker_state: &DownloadWorkerState,
) -> BatchHealthReport {
    timeout(
        HEALTH_DEADLINE,
        perform_batch_health_check(db, Some(staging_dir), Some(worker_state)),
    )
    .await
    .unwrap_or_else(|_| {
        panic!(
            "perform_batch_health_check did not answer within {:?}; a pooled connection \
             is most likely holding an open write transaction",
            HEALTH_DEADLINE
        )
    })
    .expect("perform_batch_health_check must succeed")
}

/// Asserts that a path the product resolved for itself stays inside the `TempDir`.
fn assert_inside_temp(root: &Path, resolved: &str, label: &str) {
    let path = Path::new(resolved);
    assert!(
        path.starts_with(root),
        "{} escaped the TempDir: {} (TempDir is {})",
        label,
        path.display(),
        root.display()
    );
}

/// Create an in-memory SQLite database initialized with all standard migrations
///
/// The pool is one connection and has the prepared-statement cache disabled. Both
/// are load-bearing, and the reason is the real cause of the hang this suite had
/// (SYNC-AUD-060), which no deadline can fix:
///
/// 1. SQLite commits an implicit write transaction when the statement that opened it
///    is **reset or finalized**, not when it reaches `SQLITE_DONE`. sqlx only resets a
///    *cached* statement when the same SQL runs again on that connection, and it
///    finalizes it when the cache evicts it. So any write statement that is never
///    executed twice on the same connection keeps its table locked for the rest of the
///    test. Draining with `fetch_all` does not change that, which is why the earlier
///    pass removed the deterministic hang but left it intermittent (1 run in 5 here).
/// 2. `sqlite::memory:` opens the pool in shared-cache mode, so the connection holding
///    that lock is not the only one that matters: any *other* connection meeting a
///    locked table gets `SQLITE_LOCKED_SHAREDCACHE`, and sqlx-sqlite answers it with
///    `sqlite3_unlock_notify`, parking the thread on a Condvar until the holder resets
///    or finalizes. For the holder, that moment may never come, so the wait is
///    unbounded: `PRAGMA integrity_check` parks forever with 0 % CPU and every thread
///    in `futex_wait`, and `--test-threads=1` cannot help because the deadlock lives
///    inside a single test.
///
/// Disabling the cache finalizes every statement the moment it finishes, so no write
///    transaction can outlive its statement, and the single connection means no second
///    connection can ever observe a lock. `PERFORMANCE_HINT` documents what that costs:
/// a handful of extra prepares on an in-memory database.
async fn create_test_db() -> SqlitePool {
    const PERFORMANCE_HINT: &str =
        "one connection and no statement cache: see the note on create_test_db";

    let options: SqliteConnectOptions = "sqlite::memory:"
        .parse()
        .expect("sqlite::memory: must be a valid connect string");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.statement_cache_capacity(0))
        .await
        .expect("Failed to connect to in-memory test DB");

    assert_eq!(
        pool.options().get_max_connections(),
        1,
        "{}",
        PERFORMANCE_HINT
    );

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    // Baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Baseline accounts
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_batch_health_check_detects_anomalies_and_staging_orphans() {
    let db = create_test_db().await;
    let temp_root = TempDir::new().unwrap();
    let base_music_dir = temp_root.path().join("Music");
    let staging_dir = temp_root.path().join(".staging");
    std::fs::create_dir_all(&base_music_dir).unwrap();
    std::fs::create_dir_all(&staging_dir).unwrap();

    // SYNC-AUD-061: without this the diagnostics resolve the library root through
    // default_download_path() and create it inside the real home of whoever runs the
    // suite, so the result depends on the host filesystem.
    seed_paths_inside(&db, &base_music_dir, &staging_dir).await;

    let worker_state = DownloadWorkerState::new(3);

    // Initial clean check
    let clean_report: BatchHealthReport = health_check(&db, &staging_dir, &worker_state).await;
    assert!(clean_report.healthy);
    assert_inside_temp(
        temp_root.path(),
        &clean_report.effective_download_path,
        "effective_download_path",
    );
    assert_inside_temp(
        temp_root.path(),
        &clean_report.effective_staging_path,
        "effective_staging_path",
    );

    // Anomaly 1: Staging orphan file left behind
    let orphan_file = staging_dir.join("orphan_chunk.part");
    std::fs::write(&orphan_file, b"corrupt partial chunk").unwrap();

    let orphan_report: BatchHealthReport = health_check(&db, &staging_dir, &worker_state).await;
    assert!(
        !orphan_report.healthy,
        "Must report unhealthy when orphan is in staging"
    );
    assert_eq!(orphan_report.staging_orphans_count, 1);
    assert!(orphan_report.staging_orphans_bytes > 0);
    assert!(orphan_report
        .issues
        .iter()
        .any(|i: &String| i.contains("Staging directory contains 1 orphan")));

    // Cleanup orphan
    std::fs::remove_file(&orphan_file).unwrap();

    // Anomaly 2: Download row points to non-existent file on disk
    // SYNC-AUD-060: this INSERT ... RETURNING read with `fetch_one` is what deadlocked
    // the suite. Stopping at the first row leaves the implicit write transaction open
    // on that pooled connection, and the following integrity check parks forever on the
    // unlock-notify Condvar of another connection of the same shared in-memory cache.
    let tid: i64 = insert_returning_id!(
        &db,
        "INSERT INTO tracks (title) VALUES ('Ghost Track') RETURNING id"
    );
    timeout(
        DB_DEADLINE,
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate, file_size_bytes) VALUES (?, 'C:/NonExistent/ghost.flac', 'FLAC', 16, 44100, 5000)"
        )
        .bind(tid)
        .execute(&db),
    )
    .await
    .unwrap_or_else(|_| panic!("ghost download insert exceeded {:?}", DB_DEADLINE))
    .unwrap_or_else(|e| panic!("ghost download insert failed: {}", e));

    let missing_report: BatchHealthReport = health_check(&db, &staging_dir, &worker_state).await;
    assert!(
        !missing_report.healthy,
        "Must report unhealthy when downloaded track is missing on disk"
    );
    assert_eq!(missing_report.downloads_missing_on_disk, 1);
    assert!(missing_report
        .issues
        .iter()
        .any(|i: &String| i.contains("missing from filesystem")));
}
