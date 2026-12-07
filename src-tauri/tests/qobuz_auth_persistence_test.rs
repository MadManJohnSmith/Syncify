/// S127B — Qobuz auth persistence & 401 recovery: estado de credenciales tras un 401.
///
///   1. HTTP 401 mid-flight marks `credentials_invalid = 1` and resolves to `requires_auth`
///   2. Marking Qobuz invalid does NOT touch accounts from other services (e.g. Spotify)
use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::{
    mark_account_credentials_invalid, perform_get_service_auth_status,
};
use syncify_tauri_lib::crypto;

// ── Helpers ────────────────────────────────────────────────────────────────

async fn setup_test_db() -> sqlx::SqlitePool {
    // Crypto must be initialised before any encrypt/decrypt call.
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

/// Insert a Qobuz account whose credentials contain `user_auth_token`.
/// Returns the inserted `account_id`.
async fn insert_qobuz_account_with_token(
    pool: &sqlx::SqlitePool,
    token: &str,
    display_name: &str,
) -> i64 {
    let qobuz_svc_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("qobuz service row must exist");

    let creds = serde_json::json!({
        "user_auth_token": token,
        "auth_token": token,
        "user_id": "9876543"
    })
    .to_string();

    let encrypted = crypto::encrypt(&creds).expect("encryption must succeed");

    sqlx::query_scalar(
        r#"
        INSERT INTO accounts
            (service_id, display_name, credentials_json, credentials_invalid, is_active, created_at)
        VALUES (?, ?, ?, 0, 1, CURRENT_TIMESTAMP)
        RETURNING id
        "#,
    )
    .bind(qobuz_svc_id)
    .bind(display_name)
    .bind(&encrypted)
    .fetch_one(pool)
    .await
    .expect("account insertion must succeed")
}

// ── Tests ──────────────────────────────────────────────────────────────────

/// After a 401 mid-flight `mark_account_credentials_invalid` flips the flag,
/// and auth status then returns `requires_auth`.
#[tokio::test]
async fn test_401_marks_credentials_invalid_and_requires_auth() {
    let pool = setup_test_db().await;

    let viable_token = "b1c2d3e4f5a6b1c2d3e4f5a6b1c2d3e4";
    insert_qobuz_account_with_token(&pool, viable_token, "Auth Test User").await;

    // Confirm we start as connected_valid
    let before = perform_get_service_auth_status(&pool, "qobuz", None)
        .await
        .unwrap();
    assert_eq!(before.status, "connected_valid");

    // Simulate HTTP 401 received mid-flight
    let rows = mark_account_credentials_invalid(
        &pool,
        "qobuz",
        "HTTP 401: User authentication required",
        None,
    )
    .await
    .expect("marking invalid must not fail");
    assert_eq!(rows, 1, "exactly one row should have been updated");

    // Auth status must now be requires_auth
    let after = perform_get_service_auth_status(&pool, "qobuz", None)
        .await
        .unwrap();
    assert_eq!(
        after.status, "requires_auth",
        "after 401 status must be requires_auth, got: {}",
        after.status
    );
    assert!(!after.is_authenticated);
}

/// `mark_account_credentials_invalid` must NOT touch accounts from other services.
#[tokio::test]
async fn test_mark_invalid_does_not_affect_other_services() {
    let pool = setup_test_db().await;

    // Insert Spotify account
    let spotify_svc_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&pool)
        .await
        .unwrap();

    let spotify_creds = serde_json::json!({
        "access_token":  "spotify_token_1234567890abcdef1234",
        "refresh_token": "refresh_tok_1234567890abcdef1234",
        "expires_at":    9_999_999_999i64,
    })
    .to_string();
    let enc_spotify = crypto::encrypt(&spotify_creds).unwrap();

    sqlx::query(
        r#"
        INSERT INTO accounts (service_id, display_name, credentials_json, credentials_invalid, is_active, created_at)
        VALUES (?, 'Spotify User', ?, 0, 1, CURRENT_TIMESTAMP)
        "#,
    )
    .bind(spotify_svc_id)
    .bind(&enc_spotify)
    .execute(&pool)
    .await
    .unwrap();

    // Insert Qobuz account
    insert_qobuz_account_with_token(&pool, "f1a2b3c4d5e6f1a2b3c4d5e6f1a2b3c4", "Qobuz User").await;

    // Mark only Qobuz invalid
    mark_account_credentials_invalid(
        &pool,
        "qobuz",
        "HTTP 401: User authentication required",
        None,
    )
    .await
    .unwrap();

    // Spotify account must remain untouched
    let spotify_invalid: i64 = sqlx::query_scalar(
        "SELECT IFNULL(credentials_invalid, 0) FROM accounts WHERE service_id = ?",
    )
    .bind(spotify_svc_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        spotify_invalid, 0,
        "Spotify account must NOT be marked invalid"
    );

    // Qobuz must be invalid
    let qobuz_status = perform_get_service_auth_status(&pool, "qobuz", None)
        .await
        .unwrap();
    assert_eq!(qobuz_status.status, "requires_auth");
    assert!(!qobuz_status.is_authenticated);
}
