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
    let mut bases = Vec::new();

    for dir in [
        dirs::download_dir(),
        dirs::document_dir(),
        dirs::audio_dir(),
        dirs::desktop_dir(),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(canon) = std::fs::canonicalize(&dir) {
            bases.push(canon);
        }
        bases.push(dir);
    }

    if let Some(data_local) = dirs::data_local_dir() {
        let app_dir = data_local.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    if let Some(data) = dirs::data_dir() {
        let app_dir = data.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    bases.sort();
    bases.dedup();
    bases
}

/// Validates that a MusicBrainz dump path conforms to sandbox confinement, path traversal
/// restrictions, archive extension whitelisting, symlink rejection, and regular-file checks.
pub fn validate_safe_mb_dump_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let raw_target = target_path.to_string_lossy();
    if raw_target.starts_with("\\\\") || raw_target.starts_with("//") {
        let is_verbatim_disk = raw_target.len() >= 7
            && raw_target.starts_with("\\\\?\\")
            && raw_target.as_bytes()[4].is_ascii_alphabetic()
            && raw_target.as_bytes()[5] == b':'
            && (raw_target.as_bytes()[6] == b'\\' || raw_target.as_bytes()[6] == b'/');
        if !is_verbatim_disk {
            return Err(
                "Access denied: MusicBrainz dump path cannot be a network or device path"
                    .to_string(),
            );
        }
    }

    if !target_path.is_absolute()
        || target_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(
            "Access denied: MusicBrainz dump path must be absolute and cannot contain traversal"
                .to_string(),
        );
    }

    if crate::commands::tools::is_protected_system_path(target_path) {
        return Err("Access denied: this is a protected system folder".to_string());
    }

    if allowed_bases.is_empty() {
        return Err("Access denied: no allowed folders are set".to_string());
    }

    let lexical_allowed = allowed_bases.iter().any(|base| {
        target_path.starts_with(base)
            || std::fs::canonicalize(base)
                .map(|canon_base| target_path.starts_with(canon_base))
                .unwrap_or(false)
    });
    if !lexical_allowed {
        return Err(
            "Access denied: MusicBrainz dump is outside allowed user directories".to_string(),
        );
    }

    let file_name = target_path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or_else(|| "Access denied: invalid file name".to_string())?;

    if file_name.starts_with('.') {
        return Err("Access denied: hidden or configuration files can't be imported".to_string());
    }

    let lower_name = file_name.to_ascii_lowercase();
    if !(lower_name.ends_with(".tar.bz2") || lower_name.ends_with(".tbz2")) {
        return Err(
            "Access denied: MusicBrainz dump must be a .tar.bz2 or .tbz2 archive".to_string(),
        );
    }

    let metadata = std::fs::symlink_metadata(target_path)
        .map_err(|e| format!("Failed to inspect MusicBrainz dump file: {e}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(
            "Access denied: MusicBrainz dump must be a regular, non-symlink file".to_string(),
        );
    }

    let canonical = std::fs::canonicalize(target_path)
        .map_err(|e| format!("Failed to resolve MusicBrainz dump path: {e}"))?;

    if crate::commands::tools::is_protected_system_path(&canonical) {
        return Err("Access denied: this is a protected system folder".to_string());
    }

    if allowed_bases.is_empty() {
        return Err("Access denied: no allowed folders are set".to_string());
    }

    let allowed = allowed_bases
        .iter()
        .filter_map(|base| std::fs::canonicalize(base).ok())
        .any(|base| canonical.starts_with(base));
    if !allowed {
        return Err(
            "Access denied: MusicBrainz dump is outside allowed user directories".to_string(),
        );
    }

    Ok(canonical)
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
