//! #586: la entrega de una descarga no lee ficheros en el hilo del runtime.
//!
//! Hermano de `recovery_responsiveness_test.rs` para el camino de éxito:
//! etiquetar, inspeccionar y describir el manifiesto leían la entrega con
//! `std::fs` dentro de un `async fn`. Aquí el pool de blocking tiene un solo
//! hilo y está ocupado: el trabajo que pasa por él espera a que se libere; el
//! que corre inline en el runtime termina igual, y eso es el fallo.

use std::future::Future;
use std::time::Duration;

use syncify_flac_writer::{FlacMetadata, TagWriteOptions};
use syncify_tauri_lib::download::{file_io, DownloadOrchestrator, DownloadRequest, DownloadResult};
use syncify_tauri_lib::services::ManifestWriter;

const WAIT: Duration = Duration::from_millis(300);

fn runtime_with_one_blocking_thread() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .expect("runtime")
}

/// Sondea `work` con el pool ocupado, corre `while_waiting` y libera el pool.
async fn finish_after_the_pool_frees<T>(
    work: impl Future<Output = T>,
    while_waiting: impl FnOnce(),
) -> T {
    let (free_pool, pool_is_free) = std::sync::mpsc::channel::<()>();
    let (occupied, is_occupied) = tokio::sync::oneshot::channel();
    let occupant = tokio::task::spawn_blocking(move || {
        let _ = occupied.send(());
        let _ = pool_is_free.recv();
    });
    is_occupied.await.expect("the blocking thread is taken");

    tokio::pin!(work);
    assert!(
        tokio::time::timeout(WAIT, work.as_mut()).await.is_err(),
        "the work finished without the blocking pool: it ran on the runtime thread"
    );
    while_waiting();
    free_pool.send(()).expect("the occupant is waiting");
    let result = work.await;
    occupant.await.expect("occupant");
    result
}

#[test]
fn tagging_leaves_the_runtime_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.flac");
    std::fs::write(&path, b"not audio").unwrap();
    let options = TagWriteOptions {
        preserve_custom_tags: false,
    };
    let result = runtime_with_one_blocking_thread().block_on(finish_after_the_pool_frees(
        file_io::tag_flac(&path, FlacMetadata::default(), options),
        || {},
    ));
    assert!(result.is_err(), "a file that is not FLAC cannot be tagged");
}

#[test]
fn quality_reconciliation_leaves_the_runtime_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.flac");
    std::fs::write(&path, b"not audio").unwrap();
    let mut delivery = DownloadResult {
        file_path: path.to_string_lossy().into_owned(),
        service: "qobuz".to_string(),
        bit_depth: 16,
        sample_rate: 44_100,
        ..Default::default()
    };
    let request = DownloadRequest {
        quality: "lossless".to_string(),
        ..Default::default()
    };
    runtime_with_one_blocking_thread().block_on(finish_after_the_pool_frees(
        DownloadOrchestrator::reconcile_physical_audio_quality(&mut delivery, &request),
        || {},
    ));
    assert!(delivery.quality_decision.is_some());
}

/// El manifiesto también escribe su JSON por el pool, así que esperar no basta:
/// el fichero se borra durante la espera y solo una lectura hecha antes de
/// tiempo, en el hilo del runtime, llegaría a verlo.
#[test]
fn the_manifest_reads_deliveries_off_the_runtime_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.flac");
    std::fs::write(&path, b"not audio").unwrap();

    let manifest = runtime_with_one_blocking_thread().block_on(async {
        let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
            .execute(&db)
            .await
            .expect("track");
        sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (1, 'complete')")
            .execute(&db)
            .await
            .expect("queue row");
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
            .bind(path.to_string_lossy().into_owned())
            .execute(&db)
            .await
            .expect("download row");
        finish_after_the_pool_frees(
            ManifestWriter::generate_and_save_manifest(&db, dir.path()),
            || std::fs::remove_file(&path).expect("remove the delivery"),
        )
        .await
        .expect("manifest")
    });

    assert_eq!(manifest.total_succeeded, 1);
    assert!(
        manifest.entries[0].created_artifacts.is_empty(),
        "the delivery was read before the blocking pool was free"
    );
}
