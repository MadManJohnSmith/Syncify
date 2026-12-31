//! LY03 (#184) — caché negativa persistente de resolución de letras.
//!
//! Upgrade real de la migración 0114 (`lyrics_resolution_failures`) y
//! comportamiento de la caché contra una BD `:memory:` migrada de verdad:
//! salto de Fuentes con fallo vigente, clasificación del motivo, redacción del
//! detalle y limpieza al cambiar la configuración.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada **no** demuestra que el
//! upgrade funcione. Molde de `migration_item_kinds_upgrade_test` (#166): el
//! fixture ejecuta la ruta REAL de migración (`MIGRATOR.run`, con su
//! `_sqlx_migrations`) truncada en 0113 sobre una BD limpia, siembra datos del
//! esquema vigente (pista y letra ya guardadas) y después aplica 0114 con el
//! `MIGRATOR` completo, que revalida los checksums registrados y comprueba que
//! la tabla nueva aparece sin tocar lo anterior: la letra guardada y la Marca de
//! borrado siguen intactas. La 0098 de Marcas de borrado no se edita y la caché
//! negativa no la sustituye; el número 0114 no se reutiliza (0113 lo ocupa
//! migration_item_kinds).

use sqlx::{Pool, Sqlite};

use std::sync::Arc;
use syncify_lyrics_domain::ResolutionStatus;
use syncify_lyrics_engine::{
    LyricsClient, LyricsEngineConfig, LyricsFailureKind, LyricsSourceFailure, LyricsSourceSetting,
    NoopHooks,
};
use syncify_tauri_lib::commands::{
    get_lyrics_config, load_lyrics_engine_config, reorder_lyrics_providers, update_lyrics_config,
    update_lyrics_provider,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::models::LyricsConfig;
use syncify_tauri_lib::services::lyrics_negative_cache::{
    active_failed_sources, record_failures, resolve_with_negative_cache, DownloadLyricsAttempt,
};
use syncify_tauri_lib::settings_defaults::reset_all_settings;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tauri::Manager;

const PREVIOUS_VERSION: i64 = 113;
const NEW_VERSION: i64 = 114;

async fn apply_pending_migrations(pool: &Pool<Sqlite>) {
    syncify_tauri_lib::db::run_test_migrations_through(pool, None).await;
}

async fn setup_pre_upgrade_db() -> Pool<Sqlite> {
    syncify_tauri_lib::db::test_memory_pool_through(Some(PREVIOUS_VERSION), true).await
}

/// Siembra el esquema vigente antes del upgrade: una pista con su letra ya
/// guardada y una Marca de borrado (0098) para otra pista.
async fn seed_legacy_lyrics(pool: &Pool<Sqlite>) {
    sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Legacy Song')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content)
         VALUES (1, 'lrc', 'line', 'lrclib_synced', '[00:01.00]legacy line')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO tracks (id, title) VALUES (2, 'Deleted Song')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (2, '*')")
        .execute(pool)
        .await
        .unwrap();
}

/// El esquema previo no conoce la tabla: el upgrade la crea (con su índice) y
/// deja intactas la letra guardada y la Marca de borrado, que son otra cosa.
#[tokio::test]
async fn test_0114_upgrade_adds_failure_registry_without_touching_history() {
    let pool = setup_pre_upgrade_db().await;
    seed_legacy_lyrics(&pool).await;

    let table_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'lyrics_resolution_failures'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        table_before, 0,
        "the previous schema has no failure registry"
    );

    apply_pending_migrations(&pool).await;

    let table_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'lyrics_resolution_failures'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(table_after, 1, "the upgrade creates the failure registry");

    let index: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' \
         AND name = 'idx_lyrics_resolution_failures_expires'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(index, 1, "the expiry index exists");

    let applied: (i64, i64) =
        sqlx::query_as("SELECT COUNT(*), MAX(success) FROM _sqlx_migrations WHERE version = ?")
            .bind(NEW_VERSION)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        applied,
        (1, 1),
        "0114 queda registrada como aplicada por la ruta real de sqlx"
    );
    let expected_previous = syncify_tauri_lib::db::test_migrator()
        .iter()
        .filter(|migration| migration.version <= PREVIOUS_VERSION)
        .count() as i64;
    let previous: (i64, i64) =
        sqlx::query_as("SELECT COUNT(*), MAX(version) FROM _sqlx_migrations WHERE version <= ?")
            .bind(PREVIOUS_VERSION)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        previous,
        (expected_previous, PREVIOUS_VERSION),
        "la base previa tenía las migraciones reales hasta 0113, no un esquema a mano"
    );

    let lyric: (String, String) =
        sqlx::query_as("SELECT source, content FROM lyrics WHERE track_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(lyric.0, "lrclib_synced", "the stored lyrics survive");
    assert_eq!(lyric.1, "[00:01.00]legacy line");

    let mark: (String,) =
        sqlx::query_as("SELECT format FROM lyrics_deletion_marks WHERE track_id = 2")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        mark.0, "*",
        "the tombstone is still a user intent, not a failure row"
    );
    let failures: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_resolution_failures WHERE track_id = 2")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(failures, 0, "the tombstone never becomes a negative entry");
}

/// BD migrada de verdad (0001–0114) para los tests de comportamiento: la tabla
/// de la caché negativa es la misma que verá la app, no una copia a mano.
async fn setup_migrated_db() -> Pool<Sqlite> {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song'), (2, 'Other')")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

fn create_test_app(pool: Pool<Sqlite>) -> tauri::App<tauri::test::MockRuntime> {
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

async fn insert_failure(pool: &Pool<Sqlite>, track_id: i64, provider_id: &str) {
    sqlx::query(
        "INSERT INTO lyrics_resolution_failures \
             (track_id, provider_id, reason, detail, expires_at) \
         VALUES (?, ?, 'not_found', 'stale', datetime('now', '+1 day'))",
    )
    .bind(track_id)
    .bind(provider_id)
    .execute(pool)
    .await
    .unwrap();
}

async fn failure_count(pool: &Pool<Sqlite>) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_resolution_failures")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Cliente hermético: Spotify Color sin sp_dc en los hooks falla antes de tocar
/// la red, así que el motivo queda clasificado sin contactar ningún servicio.
fn offline_client() -> LyricsClient {
    offline_client_with_retry_frequency("hourly")
}

fn offline_client_with_retry_frequency(retry_frequency: &str) -> LyricsClient {
    let mut config = LyricsEngineConfig::default();
    config.retry_frequency = retry_frequency.to_string();
    config.sources = vec![LyricsSourceSetting {
        provider_id: "spotify_color".to_string(),
        enabled: true,
        priority: 1,
    }];
    LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config)
}

/// Primera resolución: no hay letra, el fallo se guarda clasificado. Segunda:
/// la Fuente con fallo vigente se salta y no se vuelve a sondear.
#[tokio::test]
async fn resolution_records_classified_failure_and_second_attempt_skips_it() {
    let pool = setup_migrated_db().await;
    let client = offline_client();

    let first = resolve_with_negative_cache(
        &pool,
        &client,
        Some(1),
        "Artist",
        "Song",
        None,
        180.0,
        false,
    )
    .await
    .unwrap();
    assert_eq!(first.resolution.status, ResolutionStatus::NotFound);
    assert_eq!(first.skipped.len(), 0, "la primera pasada no salta nada");
    assert_eq!(first.failures.len(), 1);

    let (reason, detail): (String, String) = sqlx::query_as(
        "SELECT reason, detail FROM lyrics_resolution_failures \
         WHERE track_id = 1 AND provider_id = 'spotify_color'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        reason, "requires_auth",
        "el motivo llega clasificado a la BD"
    );
    assert!(
        detail.contains("token"),
        "el detalle conserva el diagnóstico: {detail}"
    );

    let second = resolve_with_negative_cache(
        &pool,
        &client,
        Some(1),
        "Artist",
        "Song",
        None,
        180.0,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        second.skipped,
        vec!["spotify_color".to_string()],
        "el fallo vigente se salta"
    );
    assert!(
        second.failures.is_empty(),
        "saltar una Fuente no produce un fallo nuevo"
    );
    let active = active_failed_sources(&pool, 1).await.unwrap();
    assert!(active.contains("spotify_color"));
}

/// #761: los interruptores y el formato no reclasifican nada; borrar la
/// evidencia al tocarlos vaciaría la lista que «Retry failed lookups» recorre.
#[tokio::test]
async fn toggles_and_storage_format_keep_the_failed_lookups() {
    let pool = setup_migrated_db().await;
    let app = create_test_app(pool.clone());
    let state = app.state::<AppState>();

    insert_failure(&pool, 1, "spotify_color").await;
    let mut config = get_lyrics_config(state.clone()).await.unwrap();
    config.retry_failed = !config.retry_failed;
    config.auto_fetch_on_import = !config.auto_fetch_on_import;
    config.storage_format = "database".to_string();
    update_lyrics_config(state.clone(), config).await.unwrap();

    assert_eq!(failure_count(&pool).await, 1);
}

/// #762: el interruptor de la letra nativa de Tidal se guarda y se lee, y el
/// motor lo recibe desde la configuración persistida.
#[tokio::test]
async fn tidal_native_toggle_round_trips_into_the_engine_config() {
    let pool = setup_migrated_db().await;
    let app = create_test_app(pool.clone());
    let state = app.state::<AppState>();

    let current = get_lyrics_config(state.clone()).await.unwrap();
    assert!(current.tidal_native_enabled, "activa por defecto");
    assert!(load_lyrics_engine_config(&pool).await.tidal_native_enabled);

    let mut off = current.clone();
    off.tidal_native_enabled = false;
    let saved = update_lyrics_config(state.clone(), off).await.unwrap();
    assert!(!saved.tidal_native_enabled);
    assert!(!load_lyrics_engine_config(&pool).await.tidal_native_enabled);
}

/// Cambiar idioma/cadencia, una Fuente o su prioridad invalida la evidencia
/// clasificada bajo la política anterior. El reset completo hace lo mismo
/// dentro de su transacción.
#[tokio::test]
async fn settings_changes_clear_the_negative_cache() {
    let pool = setup_migrated_db().await;
    let app = create_test_app(pool.clone());
    let state = app.state::<AppState>();

    insert_failure(&pool, 1, "spotify_color").await;
    update_lyrics_config(
        state.clone(),
        LyricsConfig {
            id: 1,
            min_sync_level: "none".to_string(),
            preferred_language: "es".to_string(),
            storage_format: "lrc".to_string(),
            auto_fetch_on_import: false,
            retry_failed: true,
            retry_frequency: "daily".to_string(),
            tidal_native_enabled: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        failure_count(&pool).await,
        0,
        "update_lyrics_config invalida la caché negativa"
    );

    insert_failure(&pool, 1, "spotify_color").await;
    update_lyrics_provider(state.clone(), "spotify_color".to_string(), true, 1)
        .await
        .unwrap();
    assert_eq!(
        failure_count(&pool).await,
        0,
        "update_lyrics_provider invalida la caché negativa"
    );

    insert_failure(&pool, 1, "spotify_color").await;
    reorder_lyrics_providers(
        state.clone(),
        vec!["lrclib_synced".to_string(), "spotify_color".to_string()],
    )
    .await
    .unwrap();
    assert_eq!(
        failure_count(&pool).await,
        0,
        "reorder_lyrics_providers invalida la caché negativa"
    );

    insert_failure(&pool, 1, "spotify_color").await;
    reset_all_settings(&pool).await.unwrap();
    assert_eq!(
        failure_count(&pool).await,
        0,
        "reset_all_settings invalida la caché negativa en su transacción"
    );
}

/// El detalle se redacta en la frontera de persistencia: aunque un llamador
/// construya el fallo con la URL cruda, la BD no guarda el `usertoken`.
#[tokio::test]
async fn persisted_detail_redacts_credentials() {
    let pool = setup_migrated_db().await;
    let failures = vec![LyricsSourceFailure {
        provider_id: "musixmatch_richsync".to_string(),
        kind: LyricsFailureKind::SourceUnavailable,
        detail: "error sending request for url \
                 (https://api.musixmatch.com/ws/1.1/matcher.lyrics.get?usertoken=SECRET123&format=json)"
            .to_string(),
    }];

    record_failures(&pool, 1, &failures, "daily").await.unwrap();

    let detail: String = sqlx::query_scalar(
        "SELECT detail FROM lyrics_resolution_failures \
         WHERE track_id = 1 AND provider_id = 'musixmatch_richsync'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !detail.contains("SECRET123"),
        "el token no llega a la BD: {detail}"
    );
    assert!(
        detail.contains("usertoken=[REDACTED]"),
        "el parámetro queda redactado: {detail}"
    );
}

/// Una descarga sabe la pista al final: el motivo se escribe entonces, una letra
/// posterior lo borra y la Marca de borrado del usuario no deja rastro.
#[tokio::test]
async fn a_download_writes_its_reasons_and_a_later_lyric_clears_them() {
    let pool = setup_migrated_db().await;
    let service = syncify_lyrics_engine::LyricsPipelineService::with_client(offline_client());
    let mut missing = service
        .resolve_lyrics_and_sidecar("Download Artist", "Download Song", None, 180.0)
        .await
        .unwrap();
    missing.failures[0].kind = LyricsFailureKind::SourceUnavailable;

    let mut attempt = DownloadLyricsAttempt::start();
    attempt.observe(&missing);
    attempt.record(&pool, 1).await;
    let reason: String =
        sqlx::query_scalar("SELECT reason FROM lyrics_resolution_failures WHERE track_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(reason, "source_unavailable");

    // Sin haber llegado a buscar no hay nada que decir.
    DownloadLyricsAttempt::start().record(&pool, 1).await;
    assert_eq!(failure_count(&pool).await, 1);

    let mut found = missing.clone();
    found.resolution.status = ResolutionStatus::Resolved;
    let mut attempt = DownloadLyricsAttempt::start();
    attempt.observe(&found);
    attempt.record(&pool, 1).await;
    assert_eq!(failure_count(&pool).await, 0);

    sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (1, '*')")
        .execute(&pool)
        .await
        .unwrap();
    let mut attempt = DownloadLyricsAttempt::start();
    attempt.observe(&missing);
    attempt.record(&pool, 1).await;
    assert_eq!(failure_count(&pool).await, 0);
}
