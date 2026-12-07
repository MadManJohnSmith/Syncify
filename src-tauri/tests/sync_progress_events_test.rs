use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    mark_account_credentials_invalid, perform_get_service_auth_status,
    perform_sync_service_with_emitter, ImportPreferences, SyncProgressEmitter, SyncProgressEvent,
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
async fn test_started_event_and_run_phases() {
    struct Case {
        name: &'static str,
        service: &'static str,
        seed_tidal_account: bool,
        prefs: Option<ImportPreferences>,
        expect_success: bool,
        /// Cuando es `Some`, comprueba el evento started completo
        /// (fase, status y contadores) como en la corrida sin cuenta.
        started: Option<(&'static str, &'static str)>,
        required_phases: &'static [&'static str],
        forbidden_phases: &'static [&'static str],
    }

    let cases = [
        Case {
            name: "cuenta inexistente: started y requires_auth terminal",
            service: "qobuz",
            seed_tidal_account: false,
            prefs: None,
            expect_success: false,
            started: Some(("authenticating", "running")),
            required_phases: &["authenticating", "requires_auth"],
            forbidden_phases: &[
                "fetching_favorite_tracks",
                "fetching_playlists",
                "persisting",
                "completed",
            ],
        },
        Case {
            name: "etapas activadas por preferencias y completed",
            service: "tidal",
            seed_tidal_account: true,
            prefs: Some(ImportPreferences {
                service_name: "tidal".to_string(),
                favorite_tracks: false,
                favorite_albums: false,
                favorite_artists: false,
                playlists: false,
                purchases: false,
                library_history: false,
                include_appearances: false,
                ..Default::default()
            }),
            expect_success: true,
            started: None,
            required_phases: &["authenticating", "persisting", "completed"],
            forbidden_phases: &[
                "fetching_favorite_tracks",
                "fetching_favorite_albums",
                "fetching_favorite_artists",
                "fetching_playlists",
                "fetching_purchases",
                "fetching_history",
            ],
        },
    ];

    for case in cases {
        let pool = setup_test_db().await;
        let collector = TestEventCollector::new();

        if case.seed_tidal_account {
            let tidal_svc_id: i64 =
                sqlx::query_scalar("SELECT id FROM services WHERE name = 'tidal'")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            let creds = serde_json::json!({
                "access_token": "tidal_test_token_1234567890abcdef12345678",
                "user_id": "12345",
                "country_code": "US"
            })
            .to_string();
            let encrypted = crypto::encrypt(&creds).unwrap();
            sqlx::query(
                r#"INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
                   VALUES (?, 'Tidal Preferences Test', ?, 1)"#,
            )
            .bind(tidal_svc_id)
            .bind(&encrypted)
            .execute(&pool)
            .await
            .unwrap();
        }

        let result = perform_sync_service_with_emitter(
            &pool,
            case.service,
            None,
            case.prefs,
            Some(&collector),
        )
        .await;

        if case.expect_success {
            let result = result.expect("la sincronización debe completar limpiamente");
            assert!(result.success, "{}", case.name);
        } else {
            let err = result.expect_err("la sincronización debe pedir auth");
            assert!(err.starts_with("RequiresAuth:"), "{}: {err}", case.name);
        }

        let events = collector.get_events();
        assert!(
            !events.is_empty(),
            "{}: Events should not be empty",
            case.name
        );

        if let Some((phase, status)) = case.started {
            let first = &events[0];
            assert_eq!(first.service, case.service, "{}", case.name);
            assert_eq!(first.operation, "sync", "{}", case.name);
            assert_eq!(first.phase, phase, "{}", case.name);
            assert_eq!(first.status, status, "{}", case.name);
            assert_eq!(first.current, 0, "{}", case.name);
            assert_eq!(first.total, None, "{}", case.name);
            assert_eq!(first.imported_tracks_total, 0, "{}", case.name);
            assert_eq!(first.favorite_tracks_total, 0, "{}", case.name);
            assert!(!first.terminal, "{}", case.name);
        }

        let phases: Vec<&str> = events.iter().map(|e| e.phase.as_str()).collect();
        for phase in case.required_phases {
            assert!(phases.contains(phase), "{}: falta {phase}", case.name);
        }
        for phase in case.forbidden_phases {
            assert!(!phases.contains(phase), "{}: sobra {phase}", case.name);
        }

        if case.required_phases.contains(&"completed") {
            let last = events.last().unwrap();
            assert_eq!(last.phase, "completed", "{}", case.name);
            assert_eq!(last.status, "completed", "{}", case.name);
            assert!(last.terminal, "{}", case.name);
        }
    }
}

#[tokio::test]
async fn test_requires_auth_is_terminal_for_missing_account_or_token() {
    // Cuenta inexistente y cuenta sin token: ambas terminan en requires_auth;
    // la segunda conserva el account_id en el evento terminal.
    let cases = [(false, "cuenta inexistente"), (true, "cuenta sin token")];

    for (with_account, name) in cases {
        let pool = setup_test_db().await;
        let collector = TestEventCollector::new();

        let account_id = if with_account {
            let qobuz_svc_id: i64 =
                sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
                    .fetch_one(&pool)
                    .await
                    .unwrap();

            let empty_creds = serde_json::json!({ "user_id": "999" }).to_string();
            let encrypted = crypto::encrypt(&empty_creds).unwrap();

            Some(
                sqlx::query_scalar::<_, i64>(
                    r#"INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
                       VALUES (?, 'No Token Qobuz', ?, 1) RETURNING id"#,
                )
                .bind(qobuz_svc_id)
                .bind(&encrypted)
                .fetch_one(&pool)
                .await
                .unwrap(),
            )
        } else {
            None
        };

        let err =
            perform_sync_service_with_emitter(&pool, "qobuz", account_id, None, Some(&collector))
                .await
                .unwrap_err();

        assert!(err.starts_with("RequiresAuth:"), "{name}");

        let events = collector.get_events();
        assert_eq!(
            events.len(),
            2,
            "{name}: Must emit started and requires_auth only"
        );

        let terminal = &events[1];
        assert_eq!(terminal.service, "qobuz", "{name}");
        assert_eq!(terminal.phase, "requires_auth", "{name}");
        assert_eq!(terminal.status, "requires_auth", "{name}");
        assert!(terminal.terminal, "{name}");
        if let Some(account_id) = account_id {
            assert_eq!(terminal.account_id, Some(account_id), "{name}");
        }

        // Ensure NO fetching phases were emitted
        assert!(
            !events.iter().any(|e| e.phase == "fetching_favorite_tracks"),
            "{name}"
        );
        assert!(
            !events.iter().any(|e| e.phase == "fetching_playlists"),
            "{name}"
        );
        assert!(!events.iter().any(|e| e.phase == "persisting"), "{name}");
        assert!(!events.iter().any(|e| e.phase == "completed"), "{name}");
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
