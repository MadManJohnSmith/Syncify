//! #660: una descarga que falla nunca deja su fila en `downloading`, y lo que
//! no se pudo guardar junto al audio queda en la fila.

use std::time::Duration;

use sqlx::SqlitePool;
use syncify_tauri_lib::download::DownloadResult;
use syncify_tauri_lib::worker::{CompletionOutcome, DownloadWorker, DownloadWorkerState};

#[derive(Debug, sqlx::FromRow)]
struct Row {
    status: String,
    last_error: Option<String>,
    next_attempt_at: Option<String>,
    decision_reason: Option<String>,
    failure_class: Option<String>,
}

async fn row(db: &SqlitePool, id: i64) -> Row {
    sqlx::query_as(
        "SELECT status, last_error, next_attempt_at, decision_reason, failure_class FROM download_queue WHERE id = ?",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .expect("queue row")
}

async fn enqueue(db: &SqlitePool, title: &str, status: &str) -> (i64, i64) {
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .expect("track");
    let queue_id = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status) VALUES (?, ?) RETURNING id",
    )
    .bind(track_id)
    .bind(status)
    .fetch_one(db)
    .await
    .expect("queue row");
    (queue_id, track_id)
}

fn delivery(dir: &tempfile::TempDir) -> DownloadResult {
    let path = dir.path().join("song.flac");
    std::fs::write(&path, b"delivered").unwrap();
    DownloadResult {
        file_path: path.to_string_lossy().into_owned(),
        service: "qobuz".to_string(),
        bit_depth: 16,
        sample_rate: 44_100,
        ..Default::default()
    }
}

fn worker(db: &SqlitePool) -> DownloadWorker {
    DownloadWorker::new(db.clone(), DownloadWorkerState::new(1))
}

/// F12
#[tokio::test]
async fn a_download_that_panics_fails_its_row_and_the_queue_goes_on() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("UPDATE sync_settings SET rate_limit_delay_ms = 0 WHERE id = 1")
        .execute(&db)
        .await
        .unwrap();
    let (panics, track_id) = enqueue(&db, "Panics", "queued").await;
    let (next, _) = enqueue(&db, "Next", "queued").await;
    sqlx::query(
        "INSERT INTO operation_journal (operation_id, operation_type, entity_id, track_id, phase, status) \
         VALUES ('op-1', 'download_qobuz', ?, ?, 'transfer', 'checkpointed')",
    )
    .bind(panics.to_string())
    .bind(track_id)
    .execute(&db)
    .await
    .expect("open journal entry");

    let queue = worker(&db);
    let pool = db.clone();
    let dispatch = tokio::spawn(async move {
        queue
            .run_dispatch_loop(move |_, queue_id, _, _, _| {
                let db = pool.clone();
                async move {
                    assert!(queue_id != panics, "slice out of range");
                    sqlx::query("UPDATE download_queue SET status = 'complete' WHERE id = ?")
                        .bind(queue_id)
                        .execute(&db)
                        .await
                        .unwrap();
                }
            })
            .await;
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while row(&db, next).await.status != "complete" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the next download runs");
    dispatch.abort();

    let failed = row(&db, panics).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(
        failed.last_error.as_deref(),
        Some("The download stopped because of an internal error: slice out of range")
    );
    assert_eq!(failed.failure_class.as_deref(), Some("internal_error"));
    assert_eq!(failed.next_attempt_at, None, "a panic is not retried alone");
    let journal: String =
        sqlx::query_scalar("SELECT status FROM operation_journal WHERE operation_id = 'op-1'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        journal, "failed_terminal",
        "the next start must not requeue it"
    );
}

/// F8: la fila se lee mal (un texto donde va el contador), pero se puede cerrar.
#[tokio::test]
async fn a_failure_is_recorded_even_when_the_row_cannot_be_read() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (id, _) = enqueue(&db, "Unreadable", "downloading").await;
    sqlx::query("UPDATE download_queue SET retry_count = 'x' WHERE id = ?")
        .bind(id)
        .execute(&db)
        .await
        .expect("unreadable counter");

    worker(&db)
        .mark_failed(id, "connection reset by peer")
        .await;

    let failed = row(&db, id).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(
        failed.last_error.as_deref(),
        Some("connection reset by peer")
    );
    assert_eq!(failed.next_attempt_at, None);
}

/// Hermano de F8 en el camino de éxito.
#[tokio::test]
async fn a_delivery_the_database_rejects_is_not_reported_as_complete() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (id, _) = enqueue(&db, "Unrecorded", "downloading").await;
    sqlx::query(
        "CREATE TRIGGER reject_completion BEFORE UPDATE ON download_queue \
         WHEN NEW.status = 'complete' BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END",
    )
    .execute(&db)
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();

    let outcome = worker(&db).mark_complete(id, &delivery(&dir)).await;

    let CompletionOutcome::Unrecorded(message) = outcome else {
        panic!("unexpected outcome: {outcome:?}");
    };
    assert!(message.contains("disk I/O error"), "{message}");
    let failed = row(&db, id).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.last_error, Some(message));
    assert_eq!(failed.failure_class.as_deref(), Some("database_failed"));
}

/// #891: sin su fila en la biblioteca, la descarga no está completa.
#[tokio::test]
async fn a_delivery_missing_from_the_library_is_not_complete() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (id, track_id) = enqueue(&db, "No ledger", "downloading").await;
    sqlx::query(
        "CREATE TRIGGER reject_ledger BEFORE INSERT ON downloads \
         BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END",
    )
    .execute(&db)
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();

    let outcome = worker(&db).mark_complete(id, &delivery(&dir)).await;

    assert!(
        matches!(outcome, CompletionOutcome::Unrecorded(_)),
        "{outcome:?}"
    );
    let failed = row(&db, id).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.failure_class.as_deref(), Some("database_failed"));
    let recorded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(recorded, 0);
}

/// #891: la ruta entregada estaba apuntada a otra pista; su fichero ya no es ese.
#[tokio::test]
async fn a_delivery_takes_over_a_path_recorded_for_another_track() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (_, other) = enqueue(&db, "Former owner", "complete").await;
    let (id, track_id) = enqueue(&db, "New owner", "downloading").await;
    let dir = tempfile::tempdir().unwrap();
    let result = delivery(&dir);
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
        .bind(other)
        .bind(&result.file_path)
        .execute(&db)
        .await
        .unwrap();

    let outcome = worker(&db).mark_complete(id, &result).await;

    assert_eq!(outcome, CompletionOutcome::Completed);
    assert_eq!(row(&db, id).await.status, "complete");
    let owners: Vec<i64> = sqlx::query_scalar("SELECT track_id FROM downloads WHERE file_path = ?")
        .bind(&result.file_path)
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(owners, [track_id]);
}

/// #891: el esquema solo admite 16, 24 y 32 bits; un FLAC de 20 no se pierde.
#[tokio::test]
async fn an_unusual_bit_depth_still_reaches_the_library() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (id, track_id) = enqueue(&db, "20 bit", "downloading").await;
    let dir = tempfile::tempdir().unwrap();
    let result = DownloadResult {
        bit_depth: 20,
        ..delivery(&dir)
    };

    let outcome = worker(&db).mark_complete(id, &result).await;

    assert_eq!(outcome, CompletionOutcome::Completed);
    let depth: Option<i64> =
        sqlx::query_scalar("SELECT bit_depth FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(depth, None);
}

/// F4: lo que faltó queda en el detalle de la fila entregada.
#[tokio::test]
async fn a_delivery_keeps_what_could_not_be_saved_next_to_it() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (id, _) = enqueue(&db, "No cover", "downloading").await;
    let dir = tempfile::tempdir().unwrap();
    let missing = "cover.jpg could not be saved next to the track: Permission denied (os error 13)";
    let result = DownloadResult {
        unsaved_files: vec![missing.to_string()],
        ..delivery(&dir)
    };

    worker(&db).mark_complete(id, &result).await;

    let complete = row(&db, id).await;
    assert_eq!(complete.status, "complete");
    assert_eq!(complete.decision_reason.as_deref(), Some(missing));
}
