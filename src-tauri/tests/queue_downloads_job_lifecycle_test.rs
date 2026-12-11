//! #660 F15/F16 — `enqueue_downloads` (pistas) crea un job `running`. Si ninguna pista
//! entra en la cola, el job debe cerrar en cuanto termina el encolado; antes
//! se quedaba `running` para siempre porque nadie lo refrescaba.

use syncify_tauri_lib::commands::perform_enqueue_library_tracks;

#[tokio::test]
async fn un_job_sin_filas_encoladas_no_queda_running() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let job_id =
        perform_enqueue_library_tracks(&db, vec![987_654_321], None, None, None, None, None, None)
            .await
            .expect("el job se crea aunque la pista no exista")
            .job_id;

    let (status, requested, skipped): (String, i64, i64) = sqlx::query_as(
        "SELECT status, requested_count, skipped_count FROM download_jobs WHERE id = ?",
    )
    .bind(job_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE job_id = ?")
        .bind(job_id)
        .fetch_one(&db)
        .await
        .unwrap();

    assert_eq!((requested, skipped, rows), (1, 1, 0));
    assert_ne!(status, "running", "nada que esperar: el job es terminal");
}
