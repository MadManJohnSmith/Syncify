// IPC Commands - submodule of crate::commands
//
// Superficie IPC del catálogo local MusicBrainz (`services::mb_dump_import`,
// tablas `mb_dump_*` de la migration 0096): importación en streaming del
// mbdump y lectura del último estado. Sin red: el dump es local y el progreso
// viaja por el evento `mb-dump-progress`.

use super::*;
use crate::services::mb_dump_import::{
    import_state, start_import, ImportCounts, ImportProgress, ImportState,
};

/// Returns the set of allowed base directories for local MusicBrainz dump imports.
/// Strictly confined to the user's Downloads, Documents, Music, Desktop, and app data directories.
pub fn get_allowed_mb_dump_directories() -> Vec<std::path::PathBuf> {
    super::path_confinement::collect_allowed_directories(
        super::path_confinement::AllowedDirectoryScope {
            include_audio: true,
            include_home_music: false,
            include_desktop: true,
        },
    )
}

/// Validates that a MusicBrainz dump path conforms to sandbox confinement, path traversal
/// restrictions, archive extension whitelisting, symlink rejection, and regular-file checks.
pub fn validate_safe_mb_dump_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    use super::path_confinement::{
        validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
        ReadPathPolicy, SymlinkMode,
    };

    const ALLOWED_MB_DUMP_SUFFIXES: &[&str] = &[".tar.bz2", ".tbz2"];

    let policy = ReadPathPolicy {
        allowed_extensions: AllowedExtensionRule::Suffixes(ALLOWED_MB_DUMP_SUFFIXES),
        max_file_size_bytes: None,
        symlink_mode: SymlinkMode::Reject,
        reject_empty: false,
        reject_unc_prefix: true,
        reject_hidden_files: true,
        check_protected_system_paths: true,
        check_lexical_containment: true,
        include_raw_bases: false,
    };

    validate_safe_read_path_with_policy(target_path, allowed_bases, &policy).map_err(
        |err| match err {
            PathConfinementError::DisallowedWindowsPrefix => {
                "Access denied: MusicBrainz dump path cannot be a network or device path"
                    .to_string()
            }
            PathConfinementError::EmptyPath
            | PathConfinementError::NotAbsolute
            | PathConfinementError::PathTraversal => {
                "Access denied: MusicBrainz dump path must be absolute and cannot contain traversal"
                    .to_string()
            }
            PathConfinementError::ProtectedSystemPath { .. } => {
                "Access denied: this is a protected system folder".to_string()
            }
            PathConfinementError::NoAllowedBases { .. } => {
                "Access denied: no allowed folders are set".to_string()
            }
            PathConfinementError::OutsideAllowedBases { .. } => {
                "Access denied: MusicBrainz dump is outside allowed user directories".to_string()
            }
            PathConfinementError::InvalidFileName { .. } => {
                "Access denied: invalid file name".to_string()
            }
            PathConfinementError::HiddenFile { .. } => {
                "Access denied: hidden or configuration files can't be imported".to_string()
            }
            PathConfinementError::MissingExtension { .. }
            | PathConfinementError::DisallowedExtension { .. } => {
                "Access denied: MusicBrainz dump must be a .tar.bz2 or .tbz2 archive".to_string()
            }
            PathConfinementError::SymlinkMetadataFailed { source, .. }
            | PathConfinementError::TargetMetadataFailed { source, .. } => {
                format!("Failed to inspect MusicBrainz dump file: {source}")
            }
            PathConfinementError::NotRegularFile { .. } => {
                "Access denied: MusicBrainz dump must be a regular, non-symlink file".to_string()
            }
            PathConfinementError::CanonicalizeFailed { source, .. } => {
                format!("Failed to resolve MusicBrainz dump path: {source}")
            }
            PathConfinementError::NotFound { path } => {
                format!(
                    "Failed to inspect MusicBrainz dump file: {}",
                    path.display()
                )
            }
            PathConfinementError::FileTooLarge { max_bytes, .. } => {
                format!("Access denied: MusicBrainz dump exceeds {max_bytes} bytes")
            }
        },
    )
}

/// Importa el mbdump legacy de MusicBrainz al catálogo local de la app.
/// Emite `mb-dump-progress` con los chunk counts comprometidos mientras corre;
/// el comando resuelve con los recuentos finales o con el error de la etapa.
#[tauri::command]
pub async fn import_mb_dump(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    dump_path: String,
) -> Result<ImportCounts, String> {
    let dump_path = dump_path.trim();
    if dump_path.is_empty() {
        return Err("dump path is empty".into());
    }
    let allowed_bases = get_allowed_mb_dump_directories();
    let canonical_path =
        validate_safe_mb_dump_path_with_bases(std::path::Path::new(dump_path), &allowed_bases)?;
    let db = state.db.clone();
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel::<ImportProgress>();
    let emitter = app.clone();
    let forwarder = tokio::spawn(async move {
        while let Some(progress) = progress_rx.recv().await {
            let _ = emitter.emit("mb-dump-progress", &progress);
        }
    });
    let result = start_import(&canonical_path, &db, progress_tx).await;
    let _ = forwarder.await;
    result
}

/// Último intento de importación del catálogo (`mb_dump_state`); `None` si
/// este catálogo nunca se importó.
#[tauri::command]
pub async fn get_mb_dump_state(state: State<'_, AppState>) -> Result<Option<ImportState>, String> {
    import_state(&state.db).await
}
