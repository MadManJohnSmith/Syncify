//! QA de cierre de beta, WP-12 (Descargas): cola, historial e informe.
use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::enqueue::perform_requeue_cancelled;
use syncify_tauri_lib::commands::perform_enqueue_library_tracks;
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
    // ADR-0022: `failed` no pasa a `cancelled`; solo se le quita el reintento.
    assert_eq!(
        statuses,
        [
            (queued, "cancelled".to_string()),
            (retrying, "failed".to_string()),
            (failed, "failed".to_string()),
        ]
    );
    let scheduled: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE next_attempt_at IS NOT NULL")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(scheduled, 0);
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

#[tokio::test]
async fn d09_a_job_with_only_scheduled_retries_keeps_its_failed_count() {
    let db = database().await;
    let job: i64 = sqlx::query_scalar(
        "INSERT INTO download_jobs (kind, status, requested_count, failed_count) \
         VALUES ('selection', 'running', 1, 0) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let id = row(&db, "retrying", "failed", 50).await.0;
    sqlx::query(
        "UPDATE download_queue SET job_id = ?, next_attempt_at = datetime('now', '+1 hour') \
         WHERE id = ?",
    )
    .bind(job)
    .bind(id)
    .execute(&db)
    .await
    .unwrap();

    assert_eq!(
        perform_clear_download_queue(&db, Some("queued".into()))
            .await
            .unwrap(),
        1
    );

    let (status, failed): (String, i64) =
        sqlx::query_as("SELECT status, failed_count FROM download_jobs WHERE id = ?")
            .bind(job)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((status.as_str(), failed), ("failed", 1));
}

/// Una pista con fuente descargable en Qobuz.
async fn source_track(db: &SqlitePool, title: &str) -> i64 {
    sqlx::query(
        "INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) \
         VALUES (9, 2, 'Qobuz', 'test@example.invalid', 1)",
    )
    .execute(db)
    .await
    .unwrap();
    let track: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available) \
         VALUES (?, 2, ?, 'FLAC', 1)",
    )
    .bind(track)
    .bind(format!("qobuz-{track}"))
    .execute(db)
    .await
    .unwrap();
    track
}

async fn enqueue(db: &SqlitePool, ids: Vec<i64>, playlist: Option<i64>) -> i64 {
    perform_enqueue_library_tracks(
        db,
        ids,
        Some(70),
        None,
        None,
        Some(false),
        None,
        playlist.map(|_| "playlist".to_string()),
        playlist,
    )
    .await
    .unwrap()
    .job_id
}

async fn downloaded(db: &SqlitePool, track: i64, at: &str, path: &str) {
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate, downloaded_at) \
         VALUES (?, ?, 'FLAC', 24, 96000, datetime('now', ?))",
    )
    .bind(track)
    .bind(path)
    .bind(at)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn d07_the_real_enqueue_path_feeds_the_report_counters() {
    let db = database().await;
    let fresh = source_track(&db, "fresh").await;
    let owned = source_track(&db, "owned").await;
    // El preflight solo la da por descargada si el fichero existe.
    let file = tempfile::NamedTempFile::new().unwrap();
    downloaded(&db, owned, "-1 day", file.path().to_str().unwrap()).await;

    enqueue(&db, vec![fresh, owned], None).await;
    enqueue(&db, vec![fresh], None).await;

    let stats = perform_get_queue_stats(&db).await.unwrap();
    assert_eq!(stats["job_selected"], 3);
    assert_eq!(stats["job_eligible"], 1);
    assert_eq!(stats["deduplicated"], 2);

    // Limpiar la cola no deja los contadores en negativo: salen de los jobs.
    sqlx::query("DELETE FROM download_queue")
        .execute(&db)
        .await
        .unwrap();
    let stats = perform_get_queue_stats(&db).await.unwrap();
    assert_eq!(stats["job_selected"], 3);
    assert_eq!(stats["job_eligible"], 1);
}

#[tokio::test]
async fn d07_physical_files_skip_the_ones_marked_missing() {
    let db = database().await;
    for (title, missing) in [("here", false), ("gone", true)] {
        let track = source_track(&db, title).await;
        downloaded(&db, track, "-1 day", &format!("/nonexistent/{title}.flac")).await;
        if missing {
            sqlx::query(
                "UPDATE downloads SET missing_since = CURRENT_TIMESTAMP WHERE track_id = ?",
            )
            .bind(track)
            .execute(&db)
            .await
            .unwrap();
        }
    }
    let stats = perform_get_queue_stats(&db).await.unwrap();
    assert_eq!(stats["physical_files"], 1);
}

#[tokio::test]
async fn d09_queue_again_keeps_the_edition_options_and_playlist() {
    let db = database().await;
    let track = source_track(&db, "chosen").await;
    let job = enqueue(&db, vec![track], Some(7)).await;
    let old: i64 = sqlx::query_scalar("SELECT id FROM download_queue WHERE job_id = ?")
        .bind(job)
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE download_queue SET status = 'cancelled', service_track_id = 'edition-2', \
         target_title = 'Deluxe' WHERE id = ?",
    )
    .bind(old)
    .execute(&db)
    .await
    .unwrap();

    let new_job = perform_requeue_cancelled(&db, old).await.unwrap();

    let copy: (String, String, String, i64, i64) = sqlx::query_as(
        "SELECT status, service_track_id, target_title, allow_fallback, priority \
         FROM download_queue WHERE job_id = ?",
    )
    .bind(new_job)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        copy,
        ("queued".into(), "edition-2".into(), "Deluxe".into(), 0, 70)
    );
    assert_eq!(
        syncify_tauri_lib::commands::playlists::playlist_id_for_download_job(&db, new_job)
            .await
            .unwrap(),
        Some(7)
    );
    let again = perform_requeue_cancelled(&db, old).await.unwrap_err();
    assert!(again.starts_with("AlreadyQueued:"), "{again}");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_queue")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn d09_queue_again_allows_a_forced_redownload_but_not_a_delivered_track() {
    let db = database().await;
    // Re-descarga forzada cancelada: el fichero es anterior a la fila.
    let (forced, track) = row(&db, "forced", "cancelled", 60).await;
    downloaded(&db, track, "-1 day", "/nonexistent/forced.flac").await;
    perform_requeue_cancelled(&db, forced).await.unwrap();

    // Cancelada cuya pista se descargó después: ya está entregada.
    let (stale, track) = row(&db, "stale", "cancelled", 50).await;
    downloaded(&db, track, "+1 minute", "/nonexistent/stale.flac").await;
    let error = perform_requeue_cancelled(&db, stale).await.unwrap_err();
    assert!(error.starts_with("AlreadyDownloaded:"), "{error}");
}
