use super::*;

// Settings Commands - submodule of crate::commands
//
// Service preferences, sync, quality, folder, lyrics settings

// ==============================================
// SPRINT 1: SERVICE PREFERENCES & SYNC SETTINGS
// ==============================================

use crate::models::{MetadataPreferences, ServicePreference, ServiceSyncSettings, SyncSettings};

/// Perform get service preferences ordered by priority
///
/// Helper interno compartido: no lleva `#[tauri::command]` porque no se
/// registra en `generate_handler!`; el comando registrado es
/// `get_service_preferences` (#197: atributo sin registro fuera).
pub async fn perform_get_service_preferences(
    db: &crate::DbPool,
) -> Result<Vec<ServicePreference>, String> {
    sqlx::query_as::<_, ServicePreference>(
        "SELECT id, service_name, priority, auto_import_enabled FROM service_preferences ORDER BY priority ASC"
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Get all service preferences ordered by priority
#[tauri::command]
pub async fn get_service_preferences(
    state: State<'_, AppState>,
) -> Result<Vec<ServicePreference>, String> {
    tracing::info!("get_service_preferences called");
    perform_get_service_preferences(&state.db).await
}

/// Update a service preference's auto-import setting
#[tauri::command]
pub async fn update_service_preference(
    state: State<'_, AppState>,
    service_name: String,
    auto_import_enabled: bool,
) -> Result<ServicePreference, String> {
    tracing::info!(
        "update_service_preference: {} -> {}",
        service_name,
        auto_import_enabled
    );

    perform_update_service_preference(&state.db, &service_name, auto_import_enabled).await
}

/// Guarda «Auto-import favorites» de un servicio. Apple Music no tiene fila de
/// fábrica en `service_preferences`: la primera vez se crea al final del orden.
pub async fn perform_update_service_preference(
    db: &sqlx::SqlitePool,
    service_name: &str,
    auto_import_enabled: bool,
) -> Result<ServicePreference, String> {
    sqlx::query(
        "INSERT INTO service_preferences (service_name, priority, auto_import_enabled)
         VALUES (?, 99, ?)
         ON CONFLICT(service_name) DO UPDATE SET
           auto_import_enabled = excluded.auto_import_enabled, updated_at = CURRENT_TIMESTAMP",
    )
    .bind(service_name)
    .bind(auto_import_enabled)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    sqlx::query_as::<_, ServicePreference>(
        "SELECT id, service_name, priority, auto_import_enabled FROM service_preferences WHERE service_name = ?"
    )
    .bind(service_name)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Fetch error: {}", e))
}

/// Perform reorder service priorities
pub async fn perform_reorder_service_priorities(
    db: &crate::DbPool,
    service_names: Vec<String>,
) -> Result<Vec<ServicePreference>, String> {
    tracing::info!("perform_reorder_service_priorities: {:?}", service_names);

    for (index, name) in service_names.iter().enumerate() {
        sqlx::query(
            "UPDATE service_preferences SET priority = ?, updated_at = CURRENT_TIMESTAMP WHERE service_name = ?"
        )
        .bind((index + 1) as i32)
        .bind(name)
        .execute(db)
        .await
        .map_err(|e| format!("Reorder error: {}", e))?;
    }

    perform_get_service_preferences(db).await
}

/// Reorder service priorities based on the provided order
#[tauri::command]
pub async fn reorder_service_priorities(
    state: State<'_, AppState>,
    service_names: Vec<String>,
) -> Result<Vec<ServicePreference>, String> {
    perform_reorder_service_priorities(&state.db, service_names).await
}

/// Get global sync settings
#[tauri::command]
pub async fn get_sync_settings(state: State<'_, AppState>) -> Result<SyncSettings, String> {
    tracing::info!("get_sync_settings called");

    sqlx::query_as::<_, SyncSettings>(
        "SELECT id, auto_sync_enabled, sync_interval_value, sync_interval_unit, sync_on_startup,
         background_download, max_concurrent_downloads, rate_limit_delay_ms,
         pause_on_metered, pause_on_low_battery FROM sync_settings WHERE id = 1",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Update global sync settings
#[tauri::command]
pub async fn update_sync_settings(
    state: State<'_, AppState>,
    settings: SyncSettings,
) -> Result<SyncSettings, String> {
    tracing::info!("update_sync_settings called");
    perform_update_sync_settings(&state, settings).await
}

/// SB01 (#199): sync_settings es la superficie canónica del límite
/// concurrente. El worker se sincroniza en vivo (estado de ejecución, no otra
/// superficie); ni advanced_settings ni la KV reciben copia.
pub async fn perform_update_sync_settings(
    state: &AppState,
    settings: SyncSettings,
) -> Result<SyncSettings, String> {
    sqlx::query(
        "UPDATE sync_settings SET auto_sync_enabled = ?, sync_interval_value = ?, sync_interval_unit = ?,
         sync_on_startup = ?, background_download = ?, max_concurrent_downloads = ?, rate_limit_delay_ms = ?,
         pause_on_metered = ?, pause_on_low_battery = ?,
         updated_at = CURRENT_TIMESTAMP WHERE id = 1"
    )
    .bind(settings.auto_sync_enabled)
    .bind(settings.sync_interval_value)
    .bind(&settings.sync_interval_unit)
    .bind(settings.sync_on_startup)
    .bind(settings.background_download)
    .bind(settings.max_concurrent_downloads)
    .bind(settings.rate_limit_delay_ms)
    .bind(settings.pause_on_metered)
    .bind(settings.pause_on_low_battery)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    let max_concurrency = (settings.max_concurrent_downloads as usize).max(1);
    state.worker_state.set_max_concurrent(max_concurrency);

    sqlx::query_as::<_, SyncSettings>(
        "SELECT id, auto_sync_enabled, sync_interval_value, sync_interval_unit, sync_on_startup,
         background_download, max_concurrent_downloads, rate_limit_delay_ms,
         pause_on_metered, pause_on_low_battery FROM sync_settings WHERE id = 1",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Get per-service sync settings
#[tauri::command]
pub async fn get_service_sync_settings(
    state: State<'_, AppState>,
) -> Result<Vec<ServiceSyncSettings>, String> {
    tracing::info!("get_service_sync_settings called");

    // #197: la columna `incremental_sync` (DEFAULT 1, no migrada) deja de
    // leerse: ningún código la consultaba para decidir el recorrido del sync.
    sqlx::query_as::<_, ServiceSyncSettings>(
        r#"SELECT id, service_name, sync_favorites, sync_playlists, sync_albums,
                  IFNULL(sync_favorite_artists, 1) as sync_favorite_artists,
                  IFNULL(sync_purchases, 0) as sync_purchases,
                  IFNULL(sync_library_history, 0) as sync_library_history,
                  IFNULL(sync_include_appearances, 0) as sync_include_appearances,
                  last_synced
           FROM service_sync_settings"#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Helper to update per-service sync settings in DB
pub async fn perform_update_service_sync_settings(
    db: &sqlx::SqlitePool,
    service_name: &str,
    sync_favorites: bool,
    sync_playlists: bool,
    sync_albums: bool,
) -> Result<ServiceSyncSettings, String> {
    // #197: `incremental_sync` ya no se escribe; el UPDATE conservará el valor
    // huérfano previo de la columna (DEFAULT 1) hasta su retirada de esquema.
    sqlx::query(
        "UPDATE service_sync_settings SET sync_favorites = ?, sync_playlists = ?, sync_albums = ?,
         updated_at = CURRENT_TIMESTAMP WHERE service_name = ?",
    )
    .bind(sync_favorites)
    .bind(sync_playlists)
    .bind(sync_albums)
    .bind(service_name)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    sqlx::query_as::<_, ServiceSyncSettings>(
        r#"SELECT id, service_name, sync_favorites, sync_playlists, sync_albums,
                  IFNULL(sync_favorite_artists, 1) as sync_favorite_artists,
                  IFNULL(sync_purchases, 0) as sync_purchases,
                  IFNULL(sync_library_history, 0) as sync_library_history,
                  IFNULL(sync_include_appearances, 0) as sync_include_appearances,
                  last_synced
           FROM service_sync_settings WHERE service_name = ?"#,
    )
    .bind(service_name)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Fetch error: {}", e))
}

/// Update per-service sync settings
#[tauri::command]
pub async fn update_service_sync_settings(
    state: State<'_, AppState>,
    service_name: String,
    sync_favorites: bool,
    sync_playlists: bool,
    sync_albums: bool,
) -> Result<ServiceSyncSettings, String> {
    tracing::info!("update_service_sync_settings: {}", service_name);
    perform_update_service_sync_settings(
        &state.db,
        &service_name,
        sync_favorites,
        sync_playlists,
        sync_albums,
    )
    .await
}

/// Helper to get granular import preferences for a service from DB
pub async fn perform_get_service_import_preferences(
    db: &sqlx::SqlitePool,
    service_name: &str,
) -> Result<ImportPreferences, String> {
    // #197: `incremental_sync` fuera del contrato; el sync siempre es
    // recorrido completo (spec #64 / A-03 del PLAN post-beta).
    let row: Option<(bool, bool, bool, bool, bool, bool, bool)> = sqlx::query_as(
        r#"SELECT IFNULL(sync_favorites, 1),
                  IFNULL(sync_albums, 1),
                  IFNULL(sync_favorite_artists, 1),
                  IFNULL(sync_playlists, 1),
                  IFNULL(sync_purchases, 0),
                  IFNULL(sync_library_history, 0),
                  IFNULL(sync_include_appearances, 0)
           FROM service_sync_settings
           WHERE service_name = ?"#,
    )
    .bind(service_name)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error fetching import preferences: {}", e))?;

    match row {
        Some((fav_t, fav_a, fav_art, pl, pur, lib_hist, inc_app)) => Ok(ImportPreferences {
            service_name: service_name.to_string(),
            favorite_tracks: fav_t,
            favorite_albums: fav_a,
            favorite_artists: fav_art,
            playlists: pl,
            purchases: pur,
            library_history: lib_hist,
            include_appearances: inc_app,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        }),
        None => Ok(ImportPreferences {
            service_name: service_name.to_string(),
            ..ImportPreferences::default()
        }),
    }
}

/// Helper to update granular import preferences for a service in DB
pub async fn perform_update_service_import_preferences(
    db: &sqlx::SqlitePool,
    prefs: ImportPreferences,
) -> Result<ImportPreferences, String> {
    // #197: `incremental_sync` fuera de la superficie; la columna con DEFAULT 1
    // conserva su valor huérfano en filas existentes sin que nada lo lea.
    sqlx::query(
        r#"INSERT INTO service_sync_settings
           (service_name, sync_favorites, sync_albums, sync_favorite_artists, sync_playlists, sync_purchases, sync_library_history, sync_include_appearances)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(service_name) DO UPDATE SET
               sync_favorites = excluded.sync_favorites,
               sync_albums = excluded.sync_albums,
               sync_favorite_artists = excluded.sync_favorite_artists,
               sync_playlists = excluded.sync_playlists,
               sync_purchases = excluded.sync_purchases,
               sync_library_history = excluded.sync_library_history,
               sync_include_appearances = excluded.sync_include_appearances"#
    )
    .bind(&prefs.service_name)
    .bind(prefs.favorite_tracks)
    .bind(prefs.favorite_albums)
    .bind(prefs.favorite_artists)
    .bind(prefs.playlists)
    .bind(prefs.purchases)
    .bind(prefs.library_history)
    .bind(prefs.include_appearances)
    .execute(db)
    .await
    .map_err(|e| format!("Database error updating import preferences: {}", e))?;

    perform_get_service_import_preferences(db, &prefs.service_name).await
}

/// Get granular import preferences for a service
#[tauri::command]
pub async fn get_service_import_preferences(
    state: State<'_, AppState>,
    service: String,
) -> Result<ImportPreferences, String> {
    perform_get_service_import_preferences(&state.db, &service).await
}

/// Update granular import preferences for a service
#[tauri::command]
pub async fn update_service_import_preferences(
    state: State<'_, AppState>,
    preferences: ImportPreferences,
) -> Result<ImportPreferences, String> {
    perform_update_service_import_preferences(&state.db, preferences).await
}

// ==============================================
// SPRINT 2: DOWNLOADS + FILE SETTINGS
// ==============================================

use crate::models::{
    AudioProcessingSettings, FolderSettings, QualityPreference, ServicePreferredAccount,
};

/// Perform get the preferred download account per service (D09).
pub async fn perform_get_service_preferred_accounts(
    db: &crate::DbPool,
) -> Result<Vec<ServicePreferredAccount>, String> {
    tracing::info!("get_service_preferred_accounts");

    sqlx::query_as::<_, ServicePreferredAccount>(
        "SELECT service_name, account_id, updated_at
         FROM service_preferred_accounts ORDER BY service_name",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Get the preferred download account per service.
#[tauri::command]
pub async fn get_service_preferred_accounts(
    state: State<'_, AppState>,
) -> Result<Vec<ServicePreferredAccount>, String> {
    perform_get_service_preferred_accounts(&state.db).await
}

/// Persist the preferred download account for one service.
///
/// `account_id = None` clears the preference, so the resolver falls back to
/// evidence/entitlement/active/id. A set account must exist and belong to the
/// service: the table only has a FK to `accounts`, not to the service pair.
pub async fn perform_set_service_preferred_account(
    db: &crate::DbPool,
    service_name: String,
    account_id: Option<i64>,
) -> Result<Option<ServicePreferredAccount>, String> {
    tracing::info!(
        "set_service_preferred_account: service={}, account={:?}",
        service_name,
        account_id
    );

    let requested = service_name.trim();
    if requested.is_empty() {
        return Err("Service name cannot be empty".to_string());
    }

    let service: Option<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM services WHERE LOWER(name) = LOWER(?) LIMIT 1")
            .bind(requested)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error reading service: {}", e))?;
    let Some((service_id, canonical_name)) = service else {
        return Err(format!("Unknown service '{}'", requested));
    };

    let Some(account_id) = account_id else {
        sqlx::query("DELETE FROM service_preferred_accounts WHERE service_name = ?")
            .bind(&canonical_name)
            .execute(db)
            .await
            .map_err(|e| format!("Delete error: {}", e))?;
        return Ok(None);
    };

    let account: Option<(i64, String)> =
        sqlx::query_as("SELECT service_id, state FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error reading account: {}", e))?;
    let Some((account_service_id, state)) = account else {
        return Err(format!("Account {} does not exist", account_id));
    };
    if account_service_id != service_id {
        return Err(format!(
            "Account {} does not belong to service '{}'",
            account_id, canonical_name
        ));
    }
    if state != "enabled" {
        return Err(format!(
            "Account {} is {} and cannot be preferred for downloads",
            account_id, state
        ));
    }

    sqlx::query(
        "INSERT INTO service_preferred_accounts (service_name, account_id, updated_at)
         VALUES (?, ?, datetime('now'))
         ON CONFLICT(service_name) DO UPDATE SET
             account_id = excluded.account_id,
             updated_at = excluded.updated_at",
    )
    .bind(&canonical_name)
    .bind(account_id)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    sqlx::query_as::<_, ServicePreferredAccount>(
        "SELECT service_name, account_id, updated_at
         FROM service_preferred_accounts WHERE service_name = ?",
    )
    .bind(&canonical_name)
    .fetch_one(db)
    .await
    .map(Some)
    .map_err(|e| format!("Fetch error: {}", e))
}

/// Persist (or clear with `account_id = None`) the preferred account of a service.
#[tauri::command]
pub async fn set_service_preferred_account(
    state: State<'_, AppState>,
    service_name: String,
    account_id: Option<i64>,
) -> Result<Option<ServicePreferredAccount>, String> {
    perform_set_service_preferred_account(&state.db, service_name, account_id).await
}

/// Perform get all quality preferences for all services
pub async fn perform_get_quality_preferences(
    db: &crate::DbPool,
) -> Result<Vec<QualityPreference>, String> {
    tracing::info!("get_quality_preferences");

    sqlx::query_as::<_, QualityPreference>(
        "SELECT id, service_name, max_quality, preferred_format, fallback_quality, fallback_format
         FROM quality_preferences ORDER BY service_name",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Get all quality preferences for all services
#[tauri::command]
pub async fn get_quality_preferences(
    state: State<'_, AppState>,
) -> Result<Vec<QualityPreference>, String> {
    perform_get_quality_preferences(&state.db).await
}

/// Perform update quality preference for a service
pub async fn perform_update_quality_preference(
    db: &crate::DbPool,
    service_name: String,
    max_quality: String,
    preferred_format: String,
    fallback_quality: String,
    fallback_format: String,
) -> Result<QualityPreference, String> {
    tracing::info!(
        "update_quality_preference: service={}, max={}, format={}",
        service_name,
        max_quality,
        preferred_format
    );

    sqlx::query(
        r#"INSERT INTO quality_preferences (service_name, max_quality, preferred_format, fallback_quality, fallback_format, updated_at)
           VALUES (?, ?, ?, ?, ?, datetime('now'))
           ON CONFLICT(service_name) DO UPDATE SET
               max_quality = excluded.max_quality,
               preferred_format = excluded.preferred_format,
               fallback_quality = excluded.fallback_quality,
               fallback_format = excluded.fallback_format,
               updated_at = excluded.updated_at"#
    )
    .bind(&service_name)
    .bind(&max_quality)
    .bind(&preferred_format)
    .bind(&fallback_quality)
    .bind(&fallback_format)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    sqlx::query_as::<_, QualityPreference>(
        "SELECT id, service_name, max_quality, preferred_format, fallback_quality, fallback_format
         FROM quality_preferences WHERE service_name = ?",
    )
    .bind(&service_name)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Fetch error: {}", e))
}

/// Update quality preference for a service
#[tauri::command]
pub async fn update_quality_preference(
    state: State<'_, AppState>,
    service_name: String,
    max_quality: String,
    preferred_format: String,
    fallback_quality: String,
    fallback_format: String,
) -> Result<QualityPreference, String> {
    perform_update_quality_preference(
        &state.db,
        service_name,
        max_quality,
        preferred_format,
        fallback_quality,
        fallback_format,
    )
    .await
}

/// AQ-05: Returns the list of allowable quality options for a given service based on
/// what is reported in the `services` table.
/// Options: "inherit", and any quality rank <= service reported max_quality.
pub async fn perform_get_available_qualities_for_service(
    db: &crate::DbPool,
    service_name: &str,
) -> Result<Vec<String>, String> {
    let mut options = vec!["inherit".to_string()];
    let svc_row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT max_quality FROM services WHERE LOWER(name) = LOWER(?) LIMIT 1")
            .bind(service_name)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error fetching service capability: {}", e))?;

    let max_q = svc_row
        .and_then(|(q,)| q)
        .unwrap_or_else(|| "hires".to_string());
    let max_rank = service_max_quality_rank(Some(&max_q)).unwrap_or(3);

    // Rank 1: High (320kbps)
    if max_rank >= 1 {
        options.push("high".to_string());
    }
    // Rank 2: Lossless (16-bit / 44.1kHz FLAC)
    if max_rank >= 2 {
        options.push("lossless".to_string());
    }
    // Rank 3: Hi-Res (24-bit / up to 192kHz FLAC)
    if max_rank >= 3 {
        options.push("hires".to_string());
    }

    Ok(options)
}

/// IPC command to get available qualities for a service
#[tauri::command]
pub async fn get_available_qualities_for_service(
    state: State<'_, AppState>,
    service_name: String,
) -> Result<Vec<String>, String> {
    perform_get_available_qualities_for_service(&state.db, &service_name).await
}

/// Perform get folder settings (singleton)
pub async fn perform_get_folder_settings(db: &crate::DbPool) -> Result<FolderSettings, String> {
    tracing::info!("get_folder_settings");

    sqlx::query_as::<_, FolderSettings>(
        "SELECT id, base_folder, folder_template, file_template, artist_separator,
         replace_spaces_with, max_path_length, fallback_action FROM folder_settings WHERE id = 1",
    )
    .fetch_one(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Get folder settings (singleton)
#[tauri::command]
pub async fn get_folder_settings(state: State<'_, AppState>) -> Result<FolderSettings, String> {
    perform_get_folder_settings(&state.db).await
}

/// Perform update folder settings
pub async fn perform_update_folder_settings(
    db: &crate::DbPool,
    settings: FolderSettings,
) -> Result<FolderSettings, String> {
    tracing::info!("update_folder_settings");

    // S-11: la UI valida estos dos campos, pero cualquier otro guardado de la
    // carpeta podía arrastrar un valor ya rechazado.
    if settings.artist_separator.is_empty() {
        return Err("The artist separator can't be empty".to_string());
    }
    if !(64..=1024).contains(&settings.max_path_length) {
        return Err("Max path length must be between 64 and 1024".to_string());
    }

    sqlx::query(
        "UPDATE folder_settings SET base_folder = ?, folder_template = ?, file_template = ?,
         artist_separator = ?, replace_spaces_with = ?, max_path_length = ?,
         fallback_action = ?, updated_at = datetime('now') WHERE id = 1",
    )
    .bind(&settings.base_folder)
    .bind(&settings.folder_template)
    .bind(&settings.file_template)
    .bind(&settings.artist_separator)
    .bind(&settings.replace_spaces_with)
    .bind(settings.max_path_length)
    .bind(&settings.fallback_action)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    // SB01 (#199): folder_settings.base_folder es la única superficie de la
    // ruta; los lectores legacy (KV dl_download_path/download_dir/download_path)
    // solo se consultan cuando aquí no hay valor.

    perform_get_folder_settings(db).await
}

/// Update folder settings
#[tauri::command]
pub async fn update_folder_settings(
    state: State<'_, AppState>,
    settings: FolderSettings,
) -> Result<FolderSettings, String> {
    let updated = perform_update_folder_settings(&state.db, settings).await?;
    state.storage_stats_cache.invalidate_all();
    Ok(updated)
}

/// Preview folder path for a track (template substitution using LibraryLayout)
#[tauri::command]
pub async fn preview_folder_path(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<String, String> {
    tracing::info!("preview_folder_path: track_id={}", track_id);

    #[derive(sqlx::FromRow)]
    struct PreviewTrack {
        title: String,
        artist: String,
        album: String,
        release_date: Option<String>,
        disc_number: Option<i32>,
        track_number: i64,
        format: String,
        isrc: Option<String>,
        release_mbid: Option<String>,
        label: Option<String>,
        genre: Option<String>,
        download_mbid: Option<String>,
        source: Option<String>,
        bit_depth: Option<i32>,
        sample_rate: Option<i64>,
        track_mbid: Option<String>,
    }

    let settings = get_folder_settings(state.clone()).await?;

    // Get track info
    let track: PreviewTrack = sqlx::query_as(
        r#"
        SELECT
            t.title,
            COALESCE(
                (SELECT art.name FROM track_artists ta JOIN artists art ON art.id = ta.artist_id WHERE ta.track_id = t.id ORDER BY CASE ta.role WHEN 'primary' THEN 1 WHEN 'main' THEN 2 ELSE 3 END, ta.artist_id ASC LIMIT 1),
                (SELECT art.name FROM album_artists aa JOIN artists art ON art.id = aa.artist_id WHERE aa.album_id = t.album_id ORDER BY aa.is_primary DESC, aa.artist_id ASC LIMIT 1),
                'Unknown Artist'
            ) as artist,
            COALESCE(alb.title, 'Unknown Album') as album,
            alb.release_date,
            t.disc_number,
            COALESCE(CAST(t.track_number AS INTEGER), 1) as track_number,
            COALESCE(LOWER(d.file_format), 'flac') as format,
            t.isrc,
            alb.musicbrainz_id as release_mbid,
            alb.label,
            t.genre,
            d.musicbrainz_release_id as download_mbid,
            COALESCE(d.effective_service, d.origin_service) as source,
            d.bit_depth,
            d.sample_rate,
            t.musicbrainz_id as track_mbid
        FROM tracks t
        LEFT JOIN albums alb ON t.album_id = alb.id
        LEFT JOIN downloads d ON d.track_id = t.id
        WHERE t.id = ?
        "#,
    )
    .bind(track_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Track not found: {}", e))?;

    let rel_year = track
        .release_date
        .as_deref()
        .and_then(|d| d.split('-').next().and_then(|y| y.parse::<i32>().ok()));

    let template_config = syncify_core_domain::FolderFileTemplateConfig {
        folder_template: settings.folder_template,
        file_template: settings.file_template,
        artist_separator: settings.artist_separator,
        replace_spaces_with: settings.replace_spaces_with,
        max_path_length: settings.max_path_length as usize,
    };

    let layout = syncify_core_domain::LibraryLayout::with_config(
        std::path::Path::new(&settings.base_folder),
        template_config,
    );

    let layout_ctx = syncify_core_domain::TrackLayoutContext {
        artist: &track.artist,
        album_artist: Some(&track.artist),
        album: &track.album,
        title: &track.title,
        year: rel_year,
        original_date: track.release_date.as_deref(),
        track_number: track.track_number as u32,
        track_total: None,
        disc_number: track.disc_number.unwrap_or(1) as u32,
        total_discs: 1,
        format: &track.format,
        bit_depth: track.bit_depth,
        sample_rate: track.sample_rate.map(|rate| rate as f64),
        source: track.source.as_deref(),
        isrc: track.isrc.as_deref(),
        mb_track_id: track.track_mbid.as_deref(),
        mb_release_id: track
            .download_mbid
            .as_deref()
            .or(track.release_mbid.as_deref()),
        barcode: None,
        catalog_number: None,
        label: track.label.as_deref(),
        genre: track.genre.as_deref(),
        release_type: None,
        media: None,
        composer: None,
        work: None,
    };

    let resolution = layout.resolve_track_path_report(&layout_ctx);
    for variable in &resolution.unknown_variables {
        tracing::warn!(
            track_id,
            variable = %variable,
            "Variable de plantilla desconocida retirada de la ruta de vista previa"
        );
    }
    Ok(resolution.path.to_string_lossy().to_string())
}

// #197 (SB02): `get_duplicate_settings`/`update_duplicate_settings` retirados.
// La tabla `duplicate_settings` permanece (migración aplicada, reset incluido);
// sus ajustes carecían de lector y su vista se oculta hasta que la feature de
// deduplicación configurable exista (plan de reapertura en la matriz).

/// Get audio processing settings (singleton)
#[tauri::command]
pub async fn get_audio_processing_settings(
    state: State<'_, AppState>,
) -> Result<AudioProcessingSettings, String> {
    tracing::info!("get_audio_processing_settings");

    sqlx::query_as::<_, AudioProcessingSettings>(
        "SELECT id, replay_gain_mode, target_loudness_lufs, transcode_enabled, transcode_format,
         transcode_bitrate, keep_original_after_transcode, embed_lyrics, embed_artwork, artwork_max_size
         FROM audio_processing_settings WHERE id = 1"
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Update audio processing settings
#[tauri::command]
pub async fn update_audio_processing_settings(
    state: State<'_, AppState>,
    settings: AudioProcessingSettings,
) -> Result<AudioProcessingSettings, String> {
    tracing::info!("update_audio_processing_settings");

    perform_update_audio_processing_settings(&state.db, &settings).await?;

    get_audio_processing_settings(state).await
}

/// Valida y guarda los ajustes de procesamiento de audio.
pub async fn perform_update_audio_processing_settings(
    db: &sqlx::SqlitePool,
    settings: &AudioProcessingSettings,
) -> Result<(), String> {
    let mode_norm = settings.replay_gain_mode.trim().to_lowercase();
    if !matches!(
        mode_norm.as_str(),
        "off" | "track" | "album" | "both" | "smart"
    ) {
        return Err(format!(
            "Invalid replay_gain_mode '{}': must be one of 'off', 'track', 'album' or 'both'",
            settings.replay_gain_mode
        ));
    }

    if settings.target_loudness_lufs < -35.0 || settings.target_loudness_lufs > -6.0 {
        return Err(format!(
            "Invalid target_loudness_lufs '{}': must be between -35.0 and -6.0 LUFS",
            settings.target_loudness_lufs
        ));
    }

    sqlx::query(
        "UPDATE audio_processing_settings SET replay_gain_mode = ?, target_loudness_lufs = ?,
         transcode_enabled = ?, transcode_format = ?, transcode_bitrate = ?,
         keep_original_after_transcode = ?, embed_lyrics = ?, embed_artwork = ?,
         artwork_max_size = ?, updated_at = datetime('now') WHERE id = 1",
    )
    .bind(&mode_norm)
    .bind(settings.target_loudness_lufs)
    .bind(settings.transcode_enabled)
    .bind(&settings.transcode_format)
    .bind(settings.transcode_bitrate)
    .bind(settings.keep_original_after_transcode)
    .bind(settings.embed_lyrics)
    .bind(settings.embed_artwork)
    .bind(settings.artwork_max_size)
    .execute(db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    Ok(())
}

// ==============================================
// P06b (#414): CROSSFADE SETTING (KV)
// ==============================================
//
// El motor de crossfade (#407, `syncify_player::crossfade`) tiene un único
// parámetro: la duración de la mezcla, con 0 = gapless. El ajuste se guarda en
// la KV `settings` —el mismo patrón que `global_max_quality`— en vez de abrir
// una migración por un escalar. La lectura satura (un valor corrupto nunca
// rompe la reproducción); la escritura rechaza lo que quede fuera de [0, 12].

/// Clave KV del ajuste de crossfade, en segundos decimales.
pub const CROSSFADE_SECONDS_KEY: &str = "player_crossfade_seconds";

/// Máximo admitido, en segundos. Espejo de
/// `syncify_player::crossfade::MAX_CROSSFADE_DURATION`; el test
/// `crossfade_max_matches_engine` impide que las dos definiciones se separen.
pub const MAX_CROSSFADE_SECONDS: f64 = 12.0;

/// Ajuste de crossfade expuesto a la UI y persistido en SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CrossfadeSettings {
    /// Segundos de mezcla; `0.0` desactiva el crossfade (gapless).
    pub seconds: f64,
}

impl Default for CrossfadeSettings {
    fn default() -> Self {
        Self { seconds: 0.0 }
    }
}

/// Satura un valor leído a `[0, 12]`: no finito o negativo degrada a apagado
/// (gapless), y por encima del máximo se recorta al máximo, igual que el motor.
pub fn normalize_crossfade_seconds(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        0.0
    } else {
        raw.min(MAX_CROSSFADE_SECONDS)
    }
}

/// Valida un valor recibido por IPC. No satura: un valor fuera de rango es un
/// error del llamador, no un ajuste silencioso.
pub fn validate_crossfade_seconds(raw: f64) -> Result<f64, String> {
    if !raw.is_finite() || !(0.0..=MAX_CROSSFADE_SECONDS).contains(&raw) {
        return Err(format!(
            "Invalid crossfade seconds '{}': must be between 0 and {} seconds",
            raw, MAX_CROSSFADE_SECONDS
        ));
    }
    Ok(raw)
}

/// Lee el ajuste de crossfade; ausente, vacío o corrupto significa apagado.
pub async fn perform_get_crossfade_settings(
    db: &crate::DbPool,
) -> Result<CrossfadeSettings, String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ? LIMIT 1")
        .bind(CROSSFADE_SECONDS_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading {}: {}", CROSSFADE_SECONDS_KEY, e))?;

    let raw = match row {
        None => 0.0,
        Some((value,)) => match value.trim().parse::<f64>() {
            Ok(parsed) => parsed,
            Err(_) => {
                tracing::warn!(
                    key = CROSSFADE_SECONDS_KEY,
                    raw_value = %value,
                    "Unparseable crossfade setting; treating it as off"
                );
                0.0
            }
        },
    };

    Ok(CrossfadeSettings {
        seconds: normalize_crossfade_seconds(raw),
    })
}

/// Persiste el ajuste de crossfade tras validarlo.
pub async fn perform_set_crossfade_settings(
    db: &crate::DbPool,
    seconds: f64,
) -> Result<CrossfadeSettings, String> {
    let seconds = validate_crossfade_seconds(seconds)?;

    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(CROSSFADE_SECONDS_KEY)
    .bind(seconds.to_string())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to save {}: {}", CROSSFADE_SECONDS_KEY, e))?;

    tracing::info!(seconds, "Crossfade setting updated");
    Ok(CrossfadeSettings { seconds })
}

/// Get the crossfade setting (0–12 s; 0 = gapless).
#[tauri::command]
pub async fn get_crossfade_settings(
    state: State<'_, AppState>,
) -> Result<CrossfadeSettings, String> {
    perform_get_crossfade_settings(&state.db).await
}

/// Persist the crossfade setting; rejects values outside 0–12 s.
///
/// #137: the engine picks the new value up for the next transition; turning
/// it off also disarms a blend already prepared for the current track.
#[tauri::command]
pub async fn set_crossfade_settings(
    state: State<'_, AppState>,
    player: State<'_, crate::services::playback_session::PlayerState>,
    seconds: f64,
) -> Result<CrossfadeSettings, String> {
    let saved = perform_set_crossfade_settings(&state.db, seconds).await?;
    if let Err(error) = player.set_crossfade(saved.seconds) {
        tracing::warn!(
            "Crossfade saved but could not reach the engine; it will apply on the next transition: {error}"
        );
    }
    Ok(saved)
}

// ==============================================
// P07b (#415): PLAYBACK GAIN SETTINGS (KV)
// ==============================================
//
// Ajuste propio de ganancia de reproducción, separado del `replay_gain_mode`
// de `audio_processing_settings`, que gobierna el etiquetado de descarga
// (ADR-0011). El motor de #408 entiende ReplayGain por pista/álbum; el de
// #139 añade AGC como modo alternativo. El modo es un único valor, así que
// ReplayGain y AGC no pueden convivir. Aquí se persisten modo y target en la
// KV `settings` —el mismo patrón que el crossfade de #414— en vez de abrir
// una migración por dos escalares. La lectura satura (un valor corrupto no
// rompe la reproducción) y la escritura rechaza lo que quede fuera del rango
// admitido.

/// Clave KV del modo de ganancia de reproducción (`off`, `track`, `album`,
/// `agc`).
pub const PLAYBACK_GAIN_MODE_KEY: &str = "player_gain_mode";
/// Clave KV del target de reproducción, en LUFS.
pub const PLAYBACK_GAIN_TARGET_LUFS_KEY: &str = "player_gain_target_lufs";

/// Suelo inclusivo del target de reproducción, en LUFS.
pub const MIN_PLAYBACK_GAIN_TARGET_LUFS: f64 = -35.0;
/// Techo inclusivo del target de reproducción, en LUFS.
pub const MAX_PLAYBACK_GAIN_TARGET_LUFS: f64 = -6.0;

/// Target por defecto: la referencia ReplayGain 2.0 del motor, de modo que la
/// etiqueta se aplica sin desplazamiento hasta que el usuario elija otro.
pub const DEFAULT_PLAYBACK_GAIN_TARGET_LUFS: f64 =
    syncify_player::gain::REPLAYGAIN_REFERENCE_LUFS as f64;

/// Modo de ganancia de reproducción. Es un enum y no una cadena libre: un
/// payload IPC inválido no puede entrar al comando.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackGainMode {
    /// Sin ganancia: la etiqueta se ignora.
    #[default]
    Off,
    /// Ganancia por pista.
    Track,
    /// Ganancia por álbum, con caída a pista si falta la de álbum.
    Album,
    /// Nivelación dinámica (AGC): ignora las etiquetas y mide el audio en
    /// reproducción. Excluyente con `track`/`album` por construcción.
    Agc,
}

impl PlaybackGainMode {
    /// Forma persistida en la KV.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
            Self::Agc => "agc",
        }
    }

    /// Interpreta una fila KV; `None` para valores fuera del contrato.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "track" => Some(Self::Track),
            "album" => Some(Self::Album),
            "agc" => Some(Self::Agc),
            _ => None,
        }
    }
}

/// Ajuste de ganancia de reproducción expuesto a la UI y persistido en SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaybackGainSettings {
    /// Modo de ganancia; `off` por defecto.
    pub mode: PlaybackGainMode,
    /// Target de reproducción en LUFS.
    pub target_lufs: f64,
}

impl Default for PlaybackGainSettings {
    fn default() -> Self {
        Self {
            mode: PlaybackGainMode::default(),
            target_lufs: DEFAULT_PLAYBACK_GAIN_TARGET_LUFS,
        }
    }
}

impl PlaybackGainSettings {
    /// Ajuste del motor AGC para este modo.
    ///
    /// Solo se enciende en [`PlaybackGainMode::Agc`]; en el resto devuelve el
    /// motor apagado. Como el ajuste tiene un único modo, AGC y ReplayGain no
    /// pueden estar activos a la vez.
    pub fn agc_engine_settings(&self) -> syncify_player::agc::AgcSettings {
        if self.mode == PlaybackGainMode::Agc {
            syncify_player::agc::AgcSettings::enabled().with_target_lufs(self.target_lufs as f32)
        } else {
            syncify_player::agc::AgcSettings::disabled()
        }
    }

    /// Ajuste del motor ReplayGain para este modo.
    ///
    /// En [`PlaybackGainMode::Agc`] el motor de etiquetas queda apagado: los
    /// dos modos son excluyentes.
    pub fn replaygain_engine_settings(&self) -> syncify_player::gain::GainSettings {
        use syncify_player::gain::{GainMode, GainSettings};
        let mode = match self.mode {
            PlaybackGainMode::Off | PlaybackGainMode::Agc => GainMode::Off,
            PlaybackGainMode::Track => GainMode::Track,
            PlaybackGainMode::Album => GainMode::Album,
        };
        GainSettings {
            mode,
            target_lufs: self.target_lufs as f32,
            limiter_ceiling_dbfs: syncify_player::gain::DEFAULT_LIMITER_CEILING_DBFS,
        }
    }
}

/// Satura un target leído a `[-35, -6]`: no finito cae al valor por defecto y
/// lo que se sale del rango se recorta. Es la lectura, no la escritura.
pub fn normalize_playback_gain_target_lufs(raw: f64) -> f64 {
    if !raw.is_finite() {
        DEFAULT_PLAYBACK_GAIN_TARGET_LUFS
    } else {
        raw.clamp(MIN_PLAYBACK_GAIN_TARGET_LUFS, MAX_PLAYBACK_GAIN_TARGET_LUFS)
    }
}

/// Valida un target recibido por IPC. No satura: un valor fuera de rango es un
/// error del llamador, no un ajuste silencioso.
pub fn validate_playback_gain_target_lufs(raw: f64) -> Result<f64, String> {
    if !raw.is_finite()
        || !(MIN_PLAYBACK_GAIN_TARGET_LUFS..=MAX_PLAYBACK_GAIN_TARGET_LUFS).contains(&raw)
    {
        return Err(format!(
            "Invalid target_lufs '{}': must be between {} and {} LUFS",
            raw, MIN_PLAYBACK_GAIN_TARGET_LUFS, MAX_PLAYBACK_GAIN_TARGET_LUFS
        ));
    }
    Ok(raw)
}

/// Lee el ajuste de ganancia; ausente o corrupto significa `off` y el target
/// por defecto. Una fila corrupta se registra, nunca se reescribe al leer.
pub async fn perform_get_playback_gain_settings(
    db: &crate::DbPool,
) -> Result<PlaybackGainSettings, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key IN (?, ?)")
            .bind(PLAYBACK_GAIN_MODE_KEY)
            .bind(PLAYBACK_GAIN_TARGET_LUFS_KEY)
            .fetch_all(db)
            .await
            .map_err(|e| {
                format!(
                    "Database error reading playback gain settings ({} / {}): {}",
                    PLAYBACK_GAIN_MODE_KEY, PLAYBACK_GAIN_TARGET_LUFS_KEY, e
                )
            })?;

    let mut settings = PlaybackGainSettings::default();
    for (key, value) in rows {
        if key == PLAYBACK_GAIN_MODE_KEY {
            settings.mode = PlaybackGainMode::parse(&value).unwrap_or_else(|| {
                tracing::warn!(
                    key = PLAYBACK_GAIN_MODE_KEY,
                    raw_value = %value,
                    "Unrecognized playback gain mode; treating it as off"
                );
                PlaybackGainMode::Off
            });
        } else if key == PLAYBACK_GAIN_TARGET_LUFS_KEY {
            match value.trim().parse::<f64>() {
                Ok(parsed) => {
                    settings.target_lufs = normalize_playback_gain_target_lufs(parsed);
                }
                Err(_) => {
                    tracing::warn!(
                        key = PLAYBACK_GAIN_TARGET_LUFS_KEY,
                        raw_value = %value,
                        "Unparseable playback gain target; using the default"
                    );
                }
            }
        }
    }

    Ok(settings)
}

/// Persiste el ajuste de ganancia tras validar el target. Las dos claves se
/// escriben en una transacción: modo y target no pueden quedar desparejados.
pub async fn perform_set_playback_gain_settings(
    db: &crate::DbPool,
    settings: PlaybackGainSettings,
) -> Result<PlaybackGainSettings, String> {
    let target_lufs = validate_playback_gain_target_lufs(settings.target_lufs)?;

    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to begin playback gain transaction: {}", e))?;

    for (key, value) in [
        (PLAYBACK_GAIN_MODE_KEY, settings.mode.as_str().to_string()),
        (PLAYBACK_GAIN_TARGET_LUFS_KEY, target_lufs.to_string()),
    ] {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(&value)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to save {}: {}", key, e))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playback gain settings: {}", e))?;

    tracing::info!(
        mode = settings.mode.as_str(),
        target_lufs,
        "Playback gain settings updated"
    );
    Ok(PlaybackGainSettings {
        mode: settings.mode,
        target_lufs,
    })
}

/// Get the playback gain setting (off/track/album and target LUFS).
#[tauri::command]
pub async fn get_playback_gain_settings(
    state: State<'_, AppState>,
) -> Result<PlaybackGainSettings, String> {
    perform_get_playback_gain_settings(&state.db).await
}

/// Persist the playback gain setting and apply it to the current playback;
/// rejects targets outside -35..=-6 LUFS.
///
/// Como el EQ: si la pista actual no se puede reabrir, el ajuste queda
/// guardado para la próxima carga y el fallo se registra.
#[tauri::command]
pub async fn set_playback_gain_settings(
    state: State<'_, AppState>,
    player: State<'_, crate::services::playback_session::PlayerState>,
    settings: PlaybackGainSettings,
) -> Result<PlaybackGainSettings, String> {
    let saved = perform_set_playback_gain_settings(&state.db, settings).await?;
    if let Err(error) = player.apply_playback_gain(
        saved.replaygain_engine_settings(),
        saved.agc_engine_settings(),
    ) {
        tracing::warn!(
            "Playback gain saved but could not be applied to the current track; it will apply on the next load: {error}"
        );
    }
    Ok(saved)
}

// ==============================================
// P09b (#428): PLAYER EQUALIZER (KV)
// ==============================================
//
// El motor de EQ (#427, `syncify_player::eq`) es el primer eslabón de la
// cadena de ADR-0011: hasta diez bandas, plano por defecto, y `from_bands([])`
// no filtra ninguna muestra.
//
// El ajuste se persiste en la KV `settings` como un JSON acotado, el mismo
// patrón que crossfade (#414) y ganancia de reproducción (#415). Esta lane
// tiene prohibida una migración nueva y `audio_processing_settings` es un
// singleton de columnas fijas, así que una lista variable de bandas no cabe
// sin tocar esquema. El JSON es el contrato de la capa Tauri; el motor solo
// recibe `EqSettings`. La lectura satura valores corruptos (nunca rompe la
// reproducción) y la escritura rechaza lo que quede fuera de rango.

/// Clave KV del ajuste de EQ: `{"bands":[{kind,frequency_hz,q,gain_db}, ...]}`.
pub const PLAYER_EQ_BANDS_KEY: &str = "player_eq_bands";

/// Máximo de bandas persistidas (espejo del motor).
pub const MAX_PLAYER_EQ_BANDS: usize = syncify_player::eq::MAX_EQ_BANDS;

/// Rango de frecuencia que acepta la capa de preferencias, en Hz. El motor
/// satura además a `0.45 * sample_rate` al diseñar el biquad.
pub const MIN_PLAYER_EQ_FREQUENCY_HZ: f32 = syncify_player::eq::MIN_EQ_FREQUENCY_HZ;
/// Techo de frecuencia del ajuste, en Hz.
pub const MAX_PLAYER_EQ_FREQUENCY_HZ: f32 = 20_000.0;

/// Rango de Q persistible.
pub const MIN_PLAYER_EQ_Q: f32 = syncify_player::eq::MIN_EQ_Q;
/// Techo de Q persistible.
pub const MAX_PLAYER_EQ_Q: f32 = syncify_player::eq::MAX_EQ_Q;

/// Ganancia máxima por banda, en dB (simétrica).
pub const MAX_PLAYER_EQ_GAIN_DB: f32 = syncify_player::eq::MAX_EQ_GAIN_DB;

/// Tipo de banda persistido. Es un enum cerrado: un payload con un tipo
/// desconocido no entra al ajuste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerEqBandKind {
    /// Campana paramétrica.
    Peak,
    /// Estantería de bajos.
    LowShelf,
    /// Estantería de agudos.
    HighShelf,
    /// Paso bajo de 12 dB/octava.
    LowPass,
    /// Paso alto de 12 dB/octava.
    HighPass,
}

impl PlayerEqBandKind {
    fn to_engine(self) -> syncify_player::eq::BandKind {
        use syncify_player::eq::BandKind;
        match self {
            Self::Peak => BandKind::Peak,
            Self::LowShelf => BandKind::LowShelf,
            Self::HighShelf => BandKind::HighShelf,
            Self::LowPass => BandKind::LowPass,
            Self::HighPass => BandKind::HighPass,
        }
    }

    fn uses_gain(self) -> bool {
        matches!(self, Self::Peak | Self::LowShelf | Self::HighShelf)
    }
}

/// Una banda del ajuste de EQ expuesta a la UI.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerEqBand {
    /// Tipo de banda.
    pub kind: PlayerEqBandKind,
    /// Frecuencia central o de corte, en Hz.
    pub frequency_hz: f32,
    /// Q de la campana o pendiente de la estantería.
    pub q: f32,
    /// Ganancia en dB (ignorada en paso bajo y paso alto).
    pub gain_db: f32,
}

impl PlayerEqBand {
    fn to_engine(self) -> syncify_player::eq::EqBand {
        syncify_player::eq::EqBand {
            kind: self.kind.to_engine(),
            frequency_hz: self.frequency_hz,
            q: self.q,
            gain_db: self.gain_db,
        }
    }
}

/// Ajuste de EQ completo: de 0 a [`MAX_PLAYER_EQ_BANDS`] bandas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlayerEqSettings {
    /// Bandas en el orden de la cascada. Vacío = plano.
    #[serde(default)]
    pub bands: Vec<PlayerEqBand>,
}

impl PlayerEqSettings {
    /// Interpreta el ajuste para el motor nativo.
    pub fn to_engine(&self) -> syncify_player::eq::EqSettings {
        syncify_player::eq::EqSettings::from_bands(
            self.bands.iter().copied().map(PlayerEqBand::to_engine),
        )
    }
}

fn normalize_eq_band(raw: &PlayerEqBand) -> PlayerEqBand {
    let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    PlayerEqBand {
        kind: raw.kind,
        frequency_hz: clamp(
            raw.frequency_hz,
            MIN_PLAYER_EQ_FREQUENCY_HZ,
            MAX_PLAYER_EQ_FREQUENCY_HZ,
            MIN_PLAYER_EQ_FREQUENCY_HZ,
        ),
        q: clamp(raw.q, MIN_PLAYER_EQ_Q, MAX_PLAYER_EQ_Q, MIN_PLAYER_EQ_Q),
        gain_db: if raw.kind.uses_gain() {
            clamp(
                raw.gain_db,
                -MAX_PLAYER_EQ_GAIN_DB,
                MAX_PLAYER_EQ_GAIN_DB,
                0.0,
            )
        } else {
            0.0
        },
    }
}

/// Satura un ajuste leído (frecuencia, Q y ganancia) y recorta a diez bandas.
/// Es la vía de lectura: un valor corrupto degrada en vez de fallar.
pub fn normalize_player_eq_settings(raw: &PlayerEqSettings) -> PlayerEqSettings {
    PlayerEqSettings {
        bands: raw
            .bands
            .iter()
            .take(MAX_PLAYER_EQ_BANDS)
            .map(normalize_eq_band)
            .collect(),
    }
}

/// Valida un ajuste recibido por IPC. No satura: un valor fuera de rango es un
/// error del llamador, no un ajuste silencioso.
pub fn validate_player_eq_settings(settings: &PlayerEqSettings) -> Result<(), String> {
    if settings.bands.len() > MAX_PLAYER_EQ_BANDS {
        return Err(format!(
            "Invalid equalizer: at most {} bands are allowed (received {})",
            MAX_PLAYER_EQ_BANDS,
            settings.bands.len()
        ));
    }
    for (index, band) in settings.bands.iter().enumerate() {
        if !band.frequency_hz.is_finite()
            || !(MIN_PLAYER_EQ_FREQUENCY_HZ..=MAX_PLAYER_EQ_FREQUENCY_HZ)
                .contains(&band.frequency_hz)
        {
            return Err(format!(
                "Invalid equalizer band {index}: frequency_hz '{}' must be between {} and {} Hz",
                band.frequency_hz, MIN_PLAYER_EQ_FREQUENCY_HZ, MAX_PLAYER_EQ_FREQUENCY_HZ
            ));
        }
        if !band.q.is_finite() || !(MIN_PLAYER_EQ_Q..=MAX_PLAYER_EQ_Q).contains(&band.q) {
            return Err(format!(
                "Invalid equalizer band {index}: q '{}' must be between {} and {}",
                band.q, MIN_PLAYER_EQ_Q, MAX_PLAYER_EQ_Q
            ));
        }
        if band.kind.uses_gain()
            && (!band.gain_db.is_finite()
                || !(-MAX_PLAYER_EQ_GAIN_DB..=MAX_PLAYER_EQ_GAIN_DB).contains(&band.gain_db))
        {
            return Err(format!(
                "Invalid equalizer band {index}: gain_db '{}' must be between -{} and {} dB",
                band.gain_db, MAX_PLAYER_EQ_GAIN_DB, MAX_PLAYER_EQ_GAIN_DB
            ));
        }
    }
    Ok(())
}

/// Lee el EQ persistido; ausente o corrupto significa plano. Una fila
/// corrupta se registra, nunca se reescribe al leer.
pub async fn perform_get_player_eq_settings(
    db: &crate::DbPool,
) -> Result<PlayerEqSettings, String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PLAYER_EQ_BANDS_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading equalizer settings: {}", e))?;

    let Some(raw) = raw else {
        return Ok(PlayerEqSettings::default());
    };

    match serde_json::from_str::<PlayerEqSettings>(&raw) {
        Ok(parsed) => Ok(normalize_player_eq_settings(&parsed)),
        Err(error) => {
            tracing::warn!(
                key = PLAYER_EQ_BANDS_KEY,
                %error,
                "Unparseable equalizer settings; treating them as flat"
            );
            Ok(PlayerEqSettings::default())
        }
    }
}

/// Persiste el EQ tras validarlo. La fila se escribe en una sola sentencia:
/// bandas a medias no pueden quedar visibles.
pub async fn perform_set_player_eq_settings(
    db: &crate::DbPool,
    settings: PlayerEqSettings,
) -> Result<PlayerEqSettings, String> {
    validate_player_eq_settings(&settings)?;
    // Las bandas de paso no llevan ganancia: se normaliza antes de escribir
    // para que la fila no guarde un valor que el motor ignora.
    let settings = normalize_player_eq_settings(&settings);
    let serialized = serde_json::to_string(&settings)
        .map_err(|e| format!("Could not serialize equalizer settings: {}", e))?;

    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(PLAYER_EQ_BANDS_KEY)
    .bind(&serialized)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to save equalizer settings: {}", e))?;

    tracing::info!(bands = settings.bands.len(), "Equalizer settings updated");
    Ok(settings)
}

/// Get the persisted player equalizer (flat when unset).
#[tauri::command]
pub async fn get_player_eq_settings(
    state: State<'_, AppState>,
) -> Result<PlayerEqSettings, String> {
    perform_get_player_eq_settings(&state.db).await
}

/// Persist the player equalizer and apply it to the current playback.
///
/// El guardado y el swap de la fuente corren fuera del hilo de UI (comando
/// asíncrono). Si la pista actual ya no se puede reabrir, el ajuste queda
/// persistido para la próxima carga y se registra el fallo de aplicación.
#[tauri::command]
pub async fn set_player_eq_settings(
    state: State<'_, AppState>,
    player: State<'_, crate::services::playback_session::PlayerState>,
    settings: PlayerEqSettings,
) -> Result<PlayerEqSettings, String> {
    let saved = perform_set_player_eq_settings(&state.db, settings).await?;
    if let Err(error) = player.apply_eq(saved.to_engine()) {
        tracing::warn!(
            "Equalizer saved but could not be applied to the current track; it will apply on the next load: {error}"
        );
    }
    Ok(saved)
}

/// Clave KV del dispositivo de salida de audio elegido (ausente/vacío = defecto del SO).
pub const PLAYER_OUTPUT_DEVICE_KEY: &str = "player_output_device";

/// Clave KV del nombre legible del dispositivo de salida elegido (para mostrarlo si se desconecta).
pub const PLAYER_OUTPUT_DEVICE_NAME_KEY: &str = "player_output_device_name";

fn normalize_optional_setting(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

/// Lee el identificador del dispositivo de salida persistido (`None` = defecto del SO).
pub async fn perform_get_player_output_device(
    db: &crate::DbPool,
) -> Result<Option<String>, String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PLAYER_OUTPUT_DEVICE_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading output device setting: {}", e))?;

    Ok(normalize_optional_setting(raw.as_deref()))
}

/// Lee tanto el identificador como el nombre legible del dispositivo de salida
/// persistido. Si no hay identificador guardado, devuelve `(None, None)`.
/// Bases de datos antiguas que solo guardaron `player_output_device` devuelven
/// `(Some(id), None)`.
pub async fn perform_get_player_output_device_selection(
    db: &crate::DbPool,
) -> Result<(Option<String>, Option<String>), String> {
    let id = perform_get_player_output_device(db).await?;
    if id.is_none() {
        return Ok((None, None));
    }

    let raw_name: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PLAYER_OUTPUT_DEVICE_NAME_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading output device name setting: {}", e))?;

    Ok((id, normalize_optional_setting(raw_name.as_deref())))
}

/// Persiste el identificador y el nombre legible del dispositivo de salida
/// (`None` o vacío = defecto del SO, borrando ambas claves).
pub async fn perform_set_player_output_device_with_name(
    db: &crate::DbPool,
    device_id: Option<&str>,
    device_name: Option<&str>,
) -> Result<(Option<String>, Option<String>), String> {
    let normalized_id = normalize_optional_setting(device_id);
    let normalized_name = if normalized_id.is_some() {
        normalize_optional_setting(device_name)
    } else {
        None
    };

    if let Some(id) = &normalized_id {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(PLAYER_OUTPUT_DEVICE_KEY)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to save output device setting: {}", e))?;

        if let Some(name) = &normalized_name {
            sqlx::query(
                "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            )
            .bind(PLAYER_OUTPUT_DEVICE_NAME_KEY)
            .bind(name)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to save output device name setting: {}", e))?;
        } else {
            sqlx::query("DELETE FROM settings WHERE key = ?")
                .bind(PLAYER_OUTPUT_DEVICE_NAME_KEY)
                .execute(db)
                .await
                .map_err(|e| format!("Failed to clear output device name setting: {}", e))?;
        }
    } else {
        sqlx::query("DELETE FROM settings WHERE key IN (?, ?)")
            .bind(PLAYER_OUTPUT_DEVICE_KEY)
            .bind(PLAYER_OUTPUT_DEVICE_NAME_KEY)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to reset output device setting: {}", e))?;
    }

    tracing::info!(
        device_id = normalized_id.as_deref().unwrap_or("system-default"),
        device_name = normalized_name.as_deref().unwrap_or(""),
        "Audio output device setting updated"
    );
    Ok((normalized_id, normalized_name))
}

/// Persiste el identificador del dispositivo de salida (`None` o vacío = defecto del SO).
pub async fn perform_set_player_output_device(
    db: &crate::DbPool,
    device_id: Option<&str>,
) -> Result<Option<String>, String> {
    let (saved_id, _) = perform_set_player_output_device_with_name(db, device_id, None).await?;
    Ok(saved_id)
}

/// Statistics on library audio loudness normalization
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LoudnessStats {
    pub total_tracks: i64,
    pub normalized_tracks: i64,
    pub pending_normalization: i64,
    pub average_loudness_lufs: Option<f64>,
}

/// Get library loudness normalization statistics
#[tauri::command]
pub async fn get_loudness_stats(state: State<'_, AppState>) -> Result<LoudnessStats, String> {
    tracing::info!("get_loudness_stats");

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&state.db)
        .await
        .map_err(|e| format!("DB error: {}", e))?;

    let normalized: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tracks WHERE loudness IS NOT NULL AND replaygain_track_gain IS NOT NULL"
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("DB error: {}", e))?;

    let avg_lufs: Option<f64> =
        sqlx::query_scalar("SELECT AVG(loudness) FROM tracks WHERE loudness IS NOT NULL")
            .fetch_one(&state.db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;

    Ok(LoudnessStats {
        total_tracks: total,
        normalized_tracks: normalized,
        pending_normalization: (total - normalized).max(0),
        average_loudness_lufs: avg_lufs,
    })
}

// ==============================================
// SPRINT 14: METADATA PREFERENCES
// ==============================================

/// Get metadata preferences
#[tauri::command]
pub async fn get_metadata_preferences(
    state: State<'_, AppState>,
) -> Result<MetadataPreferences, String> {
    tracing::info!("get_metadata_preferences called");

    sqlx::query_as::<_, MetadataPreferences>("SELECT * FROM metadata_preferences WHERE id = 1")
        .fetch_one(&state.db)
        .await
        .map_err(|e| format!("Database error: {}", e))
}

/// Update metadata preferences
#[tauri::command]
pub async fn update_metadata_preferences(
    state: State<'_, AppState>,
    settings: MetadataPreferences,
) -> Result<MetadataPreferences, String> {
    tracing::info!("update_metadata_preferences called");

    sqlx::query(
        r#"
        UPDATE metadata_preferences
        SET
            enable_musicbrainz = ?,
            enable_lastfm = ?,
            enable_acoustid = ?,
            overwrite_on_reimport = ?,
            preserve_custom_tags = ?,
            multi_value_separator = ?,
            write_releasetype = ?,
            write_label = ?,
            write_work_composer = ?,
            write_musicbrainz_ids = ?,
            write_download_source = ?,
            write_download_date = ?,
            write_only_available_on = ?,
            write_not_available_streaming = ?,
            write_quality_score = ?,
            write_lyrics_tags = ?,
            write_enriched_tags_to_downloads = ?,
            write_enriched_tags_to_external = ?,
            weight_album = ?,
            weight_isrc = ?,
            weight_mb_id = ?,
            weight_cover = ?,
            weight_year = ?,
            weight_genre = ?
        WHERE id = 1
        "#,
    )
    .bind(settings.enable_musicbrainz)
    .bind(settings.enable_lastfm)
    .bind(settings.enable_acoustid)
    .bind(settings.overwrite_on_reimport)
    .bind(settings.preserve_custom_tags)
    .bind(&settings.multi_value_separator)
    .bind(settings.write_releasetype)
    .bind(settings.write_label)
    .bind(settings.write_work_composer)
    .bind(settings.write_musicbrainz_ids)
    .bind(settings.write_download_source)
    .bind(settings.write_download_date)
    .bind(settings.write_only_available_on)
    .bind(settings.write_not_available_streaming)
    .bind(settings.write_quality_score)
    .bind(settings.write_lyrics_tags)
    .bind(settings.write_enriched_tags_to_downloads)
    .bind(settings.write_enriched_tags_to_external)
    .bind(settings.weight_album)
    .bind(settings.weight_isrc)
    .bind(settings.weight_mb_id)
    .bind(settings.weight_cover)
    .bind(settings.weight_year)
    .bind(settings.weight_genre)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    get_metadata_preferences(state).await
}

// ==============================================
// SPRINT 3: LYRICS TAB + SETTINGS
// ==============================================

use crate::models::{LyricsConfig, LyricsProviderSetting};

/// «Test» is offered only for the sources that declare a probe in the engine
/// (`LYRICS_SOURCE_PROBES`); any other source must not show a button that
/// cannot answer (#564).
fn lyrics_provider_test_supported(provider_id: &str) -> bool {
    syncify_lyrics_engine::lyrics_source_probe_spec(provider_id).is_some()
}

fn with_lyrics_provider_test_support(mut provider: LyricsProviderSetting) -> LyricsProviderSetting {
    provider.test_supported = lyrics_provider_test_supported(&provider.provider_id);
    provider
}

/// Get all lyrics provider settings ordered by priority
#[tauri::command]
pub async fn get_lyrics_providers(
    state: State<'_, AppState>,
) -> Result<Vec<LyricsProviderSetting>, String> {
    tracing::info!("get_lyrics_providers");

    let providers = sqlx::query_as::<_, LyricsProviderSetting>(
        "SELECT id, provider_id, provider_name, enabled, priority, sync_level
         FROM lyrics_provider_settings ORDER BY priority ASC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;
    Ok(providers
        .into_iter()
        .map(with_lyrics_provider_test_support)
        .collect())
}

/// Update a lyrics provider setting
#[tauri::command]
pub async fn update_lyrics_provider(
    state: State<'_, AppState>,
    provider_id: String,
    enabled: bool,
    priority: i64,
) -> Result<LyricsProviderSetting, String> {
    tracing::info!("update_lyrics_provider: {}", provider_id);

    // Changing enabled/priority changes which Fuentes the cascade probes: the
    // failures recorded under the old policy are no longer evidence against the
    // new one. Clear first so a clear failure never leaves a stale cache behind
    // a config that already changed.
    crate::services::lyrics_negative_cache::clear_all(&state.db).await?;

    sqlx::query(
        "UPDATE lyrics_provider_settings SET enabled = ?, priority = ?, updated_at = datetime('now')
         WHERE provider_id = ?"
    )
    .bind(enabled)
    .bind(priority)
    .bind(&provider_id)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    let provider = sqlx::query_as::<_, LyricsProviderSetting>(
        "SELECT id, provider_id, provider_name, enabled, priority, sync_level
         FROM lyrics_provider_settings WHERE provider_id = ?",
    )
    .bind(&provider_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Fetch error: {}", e))?;
    Ok(with_lyrics_provider_test_support(provider))
}

/// Reorder lyrics providers
#[tauri::command]
pub async fn reorder_lyrics_providers(
    state: State<'_, AppState>,
    provider_ids: Vec<String>,
) -> Result<Vec<LyricsProviderSetting>, String> {
    tracing::info!("reorder_lyrics_providers: {:?}", provider_ids);

    // Priority changes the probe order and which Fuente wins; failure rows
    // recorded before the reorder are invalidated as a whole.
    crate::services::lyrics_negative_cache::clear_all(&state.db).await?;

    for (index, provider_id) in provider_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE lyrics_provider_settings SET priority = ?, updated_at = datetime('now')
             WHERE provider_id = ?",
        )
        .bind((index + 1) as i64)
        .bind(provider_id)
        .execute(&state.db)
        .await
        .map_err(|e| format!("Update error: {}", e))?;
    }

    get_lyrics_providers(state).await
}

/// Get lyrics configuration (singleton)
#[tauri::command]
pub async fn get_lyrics_config(state: State<'_, AppState>) -> Result<LyricsConfig, String> {
    tracing::info!("get_lyrics_config");

    sqlx::query_as::<_, LyricsConfig>(
        "SELECT id, min_sync_level, preferred_language, storage_format,
         auto_fetch_on_import, retry_failed, retry_frequency, tidal_native_enabled
         FROM lyrics_config WHERE id = 1",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Update lyrics configuration
#[tauri::command]
pub async fn update_lyrics_config(
    state: State<'_, AppState>,
    config: LyricsConfig,
) -> Result<LyricsConfig, String> {
    tracing::info!("update_lyrics_config");

    // Language, sync level and retry cadence are inputs of the classifier and
    // of the expiry window: previously recorded failures were classified under
    // the old policy, so they stop suppressing Fuentes.
    // Other fields (storage, the toggles) keep it: the evidence is also the
    // list «Retry failed lookups» works through (#761).
    let previous = get_lyrics_config(state.clone()).await?;
    if previous.min_sync_level != config.min_sync_level
        || previous.preferred_language != config.preferred_language
        || previous.retry_frequency != config.retry_frequency
    {
        crate::services::lyrics_negative_cache::clear_all(&state.db).await?;
    }

    sqlx::query(
        "UPDATE lyrics_config SET min_sync_level = ?, preferred_language = ?, storage_format = ?,
         auto_fetch_on_import = ?, retry_failed = ?, retry_frequency = ?, tidal_native_enabled = ?,
         updated_at = datetime('now')
         WHERE id = 1",
    )
    .bind(&config.min_sync_level)
    .bind(&config.preferred_language)
    .bind(&config.storage_format)
    .bind(config.auto_fetch_on_import)
    .bind(config.retry_failed)
    .bind(&config.retry_frequency)
    .bind(config.tidal_native_enabled)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Update error: {}", e))?;

    get_lyrics_config(state).await
}

/// Check a lyrics source with the engine probe: `true` when it answered.
/// A missing credential or a source that is down is an error with its detail.
#[tauri::command]
pub async fn test_lyrics_provider(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<bool, String> {
    let probe =
        crate::commands::lyrics::perform_test_lyrics_source(&state.db, &provider_id).await?;
    if probe.is_ok() {
        return Ok(true);
    }
    Err(probe
        .detail
        .unwrap_or_else(|| "Lyrics source did not answer the probe".to_string()))
}

// ==============================================
// SPRINT 5: ADVANCED SETTINGS & POLISH
// ==============================================

pub fn default_download_path() -> String {
    // Deterministic first-run default: prefer the OS audio/home directories, but fall
    // back to a writable location instead of reporting an unusable root on systems
    // where those directories cannot be created or written (locked-down profiles,
    // containers, CI). A default library root MUST always validate as usable.
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(audio_dir) = dirs::audio_dir() {
        candidates.push(audio_dir.join("Syncify"));
    }
    if let Some(home_dir) = dirs::home_dir() {
        candidates.push(home_dir.join("Music").join("Syncify"));
    }
    candidates.push(std::env::temp_dir().join("Syncify"));

    for candidate in candidates {
        if ensure_writable_dir(&candidate) {
            return candidate.to_string_lossy().into_owned();
        }
    }

    std::env::temp_dir()
        .join("Syncify")
        .to_string_lossy()
        .into_owned()
}

/// Creates `dir` (including parents) and verifies it accepts writes via a probe file.
fn ensure_writable_dir(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe_file = dir.join(format!(
        ".syncify_probe_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    match std::fs::write(&probe_file, b"probe") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe_file);
            true
        }
        Err(_) => false,
    }
}

#[tauri::command]
pub async fn get_default_download_path() -> Result<String, String> {
    Ok(default_download_path())
}

fn default_temp_path() -> String {
    if let Some(cache_dir) = dirs::cache_dir() {
        return cache_dir
            .join("Syncify")
            .join(".staging")
            .to_string_lossy()
            .into_owned();
    }
    if let Some(local_data) = dirs::data_local_dir() {
        return local_data
            .join("Syncify")
            .join(".staging")
            .to_string_lossy()
            .into_owned();
    }
    std::env::temp_dir()
        .join("Syncify")
        .join(".staging")
        .to_string_lossy()
        .into_owned()
}

#[tauri::command]
pub async fn get_default_temp_path() -> Result<String, String> {
    Ok(default_temp_path())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathValidationResult {
    pub valid: bool,
    pub exists: bool,
    pub is_dir: bool,
    pub is_writable: bool,
    pub available_bytes: u64,
    pub drive_mounted: bool,
    pub canonical_path: String,
    pub error_message: Option<String>,
}

#[tauri::command]
pub async fn validate_directory_path(path: String) -> Result<PathValidationResult, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(PathValidationResult {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: String::new(),
            error_message: Some("Path cannot be empty".to_string()),
        });
    }

    let p = std::path::Path::new(trimmed);

    // Check drive / root existence
    let drive_mounted = if let Some(prefix) = p.components().next() {
        match prefix {
            std::path::Component::Prefix(p_info) => {
                let prefix_str = p_info.as_os_str().to_string_lossy();
                let root_path = format!("{}\\", prefix_str);
                std::path::Path::new(&root_path).exists()
            }
            std::path::Component::RootDir => true,
            _ => true,
        }
    } else {
        false
    };

    if !drive_mounted {
        return Ok(PathValidationResult {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: trimmed.to_string(),
            error_message: Some(format!(
                "Drive or volume for path '{}' is not mounted or accessible",
                trimmed
            )),
        });
    }

    let exists = p.exists();
    let is_dir = if exists { p.is_dir() } else { false };

    let mut is_writable = false;
    let mut write_err = None;

    if exists {
        if !is_dir {
            return Ok(PathValidationResult {
                valid: false,
                exists: true,
                is_dir: false,
                is_writable: false,
                available_bytes: 0,
                drive_mounted: true,
                canonical_path: trimmed.to_string(),
                error_message: Some(
                    "Specified path exists but is a file, not a directory".to_string(),
                ),
            });
        }

        let probe_file = p.join(format!(
            ".syncify_probe_{}.tmp",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        match std::fs::write(&probe_file, b"probe") {
            Ok(_) => {
                let _ = std::fs::remove_file(&probe_file);
                is_writable = true;
            }
            Err(e) => {
                write_err = Some(format!("Directory is not writable: {}", e));
            }
        }
    } else {
        // Path does not exist. Do NOT create directories or write probe files into nonexistent path.
        // Traverse ancestors upwards to find the first ancestor that exists.
        let mut ancestor = p.parent();
        let mut found_existing = None;
        while let Some(a) = ancestor {
            let candidate = if a.as_os_str().is_empty() {
                std::path::Path::new(".")
            } else {
                a
            };
            if candidate.exists() {
                found_existing = Some(candidate);
                break;
            }
            ancestor = a.parent();
        }

        match found_existing {
            Some(existing_ancestor) => {
                if !existing_ancestor.is_dir() {
                    write_err = Some(format!(
                        "Ancestor path '{}' exists but is not a directory",
                        existing_ancestor.display()
                    ));
                } else {
                    let probe_file = existing_ancestor.join(format!(
                        ".syncify_probe_{}.tmp",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    match std::fs::write(&probe_file, b"probe") {
                        Ok(_) => {
                            let _ = std::fs::remove_file(&probe_file);
                            is_writable = true;
                        }
                        Err(e) => {
                            write_err = Some(format!(
                                "Ancestor directory '{}' is not writable: {}",
                                existing_ancestor.display(),
                                e
                            ));
                        }
                    }
                }
            }
            None => {
                write_err = Some(format!(
                    "No existing parent directory found for path '{}'",
                    trimmed
                ));
            }
        }
    }

    let available_bytes = {
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let mut matched_avail = 0u64;
        let mut max_prefix_len = 0;
        for disk in disks.iter() {
            let mount = disk.mount_point();
            if p.starts_with(mount) {
                let len = mount.to_string_lossy().len();
                if len >= max_prefix_len {
                    max_prefix_len = len;
                    matched_avail = disk.available_space();
                }
            }
        }
        matched_avail
    };

    let valid = is_writable && write_err.is_none();
    let canonical = p.to_string_lossy().to_string();

    Ok(PathValidationResult {
        valid,
        exists: p.exists(),
        is_dir: p.is_dir(),
        is_writable,
        available_bytes,
        drive_mounted: true,
        canonical_path: canonical,
        error_message: write_err,
    })
}

/// Effective download and staging paths descriptor for Sprint S124B
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveDownloadPaths {
    pub library_root: String,
    pub staging_root: String,
    pub path_status: String,
    pub free_space_bytes: u64,
    pub is_writable: bool,
    pub drive_mounted: bool,
    pub exists: bool,
    pub error_message: Option<String>,
    pub download_path_configured: bool,
}

/// Deterministic resolution for effective download library root and staging paths
pub async fn resolve_effective_download_paths(
    db: &crate::DbPool,
) -> Result<EffectiveDownloadPaths, String> {
    // 1. Canonical source: folder_settings.base_folder
    let base_folder_opt: Option<String> = sqlx::query_scalar(
        "SELECT base_folder FROM folder_settings WHERE id = 1 AND base_folder IS NOT NULL AND TRIM(base_folder) != ''"
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error fetching folder_settings: {}", e))?;

    let (canonical_root, download_path_configured) = match base_folder_opt {
        Some(ref s) if !s.trim().is_empty() => (s.trim().to_string(), true),
        _ => {
            // 2. Compatibility fallback: settings table keys (dl_download_path > download_dir > download_path)
            let setting_path: Option<String> = sqlx::query_scalar(
                "SELECT value FROM settings WHERE key IN ('dl_download_path', 'download_dir', 'download_path') AND value IS NOT NULL AND TRIM(value) != '' ORDER BY CASE key WHEN 'dl_download_path' THEN 1 WHEN 'download_dir' THEN 2 ELSE 3 END LIMIT 1"
            )
            .fetch_optional(db)
            .await
            .unwrap_or(None);

            match setting_path {
                Some(ref s) if !s.trim().is_empty() => (s.trim().to_string(), true),
                _ => (default_download_path(), false),
            }
        }
    };

    let validation = validate_directory_path(canonical_root.clone()).await?;

    // Staging root resolution: user-configured dl_temp_dir or temp_dir with fallback to {canonical_root}/.staging
    let configured_temp: Option<String> = sqlx::query_scalar(
        "SELECT value FROM settings WHERE key IN ('dl_temp_dir', 'temp_dir') AND value IS NOT NULL AND TRIM(value) != '' ORDER BY CASE key WHEN 'dl_temp_dir' THEN 1 ELSE 2 END LIMIT 1"
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let staging_root = match configured_temp {
        Some(ref s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => std::path::Path::new(&canonical_root)
            .join(".staging")
            .to_string_lossy()
            .into_owned(),
    };

    let path_status = if !validation.drive_mounted {
        "unmounted".to_string()
    } else if !validation.valid {
        "invalid".to_string()
    } else {
        "valid".to_string()
    };

    Ok(EffectiveDownloadPaths {
        library_root: canonical_root,
        staging_root,
        path_status,
        free_space_bytes: validation.available_bytes,
        is_writable: validation.is_writable,
        drive_mounted: validation.drive_mounted,
        exists: validation.exists,
        error_message: validation.error_message,
        download_path_configured,
    })
}

/// Perform save a single setting and keep canonical folder_settings in sync
pub async fn perform_save_setting(
    db: &crate::DbPool,
    key: String,
    value: String,
) -> Result<(), String> {
    // Sprint S196: Spotify API credentials get dedicated handling
    // (secret encrypted at rest, masked round-trip protection).
    if key.starts_with("spotify_") {
        return perform_save_spotify_setting(db, &key, value.trim()).await;
    }
    if is_encrypted_scrobble_setting_key(&key) {
        return perform_save_encrypted_scrobble_setting(db, &key, value.trim()).await;
    }

    let is_dl_path_key =
        key == "dl_download_path" || key == "download_dir" || key == "download_path";
    let trimmed_val = value.trim();

    // TASK-100 (SEC-016): Guard against overwriting secrets with masked placeholders
    if is_sensitive_setting_key(&key)
        && (trimmed_val.starts_with("••••")
            || trimmed_val.starts_with("****")
            || trimmed_val == "********"
            || trimmed_val.contains("****"))
    {
        tracing::debug!(
            "save ignored for '{}': value is the masked placeholder",
            key
        );
        return Ok(());
    }

    if is_dl_path_key {
        if trimmed_val.is_empty() {
            // Guard: do not overwrite a valid configured path with an empty string from a stale key
            let current_base: Option<String> = sqlx::query_scalar(
                "SELECT base_folder FROM folder_settings WHERE id = 1 AND base_folder IS NOT NULL AND TRIM(base_folder) != ''"
            )
            .fetch_optional(db)
            .await
            .unwrap_or(None);
            if current_base.is_some() {
                return Ok(());
            }
        } else {
            // SB01 (#199): la ruta canónica es folder_settings.base_folder;
            // la clave KV se enruta allí y no se escribe espejo.
            sqlx::query("UPDATE folder_settings SET base_folder = ?, updated_at = datetime('now') WHERE id = 1")
                .bind(trimmed_val)
                .execute(db)
                .await
                .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;
            return Ok(());
        }
    }

    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))",
    )
    .bind(&key)
    .bind(&value)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;
    Ok(())
}

/// S200 — Last.fm API key management (plain KV: the key is a client-side
/// identifier, not a secret like the Spotify credentials from S196).
/// Status returns a masked tail so the UI can show "Configurada · …ab12".
#[derive(Debug, Clone, serde::Serialize)]
pub struct LastfmKeyStatus {
    pub configured: bool,
    pub masked: Option<String>,
    pub source: String, // "settings" | "env" | "none"
}

fn mask_lastfm_key(key: &str) -> String {
    let k = key.trim();
    let count = k.chars().count();
    if count <= 4 {
        "••••".to_string()
    } else {
        let tail: String = k.chars().skip(count - 4).collect();
        format!("••••{}", tail)
    }
}

#[tauri::command]
pub async fn get_lastfm_api_key_status(
    state: State<'_, AppState>,
) -> Result<LastfmKeyStatus, String> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = 'lastfm_api_key' LIMIT 1")
            .fetch_optional(&state.db)
            .await
            .map_err(|e| e.to_string())?;

    if let Some((key,)) = row {
        let key = key.trim().to_string();
        if !key.is_empty() {
            return Ok(LastfmKeyStatus {
                configured: true,
                masked: Some(mask_lastfm_key(&key)),
                source: "settings".to_string(),
            });
        }
    }

    match std::env::var("LASTFM_API_KEY") {
        Ok(key) if !key.trim().is_empty() => Ok(LastfmKeyStatus {
            configured: true,
            masked: Some(mask_lastfm_key(key.trim())),
            source: "env".to_string(),
        }),
        _ => Ok(LastfmKeyStatus {
            configured: false,
            masked: None,
            source: "none".to_string(),
        }),
    }
}

/// Persist (or clear with an empty value) the Last.fm API key.
#[tauri::command]
pub async fn set_lastfm_api_key(state: State<'_, AppState>, api_key: String) -> Result<(), String> {
    let trimmed = api_key.trim().to_string();
    perform_save_setting(&state.db, "lastfm_api_key".to_string(), trimmed).await
}

// ==============================================
// SCROBBLING: LAST.FM & LISTENBRAINZ CREDENTIALS & TOGGLES
// ==============================================

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastfmScrobbleStatus {
    pub enabled: bool,
    pub api_key_configured: bool,
    pub api_key_masked: Option<String>,
    pub api_secret_configured: bool,
    pub api_secret_masked: Option<String>,
    pub session_configured: bool,
    pub username: Option<String>,
    pub auth_paused: bool,
    pub pending_count: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenBrainzScrobbleStatus {
    pub enabled: bool,
    pub token_configured: bool,
    pub token_masked: Option<String>,
    pub username: Option<String>,
    pub auth_paused: bool,
    pub pending_count: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrobbleStatus {
    pub lastfm: LastfmScrobbleStatus,
    pub listenbrainz: ListenBrainzScrobbleStatus,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastfmAuthStart {
    pub token: String,
    pub auth_url: String,
}

fn is_scrobble_secret_masked(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.starts_with("••••")
        || trimmed.starts_with(SPOTIFY_SECRET_MASK_PREFIX)
        || trimmed == "********"
}

fn mask_encrypted_scrobble_secret(stored: &str) -> String {
    let stored = stored.trim();
    if stored.is_empty() {
        return String::new();
    }
    if is_scrobble_secret_masked(stored) {
        return stored.to_string();
    }
    match crate::crypto::decrypt(stored) {
        Ok(plaintext) => mask_lastfm_key(&plaintext),
        Err(_) => "••••".to_string(),
    }
}

fn is_encrypted_scrobble_setting_key(key: &str) -> bool {
    matches!(
        key,
        "lastfm_api_secret" | "lastfm_session_key" | "listenbrainz_user_token"
    )
}

/// Encrypt and persist a scrobble secret (`lastfm_api_secret`, `lastfm_session_key`,
/// `listenbrainz_user_token`). Empty value deletes the row; masked placeholder is a no-op.
pub async fn perform_save_encrypted_scrobble_setting<'e, E>(
    executor: E,
    key: &str,
    raw_value: &str,
) -> Result<(), String>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let trimmed = raw_value.trim();
    if trimmed.is_empty() {
        sqlx::query("DELETE FROM settings WHERE key = ?")
            .bind(key)
            .execute(executor)
            .await
            .map_err(|e| format!("Failed to clear setting '{}': {}", key, e))?;
        return Ok(());
    }
    if is_scrobble_secret_masked(trimmed) {
        tracing::debug!("save ignored for '{}': value is masked placeholder", key);
        return Ok(());
    }
    let encrypted = crate::crypto::encrypt(trimmed).map_err(|e| {
        format!(
            "Failed to encrypt setting '{}': {}. Secret is never stored in plaintext.",
            key, e
        )
    })?;
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))",
    )
    .bind(key)
    .bind(&encrypted)
    .execute(executor)
    .await
    .map_err(|e| format!("Failed to save encrypted setting '{}': {}", key, e))?;
    Ok(())
}

async fn delete_setting_key(db: &crate::DbPool, key: &str) -> Result<(), String> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(key)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to clear setting '{}': {}", key, e))?;
    Ok(())
}

pub async fn perform_get_scrobble_status(db: &crate::DbPool) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        count_queued_scrobbles, load_scrobble_config, ScrobbleProvider, SETTING_LASTFM_USERNAME,
        SETTING_LISTENBRAINZ_USERNAME,
    };

    let config = load_scrobble_config(db).await?;
    let username_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key IN (?, ?)")
            .bind(SETTING_LASTFM_USERNAME)
            .bind(SETTING_LISTENBRAINZ_USERNAME)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to read scrobble usernames: {}", e))?;
    let usernames: std::collections::HashMap<String, String> = username_rows.into_iter().collect();

    let lastfm_pending = count_queued_scrobbles(db, ScrobbleProvider::LastFm).await?;
    let lb_pending = count_queued_scrobbles(db, ScrobbleProvider::ListenBrainz).await?;

    Ok(ScrobbleStatus {
        lastfm: LastfmScrobbleStatus {
            enabled: config.lastfm_enabled,
            api_key_configured: config.lastfm_api_key.is_some(),
            api_key_masked: config.lastfm_api_key.as_deref().map(mask_lastfm_key),
            api_secret_configured: config.lastfm_api_secret.is_some(),
            api_secret_masked: config.lastfm_api_secret.as_deref().map(mask_lastfm_key),
            session_configured: config.lastfm_session_key.is_some(),
            username: usernames
                .get(SETTING_LASTFM_USERNAME)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            auth_paused: config.lastfm_auth_paused,
            pending_count: lastfm_pending,
        },
        listenbrainz: ListenBrainzScrobbleStatus {
            enabled: config.listenbrainz_enabled,
            token_configured: config.listenbrainz_user_token.is_some(),
            token_masked: config
                .listenbrainz_user_token
                .as_deref()
                .map(mask_lastfm_key),
            username: usernames
                .get(SETTING_LISTENBRAINZ_USERNAME)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            auth_paused: config.listenbrainz_auth_paused,
            pending_count: lb_pending,
        },
    })
}

pub async fn perform_set_scrobble_enabled(
    db: &crate::DbPool,
    provider: &str,
    enabled: bool,
) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        ScrobbleProvider, SETTING_SCROBBLE_LASTFM_ENABLED, SETTING_SCROBBLE_LISTENBRAINZ_ENABLED,
    };
    let key = match ScrobbleProvider::parse(provider) {
        Some(ScrobbleProvider::LastFm) => SETTING_SCROBBLE_LASTFM_ENABLED,
        Some(ScrobbleProvider::ListenBrainz) => SETTING_SCROBBLE_LISTENBRAINZ_ENABLED,
        None => {
            return Err(format!(
                "Unsupported scrobble provider '{}' (expected 'lastfm' or 'listenbrainz')",
                provider
            ))
        }
    };
    perform_save_setting(db, key.to_string(), enabled.to_string()).await?;
    perform_get_scrobble_status(db).await
}

pub async fn perform_start_lastfm_auth(
    db: &crate::DbPool,
    base_url: Option<&str>,
) -> Result<LastfmAuthStart, String> {
    let config = crate::services::scrobbler::load_scrobble_config(db).await?;
    let api_key = config
        .lastfm_api_key
        .ok_or_else(|| "Last.fm API key is not configured".to_string())?;
    let api_secret = config
        .lastfm_api_secret
        .ok_or_else(|| "Last.fm API secret is not configured".to_string())?;

    let mut client =
        crate::services::lastfm::LastFmClient::with_credentials(api_key, Some(api_secret), None);
    if let Some(url) = base_url {
        client = client.with_base_url(url);
    }
    let token = client.auth_get_token().await.map_err(|e| e.to_string())?;
    let auth_url = client.auth_url(&token);
    Ok(LastfmAuthStart { token, auth_url })
}

pub async fn perform_complete_lastfm_auth(
    db: &crate::DbPool,
    token: &str,
    base_url: Option<&str>,
) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        load_scrobble_config, resume_provider_auth, ScrobbleProvider, SETTING_LASTFM_SESSION_KEY,
        SETTING_LASTFM_USERNAME, SETTING_SCROBBLE_LASTFM_ENABLED,
    };
    let config = load_scrobble_config(db).await?;
    let api_key = config
        .lastfm_api_key
        .ok_or_else(|| "Last.fm API key is not configured".to_string())?;
    let api_secret = config
        .lastfm_api_secret
        .ok_or_else(|| "Last.fm API secret is not configured".to_string())?;

    let mut client =
        crate::services::lastfm::LastFmClient::with_credentials(api_key, Some(api_secret), None);
    if let Some(url) = base_url {
        client = client.with_base_url(url);
    }
    let session = client
        .auth_get_session(token)
        .await
        .map_err(|e| e.to_string())?;

    perform_save_encrypted_scrobble_setting(db, SETTING_LASTFM_SESSION_KEY, &session.key).await?;
    perform_save_setting(db, SETTING_LASTFM_USERNAME.to_string(), session.name).await?;
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LASTFM_ENABLED.to_string(),
        "true".to_string(),
    )
    .await?;
    resume_provider_auth(db, ScrobbleProvider::LastFm).await?;

    perform_get_scrobble_status(db).await
}

pub async fn perform_disconnect_lastfm(db: &crate::DbPool) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        SETTING_LASTFM_SESSION_KEY, SETTING_LASTFM_USERNAME, SETTING_SCROBBLE_LASTFM_AUTH_PAUSED,
        SETTING_SCROBBLE_LASTFM_ENABLED,
    };
    delete_setting_key(db, SETTING_LASTFM_SESSION_KEY).await?;
    delete_setting_key(db, SETTING_LASTFM_USERNAME).await?;
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LASTFM_ENABLED.to_string(),
        "false".to_string(),
    )
    .await?;
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LASTFM_AUTH_PAUSED.to_string(),
        "false".to_string(),
    )
    .await?;
    perform_get_scrobble_status(db).await
}

pub async fn perform_validate_and_save_listenbrainz_token(
    db: &crate::DbPool,
    token: &str,
    base_url: Option<&str>,
) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        resume_provider_auth, ScrobbleProvider, SETTING_LISTENBRAINZ_USERNAME,
        SETTING_LISTENBRAINZ_USER_TOKEN, SETTING_SCROBBLE_LISTENBRAINZ_ENABLED,
    };
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("ListenBrainz user token cannot be empty".to_string());
    }
    let mut client = crate::services::listenbrainz::ListenBrainzClient::new(trimmed.to_string());
    if let Some(url) = base_url {
        client = client.with_base_url(url);
    }
    let validation = client.validate_token().await.map_err(|e| e.to_string())?;

    perform_save_encrypted_scrobble_setting(db, SETTING_LISTENBRAINZ_USER_TOKEN, trimmed).await?;
    if let Some(username) = validation.user_name {
        perform_save_setting(db, SETTING_LISTENBRAINZ_USERNAME.to_string(), username).await?;
    }
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LISTENBRAINZ_ENABLED.to_string(),
        "true".to_string(),
    )
    .await?;
    resume_provider_auth(db, ScrobbleProvider::ListenBrainz).await?;

    perform_get_scrobble_status(db).await
}

pub async fn perform_disconnect_listenbrainz(db: &crate::DbPool) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        SETTING_LISTENBRAINZ_USERNAME, SETTING_LISTENBRAINZ_USER_TOKEN,
        SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED, SETTING_SCROBBLE_LISTENBRAINZ_ENABLED,
    };
    delete_setting_key(db, SETTING_LISTENBRAINZ_USER_TOKEN).await?;
    delete_setting_key(db, SETTING_LISTENBRAINZ_USERNAME).await?;
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LISTENBRAINZ_ENABLED.to_string(),
        "false".to_string(),
    )
    .await?;
    perform_save_setting(
        db,
        SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED.to_string(),
        "false".to_string(),
    )
    .await?;
    perform_get_scrobble_status(db).await
}

#[tauri::command]
pub async fn get_scrobble_status(state: State<'_, AppState>) -> Result<ScrobbleStatus, String> {
    perform_get_scrobble_status(&state.db).await
}

#[tauri::command]
pub async fn set_scrobble_enabled(
    state: State<'_, AppState>,
    provider: String,
    enabled: bool,
) -> Result<ScrobbleStatus, String> {
    perform_set_scrobble_enabled(&state.db, &provider, enabled).await
}

#[tauri::command]
pub async fn set_lastfm_api_secret(
    state: State<'_, AppState>,
    api_secret: String,
) -> Result<(), String> {
    perform_save_encrypted_scrobble_setting(
        &state.db,
        crate::services::scrobbler::SETTING_LASTFM_API_SECRET,
        &api_secret,
    )
    .await
}

#[tauri::command]
pub async fn start_lastfm_auth(state: State<'_, AppState>) -> Result<LastfmAuthStart, String> {
    perform_start_lastfm_auth(&state.db, None).await
}

#[tauri::command]
pub async fn complete_lastfm_auth(
    state: State<'_, AppState>,
    token: String,
) -> Result<ScrobbleStatus, String> {
    let status = perform_complete_lastfm_auth(&state.db, &token, None).await?;
    let db = state.db.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = crate::services::scrobbler::flush_scrobble_queue(&db).await {
            tracing::warn!("scrobbler: post-auth Last.fm flush failed: {}", err);
        }
    });
    Ok(status)
}

#[tauri::command]
pub async fn disconnect_lastfm(state: State<'_, AppState>) -> Result<ScrobbleStatus, String> {
    perform_disconnect_lastfm(&state.db).await
}

#[tauri::command]
pub async fn validate_and_save_listenbrainz_token(
    state: State<'_, AppState>,
    token: String,
) -> Result<ScrobbleStatus, String> {
    let status = perform_validate_and_save_listenbrainz_token(&state.db, &token, None).await?;
    let db = state.db.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = crate::services::scrobbler::flush_scrobble_queue(&db).await {
            tracing::warn!("scrobbler: post-auth ListenBrainz flush failed: {}", err);
        }
    });
    Ok(status)
}

pub async fn perform_retry_scrobble_queue(
    db: &crate::DbPool,
    provider: &str,
    base_url: Option<&str>,
) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{
        flush_provider_scrobble_queue, flush_provider_scrobble_queue_with_endpoints, now_unix_secs,
        rearm_pending_scrobbles, ScrobbleProvider,
    };
    let parsed = ScrobbleProvider::parse(provider).ok_or_else(|| {
        format!(
            "Unsupported scrobble provider '{}' (expected 'lastfm' or 'listenbrainz')",
            provider
        )
    })?;
    let now_ts = now_unix_secs();
    rearm_pending_scrobbles(db, parsed, now_ts).await?;
    if base_url.is_some() {
        flush_provider_scrobble_queue_with_endpoints(db, parsed, now_ts, base_url).await?;
    } else {
        flush_provider_scrobble_queue(db, parsed).await?;
    }
    perform_get_scrobble_status(db).await
}

pub async fn perform_clear_scrobble_queue(
    db: &crate::DbPool,
    provider: &str,
) -> Result<ScrobbleStatus, String> {
    use crate::services::scrobbler::{clear_queued_scrobbles, ScrobbleProvider};
    let parsed = ScrobbleProvider::parse(provider).ok_or_else(|| {
        format!(
            "Unsupported scrobble provider '{}' (expected 'lastfm' or 'listenbrainz')",
            provider
        )
    })?;
    clear_queued_scrobbles(db, parsed).await?;
    perform_get_scrobble_status(db).await
}

#[tauri::command]
pub async fn disconnect_listenbrainz(state: State<'_, AppState>) -> Result<ScrobbleStatus, String> {
    perform_disconnect_listenbrainz(&state.db).await
}

#[tauri::command]
pub async fn retry_scrobble_queue(
    state: State<'_, AppState>,
    provider: String,
) -> Result<ScrobbleStatus, String> {
    perform_retry_scrobble_queue(&state.db, &provider, None).await
}

#[tauri::command]
pub async fn clear_scrobble_queue(
    state: State<'_, AppState>,
    provider: String,
) -> Result<ScrobbleStatus, String> {
    perform_clear_scrobble_queue(&state.db, &provider).await
}

// ==============================================
// SPRINT S203: GLOBAL MAX QUALITY CEILING (KV)
// ==============================================
//
// Single download-quality ceiling applied to EVERY enqueue path (manual queue,
// favorites mass-download, fallbacks). Stored as a plain KV row in `settings`
// (exact lastfm_api_key pattern from S200) under `global_max_quality`.
//
// Canonical vocabulary: 'any' | 'hires' | 'lossless' | 'high'
//   - 'any'      → no ceiling (default; byte-for-byte current behaviour)
//   - 'hires'    → 24-bit allowed
//   - 'lossless' → 16-bit FLAC max (Tidal must never receive HI_RES*; Qobuz
//                  receives a string that maps to format_id 6 only)
//   - 'high'     → 320 kbps tier max (Qobuz format_id 5 / Tidal AAC "HIGH")
//
// Enforcement happens in worker.rs where the DownloadRequest quality string is
// resolved: effective = min(global_ceiling, quality_preferences.max_quality of
// the item's service). The pure helpers below are unit-tested and shared with
// the worker via crate::commands::*.

pub const GLOBAL_MAX_QUALITY_KEY: &str = "global_max_quality";

/// Canonical ceiling values accepted for storage.
pub const GLOBAL_MAX_QUALITY_VALUES: [&str; 4] = ["any", "hires", "lossless", "high"];

/// Strictly parse a user/UI-provided value into the canonical vocabulary.
/// Returns None for unknown spellings so setters can reject them loudly
/// instead of silently storing something that would fail-open later.
pub fn parse_canonical_global_max_quality(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "any" | "best" | "auto" | "" => Some("any"),
        "high" | "normal" | "320" | "320kbps" => Some("high"),
        "lossless" | "cd" | "flac" | "16-44" | "flac_16" => Some("lossless"),
        "hires" | "hi_res" | "hi-res" | "hi_res_lossless" | "hires_lossless" | "master"
        | "24-96" | "24-192" | "flac_24" => Some("hires"),
        _ => None,
    }
}

/// Defensive read-side canonicalization: any stored/legacy/unknown spelling is
/// folded into {'any','hires','lossless','high'}. Unknown or empty degrades to
/// "any" (fail-open == documented default), so a stray KV value can never brick
/// downloads. Callers log a warning when the raw input was non-empty garbage.
pub fn canonical_global_max_quality(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => parse_canonical_global_max_quality(v).unwrap_or("any"),
        None => "any",
    }
}

/// Restrictive rank of a CANONICAL ceiling value. Higher = allows more.
/// 'any' does not constrain (== hires headroom); only high < lossless < hires
/// are real restrictions. Used with `min()` to combine ceilings.
pub fn global_ceiling_rank(canonical: &str) -> u8 {
    match canonical {
        "high" => 1,
        "lossless" => 2,
        _ => 3, // "any" | "hires"
    }
}

/// Check if a service's quality preference delegates/inherits to the global ceiling.
/// Empty/missing or explicit "inherit", "inherit_global", "global", "default" inherit.
pub fn is_service_quality_inherited(raw: Option<&str>) -> bool {
    let Some(v) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    matches!(
        v.to_ascii_lowercase().as_str(),
        "inherit" | "inherit_global" | "global" | "default"
    )
}

/// Rank of a per-service `quality_preferences.max_quality` row (migration 0009).
/// Vocabulary there is looser ('master' for Tidal seed, UI also offers
/// 'normal'), so synonyms map here: 'normal'→high(1) per S203 spec.
/// Returns None when there is no usable constraint (missing row, empty,
/// explicit inherit, or unknown vocabulary) meaning "this service adds no extra cap".
pub fn service_max_quality_rank(raw: Option<&str>) -> Option<u8> {
    let v = raw.map(str::trim).filter(|s| !s.is_empty())?;
    match v.to_ascii_lowercase().as_str() {
        "high" | "normal" | "320" | "320kbps" | "medium" => Some(1),
        "lossless" | "cd" | "flac" | "16-44" | "flac_16" => Some(2),
        "hires" | "hi_res" | "hi-res" | "hi_res_lossless" | "hires_lossless" | "master"
        | "24-96" | "24-192" | "flac_24" => Some(3),
        // Explicit "no cap" rows constrain nothing.
        "any" | "best" | "auto" | "unlimited" => Some(3),
        // Explicit inherit rows delegate to global ceiling.
        "inherit" | "inherit_global" | "global" | "default" => None,
        _ => None,
    }
}

/// Clamp a requested download-quality string under a ceiling rank.
///
/// Request intent ranks: HIGH(1) < LOSSLESS(2) <= HI_RES/max(3). Queue labels
/// come CHECK-constrained ('hires'|'lossless'|'high'|'any') but call sites may
/// pass API-style strings too; anything unrecognized or absent means "request
/// the maximum" (rank 3 — identical to the historical HI_RES_LOSSLESS default).
///
/// Output is the service-agnostic request label both resolvers understand:
///   3 → "HI_RES_LOSSLESS" (Tidal modern enum / Qobuz format cascade 27→7→6)
///   2 → "LOSSLESS"        (Tidal classic LOSSLESS / Qobuz format_ids ["6"])
///   1 → "HIGH"            (Tidal AAC 320 / Qobuz format_id 5)
pub fn clamp_quality_request(requested: Option<&str>, ceiling_rank: u8) -> String {
    let requested_rank = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        None => 3u8,
        Some(v) => match v.to_ascii_uppercase().as_str() {
            "HIGH" | "320" | "320KBPS" | "LOSSY" => 1,
            "LOSSLESS" | "CD" | "FLAC" | "16-44" | "16/44" | "16-44.1" => 2,
            _ => 3, // hires/HI_RES*/any/unrecognized → max intent
        },
    };
    match requested_rank.min(ceiling_rank) {
        1 => "HIGH".to_string(),
        2 => "LOSSLESS".to_string(),
        _ => "HI_RES_LOSSLESS".to_string(),
    }
}

/// Read the global ceiling from the settings KV, canonicalized.
/// Missing row / empty / unreadable → "any" (current behaviour preserved).
pub async fn perform_get_global_max_quality(db: &crate::DbPool) -> Result<String, String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ? LIMIT 1")
        .bind(GLOBAL_MAX_QUALITY_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading {}: {}", GLOBAL_MAX_QUALITY_KEY, e))?;

    let raw = row.map(|(v,)| v);
    if let Some(ref v) = raw {
        let trimmed = v.trim();
        if !trimmed.is_empty() && parse_canonical_global_max_quality(trimmed).is_none() {
            tracing::warn!(
                key = GLOBAL_MAX_QUALITY_KEY,
                raw_value = %trimmed,
                "Unknown global_max_quality stored; treating as 'any' (no ceiling)"
            );
        }
    }
    Ok(canonical_global_max_quality(raw.as_deref()).to_string())
}

/// IPC get (lastfm pattern). NOTE: registration line pending in main.rs
/// generate_handler![] — see S203 report section C. The UI currently uses the
/// already-registered generic get_kv_settings/save_setting pair, which reads
/// and writes the exact same KV row.
#[tauri::command]
pub async fn get_global_max_quality(state: State<'_, AppState>) -> Result<String, String> {
    perform_get_global_max_quality(&state.db).await
}

/// IPC set with strict validation: rejects values outside the canonical
/// vocabulary instead of storing something unenforceable.
#[tauri::command]
pub async fn set_global_max_quality(
    state: State<'_, AppState>,
    value: String,
) -> Result<String, String> {
    let canonical = parse_canonical_global_max_quality(&value).ok_or_else(|| {
        format!(
            "Invalid global_max_quality '{}': expected one of {}",
            value,
            GLOBAL_MAX_QUALITY_VALUES.join("|")
        )
    })?;
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(GLOBAL_MAX_QUALITY_KEY)
    .bind(canonical)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Failed to save {}: {}", GLOBAL_MAX_QUALITY_KEY, e))?;
    tracing::info!(ceiling = %canonical, "Global max download quality updated");
    Ok(canonical.to_string())
}

/// Save a single string setting
#[tauri::command]
pub async fn save_setting(
    state: State<'_, AppState>,
    key: String,
    value: String,
) -> Result<(), String> {
    perform_save_setting(&state.db, key.clone(), value).await?;
    if key.starts_with("spotify_") {
        refresh_spotify_credentials_cache(&state.db).await;
    }
    if matches!(
        key.as_str(),
        "dl_download_path" | "download_dir" | "download_path"
    ) {
        state.storage_stats_cache.invalidate_all();
    }
    Ok(())
}

/// Perform get multiple settings by keys mapping them to a HashMap (with sensitive masking)
pub async fn perform_get_kv_settings(
    db: &crate::DbPool,
    keys: Vec<String>,
) -> Result<std::collections::HashMap<String, String>, String> {
    if keys.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let placeholders = keys.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let query_str = format!(
        "SELECT key, value FROM settings WHERE key IN ({})",
        placeholders
    );
    let mut query = sqlx::query_as::<_, (String, String)>(&query_str);
    for key in &keys {
        query = query.bind(key);
    }
    let rows: Vec<(String, String)> = query
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to get settings: {}", e))?;

    let mut result: std::collections::HashMap<String, String> = rows.into_iter().collect();

    // ── TASK-100 (SEC-016): Mask sensitive keys ─────────────────────────
    // Never leak secrets, tokens, API keys, passwords or encryption keys.
    for (key, value) in result.iter_mut() {
        if is_sensitive_setting_key(key) {
            *value = mask_sensitive_setting_value(key, value);
        }
    }

    if keys.iter().any(|k| k.starts_with("spotify_")) {
        match perform_load_spotify_api_credentials(db).await {
            Ok(_) => {}
            Err(e) => tracing::warn!("Spotify API credentials cache refresh failed: {}", e),
        }
    }

    let requested_download_path = keys
        .iter()
        .any(|key| key == "dl_download_path" || key == "download_dir" || key == "download_path");
    let missing_or_blank_download_path = requested_download_path
        && result
            .get("dl_download_path")
            .or_else(|| result.get("download_dir"))
            .or_else(|| result.get("download_path"))
            .map(|value| value.trim().is_empty())
            .unwrap_or(true);

    if missing_or_blank_download_path {
        // SB01 (#199): solo lectura a través (read-through). La ruta canónica
        // vive en folder_settings; ya no se auto-siembran espejos en la KV
        // para lectores legacy — esos lectores resuelven por su cuenta.
        let eff = resolve_effective_download_paths(db)
            .await
            .map(|e| e.library_root)
            .unwrap_or_else(|_| default_download_path());

        result.insert("dl_download_path".to_string(), eff);
    }

    Ok(result)
}

/// Get multiple settings by keys mapping them to a Hashmap
#[tauri::command]
pub async fn get_kv_settings(
    state: State<'_, AppState>,
    keys: Vec<String>,
) -> Result<std::collections::HashMap<String, String>, String> {
    perform_get_kv_settings(&state.db, keys).await
}

/// Perform save multiple settings with a transaction
pub async fn perform_save_settings_batch(
    db: &crate::DbPool,
    settings: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin transaction: {}", e))?;

    let mut new_dl_path: Option<String> = None;
    let mut saved_spotify_keys = false;
    for (k, v) in &settings {
        if (k == "dl_download_path" || k == "download_dir" || k == "download_path")
            && !v.trim().is_empty()
        {
            new_dl_path = Some(v.trim().to_string());
        }
    }

    if let Some(ref path) = new_dl_path {
        sqlx::query(
            "UPDATE folder_settings SET base_folder = ?, updated_at = datetime('now') WHERE id = 1",
        )
        .bind(path)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to sync folder_settings: {}", e))?;
    }

    for (key, value) in &settings {
        // Sprint S196: Spotify API credentials (encrypted secret, mask guard).
        if key.starts_with("spotify_") {
            saved_spotify_keys = true;
            perform_save_spotify_setting(&mut *tx, key, value.trim())
                .await
                .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;
            continue;
        }
        if is_encrypted_scrobble_setting_key(key) {
            perform_save_encrypted_scrobble_setting(&mut *tx, key, value.trim())
                .await
                .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;
            continue;
        }
        // TASK-100 (SEC-016): Guard against wiping secrets with masked placeholders in batch save
        if is_sensitive_setting_key(key) {
            let trimmed = value.trim();
            if trimmed.starts_with("••••")
                || trimmed.starts_with("****")
                || trimmed == "********"
                || trimmed.contains("****")
            {
                continue;
            }
        }
        let is_dl_key =
            key == "dl_download_path" || key == "download_dir" || key == "download_path";
        if is_dl_key && value.trim().is_empty() && new_dl_path.is_none() {
            // Guard against wiping configured path
            continue;
        }
        let val_to_write = if is_dl_key {
            new_dl_path.as_deref().unwrap_or(value)
        } else {
            value
        };

        sqlx::query(
            "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))"
        )
        .bind(key)
        .bind(val_to_write)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit settings: {}", e))?;

    if saved_spotify_keys {
        refresh_spotify_credentials_cache(db).await;
    }

    Ok(())
}

/// Save multiple settings with a transaction
#[tauri::command]
pub async fn save_settings_batch(
    state: State<'_, AppState>,
    settings: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    let touches_download_path = settings.keys().any(|k| {
        matches!(
            k.as_str(),
            "dl_download_path" | "download_dir" | "download_path"
        )
    });
    perform_save_settings_batch(&state.db, settings).await?;
    if touches_download_path {
        state.storage_stats_cache.invalidate_all();
    }
    Ok(())
}

// ==============================================
// SPRINT 120: UNIFIED DOWNLOADS & SIDECAR SETTINGS
// ==============================================

/// Unified DTO for downloads, folder templates, concurrency, sidecar flags, and effective paths
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadSettingsDto {
    pub download_path: String,
    #[serde(default)]
    pub temporary_root: Option<String>,
    pub folder_template: String,
    pub file_template: String,
    pub artist_separator: String,
    pub replace_spaces_with: Option<String>,
    pub max_path_length: i64,
    pub fallback_action: String,
    pub max_concurrent_downloads: i64,
    pub retry_failed: bool,
    pub organize_by_artist: bool,
    pub organize_by_album: bool,
    pub generate_lyrics_lrc: bool,
    pub generate_cover_art: bool,
    pub generate_animated_cover: bool,
    /// #623: opt-in embed of the animated WebP as the FLAC CoverFront block.
    #[serde(default)]
    pub embed_animated_cover: bool,
    pub generate_booklet: bool,
    pub generate_artist_sidecars: bool,
    #[serde(default)]
    pub library_root: Option<String>,
    #[serde(default)]
    pub staging_root: Option<String>,
    #[serde(default)]
    pub path_status: Option<String>,
    #[serde(default)]
    pub free_space_bytes: Option<u64>,
    #[serde(default)]
    pub download_path_configured: bool,
}

/// Perform get unified download and file structure settings
pub async fn perform_get_download_settings(
    state: &AppState,
) -> Result<DownloadSettingsDto, String> {
    tracing::info!("get_download_settings called");

    let folder: FolderSettings = perform_get_folder_settings(&state.db).await?;

    let effective = resolve_effective_download_paths(&state.db).await?;

    let kv_rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM settings WHERE key LIKE 'dl_%' OR key IN ('download_dir', 'temp_dir')")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    let mut dl_map = std::collections::HashMap::new();
    for (k, v) in kv_rows {
        dl_map.insert(k, v);
    }

    let download_path = effective.library_root.clone();
    let temporary_root = dl_map
        .get("dl_temp_dir")
        .or_else(|| dl_map.get("temp_dir"))
        .cloned()
        .or_else(|| Some(effective.staging_root.clone()));
    let retry_failed = dl_map
        .get("dl_retry_failed")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let organize_by_artist = dl_map
        .get("dl_create_artist_folder")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let organize_by_album = dl_map
        .get("dl_create_album_folder")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);

    let generate_lyrics_lrc = dl_map
        .get("dl_generate_lyrics_lrc")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_cover_art = dl_map
        .get("dl_generate_cover_art")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_animated_cover = dl_map
        .get("dl_generate_animated_cover")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let embed_animated_cover = dl_map
        .get("dl_embed_animated_cover")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);
    let generate_booklet = dl_map
        .get("dl_generate_booklet")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_artist_sidecars = dl_map
        .get("dl_generate_artist_sidecars")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);

    // SB01 (#199): el DTO muestra el valor de la superficie canónica
    // (sync_settings, con lectura tolerante del resto legacy en la KV); el
    // worker vivo solo es el último recurso si la BD no dice nada.
    let canonical_concurrency: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(
            (SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1),
            (SELECT CAST(value AS INTEGER) FROM settings
             WHERE key = 'dl_concurrent_downloads' AND value IS NOT NULL AND TRIM(value) != '')
        )",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let max_concurrent =
        canonical_concurrency.unwrap_or_else(|| state.worker_state.max_concurrent() as i64);

    Ok(DownloadSettingsDto {
        download_path,
        temporary_root,
        folder_template: folder.folder_template,
        file_template: folder.file_template,
        artist_separator: folder.artist_separator,
        replace_spaces_with: folder.replace_spaces_with,
        max_path_length: folder.max_path_length,
        fallback_action: folder.fallback_action,
        max_concurrent_downloads: max_concurrent,
        retry_failed,
        organize_by_artist,
        organize_by_album,
        generate_lyrics_lrc,
        generate_cover_art,
        generate_animated_cover,
        embed_animated_cover,
        generate_booklet,
        generate_artist_sidecars,
        library_root: Some(effective.library_root),
        staging_root: Some(effective.staging_root),
        path_status: Some(effective.path_status),
        free_space_bytes: Some(effective.free_space_bytes),
        download_path_configured: effective.download_path_configured,
    })
}

/// Get unified download and file structure settings
#[tauri::command]
pub async fn get_download_settings(
    state: State<'_, AppState>,
) -> Result<DownloadSettingsDto, String> {
    perform_get_download_settings(&state).await
}

/// Perform save unified download and file structure settings
pub async fn perform_save_download_settings(
    state: &AppState,
    settings: DownloadSettingsDto,
) -> Result<DownloadSettingsDto, String> {
    tracing::info!("save_download_settings called");

    // 1. Update folder_settings table (canonical library_root)
    sqlx::query(
        "UPDATE folder_settings SET base_folder = ?, folder_template = ?, file_template = ?,
         artist_separator = ?, replace_spaces_with = ?, max_path_length = ?,
         fallback_action = ?, updated_at = datetime('now') WHERE id = 1",
    )
    .bind(&settings.download_path)
    .bind(&settings.folder_template)
    .bind(&settings.file_template)
    .bind(&settings.artist_separator)
    .bind(&settings.replace_spaces_with)
    .bind(settings.max_path_length)
    .bind(&settings.fallback_action)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Database error updating folder_settings: {}", e))?;

    // 2. Update sync_settings, advanced_settings, and worker state
    // Note: rate_limit_delay_ms (the Sync-tab inter-download delay) is no longer
    // touched here; it has its own surface via save_sync_settings. The retired
    // dl_retry_count/dl_retry_delay keys are not written anymore (#261).
    sqlx::query(
        "UPDATE sync_settings SET max_concurrent_downloads = ?, updated_at = CURRENT_TIMESTAMP WHERE id = 1"
    )
    .bind(settings.max_concurrent_downloads as i32)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Database error updating sync_settings: {}", e))?;

    // SB01 (#199): sync_settings es la única superficie del límite
    // concurrente; ni advanced_settings ni la KV reciben copia.
    state
        .worker_state
        .set_max_concurrent(settings.max_concurrent_downloads as usize);

    // 3. Update settings key-value table. SB01: fuera el espejo triple de la
    // ruta (dl_download_path/download_dir/download_path) y la copia del límite
    // concurrente — la ruta vive en folder_settings y el límite en
    // sync_settings. Las claves dl_generate_* y dl_retry_failed siguen siendo
    // la superficie canónica de sus valores (única escritura).
    let mut kv_pairs = vec![
        (
            "dl_retry_failed".to_string(),
            settings.retry_failed.to_string(),
        ),
        (
            "dl_create_artist_folder".to_string(),
            settings.organize_by_artist.to_string(),
        ),
        (
            "dl_create_album_folder".to_string(),
            settings.organize_by_album.to_string(),
        ),
        (
            "dl_generate_lyrics_lrc".to_string(),
            settings.generate_lyrics_lrc.to_string(),
        ),
        (
            "dl_generate_cover_art".to_string(),
            settings.generate_cover_art.to_string(),
        ),
        (
            "dl_generate_animated_cover".to_string(),
            settings.generate_animated_cover.to_string(),
        ),
        (
            "dl_embed_animated_cover".to_string(),
            settings.embed_animated_cover.to_string(),
        ),
        (
            "dl_generate_booklet".to_string(),
            settings.generate_booklet.to_string(),
        ),
        (
            "dl_generate_artist_sidecars".to_string(),
            settings.generate_artist_sidecars.to_string(),
        ),
    ];

    if let Some(ref tr) = settings.temporary_root {
        kv_pairs.push(("dl_temp_dir".to_string(), tr.clone()));
        kv_pairs.push(("temp_dir".to_string(), tr.clone()));
    }

    for (k, v) in kv_pairs {
        sqlx::query("INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at")
            .bind(&k)
            .bind(&v)
            .execute(&state.db)
            .await
            .map_err(|e| format!("Database error saving setting '{}': {}", k, e))?;
    }

    state.storage_stats_cache.invalidate_all();

    perform_get_download_settings(state).await
}

/// Save unified download and file structure settings
#[tauri::command]
pub async fn save_download_settings(
    state: State<'_, AppState>,
    settings: DownloadSettingsDto,
) -> Result<DownloadSettingsDto, String> {
    perform_save_download_settings(&state, settings).await
}

/// Perform update fallback action policy for layout and downloads
pub async fn perform_update_fallback_action(
    db: &crate::DbPool,
    fallback_action: String,
) -> Result<String, String> {
    tracing::info!("update_fallback_action: {}", fallback_action);
    sqlx::query(
        "UPDATE folder_settings SET fallback_action = ?, updated_at = datetime('now') WHERE id = 1",
    )
    .bind(&fallback_action)
    .execute(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;
    Ok(fallback_action)
}

/// Update fallback action policy for layout and downloads
#[tauri::command]
pub async fn update_fallback_action(
    state: State<'_, AppState>,
    fallback_action: String,
) -> Result<String, String> {
    perform_update_fallback_action(&state.db, fallback_action).await
}

/// Sidecar settings DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarSettingsDto {
    pub generate_lyrics_lrc: bool,
    pub generate_cover_art: bool,
    pub generate_animated_cover: bool,
    /// #623: opt-in embed of the animated WebP as the FLAC CoverFront block.
    #[serde(default)]
    pub embed_animated_cover: bool,
    pub generate_booklet: bool,
    pub generate_artist_sidecars: bool,
}

/// Perform get sidecar generation flags
pub async fn perform_get_sidecar_settings(
    db: &crate::DbPool,
) -> Result<SidecarSettingsDto, String> {
    tracing::info!("get_sidecar_settings called");
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT key, value FROM settings WHERE key LIKE 'dl_generate_%' OR key = 'dl_embed_animated_cover'",
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();

    let mut dto = SidecarSettingsDto {
        generate_lyrics_lrc: true,
        generate_cover_art: true,
        generate_animated_cover: true,
        embed_animated_cover: false,
        generate_booklet: true,
        generate_artist_sidecars: true,
    };

    for (k, v) in rows {
        match k.as_str() {
            "dl_generate_lyrics_lrc" => dto.generate_lyrics_lrc = v == "true" || v == "1",
            "dl_generate_cover_art" => dto.generate_cover_art = v == "true" || v == "1",
            "dl_generate_animated_cover" => dto.generate_animated_cover = v == "true" || v == "1",
            "dl_embed_animated_cover" => dto.embed_animated_cover = v == "true" || v == "1",
            "dl_generate_booklet" => dto.generate_booklet = v == "true" || v == "1",
            "dl_generate_artist_sidecars" => dto.generate_artist_sidecars = v == "true" || v == "1",
            _ => {}
        }
    }

    Ok(dto)
}

/// Perform update sidecar generation flags
#[cfg(any(test, feature = "test-helpers"))]
pub async fn perform_update_sidecar_settings(
    db: &crate::DbPool,
    settings: SidecarSettingsDto,
) -> Result<SidecarSettingsDto, String> {
    tracing::info!("update_sidecar_settings: {:?}", settings);

    let kvs = vec![
        (
            "dl_generate_lyrics_lrc",
            settings.generate_lyrics_lrc.to_string(),
        ),
        (
            "dl_generate_cover_art",
            settings.generate_cover_art.to_string(),
        ),
        (
            "dl_generate_animated_cover",
            settings.generate_animated_cover.to_string(),
        ),
        (
            "dl_embed_animated_cover",
            settings.embed_animated_cover.to_string(),
        ),
        ("dl_generate_booklet", settings.generate_booklet.to_string()),
        (
            "dl_generate_artist_sidecars",
            settings.generate_artist_sidecars.to_string(),
        ),
    ];

    for (k, v) in kvs {
        sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
            .bind(k)
            .bind(v)
            .execute(db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;
    }

    perform_get_sidecar_settings(db).await
}

// ==============================================
// SPRINT 148: CANONICAL EFFECTIVE DOWNLOAD PREFERENCES
// ==============================================

/// Resolve all effective download and scheduling preferences from canonical sources
pub async fn resolve_effective_download_preferences(
    db: &crate::DbPool,
) -> Result<EffectiveDownloadPreferences, String> {
    tracing::info!("resolve_effective_download_preferences called");

    // 1. Effective paths
    let effective_paths = resolve_effective_download_paths(db).await?;

    // 2. Folder settings — el fallback sale de la fuente única de defaults
    // (settings_defaults); la plantilla divergente `[{Year}]` se retira.
    let folder: FolderSettings =
        perform_get_folder_settings(db)
            .await
            .unwrap_or_else(|_| FolderSettings {
                base_folder: effective_paths.library_root.clone(),
                ..crate::models::FolderSettings::default()
            });

    // 3. Sync settings — fallback desde la fuente única (antes divergía:
    // auto_sync TRUE / 1 'hours' / startup TRUE contra la semilla FALSE /
    // 60 'minutes' / FALSE).
    let sync: SyncSettings = sqlx::query_as::<_, SyncSettings>(
        "SELECT id, auto_sync_enabled, sync_interval_value, sync_interval_unit, sync_on_startup,
         background_download, max_concurrent_downloads, rate_limit_delay_ms,
         pause_on_metered, pause_on_low_battery FROM sync_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None)
    .unwrap_or_else(crate::models::SyncSettings::default);

    // 4. Advanced settings
    #[derive(sqlx::FromRow)]
    struct AdvRow {
        max_retries: Option<i32>,
        retry_delay_seconds: Option<i32>,
    }
    let adv: Option<AdvRow> = sqlx::query_as(
        "SELECT max_retries, retry_delay_seconds FROM advanced_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let adv_defaults = crate::models::AdvancedSettings::default();
    let max_retries = adv
        .as_ref()
        .and_then(|a| a.max_retries)
        .unwrap_or(adv_defaults.max_retries as i32)
        .max(0) as u32;
    let retry_delay_seconds = adv
        .as_ref()
        .and_then(|a| a.retry_delay_seconds)
        .unwrap_or(adv_defaults.retry_delay_seconds as i32)
        .max(0) as u32;

    // 5. Quality preferences
    let service_qualities = perform_get_quality_preferences(db)
        .await
        .unwrap_or_default();

    // 6. Service preferences (priority order)
    let service_prefs: Vec<ServicePreference> = sqlx::query_as(
        "SELECT id, service_name, priority, auto_import_enabled FROM service_preferences ORDER BY priority ASC"
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();

    let service_priority_order: Vec<String> =
        service_prefs.into_iter().map(|p| p.service_name).collect();

    // 7. Preferred download service: first downloadable service according to priority order
    let preferred_download_service: Option<String> = sqlx::query_scalar(
        r#"SELECT sp.service_name
           FROM service_preferences sp
           JOIN services s ON s.name = sp.service_name
           WHERE s.supports_download = 1
           ORDER BY sp.priority ASC
           LIMIT 1"#,
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    // 8. Global quality & format derived from top downloadable service or default
    let (max_quality, preferred_format) = if let Some(ref pref_svc) = preferred_download_service {
        service_qualities
            .iter()
            .find(|q| q.service_name.eq_ignore_ascii_case(pref_svc))
            .map(|q| (q.max_quality.clone(), q.preferred_format.clone()))
            .unwrap_or_else(|| ("hires".to_string(), "flac".to_string()))
    } else {
        ("hires".to_string(), "flac".to_string())
    };

    // 9. Sidecar flags & KV settings
    let kv_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key LIKE 'dl_%'")
            .fetch_all(db)
            .await
            .unwrap_or_default();

    let kv_map: std::collections::HashMap<String, String> = kv_rows.into_iter().collect();

    // #197: `dl_auto_download_favorites` ya no se lee en el DTO efectivo: el
    // disparador de auto-descarga de favoritos no existe (PLAN A-04) y la
    // superficie deja de exponerlo hasta que la feature lo conecte.
    let generate_lyrics_lrc = kv_map
        .get("dl_generate_lyrics_lrc")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_cover_art = kv_map
        .get("dl_generate_cover_art")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_animated_cover = kv_map
        .get("dl_generate_animated_cover")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let embed_animated_cover = kv_map
        .get("dl_embed_animated_cover")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);
    let generate_booklet = kv_map
        .get("dl_generate_booklet")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);
    let generate_artist_sidecars = kv_map
        .get("dl_generate_artist_sidecars")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(true);

    // SB01 (#199): el valor efectivo sale de sync_settings (`sync`, leído
    // arriba de la superficie canónica), no del estado vivo del worker.
    let max_concurrent_downloads = sync.max_concurrent_downloads.max(1) as u32;

    let fallback_action = folder.fallback_action.clone();
    let allow_downgrade = fallback_action != "skip";
    let strict_quality = fallback_action == "skip";

    Ok(EffectiveDownloadPreferences {
        download_path: effective_paths.library_root,
        staging_path: effective_paths.staging_root,
        path_status: effective_paths.path_status,
        free_space_bytes: effective_paths.free_space_bytes,
        max_quality,
        preferred_format,
        fallback_action,
        allow_downgrade,
        strict_quality,
        preferred_download_service,
        service_priority_order,
        service_qualities,
        max_concurrent_downloads,
        rate_limit_delay_ms: sync.rate_limit_delay_ms.max(0) as u32,
        max_retries,
        retry_delay_seconds,
        generate_lyrics_lrc,
        generate_cover_art,
        generate_animated_cover,
        embed_animated_cover,
        generate_booklet,
        generate_artist_sidecars,
        auto_sync_enabled: sync.auto_sync_enabled,
        sync_interval_value: sync.sync_interval_value.max(1) as u32,
        sync_interval_unit: sync.sync_interval_unit,
        sync_on_startup: sync.sync_on_startup,
        background_download: sync.background_download,
        pause_on_metered: sync.pause_on_metered,
        pause_on_low_battery: sync.pause_on_low_battery,
        folder_template: folder.folder_template,
        file_template: folder.file_template,
        artist_separator: folder.artist_separator,
        replace_spaces_with: folder.replace_spaces_with,
        max_path_length: folder.max_path_length.max(64) as u32,
    })
}

/// Perform get effective download preferences
pub async fn perform_get_effective_download_preferences(
    state: &AppState,
) -> Result<EffectiveDownloadPreferences, String> {
    resolve_effective_download_preferences(&state.db).await
}

/// Perform save effective download preferences atomically
pub async fn perform_save_effective_download_preferences(
    state: &AppState,
    prefs: EffectiveDownloadPreferences,
) -> Result<EffectiveDownloadPreferences, String> {
    tracing::info!("save_effective_download_preferences called: {:?}", prefs);

    // 1. Strict validation of download path
    let trimmed_path = prefs.download_path.trim();
    if trimmed_path.is_empty() {
        return Err("Download directory path cannot be empty".to_string());
    }

    let validation = validate_directory_path(trimmed_path.to_string()).await?;
    if !validation.drive_mounted {
        return Err(format!(
            "Drive for path '{}' is not mounted or accessible",
            trimmed_path
        ));
    }
    if !validation.valid || !validation.is_writable {
        return Err(format!(
            "Directory path '{}' is invalid or not writable: {}",
            trimmed_path,
            validation
                .error_message
                .unwrap_or_else(|| "Permission denied".to_string())
        ));
    }

    let canonical_path = validation.canonical_path;

    // 2. Begin atomic SQLite transaction
    let mut tx = state
        .db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin transaction: {}", e))?;

    // 3. Update folder_settings
    let fallback_act = if prefs.fallback_action.is_empty() {
        if prefs.allow_downgrade {
            "try_next".to_string()
        } else {
            "skip".to_string()
        }
    } else {
        prefs.fallback_action.clone()
    };

    sqlx::query(
        r#"UPDATE folder_settings
           SET base_folder = ?, folder_template = ?, file_template = ?,
               artist_separator = ?, replace_spaces_with = ?, max_path_length = ?,
               fallback_action = ?, updated_at = datetime('now')
           WHERE id = 1"#,
    )
    .bind(&canonical_path)
    .bind(&prefs.folder_template)
    .bind(&prefs.file_template)
    .bind(&prefs.artist_separator)
    .bind(&prefs.replace_spaces_with)
    .bind(prefs.max_path_length as i64)
    .bind(&fallback_act)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update folder_settings: {}", e))?;

    // 4. Update sync_settings
    sqlx::query(
        r#"UPDATE sync_settings
           SET auto_sync_enabled = ?, sync_interval_value = ?, sync_interval_unit = ?,
               sync_on_startup = ?, background_download = ?, max_concurrent_downloads = ?,
               rate_limit_delay_ms = ?, pause_on_metered = ?, pause_on_low_battery = ?,
               updated_at = CURRENT_TIMESTAMP
           WHERE id = 1"#,
    )
    .bind(prefs.auto_sync_enabled)
    .bind(prefs.sync_interval_value as i32)
    .bind(&prefs.sync_interval_unit)
    .bind(prefs.sync_on_startup)
    .bind(prefs.background_download)
    .bind(prefs.max_concurrent_downloads as i32)
    .bind(prefs.rate_limit_delay_ms as i32)
    .bind(prefs.pause_on_metered)
    .bind(prefs.pause_on_low_battery)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update sync_settings: {}", e))?;

    // 5. Update advanced_settings. SB01: la copia del límite concurrente
    // desaparece; max_retries/retry_delay sí son superficie propia (la única)
    // de advanced_settings.
    sqlx::query(
        r#"UPDATE advanced_settings
           SET max_retries = ?, retry_delay_seconds = ?, updated_at = datetime('now')
           WHERE id = 1"#,
    )
    .bind(prefs.max_retries as i32)
    .bind(prefs.retry_delay_seconds as i32)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update advanced_settings: {}", e))?;

    // 6. Update service priority order if provided
    for (idx, svc_name) in prefs.service_priority_order.iter().enumerate() {
        sqlx::query(
            "UPDATE service_preferences SET priority = ?, updated_at = CURRENT_TIMESTAMP WHERE service_name = ?"
        )
        .bind((idx + 1) as i32)
        .bind(svc_name)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to update service preference priority '{}': {}", svc_name, e))?;
    }

    // 7. Update service qualities via UPSERT
    for q in &prefs.service_qualities {
        sqlx::query(
            r#"INSERT INTO quality_preferences (service_name, max_quality, preferred_format, fallback_quality, fallback_format, updated_at)
               VALUES (?, ?, ?, ?, ?, datetime('now'))
               ON CONFLICT(service_name) DO UPDATE SET
                   max_quality = excluded.max_quality,
                   preferred_format = excluded.preferred_format,
                   fallback_quality = excluded.fallback_quality,
                   fallback_format = excluded.fallback_format,
                   updated_at = excluded.updated_at"#
        )
        .bind(&q.service_name)
        .bind(&q.max_quality)
        .bind(&q.preferred_format)
        .bind(&q.fallback_quality)
        .bind(&q.fallback_format)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to save quality preference '{}': {}", q.service_name, e))?;
    }

    // 8. Update settings key-value table. SB01: sin espejo de ruta (vive en
    // folder_settings) ni copia del límite concurrente (vive en
    // sync_settings).
    let kv_pairs = vec![
        (
            "dl_retry_failed".to_string(),
            (prefs.max_retries > 0).to_string(),
        ),
        (
            "dl_generate_lyrics_lrc".to_string(),
            prefs.generate_lyrics_lrc.to_string(),
        ),
        (
            "dl_generate_cover_art".to_string(),
            prefs.generate_cover_art.to_string(),
        ),
        (
            "dl_generate_animated_cover".to_string(),
            prefs.generate_animated_cover.to_string(),
        ),
        (
            "dl_embed_animated_cover".to_string(),
            prefs.embed_animated_cover.to_string(),
        ),
        (
            "dl_generate_booklet".to_string(),
            prefs.generate_booklet.to_string(),
        ),
        (
            "dl_generate_artist_sidecars".to_string(),
            prefs.generate_artist_sidecars.to_string(),
        ),
        (
            "dl_allow_downgrade".to_string(),
            (fallback_act != "skip").to_string(),
        ),
    ];

    for (k, v) in kv_pairs {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at"
        )
        .bind(&k)
        .bind(&v)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to save setting '{}': {}", k, e))?;
    }

    // Commit transaction
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit preferences transaction: {}", e))?;
    crate::services::network_settings::reload(&state.db).await;

    // 9. Update runtime worker state
    let concurrency = (prefs.max_concurrent_downloads as usize).max(1);
    state.worker_state.set_max_concurrent(concurrency);
    state.storage_stats_cache.invalidate_all();

    resolve_effective_download_preferences(&state.db).await
}

/// Get canonical effective download preferences
#[tauri::command]
pub async fn get_effective_download_preferences(
    state: State<'_, AppState>,
) -> Result<EffectiveDownloadPreferences, String> {
    perform_get_effective_download_preferences(&state).await
}

/// Save canonical effective download preferences atomically
#[tauri::command]
pub async fn save_effective_download_preferences(
    state: State<'_, AppState>,
    preferences: EffectiveDownloadPreferences,
) -> Result<EffectiveDownloadPreferences, String> {
    perform_save_effective_download_preferences(&state, preferences).await
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[test]
    fn only_sources_with_a_probe_offer_the_connectivity_test() {
        let provider = |provider_id: &str| LyricsProviderSetting {
            id: 1,
            provider_id: provider_id.to_string(),
            provider_name: provider_id.to_string(),
            enabled: true,
            priority: 1,
            sync_level: "line".to_string(),
            test_supported: false,
        };
        let with_test: Vec<&str> = crate::download::lyrics::LYRICS_SOURCE_IDS
            .iter()
            .copied()
            .filter(|id| with_lyrics_provider_test_support(provider(id)).test_supported)
            .collect();
        assert_eq!(
            with_test,
            ["spotify_color", "musixmatch_richsync", "musixmatch_plain"],
            "solo las Fuentes con sonda en el motor ofrecen «Test»"
        );
        assert!(!with_lyrics_provider_test_support(provider("legacy_fixture")).test_supported);
    }

    #[tokio::test]
    async fn provider_rows_get_the_test_support_flag_from_the_database() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");
        sqlx::query(
            "CREATE TABLE lyrics_provider_settings (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider_id TEXT NOT NULL UNIQUE,
                provider_name TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                priority INTEGER NOT NULL DEFAULT 0,
                sync_level TEXT NOT NULL DEFAULT 'line'
            )",
        )
        .execute(&pool)
        .await
        .expect("Failed to create lyrics_provider_settings table");
        sqlx::query(
            "INSERT INTO lyrics_provider_settings
                (provider_id, provider_name, priority, sync_level)
             VALUES
                ('lrclib_synced', 'LRCLIB (synced)', 1, 'line'),
                ('spotify_color', 'Spotify Color Lyrics', 2, 'line')",
        )
        .execute(&pool)
        .await
        .expect("Failed to seed lyrics providers");

        let rows = sqlx::query_as::<_, LyricsProviderSetting>(
            "SELECT id, provider_id, provider_name, enabled, priority, sync_level
             FROM lyrics_provider_settings ORDER BY priority",
        )
        .fetch_all(&pool)
        .await
        .expect("provider query must tolerate the computed field");
        let rows: Vec<_> = rows
            .into_iter()
            .map(with_lyrics_provider_test_support)
            .collect();

        assert!(!rows[0].test_supported, "lrclib_synced no declara sonda");
        assert!(rows[1].test_supported, "spotify_color sí la declara");
    }

    /// Create an in-memory test database with schema
    async fn setup_test_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        // Create minimal schema for testing
        sqlx::query(
            r#"
            CREATE TABLE services (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                supports_download INTEGER DEFAULT 0,
                max_quality TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create services table");

        sqlx::query(
            r#"
            CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                display_name TEXT,
                email TEXT,
                is_active INTEGER DEFAULT 1,
                credentials_json TEXT,
                last_synced TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(service_id, email)
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create accounts table");

        // Create generic settings table for testing
        sqlx::query(
            r#"
            CREATE TABLE settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create settings table");

        // Seed services
        sqlx::query(
            r#"
            INSERT INTO services (name, supports_download, max_quality) VALUES
                ('spotify', 0, 'lossy'),
                ('qobuz', 1, 'hires'),
                ('tidal', 1, 'hires')
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to seed services");

        // Create service_preferences table for testing
        sqlx::query(
            r#"
            CREATE TABLE service_preferences (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_name TEXT NOT NULL UNIQUE,
                priority INTEGER NOT NULL DEFAULT 1,
                auto_import_enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create service_preferences table");

        // Seed service preferences
        sqlx::query(
            r#"
            INSERT INTO service_preferences (service_name, priority, auto_import_enabled) VALUES
                ('spotify', 1, 1),
                ('qobuz', 2, 1),
                ('tidal', 3, 1),
                ('deezer', 4, 0),
                ('soundcloud', 5, 0)
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to seed service_preferences");

        pool
    }

    // ==========================================
    // S203: global_max_quality ceiling
    // ==========================================

    #[test]
    fn test_s203_clamp_ordering() {
        // No ceiling (rank 3): request preserved as max intent labels.
        assert_eq!(clamp_quality_request(Some("hires"), 3), "HI_RES_LOSSLESS");
        assert_eq!(clamp_quality_request(Some("any"), 3), "HI_RES_LOSSLESS");
        assert_eq!(clamp_quality_request(None, 3), "HI_RES_LOSSLESS");
        // 'lossless' ceiling caps both the default and an explicit hires ask.
        assert_eq!(clamp_quality_request(None, 2), "LOSSLESS");
        assert_eq!(
            clamp_quality_request(Some("hires"), 2),
            "LOSSLESS",
            "24-bit ask must be clamped to 16-bit under a lossless ceiling"
        );
        assert_eq!(clamp_quality_request(Some("lossless"), 2), "LOSSLESS");
        // 'high' ceiling caps everything down to the 320 tier.
        assert_eq!(clamp_quality_request(Some("hires"), 1), "HIGH");
        assert_eq!(clamp_quality_request(Some("lossless"), 1), "HIGH");
        // A lower request is never upgraded by a higher ceiling.
        assert_eq!(clamp_quality_request(Some("high"), 3), "HIGH");
        assert_eq!(clamp_quality_request(Some("lossless"), 3), "LOSSLESS");
    }

    #[tokio::test]
    async fn test_s203_global_max_quality_kv_roundtrip_and_default() {
        let pool = setup_test_db().await;

        // Missing row → 'any' (current behaviour).
        let default_val = perform_get_global_max_quality(&pool).await.unwrap();
        assert_eq!(default_val, "any");

        // Write via the generic KV path used by the UI wrapper...
        perform_save_setting(
            &pool,
            GLOBAL_MAX_QUALITY_KEY.to_string(),
            "lossless".to_string(),
        )
        .await
        .unwrap();
        let stored = perform_get_global_max_quality(&pool).await.unwrap();
        assert_eq!(stored, "lossless");

        // Unknown stored value fails open to 'any' instead of bricking downloads.
        perform_save_setting(
            &pool,
            GLOBAL_MAX_QUALITY_KEY.to_string(),
            "bogus_tier".to_string(),
        )
        .await
        .unwrap();
        let degraded = perform_get_global_max_quality(&pool).await.unwrap();
        assert_eq!(degraded, "any");
    }
}

// ==============================================
// SPRINT S196: SPOTIFY API CREDENTIALS (UI-CONFIGURABLE)
// ==============================================
//
// Packaged builds never see a .env file, so end users configure their own
// Spotify developer credentials from the Accounts view. Persistence lives in
// the generic KV `settings` table under these keys:
//
//   spotify_client_id       → stored as plain text (it ships in every auth URL)
//   spotify_client_secret   → stored ENCRYPTED via crate::crypto (AES-256-GCM,
//                             key in OS Keychain), same mechanism as account tokens
//   spotify_redirect_uri    → optional override; blank falls back to
//                             services::spotify::SPOTIFY_DEFAULT_REDIRECT_URI
//
// Resolution priority everywhere: DB settings > environment variables (dev).
// See services::spotify::{SpotifyApiCredentials, SpotifyConfig::from_env}.

/// Mask sentinel returned by get_kv_settings instead of the secret itself.
/// A save whose value starts with this prefix is treated as "unchanged" so a
/// form round-trip can never wipe the stored credential.
pub const SPOTIFY_SECRET_MASK_PREFIX: &str = "****";

const SPOTIFY_KEY_CLIENT_ID: &str = "spotify_client_id";
const SPOTIFY_KEY_CLIENT_SECRET: &str = "spotify_client_secret";
const SPOTIFY_KEY_REDIRECT_URI: &str = "spotify_redirect_uri";

fn is_spotify_secret_masked(value: &str) -> bool {
    value.trim().starts_with(SPOTIFY_SECRET_MASK_PREFIX)
}

/// Build the user-facing mask (`****last4`) from the STORED (encrypted) value.
/// Returns an empty string when the secret cannot be decrypted — at that point
/// it is unusable at runtime too, so "not configured" is the honest status.
fn mask_stored_spotify_secret(stored: &str) -> String {
    let stored = stored.trim();
    if stored.is_empty() {
        return String::new();
    }
    if is_spotify_secret_masked(stored) {
        // Already a mask (defensive): pass through untouched.
        return stored.to_string();
    }
    match crate::crypto::decrypt(stored) {
        Ok(plaintext) => {
            let last4: String = plaintext
                .trim()
                .chars()
                .rev()
                .take(4)
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect();
            format!("{}{}", SPOTIFY_SECRET_MASK_PREFIX, last4)
        }
        Err(e) => {
            // Log once per distinct ciphertext: this runs on every settings
            // read (the UI polls them while views mount), and an undecryptable
            // secret is a persistent condition, not a per-read event.
            static LAST_WARNED: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
                std::sync::OnceLock::new();
            let slot = LAST_WARNED.get_or_init(|| std::sync::Mutex::new(None));
            let already_warned = {
                let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
                if *guard == Some(stored.to_string()) {
                    true
                } else {
                    *guard = Some(stored.to_string());
                    false
                }
            };
            if !already_warned {
                tracing::warn!(
                    "Stored Spotify client secret could not be decrypted: {} \
                     (further occurrences of this same secret will not be logged)",
                    e
                );
            }
            let trimmed = stored.trim();
            if trimmed.len() >= 4 {
                let last4: String = trimmed
                    .chars()
                    .rev()
                    .take(4)
                    .collect::<Vec<char>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("{}{}", SPOTIFY_SECRET_MASK_PREFIX, last4)
            } else {
                "********".to_string()
            }
        }
    }
}

/// Determine if a settings key is sensitive and its value must be masked (TASK-100 / SEC-016).
pub fn is_sensitive_setting_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    lower.contains("secret")
        || lower.contains("token")
        || lower.contains("api_key")
        || lower.contains("key")
        || lower.contains("password")
}

/// Mask sensitive setting values to prevent credential leakage via IPC/frontend.
pub fn mask_sensitive_setting_value(key: &str, value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if key == SPOTIFY_KEY_CLIENT_SECRET {
        return mask_stored_spotify_secret(trimmed);
    }
    if matches!(
        key,
        crate::services::scrobbler::SETTING_LASTFM_API_SECRET
            | crate::services::scrobbler::SETTING_LASTFM_SESSION_KEY
            | crate::services::scrobbler::SETTING_LISTENBRAINZ_USER_TOKEN
    ) {
        return mask_encrypted_scrobble_secret(trimmed);
    }
    if trimmed.starts_with(SPOTIFY_SECRET_MASK_PREFIX)
        || trimmed.starts_with("••••")
        || trimmed == "********"
    {
        return trimmed.to_string();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 6 {
        "********".to_string()
    } else {
        let prefix: String = chars[..2].iter().collect();
        let suffix: String = chars[chars.len() - 2..].iter().collect();
        format!("{}****{}", prefix, suffix)
    }
}

/// Insert/update/clear one spotify_* setting.
///
/// - Empty value      → DELETE the row (explicitly un-set the credential).
/// - Masked value     → no-op (protects the stored secret from form round-trips).
/// - Non-empty secret → encrypted BEFORE hitting the table; never stored raw.
async fn perform_save_spotify_setting<'e, E>(
    executor: E,
    key: &str,
    trimmed_value: &str,
) -> Result<(), String>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    if trimmed_value.is_empty() {
        sqlx::query("DELETE FROM settings WHERE key = ?")
            .bind(key)
            .execute(executor)
            .await
            .map_err(|e| format!("Failed to clear setting '{}': {}", key, e))?;
        return Ok(());
    }

    if is_spotify_secret_masked(trimmed_value) {
        tracing::debug!(
            "save ignored for '{}': value is the masked placeholder",
            key
        );
        return Ok(());
    }

    let value_to_store: String = if key == SPOTIFY_KEY_CLIENT_SECRET {
        crate::crypto::encrypt(trimmed_value).map_err(|e| {
            format!("No se pudo cifrar el Client Secret: {}. Reintenta; el secret nunca se guarda en texto plano.", e)
        })?
    } else {
        trimmed_value.to_string()
    };

    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))",
    )
    .bind(key)
    .bind(&value_to_store)
    .execute(executor)
    .await
    .map_err(|e| format!("Failed to save setting '{}': {}", key, e))?;

    Ok(())
}

/// Read the persisted Spotify API credentials (decrypting the secret),
/// publish them to the process-wide cache consumed by
/// `services::spotify::SpotifyConfig::from_env`, and return them.
///
/// Returns Ok(None) when the trio is incomplete or unreadable — in that case
/// resolution falls back to environment variables (dev compatibility).
pub async fn perform_load_spotify_api_credentials(
    db: &crate::DbPool,
) -> Result<Option<crate::services::spotify::SpotifyApiCredentials>, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key IN (?, ?, ?)")
            .bind(SPOTIFY_KEY_CLIENT_ID)
            .bind(SPOTIFY_KEY_CLIENT_SECRET)
            .bind(SPOTIFY_KEY_REDIRECT_URI)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Database error fetching Spotify API credentials: {}", e))?;

    let mut map: std::collections::HashMap<String, String> = rows.into_iter().collect();
    let client_id = map.remove(SPOTIFY_KEY_CLIENT_ID).unwrap_or_default();
    let stored_secret = map.remove(SPOTIFY_KEY_CLIENT_SECRET).unwrap_or_default();
    let redirect_uri = map.remove(SPOTIFY_KEY_REDIRECT_URI).unwrap_or_default();

    let client_id = client_id.trim();
    let stored_secret = stored_secret.trim();

    if client_id.is_empty() || stored_secret.is_empty() || is_spotify_secret_masked(stored_secret) {
        crate::services::spotify::set_cached_spotify_credentials(None);
        return Ok(None);
    }

    let client_secret = match crate::crypto::decrypt(stored_secret) {
        Ok(secret) => secret,
        Err(e) => {
            tracing::warn!(
                "Spotify API credentials present but the secret failed to decrypt ({}); treating as not configured",
                e
            );
            crate::services::spotify::set_cached_spotify_credentials(None);
            return Ok(None);
        }
    };
    if client_secret.trim().is_empty() {
        crate::services::spotify::set_cached_spotify_credentials(None);
        return Ok(None);
    }

    let redirect = redirect_uri.trim();
    let creds = crate::services::spotify::SpotifyApiCredentials {
        client_id: client_id.to_string(),
        client_secret,
        redirect_uri: if redirect.is_empty() {
            None
        } else {
            Some(redirect.to_string())
        },
    };
    crate::services::spotify::set_cached_spotify_credentials(Some(creds.clone()));
    Ok(Some(creds))
}

/// Best-effort cache rehydration after any save touching spotify_* keys.
/// Never fails the caller: a refresh error just means the next explicit load retries.
pub async fn refresh_spotify_credentials_cache(db: &crate::DbPool) {
    if let Err(e) = perform_load_spotify_api_credentials(db).await {
        tracing::warn!("Could not refresh Spotify API credentials cache: {}", e);
    }
}

/// Canonical resolver for backend consumers with a DB handle:
/// BD-settings > env vars, built through the single SpotifyConfig factory.
pub async fn resolve_spotify_config(
    db: &crate::DbPool,
) -> Result<crate::services::SpotifyConfig, String> {
    match perform_load_spotify_api_credentials(db).await? {
        Some(creds) => Ok(crate::services::SpotifyConfig::from_parts(
            creds.client_id,
            creds.client_secret,
            creds.redirect_uri,
        )),
        None => crate::services::SpotifyConfig::from_env(),
    }
}

#[cfg(test)]
mod spotify_api_credentials_tests {
    use super::*;

    async fn memory_pool() -> sqlx::SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    fn init_test_crypto() {
        // Absorb "already initialized" — another test may have won the race.
        let _ = crate::crypto::init_crypto(crate::crypto::generate_random_key());
    }

    #[tokio::test]
    async fn secret_is_encrypted_at_rest_and_load_returns_plaintext() {
        init_test_crypto();
        let pool = memory_pool().await;

        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_ID, "my_client_id")
            .await
            .unwrap();
        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_SECRET, "super_secret_value_42")
            .await
            .unwrap();

        let stored: String =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'spotify_client_secret'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_ne!(
            stored.trim(),
            "super_secret_value_42",
            "secret must never be stored raw"
        );

        let creds = perform_load_spotify_api_credentials(&pool).await.unwrap();
        let creds = creds.expect("complete trio must resolve");
        assert_eq!(creds.client_id, "my_client_id");
        assert_eq!(creds.client_secret, "super_secret_value_42");
        assert_eq!(creds.redirect_uri, None);

        // Loader hydrates the process-wide cache for from_env() consumers.
        assert_eq!(
            crate::services::spotify::cached_spotify_credentials().map(|c| c.client_secret),
            Some("super_secret_value_42".to_string())
        );
        // Leave global state clean for other tests.
        crate::services::spotify::set_cached_spotify_credentials(None);
    }

    #[tokio::test]
    async fn empty_value_clears_the_credential() {
        init_test_crypto();
        let pool = memory_pool().await;

        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_ID, "id")
            .await
            .unwrap();
        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_SECRET, "sec")
            .await
            .unwrap();
        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_ID, "")
            .await
            .unwrap();

        let creds = perform_load_spotify_api_credentials(&pool).await.unwrap();
        assert!(creds.is_none(), "missing client id ⇒ not configured");
        assert!(crate::services::spotify::cached_spotify_credentials().is_none());
    }

    #[tokio::test]
    async fn masked_round_trip_never_overwrites_the_stored_secret() {
        init_test_crypto();
        let pool = memory_pool().await;

        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_SECRET, "original_secret")
            .await
            .unwrap();
        let before: String =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'spotify_client_secret'")
                .fetch_one(&pool)
                .await
                .unwrap();

        // UI sends the mask back untouched → save must be a no-op.
        perform_save_spotify_setting(&pool, SPOTIFY_KEY_CLIENT_SECRET, "****ret_")
            .await
            .unwrap();

        let after: String =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'spotify_client_secret'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            before, after,
            "masked save must not touch the stored ciphertext"
        );
    }
}
