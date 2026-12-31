//! Tests for TASK-37: Dynamic credentials loading for Tidal in `import_service`
//!
//! Validates:
//! 1. `import_service("tidal")` loads credentials dynamically from SQLite `accounts` without SO env vars.
//! 2. Encrypted credentials (`crypto::encrypt`) are properly decrypted.
//! 3. Plaintext credentials work with transparent fallback.
//! 4. User ID can be extracted from JSON (string/number) or JWT payload.
//! 5. When no account exists, returns friendly error instead of panicking.
//! 6. Accounts marked `credentials_invalid = 1` return `RequiresAuth` error.
//! 7. Fallback to `TIDAL_ACCESS_TOKEN` only works if user ID is configured/extractable (never hardcoded mock).

use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{import_service, resolve_tidal_import_credentials};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
struct MockRequest {
    target: String,
    auth_header: Option<String>,
}

async fn spawn_mock_tidal(response_body: String) -> (String, Arc<Mutex<Vec<MockRequest>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::<MockRequest>::new()));
    let reqs = requests.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let reqs = reqs.clone();
            let body = response_body.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let target = raw
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let auth_header = raw
                    .lines()
                    .find(|l| l.to_lowercase().starts_with("authorization:"))
                    .map(|l| l.trim().to_string());

                reqs.lock().unwrap().push(MockRequest {
                    target,
                    auth_header,
                });

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });

    (format!("http://{}", addr), requests)
}

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([42u8; 32]);

    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

fn create_test_app(pool: sqlx::SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    let state = AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    app.manage(state);
    app
}

fn make_test_jwt(sub: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"{}"}}"#, sub));
    format!("{}.{}.fakesig", header, payload)
}

#[tokio::test]
async fn test_import_service_loads_encrypted_credentials_from_sqlite_accounts() {
    let _guard = ENV_LOCK.lock().unwrap();

    // Ensure environment variables are NOT set so we prove it loads strictly from DB
    std::env::remove_var("TIDAL_ACCESS_TOKEN");
    std::env::remove_var("TIDAL_USER_ID");
    std::env::remove_var("TIDAL_COUNTRY_CODE");

    let pool = setup_test_db().await;

    // Fetch tidal service ID
    let tidal_svc_id: i64 =
        sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = 'tidal'")
            .fetch_one(&pool)
            .await
            .expect("tidal service must exist in migrated DB");

    let creds_json = serde_json::json!({
        "access_token": "tidal_dyn_token_abc123",
        "user_id": "real_tidal_user_789",
        "country_code": "DE"
    })
    .to_string();

    let encrypted = crypto::encrypt(&creds_json).expect("encryption must succeed");

    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, credentials_json, credentials_invalid, is_active) \
         VALUES (?, 'Tidal Pro User', ?, 0, 1)",
    )
    .bind(tidal_svc_id)
    .bind(encrypted)
    .execute(&pool)
    .await
    .expect("insert account must succeed");

    // Spawn mock server returning empty favorites
    let empty_favorites = serde_json::json!({
        "totalNumberOfItems": 0,
        "items": []
    })
    .to_string();
    let (mock_url, req_log) = spawn_mock_tidal(empty_favorites).await;
    std::env::set_var("TIDAL_API_BASE_URL", &mock_url);

    let app = create_test_app(pool);
    let state = app.state::<AppState>();

    // Call import_service
    let res = import_service("tidal".to_string(), state).await;

    // Clean up env
    std::env::remove_var("TIDAL_API_BASE_URL");

    assert!(
        res.is_ok(),
        "import_service should succeed: {:?}",
        res.err()
    );
    let msg = res.unwrap();
    assert!(msg.contains("Tidal: 0 imported, 0 skipped"));

    // Verify mock server received request with user ID and token from DB
    let requests = req_log.lock().unwrap();
    assert!(!requests.is_empty(), "Mock server must receive request");
    let req = &requests[0];
    assert!(
        req.target
            .contains("/users/real_tidal_user_789/favorites/tracks"),
        "Target url must contain dynamic user_id: {}",
        req.target
    );
    assert!(
        req.target.contains("countryCode=DE"),
        "Target url must contain countryCode=DE: {}",
        req.target
    );
    assert!(
        req.auth_header
            .as_deref()
            .unwrap_or("")
            .contains("Bearer tidal_dyn_token_abc123"),
        "Authorization header must contain dynamic token: {:?}",
        req.auth_header
    );
}

#[tokio::test]
async fn test_import_service_plaintext_credentials_fallback() {
    let _guard = ENV_LOCK.lock().unwrap();

    std::env::remove_var("TIDAL_ACCESS_TOKEN");
    std::env::remove_var("TIDAL_USER_ID");
    std::env::remove_var("TIDAL_COUNTRY_CODE");

    let pool = setup_test_db().await;

    let tidal_svc_id: i64 =
        sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = 'tidal'")
            .fetch_one(&pool)
            .await
            .expect("tidal service must exist");

    // Store plaintext JSON directly
    let creds_json = serde_json::json!({
        "access_token": "plaintext_tok_555",
        "user_id": "plain_user_666",
        "country_code": "CA"
    })
    .to_string();

    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, credentials_json, credentials_invalid, is_active) \
         VALUES (?, 'Plaintext User', ?, 0, 1)",
    )
    .bind(tidal_svc_id)
    .bind(creds_json)
    .execute(&pool)
    .await
    .expect("insert account must succeed");

    let empty_favorites = serde_json::json!({
        "totalNumberOfItems": 0,
        "items": []
    })
    .to_string();
    let (mock_url, req_log) = spawn_mock_tidal(empty_favorites).await;
    std::env::set_var("TIDAL_API_BASE_URL", &mock_url);

    let app = create_test_app(pool);
    let state = app.state::<AppState>();

    let res = import_service("tidal".to_string(), state).await;
    std::env::remove_var("TIDAL_API_BASE_URL");

    assert!(
        res.is_ok(),
        "import_service should succeed: {:?}",
        res.err()
    );

    let requests = req_log.lock().unwrap();
    assert!(!requests.is_empty());
    assert!(requests[0]
        .target
        .contains("/users/plain_user_666/favorites/tracks"));
    assert!(requests[0].target.contains("countryCode=CA"));
    assert!(requests[0]
        .auth_header
        .as_deref()
        .unwrap_or("")
        .contains("Bearer plaintext_tok_555"));
}

enum ExpectedCredentials {
    Resolved {
        user_id: String,
        token: String,
        country: String,
    },
    ErrContains(&'static str),
}

struct CredentialsCase {
    name: &'static str,
    /// (credentials_json, credentials_invalid)
    account: Option<(String, i64)>,
    env_access_token: Option<String>,
    env_user_id: Option<String>,
    expected: ExpectedCredentials,
}

#[tokio::test]
async fn test_resolve_tidal_import_credentials_by_case() {
    let _guard = ENV_LOCK.lock().unwrap();

    let jwt = make_test_jwt("jwt_extracted_user_888");
    let cases = [
        CredentialsCase {
            name: "credencial en BD",
            account: Some((
                serde_json::json!({
                    "access_token": "tidal_dyn_token_abc123",
                    "user_id": "real_tidal_user_789",
                    "country_code": "DE"
                })
                .to_string(),
                0,
            )),
            env_access_token: None,
            env_user_id: None,
            expected: ExpectedCredentials::Resolved {
                user_id: "real_tidal_user_789".to_string(),
                token: "tidal_dyn_token_abc123".to_string(),
                country: "DE".to_string(),
            },
        },
        CredentialsCase {
            name: "user_id del JWT",
            account: Some((
                serde_json::json!({ "access_token": jwt.clone() }).to_string(),
                0,
            )),
            env_access_token: None,
            env_user_id: None,
            expected: ExpectedCredentials::Resolved {
                user_id: "jwt_extracted_user_888".to_string(),
                token: jwt,
                country: "US".to_string(),
            },
        },
        CredentialsCase {
            name: "credencial inválida",
            account: Some((
                serde_json::json!({
                    "access_token": "expired_tok",
                    "user_id": "expired_usr"
                })
                .to_string(),
                1,
            )),
            env_access_token: None,
            env_user_id: None,
            expected: ExpectedCredentials::ErrContains("RequiresAuth"),
        },
        CredentialsCase {
            name: "fallback sin user id",
            account: None,
            env_access_token: Some("opaque_test_token".to_string()),
            env_user_id: None,
            expected: ExpectedCredentials::ErrContains("TIDAL_USER_ID not configured"),
        },
    ];

    for case in cases {
        let pool = setup_test_db().await;
        std::env::remove_var("TIDAL_ACCESS_TOKEN");
        std::env::remove_var("TIDAL_USER_ID");
        std::env::remove_var("TIDAL_COUNTRY_CODE");

        if let Some((creds_json, credentials_invalid)) = &case.account {
            let tidal_svc_id: i64 =
                sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = 'tidal'")
                    .fetch_one(&pool)
                    .await
                    .expect("tidal service");
            sqlx::query(
                "INSERT INTO accounts (service_id, display_name, credentials_json, credentials_invalid, is_active) \
                 VALUES (?, 'Tidal User', ?, ?, 1)",
            )
            .bind(tidal_svc_id)
            .bind(creds_json)
            .bind(credentials_invalid)
            .execute(&pool)
            .await
            .expect("insert");
        }
        if let Some(token) = &case.env_access_token {
            std::env::set_var("TIDAL_ACCESS_TOKEN", token);
        }
        if let Some(user_id) = &case.env_user_id {
            std::env::set_var("TIDAL_USER_ID", user_id);
        }

        let res = resolve_tidal_import_credentials(&pool).await;

        std::env::remove_var("TIDAL_ACCESS_TOKEN");
        std::env::remove_var("TIDAL_USER_ID");
        std::env::remove_var("TIDAL_COUNTRY_CODE");

        match &case.expected {
            ExpectedCredentials::Resolved {
                user_id,
                token,
                country,
            } => {
                let (_, got_token, got_user_id, got_country) = res
                    .unwrap_or_else(|e| panic!("{}: debe resolver credenciales: {}", case.name, e));
                assert_eq!(got_user_id, *user_id, "{}", case.name);
                assert_eq!(got_token, *token, "{}", case.name);
                assert_eq!(got_country, *country, "{}", case.name);
            }
            ExpectedCredentials::ErrContains(fragment) => {
                let err = res.expect_err(&format!("{}: debe fallar", case.name));
                assert!(
                    err.contains(fragment),
                    "{}: '{}' no contiene '{}'",
                    case.name,
                    err,
                    fragment
                );
            }
        }
    }
}
