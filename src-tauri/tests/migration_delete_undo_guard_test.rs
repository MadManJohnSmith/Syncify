//! M-10 / M-11: un job de migración pendiente o en marcha no se borra ni se
//! deshace; uno terminado sí se borra.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::migration::{perform_delete_migration, perform_undo_migration};

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("db");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

async fn insert_job(db: &SqlitePool, id: &str, status: &str) {
    sqlx::query(
        r#"INSERT INTO migration_jobs
               (id, source_service, destination_service, options, status,
                total_items, completed_items, failed_items, skipped_items, collections)
           VALUES (?, 'spotify', 'qobuz', '{}', ?, 0, 0, 0, 0, '["tracks"]')"#,
    )
    .bind(id)
    .bind(status)
    .execute(db)
    .await
    .expect("insert job");
}

async fn job_exists(db: &SqlitePool, id: &str) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_jobs WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
        == 1
}

#[tokio::test]
async fn un_job_en_marcha_o_pendiente_no_se_borra() {
    let db = setup_test_db().await;
    for (id, status) in [("job-running", "running"), ("job-pending", "pending")] {
        insert_job(&db, id, status).await;
        let err = perform_delete_migration(&db, id).await.unwrap_err();
        assert!(err.contains("cancel it before deleting"), "{err}");
        assert!(job_exists(&db, id).await, "{id} no debe borrarse");
    }
}

#[tokio::test]
async fn un_job_terminado_se_borra() {
    let db = setup_test_db().await;
    for (id, status) in [
        ("job-done", "completed"),
        ("job-failed", "failed"),
        ("job-cancelled", "cancelled"),
    ] {
        insert_job(&db, id, status).await;
        perform_delete_migration(&db, id).await.expect("delete");
        assert!(!job_exists(&db, id).await, "{id} debe borrarse");
    }
}

#[tokio::test]
async fn un_job_en_marcha_no_se_deshace() {
    let db = setup_test_db().await;
    insert_job(&db, "job-running", "running").await;
    let err = perform_undo_migration(&db, "job-running")
        .await
        .unwrap_err();
    assert!(err.contains("before undoing"), "{err}");
}

#[tokio::test]
async fn cancelar_un_job_que_no_corre_no_es_un_exito() {
    use syncify_tauri_lib::commands::migration::perform_cancel_migration;
    let db = setup_test_db().await;
    insert_job(&db, "job-done", "completed").await;
    let err = perform_cancel_migration(&db, "job-done").await.unwrap_err();
    assert!(err.contains("not running"), "{err}");
    insert_job(&db, "job-running", "running").await;
    perform_cancel_migration(&db, "job-running")
        .await
        .expect("cancel");
    let status: String =
        sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = 'job-running'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "cancelled");
}
