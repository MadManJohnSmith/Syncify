use super::{detect_schema_version, is_sensitive_setting_key};
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;
// Backup & Restore Commands - submodule of crate::commands
// Manages JSON/SQLite library backup export and atomic restore across machines

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupTrackDto {
    pub isrc: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub duration_ms: Option<i64>,
    pub explicit: Option<i32>,
    pub favorite_at: Option<String>,
    pub service: Option<String>,
    pub service_track_id: Option<String>,
    pub downloaded_format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupAlbumDto {
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub release_date: Option<String>,
    pub favorite_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupArtistDto {
    pub name: String,
    pub favorite_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPlaylistDto {
    pub name: String,
    pub description: Option<String>,
    pub track_isrcs: Vec<String>,
    /// Optional per-track `playlist_tracks.added_at` timestamps aligned 1:1 with
    /// `track_isrcs`. Absent in legacy manifests (restores as `NULL`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub track_added_at: Vec<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryBackupManifest {
    pub version: String,
    pub schema_version: i64,
    pub exported_at: String,
    pub app_version: String,
    pub checksum_sha256: Option<String>,
    pub tracks: Vec<BackupTrackDto>,
    pub albums: Vec<BackupAlbumDto>,
    pub artists: Vec<BackupArtistDto>,
    pub playlists: Vec<BackupPlaylistDto>,
    // Manifest v2 (ADR-0020): ajustes completos y metadatos de cuenta, sin
    // ningún secreto. Opcionales para que un manifest v1 siga deserializando.
    #[serde(default)]
    pub settings: Option<BackupSettingsDto>,
    #[serde(default)]
    pub accounts: Option<Vec<BackupAccountDto>>,
}

/// Ajustes exportables del manifest v2: todas las superficies tipadas y la KV
/// de ajustes de usuario. La KV excluye explícitamente las claves sensibles
/// (tokens, claves de API, credenciales); ninguna tabla tipada de este
/// catálogo tiene columna de credenciales.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BackupSettingsDto {
    #[serde(default)]
    pub kv: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub service_preferences: Vec<serde_json::Value>,
    #[serde(default)]
    pub sync_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub service_sync_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub quality_preferences: Vec<serde_json::Value>,
    #[serde(default)]
    pub folder_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub duplicate_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub audio_processing_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub lyrics_provider_settings: Vec<serde_json::Value>,
    #[serde(default)]
    pub lyrics_config: Vec<serde_json::Value>,
    #[serde(default)]
    pub metadata_preferences: Vec<serde_json::Value>,
    #[serde(default)]
    pub advanced_settings: Vec<serde_json::Value>,
}

/// Metadatos de cuenta del manifest v2: solo identidad, nunca credenciales.
/// `credentials_json` y cualquier token se quedan en la BD; al restaurar en
/// otra máquina la cuenta pide login (ADR-0020 decisión 1, cláusula 10 de
/// ADR-0007).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupAccountDto {
    pub service: String,
    pub external_user_id: Option<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportLibraryResult {
    pub file_path: String,
    pub tracks_count: usize,
    pub albums_count: usize,
    pub artists_count: usize,
    pub playlists_count: usize,
    pub file_size_bytes: u64,
    pub checksum: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportLibraryResult {
    pub tracks_imported: i64,
    pub albums_imported: i64,
    pub artists_imported: i64,
    pub playlists_imported: i64,
    pub favorites_restored: i64,
    /// Filas de ajustes restauradas del manifest v2 (superficies tipadas +
    /// entradas de la KV). 0 en manifests v1.
    pub settings_rows_restored: i64,
    /// Cuentas aplicadas desde el manifest v2, siempre sin sesión.
    pub accounts_restored: i64,
    /// Servicios de las cuentas recién insertadas sin credenciales: piden
    /// login al terminar la restauración (ADR-0020 decisión 1).
    pub accounts_awaiting_reauth: Vec<String>,
    pub message: String,
}

/// Calculate SHA-256 hex string of bytes
pub fn compute_sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

/// Allowed extension for backup library export manifest.
pub const ALLOWED_BACKUP_EXTENSIONS: &[&str] = &["json"];

/// Returns the set of allowed base directories for library backup export.
/// Strictly confined to the user's Downloads, Documents, and app data directory.
pub fn get_allowed_backup_export_directories() -> Vec<std::path::PathBuf> {
    super::path_confinement::collect_allowed_directories(
        super::path_confinement::AllowedDirectoryScope::default(),
    )
}

fn disallowed_backup_extension_error(ext: &str) -> String {
    format!(
        "Access denied: '.{}' files aren't allowed. The backup must be a .json file",
        ext
    )
}

/// Validates that a backup export destination path conforms to sandbox confinement,
/// path traversal restrictions, and JSON extension enforcement.
pub fn validate_safe_backup_export_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let policy = super::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_BACKUP_EXTENSIONS,
        missing_extension_error: "Access denied: the file must have a .json extension",
        disallowed_extension_error: disallowed_backup_extension_error,
        check_protected_system_paths: true,
    };
    super::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

/// Maximum accepted import manifest size. This bounds renderer-triggered memory use.
pub const MAX_BACKUP_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

pub fn validate_safe_backup_import_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    use super::path_confinement::{
        validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
        ReadPathPolicy, SymlinkMode,
    };

    let policy = ReadPathPolicy {
        allowed_extensions: AllowedExtensionRule::Extensions(ALLOWED_BACKUP_EXTENSIONS),
        max_file_size_bytes: Some(MAX_BACKUP_IMPORT_BYTES),
        symlink_mode: SymlinkMode::Reject,
        reject_empty: false,
        reject_unc_prefix: false,
        reject_hidden_files: false,
        check_protected_system_paths: false,
        check_lexical_containment: false,
        include_raw_bases: false,
    };

    validate_safe_read_path_with_policy(target_path, allowed_bases, &policy).map_err(
        |err| match err {
            PathConfinementError::EmptyPath
            | PathConfinementError::DisallowedWindowsPrefix
            | PathConfinementError::NotAbsolute
            | PathConfinementError::PathTraversal => {
                "Access denied: backup import path must be absolute and cannot contain traversal"
                    .to_string()
            }
            PathConfinementError::MissingExtension { .. }
            | PathConfinementError::DisallowedExtension { .. } => {
                "Access denied: backup import must be a .json file".to_string()
            }
            PathConfinementError::CanonicalizeFailed { source, .. } => {
                format!("Failed to resolve backup import path: {}", source)
            }
            PathConfinementError::SymlinkMetadataFailed { source, .. }
            | PathConfinementError::TargetMetadataFailed { source, .. } => {
                format!("Failed to inspect backup import file: {}", source)
            }
            PathConfinementError::NotFound { path } => {
                format!("Failed to resolve backup import path: {}", path.display())
            }
            PathConfinementError::NotRegularFile { .. } => {
                "Access denied: backup import must be a regular, non-symlink file".to_string()
            }
            PathConfinementError::NoAllowedBases { .. }
            | PathConfinementError::OutsideAllowedBases { .. }
            | PathConfinementError::ProtectedSystemPath { .. }
            | PathConfinementError::InvalidFileName { .. }
            | PathConfinementError::HiddenFile { .. } => {
                "Access denied: backup import is outside allowed user directories".to_string()
            }
            PathConfinementError::FileTooLarge { max_bytes, .. } => {
                format!("Backup import exceeds the {} byte size limit", max_bytes)
            }
        },
    )
}

// ---------------------------------------------------------------------------
// Manifest v2: ajustes y metadatos de cuenta (ADR-0020)
// ---------------------------------------------------------------------------

/// Convierte una fila SQLite en un objeto JSON tipando cada celda en orden de
/// intento: entero, real, texto, blob. Los blobs (que no deben existir en
/// superficies de ajustes) viajan como texto base64 en vez de fallar el export.
fn sqlite_row_to_json(row: &sqlx::sqlite::SqliteRow) -> serde_json::Value {
    use base64::Engine as _;
    use sqlx::{Column, Row};

    let mut map = serde_json::Map::new();
    for (idx, col) in row.columns().iter().enumerate() {
        let value: serde_json::Value = if let Ok(v) = row.try_get::<Option<i64>, _>(idx) {
            v.map(serde_json::Value::from)
                .unwrap_or(serde_json::Value::Null)
        } else if let Ok(v) = row.try_get::<Option<f64>, _>(idx) {
            v.map(serde_json::Value::from)
                .unwrap_or(serde_json::Value::Null)
        } else if let Ok(v) = row.try_get::<Option<String>, _>(idx) {
            v.map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null)
        } else if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(idx) {
            v.map(|b| {
                serde_json::Value::String(base64::engine::general_purpose::STANDARD.encode(b))
            })
            .unwrap_or(serde_json::Value::Null)
        } else {
            serde_json::Value::Null
        };
        map.insert(col.name().to_string(), value);
    }
    serde_json::Value::Object(map)
}

async fn export_settings_table_rows(
    db: &crate::DbPool,
    table: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let sql = format!("SELECT * FROM {} ORDER BY id ASC", table);
    let rows = sqlx::query(&sql)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to export settings surface '{}': {}", table, e))?;
    Ok(rows.iter().map(sqlite_row_to_json).collect())
}

/// Exporta la KV de ajustes: solo las claves que son ajustes de usuario
/// ([`crate::settings_defaults::is_user_settings_kv_key`], el mismo universo
/// que borra el reset: claves enumeradas y prefijos con instancia por entidad)
/// y, dentro de él, ninguna clave sensible: tokens, claves de API ni
/// credenciales de ningún tipo se quedan fuera del manifest (contrato
/// testeable). El override del perfil de sync viaja con su id de cuenta; si al
/// restaurar no encuentra esa cuenta, `drop_orphan_sync_profiles` lo retira.
async fn export_settings_kv(
    db: &crate::DbPool,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings ORDER BY key ASC")
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to export settings KV: {}", e))?;

    Ok(rows
        .into_iter()
        .filter(|(key, _)| {
            crate::settings_defaults::is_user_settings_kv_key(key) && !is_sensitive_setting_key(key)
        })
        .collect())
}

async fn export_settings_manifest(db: &crate::DbPool) -> Result<BackupSettingsDto, String> {
    Ok(BackupSettingsDto {
        kv: export_settings_kv(db).await?,
        service_preferences: export_settings_table_rows(db, "service_preferences").await?,
        sync_settings: export_settings_table_rows(db, "sync_settings").await?,
        service_sync_settings: export_settings_table_rows(db, "service_sync_settings").await?,
        quality_preferences: export_settings_table_rows(db, "quality_preferences").await?,
        folder_settings: export_settings_table_rows(db, "folder_settings").await?,
        duplicate_settings: export_settings_table_rows(db, "duplicate_settings").await?,
        audio_processing_settings: export_settings_table_rows(db, "audio_processing_settings")
            .await?,
        lyrics_provider_settings: export_settings_table_rows(db, "lyrics_provider_settings")
            .await?,
        lyrics_config: export_settings_table_rows(db, "lyrics_config").await?,
        metadata_preferences: export_settings_table_rows(db, "metadata_preferences").await?,
        advanced_settings: export_settings_table_rows(db, "advanced_settings").await?,
    })
}

/// Metadatos de cuenta: servicio, identidad externa y nombre. La consulta no
/// toca `credentials_json` ni ninguna columna de autenticación.
async fn export_account_metadata(db: &crate::DbPool) -> Result<Vec<BackupAccountDto>, String> {
    let rows: Vec<(String, Option<String>, Option<String>, Option<String>, i64)> = sqlx::query_as(
        r#"
            SELECT s.name, a.external_user_id, a.display_name, a.email, a.is_active
            FROM accounts a
            JOIN services s ON s.id = a.service_id
            ORDER BY s.name ASC, a.id ASC
            "#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to export account metadata: {}", e))?;

    Ok(rows
        .into_iter()
        .map(
            |(service, external_user_id, display_name, email, is_active)| BackupAccountDto {
                service,
                external_user_id,
                display_name,
                email,
                is_active: is_active != 0,
            },
        )
        .collect())
}

/// Export the full library into a portable, versioned backup manifest JSON file
#[tauri::command]
pub async fn export_library(
    state: State<'_, AppState>,
    output_path: Option<String>,
) -> Result<ExportLibraryResult, String> {
    let allowed_bases = get_allowed_backup_export_directories();
    export_library_with_bases(state, output_path, &allowed_bases).await
}

/// Export implementation with explicit sandbox bases for hermetic tests.
pub async fn export_library_with_bases(
    state: State<'_, AppState>,
    output_path: Option<String>,
    allowed_bases: &[std::path::PathBuf],
) -> Result<ExportLibraryResult, String> {
    // 1. Query all artists
    let artists_rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT name, favorite_at FROM artists ORDER BY name ASC")
            .fetch_all(&state.db)
            .await
            .map_err(|e| format!("Failed to export artists: {}", e))?;

    let backup_artists: Vec<BackupArtistDto> = artists_rows
        .into_iter()
        .map(|(name, favorite_at)| BackupArtistDto { name, favorite_at })
        .collect();

    // 2. Query all albums
    let albums_rows: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        r#"
        SELECT a.title, art.name, a.upc, a.release_date, a.favorite_at
        FROM albums a
        LEFT JOIN album_artists aa ON aa.album_id = a.id
        LEFT JOIN artists art ON art.id = aa.artist_id
        ORDER BY a.title ASC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to export albums: {}", e))?;

    let backup_albums: Vec<BackupAlbumDto> = albums_rows
        .into_iter()
        .map(
            |(title, artist, upc, release_date, favorite_at)| BackupAlbumDto {
                title,
                artist: artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                upc,
                release_date,
                favorite_at,
            },
        )
        .collect();

    // 3. Query all tracks with sources & downloads
    let tracks_rows: Vec<(
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        Option<i32>,
        Option<i32>,
        Option<i64>,
        Option<i32>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        r#"
        SELECT
            t.isrc,
            t.title,
            COALESCE(art.name, 'Unknown Artist') as artist,
            a.title as album,
            t.track_number,
            t.disc_number,
            t.duration_ms,
            t.explicit,
            t.favorite_at,
            s.name as service,
            ts.service_track_id,
            d.file_format as downloaded_format
        FROM tracks t
        LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
        LEFT JOIN artists art ON art.id = ta.artist_id
        LEFT JOIN albums a ON a.id = t.album_id
        LEFT JOIN track_sources ts ON ts.track_id = t.id
        LEFT JOIN services s ON s.id = ts.service_id
        LEFT JOIN downloads d ON d.track_id = t.id
        ORDER BY t.title ASC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to export tracks: {}", e))?;

    let backup_tracks: Vec<BackupTrackDto> = tracks_rows
        .into_iter()
        .map(
            |(
                isrc,
                title,
                artist,
                album,
                track_number,
                disc_number,
                duration_ms,
                explicit,
                favorite_at,
                service,
                service_track_id,
                downloaded_format,
            )| {
                BackupTrackDto {
                    isrc,
                    title,
                    artist: artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                    album,
                    track_number,
                    disc_number,
                    duration_ms,
                    explicit,
                    favorite_at,
                    service,
                    service_track_id,
                    downloaded_format,
                }
            },
        )
        .collect();

    // 4. Query playlists (2 queries total regardless of playlist count)
    let playlists_rows: Vec<(i64, String, Option<String>)> =
        sqlx::query_as("SELECT id, name, description FROM playlists ORDER BY name ASC")
            .fetch_all(&state.db)
            .await
            .map_err(|e| format!("Failed to export playlists: {}", e))?;

    let playlist_track_rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT pt.playlist_id, t.isrc, pt.added_at
        FROM playlist_tracks pt
        JOIN tracks t ON t.id = pt.track_id
        WHERE t.isrc IS NOT NULL
        ORDER BY pt.playlist_id ASC, pt.position ASC, pt.id ASC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to export playlist tracks: {}", e))?;

    let mut tracks_by_playlist: std::collections::HashMap<i64, Vec<(String, Option<String>)>> =
        std::collections::HashMap::with_capacity(playlists_rows.len());
    for (pid, isrc, added_at) in playlist_track_rows {
        tracks_by_playlist
            .entry(pid)
            .or_default()
            .push((isrc, added_at));
    }

    let backup_playlists: Vec<BackupPlaylistDto> = playlists_rows
        .into_iter()
        .map(|(pid, name, description)| {
            let entries = tracks_by_playlist.remove(&pid).unwrap_or_default();
            let mut track_isrcs = Vec::with_capacity(entries.len());
            let mut raw_added_at = Vec::with_capacity(entries.len());
            for (isrc, added_at) in entries {
                track_isrcs.push(isrc);
                raw_added_at.push(added_at);
            }
            let track_added_at = if raw_added_at.iter().any(Option::is_some) {
                raw_added_at
            } else {
                Vec::new()
            };
            BackupPlaylistDto {
                name,
                description,
                track_isrcs,
                track_added_at,
            }
        })
        .collect();

    let tracks_count = backup_tracks.len();
    let albums_count = backup_albums.len();
    let artists_count = backup_artists.len();
    let playlists_count = backup_playlists.len();

    // Manifest v2 (ADR-0020): la biblioteca viaja como en v1, más todas las
    // superficies de ajustes y los metadatos de cuenta sin secretos. La
    // versión de esquema se deriva del estado real de esta BD.
    let schema_version = detect_schema_version(&state.db)
        .await
        .map_err(|e| format!("Failed to derive manifest schema version: {}", e))?;
    let settings = export_settings_manifest(&state.db).await?;
    let accounts = export_account_metadata(&state.db).await?;

    let mut manifest = LibraryBackupManifest {
        version: "2.0.0".to_string(),
        schema_version,
        exported_at: chrono::Utc::now().to_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        checksum_sha256: None,
        tracks: backup_tracks,
        albums: backup_albums,
        artists: backup_artists,
        playlists: backup_playlists,
        settings: Some(settings),
        accounts: Some(accounts),
    };

    // Serialize to JSON without checksum to compute hash
    let raw_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Serialization error: {}", e))?;
    let checksum = compute_sha256_hex(raw_json.as_bytes());
    manifest.checksum_sha256 = Some(checksum.clone());

    // Serialize final with checksum
    let final_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Serialization error: {}", e))?;

    let raw_target = match output_path {
        Some(p) => {
            let trimmed = p.trim();
            if trimmed.is_empty() {
                return Err("Access denied: the destination path can't be empty".to_string());
            }
            std::path::PathBuf::from(trimmed)
        }
        None => {
            let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
            let filename = format!("Syncify_Backup_{}.json", timestamp);
            let default_dir = dirs::download_dir()
                .or_else(dirs::document_dir)
                .or_else(|| dirs::data_local_dir().map(|p| p.join("com.syncify.app")))
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            default_dir.join(filename)
        }
    };

    let dest_path = validate_safe_backup_export_path_with_bases(&raw_target, allowed_bases)?;

    std::fs::write(&dest_path, &final_json).map_err(|e| {
        format!(
            "Failed to write backup file to {}: {}",
            dest_path.display(),
            e
        )
    })?;

    let file_size_bytes = std::fs::metadata(&dest_path)
        .map(|m| m.len())
        .unwrap_or(final_json.len() as u64);

    Ok(ExportLibraryResult {
        file_path: dest_path.to_string_lossy().to_string(),
        tracks_count,
        albums_count,
        artists_count,
        playlists_count,
        file_size_bytes,
        checksum,
    })
}

// ---------------------------------------------------------------------------
// Import v2: ajustes por superficie y metadatos de cuenta sin sesiones
// (ADR-0020 decisión 1). El import de manifests v1 no entra en esta sección.
// ---------------------------------------------------------------------------

/// Major máximo de manifest aceptado por el import: 1.x (formato histórico)
/// y 2.x (ADR-0020). Un major mayor es una versión futura y se rechaza en
/// frío, antes de escribir nada.
const MAX_SUPPORTED_MANIFEST_MAJOR: u64 = 2;

/// Celda del manifest tipada para el bind dinámico. Los ajustes son
/// escalares: cualquier valor compuesto es un manifest inválido, no algo que
/// silenciar.
enum ManifestCell {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

fn manifest_cell(value: &serde_json::Value) -> Result<ManifestCell, String> {
    match value {
        serde_json::Value::Null => Ok(ManifestCell::Null),
        serde_json::Value::Bool(b) => Ok(ManifestCell::Int(i64::from(*b))),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(ManifestCell::Int(i))
            } else if let Some(f) = n.as_f64() {
                Ok(ManifestCell::Real(f))
            } else {
                Err("numeric value out of range".to_string())
            }
        }
        serde_json::Value::String(s) => Ok(ManifestCell::Text(s.clone())),
        other => {
            let kind = if other.is_object() { "object" } else { "array" };
            Err(format!(
                "composite value ({kind}) is not a valid settings cell"
            ))
        }
    }
}

fn manifest_major_version(version: &str) -> Result<u64, String> {
    let major = version.split('.').next().unwrap_or("").trim();
    major.parse::<u64>().map_err(|_| {
        format!(
            "Manifest de backup con versión no reconocida ('{version}'): se espera semver (mayor.menor.parche)"
        )
    })
}

/// Validación por superficie del payload v2 (ADR-0020), antes de abrir la
/// transacción: cada fila de cada superficie debe ser un objeto escalar.
/// Cualquier desviación aborta con diagnóstico claro sin haber escrito nada.
fn validate_settings_payload(settings: &BackupSettingsDto) -> Result<(), String> {
    let surfaces: [(&str, &Vec<serde_json::Value>); 11] = [
        ("service_preferences", &settings.service_preferences),
        ("sync_settings", &settings.sync_settings),
        ("service_sync_settings", &settings.service_sync_settings),
        ("quality_preferences", &settings.quality_preferences),
        ("folder_settings", &settings.folder_settings),
        ("duplicate_settings", &settings.duplicate_settings),
        (
            "audio_processing_settings",
            &settings.audio_processing_settings,
        ),
        (
            "lyrics_provider_settings",
            &settings.lyrics_provider_settings,
        ),
        ("lyrics_config", &settings.lyrics_config),
        ("metadata_preferences", &settings.metadata_preferences),
        ("advanced_settings", &settings.advanced_settings),
    ];

    for (surface, rows) in surfaces {
        for row in rows {
            let obj = row.as_object().ok_or_else(|| {
                format!(
                    "Invalid v2 manifest: settings surface '{surface}' must carry one JSON object per row"
                )
            })?;
            for (column, value) in obj {
                if value.is_object() || value.is_array() {
                    return Err(format!(
                        "Invalid v2 manifest: settings surface '{surface}' column '{column}' carries a composite value; only scalar cells are restorable"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Restaura una superficie de ajustes del manifest v2 con upsert por su clave
/// natural (el `id` autogenerado solo en singletons): los catálogos nunca
/// llevan el `id` del origen, la BD destino asigna el suyo. Solo se escriben
/// las columnas que la tabla destino realmente conoce — una columna que el
/// manifest traiga de más (futura o inyectada, p. ej. `credentials_json`) se
/// descarta, no se fabrica.
async fn restore_settings_surface(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: &'static str,
    conflict_keys: &[&str],
    carries_row_id: bool,
    rows: &[serde_json::Value],
) -> Result<i64, String> {
    if rows.is_empty() {
        return Ok(0);
    }

    // Columnas reales de la tabla destino. El nombre de tabla viene de las
    // llamadas de este módulo (whitelist), no del manifest.
    let target_columns: std::collections::HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT name FROM pragma_table_info(?)")
            .bind(table)
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| format!("Failed to inspect settings surface '{table}': {e}"))?
            .into_iter()
            .collect();

    for row in rows {
        let obj = row.as_object().ok_or_else(|| {
            format!("Invalid v2 manifest: settings surface '{table}' must carry one JSON object per row")
        })?;

        let mut columns: Vec<&str> = Vec::new();
        let mut cells: Vec<ManifestCell> = Vec::new();
        for (key, value) in obj {
            if key == "id" && !carries_row_id {
                continue;
            }
            if !target_columns.contains(key) {
                continue;
            }
            cells.push(manifest_cell(value).map_err(|e| {
                format!("Invalid v2 manifest: settings surface '{table}' column '{key}': {e}")
            })?);
            columns.push(key.as_str());
        }

        if columns.is_empty() {
            return Err(format!(
                "Invalid v2 manifest: settings surface '{table}' row carries no column known to this schema"
            ));
        }
        for key in conflict_keys {
            if !columns.contains(key) {
                return Err(format!(
                    "Invalid v2 manifest: settings surface '{table}' row is missing its identity column '{key}'"
                ));
            }
        }
        let update_columns: Vec<&str> = columns
            .iter()
            .copied()
            .filter(|c| c != &"id" && !conflict_keys.contains(c))
            .collect();
        if update_columns.is_empty() {
            return Err(format!(
                "Invalid v2 manifest: settings surface '{table}' row carries no restorable column beyond its identity"
            ));
        }

        let sql = format!(
            "INSERT INTO {table} ({}) VALUES ({}) ON CONFLICT ({}) DO UPDATE SET {}",
            columns.join(", "),
            vec!["?"; columns.len()].join(", "),
            conflict_keys.join(", "),
            update_columns
                .iter()
                .map(|c| format!("{c} = excluded.{c}"))
                .collect::<Vec<_>>()
                .join(", "),
        );

        let mut query = sqlx::query(&sql);
        for cell in &cells {
            query = match cell {
                ManifestCell::Null => query.bind(None::<i64>),
                ManifestCell::Int(v) => query.bind(*v),
                ManifestCell::Real(v) => query.bind(*v),
                ManifestCell::Text(v) => query.bind(v.clone()),
            };
        }
        query
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("Failed to restore settings surface '{table}': {e}"))?;
    }

    Ok(rows.len() as i64)
}

/// Restaura la KV de ajustes con la misma selección del export: solo claves de
/// usuario (enumeradas o bajo un prefijo con instancia por entidad) y ninguna
/// sensible. Un manifest que traiga una clave sensible o desconocida no la
/// escribe: la restauración no fabrica credenciales (contrato testeable de
/// ADR-0020).
async fn restore_settings_kv(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    kv: &std::collections::BTreeMap<String, String>,
) -> Result<i64, String> {
    let mut restored = 0i64;
    for (key, value) in kv {
        if !crate::settings_defaults::is_user_settings_kv_key(key) || is_sensitive_setting_key(key)
        {
            continue;
        }
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Failed to restore settings KV '{key}': {e}"))?;
        restored += 1;
    }
    Ok(restored)
}

async fn restore_settings_manifest(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    settings: &BackupSettingsDto,
) -> Result<i64, String> {
    let mut restored = 0i64;
    restored += restore_settings_surface(
        tx,
        "service_preferences",
        &["service_name"],
        false,
        &settings.service_preferences,
    )
    .await?;
    restored +=
        restore_settings_surface(tx, "sync_settings", &["id"], true, &settings.sync_settings)
            .await?;
    restored += restore_settings_surface(
        tx,
        "service_sync_settings",
        &["service_name"],
        false,
        &settings.service_sync_settings,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "quality_preferences",
        &["service_name"],
        false,
        &settings.quality_preferences,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "folder_settings",
        &["id"],
        true,
        &settings.folder_settings,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "duplicate_settings",
        &["id"],
        true,
        &settings.duplicate_settings,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "audio_processing_settings",
        &["id"],
        true,
        &settings.audio_processing_settings,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "lyrics_provider_settings",
        &["provider_id"],
        false,
        &settings.lyrics_provider_settings,
    )
    .await?;
    restored +=
        restore_settings_surface(tx, "lyrics_config", &["id"], true, &settings.lyrics_config)
            .await?;
    restored += restore_settings_surface(
        tx,
        "metadata_preferences",
        &["id"],
        true,
        &settings.metadata_preferences,
    )
    .await?;
    restored += restore_settings_surface(
        tx,
        "advanced_settings",
        &["id"],
        true,
        &settings.advanced_settings,
    )
    .await?;
    restored += restore_settings_kv(tx, &settings.kv).await?;
    Ok(restored)
}

/// Aplica los metadatos de cuenta del manifest v2 SIN crear sesiones: al
/// insertar, `credentials_json` queda NULL y la cuenta queda a la espera de
/// reautenticar; al actualizar una cuenta existente, `credentials_json` no se
/// toca jamás. Devuelve los servicios de las cuentas recién insertadas, que
/// piden login al terminar la restauración.
async fn restore_account_metadata(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    accounts: &[BackupAccountDto],
) -> Result<Vec<String>, String> {
    let mut awaiting_reauth = Vec::new();
    for account in accounts {
        let service_id: i64 =
            match sqlx::query_scalar::<_, i64>("SELECT id FROM services WHERE name = ?")
                .bind(&account.service)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| format!("Failed to resolve service '{}': {}", account.service, e))?
            {
                Some(id) => id,
                None => sqlx::query_scalar("INSERT INTO services (name) VALUES (?) RETURNING id")
                    .bind(&account.service)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(|e| {
                        format!("Failed to create service '{}': {}", account.service, e)
                    })?,
            };

        // Deduplicación NULL-safe para que reimportar sea idempotente:
        // identidad externa, luego email, y como último recurso la cuenta del
        // servicio sin identidad ninguna.
        let existing_id: Option<i64> = match (&account.external_user_id, &account.email) {
            (Some(external), _) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT id FROM accounts WHERE service_id = ? AND external_user_id IS ? LIMIT 1",
                )
                .bind(service_id)
                .bind(external)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to look up account for service '{}': {}",
                        account.service, e
                    )
                })?
            }
            (None, Some(email)) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT id FROM accounts WHERE service_id = ? AND email IS ? LIMIT 1",
                )
                .bind(service_id)
                .bind(email)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to look up account for service '{}': {}",
                        account.service, e
                    )
                })?
            }
            (None, None) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT id FROM accounts WHERE service_id = ? AND external_user_id IS NULL AND email IS NULL ORDER BY id ASC LIMIT 1",
                )
                .bind(service_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to look up account for service '{}': {}",
                        account.service, e
                    )
                })?
            }
        };

        match existing_id {
            Some(id) => {
                // Sin sesión: credentials_json no aparece en esta sentencia.
                sqlx::query(
                    "UPDATE accounts SET display_name = ?, email = ?, \
                     external_user_id = COALESCE(external_user_id, ?), is_active = ? WHERE id = ?",
                )
                .bind(&account.display_name)
                .bind(&account.email)
                .bind(&account.external_user_id)
                .bind(i64::from(account.is_active))
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to update account for service '{}': {}",
                        account.service, e
                    )
                })?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO accounts (service_id, display_name, email, external_user_id, is_active)
                     VALUES (?, ?, ?, ?, ?)",
                )
                .bind(service_id)
                .bind(&account.display_name)
                .bind(&account.email)
                .bind(&account.external_user_id)
                .bind(i64::from(account.is_active))
                .execute(&mut **tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to insert account for service '{}': {}",
                        account.service, e
                    )
                })?;
                awaiting_reauth.push(account.service.clone());
            }
        }
    }
    Ok(awaiting_reauth)
}

/// Retira los overrides del perfil de sync cuya cuenta no existe en esta BD.
/// El manifest v2 no transporta ids de cuenta, así que restaurar en otra
/// máquina puede dejar `sync_profile:account:{id}` apuntando a un id que aquí
/// no es el suyo; un id reutilizado heredaría un perfil ajeno.
async fn drop_orphan_sync_profiles(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> Result<u64, String> {
    let prefix = crate::sync::profile::ACCOUNT_PROFILE_KEY_PREFIX;
    let keys: Vec<(String,)> = sqlx::query_as("SELECT key FROM settings")
        .fetch_all(&mut **tx)
        .await
        .map_err(|e| format!("Failed to inspect settings KV: {e}"))?;

    let mut dropped = 0u64;
    for (key,) in keys {
        let Some(raw_id) = key.strip_prefix(prefix) else {
            continue;
        };
        let exists = match raw_id.parse::<i64>() {
            Ok(account_id) => {
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM accounts WHERE id = ?")
                    .bind(account_id)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(|e| format!("Failed to inspect account {}: {e}", account_id))?
                    > 0
            }
            Err(_) => false,
        };
        if !exists {
            sqlx::query("DELETE FROM settings WHERE key = ?")
                .bind(&key)
                .execute(&mut **tx)
                .await
                .map_err(|e| format!("Failed to drop orphan sync profile '{}': {e}", key))?;
            dropped += 1;
        }
    }

    if dropped > 0 {
        tracing::warn!(
            "restore: {} per-account sync profile(s) dropped: the restored account got a different id",
            dropped
        );
    }
    Ok(dropped)
}

/// ¿Trae este nombre de artista del manifest un artista restaurable?
///
/// El export fabrica `'Unknown Artist'` (COALESCE del JOIN) cuando un álbum
/// o pista no tiene artista enlazado, y manifests v1 antiguos pueden llevar
/// filas de artista con nombres basura. La migración 0079 los rechaza en la
/// BD destino (`trg_artists_reject_garbage_ins`: vacío, 'unknown',
/// 'unknown artist', '\\p', '\\\\p'), así que el import los trata como «sin
/// artista»: no crea la fila ni enlaza album_artists/track_artists.
fn artist_name_is_restorable(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && !matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "unknown" | "unknown artist" | "\\p" | "\\\\p"
        )
}

/// Conservative chunk sizes for multi-row SQLite statements so every query
/// stays well below SQLite's bind-parameter limit (<= 2,000 params per query).
const ARTIST_UPSERT_CHUNK_SIZE: usize = 500; // 2 params/row -> 1,000
const ARTIST_INSERT_CHUNK_SIZE: usize = 500; // 1 param/row  ->   500
const ALBUM_INSERT_CHUNK_SIZE: usize = 400; // 4 params/row -> 1,600
const TRACK_INSERT_CHUNK_SIZE: usize = 200; // 8 params/row -> 1,600
const JUNCTION_INSERT_CHUNK_SIZE: usize = 500; // 2-3 params/row -> 1,000-1,500
const FAVORITE_UPDATE_CHUNK_SIZE: usize = 500; // 3 params/row -> 1,500
const PLAYLIST_INSERT_CHUNK_SIZE: usize = 400; // 4 params/row -> 1,600

async fn ensure_artists_exist<'a>(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    artist_ids: &mut std::collections::HashMap<String, i64>,
    candidate_names: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let mut missing: Vec<&'a str> = Vec::new();
    let mut seen_missing: std::collections::HashSet<&'a str> = std::collections::HashSet::new();
    for name in candidate_names {
        if artist_name_is_restorable(name)
            && !artist_ids.contains_key(name)
            && seen_missing.insert(name)
        {
            missing.push(name);
        }
    }

    for chunk in missing.chunks(ARTIST_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
            sqlx::QueryBuilder::new("INSERT INTO artists (name) ");
        qb.push_values(chunk, |mut b, name| {
            b.push_bind(*name);
        });
        qb.push(" RETURNING id, name");

        let rows: Vec<(i64, String)> = qb
            .build_query_as()
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| format!("Failed to create artists batch: {}", e))?;
        for (id, name) in rows {
            artist_ids.insert(name, id);
        }
    }

    Ok(())
}

async fn batch_update_favorite_at(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: &'static str,
    updates: &[(i64, &str)],
) {
    if updates.is_empty() {
        return;
    }

    // Keep the last favorite_at per id to match sequential UPDATE semantics.
    let mut dedup_idx: std::collections::HashMap<i64, usize> =
        std::collections::HashMap::with_capacity(updates.len());
    let mut deduped: Vec<(i64, &str)> = Vec::with_capacity(updates.len());
    for &(id, fav) in updates {
        if let Some(&idx) = dedup_idx.get(&id) {
            deduped[idx].1 = fav;
        } else {
            dedup_idx.insert(id, deduped.len());
            deduped.push((id, fav));
        }
    }

    for chunk in deduped.chunks(FAVORITE_UPDATE_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
            sqlx::QueryBuilder::new(format!("UPDATE {} SET favorite_at = CASE id ", table));
        for &(id, fav) in chunk {
            qb.push("WHEN ");
            qb.push_bind(id);
            qb.push(" THEN ");
            qb.push_bind(fav);
            qb.push(" ");
        }
        qb.push("ELSE favorite_at END WHERE id IN (");
        let mut separated = qb.separated(", ");
        for &(id, _) in chunk {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");

        let _ = crate::db::write_or_log("restore_backup", qb.build().execute(&mut **tx)).await;
    }
}

/// Import a backup manifest into the database with validation and atomic rollback
#[tauri::command]
pub async fn import_library(
    state: State<'_, AppState>,
    file_path: String,
    ignore_checksum_error: Option<bool>,
) -> Result<ImportLibraryResult, String> {
    let allowed_bases = get_allowed_backup_export_directories();
    import_library_with_bases(state, file_path, ignore_checksum_error, &allowed_bases).await
}

/// Import implementation with explicit sandbox bases for hermetic tests.
pub async fn import_library_with_bases(
    state: State<'_, AppState>,
    file_path: String,
    ignore_checksum_error: Option<bool>,
    allowed_bases: &[std::path::PathBuf],
) -> Result<ImportLibraryResult, String> {
    let p = validate_safe_backup_import_path_with_bases(
        std::path::Path::new(&file_path),
        allowed_bases,
    )?;
    let content = tokio::fs::read_to_string(&p)
        .await
        .map_err(|e| format!("Failed to read backup file: {}", e))?;

    let manifest: LibraryBackupManifest = serde_json::from_str(&content)
        .map_err(|e| format!("Invalid backup manifest format: {}", e))?;

    // Puerta de versión futura (ADR-0020): un manifest de un major mayor que
    // el soportado se rechaza antes de tocar nada, aunque sus campos se
    // deserialicen parcialmente. Diagnóstico claro y cero escrituras.
    let manifest_major = manifest_major_version(&manifest.version)?;
    if manifest_major > MAX_SUPPORTED_MANIFEST_MAJOR {
        return Err(format!(
            "El manifest de backup es de una versión futura ({}): este import soporta 1.x y 2.x. \
             Actualiza la app e inténtalo de nuevo; nada se ha restaurado.",
            manifest.version
        ));
    }

    // Validación por superficie del payload v2 (si viaja), antes de abrir la
    // transacción: falla seguro sin escribir a medias.
    if let Some(settings) = &manifest.settings {
        validate_settings_payload(settings)?;
    }

    // Checksum verification (if provided)
    if let Some(expected_checksum) = &manifest.checksum_sha256 {
        // Recompute on manifest without checksum field
        let mut cloned = manifest.clone();
        cloned.checksum_sha256 = None;
        if let Ok(raw) = serde_json::to_string_pretty(&cloned) {
            let computed = compute_sha256_hex(raw.as_bytes());
            if computed != *expected_checksum && !ignore_checksum_error.unwrap_or(false) {
                return Err(format!(
                    "Backup file checksum mismatch (expected {}, got {}). File may be corrupted or modified.",
                    expected_checksum, computed
                ));
            }
        }
    }

    // Puerta de esquema (ADR-0020): un manifest derivado de un esquema más
    // nuevo que esta BD puede llevar columnas que aquí no existen; se rechaza
    // en frío con diagnóstico claro, sin abrir siquiera la transacción.
    let target_schema_version = detect_schema_version(&state.db)
        .await
        .map_err(|e| format!("Failed to detect target schema version: {}", e))?;
    if manifest.schema_version > target_schema_version {
        return Err(format!(
            "El manifest procede de un esquema más nuevo ({}) que esta instalación ({}): \
             actualiza la app antes de restaurar; nada se ha restaurado.",
            manifest.schema_version, target_schema_version
        ));
    }

    // Atomic SQLite Transaction
    let mut tx = state
        .db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start database transaction: {}", e))?;

    // Preload entity lookup caches in 3 bulk SELECTs to avoid per-row lookups
    let existing_artists: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM artists")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| format!("Failed to preload artists: {}", e))?;
    let mut artist_ids: std::collections::HashMap<String, i64> =
        std::collections::HashMap::with_capacity(existing_artists.len() + manifest.artists.len());
    for (id, name) in existing_artists {
        artist_ids.entry(name).or_insert(id);
    }

    let existing_albums: Vec<(i64, String)> = sqlx::query_as("SELECT id, title FROM albums")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| format!("Failed to preload albums: {}", e))?;
    let mut album_ids: std::collections::HashMap<String, i64> =
        std::collections::HashMap::with_capacity(existing_albums.len() + manifest.albums.len());
    for (id, title) in existing_albums {
        album_ids.entry(title).or_insert(id);
    }

    let existing_tracks: Vec<(i64, Option<String>, String, Option<i64>)> =
        sqlx::query_as("SELECT id, isrc, title, album_id FROM tracks")
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to preload tracks: {}", e))?;
    let mut track_ids_by_isrc: std::collections::HashMap<String, i64> =
        std::collections::HashMap::with_capacity(existing_tracks.len() + manifest.tracks.len());
    let mut track_ids_by_title_album: std::collections::HashMap<(String, Option<i64>), i64> =
        std::collections::HashMap::with_capacity(existing_tracks.len() + manifest.tracks.len());
    for (id, isrc, title, album_id) in existing_tracks {
        if let Some(isrc_val) = isrc {
            track_ids_by_isrc.entry(isrc_val).or_insert(id);
        }
        track_ids_by_title_album
            .entry((title, album_id))
            .or_insert(id);
    }

    let mut artists_imported = 0i64;
    let mut albums_imported = 0i64;
    let mut tracks_imported = 0i64;
    let mut playlists_imported = 0i64;
    let mut favorites_restored = 0i64;

    // 1. Import Artists (deduplicated within manifest, chunked upserts)
    struct DedupArtist<'a> {
        name: &'a str,
        favorite_at: Option<&'a str>,
        occurrences: i64,
        favorite_occurrences: i64,
    }
    let mut dedup_artists: Vec<DedupArtist<'_>> = Vec::new();
    let mut seen_artist_idx: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    for artist in manifest
        .artists
        .iter()
        .filter(|a| artist_name_is_restorable(&a.name))
    {
        if let Some(&idx) = seen_artist_idx.get(artist.name.as_str()) {
            dedup_artists[idx].occurrences += 1;
            if let Some(fav) = artist.favorite_at.as_deref() {
                dedup_artists[idx].favorite_at = Some(fav);
                dedup_artists[idx].favorite_occurrences += 1;
            }
        } else {
            let fav_count = i64::from(artist.favorite_at.is_some());
            seen_artist_idx.insert(artist.name.as_str(), dedup_artists.len());
            dedup_artists.push(DedupArtist {
                name: artist.name.as_str(),
                favorite_at: artist.favorite_at.as_deref(),
                occurrences: 1,
                favorite_occurrences: fav_count,
            });
        }
    }

    for chunk in dedup_artists.chunks(ARTIST_UPSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
            sqlx::QueryBuilder::new("INSERT INTO artists (name, favorite_at) ");
        qb.push_values(chunk, |mut b, artist| {
            b.push_bind(artist.name).push_bind(artist.favorite_at);
        });
        qb.push(
            " ON CONFLICT(name) DO UPDATE SET \
             favorite_at = COALESCE(excluded.favorite_at, artists.favorite_at) \
             RETURNING id, name",
        );

        match qb
            .build_query_as::<(i64, String)>()
            .fetch_all(&mut *tx)
            .await
        {
            Ok(rows) => {
                for (id, name) in rows {
                    artist_ids.insert(name, id);
                }
                for artist in chunk {
                    artists_imported += artist.occurrences;
                    favorites_restored += artist.favorite_occurrences;
                }
            }
            Err(_) => {
                // Fallback per row for this chunk if a legacy manifest contains a
                // name rejected by a DB trigger (e.g. migration 0080-0082), matching
                // baseline `if res.is_ok()` resilience.
                for artist in chunk {
                    if let Ok((id, name)) = sqlx::query_as::<_, (i64, String)>(
                        r#"
                        INSERT INTO artists (name, favorite_at)
                        VALUES (?, ?)
                        ON CONFLICT(name) DO UPDATE SET
                            favorite_at = COALESCE(excluded.favorite_at, artists.favorite_at)
                        RETURNING id, name
                        "#,
                    )
                    .bind(artist.name)
                    .bind(artist.favorite_at)
                    .fetch_one(&mut *tx)
                    .await
                    {
                        artist_ids.insert(name, id);
                        artists_imported += artist.occurrences;
                        favorites_restored += artist.favorite_occurrences;
                    }
                }
            }
        }
    }

    // 2. Import Albums (batch missing artists, batch new albums, batch links & favorites)
    ensure_artists_exist(
        &mut tx,
        &mut artist_ids,
        manifest.albums.iter().map(|a| a.artist.as_str()),
    )
    .await?;

    struct PendingNewAlbum<'a> {
        album: &'a BackupAlbumDto,
        favorite_at: Option<&'a str>,
    }
    let mut new_albums: Vec<PendingNewAlbum<'_>> = Vec::new();
    let mut pending_album_idx: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    let mut album_fav_updates: Vec<(i64, &str)> = Vec::new();

    for album in &manifest.albums {
        if let Some(&existing_id) = album_ids.get(&album.title) {
            if let Some(fav) = album.favorite_at.as_deref() {
                album_fav_updates.push((existing_id, fav));
            }
        } else if let Some(&idx) = pending_album_idx.get(album.title.as_str()) {
            if let Some(fav) = album.favorite_at.as_deref() {
                new_albums[idx].favorite_at = Some(fav);
            }
        } else {
            pending_album_idx.insert(album.title.as_str(), new_albums.len());
            new_albums.push(PendingNewAlbum {
                album,
                favorite_at: album.favorite_at.as_deref(),
            });
        }
    }

    for chunk in new_albums.chunks(ALBUM_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
            sqlx::QueryBuilder::new("INSERT INTO albums (title, upc, release_date, favorite_at) ");
        qb.push_values(chunk, |mut b, pending| {
            b.push_bind(&pending.album.title)
                .push_bind(&pending.album.upc)
                .push_bind(&pending.album.release_date)
                .push_bind(pending.favorite_at);
        });
        qb.push(" RETURNING id, title");

        let rows: Vec<(i64, String)> = qb
            .build_query_as()
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to insert albums batch: {}", e))?;
        for (id, title) in rows {
            album_ids.insert(title, id);
        }
    }

    batch_update_favorite_at(&mut tx, "albums", &album_fav_updates).await;

    let mut album_artist_links: Vec<(i64, i64)> = Vec::with_capacity(manifest.albums.len());
    let mut seen_album_artists: std::collections::HashSet<(i64, i64)> =
        std::collections::HashSet::with_capacity(manifest.albums.len());
    for album in &manifest.albums {
        if let Some(&album_id) = album_ids.get(&album.title) {
            if artist_name_is_restorable(&album.artist) {
                if let Some(&artist_id) = artist_ids.get(&album.artist) {
                    if seen_album_artists.insert((album_id, artist_id)) {
                        album_artist_links.push((album_id, artist_id));
                    }
                }
            }
        }
        albums_imported += 1;
        if album.favorite_at.is_some() {
            favorites_restored += 1;
        }
    }

    for chunk in album_artist_links.chunks(JUNCTION_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
            sqlx::QueryBuilder::new("INSERT OR IGNORE INTO album_artists (album_id, artist_id) ");
        qb.push_values(chunk, |mut b, &(album_id, artist_id)| {
            b.push_bind(album_id).push_bind(artist_id);
        });
        let _ = crate::db::write_or_log("restore_backup", qb.build().execute(&mut *tx)).await;
    }

    // 3. Import Tracks (batch missing artists, batch new tracks, batch links & favorites)
    ensure_artists_exist(
        &mut tx,
        &mut artist_ids,
        manifest.tracks.iter().map(|t| t.artist.as_str()),
    )
    .await?;

    struct PendingNewTrack<'a> {
        track: &'a BackupTrackDto,
        album_id: Option<i64>,
        favorite_at: Option<&'a str>,
    }
    enum ResolvedTrack {
        Existing(i64),
        Pending(usize),
    }

    let mut new_tracks: Vec<PendingNewTrack<'_>> = Vec::new();
    let mut pending_by_isrc: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    let mut pending_by_title_album: std::collections::HashMap<(&str, Option<i64>), usize> =
        std::collections::HashMap::new();
    let mut track_fav_updates: Vec<(i64, &str)> = Vec::new();
    let mut resolved_tracks: Vec<ResolvedTrack> = Vec::with_capacity(manifest.tracks.len());

    for track in &manifest.tracks {
        let album_id: Option<i64> = track
            .album
            .as_deref()
            .and_then(|alb_name| album_ids.get(alb_name).copied());

        let resolved = if let Some(isrc_val) = track.isrc.as_deref() {
            if let Some(&existing_id) = track_ids_by_isrc.get(isrc_val) {
                if let Some(fav) = track.favorite_at.as_deref() {
                    track_fav_updates.push((existing_id, fav));
                }
                ResolvedTrack::Existing(existing_id)
            } else if let Some(&idx) = pending_by_isrc.get(isrc_val) {
                if let Some(fav) = track.favorite_at.as_deref() {
                    new_tracks[idx].favorite_at = Some(fav);
                }
                ResolvedTrack::Pending(idx)
            } else {
                let idx = new_tracks.len();
                new_tracks.push(PendingNewTrack {
                    track,
                    album_id,
                    favorite_at: track.favorite_at.as_deref(),
                });
                pending_by_isrc.insert(isrc_val, idx);
                pending_by_title_album
                    .entry((track.title.as_str(), album_id))
                    .or_insert(idx);
                ResolvedTrack::Pending(idx)
            }
        } else if let Some(&existing_id) =
            track_ids_by_title_album.get(&(track.title.clone(), album_id))
        {
            if let Some(fav) = track.favorite_at.as_deref() {
                track_fav_updates.push((existing_id, fav));
            }
            ResolvedTrack::Existing(existing_id)
        } else if let Some(&idx) = pending_by_title_album.get(&(track.title.as_str(), album_id)) {
            if let Some(fav) = track.favorite_at.as_deref() {
                new_tracks[idx].favorite_at = Some(fav);
            }
            ResolvedTrack::Pending(idx)
        } else {
            let idx = new_tracks.len();
            new_tracks.push(PendingNewTrack {
                track,
                album_id,
                favorite_at: track.favorite_at.as_deref(),
            });
            pending_by_title_album.insert((track.title.as_str(), album_id), idx);
            ResolvedTrack::Pending(idx)
        };

        resolved_tracks.push(resolved);
    }

    let mut pending_track_ids: Vec<i64> = Vec::with_capacity(new_tracks.len());
    for chunk in new_tracks.chunks(TRACK_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, isrc, explicit, favorite_at) ",
        );
        qb.push_values(chunk, |mut b, pending| {
            b.push_bind(&pending.track.title)
                .push_bind(pending.album_id)
                .push_bind(pending.track.duration_ms)
                .push_bind(pending.track.track_number)
                .push_bind(pending.track.disc_number.unwrap_or(1))
                .push_bind(&pending.track.isrc)
                .push_bind(pending.track.explicit.unwrap_or(0))
                .push_bind(pending.favorite_at);
        });
        qb.push(" RETURNING id, title, album_id, isrc");

        // SQLite returns RETURNING rows in arbitrary order: match them by key.
        type TrackKey = (String, Option<i64>, Option<String>);
        let rows: Vec<(i64, String, Option<i64>, Option<String>)> = qb
            .build_query_as()
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to insert tracks batch: {}", e))?;
        let mut ids_by_key: std::collections::HashMap<TrackKey, Vec<i64>> =
            std::collections::HashMap::with_capacity(rows.len());
        for (id, title, album_id, isrc) in rows {
            ids_by_key
                .entry((title, album_id, isrc))
                .or_default()
                .push(id);
        }

        for pending in chunk {
            let key: TrackKey = (
                pending.track.title.clone(),
                pending.album_id,
                pending.track.isrc.clone(),
            );
            let id = ids_by_key
                .get_mut(&key)
                .and_then(Vec::pop)
                .ok_or_else(|| format!("Restored track '{}' has no row id", key.0))?;
            pending_track_ids.push(id);
            if let Some(isrc_val) = &pending.track.isrc {
                track_ids_by_isrc.entry(isrc_val.clone()).or_insert(id);
            }
            track_ids_by_title_album
                .entry((pending.track.title.clone(), pending.album_id))
                .or_insert(id);
        }
    }

    batch_update_favorite_at(&mut tx, "tracks", &track_fav_updates).await;

    let mut track_artist_links: Vec<(i64, i64)> = Vec::with_capacity(manifest.tracks.len());
    let mut seen_track_artists: std::collections::HashSet<(i64, i64)> =
        std::collections::HashSet::with_capacity(manifest.tracks.len());
    for (track, resolved) in manifest.tracks.iter().zip(resolved_tracks) {
        let track_id = match resolved {
            ResolvedTrack::Existing(id) => id,
            ResolvedTrack::Pending(idx) => pending_track_ids[idx],
        };
        if artist_name_is_restorable(&track.artist) {
            if let Some(&artist_id) = artist_ids.get(&track.artist) {
                if seen_track_artists.insert((track_id, artist_id)) {
                    track_artist_links.push((track_id, artist_id));
                }
            }
        }
        tracks_imported += 1;
        if track.favorite_at.is_some() {
            favorites_restored += 1;
        }
    }

    for chunk in track_artist_links.chunks(JUNCTION_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) ",
        );
        qb.push_values(chunk, |mut b, &(track_id, artist_id)| {
            b.push_bind(track_id).push_bind(artist_id).push("'primary'");
        });
        let _ = crate::db::write_or_log("restore_backup", qb.build().execute(&mut *tx)).await;
    }

    // 4. Import Playlists (batch playlists, resolve ISRCs in memory, batch playlist_tracks)
    let mut playlist_ids: Vec<i64> = Vec::with_capacity(manifest.playlists.len());
    for chunk in manifest.playlists.chunks(PLAYLIST_INSERT_CHUNK_SIZE) {
        // PL00 (#153): las playlists restauradas son locales, sin cuenta y con
        // local_uuid propio (antes colgaban de la cuenta 1).
        let local_uuids: Vec<String> = chunk
            .iter()
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, description) ",
        );
        qb.push_values(chunk.iter().zip(&local_uuids), |mut b, (pl, local_uuid)| {
            let service_playlist_id = format!("local_{}", pl.name);
            b.push("NULL")
                .push_bind(service_playlist_id)
                .push_bind(local_uuid)
                .push_bind(&pl.name)
                .push_bind(&pl.description);
        });
        qb.push(" RETURNING id, local_uuid");

        let rows: Vec<(i64, String)> = qb
            .build_query_as()
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to create playlists batch: {}", e))?;
        let ids_by_uuid: std::collections::HashMap<String, i64> =
            rows.into_iter().map(|(id, uuid)| (uuid, id)).collect();
        for uuid in &local_uuids {
            let id = ids_by_uuid
                .get(uuid)
                .ok_or_else(|| "Restored playlist has no row id".to_string())?;
            playlist_ids.push(*id);
        }
    }

    let mut playlist_track_links: Vec<(i64, i64, i64, Option<String>)> = Vec::new();
    for (pl, pl_id) in manifest.playlists.iter().zip(playlist_ids) {
        for (pos, isrc) in pl.track_isrcs.iter().enumerate() {
            if let Some(&tid) = track_ids_by_isrc.get(isrc) {
                let added_at = pl.track_added_at.get(pos).and_then(|v| {
                    crate::services::import_pagination::normalize_optional_added_at(v.as_deref())
                });
                playlist_track_links.push((pl_id, tid, pos as i64, added_at));
            }
        }
        playlists_imported += 1;
    }

    for chunk in playlist_track_links.chunks(JUNCTION_INSERT_CHUNK_SIZE) {
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position, added_at) ",
        );
        qb.push_values(chunk, |mut b, (pl_id, tid, pos, added_at)| {
            b.push_bind(*pl_id)
                .push_bind(*tid)
                .push_bind(*pos)
                .push_bind(added_at.as_deref());
        });
        let _ = crate::db::write_or_log("restore_backup", qb.build().execute(&mut *tx)).await;
    }

    // 5. Manifest v2 (ADR-0020): ajustes por superficie y metadatos de cuenta.
    // En manifests v1 ambos campos son None y este bloque no se ejecuta.
    let mut settings_rows_restored = 0i64;
    if let Some(settings) = &manifest.settings {
        settings_rows_restored += restore_settings_manifest(&mut tx, settings).await?;
    }
    let accounts_awaiting_reauth = if let Some(accounts) = &manifest.accounts {
        restore_account_metadata(&mut tx, accounts).await?
    } else {
        Vec::new()
    };
    // El override del perfil de sync se exporta con el id de cuenta del origen
    // (ver `export_settings_kv`) y el manifest v2 no transporta ids: si el
    // restore creó la cuenta con otro id, la clave no apunta a nadie. Se retira
    // con aviso en vez de dejarla huérfana, que un id reutilizado heredaría un
    // perfil ajeno.
    let orphan_sync_profiles = drop_orphan_sync_profiles(&mut tx).await?;
    let accounts_restored = manifest
        .accounts
        .as_ref()
        .map_or(0, |accounts| accounts.len() as i64);

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit import transaction: {}", e))?;
    if settings_rows_restored > 0 {
        crate::services::network_settings::reload(&state.db).await;
    }

    let mut message = format!(
        "Successfully imported {} tracks, {} albums, {} artists, {} playlists with {} favorites restored",
        tracks_imported, albums_imported, artists_imported, playlists_imported, favorites_restored
    );
    if settings_rows_restored > 0 {
        message.push_str(&format!(", {} settings restored", settings_rows_restored));
    }
    if !accounts_awaiting_reauth.is_empty() {
        message.push_str(&format!(
            "; {} account(s) await re-authentication: {}",
            accounts_awaiting_reauth.len(),
            accounts_awaiting_reauth.join(", ")
        ));
    }
    if orphan_sync_profiles > 0 {
        message.push_str(&format!(
            "; {} per-account sync profile(s) dropped: their account got a different id in this database",
            orphan_sync_profiles
        ));
    }

    Ok(ImportLibraryResult {
        tracks_imported,
        albums_imported,
        artists_imported,
        playlists_imported,
        favorites_restored,
        settings_rows_restored,
        accounts_restored,
        accounts_awaiting_reauth,
        message,
    })
}
