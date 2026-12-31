//! Integration test suite for Sprint S120B: Download Commands & CLI Flags Backend Integration
//!
//! Validates:
//! 1. Unified `get_download_settings` and `save_download_settings` roundtrip.
//! 2. Synchronization of `max_concurrent_downloads` between settings, SQLite, and `DownloadWorkerState`.
//! 3. `update_quality_preference` and `update_fallback_action` persistence.
//! 4. `force_redownload_tracks`, `clear_download_history`, and `reset_download_history` lifecycle.
//! 5. Fine-grained `get_sidecar_settings` and `update_sidecar_settings` flags.
//! 6. Configured download directory resolution in library layout and promotion.

use sqlx::sqlite::SqlitePool;
use std::sync::Arc;
use syncify_core_domain::{FolderFileTemplateConfig, LibraryLayout, TrackLayoutContext};
use syncify_tauri_lib::commands::{
    perform_clear_download_history, perform_force_redownload_tracks, perform_get_download_settings,
    perform_get_service_preferred_accounts, perform_get_sidecar_settings,
    perform_reset_download_history, perform_save_download_settings, perform_save_setting,
    perform_set_max_concurrent_downloads, perform_set_service_preferred_account,
    perform_update_sidecar_settings, resolve_effective_download_paths, DownloadSettingsDto,
    SidecarSettingsDto,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tempfile::TempDir;

/// Helper to create an in-memory test database with full migrations and baseline data
async fn setup_test_app_state(initial_concurrency: usize) -> (AppState, SqlitePool, TempDir) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Baseline service preferences
    sqlx::query("INSERT OR IGNORE INTO service_preferences (service_name, priority, auto_import_enabled) VALUES ('qobuz', 1, 1), ('tidal', 2, 1), ('spotify', 3, 1)")
        .execute(&pool).await.unwrap();

    // Baseline accounts
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz Test', 'qobuz@test.com', 1)")
        .execute(&pool).await.unwrap();

    let temp_dir = TempDir::new().expect("Failed to create tempdir");
    let base_path = temp_dir.path().to_string_lossy().to_string();

    // Seed folder_settings with temp path
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(&base_path)
        .execute(&pool)
        .await
        .unwrap();

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(initial_concurrency),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };

    (state, pool, temp_dir)
}

#[tokio::test]
async fn test_download_settings_roundtrip_and_worker_synchronization() {
    let (state, pool, temp_dir) = setup_test_app_state(2).await;
    let base_path = temp_dir.path().to_string_lossy().to_string();

    // Verify initial state
    assert_eq!(state.worker_state.max_concurrent(), 2);
    let initial_settings = perform_get_download_settings(&state)
        .await
        .expect("get_download_settings should succeed");

    // SB01 (#199): el DTO muestra la superficie canónica (sync_settings,
    // semilla 3), no el estado vivo del worker (2).
    assert_eq!(initial_settings.max_concurrent_downloads, 3);
    assert!(
        !initial_settings.embed_animated_cover,
        "#623: embedding the animated FLAC cover is off by default"
    );
    assert!(
        initial_settings.download_path_configured,
        "setup_test_app_state seeds folder_settings.base_folder so download_path_configured is true"
    );

    // Update settings with custom configuration
    let new_custom_path = format!("{}/CustomMusicLibrary", base_path);
    let modified_settings = DownloadSettingsDto {
        download_path: new_custom_path.clone(),
        temporary_root: Some(format!("{}/.staging", base_path)),
        folder_template: "{AlbumArtist}/{Year} - {Album}".to_string(),
        file_template: "{DiscNumber}-{TrackNumber:pad2} {Title}".to_string(),
        artist_separator: " / ".to_string(),
        replace_spaces_with: Some("_".to_string()),
        max_path_length: 240,
        fallback_action: "skip".to_string(),
        max_concurrent_downloads: 5,
        retry_failed: true,
        organize_by_artist: true,
        organize_by_album: true,
        generate_lyrics_lrc: true,
        generate_cover_art: true,
        generate_animated_cover: false,
        embed_animated_cover: true,
        generate_booklet: false,
        generate_artist_sidecars: true,
        library_root: None,
        staging_root: None,
        path_status: None,
        free_space_bytes: None,
        download_path_configured: false,
    };

    let saved_settings = perform_save_download_settings(&state, modified_settings.clone())
        .await
        .expect("save_download_settings should succeed");
    assert!(
        saved_settings.download_path_configured,
        "Saved custom download path must mark download_path_configured = true"
    );

    // 1. Assert worker state was updated live to 5
    assert_eq!(state.worker_state.max_concurrent(), 5);

    // 2. Assert return value matches saved configuration
    assert_eq!(saved_settings.download_path, new_custom_path);
    assert_eq!(saved_settings.max_concurrent_downloads, 5);
    assert_eq!(
        saved_settings.folder_template,
        "{AlbumArtist}/{Year} - {Album}"
    );
    assert_eq!(
        saved_settings.file_template,
        "{DiscNumber}-{TrackNumber:pad2} {Title}"
    );
    assert_eq!(saved_settings.artist_separator, " / ");
    assert_eq!(saved_settings.replace_spaces_with, Some("_".to_string()));
    assert_eq!(saved_settings.max_path_length, 240);
    assert_eq!(saved_settings.fallback_action, "skip");
    // #197 (SB02): auto_download_favorites fuera del DTO de descargas.
    assert_eq!(saved_settings.generate_animated_cover, false);
    assert!(
        saved_settings.embed_animated_cover,
        "#623: the opt-in embed flag round-trips"
    );
    assert_eq!(saved_settings.generate_booklet, false);

    // 3. Verify SQLite tables persistence directly
    let db_folder_base: String =
        sqlx::query_scalar("SELECT base_folder FROM folder_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_folder_base, new_custom_path);

    let db_sync_max: i32 =
        sqlx::query_scalar("SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_sync_max, 5);

    // SB01 (#199): sin copia en la KV; sync_settings es la única superficie.
    let db_kv_concurrent: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'dl_concurrent_downloads'")
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(db_kv_concurrent.is_none(), "no KV copy of concurrency");
}

#[tokio::test]
async fn test_set_max_concurrent_downloads_command_persists() {
    let (state, pool, _temp) = setup_test_app_state(3).await;

    let res = perform_set_max_concurrent_downloads(&state, 4)
        .await
        .expect("set_max_concurrent_downloads should succeed");
    assert_eq!(res, 4);

    // Verify worker in memory
    assert_eq!(state.worker_state.max_concurrent(), 4);

    // Verify sync_settings in DB
    let sync_max: i32 =
        sqlx::query_scalar("SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sync_max, 4);

    // Verify settings KV in DB — SB01: sin copia; sync_settings es la única
    // superficie del límite concurrente.
    let kv_val: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'dl_concurrent_downloads'")
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(kv_val.is_none(), "no KV copy of concurrency");
}

#[tokio::test]
async fn test_force_redownload_and_clear_history_commands() {
    let (state, pool, temp_dir) = setup_test_app_state(3).await;

    // Create test artists, albums, tracks
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Redownload Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Redownload Album', '123456789012') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();

    let track_id_1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 1', ?, 'USRC1001') RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let track_id_2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 2', ?, 'USRC1002') RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary'), (?, ?, 'primary')")
        .bind(track_id_1).bind(artist_id)
        .bind(track_id_2).bind(artist_id)
        .execute(&pool).await.unwrap();

    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qobuz_1', 'FLAC', 24, 96000, 100, 1), (?, 2, 'qobuz_2', 'FLAC', 24, 96000, 100, 1)")
        .bind(track_id_1)
        .bind(track_id_2)
        .execute(&pool).await.unwrap();

    let fake_file_1 = temp_dir.path().join("Track1.flac");
    std::fs::write(&fake_file_1, b"fLaCdummy1").unwrap();
    let fake_file_2 = temp_dir.path().join("Track2.flac");
    std::fs::write(&fake_file_2, b"fLaCdummy2").unwrap();

    // Insert history in downloads table
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_size_bytes, bit_depth, sample_rate, downloaded_at) VALUES (?, 2, ?, 1024, 24, 96000, CURRENT_TIMESTAMP)")
        .bind(track_id_1)
        .bind(fake_file_1.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_size_bytes, bit_depth, sample_rate, downloaded_at) VALUES (?, 2, ?, 1024, 24, 96000, CURRENT_TIMESTAMP)")
        .bind(track_id_2)
        .bind(fake_file_2.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();

    // Insert completed queue entries
    sqlx::query("INSERT INTO download_queue (track_id, status, progress_percent) VALUES (?, 'complete', 100.0), (?, 'complete', 100.0)")
        .bind(track_id_1)
        .bind(track_id_2)
        .execute(&pool)
        .await
        .unwrap();

    let initial_download_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(initial_download_count, 2);

    // 1. Force re-download track 1
    let requeued = perform_force_redownload_tracks(
        &state,
        vec![track_id_1],
        Some(70),
        Some("hires".to_string()),
    )
    .await
    .expect("force_redownload_tracks should succeed");

    assert_eq!(requeued, 1);

    // #563: la fila y el fichero anteriores se conservan hasta que la nueva
    // descarga se promueva; un fallo deja la pista reproducible en local.
    let count_t1: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id_1)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count_t1, 1);

    // Track 1 should now be queued in download_queue with priority 70
    let queue_status: (String, i64) =
        sqlx::query_as("SELECT status, priority FROM download_queue WHERE track_id = ?")
            .bind(track_id_1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(queue_status.0, "queued");
    assert_eq!(queue_status.1, 70);

    // Track 2 is still in downloads table
    let count_t2: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE track_id = ?")
        .bind(track_id_2)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count_t2, 1);

    // 2. Clear specific download history (clears from download_queue, preserving downloads ledger)
    let cleared_count = perform_clear_download_history(&state.db, Some(vec![track_id_2]))
        .await
        .expect("clear_download_history should succeed");
    assert_eq!(cleared_count, 1);

    // El ledger de downloads sigue intacto: la re-descarga de la pista 1 aún
    // no se ha promovido, así que conserva su fila anterior (#563).
    let total_downloads_after_clear: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total_downloads_after_clear, 2);

    // download_queue history for track 2 is removed
    let queue_count_t2: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM download_queue WHERE track_id = ? AND status = 'complete'",
    )
    .bind(track_id_2)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(queue_count_t2, 0);

    // 3. Reset download history
    let reset_msg = perform_reset_download_history(&state.db)
        .await
        .expect("reset_download_history should succeed");
    assert!(reset_msg.contains("reset successfully"));
}

#[tokio::test]
async fn test_configured_download_path_respected_in_library_layout() {
    let (state, _pool, temp_dir) = setup_test_app_state(3).await;
    let custom_library_dir = temp_dir.path().join("CustomAudioTarget");
    std::fs::create_dir_all(&custom_library_dir).unwrap();

    let custom_path_str = custom_library_dir.to_string_lossy().to_string();

    let settings_to_save = DownloadSettingsDto {
        download_path: custom_path_str.clone(),
        temporary_root: Some(
            temp_dir
                .path()
                .join(".staging")
                .to_string_lossy()
                .to_string(),
        ),
        folder_template: "{Artist}/{Album}".to_string(),
        file_template: "{TrackNumber:pad2} - {Title}".to_string(),
        artist_separator: ", ".to_string(),
        replace_spaces_with: None,
        max_path_length: 255,
        fallback_action: "try_next".to_string(),
        max_concurrent_downloads: 3,
        retry_failed: true,
        organize_by_artist: true,
        organize_by_album: true,
        generate_lyrics_lrc: true,
        generate_cover_art: true,
        generate_animated_cover: true,
        embed_animated_cover: false,
        generate_booklet: true,
        generate_artist_sidecars: true,
        library_root: None,
        staging_root: None,
        path_status: None,
        free_space_bytes: None,
        download_path_configured: false,
    };

    let active_settings = perform_save_download_settings(&state, settings_to_save)
        .await
        .unwrap();

    assert_eq!(active_settings.download_path, custom_path_str);

    // Verify LibraryLayout uses configured base folder
    let layout_config = FolderFileTemplateConfig {
        folder_template: active_settings.folder_template,
        file_template: active_settings.file_template,
        artist_separator: active_settings.artist_separator,
        replace_spaces_with: active_settings.replace_spaces_with,
        max_path_length: active_settings.max_path_length as usize,
    };

    let layout = LibraryLayout::with_config(
        std::path::Path::new(&active_settings.download_path),
        layout_config,
    );

    let ctx = TrackLayoutContext {
        artist: "Pink Floyd",
        album_artist: Some("Pink Floyd"),
        album: "The Dark Side of the Moon",
        title: "Money",
        year: Some(1973),
        original_date: Some("1973-03-01"),
        track_number: 6,
        track_total: Some(10),
        disc_number: 1,
        total_discs: 1,
        format: "flac",
        bit_depth: Some(24),
        sample_rate: Some(96000.0),
        ..Default::default()
    };

    let resolved_path = layout.resolve_track_path(&ctx);
    assert!(
        resolved_path.starts_with(&custom_library_dir),
        "Track path must be inside configured custom directory"
    );
    assert!(resolved_path.to_string_lossy().contains("Pink Floyd"));
    assert!(resolved_path
        .to_string_lossy()
        .contains("The Dark Side of the Moon"));
    assert!(resolved_path.to_string_lossy().contains("06 - Money.flac"));
}

#[tokio::test]
async fn test_effective_paths_deterministic_priority_and_compatibility() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // 1. Initial State: folder_settings is blank, settings table has no paths -> OS default
    let eff_default = resolve_effective_download_paths(&pool)
        .await
        .expect("Default resolution must succeed");
    assert!(!eff_default.library_root.is_empty());
    assert!(!eff_default.download_path_configured);
    assert!(eff_default.staging_root.ends_with(".staging"));
    assert_eq!(eff_default.path_status, "valid");

    // Fresh DB DTO also exposes download_path_configured = false while preserving the fallback path
    let fresh_state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(3),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let fresh_dto = perform_get_download_settings(&fresh_state)
        .await
        .expect("get_download_settings must succeed on fresh DB");
    assert_eq!(fresh_dto.download_path, eff_default.library_root);
    assert!(!fresh_dto.download_path_configured);

    // 2. Compatibility Layer: Legacy `download_path` key in settings table
    sqlx::query("INSERT INTO settings (key, value) VALUES ('download_path', 'C:/LegacyMusicPath')")
        .execute(&pool)
        .await
        .unwrap();
    let eff_legacy_1 = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_legacy_1.library_root, "C:/LegacyMusicPath");
    assert!(eff_legacy_1.download_path_configured);
    let exp_stg_1 = std::path::Path::new("C:/LegacyMusicPath")
        .join(".staging")
        .to_string_lossy()
        .to_string();
    assert_eq!(eff_legacy_1.staging_root, exp_stg_1);

    // 3. Priority: `dl_download_path` takes precedence over legacy `download_path`
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_download_path', 'C:/NewerDlPath')")
        .execute(&pool)
        .await
        .unwrap();
    let eff_legacy_2 = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_legacy_2.library_root, "C:/NewerDlPath");

    // 4. Canonical Authority: `folder_settings.base_folder` has absolute priority over settings table
    sqlx::query("UPDATE folder_settings SET base_folder = 'D:/CanonicalLibrary' WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let eff_canonical = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_canonical.library_root, "D:/CanonicalLibrary");
    assert!(eff_canonical.download_path_configured);
    let exp_stg_canon = std::path::Path::new("D:/CanonicalLibrary")
        .join(".staging")
        .to_string_lossy()
        .to_string();
    assert_eq!(eff_canonical.staging_root, exp_stg_canon);

    // 5. Anti-drift Guard: Saving blank or stale legacy key does NOT wipe canonical configured path
    perform_save_setting(&pool, "dl_download_path".to_string(), "".to_string())
        .await
        .unwrap();
    let eff_preserved = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_preserved.library_root, "D:/CanonicalLibrary");
}

#[tokio::test]
async fn test_save_download_settings_leaves_a_single_trace() {
    let (state, pool, temp_dir) = setup_test_app_state(2).await;
    let new_path = temp_dir
        .path()
        .join("SyncedTarget")
        .to_string_lossy()
        .to_string();

    let settings = DownloadSettingsDto {
        download_path: new_path.clone(),
        temporary_root: None,
        folder_template: "{Artist}/{Album}".to_string(),
        file_template: "{Title}".to_string(),
        artist_separator: ", ".to_string(),
        replace_spaces_with: None,
        max_path_length: 255,
        fallback_action: "skip".to_string(),
        max_concurrent_downloads: 3,
        retry_failed: true,
        organize_by_artist: true,
        organize_by_album: true,
        generate_lyrics_lrc: true,
        generate_cover_art: true,
        generate_animated_cover: false,
        embed_animated_cover: false,
        generate_booklet: false,
        generate_artist_sidecars: true,
        library_root: None,
        staging_root: None,
        path_status: None,
        free_space_bytes: None,
        download_path_configured: false,
    };

    let _ = perform_save_download_settings(&state, settings)
        .await
        .unwrap();

    // SB01 (#199): rastro único — folder_settings es la única superficie de
    // la ruta; las claves legacy de la KV no reciben copia.
    let base_folder: String =
        sqlx::query_scalar("SELECT base_folder FROM folder_settings WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(base_folder, new_path);

    for key in ["dl_download_path", "download_dir", "download_path"] {
        let mirror: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&pool)
            .await
            .unwrap();
        assert!(mirror.is_none(), "KV key {key} must not be written anymore");
    }
}

#[tokio::test]
async fn test_service_preferred_account_roundtrip_and_validation() {
    let (_state, pool, _temp_dir) = setup_test_app_state(2).await;

    // A second Qobuz account and a Tidal account, to prove service ownership
    // is validated (the table's FK alone only knows the account exists).
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 2, 'Qobuz Second', 'qobuz2@test.com', 1)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (4, 3, 'Tidal Test', 'tidal@test.com', 1)")
        .execute(&pool)
        .await
        .unwrap();

    assert!(
        perform_get_service_preferred_accounts(&pool)
            .await
            .unwrap()
            .is_empty(),
        "a fresh database has no service preference"
    );

    let saved = perform_set_service_preferred_account(&pool, "qobuz".to_string(), Some(2))
        .await
        .expect("preference is saved")
        .expect("saved row is returned");
    assert_eq!(saved.service_name, "qobuz");
    assert_eq!(saved.account_id, 2);

    // Upsert keeps one row per service.
    let replaced = perform_set_service_preferred_account(&pool, "Qobuz".to_string(), Some(3))
        .await
        .expect("preference is updated")
        .expect("updated row is returned");
    assert_eq!(replaced.service_name, "qobuz");
    assert_eq!(replaced.account_id, 3);
    let rows = perform_get_service_preferred_accounts(&pool).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].account_id, 3);

    // Clearing removes the row instead of persisting a sentinel.
    assert!(
        perform_set_service_preferred_account(&pool, "qobuz".to_string(), None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(perform_get_service_preferred_accounts(&pool)
        .await
        .unwrap()
        .is_empty());

    // An account from another service cannot be preferred for this one.
    assert!(
        perform_set_service_preferred_account(&pool, "qobuz".to_string(), Some(4))
            .await
            .is_err(),
        "Tidal account must not become Qobuz's preferred account"
    );
    assert!(
        perform_set_service_preferred_account(&pool, "unknown".to_string(), Some(2))
            .await
            .is_err(),
        "unknown service must be rejected"
    );
}

#[tokio::test]
async fn test_resolve_effective_download_paths_respects_temp_dir_configuration() {
    let (_state, pool, temp_dir) = setup_test_app_state(2).await;

    // 1. Initial resolution without temp_dir -> defaults to {canonical_root}/.staging
    let eff = resolve_effective_download_paths(&pool).await.unwrap();
    let expected_default_staging = temp_dir
        .path()
        .join(".staging")
        .to_string_lossy()
        .to_string();
    assert_eq!(eff.staging_root, expected_default_staging);

    // 2. Set generic temp_dir
    let custom_temp_1 = temp_dir
        .path()
        .join("CustomTemp1")
        .to_string_lossy()
        .to_string();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('temp_dir', ?)")
        .bind(&custom_temp_1)
        .execute(&pool)
        .await
        .unwrap();

    let eff_temp1 = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_temp1.staging_root, custom_temp_1);

    // 3. Set dl_temp_dir -> should take priority over temp_dir
    let custom_dl_temp = temp_dir
        .path()
        .join("CustomDlTemp")
        .to_string_lossy()
        .to_string();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_temp_dir', ?)")
        .bind(&custom_dl_temp)
        .execute(&pool)
        .await
        .unwrap();

    let eff_dl_temp = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_dl_temp.staging_root, custom_dl_temp);

    // 4. If dl_temp_dir is empty or whitespace, fallback to temp_dir
    sqlx::query("UPDATE settings SET value = '   ' WHERE key = 'dl_temp_dir'")
        .execute(&pool)
        .await
        .unwrap();

    let eff_fallback = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(eff_fallback.staging_root, custom_temp_1);

    // 5. If both are cleared/whitespace, fallback to {canonical_root}/.staging
    sqlx::query("UPDATE settings SET value = '' WHERE key = 'temp_dir'")
        .execute(&pool)
        .await
        .unwrap();

    let eff_canonical_fallback = resolve_effective_download_paths(&pool).await.unwrap();
    assert_eq!(
        eff_canonical_fallback.staging_root,
        expected_default_staging
    );
}

#[tokio::test]
async fn test_sidecar_settings_embed_animated_cover_defaults_false_and_roundtrips() {
    let (_state, pool, _temp_dir) = setup_test_app_state(2).await;

    let initial = perform_get_sidecar_settings(&pool).await.unwrap();
    assert!(initial.generate_animated_cover);
    assert!(
        !initial.embed_animated_cover,
        "#623: SidecarSettingsDto embed_animated_cover must default to false"
    );

    let updated = perform_update_sidecar_settings(
        &pool,
        SidecarSettingsDto {
            embed_animated_cover: true,
            ..initial
        },
    )
    .await
    .unwrap();
    assert!(
        updated.embed_animated_cover,
        "#623: perform_update_sidecar_settings must persist and return dl_embed_animated_cover=true"
    );

    let reloaded = perform_get_sidecar_settings(&pool).await.unwrap();
    assert!(
        reloaded.embed_animated_cover,
        "#623: perform_get_sidecar_settings must read dl_embed_animated_cover from SQLite"
    );
}
