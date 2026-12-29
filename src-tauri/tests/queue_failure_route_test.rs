//! #664 — un fallo permanente deja en la fila de cola la ruta intentada, y la
//! migración 0147 que la guarda aplica sobre el esquema anterior.

use syncify_tauri_lib::worker::{AttemptedRoute, DownloadWorker, DownloadWorkerState};

const NEW_VERSION: i64 = 147;

type Route = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

async fn route_of(pool: &sqlx::SqlitePool, queue_id: i64) -> Route {
    sqlx::query_as(
        "SELECT status, effective_service, effective_service_track_id, match_method,
                effective_release_id, effective_release_title
         FROM download_queue WHERE id = ?",
    )
    .bind(queue_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn downloading_row(pool: &sqlx::SqlitePool) -> i64 {
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Number 1') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status) VALUES (?, 'downloading') RETURNING id",
    )
    .bind(track_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_permanent_failure_keeps_the_attempted_route_on_the_row() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let queue_id = downloading_row(&pool).await;

    let route = AttemptedRoute {
        effective_service: Some("tidal".to_string()),
        effective_service_track_id: Some("123".to_string()),
        match_method: Some("catalog_search".to_string()),
        release_id: Some("456".to_string()),
        release_title: Some("Supernature".to_string()),
    };
    worker
        .mark_permanent_failure_with_route(
            queue_id,
            "failed",
            "DeliveryVerificationFailed: x",
            &route,
        )
        .await;

    let some = |v: &str| Some(v.to_string());
    assert_eq!(
        route_of(&pool, queue_id).await,
        (
            "failed".to_string(),
            some("tidal"),
            some("123"),
            some("catalog_search"),
            some("456"),
            some("Supernature"),
        )
    );

    // Un fallo posterior sin ruta conocida no borra la anterior.
    sqlx::query("UPDATE download_queue SET status = 'downloading' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    worker
        .mark_permanent_failure(queue_id, "failed", "RequiresAuth: x")
        .await;
    assert_eq!(route_of(&pool, queue_id).await.2, some("123"));
}

/// Un identificador que contiene «401» o «403» no es una respuesta del servicio:
/// tomarlo por una negaba la cuenta durante una hora.
#[tokio::test]
async fn only_an_auth_status_blames_the_account() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    for (error, expected) in [
        ("Track 142401376 has no stream, file 40312", None),
        ("HTTP 401 Unauthorized", Some("RequiresAuth")),
        ("status 403", Some("RequiresAuth")),
    ] {
        let queue_id = downloading_row(&pool).await;
        worker
            .mark_permanent_failure(queue_id, "failed", error)
            .await;
        let decision: Option<String> =
            sqlx::query_scalar("SELECT quality_decision FROM download_queue WHERE id = ?")
                .bind(queue_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(decision.as_deref(), expected, "{error}");
    }
}

/// Mina de AGENTS: una BD recién migrada no demuestra el upgrade.
#[tokio::test]
async fn upgrading_adds_the_release_columns_and_keeps_the_row() {
    let pool = syncify_tauri_lib::db::test_memory_pool_through(Some(NEW_VERSION - 1), false).await;
    assert!(
        sqlx::query("SELECT effective_release_id FROM download_queue")
            .fetch_optional(&pool)
            .await
            .is_err(),
        "la columna no existe antes de 0147"
    );
    let queue_id = downloading_row(&pool).await;

    syncify_tauri_lib::db::run_test_migrations_through(&pool, Some(NEW_VERSION)).await;

    let row = route_of(&pool, queue_id).await;
    assert_eq!(row.0, "downloading");
    assert_eq!((row.4, row.5), (None, None));
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
}
