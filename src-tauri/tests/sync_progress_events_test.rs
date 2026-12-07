use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    mark_account_credentials_invalid, perform_get_service_auth_status,
    perform_sync_service_with_emitter, SyncProgressEmitter, SyncProgressEvent,
};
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

/// Helper struct for collecting progress events in tests
#[derive(Clone, Default)]
struct TestEventCollector {
    events: Arc<Mutex<Vec<SyncProgressEvent>>>,
}

impl TestEventCollector {
    fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn get_events(&self) -> Vec<SyncProgressEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl SyncProgressEmitter for TestEventCollector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

#[tokio::test]
async fn test_401_marks_credentials_invalid_and_refuses_before_progress() {
    let pool = setup_test_db().await;
    let collector = TestEventCollector::new();

    let qobuz_svc_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .unwrap();

    let creds = serde_json::json!({
        "user_auth_token": "valid_token_string_1234567890abcdef",
        "user_id": "12345"
    })
    .to_string();
    let encrypted = crypto::encrypt(&creds).unwrap();

    let account_id: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
           VALUES (?, 'Qobuz 401 Test', ?, 1) RETURNING id"#,
    )
    .bind(qobuz_svc_id)
    .bind(&encrypted)
    .fetch_one(&pool)
    .await
    .unwrap();

    // Mark credentials invalid as happens on 401
    mark_account_credentials_invalid(
        &pool,
        "qobuz",
        "HTTP 401: User authentication required",
        None,
    )
    .await
    .unwrap();

    let err =
        perform_sync_service_with_emitter(&pool, "qobuz", Some(account_id), None, Some(&collector))
            .await
            .unwrap_err();

    assert!(err.starts_with("RequiresAuth:"));

    let status = perform_get_service_auth_status(&pool, "qobuz", Some(account_id))
        .await
        .unwrap();
    assert_eq!(status.status, "requires_auth");
    assert!(!status.is_authenticated);

    let events = collector.get_events();
    assert!(
        events.is_empty(),
        "a pre-invalidated account is refused before any progress event: {:?}",
        events
    );
}

#[tokio::test]
async fn test_events_do_not_leak_secrets() {
    let pool = setup_test_db().await;
    let collector = TestEventCollector::new();

    let secret_token = "ultra_sensitive_secret_token_abcdef987654";
    let spotify_svc_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&pool)
        .await
        .unwrap();

    let creds = serde_json::json!({
        "access_token": secret_token,
        "refresh_token": "refresh_secret_12345",
        "expires_at": 100 // expired to trigger failure/requires_auth
    })
    .to_string();
    let encrypted = crypto::encrypt(&creds).unwrap();

    let _aid: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
           VALUES (?, 'Spotify Secret Test', ?, 1) RETURNING id"#,
    )
    .bind(spotify_svc_id)
    .bind(&encrypted)
    .fetch_one(&pool)
    .await
    .unwrap();

    let _ = perform_sync_service_with_emitter(&pool, "spotify", None, None, Some(&collector)).await;

    let events = collector.get_events();
    assert!(!events.is_empty());

    for event in &events {
        assert!(
            !event.message.contains(secret_token),
            "Secret token leaked in message: {}",
            event.message
        );
        assert!(
            !event.message.contains("refresh_secret"),
            "Refresh token leaked in message: {}",
            event.message
        );

        let json = serde_json::to_string(event).unwrap();
        assert!(
            !json.contains(secret_token),
            "Secret token leaked in event JSON: {}",
            json
        );
        assert!(
            !json.contains("refresh_secret"),
            "Refresh token leaked in event JSON: {}",
            json
        );
    }
}
