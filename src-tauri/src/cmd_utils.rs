use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// External tools the app spawns by bare name. When a copy ships with the
/// application (installer, AppImage, DEB, portable, tarball: beside the
/// executable or in a `bin/` directory), that copy is used before the OS
/// falls back to `PATH`.
pub const EXTERNAL_TOOLS: &[&str] = &["ffmpeg", "ffprobe", "fpcalc", "flac"];

/// Env override for a tool, e.g. `ffmpeg` -> `FFMPEG_PATH`.
fn tool_env_override(name: &str) -> Option<PathBuf> {
    std::env::var(format!("{}_PATH", name.to_uppercase()))
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

/// Candidate locations for a bundled tool: the executable directory, `bin/`
/// beside it, and the same two one level up (portable/tarball/repo layouts).
pub fn bundled_tool_candidates(name: &str) -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    tool_candidates_from(name, exe.as_deref().and_then(Path::parent), cwd.as_deref())
}

/// `bundled_tool_candidates` con el directorio del ejecutable y el cwd explícitos.
pub fn tool_candidates_from(
    name: &str,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
) -> Vec<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(exe_dir) = exe_dir {
        let mut dir = exe_dir.to_path_buf();
        for _ in 0..2 {
            dirs.push(dir.clone());
            match dir.parent() {
                Some(parent) => dir = parent.to_path_buf(),
                None => break,
            }
        }
    }
    // #672 B1: el cwd solo aporta herramientas si es un checkout de Syncify;
    // un `ffmpeg` en la carpeta desde la que se lanza la app no se ejecuta.
    if let Some(cwd) = cwd.filter(|cwd| cwd.join("scripts").join(SCRIPTS_DIR_MARKER).is_file()) {
        dirs.push(cwd.to_path_buf());
    }
    let mut candidates = Vec::new();
    for dir in dirs {
        candidates.push(dir.join(&file));
        candidates.push(dir.join("bin").join(&file));
    }
    candidates
}

/// Absolute path of an external tool available outside `PATH`: an explicit
/// override (`FFMPEG_PATH`, `FFPROBE_PATH`, `FPCALC_PATH`, `FLAC_PATH`), a
/// binary shipped with the app, or one in the repository `bin/` directory.
/// `None` lets the OS resolve the bare name through `PATH`.
/// A candidate is usable only if it is an executable file: tauri-build copies
/// the `externalBin` placeholders next to the binary on every build
/// (`target/<profile>/ffmpeg`), and those placeholder copies carry no exec bit
/// while real bundled binaries do. Without this check the resolver would
/// prefer the inert placeholder over a working system `PATH` tool.
#[cfg(unix)]
pub fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

pub fn resolve_tool(name: &str) -> Option<PathBuf> {
    if !EXTERNAL_TOOLS.contains(&name) {
        return None;
    }
    if let Some(path) = tool_env_override(name) {
        return Some(path);
    }
    bundled_tool_candidates(name)
        .into_iter()
        .find(|p| is_executable_file(p))
}

/// Busca el primer ejecutable `names` en `path_var` y devuelve su ruta
/// ABSOLUTA, o `None`. Ignora las entradas relativas del PATH (`.`, vacías):
/// con un nombre pelado, Windows busca primero en el cwd y un PATH con `.`
/// también lo hace en Unix, de modo que un `python` plantado en la carpeta
/// desde la que se lanza la app se ejecutaría (#672 B4). Salta también el
/// redirector `WindowsApps`, que no es un intérprete real.
pub fn find_program_in_path(names: &[&str], path_var: Option<&OsStr>) -> Option<PathBuf> {
    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if !dir.is_absolute() || dir.to_string_lossy().contains("WindowsApps") {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Marker file that identifies the app's Python `scripts/` directory.
const SCRIPTS_DIR_MARKER: &str = "dependency_manager.py";

/// Directory name Tauri derives for the resource glob `../scripts/**/*.py`
/// relative to the binary directory (`../scripts` -> `<exe_dir>/_up_/scripts`).
const TAURI_UP_DIR: &str = "_up_";

/// Resolves the directory that holds the Python bridges (`*_bridge.py`,
/// `dependency_manager.py`, `requirements.txt`), or `None` if no packaged or
/// dev location can be validated.
///
/// Packaged layouts diverge from the dev tree: Tauri maps the resource glob
/// `../scripts/**/*.py` to `<exe_dir>/_up_/scripts` (Windows NSIS/portable)
/// or `<exe_dir>/../lib/<product>/_up_/scripts` (AppImage/DEB: binary in
/// `usr/bin`, resources in `usr/lib/<product>`), while the dev tree keeps
/// them at `<project_root>/scripts`. `get_project_root()` only walks UP the
/// tree, so it can never reach either packaged location — and its cwd
/// fallback (the AppRun sets cwd to `$APPDIR/usr`) yielded `usr/scripts`,
/// which does not exist. Every candidate is validated by the presence of the
/// marker bridge, so a hit cannot be a coincidence.
pub fn scripts_dir_from(exe_dir: Option<&Path>, env_override: Option<&str>) -> Option<PathBuf> {
    if let Some(dir) = env_override
        .map(PathBuf::from)
        .filter(|p| p.join(SCRIPTS_DIR_MARKER).is_file())
    {
        return Some(dir);
    }
    let exe_dir = exe_dir?;
    // Tauri resource layout: beside the executable (Windows NSIS/portable,
    // tarball raw binary).
    let mut candidates = vec![
        exe_dir.join(TAURI_UP_DIR).join("scripts"),
        exe_dir.join("scripts"),
    ];
    // AppImage/DEB: binary in `usr/bin`, resources in `usr/lib/<product>/_up_`.
    if let Some(lib_root) = exe_dir.parent().map(|p| p.join("lib")) {
        push_packaged_script_dirs(&lib_root, &mut candidates);
    }
    // AppRun.wrapped-at-root variant: `<appdir>/usr/lib/<product>/_up_`.
    let usr_lib = exe_dir.join("usr").join("lib");
    if usr_lib.is_dir() {
        push_packaged_script_dirs(&usr_lib, &mut candidates);
    }
    candidates
        .into_iter()
        .find(|dir| dir.join(SCRIPTS_DIR_MARKER).is_file())
}

fn push_packaged_script_dirs(lib_root: &Path, candidates: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(lib_root) {
        for entry in entries.flatten() {
            candidates.push(entry.path().join(TAURI_UP_DIR).join("scripts"));
        }
    }
}

/// Absolute path of the app's Python `scripts/` directory: packaged layouts
/// first (see [`scripts_dir_from`]), falling back to the dev tree's
/// `<project_root>/scripts` (the historical behavior).
pub fn find_scripts_dir(project_root: &Path) -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let env_override = std::env::var("SYNCIFY_SCRIPTS_DIR").ok();
    scripts_dir_from(exe_dir.as_deref(), env_override.as_deref())
        .unwrap_or_else(|| project_root.join("scripts"))
}

/// Bundled-Python candidates sitting next to the resolved `scripts/`
/// directory. Linux packages carry a self-contained CPython (with the
/// `requirements.txt` dependencies installed) at `<parent>/python`, mirroring
/// the `python/python.exe` embed Windows has always shipped: `<_up_>/python`
/// for AppImage/DEB resources, `<appdir>/resources/python` via the project
/// root, and `<tarball_root>/python` for the raw tarball. The caller must
/// still check each candidate for existence; the first hit wins.
pub fn packaged_python_candidates(scripts_dir: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(base) = scripts_dir.parent() {
        candidates.push(if cfg!(windows) {
            base.join("python").join("python.exe")
        } else {
            base.join("python").join("bin").join("python")
        });
    }
    candidates
}

/// Every place a packaged build keeps its own Python, in lookup order: beside
/// the project root (`<root>/python`, `<root>/resources/python`; the AppImage
/// resolves its root to `<appdir>/resources`) and beside `scripts/`. The
/// lookup and the startup check share this list, so an interpreter the app
/// runs is never taken for the system one.
pub fn bundled_python_candidates(project_root: &Path, scripts_dir: &Path) -> Vec<PathBuf> {
    let interpreter = if cfg!(windows) {
        Path::new("python").join("python.exe")
    } else {
        Path::new("python").join("bin").join("python")
    };
    let mut candidates = vec![
        project_root.join(&interpreter),
        project_root.join("resources").join(&interpreter),
    ];
    candidates.extend(packaged_python_candidates(scripts_dir));
    candidates
}

/// Startup policy for checking optional Python dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PythonStartupCheckMode {
    /// Packaged Linux AppImage without a bundled Python runtime: the read-only
    /// AppDir has no `.venv` and modifying system Python via `pip` does not apply.
    SkipAppImageWithoutBundledPython,
    /// Packaged runtime with an embedded Python interpreter: verify imports
    /// only, never suggest `.venv` or invoke `pip`.
    VerifyBundledOnly,
    /// Source checkout / non-AppImage environment: check `.venv`/imports and
    /// offer `pip` auto-install.
    CheckAndAutoInstall,
}

/// Decides how startup should handle Python dependency checks for the current runtime.
pub fn python_startup_check_mode(
    is_appimage: bool,
    bundled_python: bool,
) -> PythonStartupCheckMode {
    if bundled_python {
        PythonStartupCheckMode::VerifyBundledOnly
    } else if is_appimage {
        PythonStartupCheckMode::SkipAppImageWithoutBundledPython
    } else {
        PythonStartupCheckMode::CheckAndAutoInstall
    }
}

/// True when running inside a Linux AppImage (`APPIMAGE` or `APPDIR` non-empty).
pub fn is_running_in_appimage() -> bool {
    std::env::var_os("APPIMAGE")
        .filter(|v| !v.is_empty())
        .is_some()
        || std::env::var_os("APPDIR")
            .filter(|v| !v.is_empty())
            .is_some()
}

/// Resolves the program name when it is one of the external tools; anything
/// else (absolute paths, `python`, shell builtins) passes through untouched.
fn resolve_known_program<S: AsRef<OsStr>>(program: S) -> OsString {
    let name = program.as_ref().to_string_lossy().to_string();
    match resolve_tool(&name) {
        Some(path) => path.into_os_string(),
        None => program.as_ref().to_os_string(),
    }
}

/// Hint for the Python bridges (`playlist_bridge.py`) so they find the real
/// SQLite database instead of guessing a Linux-only path.
///
/// The native path is the one Tauri uses for the `com.syncify.app`
/// identifier (`app_local_data_dir`); the legacy `<exe_dir>/data/syncify.db`
/// covers installs from before the move to OS app data. An explicit
/// `SYNCIFY_DB_PATH` in the environment always wins, so tests and portable
/// setups can point the bridges elsewhere. The path is returned even when the
/// file does not exist yet: callers check existence before using it.
pub fn db_path_hint() -> Option<PathBuf> {
    if let Some(configured) = std::env::var_os("SYNCIFY_DB_PATH").filter(|value| !value.is_empty())
    {
        return Some(PathBuf::from(configured));
    }

    let native = dirs::data_local_dir().map(|dir| dir.join("com.syncify.app").join("syncify.db"));
    if native.as_ref().is_some_and(|path| path.is_file()) {
        return native;
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let legacy = dir.join("data").join("syncify.db");
            if legacy.is_file() {
                return Some(legacy);
            }
        }
    }

    native
}

/// Publishes every resolved tool as `NAME_PATH` so child processes (Python
/// bridges, pyacoustid) find them without a `PATH` installation.
///
/// `SYNCIFY_DB_PATH` rides along for the same reason: bridge-local database
/// lookups used to hardcode `~/.local/share/com.syncify.app`, which only works
/// on Linux. Publishing the value the app actually uses keeps Windows and
/// custom profiles working.
pub trait CommandEnv {
    fn set_env(&mut self, key: String, value: PathBuf);
}

impl CommandEnv for std::process::Command {
    fn set_env(&mut self, key: String, value: PathBuf) {
        self.env(key, value);
    }
}

impl CommandEnv for tokio::process::Command {
    fn set_env(&mut self, key: String, value: PathBuf) {
        self.env(key, value);
    }
}

pub fn apply_bundled_tool_env<C: CommandEnv>(cmd: &mut C) {
    for tool in EXTERNAL_TOOLS {
        if let Some(path) = resolve_tool(tool) {
            cmd.set_env(format!("{}_PATH", tool.to_uppercase()), path);
        }
    }
    if let Some(db_path) = db_path_hint() {
        cmd.set_env("SYNCIFY_DB_PATH".to_string(), db_path);
    }
}

/// Applies `CREATE_NO_WINDOW` to a command that has not been spawned yet.
///
/// Thin delegation to `syncify_core_domain::process::configure_hidden` for the
/// blocking flavour. Kept as a no-op on non-Windows targets so a call site needs
/// no `cfg` at every use, exactly as before: there is no console window to
/// suppress, and `creation_flags` does not exist in `std::os::unix`.
///
/// The constant and its implementation live in `syncify-core-domain` because
/// `crates/` cannot see this file (the workspace dependency edge runs
/// `syncify-tauri` → crates, never back). The Tokio flavour shares the very same
/// `std::process::Command` body via `as_std_mut()` below.
pub fn configure_hidden(cmd: &mut std::process::Command) {
    syncify_core_domain::process::configure_hidden(cmd);
}

/// Applies `CREATE_NO_WINDOW` to a Tokio command that has not been spawned yet.
///
/// `tokio::process::Command` always holds a `std::process::Command` inside, and
/// before spawning the two are exactly the same object: setting `creation_flags`
/// on the borrowed `&mut std::process::Command` from `as_std_mut()` reaches the
/// handle the tokio wrapper later spawns. So this is one call into the shared
/// helper rather than a third copy of the flag (G-01b/G-06b).
pub fn configure_hidden_tokio(cmd: &mut tokio::process::Command) {
    syncify_core_domain::process::configure_hidden(cmd.as_std_mut());
}

/// Creates a `std::process::Command` configured with `CREATE_NO_WINDOW` on Windows
/// to prevent cmd.exe console popups.
pub fn create_std_command<S: AsRef<OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(resolve_known_program(program));
    configure_hidden(&mut cmd);
    cmd
}

/// Creates a `tokio::process::Command` configured with `CREATE_NO_WINDOW` on Windows
/// to prevent cmd.exe console popups.
pub fn create_tokio_command<S: AsRef<OsStr>>(program: S) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(resolve_known_program(program));
    configure_hidden_tokio(&mut cmd);
    cmd
}

/// Creates a `tokio::process::Command` configured with `PYTHONUNBUFFERED=1` and `PYTHONIOENCODING=utf-8`
pub fn create_python_tokio_command<S: AsRef<OsStr>>(
    program: S,
    scripts_dir: Option<&Path>,
) -> tokio::process::Command {
    let mut cmd = create_tokio_command(program);
    cmd.env("PYTHONUNBUFFERED", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
    apply_bundled_tool_env(&mut cmd);
    if let Some(dir) = scripts_dir {
        cmd.env("PYTHONPATH", dir);
        cmd.current_dir(dir);
    }
    cmd
}

/// Creates a `std::process::Command` configured with Python unbuffered environment
#[cfg(any(test, feature = "test-helpers"))]
pub fn create_python_std_command<S: AsRef<OsStr>>(
    program: S,
    scripts_dir: Option<&Path>,
) -> std::process::Command {
    let mut cmd = create_std_command(program);
    cmd.env("PYTHONUNBUFFERED", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
    apply_bundled_tool_env(&mut cmd);
    if let Some(dir) = scripts_dir {
        cmd.env("PYTHONPATH", dir);
        cmd.current_dir(dir);
    }
    cmd
}

/// Default timeout for asynchronous bridge operations (45 seconds)
pub const DEFAULT_BRIDGE_TIMEOUT: Duration = Duration::from_secs(45);

/// Default timeout for quick external tool availability/version probes (5 seconds)
pub const DEFAULT_TOOL_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs an asynchronous tool availability probe using `create_tokio_command` with
/// `Stdio::null()`, `kill_on_drop(true)`, and a bounded timeout.
///
/// Returns `true` only if the process exits with a success status before
/// `timeout_duration` elapses. Spawn errors, non-zero exits, and timeouts map to `false`.
pub async fn probe_tool_status<S: AsRef<OsStr>>(
    program: S,
    args: &[&str],
    timeout_duration: Duration,
) -> bool {
    let mut cmd = create_tokio_command(program);
    cmd.args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    matches!(
        tokio::time::timeout(timeout_duration, cmd.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

/// Runs an asynchronous tool probe using `create_tokio_command` with `kill_on_drop(true)`
/// and a bounded timeout, returning the captured `Output` when the command finishes in time.
///
/// Spawn errors and timeouts map to `None`.
pub async fn probe_tool_output<S: AsRef<OsStr>>(
    program: S,
    args: &[&str],
    timeout_duration: Duration,
) -> Option<std::process::Output> {
    let mut cmd = create_tokio_command(program);
    cmd.args(args).kill_on_drop(true);
    tokio::time::timeout(timeout_duration, cmd.output())
        .await
        .ok()
        .and_then(Result::ok)
}

/// Runs an asynchronous tokio process command with a timeout guard
#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_command_with_timeout(
    mut cmd: tokio::process::Command,
    timeout_duration: Duration,
) -> Result<std::process::Output, String> {
    match tokio::time::timeout(timeout_duration, cmd.output()).await {
        Ok(res) => res.map_err(|e| format!("Command execution failed: {}", e)),
        Err(_) => Err(format!(
            "Command timed out after {} seconds",
            timeout_duration.as_secs()
        )),
    }
}

#[cfg(test)]
mod python_startup_mode_tests {
    use super::{python_startup_check_mode, PythonStartupCheckMode};

    #[test]
    fn appimage_without_bundled_python_skips_venv_and_pip_checks() {
        assert_eq!(
            python_startup_check_mode(true, false),
            PythonStartupCheckMode::SkipAppImageWithoutBundledPython
        );
    }

    #[test]
    fn bundled_python_always_verifies_bundled_only() {
        assert_eq!(
            python_startup_check_mode(true, true),
            PythonStartupCheckMode::VerifyBundledOnly
        );
        assert_eq!(
            python_startup_check_mode(false, true),
            PythonStartupCheckMode::VerifyBundledOnly
        );
    }

    #[test]
    fn non_appimage_checkout_checks_venv_and_allows_auto_install() {
        assert_eq!(
            python_startup_check_mode(false, false),
            PythonStartupCheckMode::CheckAndAutoInstall
        );
    }
}
