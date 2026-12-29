//! CFGL-02/03/05 — preferencias de incrustación persistidas.
//!
//! Comprueba que el comando de ajustes escribe `embed_lyrics`/`embed_artwork` de
//! forma independiente sobre el esquema real migrado, y que la fila resultante es
//! la que lee el worker.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use std::sync::Arc;
use syncify_tauri_lib::commands::settings::{
    get_audio_processing_settings, update_audio_processing_settings,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tauri::Manager;

// ---------------------------------------------------------------------------
// Conductual: la fila que escribe la ruta real de ajustes llega al worker en
// ambos sentidos, sobre el esquema de producción (las 88 migraciones), no una
// tabla improvisada.
// ---------------------------------------------------------------------------

/// Esquema real: BD en disco creada con `sqlx::migrate!` igual que las suites de
/// integración existentes, para que el guardián lea las columnas y el default
/// que de verdad tiene `audio_processing_settings` en producción.
async fn migrated_db(temp: &tempfile::TempDir) -> sqlx::SqlitePool {
    let db_path = temp.path().join("syncify_embed_guard.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.to_string_lossy());
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::from_str(&db_url)
                .expect("url valida")
                .create_if_missing(true),
        )
        .await
        .expect("BD en disco");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("todas las migraciones deben aplicar");
    pool
}

/// El test unitario de `worker.rs:2243` cubre el lector privado del worker
/// contra SQLite en memoria; aquí usamos el esquema migrado y el comando Tauri
/// real para comprobar su escritura de ambos flags, incluidas combinaciones
/// asimétricas. La lectura final usa la misma consulta SQL que el worker.
/// No se hace público `resolve_embed_preferences` solo para probarlo; el guardián
/// estructural anterior protege la conexión hasta cada `DownloadRequest`.
/// No exigimos el default de la fila ausente: esa política puede cambiar.
#[tokio::test]
async fn persisted_embed_preferences_round_trip_both_ways_on_the_real_schema() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool = migrated_db(&temp).await;

    // Comando tauri real: get/update de audio_processing_settings
    // (src-tauri/src/commands/settings.rs:660-717). El worker lee esa misma fila.
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(1),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
    });
    let state = app.state::<AppState>();
    let saved = get_audio_processing_settings(state.clone())
        .await
        .expect("la fila sembrada debe leerse");

    // Sentido OFF: los dos flags apagan de forma independiente y persisten.
    let written = update_audio_processing_settings(
        state.clone(),
        syncify_tauri_lib::models::AudioProcessingSettings {
            embed_lyrics: false,
            embed_artwork: false,
            ..saved.clone()
        },
    )
    .await
    .expect("el UPDATE real debe aplicarse");
    assert!(
        !written.embed_lyrics && !written.embed_artwork,
        "el comando devuelve lo que escribió"
    );

    let (lyrics_off, artwork_off): (i64, i64) = sqlx::query_as(
        "SELECT embed_lyrics, embed_artwork FROM audio_processing_settings WHERE id = 1",
    )
    .fetch_one(&app.state::<AppState>().db)
    .await
    .expect("preferencias apagadas legibles");
    assert_eq!(
        (lyrics_off, artwork_off),
        (0, 0),
        "el usuario apaga ambas y la fila queda en 0/0, que es lo que el worker leerá"
    );

    // Sentido ON: volver a encender no se queda pegado en el estado apagado,
    // y cada flag se mueve por su cuenta (su único sentido legítimo).
    let asymmetric = update_audio_processing_settings(
        state.clone(),
        syncify_tauri_lib::models::AudioProcessingSettings {
            embed_lyrics: true,
            embed_artwork: false,
            ..saved.clone()
        },
    )
    .await
    .expect("el UPDATE real debe aplicarse");
    assert!(asymmetric.embed_lyrics, "letras encienden solas");
    assert!(
        !asymmetric.embed_artwork,
        "la portada sigue apagada: los flags no van atados"
    );

    let written_back = update_audio_processing_settings(
        state,
        syncify_tauri_lib::models::AudioProcessingSettings {
            embed_lyrics: true,
            embed_artwork: true,
            ..saved.clone()
        },
    )
    .await
    .expect("el UPDATE real debe aplicarse");
    let (lyrics_on, artwork_on): (i64, i64) = sqlx::query_as(
        "SELECT embed_lyrics, embed_artwork FROM audio_processing_settings WHERE id = 1",
    )
    .fetch_one(&app.state::<AppState>().db)
    .await
    .expect("preferencias encendidas legibles");
    assert_eq!(
        (lyrics_on, artwork_on),
        (1, 1),
        "volver a encender deja 1/1, que el worker traduce a (true, true)"
    );
    assert!(
        written_back.embed_lyrics && written_back.embed_artwork,
        "el comando devuelve el estado encendido"
    );
}
