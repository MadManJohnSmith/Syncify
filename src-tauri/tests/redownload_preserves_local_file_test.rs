//! #563: una re-descarga fallida no puede olvidar el fichero local.
//!
//! `perform_force_redownload_tracks` conserva la fila de `downloads` y el
//! fichero anteriores hasta que la nueva entrega se promueva. Si el intento
//! falla o se cancela, la pista sigue teniendo su ruta local y se puede
//! reproducir. Antes del arreglo la fila se borraba al encolar, así que el
//! fichero quedaba huérfano y la app lo trataba como «no descargado».

use sqlx::sqlite::SqlitePool;
use std::path::PathBuf;
use std::sync::Arc;

use tempfile::TempDir;

use syncify_tauri_lib::commands::perform_force_redownload_tracks;
use syncify_tauri_lib::download::DownloadResult;
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use syncify_tauri_lib::AppState;

async fn setup() -> (AppState, SqlitePool, TempDir) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let temp_dir = TempDir::new().expect("tempdir");
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(temp_dir.path().to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(1),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    (state, pool, temp_dir)
}

async fn seed_downloaded_track(pool: &SqlitePool, path: &PathBuf) -> i64 {
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Re-download Artist') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Re-download Album') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Keep Me', ?, 'USRD10000001') RETURNING id",
    )
    .bind(album_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();
    let qobuz_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
         VALUES (?, ?, 'qobuz-keep-me', 'FLAC', 16, 44100, 90, 1)",
    )
    .bind(track_id)
    .bind(qobuz_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, bit_depth, sample_rate) \
         VALUES (?, ?, ?, 'FLAC', 16, 44100)",
    )
    .bind(track_id)
    .bind(qobuz_id)
    .bind(path.to_string_lossy().to_string())
    .execute(pool)
    .await
    .unwrap();
    track_id
}

/// Si la nueva descarga no llega a completarse, la fila y el fichero anteriores
/// siguen ahí: la pista continúa reproduciéndose desde el fichero local.
#[tokio::test]
async fn failed_redownload_keeps_previous_download_row_and_file() {
    let (state, pool, temp_dir) = setup().await;
    let old_path = temp_dir.path().join("1.flac");
    let contents = b"fLaC old local bytes";
    std::fs::write(&old_path, contents).unwrap();
    let track_id = seed_downloaded_track(&pool, &old_path).await;

    let requeued = perform_force_redownload_tracks(
        &state,
        vec![track_id],
        Some(50),
        Some("lossless".to_string()),
    )
    .await
    .expect("force redownload must enqueue");
    assert_eq!(requeued, 1);

    let (queued_path, status): (String, String) = sqlx::query_as(
        "SELECT d.file_path, q.status FROM downloads d \
         JOIN download_queue q ON q.track_id = d.track_id WHERE d.track_id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("the previous downloads row must survive the enqueue");
    assert_eq!(queued_path, old_path.to_string_lossy());
    assert_eq!(status, "queued");

    // El intento nuevo falla (sin red/credenciales): la fila sigue como estaba.
    sqlx::query("UPDATE download_queue SET status = 'cancelled', error_message = 'sin red' WHERE track_id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();

    let (survived_path,): (String,) =
        sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .expect("a cancelled re-download must not forget the local file");
    assert_eq!(survived_path, old_path.to_string_lossy());
    assert_eq!(std::fs::read(&old_path).unwrap(), contents);
}

/// La fila anterior solo se reemplaza cuando la entrega nueva se promueve; en
/// ese momento el fichero anterior se retira y el ledger apunta al nuevo.
#[tokio::test]
async fn promoted_redownload_replaces_previous_row_and_retires_old_file() {
    let (state, pool, temp_dir) = setup().await;
    let old_path = temp_dir.path().join("1.flac");
    std::fs::write(&old_path, b"fLaC old local bytes").unwrap();
    let track_id = seed_downloaded_track(&pool, &old_path).await;

    perform_force_redownload_tracks(
        &state,
        vec![track_id],
        Some(50),
        Some("lossless".to_string()),
    )
    .await
    .expect("force redownload must enqueue");

    let queue_id: i64 = sqlx::query_scalar(
        "SELECT id FROM download_queue WHERE track_id = ? AND status = 'queued'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE download_queue SET status = 'downloading' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    let new_path = temp_dir.path().join("1-new.flac");
    std::fs::write(&new_path, b"fLaC new local bytes").unwrap();
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let result = DownloadResult {
        file_path: new_path.to_string_lossy().to_string(),
        title: "Keep Me".to_string(),
        artist: "Re-download Artist".to_string(),
        service: "qobuz".to_string(),
        ..Default::default()
    };
    worker.mark_complete(queue_id, &result).await;

    let (promoted_path,): (String,) =
        sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(promoted_path, new_path.to_string_lossy());
    assert!(new_path.exists());
    assert!(
        !old_path.exists(),
        "el fichero anterior se retira al promover la entrega nueva"
    );
}

#[tokio::test]
async fn promoted_redownload_from_another_service_updates_the_source_service() {
    let (state, pool, temp_dir) = setup().await;
    let old_path = temp_dir.path().join("1.flac");
    std::fs::write(&old_path, b"fLaC old local bytes").unwrap();
    let track_id = seed_downloaded_track(&pool, &old_path).await;

    perform_force_redownload_tracks(
        &state,
        vec![track_id],
        Some(50),
        Some("lossless".to_string()),
    )
    .await
    .expect("force redownload must enqueue");

    let queue_id: i64 = sqlx::query_scalar(
        "SELECT id FROM download_queue WHERE track_id = ? AND status = 'queued'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE download_queue SET status = 'downloading' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    let new_path = temp_dir.path().join("1-new.flac");
    std::fs::write(&new_path, b"fLaC new local bytes").unwrap();
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let result = DownloadResult {
        file_path: new_path.to_string_lossy().to_string(),
        title: "Keep Me".to_string(),
        artist: "Re-download Artist".to_string(),
        service: "tidal".to_string(),
        ..Default::default()
    };
    worker.mark_complete(queue_id, &result).await;

    // Revisión de #594: la fila conservada pasa a identificar el servicio de
    // la entrega nueva (antes el borrado previo dejaba que el INSERT lo hiciera).
    let (source, tidal): (i64, i64) = sqlx::query_as(
        "SELECT d.source_service_id, (SELECT id FROM services WHERE name = 'tidal') \
         FROM downloads d WHERE d.track_id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        source, tidal,
        "source_service_id refleja el servicio que entregó"
    );
}
