//! QA de cierre de beta, WP-12 (Descargas): cola, historial e informe.
use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::queue::{
    annotate_blocked_rows, perform_audit_download_queue, perform_clear_download_queue,
    perform_get_queue_page, perform_get_queue_stats, perform_reorder_download_queue, QueuePage,
    RETRY_SCHEDULED,
};

async fn database() -> SqlitePool {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&db)
        .await
        .unwrap();
    db
}

/// Una fila de cola con su pista, en el orden en que se crea.
async fn row(db: &SqlitePool, title: &str, status: &str, priority: i64) -> (i64, i64) {
    let track: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position, service_name) \
         VALUES (?, ?, ?, ?, 'qobuz') RETURNING id",
    )
    .bind(track)
    .bind(status)
    .bind(priority)
    .bind(track)
    .fetch_one(db)
    .await
    .unwrap();
    (id, track)
}

async fn titles(db: &SqlitePool, page: QueuePage) -> Vec<String> {
    perform_get_queue_page(db, page)
        .await
        .unwrap()
        .into_iter()
        .map(|item| item.title.unwrap_or_default())
        .collect()
}

fn newest(status: &str, before_id: Option<i64>) -> QueuePage {
    QueuePage {
        status_filter: Some(status.into()),
        limit: Some(2),
        before_id,
        newest_first: true,
        ..QueuePage::default()
    }
}

#[tokio::test]
async fn d02_history_pages_from_the_newest_row_down() {
    let db = database().await;
    let mut ids = Vec::new();
    for title in ["one", "two", "three"] {
        ids.push(row(&db, title, "complete", 50).await.0);
    }

    assert_eq!(
        titles(&db, newest("complete", None)).await,
        ["three", "two"]
    );
    assert_eq!(titles(&db, newest("complete", Some(ids[1]))).await, ["one"]);
}

#[tokio::test]
async fn d31_search_reaches_rows_outside_the_loaded_page() {
    let db = database().await;
    row(&db, "Needle in the back", "complete", 50).await;
    for title in ["a", "b", "c"] {
        row(&db, title, "complete", 50).await;
    }

    let found = titles(
        &db,
        QueuePage {
            search: Some("needle".into()),
            newest_first: true,
            ..QueuePage::default()
        },
    )
    .await;

    assert_eq!(found, ["Needle in the back"]);
}

#[tokio::test]
async fn d13_a_drag_across_priorities_stays_where_it_was_dropped() {
    let db = database().await;
    let favorite = row(&db, "favorite", "queued", 60).await.0;
    let normal = row(&db, "normal", "queued", 50).await.0;

    perform_reorder_download_queue(&db, &[normal, favorite])
        .await
        .unwrap();

    let queued = QueuePage {
        status_filter: Some("queued".into()),
        ..QueuePage::default()
    };
    assert_eq!(titles(&db, queued).await, ["normal", "favorite"]);
}

#[tokio::test]
async fn d09_cancel_queued_keeps_the_rows_as_cancelled() {
    let db = database().await;
    let job: i64 = sqlx::query_scalar(
        "INSERT INTO download_jobs (kind, requested_count) VALUES ('selection', 2) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let queued = row(&db, "queued", "queued", 50).await.0;
    let retrying = row(&db, "retrying", "failed", 50).await.0;
    let failed = row(&db, "failed", "failed", 50).await.0;
    sqlx::query("UPDATE download_queue SET job_id = ? WHERE id = ?")
        .bind(job)
        .bind(queued)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE download_queue SET next_attempt_at = datetime('now', '+1 hour') WHERE id = ?",
    )
    .bind(retrying)
    .execute(&db)
    .await
    .unwrap();

    let cancelled = perform_clear_download_queue(&db, Some("queued".into()))
        .await
        .unwrap();

    assert_eq!(cancelled, 2);
    let statuses: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, status FROM download_queue ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        statuses,
        [
            (queued, "cancelled".to_string()),
            (retrying, "cancelled".to_string()),
            (failed, "failed".to_string()),
        ]
    );
    let job_status: String = sqlx::query_scalar("SELECT status FROM download_jobs WHERE id = ?")
        .bind(job)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(job_status, "cancelled");
}

#[tokio::test]
async fn d04_a_row_the_worker_will_not_claim_says_why() {
    let db = database().await;
    row(&db, "waiting", "queued", 50).await;
    let read = || async {
        perform_get_queue_page(&db, QueuePage::default())
            .await
            .unwrap()
    };

    let mut items = read().await;
    annotate_blocked_rows(&db, &mut items, &["qobuz".to_string()])
        .await
        .unwrap();
    assert_eq!(items[0].blocked_reason.as_deref(), Some("provider_down"));

    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, state, credentials_invalid) \
         VALUES (2, 'Q', 'q@example.invalid', 1, 'enabled', 1)",
    )
    .execute(&db)
    .await
    .unwrap();
    let mut items = read().await;
    annotate_blocked_rows(&db, &mut items, &[]).await.unwrap();
    assert_eq!(items[0].blocked_reason.as_deref(), Some("auth"));
}

#[tokio::test]
async fn d07_d17_stats_count_retries_and_duplicates_from_the_database() {
    let db = database().await;
    let retrying = row(&db, "retrying", "failed", 50).await.0;
    row(&db, "failed", "failed", 50).await;
    sqlx::query(
        "UPDATE download_queue SET next_attempt_at = datetime('now', '+1 hour') WHERE id = ?",
    )
    .bind(retrying)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO download_jobs (kind, skip_breakdown_json) \
         VALUES ('selection', '{\"already_queued\": 2, \"duplicate_input\": 1}')",
    )
    .execute(&db)
    .await
    .unwrap();

    let stats = perform_get_queue_stats(&db).await.unwrap();

    assert_eq!(stats["deduplicated"], 3);
    assert_eq!(stats["retry_scheduled"], 1);
    assert_eq!(stats["failure_classes"]["unknown"], 1);
    let scheduled = QueuePage {
        status_filter: Some(RETRY_SCHEDULED.into()),
        ..QueuePage::default()
    };
    assert_eq!(titles(&db, scheduled).await, ["retrying"]);
}

#[tokio::test]
async fn d07_d29_report_counts_the_files_on_disk_and_flags_the_missing_one() {
    let db = database().await;
    let library = tempfile::tempdir().unwrap();
    let album = library.path().join("Album");
    std::fs::create_dir(&album).unwrap();
    for name in ["01.flac", "01.lrc", "02.flac", "cover.jpg", "booklet.pdf"] {
        std::fs::write(album.join(name), b"x").unwrap();
    }
    for file in ["01.flac", "02.flac", "gone.flac"] {
        let (_, track) = row(&db, file, "complete", 50).await;
        sqlx::query("INSERT INTO downloads (track_id, file_path, source_service_id, file_format) VALUES (?, ?, 2, 'FLAC')")
            .bind(track)
            .bind(album.join(file).to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE downloads SET missing_since = CURRENT_TIMESTAMP WHERE file_path LIKE '%gone.flac'",
    )
    .execute(&db)
    .await
    .unwrap();

    let report = perform_audit_download_queue(&db).await.unwrap();
    assert_eq!(
        (
            report.audio_files,
            report.lrc_files,
            report.cover_files,
            report.booklet_files
        ),
        (2, 1, 1, 1)
    );

    let rows = perform_get_queue_page(&db, QueuePage::default())
        .await
        .unwrap();
    let missing: Vec<bool> = rows.iter().map(|r| r.missing_since.is_some()).collect();
    assert_eq!(missing, [false, false, true]);
}
