//! Tests for exporting failed and skipped migration items to an RFC 4180 CSV report.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::migration::export_migration_unmatched_csv_core_with_bases;

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");
    pool
}

async fn seed_job(pool: &SqlitePool, job_id: &str) {
    sqlx::query(
        "INSERT INTO migration_jobs (id, source_service, destination_service, options, status) \
         VALUES (?, 'spotify', 'qobuz', '{}', 'completed')",
    )
    .bind(job_id)
    .execute(pool)
    .await
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
async fn seed_item(
    pool: &SqlitePool,
    job_id: &str,
    source_track_id: &str,
    title: &str,
    artist: &str,
    album: Option<&str>,
    playlist: Option<&str>,
    kind: &str,
    status: &str,
    error_message: Option<&str>,
) {
    sqlx::query(
        r#"
        INSERT INTO migration_items (
            job_id, source_track_id, source_track_title, source_track_artist,
            source_track_album, source_playlist_name, kind, status, error_message
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(job_id)
    .bind(source_track_id)
    .bind(title)
    .bind(artist)
    .bind(album)
    .bind(playlist)
    .bind(kind)
    .bind(status)
    .bind(error_message)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn export_migration_unmatched_csv_filters_failed_and_skipped_with_rfc4180_quoting() {
    let db = setup_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let allowed = vec![dir.path().to_path_buf()];

    seed_job(&db, "job-export-1").await;
    seed_item(
        &db,
        "job-export-1",
        "sp-1",
        "Matched Song",
        "Good Artist",
        Some("Good Album"),
        Some("Favorites"),
        "track",
        "completed",
        None,
    )
    .await;
    seed_item(
        &db,
        "job-export-1",
        "sp-2",
        "Song, \"Live\"",
        "Band, Inc.",
        Some("Album \"Deluxe\""),
        Some("Road Trip"),
        "track",
        "failed",
        Some("Rate limit, retry \"later\""),
    )
    .await;
    seed_item(
        &db,
        "job-export-1",
        "sp-3",
        "=Dangerous Title",
        "+Artist",
        None,
        None,
        "album",
        "skipped",
        Some("No match found"),
    )
    .await;
    seed_item(
        &db,
        "job-export-1",
        "sp-4",
        "Still Pending",
        "Other",
        None,
        None,
        "track",
        "pending",
        None,
    )
    .await;

    let csv_path = dir.path().join("unmatched.csv");
    let res = export_migration_unmatched_csv_core_with_bases(
        &db,
        "job-export-1",
        csv_path.to_string_lossy().to_string(),
        allowed,
    )
    .await
    .expect("unmatched CSV export must succeed");

    assert_eq!(res.job_id, "job-export-1");
    assert_eq!(res.item_count, 2);
    assert_eq!(res.failed_count, 1);
    assert_eq!(res.skipped_count, 1);
    assert!(res.bytes_written > 0);

    let content = std::fs::read_to_string(&csv_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0],
        "status,kind,playlist,title,artist,album,source_track_id,error_message"
    );
    assert_eq!(
        lines[1],
        "failed,track,Road Trip,\"Song, \"\"Live\"\"\",\"Band, Inc.\",\"Album \"\"Deluxe\"\"\",sp-2,\"Rate limit, retry \"\"later\"\"\""
    );
    assert_eq!(
        lines[2],
        "skipped,album,,'=Dangerous Title,'+Artist,,sp-3,No match found"
    );
}

#[tokio::test]
async fn export_migration_unmatched_csv_rejects_empty_unmatched_and_disallowed_extension() {
    let db = setup_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let allowed = vec![dir.path().to_path_buf()];

    seed_job(&db, "job-clean").await;
    seed_item(
        &db,
        "job-clean",
        "sp-1",
        "Completed Track",
        "Artist",
        None,
        None,
        "track",
        "completed",
        None,
    )
    .await;

    // Zero failed/skipped items must fail without creating an empty file.
    let empty_path = dir.path().join("none.csv");
    let err = export_migration_unmatched_csv_core_with_bases(
        &db,
        "job-clean",
        empty_path.to_string_lossy().to_string(),
        allowed.clone(),
    )
    .await
    .expect_err("job with zero unmatched items must return an error");
    assert!(
        err.contains("no failed or skipped"),
        "unexpected error: {err}"
    );
    assert!(
        !empty_path.exists(),
        "must not create file when zero unmatched items"
    );

    // Disallowed extension must be rejected.
    seed_item(
        &db,
        "job-clean",
        "sp-2",
        "Failed Track",
        "Artist",
        None,
        None,
        "track",
        "failed",
        Some("timeout"),
    )
    .await;
    let bad_path = dir.path().join("report.txt");
    let ext_err = export_migration_unmatched_csv_core_with_bases(
        &db,
        "job-clean",
        bad_path.to_string_lossy().to_string(),
        allowed,
    )
    .await
    .expect_err("non-csv extension must be rejected");
    assert!(
        ext_err.contains("aren't allowed"),
        "unexpected extension error: {ext_err}"
    );
    assert!(
        !bad_path.exists(),
        "must not create file for disallowed extension"
    );
}
