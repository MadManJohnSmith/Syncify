//! #736 / #737 — «Completed» muestra la calidad y la fuente del fichero
//! entregado, no las de la petición.
//! #738 — un job sin trabajo pendiente se cierra, lo haya vigilado alguien o no.

use std::path::Path;

use syncify_tauri_lib::commands::queue::perform_get_queue;
use syncify_tauri_lib::db::test_migrated_memory_pool;
use syncify_tauri_lib::download::jobs;
use syncify_tauri_lib::download::progress::DownloadResult;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use tempfile::TempDir;

/// FLAC sintético con STREAMINFO 44,1 kHz estéreo y `bits` de profundidad.
fn write_flac(path: &Path, bits: u8) {
    let mut bytes = b"fLaC".to_vec();
    bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    let mut streaminfo = [0u8; 34];
    streaminfo[0..2].copy_from_slice(&4096u16.to_be_bytes());
    streaminfo[2..4].copy_from_slice(&4096u16.to_be_bytes());
    let packed: u64 = (44_100u64 << 44) | (1u64 << 41) | (u64::from(bits - 1) << 36) | 44_100;
    streaminfo[10..18].copy_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&streaminfo);
    bytes.extend_from_slice(&[0xFF, 0xF8, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00]);
    std::fs::write(path, bytes).unwrap();
}

async fn seed_track(pool: &sqlx::SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed_job(pool: &sqlx::SqlitePool, requested: i64, skipped: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO download_jobs (kind, status, requested_count, skipped_count) \
         VALUES ('single', 'running', ?, ?) RETURNING id",
    )
    .bind(requested)
    .bind(skipped)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_row(pool: &sqlx::SqlitePool, job_id: Option<i64>, status: &str) -> (i64, i64) {
    let track_id = seed_track(pool, status).await;
    let queue_id = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, job_id) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(track_id)
    .bind(status)
    .bind(job_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (queue_id, track_id)
}

async fn completed_rows(pool: &sqlx::SqlitePool) -> Vec<serde_json::Value> {
    perform_get_queue(pool, Some("complete".into()), None, None, Some(true))
        .await
        .unwrap()
        .iter()
        .map(|item| serde_json::to_value(item).unwrap())
        .collect()
}

#[tokio::test]
async fn completed_row_reports_the_delivered_file_and_its_provider() {
    let pool = test_migrated_memory_pool().await;
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("delivered.flac");
    write_flac(&file, 24);
    // Fila de job: sin `service_name`, como las encola `create_download_job`.
    let (queue_id, _) = seed_row(&pool, None, "downloading").await;
    sqlx::query("UPDATE download_queue SET requested_quality = 'lossless' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    // El proveedor anuncia 16/44.1; el fichero es de 24 bits.
    let result = DownloadResult {
        file_path: file.to_string_lossy().to_string(),
        bit_depth: 16,
        sample_rate: 44_100,
        service: "qobuz".into(),
        effective_service: Some("qobuz".into()),
        ..Default::default()
    };
    worker.mark_complete(queue_id, &result).await;

    let row = completed_rows(&pool).await.remove(0);
    assert_eq!(row["effective_quality"], "FLAC 24-bit / 44.1kHz");
    assert_eq!(row["bit_depth"], 24);
    assert_eq!(row["sample_rate"], 44_100);
    assert_eq!(row["file_format"], "FLAC");
    assert_eq!(row["effective_service"], "qobuz");
}

/// La recuperación tras un cierre marca `complete` sin reescribir la fila: la
/// calidad y la fuente salen entonces del libro de entregas.
#[tokio::test]
async fn recovered_row_takes_quality_and_provider_from_the_ledger() {
    let pool = test_migrated_memory_pool().await;
    let (queue_id, track_id) = seed_row(&pool, None, "complete").await;
    sqlx::query("UPDATE download_queue SET effective_quality = 'HI_RES_LOSSLESS' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, bit_depth, sample_rate) \
         VALUES (?, (SELECT id FROM services WHERE name = 'tidal'), '/fixture/a.flac', 'FLAC', 24, 96000)",
    )
    .bind(track_id)
    .execute(&pool)
    .await
    .unwrap();

    let row = completed_rows(&pool).await.remove(0);
    assert_eq!(row["bit_depth"], 24);
    assert_eq!(row["sample_rate"], 96_000);
    assert_eq!(row["effective_service"], "tidal");
}

#[tokio::test]
async fn a_single_job_skipped_for_no_provider_closes_as_completed() {
    let pool = test_migrated_memory_pool().await;
    let job_id = seed_job(&pool, 1, 1).await;
    let (queue_id, _) = seed_row(&pool, Some(job_id), "cancelled").await;
    sqlx::query("UPDATE download_queue SET failure_class = 'no_provider' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    let job = jobs::refresh_job_status(&pool, job_id, None)
        .await
        .unwrap()
        .unwrap();
    let event = jobs::progress_snapshot(&pool, job_id)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(job.status, "completed");
    assert_eq!((event.skipped, event.cancelled), (1, 0));
}

/// Jobs que quedaron `running` en un proceso anterior: se reconcilian al
/// arrancar, sin esperar a ningún vigilante.
#[tokio::test]
async fn startup_closes_jobs_left_running_by_a_previous_process() {
    let pool = test_migrated_memory_pool().await;
    let delivered = seed_job(&pool, 1, 0).await;
    seed_row(&pool, Some(delivered), "complete").await;
    let never_enqueued = seed_job(&pool, 0, 0).await;
    let pending = seed_job(&pool, 1, 0).await;
    seed_row(&pool, Some(pending), "queued").await;

    jobs::reconcile_running_jobs_at_startup(&pool)
        .await
        .unwrap();

    let status = |id| {
        let pool = pool.clone();
        async move { jobs::get_job(&pool, id).await.unwrap().status }
    };
    assert_eq!(status(delivered).await, "completed");
    assert_eq!(status(never_enqueued).await, "failed");
    assert_eq!(status(pending).await, "running");
    assert_eq!(jobs::running_job_ids(&pool).await.unwrap(), vec![pending]);
}
