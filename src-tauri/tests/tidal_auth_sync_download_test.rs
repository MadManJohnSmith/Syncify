//! Integration test for Sprint S139A/B: Tidal Auth Failure & Download Blocking
//!
//! Validates that invalid/expired Tidal credentials return `RequiresAuth`
//! and block single-track downloads without network retry.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::perform_get_service_auth_status;
use syncify_tauri_lib::services::tidal_pipeline::{
    execute_tidal_single_track_download, resolve_and_refresh_gui_credentials,
    TidalSingleTrackRequest,
};
use tempfile::TempDir;

async fn setup_test_db() -> (SqlitePool, TempDir) {
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    // Seed services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    let temp_dir = TempDir::new().expect("Failed to create tempdir");
    let base_path = temp_dir.path().to_string_lossy().to_string();

    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(&base_path)
        .execute(&pool)
        .await
        .unwrap();

    (pool, temp_dir)
}

#[tokio::test]
async fn test_tidal_credentials_invalid_returns_requires_auth_and_blocks_download() {
    let (pool, temp) = setup_test_db().await;

    // Create an invalid/expired account
    let creds_json = serde_json::json!({
        "access_token": "expired_or_revoked_token",
        "refresh_token": null,
        "expires_at": 1000i64, // Expired
        "user_id": 12345,
        "country_code": "US"
    });
    let encrypted = syncify_tauri_lib::crypto::encrypt(&creds_json.to_string()).unwrap();

    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email, is_active, credentials_json, credentials_invalid, invalid_reason)
         VALUES (3, 3, 'Expired Tidal User', 'expired@tidal.com', 1, ?, 1, 'token_expired')"
    )
    .bind(&encrypted)
    .execute(&pool)
    .await
    .unwrap();

    let http_client = reqwest::Client::new();
    let (resolved_creds, _account_name) =
        resolve_and_refresh_gui_credentials(&pool, &http_client).await;
    assert!(
        resolved_creds.is_none(),
        "Invalid account must not produce valid credentials"
    );

    // Verify auth status reports requires_auth
    let auth_status = perform_get_service_auth_status(&pool, "tidal", None)
        .await
        .unwrap();
    assert_eq!(auth_status.status, "requires_auth");
    assert!(!auth_status.is_authenticated);

    // Attempting single track download must immediately return RequiresAuth without network retry
    let dl_req = TidalSingleTrackRequest {
        track_id_or_query: "123456".to_string(),
        requested_quality: Some("24-192".to_string()),
        output_dir: Some(temp.path().to_string_lossy().to_string()),
        allow_lossy_fallback: Some(false),
        ..Default::default()
    };

    let result = execute_tidal_single_track_download(&pool, dl_req, |_| {}).await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(
        err.contains("RequiresAuth"),
        "Error must clearly indicate RequiresAuth: {}",
        err
    );
}
