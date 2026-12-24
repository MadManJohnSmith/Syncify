//! M-01 / M-02: un preset de Migrate conserva contenido, destinos, cuentas y
//! «Skip not found» al guardarse; antes serde los tiraba.

use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::migration::perform_save_migration_template;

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
