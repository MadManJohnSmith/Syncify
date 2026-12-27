#[allow(unused_imports)]
use super::*;

// Tools Commands - submodule of crate::commands
//
// Lyrics, metadata, fingerprint, conversion, scanner, organizer, progress, dependencies

// Handlers - remaining commands submodule of crate::commands
//
// Lyrics, metadata, fingerprint, conversion, scanner, accounts, queue, migration commands

// ==============================================
// LYRICS COMMANDS
// ==============================================

// ==============================================
// DOWNLOAD COMMANDS
// ==============================================

// ==============================================
// FINGERPRINT / ACOUSTID COMMANDS
// ==============================================

#[tauri::command]
pub async fn check_fingerprint_available(
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("check_fingerprint_available");
    run_bridge::<serde_json::Value>("fingerprint_bridge.py", &["check"]).await
}

#[tauri::command]
pub async fn identify_audio(
    file_path: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("identify_audio: {}", file_path);
    run_bridge::<serde_json::Value>("fingerprint_bridge.py", &["identify", "--", &file_path]).await
}

#[tauri::command]
pub async fn find_audio_duplicates(
    paths: Vec<String>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("find_audio_duplicates: {:?}", paths);

    let mut args = vec!["duplicates", "--"];
    for path in &paths {
        args.push(path);
    }

    run_bridge::<serde_json::Value>("fingerprint_bridge.py", &args).await
}

// ==============================================
// CONVERSION COMMANDS (FFmpeg)
// ==============================================

/// Check if FFmpeg is available
#[tauri::command]
pub async fn check_ffmpeg_available(
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    run_bridge("conversion_bridge.py", &["check"]).await
}

// ==============================================
// SCANNER COMMANDS (Local Library)
// ==============================================

/// Scan a directory for audio files
#[tauri::command]
pub async fn scan_local_library(
    directory: String,
    recursive: Option<bool>,
    limit: Option<i32>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let mut args = vec!["scan"];

    if recursive == Some(false) {
        args.push("--no-recursive");
    }

    let limit_str = limit.map(|l| l.to_string());
    if let Some(ref l) = limit_str {
        args.push("--limit");
        args.push(l);
    }

    args.push("--");
    args.push(&directory);

    run_bridge::<serde_json::Value>("scanner_bridge.py", &args).await
}

/// Get metadata for a single audio file
#[tauri::command]
pub async fn get_local_track_metadata(
    file_path: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    run_bridge::<serde_json::Value>("scanner_bridge.py", &["metadata", "--", &file_path]).await
}

// ==============================================
// HELPER FUNCTION
// ==============================================

/// Get the project root directory (Syncify repo root)
/// Tries multiple detection methods for reliability
pub fn get_project_root() -> std::path::PathBuf {
    // Method 1: Check for CARGO_MANIFEST_DIR (available during cargo run/build)
    if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let manifest_path = std::path::Path::new(&manifest_dir);
        if manifest_path.join("scripts").exists() {
            return manifest_path.to_path_buf();
        }
        // src-tauri/Cargo.toml -> go up one level
        if let Some(parent) = manifest_path.parent() {
            if parent.join("scripts").exists() {
                return parent.to_path_buf();
            }
        }
    }

    // Method 2: Check current executable path
    if let Ok(exe_path) = std::env::current_exe() {
        let mut path = exe_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        // Walk up looking for scripts/ directory
        for _ in 0..5 {
            if path.join("scripts").exists() {
                return path;
            }
            if path.join("resources").join("scripts").exists() {
                return path.join("resources");
            }
            if let Some(parent) = path.parent() {
                path = parent.to_path_buf();
            } else {
                break;
            }
        }
    }

    // Method 3: Check current directory
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("scripts").exists() {
            return cwd;
        }
        if cwd.join("resources").join("scripts").exists() {
            return cwd.join("resources");
        }
        if let Some(parent) = cwd.parent() {
            if parent.join("scripts").exists() {
                return parent.to_path_buf();
            }
            if parent.join("resources").join("scripts").exists() {
                return parent.join("resources");
            }
        }
    }

    // Fallback to current directory
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

/// Get the Python executable path
pub fn get_python_executable() -> String {
    let project_root = get_project_root();

    // Method 0: Check for bundled/embedded Python
    let bundled_python = if cfg!(windows) {
        project_root.join("python").join("python.exe")
    } else {
        project_root.join("python").join("bin").join("python")
    };
    if bundled_python.exists() {
        return bundled_python.to_string_lossy().to_string();
    }
    let res_python = if cfg!(windows) {
        project_root
            .join("resources")
            .join("python")
            .join("python.exe")
    } else {
        project_root
            .join("resources")
            .join("python")
            .join("bin")
            .join("python")
    };
    if res_python.exists() {
        return res_python.to_string_lossy().to_string();
    }

    // Layouts empaquetados de Linux: un CPython autónomo con las
    // dependencias instaladas, junto al `scripts/` que find_scripts_dir
    // resuelve (`<_up_>/python` en AppImage/DEB, `<raíz>/python` en el
    // tarball crudo). Es el mirror del `python/python.exe` de Windows.
    for candidate in crate::cmd_utils::packaged_python_candidates(
        &crate::cmd_utils::find_scripts_dir(&project_root),
    ) {
        if candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }

    // Method 1: Check for .venv in project
    let venv_python = if cfg!(windows) {
        project_root
            .join(".venv")
            .join("Scripts")
            .join("python.exe")
    } else {
        project_root.join(".venv").join("bin").join("python")
    };

    if venv_python.exists() {
        return venv_python.to_string_lossy().to_string();
    }
    let res_venv = if cfg!(windows) {
        project_root
            .join("resources")
            .join(".venv")
            .join("Scripts")
            .join("python.exe")
    } else {
        project_root
            .join("resources")
            .join(".venv")
            .join("bin")
            .join("python")
    };
    if res_venv.exists() {
        return res_venv.to_string_lossy().to_string();
    }

    // Method 2: Check common Windows Python paths
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let local_path = std::path::Path::new(&local_app_data)
                .join("Programs")
                .join("Python");
            for ver in &[
                "Python313",
                "Python312",
                "Python311",
                "Python310",
                "Python39",
            ] {
                let p = local_path.join(ver).join("python.exe");
                if p.exists() {
                    return p.to_string_lossy().to_string();
                }
            }
        }
        for path in &[
            r"C:\Python313\python.exe",
            r"C:\Python312\python.exe",
            r"C:\Python311\python.exe",
            r"C:\Python310\python.exe",
            r"C:\Python39\python.exe",
        ] {
            if std::path::Path::new(path).exists() {
                return path.to_string();
            }
        }
    }

    // Method 3: el PATH del sistema, resuelto a ruta absoluta. Ni un nombre
    // pelado ni `where` (mira primero el cwd): dejarían que un `python` de la
    // carpeta desde la que se lanza la app gane (#672 B4).
    let names: &[&str] = if cfg!(windows) {
        &["python.exe"]
    } else {
        &["python3", "python"]
    };
    // Sin intérprete queda vacío: el spawn falla con "no encontrado" en vez de
    // volver a resolver un nombre por el PATH.
    crate::cmd_utils::find_program_in_path(names, std::env::var_os("PATH").as_deref())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Lanza un puente Python con el presupuesto por defecto.
///
/// El lanzamiento y el envelope viven en `crate::bridges`; aquí solo se fija
/// el timeout común (`DEFAULT_BRIDGE_TIMEOUT`) y se convierte el error tipado
/// al `String` que esperan los comandos IPC.
async fn run_bridge<T: serde::de::DeserializeOwned>(
    script: &str,
    args: &[&str],
) -> Result<crate::bridges::BridgeEnvelope<T>, String> {
    crate::bridges::BridgeClient::call(
        script,
        args,
        crate::bridges::CallOptions::with_timeout(crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT),
    )
    .await
    .map_err(|e| e.to_string())
}

// ==============================================
// PROGRESS-ENABLED COMMANDS
// ==============================================

/// Emit a progress event to the frontend
///
/// Single canonical progress channel (IN-4): consumers distinguish operations
/// via `event.operation` ("scan" | "organize") and `event.status`.
fn emit_progress(app_handle: &tauri::AppHandle, event: ProgressEvent) {
    let _ = app_handle.emit("syncify:progress", &event);
}

// ==============================================
// WATCH DE BIBLIOTECA LOCAL («Watch for changes (auto-rescan)»)
// ==============================================

/// Umbral del checkbox «Skip files under 1 MB» del diálogo de scan: 1 MB.
pub const SCAN_SKIP_SMALL_FILES_MIN_BYTES: i64 = 1_048_576;

/// Intervalo de sondeo del watcher de biblioteca.
const LIBRARY_WATCH_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

type LibraryWatcherMap = std::collections::HashMap<String, tokio::task::JoinHandle<()>>;

/// Registro global de watchers activos, por directorio canónico.
/// Un nuevo scan del mismo directorio con watch activo reemplaza al anterior.
static LIBRARY_WATCHERS: std::sync::OnceLock<std::sync::Mutex<LibraryWatcherMap>> =
    std::sync::OnceLock::new();

fn library_watchers() -> &'static std::sync::Mutex<LibraryWatcherMap> {
    LIBRARY_WATCHERS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Clave estable para el registro de watchers (ruta canónica; fallback a la dada).
fn watcher_key(directory: &str) -> String {
    std::fs::canonicalize(directory)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| directory.to_string())
}

/// Firma barata del árbol de audio de un directorio: FNV-1a de
/// (ruta, tamaño, mtime) de cada archivo de audio + conteo. Detecta
/// añadidos, borrados, renombres y modificaciones sin leer contenido.
fn audio_tree_signature(dir: &std::path::Path, recursive: bool) -> (u64, u64) {
    // Directorios que nunca forman parte de una biblioteca musical.
    const SKIP_DIRS: &[&str] = &[".git", "node_modules", "target"];

    fn walk(dir: &std::path::Path, recursive: bool, state: &mut (u64, u64)) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in read.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str());
                if recursive && !name.is_some_and(|n| SKIP_DIRS.contains(&n)) {
                    walk(&path, recursive, state);
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let is_audio = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| AUDIO_FILE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
                .unwrap_or(false);
            if !is_audio {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let rel = path.to_string_lossy();
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for byte in rel.as_bytes() {
                h ^= *byte as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
            h ^= meta.len();
            h = h.wrapping_mul(0x100_0000_01b3);
            h ^= mtime;
            h = h.wrapping_mul(0x100_0000_01b3);
            state.0 ^= h;
            state.1 += 1;
        }
    }

    let mut state = (0u64, 0u64);
    walk(dir, recursive, &mut state);
    state
}

/// Detiene (y devuelve true si existía) el watcher de auto-rescan de un directorio.
pub fn stop_library_watcher(directory: &str) -> bool {
    let key = watcher_key(directory);
    let prev = library_watchers()
        .lock()
        .expect("library watchers mutex poisoned")
        .remove(&key);
    let existed = prev.is_some();
    if let Some(handle) = prev {
        handle.abort();
        tracing::info!("library watcher stopped for {}", directory);
    }
    existed
}

/// Lanza el watcher de auto-rescan: cada LIBRARY_WATCH_POLL_INTERVAL compara la
/// firma del árbol de audio; si cambió desde el último scan, re-ejecuta el scan
/// real (mismos filtros) y emite el progreso por el canal estándar. Un watcher
/// previo del mismo directorio se cancela.
fn spawn_library_watcher(
    app_handle: tauri::AppHandle,
    directory: String,
    recursive: bool,
    min_size_bytes: Option<i64>,
) {
    let key = watcher_key(&directory);

    {
        let mut watchers = library_watchers()
            .lock()
            .expect("library watchers mutex poisoned");
        if let Some(prev) = watchers.remove(&key) {
            prev.abort();
        }
    }

    let handle = tokio::spawn(async move {
        let mut last_sig = tokio::task::spawn_blocking({
            let dir = directory.clone();
            move || audio_tree_signature(std::path::Path::new(&dir), recursive)
        })
        .await
        .unwrap_or((0, 0));

        loop {
            tokio::time::sleep(LIBRARY_WATCH_POLL_INTERVAL).await;

            let sig = tokio::task::spawn_blocking({
                let dir = directory.clone();
                move || audio_tree_signature(std::path::Path::new(&dir), recursive)
            })
            .await;
            let Ok(sig) = sig else {
                break; // watcher cancelado o runtime en apagado
            };
            if sig == last_sig {
                continue;
            }
            last_sig = sig;

            // El árbol cambió: re-scan real con los mismos filtros del scan original.
            let min_size_str = min_size_bytes.map(|v| v.to_string());
            let mut args = vec!["scan"];
            if !recursive {
                args.push("--no-recursive");
            }
            if let Some(ref m) = min_size_str {
                args.push("--min-size-bytes");
                args.push(m);
            }
            args.push("--");
            args.push(directory.as_str());

            let scan_id = uuid::Uuid::new_v4().to_string();
            emit_progress(&app_handle, ProgressEvent::new("scan", &scan_id));
            let result = run_bridge::<serde_json::Value>("scanner_bridge.py", &args).await;
            match &result {
                Ok(r) if r.success => {
                    let total = r
                        .data
                        .as_ref()
                        .and_then(|d| d.get("total_files"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    tracing::info!(
                        "library watcher: auto-rescan of {} found {} files",
                        directory,
                        total
                    );
                    emit_progress(
                        &app_handle,
                        ProgressEvent::new("scan", &scan_id)
                            .completed(&format!("Auto-rescan: {} files", total)),
                    );
                }
                Ok(r) => {
                    emit_progress(
                        &app_handle,
                        ProgressEvent::new("scan", &scan_id)
                            .failed(r.error.as_deref().unwrap_or("Unknown error")),
                    );
                }
                Err(e) => {
                    emit_progress(&app_handle, ProgressEvent::new("scan", &scan_id).failed(e));
                }
            }
        }
    });

    library_watchers()
        .lock()
        .expect("library watchers mutex poisoned")
        .insert(key, handle);
}

/// FE-6: detiene el watcher de auto-rescan de una ruta de biblioteca
/// (se invoca al quitar la ruta desde la UI).
#[tauri::command]
pub fn stop_library_watcher_command(directory: String) -> Result<bool, String> {
    Ok(stop_library_watcher(&directory))
}

/// Scan local library with progress events
///
/// Opciones del diálogo «Add Local Library Path» (AccountsView):
/// - `watch_for_changes`: tras un scan exitoso lanza un watcher de sondeo que
///   re-escanea el directorio cuando cambia el árbol de audio (auto-rescan).
///   Un scan posterior con watch desactivado detiene el watcher.
/// - `skip_small_files`: pasa `--min-size-bytes` al scanner bridge para que
///   ignore archivos por debajo de 1 MB (SCAN_SKIP_SMALL_FILES_MIN_BYTES).
#[tauri::command]
pub async fn scan_local_library_with_progress(
    app_handle: tauri::AppHandle,
    directory: String,
    recursive: Option<bool>,
    watch_for_changes: Option<bool>,
    skip_small_files: Option<bool>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let scan_id = uuid::Uuid::new_v4().to_string();

    // Emit start event
    emit_progress(&app_handle, ProgressEvent::new("scan", &scan_id));

    // Run the actual scan
    let mut args = vec!["scan"];
    if recursive == Some(false) {
        args.push("--no-recursive");
    }

    // FE-6: «Skip files under 1 MB» — el filtro real vive en scanner_bridge.py.
    let min_bytes = if skip_small_files == Some(true) {
        Some(SCAN_SKIP_SMALL_FILES_MIN_BYTES.to_string())
    } else {
        None
    };
    if let Some(ref mb) = min_bytes {
        args.push("--min-size-bytes");
        args.push(mb.as_str());
    }

    args.push("--");
    args.push(&directory);

    let result = run_bridge::<serde_json::Value>("scanner_bridge.py", &args).await;

    // Emit completion event
    match &result {
        Ok(r) if r.success => {
            let total = r
                .data
                .as_ref()
                .and_then(|d| d.get("total_files"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            emit_progress(
                &app_handle,
                ProgressEvent::new("scan", &scan_id).completed(&format!("Scanned {} files", total)),
            );
        }
        Ok(r) => {
            emit_progress(
                &app_handle,
                ProgressEvent::new("scan", &scan_id)
                    .failed(r.error.as_deref().unwrap_or("Unknown error")),
            );
        }
        Err(e) => {
            emit_progress(&app_handle, ProgressEvent::new("scan", &scan_id).failed(e));
        }
    }

    // Watcher de auto-rescan (solo tras un scan exitoso).
    if watch_for_changes == Some(true) {
        if let Ok(r) = &result {
            if r.success {
                spawn_library_watcher(
                    app_handle,
                    directory,
                    recursive != Some(false),
                    if skip_small_files == Some(true) {
                        Some(SCAN_SKIP_SMALL_FILES_MIN_BYTES)
                    } else {
                        None
                    },
                );
            }
        }
    } else {
        // Scan con watch desactivado: no dejar watchers huérfanos.
        stop_library_watcher(&directory);
    }

    result
}

/// Batch enrich track metadata with progress
#[tauri::command]
pub async fn batch_enrich_metadata(
    app_handle: tauri::AppHandle,
    tracks: Vec<serde_json::Value>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    use tauri::Manager;
    let state = app_handle.try_state::<crate::AppState>();
    let batch_id = uuid::Uuid::new_v4().to_string();
    let total = tracks.len() as u64;

    emit_progress(&app_handle, ProgressEvent::new("enrich", &batch_id));

    let mut results = Vec::new();
    let mut enriched = 0u64;

    for (i, track) in tracks.iter().enumerate() {
        let (title, artist, isrc): (String, String, Option<String>) = if let Some(id) =
            track.as_i64().or_else(|| track.as_u64().map(|v| v as i64))
        {
            if let Some(ref state) = state {
                match sqlx::query_as::<_, (Option<String>, Option<String>, Option<String>)>(
                        r#"SELECT t.title, t.isrc,
                                  COALESCE((
                                      SELECT a.name
                                      FROM track_artists ta
                                      JOIN artists a ON ta.artist_id = a.id
                                      WHERE ta.track_id = t.id
                                      ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, ta.artist_id
                                      LIMIT 1
                                  ), '') as artist_name
                           FROM tracks t
                           WHERE t.id = $1"#,
                    )
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await
                    {
                        Ok(Some((t, i, a))) => (t.unwrap_or_default(), a.unwrap_or_default(), i),
                        Ok(None) => (String::new(), String::new(), None),
                        Err(e) => {
                            tracing::error!("Failed to fetch track {} for metadata enrichment: {}", id, e);
                            (String::new(), String::new(), None)
                        }
                    }
            } else {
                (String::new(), String::new(), None)
            }
        } else {
            let title = track
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let artist = track
                .get("artist")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let isrc = track
                .get("isrc")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            (title, artist, isrc)
        };

        if title.trim().is_empty() && artist.trim().is_empty() {
            results.push(serde_json::json!({
                "title": title,
                "artist": artist,
                "enriched": false
            }));
            continue;
        }

        emit_progress(
            &app_handle,
            ProgressEvent::new("enrich", &batch_id).progress(
                i as u64,
                total,
                &format!("Enriching: {} - {}", artist, title),
            ),
        );

        let mut args: Vec<&str> = vec!["enrich", &title, &artist];
        if let Some(ref i) = isrc {
            if !i.trim().is_empty() {
                args.push("--isrc");
                args.push(i.as_str());
            }
        }

        let result = run_bridge::<serde_json::Value>("metadata_bridge.py", &args).await;

        match result {
            Ok(r) if r.success => {
                enriched += 1;
                results.push(serde_json::json!({
                    "title": title,
                    "artist": artist,
                    "enriched": true,
                    "data": r.data
                }));
            }
            _ => {
                results.push(serde_json::json!({
                    "title": title,
                    "artist": artist,
                    "enriched": false
                }));
            }
        }
    }

    emit_progress(
        &app_handle,
        ProgressEvent::new("enrich", &batch_id)
            .completed(&format!("Enriched {} of {} tracks", enriched, total)),
    );

    let failed = total.saturating_sub(enriched);

    Ok(crate::bridges::BridgeEnvelope::<serde_json::Value> {
        success: true,
        data: Some(serde_json::json!({
            "batch_id": batch_id,
            "total": total,
            "enriched": enriched,
            "failed": failed,
            "skipped": 0,
            "results": results
        })),
        error: None,
    })
}

// ==============================================
// PLAYLIST COMMANDS
// ==============================================

/// Permitted file extensions for reading local playlists via playlist_bridge.py.
pub const ALLOWED_PLAYLIST_READ_EXTENSIONS: &[&str] = &["json", "m3u", "m3u8"];

/// Maximum allowed file size for local playlist reads (10 MB).
pub const MAX_PLAYLIST_FILE_SIZE_BYTES: u64 = 10 * 1024 * 1024;

/// Returns the default set of allowed base directories for reading local playlist files.
/// Confined to the user's Music/Audio, Downloads, Documents, and app data directories.
pub fn get_allowed_playlist_read_directories() -> Vec<std::path::PathBuf> {
    let mut bases = Vec::new();

    if let Some(audio) = dirs::audio_dir() {
        if let Ok(canon) = std::fs::canonicalize(&audio) {
            bases.push(canon);
        }
        bases.push(audio);
    }

    if let Some(home) = dirs::home_dir() {
        let music = home.join("Music");
        if let Ok(canon) = std::fs::canonicalize(&music) {
            bases.push(canon);
        }
        bases.push(music);
    }

    if let Some(download) = dirs::download_dir() {
        if let Ok(canon) = std::fs::canonicalize(&download) {
            bases.push(canon);
        }
        bases.push(download);
    }

    if let Some(doc) = dirs::document_dir() {
        if let Ok(canon) = std::fs::canonicalize(&doc) {
            bases.push(canon);
        }
        bases.push(doc);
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

/// Returns allowed playlist read directories including configured library roots from the database.
async fn get_allowed_playlist_read_directories_with_db(
    db: &sqlx::SqlitePool,
) -> Vec<std::path::PathBuf> {
    let mut bases = get_allowed_playlist_read_directories();

    if let Ok(effective) = crate::commands::settings::resolve_effective_download_paths(db).await {
        let root = std::path::PathBuf::from(effective.library_root.trim());
        if root.is_absolute() && !is_protected_system_path(&root) {
            if let Ok(canon) = std::fs::canonicalize(&root) {
                bases.push(canon);
            }
            bases.push(root);
        }
    }

    if let Ok(roots) = crate::commands::library_roots::perform_list_library_roots(db, None).await {
        for entry in roots {
            let root = std::path::PathBuf::from(entry.path.trim());
            if root.is_absolute() && !is_protected_system_path(&root) {
                if let Ok(canon) = std::fs::canonicalize(&root) {
                    bases.push(canon);
                }
                bases.push(root);
            }
        }
    }

    bases.sort();
    bases.dedup();
    bases
}

/// Validates that a playlist file path conforms to sandbox confinement, path traversal
/// restrictions, hidden-file rejection, file extension whitelisting (.json/.m3u/.m3u8),
/// symlink canonicalization, existence, and size bounds (max 10 MB).
pub fn validate_safe_playlist_read_path_with_bases(
    path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    // 1. Must be an absolute path
    if !path.is_absolute() {
        return Err("Access denied: the playlist path must be absolute".to_string());
    }

    // 2. Reject path traversal sequences (.. or ParentDir) with either separator
    for component in path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err("Access denied: the playlist path can't contain '..'".to_string());
        }
    }
    if path
        .to_string_lossy()
        .split(['/', '\\'])
        .any(|segment| segment == "..")
    {
        return Err("Access denied: the playlist path can't contain '..'".to_string());
    }

    // 3. Reject protected system and credential folders
    if is_protected_system_path(path) {
        return Err("Access denied: this is a protected system folder".to_string());
    }

    // 4. Reject hidden files
    let file_name = path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or_else(|| "Access denied: invalid playlist file name".to_string())?;

    if file_name.starts_with('.') {
        return Err("Access denied: hidden or configuration files can't be read".to_string());
    }

    // 5. Strict extension check: .json, .m3u, or .m3u8 (case-insensitive)
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());

    let ext_str = match &ext {
        Some(e) => e.as_str(),
        None => {
            return Err(
                "Access denied: the playlist file must be .json, .m3u, or .m3u8".to_string(),
            );
        }
    };

    if !ALLOWED_PLAYLIST_READ_EXTENSIONS.contains(&ext_str) {
        return Err(format!(
            "Access denied: '.{}' files can't be read as playlists. Allowed: {}",
            ext_str,
            ALLOWED_PLAYLIST_READ_EXTENSIONS.join(", ")
        ));
    }

    // 6. Check existence
    if !path.exists() {
        return Err(format!(
            "The playlist file doesn't exist: {}",
            path.display()
        ));
    }

    // 7. Check size limit before canonicalization/reading (10 MB limit)
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Couldn't read the file {}: {}", path.display(), e))?;

    if meta.len() > MAX_PLAYLIST_FILE_SIZE_BYTES {
        return Err(format!(
            "Access denied: the playlist file exceeds the 10 MB limit ({} bytes)",
            meta.len()
        ));
    }

    // 8. Canonicalize symlinks and recheck target metadata, hidden name, extension, and system paths
    let canonical_path = std::fs::canonicalize(path).map_err(|e| {
        format!(
            "Could not resolve the playlist file {}: {}",
            path.display(),
            e
        )
    })?;

    let target_meta = std::fs::metadata(&canonical_path).map_err(|e| {
        format!(
            "Could not inspect resolved playlist file {}: {}",
            canonical_path.display(),
            e
        )
    })?;

    if !target_meta.is_file() {
        return Err("Access denied: the playlist path must point to a regular file".to_string());
    }

    if target_meta.len() > MAX_PLAYLIST_FILE_SIZE_BYTES {
        return Err(format!(
            "Access denied: the playlist file exceeds the 10 MB limit ({} bytes)",
            target_meta.len()
        ));
    }

    let canonical_name = canonical_path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or_else(|| "Access denied: invalid resolved playlist file name".to_string())?;
    if canonical_name.starts_with('.') {
        return Err("Access denied: hidden or configuration files can't be read".to_string());
    }

    let canonical_ext = canonical_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());
    match canonical_ext.as_deref() {
        Some(e) if ALLOWED_PLAYLIST_READ_EXTENSIONS.contains(&e) => {}
        _ => {
            return Err(
                "Access denied: resolved playlist file must be .json, .m3u, or .m3u8".to_string(),
            );
        }
    }

    if is_protected_system_path(&canonical_path) {
        return Err("Access denied: this is a protected system folder".to_string());
    }

    // 9. Verify containment within allowed base directories
    if allowed_bases.is_empty() {
        return Err("Access denied: no allowed playlist directories are defined".to_string());
    }

    let mut canonical_allowed_bases = Vec::new();
    for b in allowed_bases {
        if is_protected_system_path(b) {
            continue;
        }
        if let Ok(c) = std::fs::canonicalize(b) {
            if !is_protected_system_path(&c) {
                canonical_allowed_bases.push(c);
            }
        }
        canonical_allowed_bases.push(b.clone());
    }

    if !canonical_allowed_bases
        .iter()
        .any(|base| canonical_path.starts_with(base))
    {
        return Err(
            "Access denied: the playlist file is outside the allowed directories".to_string(),
        );
    }

    Ok(canonical_path)
}

/// Helper to validate a playlist read path against default allowed directories.
pub fn validate_safe_playlist_read_path(
    path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let allowed_bases = get_allowed_playlist_read_directories();
    validate_safe_playlist_read_path_with_bases(path, &allowed_bases)
}

/// Returns true when a local `playlist_id` looks like a filesystem path rather than a
/// SQLite playlist ID or name (contains path separators or ends in a playlist extension).
fn looks_like_playlist_file_path(value: &str) -> bool {
    if value.contains('/') || value.contains('\\') {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    ALLOWED_PLAYLIST_READ_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(&format!(".{ext}")))
}

/// Rejects empty or leading-dash positional arguments to prevent CLI flag injection.
fn validate_bridge_positional_arg<'a>(arg: &'a str, label: &str) -> Result<&'a str, String> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return Err(format!("Access denied: {label} cannot be empty"));
    }
    if trimmed.starts_with('-') {
        return Err(format!("Access denied: {label} cannot start with '-'"));
    }
    Ok(trimmed)
}

/// Validates and (when targeting a local file path) canonicalizes the `playlist_id` argument
/// before passing it to `playlist_bridge.py`.
pub fn resolve_playlist_bridge_id_with_bases(
    service: &str,
    playlist_id: &str,
    allowed_bases: &[std::path::PathBuf],
) -> Result<(String, String), String> {
    let clean_service = validate_bridge_positional_arg(service, "service")?;
    let clean_id = validate_bridge_positional_arg(playlist_id, "playlist_id")?;

    let is_local_service = matches!(
        clean_service.to_ascii_lowercase().as_str(),
        "local" | "file" | "library"
    );

    if is_local_service && looks_like_playlist_file_path(clean_id) {
        let canonical = validate_safe_playlist_read_path_with_bases(
            std::path::Path::new(clean_id),
            allowed_bases,
        )?;
        Ok((
            clean_service.to_string(),
            canonical.to_string_lossy().into_owned(),
        ))
    } else {
        Ok((clean_service.to_string(), clean_id.to_string()))
    }
}

/// Get tracks from a remote playlist via bridge
#[tauri::command]
pub async fn fetch_remote_playlist_tracks(
    state: State<'_, AppState>,
    service: String,
    playlist_id: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let allowed_bases = get_allowed_playlist_read_directories_with_db(&state.db).await;
    let (clean_service, resolved_id) =
        resolve_playlist_bridge_id_with_bases(&service, &playlist_id, &allowed_bases)?;
    run_bridge::<serde_json::Value>("playlist_bridge.py", &["get", &clean_service, &resolved_id])
        .await
}

/// Export playlist to JSON or M3U format
#[tauri::command]
pub async fn export_playlist(
    state: State<'_, AppState>,
    service: String,
    playlist_id: String,
    format: Option<String>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let allowed_bases = get_allowed_playlist_read_directories_with_db(&state.db).await;
    let (clean_service, resolved_id) =
        resolve_playlist_bridge_id_with_bases(&service, &playlist_id, &allowed_bases)?;
    let format_arg = validate_bridge_positional_arg(format.as_deref().unwrap_or("json"), "format")?;
    run_bridge::<serde_json::Value>(
        "playlist_bridge.py",
        &[
            "export",
            &clean_service,
            &resolved_id,
            "--format",
            format_arg,
        ],
    )
    .await
}

/// Classify the entries of a playlist file by ISRC availability for a transfer to
/// `target_service` (`playlist_bridge.py match`).
/// The target service catalog is NOT queried: the bridge only reports which entries
/// carry an ISRC. Real ISRC matching against the local library lives in
/// `commands::playlists::match_entry_to_track`.
#[tauri::command]
pub async fn match_playlist_to_service(
    state: State<'_, AppState>,
    playlist_file: String,
    target_service: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let clean_file = validate_bridge_positional_arg(&playlist_file, "playlist_file")?;
    let clean_target = validate_bridge_positional_arg(&target_service, "target_service")?;
    let allowed_bases = get_allowed_playlist_read_directories_with_db(&state.db).await;
    let canonical = validate_safe_playlist_read_path_with_bases(
        std::path::Path::new(clean_file),
        &allowed_bases,
    )?;
    let canonical_str = canonical.to_string_lossy().into_owned();
    run_bridge::<serde_json::Value>(
        "playlist_bridge.py",
        &["match", &canonical_str, clean_target],
    )
    .await
}

// ==============================================
// DEPENDENCY MANAGEMENT COMMANDS
// ==============================================

pub const ALLOWED_TOOLS: &[&str] = &["ffmpeg", "fpcalc"];

/// Validates that a tool name is in the allowed whitelist and returns the normalized name.
pub fn validate_tool(tool: &str) -> Result<String, String> {
    let normalized_tool = tool.trim().to_lowercase();
    if !ALLOWED_TOOLS.contains(&normalized_tool.as_str()) {
        return Err(format!(
            "Herramienta no autorizada: '{}'. Herramientas permitidas: {:?}",
            tool, ALLOWED_TOOLS
        ));
    }
    Ok(normalized_tool)
}

/// Check status of all external dependencies (FFmpeg, fpcalc)
#[tauri::command]
pub async fn check_dependencies(
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    run_bridge::<serde_json::Value>("dependency_manager.py", &["check"]).await
}

/// Install a specific dependency (auto-download)
#[tauri::command]
pub async fn install_dependency(
    tool: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let normalized_tool = validate_tool(&tool)?;
    tracing::info!("Installing dependency: {}", normalized_tool);
    run_bridge::<serde_json::Value>("dependency_manager.py", &["install", &normalized_tool]).await
}

/// Install all missing dependencies
#[tauri::command]
pub async fn install_all_dependencies(
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("Installing all missing dependencies");
    run_bridge::<serde_json::Value>("dependency_manager.py", &["install-all"]).await
}

/// Ensure a dependency is available, installing if needed
#[tauri::command]
pub async fn ensure_dependency(
    tool: String,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    let normalized_tool = validate_tool(&tool)?;

    // First check
    let check_result = run_bridge::<serde_json::Value>("dependency_manager.py", &["check"]).await?;

    if let Some(data) = &check_result.data {
        if let Some(tools) = data.get("tools") {
            if let Some(tool_info) = tools.get(&normalized_tool) {
                if tool_info
                    .get("available")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    return Ok(crate::bridges::BridgeEnvelope::<serde_json::Value> {
                        success: true,
                        data: Some(serde_json::json!({
                            "status": "already_available",
                            "path": tool_info.get("path")
                        })),
                        error: None,
                    });
                }
            }
        }
    }

    // Not available, install it
    tracing::info!(
        "Dependency {} not found, auto-installing...",
        normalized_tool
    );
    run_bridge::<serde_json::Value>("dependency_manager.py", &["install", &normalized_tool]).await
}

// ==============================================
// FILE EXPORT COMMAND
// ==============================================

/// Write UTF-8 text content to an arbitrary path chosen by the user.
///
/// The webview has no filesystem scope by design, so frontend export flows
/// (lyrics `.lrc`/`.txt`/`.ttml`, metadata JSON) resolve the destination
/// through the dialog plugin and persist the payload through this command.
///
/// Allowed file extensions for export operations (safe text/metadata formats)
pub const ALLOWED_WRITE_EXTENSIONS: &[&str] =
    &["txt", "json", "csv", "m3u", "m3u8", "log", "lrc", "ttml"];

/// Returns the set of allowed base directories for export persistence.
/// Strictly confined to the user's Downloads, Documents, and app data directory.
pub fn get_allowed_write_directories() -> Vec<std::path::PathBuf> {
    let mut bases = Vec::new();

    if let Some(download) = dirs::download_dir() {
        if let Ok(canon) = std::fs::canonicalize(&download) {
            bases.push(canon);
        }
        bases.push(download);
    }

    if let Some(doc) = dirs::document_dir() {
        if let Ok(canon) = std::fs::canonicalize(&doc) {
            bases.push(canon);
        }
        bases.push(doc);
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

/// Carpetas del sistema y de credenciales donde nunca se escribe un export.
pub use super::path_confinement::is_protected_system_path;

fn disallowed_write_extension_error(ext: &str) -> String {
    format!(
        "Access denied: '.{}' files aren't allowed. Allowed: {}",
        ext,
        ALLOWED_WRITE_EXTENSIONS.join(", ")
    )
}

/// Validates that a target path conforms to sandbox confinement, path traversal
/// restrictions, and file extension whitelisting.
pub fn validate_safe_write_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let policy = super::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_WRITE_EXTENSIONS,
        missing_extension_error: "Access denied: the file needs an allowed extension",
        disallowed_extension_error: disallowed_write_extension_error,
        check_protected_system_paths: true,
    };
    super::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

/// Helper to validate a target path against the system's allowed base directories.
pub fn validate_safe_write_path(
    target_path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let allowed_bases = get_allowed_write_directories();
    validate_safe_write_path_with_bases(target_path, &allowed_bases)
}

fn build_file_dialog<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    options: Option<crate::services::dialog_grants::DialogPathOptions>,
) -> tauri_plugin_dialog::FileDialogBuilder<R> {
    use tauri_plugin_dialog::DialogExt;
    let mut builder = app.dialog().file();
    if let Some(opts) = options {
        if let Some(title) = opts.title.filter(|t| !t.trim().is_empty()) {
            builder = builder.set_title(title);
        }
        if let Some(default_path) = opts.default_path.filter(|p| !p.trim().is_empty()) {
            let p = std::path::Path::new(&default_path);
            if let Some(parent) = p
                .parent()
                .filter(|d| !d.as_os_str().is_empty() && d.exists())
            {
                builder = builder.set_directory(parent);
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    builder = builder.set_file_name(name);
                }
            } else {
                builder = builder.set_file_name(default_path);
            }
        }
        if let Some(filters) = opts.filters {
            for filter in filters {
                let ext_refs: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                if !ext_refs.is_empty() {
                    builder = builder.add_filter(&filter.name, &ext_refs);
                }
            }
        }
    }
    builder
}

/// Opens the native OS save-file dialog from the backend and issues a
/// single-use short-lived `Write` grant for the chosen path.
#[tauri::command]
pub async fn pick_save_file_path(
    app: tauri::AppHandle,
    grants: tauri::State<'_, crate::services::dialog_grants::DialogGrantState>,
    options: Option<crate::services::dialog_grants::DialogPathOptions>,
) -> Result<Option<crate::services::dialog_grants::DialogPathSelection>, String> {
    let builder = build_file_dialog(&app, options);
    let (tx, rx) = tokio::sync::oneshot::channel();
    builder.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx
        .await
        .map_err(|_| "The native save dialog closed unexpectedly".to_string())?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path_buf = file_path
        .into_path()
        .map_err(|e| format!("Could not resolve the selected file path: {}", e))?;
    let selection = grants.issue_file_grant(
        &path_buf,
        crate::services::dialog_grants::DialogGrantOp::Write,
    )?;
    Ok(Some(selection))
}

/// Opens the native OS open-file dialog from the backend and issues a
/// single-use short-lived `Read` grant for the chosen file.
#[tauri::command]
pub async fn pick_open_file_path(
    app: tauri::AppHandle,
    grants: tauri::State<'_, crate::services::dialog_grants::DialogGrantState>,
    options: Option<crate::services::dialog_grants::DialogPathOptions>,
) -> Result<Option<crate::services::dialog_grants::DialogPathSelection>, String> {
    let builder = build_file_dialog(&app, options);
    let (tx, rx) = tokio::sync::oneshot::channel();
    builder.pick_file(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx
        .await
        .map_err(|_| "The native open dialog closed unexpectedly".to_string())?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path_buf = file_path
        .into_path()
        .map_err(|e| format!("Could not resolve the selected file path: {}", e))?;
    let selection = grants.issue_file_grant(
        &path_buf,
        crate::services::dialog_grants::DialogGrantOp::Read,
    )?;
    Ok(Some(selection))
}

/// Opens the native OS folder picker from the backend and issues a short-lived
/// `Write` directory grant for batch exports (e.g. multi-file lyrics export).
#[tauri::command]
pub async fn pick_export_directory_path(
    app: tauri::AppHandle,
    grants: tauri::State<'_, crate::services::dialog_grants::DialogGrantState>,
    options: Option<crate::services::dialog_grants::DialogPathOptions>,
) -> Result<Option<crate::services::dialog_grants::DialogPathSelection>, String> {
    let builder = build_file_dialog(&app, options);
    let (tx, rx) = tokio::sync::oneshot::channel();
    builder.pick_folder(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx
        .await
        .map_err(|_| "The native folder dialog closed unexpectedly".to_string())?;
    let Some(folder_path) = picked else {
        return Ok(None);
    };
    let path_buf = folder_path
        .into_path()
        .map_err(|e| format!("Could not resolve the selected folder path: {}", e))?;
    let selection = grants.issue_directory_grant(
        &path_buf,
        crate::services::dialog_grants::DialogGrantOp::Write,
    )?;
    Ok(Some(selection))
}

/// Write UTF-8 text content to a destination path chosen by the user.
///
/// The webview has no filesystem scope by design, so frontend export flows
/// (lyrics `.lrc`/`.txt`/`.ttml`, metadata JSON, diagnostic reports) obtain a
/// backend-issued dialog grant via `pick_save_file_path` /
/// `pick_export_directory_path` and persist the payload through this command.
/// Without a grant token, writes are confined strictly to default allowed user
/// directories (`get_allowed_write_directories`).
///
/// Security mitigations (TASK-87 / SEC-003):
/// - Confinement: Default allowed user directories or a matching backend dialog grant.
/// - Path traversal: Rejects relative paths and any '..' components.
/// - Whitelisting: Only permitted text/metadata extensions (.txt, .json, .csv, .m3u, .m3u8, .log, .lrc, .ttml).
/// - Symlinks: Overwriting symlinks or symlink directory traversal is blocked, and protected system folders are enforced both before and after canonicalization.
///
/// Returns the byte count written on success.
#[tauri::command]
pub async fn write_text_file(
    grants: tauri::State<'_, crate::services::dialog_grants::DialogGrantState>,
    path: String,
    contents: String,
    grant_token: Option<String>,
) -> Result<u64, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("The destination path is empty".to_string());
    }
    if contents.is_empty() {
        return Err("Nothing to export: the content is empty".to_string());
    }

    let target_path = std::path::Path::new(trimmed);
    let bases = grants.resolve_allowed_bases(
        target_path,
        grant_token.as_deref(),
        crate::services::dialog_grants::DialogGrantOp::Write,
        get_allowed_write_directories,
    )?;
    let safe_target = validate_safe_write_path_with_bases(target_path, &bases)?;

    let bytes = contents.len() as u64;
    tokio::fs::write(&safe_target, contents)
        .await
        .map_err(|e| format!("Could not write {}: {}", safe_target.display(), e))?;

    tracing::info!(
        "write_text_file: {} bytes written to {}",
        bytes,
        safe_target.display()
    );
    Ok(bytes)
}

#[cfg(test)]
mod library_watch_tests {
    use super::*;

    #[test]
    fn test_audio_tree_signature_detects_changes() {
        let dir = std::env::temp_dir().join(format!(
            "syncify_watch_sig_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Directorio vacío.
        let empty = audio_tree_signature(&dir, true);
        assert_eq!(empty, (0, 0));

        // Añadir un archivo de audio cambia la firma y el conteo.
        std::fs::write(dir.join("song.mp3"), b"data").unwrap();
        let with_one = audio_tree_signature(&dir, true);
        assert_ne!(with_one, empty);
        assert_eq!(with_one.1, 1);

        // Los archivos que no son de audio no cuentan.
        std::fs::write(dir.join("notes.txt"), b"data").unwrap();
        assert_eq!(audio_tree_signature(&dir, true), with_one);

        // Renombrar un archivo de audio cambia la firma (mismo conteo).
        std::fs::rename(dir.join("song.mp3"), dir.join("renamed.flac")).unwrap();
        let renamed = audio_tree_signature(&dir, true);
        assert_ne!(renamed, with_one);
        assert_eq!(renamed.1, 1);

        // En modo no recursivo, un subdirectorio no afecta la firma.
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("deep.ogg"), b"data").unwrap();
        assert_eq!(audio_tree_signature(&dir, false), renamed);
        assert_ne!(audio_tree_signature(&dir, true), renamed);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod playlist_read_path_tests {
    use super::*;

    fn unique_test_dir(prefix: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncify_{}_{}_{}",
            prefix,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn accepts_valid_playlist_extensions_inside_allowed_base() {
        let base = unique_test_dir("pl_valid");
        let sub = base.join("nested");
        std::fs::create_dir_all(&sub).unwrap();

        for name in [
            "list.json",
            "list.m3u",
            "list.m3u8",
            "UPPER.JSON",
            "UPPER.M3U",
            "UPPER.M3U8",
        ] {
            let file = sub.join(name);
            std::fs::write(&file, b"#EXTM3U\n").unwrap();
            let resolved =
                validate_safe_playlist_read_path_with_bases(&file, std::slice::from_ref(&base))
                    .unwrap_or_else(|e| panic!("expected {name} to succeed, got: {e}"));
            assert_eq!(resolved, std::fs::canonicalize(&file).unwrap());
        }

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn rejects_outside_root_path() {
        let allowed = unique_test_dir("pl_allowed");
        let outside = unique_test_dir("pl_outside");
        let secret = outside.join("secret.m3u");
        std::fs::write(&secret, b"#EXTM3U\n").unwrap();

        let err =
            validate_safe_playlist_read_path_with_bases(&secret, std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(err.contains("Access denied"), "unexpected error: {err}");

        std::fs::remove_dir_all(&allowed).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn rejects_relative_and_parent_traversal_paths() {
        let allowed = unique_test_dir("pl_trav");
        let file = allowed.join("ok.m3u");
        std::fs::write(&file, b"#EXTM3U\n").unwrap();

        let rel_err = validate_safe_playlist_read_path_with_bases(
            std::path::Path::new("ok.m3u"),
            std::slice::from_ref(&allowed),
        )
        .unwrap_err();
        assert!(rel_err.contains("absolute"), "unexpected error: {rel_err}");

        let trav = allowed.join("sub").join("..").join("ok.m3u");
        let trav_err =
            validate_safe_playlist_read_path_with_bases(&trav, std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(trav_err.contains(".."), "unexpected error: {trav_err}");

        std::fs::remove_dir_all(&allowed).unwrap();
    }

    #[test]
    fn rejects_hidden_files_and_disallowed_extensions() {
        let allowed = unique_test_dir("pl_hidden_ext");

        let hidden = allowed.join(".hidden_canary.m3u");
        std::fs::write(&hidden, b"#EXTM3U\n").unwrap();
        let hidden_err =
            validate_safe_playlist_read_path_with_bases(&hidden, std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(
            hidden_err.contains("hidden"),
            "unexpected error: {hidden_err}"
        );

        let bad_ext = allowed.join("config.conf");
        std::fs::write(&bad_ext, b"{}").unwrap();
        let ext_err =
            validate_safe_playlist_read_path_with_bases(&bad_ext, std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(
            ext_err.contains("Access denied"),
            "unexpected error: {ext_err}"
        );

        let no_ext = allowed.join("README");
        std::fs::write(&no_ext, b"hello").unwrap();
        let no_ext_err =
            validate_safe_playlist_read_path_with_bases(&no_ext, std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(
            no_ext_err.contains("Access denied"),
            "unexpected error: {no_ext_err}"
        );

        std::fs::remove_dir_all(&allowed).unwrap();
    }

    #[test]
    fn rejects_oversized_playlist_file() {
        let allowed = unique_test_dir("pl_oversize");
        let big = allowed.join("huge.json");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_PLAYLIST_FILE_SIZE_BYTES + 1).unwrap();
        drop(f);

        let err = validate_safe_playlist_read_path_with_bases(&big, std::slice::from_ref(&allowed))
            .unwrap_err();
        assert!(err.contains("10 MB"), "unexpected error: {err}");

        std::fs::remove_dir_all(&allowed).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escaping_allowed_base_or_pointing_to_hidden_file() {
        use std::os::unix::fs::symlink;

        let allowed = unique_test_dir("pl_sym_allowed");
        let outside = unique_test_dir("pl_sym_outside");
        let outside_file = outside.join("outside.m3u");
        std::fs::write(&outside_file, b"#EXTM3U\n").unwrap();

        let escape_link = allowed.join("escape.m3u");
        symlink(&outside_file, &escape_link).unwrap();
        let err = validate_safe_playlist_read_path_with_bases(
            &escape_link,
            std::slice::from_ref(&allowed),
        )
        .unwrap_err();
        assert!(err.contains("Access denied"), "unexpected error: {err}");

        let hidden_inside = allowed.join(".secret.m3u");
        std::fs::write(&hidden_inside, b"#EXTM3U\n").unwrap();
        let hidden_link = allowed.join("alias.m3u");
        symlink(&hidden_inside, &hidden_link).unwrap();
        let hidden_err = validate_safe_playlist_read_path_with_bases(
            &hidden_link,
            std::slice::from_ref(&allowed),
        )
        .unwrap_err();
        assert!(
            hidden_err.contains("hidden"),
            "unexpected error: {hidden_err}"
        );

        std::fs::remove_dir_all(&allowed).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn resolve_playlist_bridge_id_preserves_remote_and_sqlite_ids_and_rejects_flags() {
        let allowed = unique_test_dir("pl_dispatch");
        let valid_file = allowed.join("mix.m3u");
        std::fs::write(&valid_file, b"#EXTM3U\n").unwrap();

        // Remote service playlist ID passes through unchanged
        let (svc, id) = resolve_playlist_bridge_id_with_bases(
            "spotify",
            "37i9dQZF1DXcBWIGoYBM5M",
            std::slice::from_ref(&allowed),
        )
        .unwrap();
        assert_eq!(svc, "spotify");
        assert_eq!(id, "37i9dQZF1DXcBWIGoYBM5M");

        // Local SQLite numeric ID and playlist name pass through unchanged
        let (_, num_id) =
            resolve_playlist_bridge_id_with_bases("local", "42", std::slice::from_ref(&allowed))
                .unwrap();
        assert_eq!(num_id, "42");

        let (_, name_id) = resolve_playlist_bridge_id_with_bases(
            "local",
            "Favorites",
            std::slice::from_ref(&allowed),
        )
        .unwrap();
        assert_eq!(name_id, "Favorites");

        // Valid local file path is canonicalized
        let (_, resolved_path) = resolve_playlist_bridge_id_with_bases(
            "local",
            &valid_file.to_string_lossy(),
            std::slice::from_ref(&allowed),
        )
        .unwrap();
        assert_eq!(
            std::path::PathBuf::from(resolved_path),
            std::fs::canonicalize(&valid_file).unwrap()
        );

        // Leading '-' flag injection is rejected
        let flag_err = resolve_playlist_bridge_id_with_bases(
            "local",
            "--format",
            std::slice::from_ref(&allowed),
        )
        .unwrap_err();
        assert!(flag_err.contains("'-'"), "unexpected error: {flag_err}");

        let svc_flag_err =
            resolve_playlist_bridge_id_with_bases("-local", "42", std::slice::from_ref(&allowed))
                .unwrap_err();
        assert!(
            svc_flag_err.contains("'-'"),
            "unexpected error: {svc_flag_err}"
        );

        std::fs::remove_dir_all(&allowed).unwrap();
    }
}
