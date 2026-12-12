//! #660 F15/F16 — `enqueue_downloads` (pistas) crea un job `running`. Si ninguna pista
//! entra en la cola, el job debe cerrar en cuanto termina el encolado; antes
//! se quedaba `running` para siempre porque nadie lo refrescaba.

use syncify_tauri_lib::commands::{perform_enqueue_library_tracks, playlist_id_for_download_job};

#[tokio::test]
async fn un_job_sin_filas_encoladas_no_queda_running() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let job_id = perform_enqueue_library_tracks(
        &db,
        vec![987_654_321],
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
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

/// #874 — el job de una playlist recuerda su playlist (sin perder el resto del
/// filtro) para que, al cerrarse, el watcher pueda escribir su .m3u8.
#[tokio::test]
async fn el_job_de_playlist_guarda_su_playlist_en_el_filtro() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let job_id = perform_enqueue_library_tracks(
        &db,
        vec![987_654_321],
        None,
        None,
        None,
        None,
        None,
        Some("playlist".to_string()),
        Some(7),
    )
    .await
    .expect("el job se crea aunque la pista no exista")
    .job_id;

    let (kind, filter_json): (String, Option<String>) =
        sqlx::query_as("SELECT kind, filter_json FROM download_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(kind, "playlist");
    let filter: serde_json::Value = serde_json::from_str(&filter_json.expect("filtro")).unwrap();
    assert_eq!(filter["playlistId"], 7);
    assert_eq!(filter["trackIds"], serde_json::json!([987_654_321]));

    assert_eq!(
        playlist_id_for_download_job(&db, job_id).await.unwrap(),
        Some(7)
    );
}

/// #874 — sin `playlist_id` el filtro queda como lo dejó el encolado.
#[tokio::test]
async fn un_job_sin_playlist_no_se_asocia_a_ninguna() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let job_id = perform_enqueue_library_tracks(
        &db,
        vec![987_654_321],
        None,
        None,
        None,
        None,
        None,
        Some("playlist".to_string()),
        None,
    )
    .await
    .expect("el job se crea aunque la pista no exista")
    .job_id;

    assert_eq!(
        playlist_id_for_download_job(&db, job_id).await.unwrap(),
        None
    );
}
