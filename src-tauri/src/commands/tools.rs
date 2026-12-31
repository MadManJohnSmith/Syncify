use super::{ProgressEvent, AUDIO_FILE_EXTENSIONS};
use crate::db::DbPool;
use crate::AppState;
use serde::Deserialize;
use tauri::{Emitter, State};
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

#[derive(Debug, Deserialize)]
struct BatchIdentifyWorkerResponse {
    index: Option<usize>,
    success: bool,
    #[serde(default)]
    data: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<String>,
}

async fn batch_identify_audio_inner<F>(
    file_paths: &[String],
    python_cmd: &str,
    scripts_dir: &std::path::Path,
    project_root: &std::path::Path,
    script_path: &std::path::Path,
    per_track_timeout: std::time::Duration,
    mut on_progress: F,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String>
where
    F: FnMut(ProgressEvent),
{
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let batch_id = uuid::Uuid::new_v4().to_string();
    let total = file_paths.len() as u64;

    on_progress(ProgressEvent::new("acoustid", &batch_id));

    let mut results: Vec<serde_json::Value> = file_paths
        .iter()
        .enumerate()
        .map(|(index, file_path)| {
            serde_json::json!({
                "index": index,
                "file_path": file_path,
                "success": false,
                "matches": [],
                "error": serde_json::Value::Null
            })
        })
        .collect();

    let non_blank_tracks: Vec<(usize, String)> = file_paths
        .iter()
        .enumerate()
        .filter(|(_, path)| !path.trim().is_empty())
        .map(|(index, path)| (index, path.clone()))
        .collect();

    let mut identified = 0u64;

    if !non_blank_tracks.is_empty() {
        let mut cmd = crate::cmd_utils::create_python_tokio_command(python_cmd, Some(scripts_dir));
        cmd.arg(script_path);
        cmd.arg("identify-batch");
        cmd.current_dir(project_root);
        cmd.kill_on_drop(true);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        match cmd.spawn() {
            Ok(mut child) => {
                let child_stdin = child.stdin.take();
                let child_stdout = child.stdout.take();
                let child_stderr = child.stderr.take();

                let stderr_task = child_stderr.map(|mut stderr| {
                    tokio::spawn(async move {
                        let mut buf = String::new();
                        let _ = stderr.read_to_string(&mut buf).await;
                        buf
                    })
                });

                if let (Some(mut stdin), Some(stdout)) = (child_stdin, child_stdout) {
                    let expected_count = non_blank_tracks.len();
                    let writer_tracks = non_blank_tracks;

                    // Stream all track records concurrently so the Python worker can
                    // fingerprint across its bounded ThreadPoolExecutor while streaming
                    // completed NDJSON responses back to stdout.
                    let stdin_writer = tokio::spawn(async move {
                        for (index, file_path) in writer_tracks {
                            let payload = serde_json::json!({
                                "index": index,
                                "file_path": file_path,
                            });
                            let mut line = match serde_json::to_string(&payload) {
                                Ok(s) => s,
                                Err(e) => {
                                    tracing::warn!(
                                        "Failed to serialize batch identify payload for index {}: {}",
                                        index,
                                        e
                                    );
                                    continue;
                                }
                            };
                            line.push('\n');

                            let write_res = tokio::time::timeout(
                                crate::bridges::client::STDIN_WRITE_TIMEOUT,
                                async {
                                    stdin.write_all(line.as_bytes()).await?;
                                    stdin.flush().await
                                },
                            )
                            .await;

                            match write_res {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => {
                                    tracing::warn!(
                                        "fingerprint_bridge identify-batch stdin write failed at index {}: {}",
                                        index,
                                        e
                                    );
                                    break;
                                }
                                Err(_) => {
                                    tracing::warn!(
                                        "fingerprint_bridge identify-batch stdin write timed out at index {}",
                                        index
                                    );
                                    break;
                                }
                            }
                        }
                        // Dropping stdin signals EOF to the Python worker.
                        drop(stdin);
                    });

                    let mut stdout_lines = BufReader::new(stdout).lines();
                    let mut worker_aborted = false;
                    let mut completed_tracks = 0u64;
                    let mut seen_indices = std::collections::HashSet::with_capacity(expected_count);

                    for _ in 0..expected_count {
                        match tokio::time::timeout(per_track_timeout, stdout_lines.next_line())
                            .await
                        {
                            Ok(Ok(Some(response_line))) => {
                                match serde_json::from_str::<BatchIdentifyWorkerResponse>(
                                    response_line.trim(),
                                ) {
                                    Ok(resp) => {
                                        if let Some(resp_idx) = resp.index {
                                            if resp_idx < results.len()
                                                && seen_indices.insert(resp_idx)
                                            {
                                                if resp.success {
                                                    identified += 1;
                                                    let matches = resp
                                                        .data
                                                        .as_ref()
                                                        .and_then(|d| d.get("matches"))
                                                        .cloned()
                                                        .unwrap_or_else(|| serde_json::json!([]));
                                                    results[resp_idx] = serde_json::json!({
                                                        "index": resp_idx,
                                                        "file_path": file_paths[resp_idx],
                                                        "success": true,
                                                        "matches": matches,
                                                        "data": resp.data,
                                                        "error": serde_json::Value::Null
                                                    });
                                                } else {
                                                    if let Some(err_msg) = resp.error.as_deref() {
                                                        tracing::debug!(
                                                            "fingerprint_bridge identify-batch failed for track {}: {}",
                                                            resp_idx,
                                                            err_msg
                                                        );
                                                    }
                                                    results[resp_idx] = serde_json::json!({
                                                        "index": resp_idx,
                                                        "file_path": file_paths[resp_idx],
                                                        "success": false,
                                                        "matches": [],
                                                        "error": resp.error
                                                    });
                                                }
                                            } else {
                                                tracing::warn!(
                                                    "fingerprint_bridge identify-batch invalid or duplicate index: {}",
                                                    resp_idx
                                                );
                                            }
                                        } else {
                                            tracing::warn!(
                                                "fingerprint_bridge identify-batch response missing index"
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            "Failed to parse fingerprint_bridge identify-batch response: {}",
                                            e
                                        );
                                    }
                                }
                            }
                            Ok(Ok(None)) => {
                                tracing::warn!(
                                    "fingerprint_bridge identify-batch exited unexpectedly after {} of {} tracks",
                                    completed_tracks,
                                    expected_count
                                );
                                worker_aborted = true;
                                break;
                            }
                            Ok(Err(e)) => {
                                tracing::warn!(
                                    "fingerprint_bridge identify-batch stdout read error: {}",
                                    e
                                );
                                worker_aborted = true;
                                break;
                            }
                            Err(_) => {
                                tracing::warn!(
                                    "fingerprint_bridge identify-batch timed out after {:?} waiting for track {}",
                                    per_track_timeout,
                                    completed_tracks
                                );
                                worker_aborted = true;
                                break;
                            }
                        }

                        completed_tracks += 1;
                        on_progress(ProgressEvent::new("acoustid", &batch_id).progress(
                            completed_tracks,
                            total,
                            &format!("Identifying {}/{}", completed_tracks, total),
                        ));
                    }

                    if worker_aborted {
                        stdin_writer.abort();
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                    } else {
                        let _ = stdin_writer.await;
                        if tokio::time::timeout(METADATA_BATCH_SHUTDOWN_TIMEOUT, child.wait())
                            .await
                            .is_err()
                        {
                            tracing::warn!(
                                "fingerprint_bridge identify-batch did not exit cleanly after EOF; terminating"
                            );
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                        }
                    }
                } else {
                    tracing::error!(
                        "fingerprint_bridge identify-batch missing piped stdin/stdout handles"
                    );
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }

                if let Some(task) = stderr_task {
                    if let Ok(Ok(stderr_output)) =
                        tokio::time::timeout(METADATA_BATCH_SHUTDOWN_TIMEOUT, task).await
                    {
                        let trimmed = stderr_output.trim();
                        if !trimmed.is_empty() {
                            tracing::warn!(
                                "Bridge fingerprint_bridge.py identify-batch stderr: {}",
                                trimmed
                            );
                        }
                    }
                }
            }
            Err(e) => {
                tracing::error!(
                    "Failed to spawn fingerprint_bridge.py identify-batch worker: {}",
                    e
                );
            }
        }
    }

    on_progress(
        ProgressEvent::new("acoustid", &batch_id)
            .completed(&format!("Identified {} of {} tracks", identified, total)),
    );

    let failed = total.saturating_sub(identified);

    Ok(crate::bridges::BridgeEnvelope::<serde_json::Value> {
        success: true,
        data: Some(serde_json::json!({
            "batch_id": batch_id,
            "total": total,
            "identified": identified,
            "failed": failed,
            "results": results
        })),
        error: None,
    })
}

/// Batch identify audio files via a single streaming `fingerprint_bridge.py identify-batch` worker.
#[tauri::command]
pub async fn batch_identify_audio(
    app_handle: tauri::AppHandle,
    file_paths: Vec<String>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("batch_identify_audio: {} files", file_paths.len());
    let project_root = crate::commands::get_project_root();
    let python_cmd = crate::commands::get_python_executable();
    let scripts_dir = crate::cmd_utils::find_scripts_dir(&project_root);
    let script_path = scripts_dir.join("fingerprint_bridge.py");

    batch_identify_audio_inner(
        &file_paths,
        &python_cmd,
        &scripts_dir,
        &project_root,
        &script_path,
        crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT,
        |event| emit_progress(&app_handle, event),
    )
    .await
}

async fn find_audio_duplicates_inner<F>(
    script: &str,
    paths: &[String],
    inactivity_timeout: std::time::Duration,
    mut on_progress: F,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String>
where
    F: FnMut(ProgressEvent),
{
    let scan_id = uuid::Uuid::new_v4().to_string();
    on_progress(ProgressEvent::new("duplicates", &scan_id));

    let mut args = vec!["duplicates", "--stream", "--"];
    for path in paths {
        args.push(path.as_str());
    }

    let result = crate::bridges::BridgeClient::call_stream(
        script,
        &args,
        crate::bridges::CallOptions::with_timeout(inactivity_timeout),
        |frame| {
            if let crate::bridges::BridgeStreamFrame::Progress {
                current,
                total,
                message,
            } = frame
            {
                let msg = message
                    .as_deref()
                    .unwrap_or("Scanning for duplicate audio files...");
                on_progress(
                    ProgressEvent::new("duplicates", &scan_id).progress(*current, *total, msg),
                );
            }
        },
    )
    .await
    .map_err(|e| e.to_string());

    match &result {
        Ok(r) if r.success => {
            let scanned = r
                .data
                .as_ref()
                .and_then(|d| d.get("total_files_scanned"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let groups = r
                .data
                .as_ref()
                .and_then(|d| d.get("duplicate_groups"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            on_progress(
                ProgressEvent::new("duplicates", &scan_id).completed(&format!(
                    "Scanned {} files ({} duplicate groups)",
                    scanned, groups
                )),
            );
        }
        Ok(r) => {
            on_progress(
                ProgressEvent::new("duplicates", &scan_id)
                    .failed(r.error.as_deref().unwrap_or("Unknown error")),
            );
        }
        Err(e) => {
            on_progress(ProgressEvent::new("duplicates", &scan_id).failed(e));
        }
    }

    result
}

#[tauri::command]
pub async fn find_audio_duplicates(
    app_handle: tauri::AppHandle,
    paths: Vec<String>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    tracing::info!("find_audio_duplicates: {:?}", paths);

    find_audio_duplicates_inner(
        "fingerprint_bridge.py",
        &paths,
        crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT,
        |event| emit_progress(&app_handle, event),
    )
    .await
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
    for candidate in crate::cmd_utils::bundled_python_candidates(
        &project_root,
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

type AudioTreeSnapshot = std::collections::HashMap<std::path::PathBuf, (u64, u64)>;

#[derive(Debug, Default, PartialEq, Eq)]
struct AudioTreeDiff {
    changed_paths: Vec<std::path::PathBuf>,
    removed_paths: Vec<std::path::PathBuf>,
}

impl AudioTreeDiff {
    fn is_empty(&self) -> bool {
        self.changed_paths.is_empty() && self.removed_paths.is_empty()
    }
}

/// Instantánea barata del árbol de audio: mapa `ruta -> (tamaño, mtime_ns)`.
/// Detecta añadidos, borrados, renombres y modificaciones sin leer contenido.
fn audio_tree_snapshot(dir: &std::path::Path, recursive: bool) -> AudioTreeSnapshot {
    // Directorios que nunca forman parte de una biblioteca musical.
    const SKIP_DIRS: &[&str] = &[".git", "node_modules", "target"];

    fn walk(dir: &std::path::Path, recursive: bool, snapshot: &mut AudioTreeSnapshot) {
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
                    walk(&path, recursive, snapshot);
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
            snapshot.insert(path, (meta.len(), mtime));
        }
    }

    let mut snapshot = AudioTreeSnapshot::new();
    walk(dir, recursive, &mut snapshot);
    snapshot
}

fn diff_audio_tree_snapshots(prev: &AudioTreeSnapshot, curr: &AudioTreeSnapshot) -> AudioTreeDiff {
    let mut changed_paths: Vec<std::path::PathBuf> = curr
        .iter()
        .filter_map(|(path, meta)| {
            if prev.get(path) != Some(meta) {
                Some(path.clone())
            } else {
                None
            }
        })
        .collect();
    let mut removed_paths: Vec<std::path::PathBuf> = prev
        .keys()
        .filter(|path| !curr.contains_key(*path))
        .cloned()
        .collect();

    changed_paths.sort();
    removed_paths.sort();

    AudioTreeDiff {
        changed_paths,
        removed_paths,
    }
}

fn count_eligible_audio_files(snapshot: &AudioTreeSnapshot, min_size_bytes: Option<i64>) -> u64 {
    match min_size_bytes.filter(|&v| v > 0) {
        Some(min_bytes) => snapshot
            .values()
            .filter(|(size, _)| *size >= min_bytes as u64)
            .count() as u64,
        None => snapshot.len() as u64,
    }
}

fn format_changed_paths_stdin(paths: &[std::path::PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Firma barata del árbol de audio de un directorio: FNV-1a de
/// (ruta, tamaño, mtime) de cada archivo de audio + conteo.
#[cfg(test)]
fn audio_tree_signature(dir: &std::path::Path, recursive: bool) -> (u64, u64) {
    let snapshot = audio_tree_snapshot(dir, recursive);
    let mut state = (0u64, 0u64);
    for (path, (size, mtime)) in snapshot {
        let rel = path.to_string_lossy();
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for byte in rel.as_bytes() {
            h ^= *byte as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h ^= size;
        h = h.wrapping_mul(0x100_0000_01b3);
        h ^= mtime;
        h = h.wrapping_mul(0x100_0000_01b3);
        state.0 ^= h;
        state.1 += 1;
    }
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
/// The scanner prefixes every relative changed path with the watched directory,
/// so a relative snapshot path would get it twice and be skipped.
fn absolute_watch_directory(directory: String) -> String {
    std::path::absolute(&directory)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or(directory)
}

fn spawn_library_watcher(
    app_handle: tauri::AppHandle,
    directory: String,
    recursive: bool,
    min_size_bytes: Option<i64>,
) {
    let key = watcher_key(&directory);
    let directory = absolute_watch_directory(directory);

    {
        let mut watchers = library_watchers()
            .lock()
            .expect("library watchers mutex poisoned");
        if let Some(prev) = watchers.remove(&key) {
            prev.abort();
        }
    }

    let handle = tokio::spawn(async move {
        let mut last_snapshot = tokio::task::spawn_blocking({
            let dir = directory.clone();
            move || audio_tree_snapshot(std::path::Path::new(&dir), recursive)
        })
        .await
        .unwrap_or_default();

        loop {
            tokio::time::sleep(LIBRARY_WATCH_POLL_INTERVAL).await;

            let curr_snapshot = tokio::task::spawn_blocking({
                let dir = directory.clone();
                move || audio_tree_snapshot(std::path::Path::new(&dir), recursive)
            })
            .await;
            let Ok(curr_snapshot) = curr_snapshot else {
                break; // watcher cancelado o runtime en apagado
            };
            let diff = diff_audio_tree_snapshots(&last_snapshot, &curr_snapshot);
            if diff.is_empty() {
                continue;
            }
            last_snapshot = curr_snapshot;
            let eligible_total = count_eligible_audio_files(&last_snapshot, min_size_bytes);

            let scan_id = uuid::Uuid::new_v4().to_string();
            emit_progress(&app_handle, ProgressEvent::new("scan", &scan_id));

            if diff.changed_paths.is_empty() {
                tracing::info!(
                    "library watcher: detected {} removed file(s) in {}; total {} files",
                    diff.removed_paths.len(),
                    directory,
                    eligible_total
                );
                emit_progress(
                    &app_handle,
                    ProgressEvent::new("scan", &scan_id)
                        .completed(&format!("Auto-rescan: {} files", eligible_total)),
                );
                continue;
            }

            // Incremental summary-only scan of only the added/modified paths.
            let min_size_str = min_size_bytes.map(|v| v.to_string());
            let mut args = vec!["scan", "--summary-only", "--paths-stdin"];
            if !recursive {
                args.push("--no-recursive");
            }
            if let Some(ref m) = min_size_str {
                args.push("--min-size-bytes");
                args.push(m);
            }
            args.push("--");
            args.push(directory.as_str());

            let stdin_payload = format_changed_paths_stdin(&diff.changed_paths);
            let result = crate::bridges::BridgeClient::call::<serde_json::Value>(
                "scanner_bridge.py",
                &args,
                crate::bridges::CallOptions {
                    timeout: crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT,
                    stdin: Some(stdin_payload.as_bytes()),
                },
            )
            .await
            .map_err(|e| e.to_string());

            match &result {
                Ok(r) if r.success => {
                    tracing::info!(
                        "library watcher: incremental auto-rescan of {} ({} changed, {} removed) -> {} files",
                        directory,
                        diff.changed_paths.len(),
                        diff.removed_paths.len(),
                        eligible_total
                    );
                    emit_progress(
                        &app_handle,
                        ProgressEvent::new("scan", &scan_id)
                            .completed(&format!("Auto-rescan: {} files", eligible_total)),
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

    // Run the actual scan in streaming summary-only mode for count-only UI callers.
    let mut args = vec!["scan", "--summary-only", "--stream"];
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

    let result = crate::bridges::BridgeClient::call_stream(
        "scanner_bridge.py",
        &args,
        crate::bridges::CallOptions::with_timeout(crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT),
        |frame| {
            if let crate::bridges::BridgeStreamFrame::Progress {
                current,
                total,
                message,
            } = frame
            {
                let msg = message.as_deref().unwrap_or("Scanning library...");
                emit_progress(
                    &app_handle,
                    ProgressEvent::new("scan", &scan_id).progress(*current, *total, msg),
                );
            }
        },
    )
    .await
    .map_err(|e| e.to_string());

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

/// Maximum number of track IDs bound per SQLite `IN (...)` lookup chunk.
/// Kept well below SQLite's bind-parameter limit so 10,000+ track batches work cleanly.
const METADATA_BATCH_DB_CHUNK_SIZE: usize = 500;

/// Grace period to wait for the Python batch worker to exit after stdin EOF.
const METADATA_BATCH_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone)]
struct ResolvedBatchTrack {
    index: usize,
    title: String,
    artist: String,
    isrc: Option<String>,
    album: Option<String>,
}

impl ResolvedBatchTrack {
    fn is_blank(&self) -> bool {
        self.title.trim().is_empty() && self.artist.trim().is_empty()
    }
}

#[derive(Debug, Deserialize)]
struct BatchEnrichWorkerResponse {
    index: Option<usize>,
    success: bool,
    #[serde(default)]
    data: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<String>,
}

/// Fetch `(title, primary_artist, isrc)` for `ids` in chunked `IN (...)` queries,
/// preserving the primary-artist ordering predicate (`role = 'primary'` first, then `artist_id`).
async fn fetch_tracks_for_batch_enrichment(
    db: &DbPool,
    ids: &[i64],
) -> std::collections::HashMap<i64, (String, String, Option<String>)> {
    let mut seen = std::collections::HashSet::with_capacity(ids.len());
    let unique_ids: Vec<i64> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();

    let mut resolved = std::collections::HashMap::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(METADATA_BATCH_DB_CHUNK_SIZE) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            r#"SELECT t.id, t.title, t.isrc,
                      COALESCE((
                          SELECT a.name
                          FROM track_artists ta
                          JOIN artists a ON ta.artist_id = a.id
                          WHERE ta.track_id = t.id
                          ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, ta.artist_id
                          LIMIT 1
                      ), '') as artist_name
               FROM tracks t
               WHERE t.id IN ("#,
        );
        {
            let mut separated = qb.separated(", ");
            for &id in chunk {
                separated.push_bind(id);
            }
        }
        qb.push(")");

        match qb
            .build_query_as::<(i64, Option<String>, Option<String>, Option<String>)>()
            .fetch_all(db)
            .await
        {
            Ok(rows) => {
                for (id, title, isrc, artist) in rows {
                    resolved.insert(
                        id,
                        (title.unwrap_or_default(), artist.unwrap_or_default(), isrc),
                    );
                }
            }
            Err(e) => {
                tracing::error!(
                    "Failed to batch fetch {} tracks for metadata enrichment: {}",
                    chunk.len(),
                    e
                );
            }
        }
    }

    resolved
}

async fn resolve_batch_tracks(
    db: Option<&DbPool>,
    tracks: &[serde_json::Value],
) -> Vec<ResolvedBatchTrack> {
    let numeric_ids: Vec<i64> = tracks
        .iter()
        .filter_map(|track| track.as_i64().or_else(|| track.as_u64().map(|v| v as i64)))
        .collect();

    let db_lookup = match (db, numeric_ids.is_empty()) {
        (Some(pool), false) => fetch_tracks_for_batch_enrichment(pool, &numeric_ids).await,
        _ => std::collections::HashMap::new(),
    };

    tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            if let Some(id) = track.as_i64().or_else(|| track.as_u64().map(|v| v as i64)) {
                let (title, artist, isrc) = db_lookup
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| (String::new(), String::new(), None));
                ResolvedBatchTrack {
                    index,
                    title,
                    artist,
                    isrc,
                    album: None,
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
                let album = track
                    .get("album")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                ResolvedBatchTrack {
                    index,
                    title,
                    artist,
                    isrc,
                    album,
                }
            }
        })
        .collect()
}

async fn batch_enrich_metadata_inner<F>(
    db: Option<&DbPool>,
    tracks: &[serde_json::Value],
    python_cmd: &str,
    scripts_dir: &std::path::Path,
    project_root: &std::path::Path,
    script_path: &std::path::Path,
    per_track_timeout: std::time::Duration,
    mut on_progress: F,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String>
where
    F: FnMut(ProgressEvent),
{
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let batch_id = uuid::Uuid::new_v4().to_string();
    let total = tracks.len() as u64;

    on_progress(ProgressEvent::new("enrich", &batch_id));

    let resolved_tracks = resolve_batch_tracks(db, tracks).await;
    let mut results: Vec<serde_json::Value> = resolved_tracks
        .iter()
        .map(|track| {
            serde_json::json!({
                "title": track.title,
                "artist": track.artist,
                "enriched": false
            })
        })
        .collect();

    let non_blank_tracks: Vec<&ResolvedBatchTrack> = resolved_tracks
        .iter()
        .filter(|track| !track.is_blank())
        .collect();

    let mut enriched = 0u64;

    if !non_blank_tracks.is_empty() {
        let mut cmd = crate::cmd_utils::create_python_tokio_command(python_cmd, Some(scripts_dir));
        cmd.arg(script_path);
        cmd.arg("enrich-batch");
        cmd.current_dir(project_root);
        cmd.kill_on_drop(true);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        match cmd.spawn() {
            Ok(mut child) => {
                let mut child_stdin = child.stdin.take();
                let child_stdout = child.stdout.take();
                let child_stderr = child.stderr.take();

                let stderr_task = child_stderr.map(|mut stderr| {
                    tokio::spawn(async move {
                        let mut buf = String::new();
                        let _ = stderr.read_to_string(&mut buf).await;
                        buf
                    })
                });

                if let (Some(mut stdin), Some(stdout)) = (child_stdin.take(), child_stdout) {
                    let mut stdout_lines = BufReader::new(stdout).lines();
                    let mut worker_aborted = false;

                    for track in non_blank_tracks {
                        let payload = serde_json::json!({
                            "index": track.index,
                            "title": track.title,
                            "artist": track.artist,
                            "isrc": track.isrc.as_deref().filter(|s| !s.trim().is_empty()),
                            "album": track.album.as_deref().filter(|s| !s.trim().is_empty()),
                        });
                        let mut line = match serde_json::to_string(&payload) {
                            Ok(s) => s,
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to serialize batch enrichment payload for index {}: {}",
                                    track.index,
                                    e
                                );
                                continue;
                            }
                        };
                        line.push('\n');

                        let write_res = tokio::time::timeout(
                            crate::bridges::client::STDIN_WRITE_TIMEOUT,
                            async {
                                stdin.write_all(line.as_bytes()).await?;
                                stdin.flush().await
                            },
                        )
                        .await;

                        match write_res {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => {
                                tracing::warn!(
                                    "metadata_bridge enrich-batch stdin write failed at index {}: {}",
                                    track.index,
                                    e
                                );
                                worker_aborted = true;
                                break;
                            }
                            Err(_) => {
                                tracing::warn!(
                                    "metadata_bridge enrich-batch stdin write timed out at index {}",
                                    track.index
                                );
                                worker_aborted = true;
                                break;
                            }
                        }

                        match tokio::time::timeout(per_track_timeout, stdout_lines.next_line())
                            .await
                        {
                            Ok(Ok(Some(response_line))) => {
                                match serde_json::from_str::<BatchEnrichWorkerResponse>(
                                    response_line.trim(),
                                ) {
                                    Ok(resp) => {
                                        if let Some(resp_idx) = resp.index {
                                            if resp_idx != track.index {
                                                tracing::warn!(
                                                    "metadata_bridge enrich-batch index mismatch: expected {}, got {}",
                                                    track.index,
                                                    resp_idx
                                                );
                                            }
                                        }
                                        if resp.success {
                                            enriched += 1;
                                            results[track.index] = serde_json::json!({
                                                "title": track.title,
                                                "artist": track.artist,
                                                "enriched": true,
                                                "data": resp.data
                                            });
                                        } else if let Some(err_msg) = resp.error {
                                            tracing::debug!(
                                                "metadata_bridge enrich-batch failed for track {}: {}",
                                                track.index,
                                                err_msg
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            "Failed to parse metadata_bridge enrich-batch response at index {}: {}",
                                            track.index,
                                            e
                                        );
                                    }
                                }
                            }
                            Ok(Ok(None)) => {
                                tracing::warn!(
                                    "metadata_bridge enrich-batch exited unexpectedly before track {}",
                                    track.index
                                );
                                worker_aborted = true;
                                break;
                            }
                            Ok(Err(e)) => {
                                tracing::warn!(
                                    "metadata_bridge enrich-batch stdout read error at track {}: {}",
                                    track.index,
                                    e
                                );
                                worker_aborted = true;
                                break;
                            }
                            Err(_) => {
                                tracing::warn!(
                                    "metadata_bridge enrich-batch timed out after {:?} on track {}",
                                    per_track_timeout,
                                    track.index
                                );
                                worker_aborted = true;
                                break;
                            }
                        }

                        on_progress(ProgressEvent::new("enrich", &batch_id).progress(
                            track.index as u64,
                            total,
                            &format!("Enriching: {} - {}", track.artist, track.title),
                        ));
                    }

                    drop(stdin);

                    if worker_aborted {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                    } else if tokio::time::timeout(METADATA_BATCH_SHUTDOWN_TIMEOUT, child.wait())
                        .await
                        .is_err()
                    {
                        tracing::warn!(
                            "metadata_bridge enrich-batch did not exit cleanly after EOF; terminating"
                        );
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                    }
                } else {
                    tracing::error!(
                        "metadata_bridge enrich-batch missing piped stdin/stdout handles"
                    );
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }

                if let Some(task) = stderr_task {
                    if let Ok(Ok(stderr_output)) =
                        tokio::time::timeout(METADATA_BATCH_SHUTDOWN_TIMEOUT, task).await
                    {
                        let trimmed = stderr_output.trim();
                        if !trimmed.is_empty() {
                            tracing::warn!(
                                "Bridge metadata_bridge.py enrich-batch stderr: {}",
                                trimmed
                            );
                        }
                    }
                }
            }
            Err(e) => {
                tracing::error!(
                    "Failed to spawn metadata_bridge.py enrich-batch worker: {}",
                    e
                );
            }
        }
    }

    on_progress(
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

/// Batch enrich track metadata with progress
#[tauri::command]
pub async fn batch_enrich_metadata(
    app_handle: tauri::AppHandle,
    tracks: Vec<serde_json::Value>,
) -> Result<crate::bridges::BridgeEnvelope<serde_json::Value>, String> {
    use tauri::Manager;
    let state = app_handle.try_state::<crate::AppState>();
    let project_root = crate::commands::get_project_root();
    let python_cmd = crate::commands::get_python_executable();
    let scripts_dir = crate::cmd_utils::find_scripts_dir(&project_root);
    let script_path = scripts_dir.join("metadata_bridge.py");

    batch_enrich_metadata_inner(
        state.as_ref().map(|s| &s.db),
        &tracks,
        &python_cmd,
        &scripts_dir,
        &project_root,
        &script_path,
        crate::cmd_utils::DEFAULT_BRIDGE_TIMEOUT,
        |event| emit_progress(&app_handle, event),
    )
    .await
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
/// `commands::playlists::match_entries_to_tracks`.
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

    #[test]
    fn test_audio_tree_snapshot_diff_detects_add_modify_rename_delete() {
        let dir = std::env::temp_dir().join(format!(
            "syncify_watch_diff_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let track_a = dir.join("a.mp3");
        let track_b = dir.join("b.flac");
        std::fs::write(&track_a, vec![0u8; 512]).unwrap();
        std::fs::write(&track_b, vec![0u8; 2048]).unwrap();

        let snap1 = audio_tree_snapshot(&dir, true);
        assert_eq!(snap1.len(), 2);
        assert_eq!(count_eligible_audio_files(&snap1, None), 2);
        assert_eq!(count_eligible_audio_files(&snap1, Some(1024)), 1);

        // No changes -> empty diff.
        let diff_none = diff_audio_tree_snapshots(&snap1, &audio_tree_snapshot(&dir, true));
        assert!(diff_none.is_empty());

        // Modify a.mp3 (size changes), add c.m4a, delete b.flac.
        std::fs::write(&track_a, vec![1u8; 4096]).unwrap();
        let track_c = dir.join("c.m4a");
        std::fs::write(&track_c, vec![2u8; 2048]).unwrap();
        std::fs::remove_file(&track_b).unwrap();

        let snap2 = audio_tree_snapshot(&dir, true);
        let diff = diff_audio_tree_snapshots(&snap1, &snap2);
        assert_eq!(diff.changed_paths, vec![track_a.clone(), track_c.clone()]);
        assert_eq!(diff.removed_paths, vec![track_b.clone()]);
        assert_eq!(count_eligible_audio_files(&snap2, Some(1024)), 2);

        // Pure deletion -> changed_paths empty, removed_paths non-empty.
        std::fs::remove_file(&track_c).unwrap();
        let snap3 = audio_tree_snapshot(&dir, true);
        let diff_del = diff_audio_tree_snapshots(&snap2, &snap3);
        assert!(diff_del.changed_paths.is_empty());
        assert_eq!(diff_del.removed_paths, vec![track_c]);
        assert_eq!(count_eligible_audio_files(&snap3, Some(1024)), 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod playlist_read_path_tests {
    use super::*;

    #[test]
    fn watched_directory_is_made_absolute_before_snapshotting() {
        let absolute = absolute_watch_directory("music".to_string());
        assert!(std::path::Path::new(&absolute).is_absolute(), "{absolute}");
        assert!(std::path::Path::new(&absolute).ends_with("music"));
    }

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

    async fn setup_batch_enrich_test_db() -> DbPool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();

        sqlx::query(
            r#"
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY,
                title TEXT,
                isrc TEXT
            );
            CREATE TABLE artists (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL
            );
            CREATE TABLE track_artists (
                track_id INTEGER NOT NULL,
                artist_id INTEGER NOT NULL,
                role TEXT NOT NULL
            );
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        pool
    }

    #[tokio::test]
    async fn batch_enrich_metadata_resolves_chunked_ids_blanks_and_order() {
        let pool = setup_batch_enrich_test_db().await;

        // Insert > METADATA_BATCH_DB_CHUNK_SIZE (500) tracks to exercise multi-chunk IN queries.
        // Track 1 has a featured artist with lower artist_id and a primary artist with higher artist_id
        // to verify the primary-artist ordering predicate is preserved.
        sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Featured Guest'), (2, 'Primary Star'), (3, 'Chunk Two Artist')")
            .execute(&pool)
            .await
            .unwrap();

        let total_db_tracks: i64 = (METADATA_BATCH_DB_CHUNK_SIZE as i64) + 5;
        let mut tx = pool.begin().await.unwrap();
        for id in 1..=total_db_tracks {
            sqlx::query("INSERT INTO tracks (id, title, isrc) VALUES (?, ?, ?)")
                .bind(id)
                .bind(format!("Track {}", id))
                .bind(format!("USRC{:08}", id))
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'featured'), (1, 2, 'primary'), (?, 3, 'primary')",
        )
        .bind(total_db_tracks)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let all_ids: Vec<i64> = (1..=total_db_tracks).collect();
        let map = fetch_tracks_for_batch_enrichment(&pool, &all_ids).await;
        assert_eq!(map.len(), total_db_tracks as usize);
        assert_eq!(
            map.get(&1),
            Some(&(
                "Track 1".to_string(),
                "Primary Star".to_string(),
                Some("USRC00000001".to_string())
            ))
        );
        assert_eq!(
            map.get(&total_db_tracks),
            Some(&(
                format!("Track {}", total_db_tracks),
                "Chunk Two Artist".to_string(),
                Some(format!("USRC{:08}", total_db_tracks))
            ))
        );

        // Now exercise full batch_enrich_metadata_inner with a lightweight mock Python worker.
        let test_dir = unique_test_dir("batch_enrich_worker");
        let spawn_counter = test_dir.join("spawns.txt");
        let mock_script = test_dir.join("mock_metadata_bridge.py");
        std::fs::write(
            &mock_script,
            format!(
                r#"import json, sys
with open({counter:?}, "a", encoding="utf-8") as fh:
    fh.write("spawn\n")
assert sys.argv[1] == "enrich-batch"
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    item = json.loads(line)
    if item["title"] == "FailMe":
        out = {{"index": item["index"], "success": False, "error": "forced failure"}}
    else:
        out = {{
            "index": item["index"],
            "success": True,
            "data": {{"country": "US", "echo_isrc": item.get("isrc")}}
        }}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()
"#,
                counter = spawn_counter.to_string_lossy()
            ),
        )
        .unwrap();

        let input_tracks = vec![
            serde_json::json!(total_db_tracks),
            serde_json::json!({"title": "   ", "artist": ""}),
            serde_json::json!(999_999), // Missing in DB -> blank
            serde_json::json!({"title": "FailMe", "artist": "Some Artist"}),
            serde_json::json!(1),
        ];

        let mut events = Vec::new();
        let python_cmd = crate::commands::get_python_executable();
        let envelope = batch_enrich_metadata_inner(
            Some(&pool),
            &input_tracks,
            &python_cmd,
            &test_dir,
            &test_dir,
            &mock_script,
            std::time::Duration::from_secs(10),
            |ev| events.push(ev),
        )
        .await
        .unwrap();

        assert!(envelope.success);
        let data = envelope.data.unwrap();
        assert_eq!(data["total"], 5);
        assert_eq!(data["enriched"], 2);
        assert_eq!(data["failed"], 3);
        assert_eq!(data["skipped"], 0);

        let results = data["results"].as_array().unwrap();
        assert_eq!(results.len(), 5);
        // Index 0: track from second SQLite chunk
        assert_eq!(results[0]["title"], format!("Track {}", total_db_tracks));
        assert_eq!(results[0]["artist"], "Chunk Two Artist");
        assert_eq!(results[0]["enriched"], true);
        assert_eq!(results[0]["data"]["country"], "US");
        // Index 1: blank object -> immediately enriched: false
        assert_eq!(results[1]["enriched"], false);
        // Index 2: missing ID -> blank -> enriched: false
        assert_eq!(results[2]["enriched"], false);
        // Index 3: worker-reported error -> enriched: false
        assert_eq!(results[3]["title"], "FailMe");
        assert_eq!(results[3]["enriched"], false);
        // Index 4: track 1 with primary artist ordering preserved
        assert_eq!(results[4]["title"], "Track 1");
        assert_eq!(results[4]["artist"], "Primary Star");
        assert_eq!(results[4]["enriched"], true);
        assert_eq!(results[4]["data"]["echo_isrc"], "USRC00000001");

        // Verify Python was spawned exactly once for the whole batch.
        let spawns = std::fs::read_to_string(&spawn_counter).unwrap();
        assert_eq!(spawns.lines().count(), 1);

        // Started + 3 non-blank progress events + Completed
        assert_eq!(events.first().unwrap().status, "started");
        assert_eq!(events.last().unwrap().status, "completed");
        assert_eq!(events.iter().filter(|e| e.status == "progress").count(), 3);

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn batch_enrich_metadata_skips_spawn_for_empty_and_blank_batches() {
        let test_dir = unique_test_dir("batch_enrich_no_spawn");
        let marker = test_dir.join("should_not_exist.txt");
        let mock_script = test_dir.join("fail_if_spawned.py");
        std::fs::write(
            &mock_script,
            format!(
                "open({marker:?}, 'w').write('spawned')\n",
                marker = marker.to_string_lossy()
            ),
        )
        .unwrap();

        let python_cmd = crate::commands::get_python_executable();
        for batch in [
            vec![],
            vec![serde_json::json!({"title": "", "artist": "  "})],
        ] {
            let env = batch_enrich_metadata_inner(
                None,
                &batch,
                &python_cmd,
                &test_dir,
                &test_dir,
                &mock_script,
                std::time::Duration::from_secs(5),
                |_| {},
            )
            .await
            .unwrap();
            let data = env.data.unwrap();
            assert_eq!(data["total"], batch.len() as u64);
            assert_eq!(data["enriched"], 0);
            assert_eq!(data["failed"], batch.len() as u64);
            assert!(
                !marker.exists(),
                "Python worker must not spawn for empty/blank batches"
            );
        }

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn batch_enrich_metadata_handles_mid_batch_crash_and_timeout_cleanly() {
        let test_dir = unique_test_dir("batch_enrich_crash_timeout");

        // 1. Mid-batch crash after first track
        let crash_script = test_dir.join("crash_worker.py");
        std::fs::write(
            &crash_script,
            r#"import json, sys
raw = sys.stdin.readline()
item = json.loads(raw)
sys.stdout.write(json.dumps({"index": item["index"], "success": True, "data": {"ok": True}}) + "\n")
sys.stdout.flush()
sys.exit(2)
"#,
        )
        .unwrap();

        let tracks = vec![
            serde_json::json!({"title": "First", "artist": "A"}),
            serde_json::json!({"title": "Second", "artist": "B"}),
            serde_json::json!({"title": "Third", "artist": "C"}),
        ];

        let python_cmd = crate::commands::get_python_executable();
        let crash_env = batch_enrich_metadata_inner(
            None,
            &tracks,
            &python_cmd,
            &test_dir,
            &test_dir,
            &crash_script,
            std::time::Duration::from_secs(5),
            |_| {},
        )
        .await
        .unwrap();

        let crash_data = crash_env.data.unwrap();
        assert_eq!(crash_data["enriched"], 1);
        assert_eq!(crash_data["failed"], 2);
        let crash_results = crash_data["results"].as_array().unwrap();
        assert_eq!(crash_results[0]["enriched"], true);
        assert_eq!(crash_results[1]["enriched"], false);
        assert_eq!(crash_results[2]["enriched"], false);

        // 2. Mid-batch timeout on second track
        let hang_script = test_dir.join("hang_worker.py");
        std::fs::write(
            &hang_script,
            r#"import json, sys, time
for raw in sys.stdin:
    item = json.loads(raw)
    if item["index"] == 1:
        time.sleep(30)
    sys.stdout.write(json.dumps({"index": item["index"], "success": True, "data": {"ok": True}}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let hang_env = batch_enrich_metadata_inner(
            None,
            &tracks,
            &python_cmd,
            &test_dir,
            &test_dir,
            &hang_script,
            std::time::Duration::from_millis(300),
            |_| {},
        )
        .await
        .unwrap();

        let hang_data = hang_env.data.unwrap();
        assert_eq!(hang_data["enriched"], 1);
        assert_eq!(hang_data["failed"], 2);
        let hang_results = hang_data["results"].as_array().unwrap();
        assert_eq!(hang_results[0]["enriched"], true);
        assert_eq!(hang_results[1]["enriched"], false);
        assert_eq!(hang_results[2]["enriched"], false);

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn batch_identify_audio_spawns_single_worker_and_emits_acoustid_progress() {
        let test_dir = unique_test_dir("batch_identify_worker");
        let spawn_counter = test_dir.join("spawns.txt");
        let mock_script = test_dir.join("mock_fingerprint_bridge.py");
        std::fs::write(
            &mock_script,
            format!(
                r#"import json, sys
with open({counter:?}, "a", encoding="utf-8") as fh:
    fh.write("spawn\n")
assert sys.argv[1] == "identify-batch"
items = [json.loads(line) for line in sys.stdin if line.strip()]
# Emit out of order to verify index-based placement.
for item in reversed(items):
    if "bad.flac" in item["file_path"]:
        out = {{"index": item["index"], "success": False, "data": None, "error": "Failed to generate fingerprint"}}
    else:
        out = {{
            "index": item["index"],
            "success": True,
            "data": {{
                "matches": [{{
                    "acoustid": f"aid-{{item['index']}}",
                    "acoustid_id": f"aid-{{item['index']}}",
                    "score": 0.96,
                    "recording_id": f"rec-{{item['index']}}",
                    "title": "Track",
                    "artist": "Artist",
                    "album": None,
                    "duration": 180,
                    "musicbrainz_artistid": "artist-mbid-1",
                }}],
                "file": item["file_path"],
                "duration": 180,
            }},
            "error": None,
        }}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()
"#,
                counter = spawn_counter.to_string_lossy()
            ),
        )
        .unwrap();

        let file_paths = vec![
            "/music/track0.flac".to_string(),
            "   ".to_string(),
            "/music/bad.flac".to_string(),
            "/music/track3.flac".to_string(),
        ];

        let mut events = Vec::new();
        let python_cmd = crate::commands::get_python_executable();
        let envelope = batch_identify_audio_inner(
            &file_paths,
            &python_cmd,
            &test_dir,
            &test_dir,
            &mock_script,
            std::time::Duration::from_secs(10),
            |ev| events.push(ev),
        )
        .await
        .unwrap();

        assert!(envelope.success);
        let data = envelope.data.unwrap();
        assert_eq!(data["total"], 4);
        assert_eq!(data["identified"], 2);
        assert_eq!(data["failed"], 2);

        let results = data["results"].as_array().unwrap();
        assert_eq!(results.len(), 4);
        assert_eq!(results[0]["success"], true);
        assert_eq!(results[0]["matches"][0]["recording_id"], "rec-0");
        assert_eq!(results[1]["success"], false);
        assert_eq!(results[2]["success"], false);
        assert_eq!(results[2]["error"], "Failed to generate fingerprint");
        assert_eq!(results[3]["success"], true);
        assert_eq!(results[3]["matches"][0]["recording_id"], "rec-3");

        // Verify Python was spawned exactly once for the whole batch.
        let spawns = std::fs::read_to_string(&spawn_counter).unwrap();
        assert_eq!(spawns.lines().count(), 1);

        // Verify syncify:progress events use operation "acoustid".
        assert!(events.iter().all(|e| e.operation == "acoustid"));
        assert_eq!(events.first().unwrap().status, "started");
        assert_eq!(events.last().unwrap().status, "completed");
        assert_eq!(events.iter().filter(|e| e.status == "progress").count(), 3);

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn batch_identify_audio_skips_spawn_for_empty_and_blank_batches() {
        let test_dir = unique_test_dir("batch_identify_no_spawn");
        let marker = test_dir.join("should_not_exist.txt");
        let mock_script = test_dir.join("fail_if_spawned.py");
        std::fs::write(
            &mock_script,
            format!(
                "open({marker:?}, 'w').write('spawned')\n",
                marker = marker.to_string_lossy()
            ),
        )
        .unwrap();

        let python_cmd = crate::commands::get_python_executable();
        for batch in [vec![], vec!["  ".to_string(), "".to_string()]] {
            let env = batch_identify_audio_inner(
                &batch,
                &python_cmd,
                &test_dir,
                &test_dir,
                &mock_script,
                std::time::Duration::from_secs(5),
                |_| {},
            )
            .await
            .unwrap();
            let data = env.data.unwrap();
            assert_eq!(data["total"], batch.len() as u64);
            assert_eq!(data["identified"], 0);
            assert_eq!(data["failed"], batch.len() as u64);
            assert!(
                !marker.exists(),
                "Python worker must not spawn for empty/blank batches"
            );
        }

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn batch_identify_audio_handles_mid_batch_crash_and_timeout_cleanly() {
        let test_dir = unique_test_dir("batch_identify_crash_timeout");

        // 1. Mid-batch crash after first track
        let crash_script = test_dir.join("crash_worker.py");
        std::fs::write(
            &crash_script,
            r#"import json, sys
raw = sys.stdin.readline()
item = json.loads(raw)
sys.stdout.write(json.dumps({"index": item["index"], "success": True, "data": {"matches": [{"recording_id": "rec-0", "score": 0.95}]}, "error": None}) + "\n")
sys.stdout.flush()
sys.exit(2)
"#,
        )
        .unwrap();

        let file_paths = vec![
            "/music/first.flac".to_string(),
            "/music/second.flac".to_string(),
            "/music/third.flac".to_string(),
        ];

        let python_cmd = crate::commands::get_python_executable();
        let crash_env = batch_identify_audio_inner(
            &file_paths,
            &python_cmd,
            &test_dir,
            &test_dir,
            &crash_script,
            std::time::Duration::from_secs(5),
            |_| {},
        )
        .await
        .unwrap();

        let crash_data = crash_env.data.unwrap();
        assert_eq!(crash_data["identified"], 1);
        assert_eq!(crash_data["failed"], 2);
        let crash_results = crash_data["results"].as_array().unwrap();
        assert_eq!(crash_results[0]["success"], true);
        assert_eq!(crash_results[1]["success"], false);
        assert_eq!(crash_results[2]["success"], false);

        // 2. Mid-batch timeout on second track
        let hang_script = test_dir.join("hang_worker.py");
        std::fs::write(
            &hang_script,
            r#"import json, sys, time
for raw in sys.stdin:
    item = json.loads(raw)
    if item["index"] == 1:
        time.sleep(30)
    sys.stdout.write(json.dumps({"index": item["index"], "success": True, "data": {"matches": [{"recording_id": "rec-0", "score": 0.95}]}, "error": None}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let hang_env = batch_identify_audio_inner(
            &file_paths,
            &python_cmd,
            &test_dir,
            &test_dir,
            &hang_script,
            std::time::Duration::from_millis(300),
            |_| {},
        )
        .await
        .unwrap();

        let hang_data = hang_env.data.unwrap();
        assert_eq!(hang_data["identified"], 1);
        assert_eq!(hang_data["failed"], 2);
        let hang_results = hang_data["results"].as_array().unwrap();
        assert_eq!(hang_results[0]["success"], true);
        assert_eq!(hang_results[1]["success"], false);
        assert_eq!(hang_results[2]["success"], false);

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn find_audio_duplicates_streams_progress_and_returns_summary() {
        let test_dir = unique_test_dir("find_audio_duplicates_stream");
        let mock_script = test_dir.join("mock_dup_stream.py");
        std::fs::write(
            &mock_script,
            r#"import json, sys
assert sys.argv[1:4] == ["duplicates", "--stream", "--"], f"unexpected args: {sys.argv}"
paths = sys.argv[4:]
assert len(paths) == 2, f"expected 2 paths, got {paths}"
print(json.dumps({"type": "progress", "current": 0, "total": 4, "message": "Fingerprinting 0/4 audio files..."}), flush=True)
print(json.dumps({"type": "progress", "current": 2, "total": 4, "message": "Fingerprinting 2/4 audio files..."}), flush=True)
print(json.dumps({"type": "progress", "current": 4, "total": 4, "message": "Fingerprinting 4/4 audio files..."}), flush=True)
print(json.dumps({
    "type": "summary",
    "success": True,
    "data": {
        "total_files_scanned": 4,
        "duplicate_groups": 1,
        "duplicates": {"fp_prefix": ["/music/a.flac", "/music/b.FLAC"]}
    }
}), flush=True)
"#,
        )
        .unwrap();

        let paths = vec!["/music/folder1".to_string(), "/music/folder2".to_string()];
        let mut events: Vec<ProgressEvent> = Vec::new();
        let envelope = find_audio_duplicates_inner(
            &mock_script.to_string_lossy(),
            &paths,
            std::time::Duration::from_secs(10),
            |event| events.push(event),
        )
        .await
        .expect("find_audio_duplicates_inner should succeed");

        assert!(envelope.success);
        let data = envelope.data.expect("summary data");
        assert_eq!(data["total_files_scanned"], 4);
        assert_eq!(data["duplicate_groups"], 1);
        assert_eq!(data["duplicates"]["fp_prefix"].as_array().unwrap().len(), 2);

        assert!(events.iter().all(|e| e.operation == "duplicates"));
        assert_eq!(events.first().unwrap().status, "started");
        assert_eq!(events.last().unwrap().status, "completed");
        let progress_events: Vec<&ProgressEvent> =
            events.iter().filter(|e| e.status == "progress").collect();
        assert_eq!(progress_events.len(), 3);
        assert_eq!(progress_events[0].current, 0);
        assert_eq!(progress_events[1].current, 2);
        assert_eq!(progress_events[2].current, 4);

        std::fs::remove_dir_all(&test_dir).unwrap();
    }

    #[tokio::test]
    async fn find_audio_duplicates_completes_past_inactivity_timeout_and_times_out_on_stall() {
        let test_dir = unique_test_dir("find_audio_duplicates_timeout");

        // 1. Active scan whose total wall-clock duration (~1.6s) exceeds the 900ms inactivity timeout,
        //    but each progress frame arrives well within 900ms.
        let active_script = test_dir.join("active_dup_stream.py");
        std::fs::write(
            &active_script,
            r#"import json, time
for i in range(1, 5):
    time.sleep(0.35)
    print(json.dumps({"type": "progress", "current": i, "total": 4, "message": f"Fingerprinting {i}/4..."}), flush=True)
time.sleep(0.25)
print(json.dumps({
    "type": "summary",
    "success": True,
    "data": {"total_files_scanned": 4, "duplicate_groups": 0, "duplicates": {}}
}), flush=True)
"#,
        )
        .unwrap();

        let paths = vec!["/music".to_string()];
        let mut active_events: Vec<ProgressEvent> = Vec::new();
        let envelope = find_audio_duplicates_inner(
            &active_script.to_string_lossy(),
            &paths,
            std::time::Duration::from_millis(900),
            |event| active_events.push(event),
        )
        .await
        .expect("active duplicate scan should not hit inactivity timeout");

        assert!(envelope.success);
        assert_eq!(
            active_events
                .iter()
                .filter(|e| e.status == "progress")
                .count(),
            4
        );
        assert_eq!(active_events.last().unwrap().status, "completed");

        // 2. Stalled worker: emits one progress line then hangs past the inactivity timeout.
        let stall_script = test_dir.join("stall_dup_stream.py");
        std::fs::write(
            &stall_script,
            r#"import json, time
print(json.dumps({"type": "progress", "current": 1, "total": 10, "message": "Fingerprinting 1/10..."}), flush=True)
time.sleep(5)
"#,
        )
        .unwrap();

        let mut stall_events: Vec<ProgressEvent> = Vec::new();
        let started = std::time::Instant::now();
        let err = find_audio_duplicates_inner(
            &stall_script.to_string_lossy(),
            &paths,
            std::time::Duration::from_millis(250),
            |event| stall_events.push(event),
        )
        .await
        .expect_err("stalled duplicate worker must time out");

        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "timeout should fire promptly, took {:?}",
            started.elapsed()
        );
        assert!(!err.is_empty());
        assert_eq!(stall_events.last().unwrap().status, "failed");

        std::fs::remove_dir_all(&test_dir).unwrap();
    }
}
