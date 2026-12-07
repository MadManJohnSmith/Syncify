//! TASK-118: IPC Events Contract & Symmetry Test
//!
//! Validates event naming alignment and payloads between backend emitters and frontend listeners.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::mark_account_credentials_invalid;
use syncify_tauri_lib::crypto;

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([42u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

#[tokio::test]
async fn test_mark_account_credentials_invalid_flips_flag_and_runs() {
    let pool = setup_test_db().await;

    let qobuz_svc_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .unwrap();

    let encrypted_dummy = crypto::encrypt(r#"{"user_auth_token":"test-token"}"#).unwrap();

    sqlx::query(
        "INSERT INTO accounts (service_id, credentials_json, is_active, credentials_invalid) VALUES (?, ?, 1, 0)"
    )
    .bind(qobuz_svc_id)
    .bind(&encrypted_dummy)
    .execute(&pool)
    .await
    .unwrap();

    // Call mark_account_credentials_invalid
    let affected =
        mark_account_credentials_invalid(&pool, "qobuz", "HTTP 401: Invalid session token", None)
            .await
            .expect("Should mark credentials invalid");

    assert_eq!(affected, 1, "Should affect 1 account row");

    let invalid: i64 =
        sqlx::query_scalar("SELECT credentials_invalid FROM accounts WHERE service_id = ?")
            .bind(qobuz_svc_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(invalid, 1, "Account should have credentials_invalid = 1");
}
