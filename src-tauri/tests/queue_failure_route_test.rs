//! #664 — un fallo permanente deja en la fila de cola la ruta intentada, y la
//! migración 0147 que la guarda aplica sobre el esquema anterior.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::worker::{AttemptedRoute, DownloadWorker, DownloadWorkerState};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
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

/// Mina de AGENTS: una BD recién migrada no demuestra el upgrade.
#[tokio::test]
async fn upgrading_adds_the_release_columns_and_keeps_the_row() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    for m in MIGRATOR.iter().filter(|m| m.version < NEW_VERSION) {
        sqlx::raw_sql(&m.sql)
            .execute(&pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {e}", m.version));
    }
    assert!(
        sqlx::query("SELECT effective_release_id FROM download_queue")
            .fetch_optional(&pool)
            .await
            .is_err(),
        "la columna no existe antes de 0147"
    );
    let queue_id = downloading_row(&pool).await;

    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0147 existe");
    sqlx::raw_sql(&migration.sql)
        .execute(&pool)
        .await
        .expect("0147 aplica sobre el esquema anterior");

    let row = route_of(&pool, queue_id).await;
    assert_eq!(row.0, "downloading");
    assert_eq!((row.4, row.5), (None, None));
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
}
