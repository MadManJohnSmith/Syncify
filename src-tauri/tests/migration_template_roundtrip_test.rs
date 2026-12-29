//! M-01 / M-02: un preset de Migrate conserva contenido, destinos, cuentas y
//! «Skip not found» al guardarse; antes serde los tiraba.

use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::migration::{
    perform_save_migration_template, perform_save_migration_template_with_schedule,
    perform_set_migration_template_schedule_enabled, MigrationTemplateScheduleConfig,
};
use syncify_tauri_lib::models::MigrationTemplate;

#[tokio::test]
async fn el_preset_guarda_contenido_destinos_y_cuentas() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let options = json!({
        "match_threshold": 0.8, "skip_unmatched": false, "create_playlists": true,
        "merge_existing": false, "download_matched": true,
        "content": ["favorites", "playlists", "albums"],
        "destinations": ["qobuz", "tidal"],
        "source_account_id": 1,
        "destination_accounts": { "qobuz": 2, "tidal": 3 }
    });
    perform_save_migration_template(&db, "Mi preset", None, "spotify", "qobuz", options.clone())
        .await
        .expect("save");
    let stored: String =
        sqlx::query_scalar("SELECT options FROM migration_templates WHERE name = 'Mi preset'")
            .fetch_one(&db)
            .await
            .unwrap();
    let stored: serde_json::Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored, options);
}

#[tokio::test]
async fn un_preset_sin_las_opciones_basicas_se_rechaza() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let err = perform_save_migration_template(
        &db,
        "Roto",
        None,
        "spotify",
        "qobuz",
        json!({ "content": [] }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("Invalid migration template options"), "{err}");
}

#[tokio::test]
async fn scheduled_template_persists_and_defaults_manual_presets_to_disabled() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let options = json!({
        "match_threshold": 0.85,
        "skip_unmatched": true,
        "create_playlists": true,
        "merge_existing": true,
        "download_matched": false
    });

    perform_save_migration_template(
        &db,
        "Manual Preset",
        Some("manual"),
        "spotify",
        "qobuz",
        options.clone(),
    )
    .await
    .expect("save manual preset");

    let manual: MigrationTemplate =
        sqlx::query_as("SELECT * FROM migration_templates WHERE name = 'Manual Preset'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!manual.schedule_enabled);
    assert_eq!(manual.schedule_interval_hours, None);
    assert_eq!(manual.source_account_id, None);
    assert_eq!(manual.destination_account_id, None);
    assert_eq!(manual.playlist_ids, None);
    assert_eq!(manual.last_run_at, None);

    let spotify_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&db)
        .await
        .unwrap();
    let qobuz_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .unwrap();
    let src_account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Spotify Test', 1) RETURNING id",
    )
    .bind(spotify_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let dst_account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Qobuz Test', 1) RETURNING id",
    )
    .bind(qobuz_id)
    .fetch_one(&db)
    .await
    .unwrap();

    perform_save_migration_template_with_schedule(
        &db,
        "Daily Mix",
        Some("recurring sync"),
        "spotify",
        "qobuz",
        options.clone(),
        &MigrationTemplateScheduleConfig {
            schedule_enabled: true,
            schedule_interval_hours: Some(24),
            source_account_id: Some(src_account_id),
            destination_account_id: Some(dst_account_id),
            playlist_ids: Some(vec!["101".into(), "202".into()]),
        },
    )
    .await
    .expect("save scheduled preset");

    let scheduled: MigrationTemplate =
        sqlx::query_as("SELECT * FROM migration_templates WHERE name = 'Daily Mix'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(scheduled.schedule_enabled);
    assert_eq!(scheduled.schedule_interval_hours, Some(24));
    assert_eq!(scheduled.source_account_id, Some(src_account_id));
    assert_eq!(scheduled.destination_account_id, Some(dst_account_id));
    assert_eq!(scheduled.playlist_ids.as_deref(), Some(r#"["101","202"]"#));
    assert_eq!(scheduled.last_run_at, None);

    // Updating the same preset disables scheduling cleanly.
    perform_save_migration_template_with_schedule(
        &db,
        "Daily Mix",
        Some("paused"),
        "spotify",
        "qobuz",
        options,
        &MigrationTemplateScheduleConfig {
            schedule_enabled: false,
            schedule_interval_hours: None,
            source_account_id: Some(src_account_id),
            destination_account_id: Some(dst_account_id),
            playlist_ids: None,
        },
    )
    .await
    .expect("disable scheduled preset");

    let updated: MigrationTemplate =
        sqlx::query_as("SELECT * FROM migration_templates WHERE name = 'Daily Mix'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!updated.schedule_enabled);
    assert_eq!(updated.schedule_interval_hours, None);
    assert_eq!(updated.playlist_ids, None);
}

#[tokio::test]
async fn scheduled_template_rejects_non_positive_interval() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let options = json!({
        "match_threshold": 0.85,
        "skip_unmatched": true,
        "create_playlists": true,
        "merge_existing": true,
        "download_matched": false
    });

    let err = perform_save_migration_template_with_schedule(
        &db,
        "Broken Schedule",
        None,
        "spotify",
        "qobuz",
        options.clone(),
        &MigrationTemplateScheduleConfig {
            schedule_enabled: true,
            schedule_interval_hours: Some(0),
            source_account_id: None,
            destination_account_id: None,
            playlist_ids: None,
        },
    )
    .await
    .unwrap_err();
    assert!(err.contains("schedule_interval_hours"), "{err}");

    let err_neg = perform_save_migration_template_with_schedule(
        &db,
        "Broken Schedule Negative",
        None,
        "spotify",
        "qobuz",
        options.clone(),
        &MigrationTemplateScheduleConfig {
            schedule_enabled: true,
            schedule_interval_hours: Some(-6),
            source_account_id: None,
            destination_account_id: None,
            playlist_ids: None,
        },
    )
    .await
    .unwrap_err();
    assert!(err_neg.contains("schedule_interval_hours"), "{err_neg}");

    // Enabling a schedule without an explicit interval defaults to 24 hours.
    perform_save_migration_template_with_schedule(
        &db,
        "Default Interval Schedule",
        None,
        "spotify",
        "qobuz",
        options,
        &MigrationTemplateScheduleConfig {
            schedule_enabled: true,
            schedule_interval_hours: None,
            source_account_id: None,
            destination_account_id: None,
            playlist_ids: None,
        },
    )
    .await
    .expect("default interval schedule");

    let defaulted: MigrationTemplate = sqlx::query_as(
        "SELECT * FROM migration_templates WHERE name = 'Default Interval Schedule'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(defaulted.schedule_enabled);
    assert_eq!(defaulted.schedule_interval_hours, Some(24));
}

#[tokio::test]
async fn set_migration_template_schedule_enabled_toggles_and_rejects_missing() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let options = json!({
        "match_threshold": 0.85,
        "skip_unmatched": true,
        "create_playlists": true,
        "merge_existing": true,
        "download_matched": false
    });

    let id = perform_save_migration_template_with_schedule(
        &db,
        "Toggleable Schedule",
        None,
        "spotify",
        "qobuz",
        options,
        &MigrationTemplateScheduleConfig {
            schedule_enabled: true,
            schedule_interval_hours: Some(24),
            source_account_id: None,
            destination_account_id: None,
            playlist_ids: Some(vec!["sp-1".into()]),
        },
    )
    .await
    .expect("save toggleable schedule");

    let paused = perform_set_migration_template_schedule_enabled(&db, id, false)
        .await
        .expect("pause schedule");
    assert!(!paused);

    let after_pause: MigrationTemplate =
        sqlx::query_as("SELECT * FROM migration_templates WHERE id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!after_pause.schedule_enabled);
    assert_eq!(after_pause.schedule_interval_hours, Some(24));
    assert_eq!(after_pause.playlist_ids.as_deref(), Some(r#"["sp-1"]"#));

    let resumed = perform_set_migration_template_schedule_enabled(&db, id, true)
        .await
        .expect("resume schedule");
    assert!(resumed);

    let after_resume: MigrationTemplate =
        sqlx::query_as("SELECT * FROM migration_templates WHERE id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(after_resume.schedule_enabled);

    let missing_err = perform_set_migration_template_schedule_enabled(&db, 999_999, false)
        .await
        .unwrap_err();
    assert!(missing_err.contains("not found"), "{missing_err}");
}

/// «Run now» runs a paused template, but never while one of its services is
/// already syncing.
#[tokio::test]
async fn run_now_accepts_a_paused_template_and_waits_for_the_service_gate() {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    perform_save_migration_template(&db, "paused", None, "spotify", "qobuz", options())
        .await
        .expect("save");
    let id: i64 = sqlx::query_scalar("SELECT id FROM migration_templates WHERE name = 'paused'")
        .fetch_one(&db)
        .await
        .unwrap();
    let app = tauri::test::mock_app();
    let run = || {
        syncify_tauri_lib::commands::migration::run_migration_template_on_demand(
            app.handle(),
            &db,
            id,
        )
    };

    let busy =
        syncify_tauri_lib::services::concurrency_manager::acquire_service_sync_gate("qobuz").await;
    let blocked = tokio::time::timeout(std::time::Duration::from_millis(300), run()).await;
    assert!(blocked.is_err(), "ran while the destination was syncing");
    drop(busy);

    if let Err(error) = run().await {
        assert!(!error.contains("scheduling disabled"), "{error}");
    }
}

/// The template can be re-saved while «Run now» waits for its gates.
#[tokio::test]
async fn run_now_refuses_services_it_did_not_wait_for() {
    let db = SqlitePoolOptions::new()
        .max_connections(2)
        .connect("sqlite::memory:?cache=shared")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    perform_save_migration_template(&db, "moving", None, "deezer", "tidal", options())
        .await
        .expect("save");
    let id: i64 = sqlx::query_scalar("SELECT id FROM migration_templates WHERE name = 'moving'")
        .fetch_one(&db)
        .await
        .unwrap();
    let app = tauri::test::mock_app();
    let busy =
        syncify_tauri_lib::services::concurrency_manager::acquire_service_sync_gate("tidal").await;
    let run = syncify_tauri_lib::commands::migration::run_migration_template_on_demand(
        app.handle(),
        &db,
        id,
    );
    let resave = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        perform_save_migration_template(&db, "moving", None, "deezer", "qobuz", options())
            .await
            .expect("re-save");
        drop(busy);
    };

    let (result, ()) = tokio::join!(run, resave);
    let error = result.expect_err("ran on a service it holds no gate for");
    assert!(error.contains("changed while waiting"), "{error}");
}

fn options() -> serde_json::Value {
    json!({
        "match_threshold": 0.8, "skip_unmatched": false, "create_playlists": true,
        "merge_existing": false, "download_matched": false
    })
}
