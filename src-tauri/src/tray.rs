//! System Tray Module for Syncify (Tauri v2)
//!
//! Handles system tray icon, context menu, window toggling, and desktop notifications.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Runtime, State,
};

// Real commands executed by the tray menu (IN-4) and the sync engine shared
// with the `sync_service` Tauri command, plus the canonical notification
// payload published on `syncify:notification`.
use crate::commands::{perform_sync_service_with_emitter, AppNotification, NotificationCategory};
use crate::sync::outcome::{summarize_alerts, AccountSyncReport};
// `reg.exe` es un binario de consola: sin `CREATE_NO_WINDOW` Windows le abre una
// ventana propia encima de la app cada vez que se consulta o cambia el autoinicio.
use crate::cmd_utils::create_std_command;
use crate::tray_dispatch::{self, DrainOutcome, MenuSnapshot, TrayCoordinator, TrayPending};

pub const SYNCIFY_TRAY_ID: &str = "syncify-tray";

static CLOSE_TO_TRAY: AtomicBool = AtomicBool::new(true);

/// Whether desktop notifications are enabled (Item 32). Mirrors the persisted
/// `notifications_enabled` preference so the tray menu can render the toggle
/// without blocking on the database.
static NOTIFICATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

/// Last activity state rendered in the tray menu, kept so the notifications
/// toggle can rebuild the menu without losing the status/pause items.
static LAST_MENU_DOWNLOADING: AtomicBool = AtomicBool::new(false);
static LAST_MENU_DOWNLOAD_COUNT: AtomicUsize = AtomicUsize::new(0);
static LAST_MENU_SYNC_SERVICE: Mutex<Option<String>> = Mutex::new(None);

/// Sets whether closing the main window minimizes to tray instead of exiting.
pub fn set_close_to_tray(enabled: bool) {
    CLOSE_TO_TRAY.store(enabled, Ordering::Relaxed);
}

/// Returns whether close to tray is enabled.
pub fn is_close_to_tray_enabled() -> bool {
    CLOSE_TO_TRAY.load(Ordering::Relaxed)
}

/// Label de la ventana principal (la única sin label explícito en
/// `tauri.conf.json`).
pub const MAIN_WINDOW_LABEL: &str = "main";

/// `true` si cerrar la ventana `label` debe ocultarla en la bandeja. Solo la
/// principal: ocultar una ventana de login la dejaba viva y su intento no se
/// cancelaba nunca (#486).
pub fn should_hide_on_close(label: &str) -> bool {
    close_to_tray_applies(label, is_close_to_tray_enabled())
}

fn close_to_tray_applies(label: &str, enabled: bool) -> bool {
    enabled && label == MAIN_WINDOW_LABEL
}

/// Sets whether desktop notifications are shown (Item 32 toggle).
pub fn set_notifications_enabled(enabled: bool) {
    NOTIFICATIONS_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Returns whether desktop notifications are enabled.
pub fn is_notifications_enabled() -> bool {
    NOTIFICATIONS_ENABLED.load(Ordering::Relaxed)
}

// ─────────────────────────────────────────────────────────────────────────────
// STARTUP BEHAVIOR PERSISTENCE
// ─────────────────────────────────────────────────────────────────────────────

/// `settings` table keys that the tray reads back on every call.
const KV_CLOSE_TO_TRAY: &str = "close_to_tray";
const KV_START_MINIMIZED: &str = "start_minimized";
const KV_START_ON_BOOT: &str = "start_on_boot";
/// Ítem 32: el toggle del menú de bandeja persiste aquí.
const KV_NOTIFICATIONS_ENABLED: &str = "notifications_enabled";

const KV_NOTIFY_DOWNLOAD_COMPLETE: &str = "notify_download_complete";
const KV_NOTIFY_SYNC_COMPLETE: &str = "notify_sync_complete";
const KV_NOTIFY_ERRORS: &str = "notify_errors";
const KV_NOTIFY_UPDATES: &str = "notify_updates";
const KV_NOTIFICATION_SOUND: &str = "notification_sound";
const KV_NOTIFY_WHEN_VISIBLE: &str = "notify_when_visible";

fn kv_bool(raw: Option<&String>, default: bool) -> bool {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "true" || v == "1" => true,
        Some(v) if v == "false" || v == "0" => false,
        _ => default,
    }
}

/// Read the startup preferences back from the database.
///
/// `TraySettings::default()` is only the fallback for keys that were never
/// saved: returning defaults unconditionally made `get_tray_settings` disagree
/// with what the user had actually chosen, and the frontend then re-sent those
/// defaults on every save.
pub async fn load_tray_settings(db: &crate::DbPool) -> TraySettings {
    try_load_tray_settings(db).await.unwrap_or_else(|e| {
        tracing::warn!("Could not read tray settings from the database: {}", e);
        TraySettings::default()
    })
}

/// [`load_tray_settings`] for callers that write the result back: a failed read
/// is an error, never the defaults dressed up as the saved choices.
pub async fn try_load_tray_settings(db: &crate::DbPool) -> Result<TraySettings, String> {
    let defaults = TraySettings::default();
    let keys = vec![
        KV_CLOSE_TO_TRAY.to_string(),
        KV_START_MINIMIZED.to_string(),
        KV_START_ON_BOOT.to_string(),
        KV_NOTIFICATIONS_ENABLED.to_string(),
        KV_NOTIFY_DOWNLOAD_COMPLETE.to_string(),
        KV_NOTIFY_SYNC_COMPLETE.to_string(),
        KV_NOTIFY_ERRORS.to_string(),
        KV_NOTIFY_UPDATES.to_string(),
        KV_NOTIFICATION_SOUND.to_string(),
        KV_NOTIFY_WHEN_VISIBLE.to_string(),
    ];

    crate::commands::perform_get_kv_settings(db, keys)
        .await
        .map(|map| TraySettings {
            close_to_tray: kv_bool(map.get(KV_CLOSE_TO_TRAY), defaults.close_to_tray),
            start_minimized: kv_bool(map.get(KV_START_MINIMIZED), defaults.start_minimized),
            start_on_boot: kv_bool(map.get(KV_START_ON_BOOT), defaults.start_on_boot),
            notifications_enabled: kv_bool(
                map.get(KV_NOTIFICATIONS_ENABLED),
                defaults.notifications_enabled,
            ),
            notify_download_complete: kv_bool(
                map.get(KV_NOTIFY_DOWNLOAD_COMPLETE),
                defaults.notify_download_complete,
            ),
            notify_sync_complete: kv_bool(
                map.get(KV_NOTIFY_SYNC_COMPLETE),
                defaults.notify_sync_complete,
            ),
            notify_errors: kv_bool(map.get(KV_NOTIFY_ERRORS), defaults.notify_errors),
            notify_updates: kv_bool(map.get(KV_NOTIFY_UPDATES), defaults.notify_updates),
            notification_sound: kv_bool(
                map.get(KV_NOTIFICATION_SOUND),
                defaults.notification_sound,
            ),
            notify_when_visible: kv_bool(
                map.get(KV_NOTIFY_WHEN_VISIBLE),
                defaults.notify_when_visible,
            ),
            ..defaults
        })
}

// ─────────────────────────────────────────────────────────────────────────────
// AUTO-START REGISTRATION
// ─────────────────────────────────────────────────────────────────────────────

/// Names of the OS autostart artifacts Syncify writes.
pub const LINUX_AUTOSTART_FILE: &str = "syncify.desktop";
pub const MACOS_AUTOSTART_FILE: &str = "com.syncify.app.plist";
pub const WINDOWS_AUTOSTART_VALUE: &str = "Syncify";
pub const WINDOWS_AUTOSTART_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// Quote and escape one argument for a `Desktop Entry` `Exec=` line.
///
/// The freedesktop spec requires quoting when the value contains spaces or
/// reserved characters, and a literal `%` must be doubled (it introduces field
/// codes). AppImages usually live under `~/Applications` or `~/Descargas`,
/// paths that very often contain spaces.
fn desktop_entry_exec_arg(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for ch in arg.chars() {
        match ch {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(ch);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

/// Contents of the XDG autostart entry. Kept pure so it can be asserted.
pub fn linux_autostart_desktop_entry(exe: &Path) -> String {
    let exec = desktop_entry_exec_arg(&exe.display().to_string());
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Syncify\n\
         Comment=Sync library manager\n\
         Exec={}\n\
         Icon=syncify\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec
    )
}

/// Contents of the per-user launch agent. Kept pure so it can be asserted.
pub fn macos_autostart_plist(exe: &Path) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20 <key>Label</key>\n\
         \x20 <string>com.syncify.app</string>\n\
         \x20 <key>ProgramArguments</key>\n\
         \x20 <array>\n\
         \x20   <string>{}</string>\n\
         \x20 </array>\n\
         \x20 <key>RunAtLoad</key>\n\
         \x20 <true/>\n\
         \x20 <key>KeepAlive</key>\n\
         \x20 <false/>\n\
         </dict>\n\
         </plist>\n",
        exe.display()
    )
}

/// Registry payload for the Windows `Run` key: an install path is very often
/// quoted already, so only add quotes when they are missing.
pub fn windows_autostart_command(exe: &Path) -> String {
    let raw = exe.display().to_string();
    if raw.starts_with('"') && raw.ends_with('"') {
        raw
    } else {
        format!("\"{}\"", raw)
    }
}

fn linux_autostart_path() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|c| c.join("autostart").join(LINUX_AUTOSTART_FILE))
        .ok_or_else(|| "Could not resolve the user configuration directory".to_string())
}

fn macos_autostart_path() -> Result<PathBuf, String> {
    dirs::home_dir()
        .map(|h| {
            h.join("Library")
                .join("LaunchAgents")
                .join(MACOS_AUTOSTART_FILE)
        })
        .ok_or_else(|| "Could not resolve the user home directory".to_string())
}

fn write_or_remove(path: &Path, contents: Option<String>) -> Result<(), String> {
    match contents {
        Some(body) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
            }
            std::fs::write(path, body)
                .map_err(|e| format!("Failed to write {}: {}", path.display(), e))
        }
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Failed to remove {}: {}", path.display(), e)),
        },
    }
}

fn windows_autostart(exe: &Path, enabled: bool) -> Result<(), String> {
    // `reg.exe` es un binario de consola: sin `CREATE_NO_WINDOW` Windows le abre
    // una ventana propia encima de la app cada vez que se cambia el autoinicio.
    let mut command = create_std_command("reg");
    if enabled {
        command
            .arg("add")
            .arg(WINDOWS_AUTOSTART_RUN_KEY)
            .arg("/v")
            .arg(WINDOWS_AUTOSTART_VALUE)
            .arg("/t")
            .arg("REG_SZ")
            .arg("/d")
            .arg(windows_autostart_command(exe))
            .arg("/f");
    } else {
        command
            .arg("delete")
            .arg(WINDOWS_AUTOSTART_RUN_KEY)
            .arg("/v")
            .arg(WINDOWS_AUTOSTART_VALUE)
            .arg("/f");
    }

    let status = command
        .status()
        .map_err(|e| format!("Failed to run reg.exe: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "reg.exe returned {} for the autostart entry",
            status
        ))
    }
}

/// Choose the executable an autostart entry must point at.
///
/// Under an AppImage, `current_exe()` resolves inside the ephemeral mount point
/// (`/tmp/.mount_xxxx`), which no longer exists at the next login; `$APPIMAGE`
/// holds the real, stable path in that case.
pub fn pick_autostart_exe(
    appimage: Option<PathBuf>,
    current_exe: Option<PathBuf>,
) -> Result<PathBuf, String> {
    appimage
        .or(current_exe)
        .ok_or_else(|| "Could not resolve the executable path".to_string())
}

/// Resolve the executable to register, honouring `$APPIMAGE` when present.
pub fn resolve_autostart_exe() -> Result<PathBuf, String> {
    let appimage = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty());
    pick_autostart_exe(appimage, std::env::current_exe().ok())
}

/// Enable or disable launching Syncify at login for the current user.
pub fn apply_autostart(exe: &Path, enabled: bool) -> Result<(), String> {
    if cfg!(target_os = "windows") {
        windows_autostart(exe, enabled)
    } else if cfg!(target_os = "macos") {
        write_or_remove(
            &macos_autostart_path()?,
            enabled.then(|| macos_autostart_plist(exe)),
        )
    } else {
        write_or_remove(
            &linux_autostart_path()?,
            enabled.then(|| linux_autostart_desktop_entry(exe)),
        )
    }
}

/// Whether the OS currently has a Syncify autostart entry registered.
pub fn is_autostart_enabled() -> bool {
    if cfg!(target_os = "windows") {
        create_std_command("reg")
            .arg("query")
            .arg(WINDOWS_AUTOSTART_RUN_KEY)
            .arg("/v")
            .arg(WINDOWS_AUTOSTART_VALUE)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    } else if cfg!(target_os = "macos") {
        macos_autostart_path().map(|p| p.exists()).unwrap_or(false)
    } else {
        linux_autostart_path().map(|p| p.exists()).unwrap_or(false)
    }
}

/// Tray icon states
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum TrayState {
    #[default]
    Default,
    Downloading,
    Syncing,
    Error,
    Paused,
}

/// Tray and application behavior settings from frontend
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraySettings {
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub start_on_boot: bool,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub notify_download_complete: bool,
    #[serde(default = "default_true")]
    pub notify_sync_complete: bool,
    #[serde(default = "default_true")]
    pub notify_errors: bool,
    #[serde(default = "default_true")]
    pub notify_updates: bool,
    #[serde(default)]
    pub notification_sound: bool,
    #[serde(default)]
    pub notify_when_visible: bool,
    #[serde(default = "default_true")]
    pub show_tray_icon: bool,
    #[serde(default = "default_icon_style")]
    pub tray_icon_style: String,
}

fn default_true() -> bool {
    true
}

/// Whether an in-app alert is allowed by the persisted category preferences.
/// The UI still aggregates per-track activity; this controls the backend event
/// rather than using the tray-only global `notifications_enabled` flag.
pub async fn notification_category_enabled(
    db: &crate::DbPool,
    category: &str,
    is_error: bool,
) -> bool {
    let settings = load_tray_settings(db).await;
    if !settings.notifications_enabled {
        return false;
    }
    if is_error {
        return settings.notify_errors;
    }
    match category {
        "download" => settings.notify_download_complete,
        "sync" => settings.notify_sync_complete,
        "updates" => settings.notify_updates,
        _ => true,
    }
}

fn default_icon_style() -> String {
    "color".to_string()
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            start_minimized: false,
            start_on_boot: false,
            notifications_enabled: true,
            notify_download_complete: true,
            notify_sync_complete: true,
            notify_errors: true,
            notify_updates: true,
            notification_sound: false,
            notify_when_visible: false,
            show_tray_icon: true,
            tray_icon_style: "color".to_string(),
        }
    }
}

/// Build the tray context menu
pub fn build_tray_menu<R: Runtime>(
    app: &AppHandle<R>,
    is_visible: bool,
    is_downloading: bool,
    download_count: usize,
    sync_service: Option<&str>,
) -> Result<Menu<R>, tauri::Error> {
    let menu = Menu::new(app)?;

    let toggle_text = if is_visible {
        "Hide Syncify"
    } else {
        "Show Syncify"
    };
    let toggle_id = if is_visible { "hide" } else { "show" };
    // Keep the open action available even while the window is already visible.
    let open_item = MenuItem::with_id(app, "open", "Open Syncify", true, None::<&str>)?;
    menu.append(&open_item)?;

    let toggle_item = MenuItem::with_id(app, toggle_id, toggle_text, true, None::<&str>)?;
    menu.append(&toggle_item)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    menu.append(&sep1)?;

    let status_submenu = Submenu::new(app, "Status", true)?;
    if let Some(service) = sync_service {
        let sync_item = MenuItem::with_id(
            app,
            "status_sync",
            format!("Syncing {}...", service),
            false,
            None::<&str>,
        )?;
        status_submenu.append(&sync_item)?;
    }
    if is_downloading && download_count > 0 {
        let dl_item = MenuItem::with_id(
            app,
            "status_download",
            format!("Downloading {} tracks", download_count),
            false,
            None::<&str>,
        )?;
        status_submenu.append(&dl_item)?;
    }
    if sync_service.is_none() && !is_downloading {
        let idle_item =
            MenuItem::with_id(app, "status_idle", "All caught up", false, None::<&str>)?;
        status_submenu.append(&idle_item)?;
    }
    menu.append(&status_submenu)?;

    let sep2 = PredefinedMenuItem::separator(app)?;
    menu.append(&sep2)?;

    let (pause_id, pause_text) = if is_downloading {
        ("pause_downloads", "Pause All Downloads")
    } else {
        ("resume_downloads", "Resume Downloads")
    };
    let pause_item = MenuItem::with_id(app, pause_id, pause_text, true, None::<&str>)?;
    menu.append(&pause_item)?;

    let sync_item = MenuItem::with_id(app, "sync_all", "Sync All Services", true, None::<&str>)?;
    menu.append(&sync_item)?;

    let sep3 = PredefinedMenuItem::separator(app)?;
    menu.append(&sep3)?;

    // Ítem 32: toggle de notificaciones nativas del menú de bandeja.
    let notifications_item = CheckMenuItem::with_id(
        app,
        "toggle_notifications",
        "Desktop Notifications",
        true,
        is_notifications_enabled(),
        None::<&str>,
    )?;
    menu.append(&notifications_item)?;

    let settings_item = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    menu.append(&settings_item)?;

    // IN-4: the former 'Check for Updates' item was removed — it depended on
    // a dead 'tray-action' emit and no update-check command exists in Rust.

    let sep4 = PredefinedMenuItem::separator(app)?;
    menu.append(&sep4)?;

    let quit_item = MenuItem::with_id(app, "quit", "Quit Syncify", true, None::<&str>)?;
    menu.append(&quit_item)?;

    Ok(menu)
}

/// Initializes the system tray icon and menu for Tauri v2
pub fn setup_system_tray<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<TrayIcon<R>, Box<dyn std::error::Error>> {
    let menu = build_tray_menu(app, true, false, 0, None)?;

    let mut builder = TrayIconBuilder::with_id(SYNCIFY_TRAY_ID)
        .menu(&menu)
        .tooltip("Syncify")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            handle_menu_click(app, event.id.as_ref());
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                toggle_main_window(app);
            }
        });

    if let Some(default_icon) = app.default_window_icon() {
        builder = builder.icon(default_icon.clone());
    }

    let tray = builder.build(app)?;
    tracing::info!("System tray initialized successfully");
    Ok(tray)
}

/// Run a tray initialization routine, containing any panic it may raise.
///
/// The `tray-icon` crate loads `libayatana-appindicator3` via FFI at build time
/// and `libappindicator-sys` panics (instead of returning an error) when the
/// shared library is not installed on the system. `catch_unwind` contains that
/// panic so the application can degrade gracefully to a tray-less mode.
///
/// TASK-154: graceful degradation when libayatana-appindicator3 is missing.
pub fn catch_tray_panic<T>(
    f: impl FnOnce() -> Result<T, Box<dyn std::error::Error>>,
) -> Result<T, Box<dyn std::error::Error>> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic while initializing the system tray".to_string()
            };
            Err(format!(
                "system tray initialization panicked (libayatana-appindicator3 missing?): {}",
                msg
            )
            .into())
        }
    }
}

/// Panic-isolated wrapper around [`setup_system_tray`].
///
/// Returns a controlled error (never panics) if the tray cannot be created,
/// including when the underlying appindicator FFI panics.
pub fn setup_system_tray_isolated<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<(), Box<dyn std::error::Error>> {
    match catch_tray_panic(|| setup_system_tray(app).map(|_tray| ())) {
        Ok(()) => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                apply_startup_window_preference(&handle).await;
            });
            Ok(())
        }
        Err(e) => {
            // Without a tray icon there is no way to bring the window back, so
            // closing it would hide the only surface of a process that keeps
            // running. Fall back to closing the app instead.
            set_close_to_tray(false);
            Err(e)
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// AUTOSTART VIA tauri-plugin-autostart (ÍTEM 31)
// ─────────────────────────────────────────────────────────────────────────────

/// Apply the `start_on_boot` preference through the registered autostart
/// plugin (Item 31). The manual desktop-entry/plist/Run-key writer above stays
/// as fallback for environments where the plugin fails.
pub fn apply_autostart_via_plugin<R: Runtime>(
    app: &AppHandle<R>,
    enabled: bool,
) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled {
        manager.enable().map_err(|e| e.to_string())
    } else {
        manager.disable().map_err(|e| e.to_string())
    }
}

/// Whether the OS currently has the app registered for autostart, asking the
/// plugin first and the manual artifacts as fallback.
pub fn is_autostart_enabled_via_plugin<R: Runtime>(app: &AppHandle<R>) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or_else(|e| {
        tracing::warn!(
            "Plugin autostart check failed, falling back to manual artifacts: {}",
            e
        );
        is_autostart_enabled()
    })
}

/// Apply the persisted `close_to_tray` and `start_minimized` preferences.
///
/// Runs right after the tray comes up so the window state matches what the user
/// asked for instead of the runtime defaults.
async fn apply_startup_window_preference<R: Runtime>(app: &AppHandle<R>) {
    let settings = load_tray_settings(&app.state::<crate::AppState>().db).await;
    set_close_to_tray(settings.close_to_tray);
    set_notifications_enabled(settings.notifications_enabled);
    if settings.start_minimized {
        // Ítem 31: arrancar oculto en la bandeja cuando start_minimized está activo.
        hide_main_window(app);
    }
    // Re-registering an entry that the OS lost (AppImage moved, new machine,
    // user cleaned the autostart folder), or removing one that a restored backup
    // turned off, keeps the saved choice true without waiting for the user to
    // toggle the switch again.
    let saved = crate::commands::perform_get_kv_settings(
        &app.state::<crate::AppState>().db,
        vec![KV_START_ON_BOOT.to_string()],
    )
    .await
    .ok()
    .and_then(|map| map.get(KV_START_ON_BOOT).cloned());
    if let Some(enabled) =
        autostart_reconcile(saved.as_deref(), is_autostart_enabled_via_plugin(app))
    {
        let manual_fallback = |e: String| {
            tracing::warn!(
                "Plugin autostart reconciliation failed ({}), using manual artifacts",
                e
            );
            resolve_autostart_exe().and_then(|exe| apply_autostart(&exe, enabled))
        };
        match apply_autostart_via_plugin(app, enabled).or_else(manual_fallback) {
            Ok(()) => tracing::info!("Autostart entry reconciled (enabled: {})", enabled),
            Err(e) => tracing::warn!("Could not reconcile the autostart entry: {}", e),
        }
    }
}

/// What startup must do with the OS autostart entry. Only an explicitly saved
/// choice acts: a missing or unreadable preference touches nothing.
fn autostart_reconcile(saved: Option<&str>, registered: bool) -> Option<bool> {
    let wanted = match saved {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        _ => return None,
    };
    (wanted != registered).then_some(wanted)
}

/// Toggle main window visibility
pub fn toggle_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let is_visible = window.is_visible().unwrap_or(false);
        if is_visible {
            let _ = window.hide();
        } else {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }
}

/// Show and focus the main window
pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Hide the main window
pub fn hide_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

/// Handle context menu clicks
///
/// Every action executes its real implementation directly in Rust (IN-4):
/// the former `tray-action` events had no listener in the UI, which left
/// pause/resume/sync inoperative and has since been removed.
pub fn handle_menu_click<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        "toggle" => {
            toggle_main_window(app);
        }
        "open" | "show" => {
            show_main_window(app);
        }
        "hide" => {
            hide_main_window(app);
        }
        "pause_downloads" => {
            // Pausa manual: el usuario pasa a ser el dueño de la pausa y el
            // watcher del entorno (ítem 28) no la levantará por su cuenta.
            crate::system_conditions::notify_user_pause();
            crate::commands::pause_downloads(app.state::<crate::AppState>());
        }
        "resume_downloads" => {
            crate::system_conditions::notify_user_resume();
            crate::commands::resume_downloads(app.state::<crate::AppState>());
        }
        "sync_all" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = sync_all_services(&app).await {
                    tracing::error!("Tray 'Sync All Services' failed: {}", e);
                }
            });
        }
        "toggle_notifications" => {
            // Ítem 32: alternar, persistir y reconstruir el menú para reflejar
            // el estado actualizado.
            let new_value = !is_notifications_enabled();
            set_notifications_enabled(new_value);

            let db = app.state::<crate::AppState>().db.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = crate::commands::perform_save_setting(
                    &db,
                    "notifications_enabled".to_string(),
                    new_value.to_string(),
                )
                .await
                {
                    tracing::warn!("Could not persist notifications_enabled: {}", e);
                }
            });

            if let Err(e) = rebuild_tray_menu(app) {
                tracing::warn!(
                    "Could not rebuild the tray menu after the notifications toggle: {}",
                    e
                );
            }
            let _ = app.emit(
                "tray-settings-changed",
                serde_json::json!({ "notifications_enabled": new_value }),
            );
        }
        "settings" => {
            show_main_window(app);
            // Ítem 48: el listener de App.vue navega a Settings con este evento
            // (nombre literal acordado entre carriles).
            let _ = app.emit("tray-open-settings", ());
        }
        "quit" => {
            app.exit(0);
        }
        _ => {}
    }
}

/// Resultado de «Sync all»: cuántas cuentas terminaron y por qué fallaron las demás.
#[derive(Debug, Default, serde::Serialize)]
pub struct SyncAllOutcome {
    pub synced: usize,
    pub failures: Vec<String>,
}

/// Run a full sync across every active service (tray 'Sync All Services').
///
/// Uses the same engine as the `sync_service` Tauri command
/// (`perform_sync_service_with_emitter`), so progress events reach the UI
/// through the canonical channels. When an account fails, ends partial or needs
/// reauthentication, a summary notification is published on
/// the canonical `syncify:notification` channel; a clean sync stays silent.
///
/// The accounts go through the scheduler's per-service queue (#463): accounts
/// of one service run one after another, different services run in parallel,
/// and each account asks for its turn with `request_manual_turn`. A press that
/// meets a running sync of the same service (scheduled or a previous press)
/// is queued behind it instead of being dropped or running in parallel.
pub async fn sync_all_services<R: Runtime>(app: &AppHandle<R>) -> Result<SyncAllOutcome, String> {
    let db = app.state::<crate::AppState>().db.clone();

    let accounts = crate::sync::profile::active_participating_accounts(&db)
        .await
        .map_err(|e| format!("Failed to list participating accounts: {}", e))?;

    if accounts.is_empty() {
        tracing::info!("Tray 'Sync All Services': no participating active accounts");
        return Ok(SyncAllOutcome::default());
    }

    // Cada cuenta corre por separado: un fallo o un 401/403 detiene solo esa
    // cuenta y las demás continúan (ADR-0006, decisión 20). La cuenta va
    // explícita: el motor no la adivina por `is_active`, así que una cuenta
    // pausada nunca entra por la puerta de atrás.
    let db = &db;
    let results = crate::sync_scheduler::drain_by_service(accounts, |account_id, service| {
        Box::pin(async move {
            crate::sync_scheduler::request_manual_turn(
                &service,
                Some(account_id),
                Some(app),
                perform_sync_service_with_emitter(db, &service, Some(account_id), None, Some(app)),
            )
            .await
        })
    })
    .await;

    let mut outcome = SyncAllOutcome::default();
    let mut reports = Vec::with_capacity(results.len());
    for (_account_id, service, result) in &results {
        match result {
            Ok(_) => outcome.synced += 1,
            Err(e) => {
                tracing::warn!("Tray sync of '{}' failed: {}", service, e);
                outcome.failures.push(format!("{}: {}", service, e));
            }
        }
        reports.push(AccountSyncReport::from_result(service, result));
    }

    // Solo avisan fallos, parciales y reautenticación (decisión 21, #79): un
    // sync correcto no interrumpe.
    if let Some(summary) = summarize_alerts(&reports) {
        let notification = AppNotification::new(
            summary.kind,
            summary.title,
            summary.message,
            NotificationCategory::Sync,
            None,
        );
        let _ = app.emit("syncify:notification", &notification);
    }

    Ok(outcome)
}

/// Update tray icon based on state
pub fn update_tray_icon_state<R: Runtime>(app: &AppHandle<R>, state: TrayState) {
    tracing::debug!("Tray icon state changed to: {:?}", state);

    let tooltip = match state {
        TrayState::Default => "Syncify - Ready",
        TrayState::Downloading => "Syncify - Downloading",
        TrayState::Syncing => "Syncify - Syncing",
        TrayState::Error => "Syncify - Error occurred",
        TrayState::Paused => "Syncify - Downloads paused",
    }
    .to_string();

    // Toda mutación de la bandeja pasa por `tray_dispatch` (#848): se funde con
    // las pendientes y se aplica en el hilo principal sin reentrar en el
    // `RefCell` de `tray-icon`.
    if TRAY_COORDINATOR.submit_tooltip(tooltip) {
        schedule_tray_drain(app);
    }
}

/// Coordinador único de las mutaciones de bandeja (menú y tooltip).
static TRAY_COORDINATOR: TrayCoordinator = TrayCoordinator::new();

/// Pide al hilo principal que vacíe lo pendiente de la bandeja.
fn schedule_tray_drain<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    if let Err(e) = app.run_on_main_thread(move || run_tray_drain(&handle)) {
        // Sin bucle de eventos no habrá vaciado: soltar la marca para que una
        // petición posterior pueda reprogramar.
        TRAY_COORDINATOR.abandon_schedule();
        tracing::warn!("Could not schedule the tray update: {}", e);
    }
}

/// Se ejecuta en el hilo principal. Si ya hay una llamada a la bandeja en esta
/// pila, no la reentra: se reprograma desde otro hilo para que el cierre caiga
/// en una vuelta posterior del bucle de eventos (`run_on_main_thread` ejecuta
/// en línea cuando ya se está en el hilo principal, así que reprogramar desde
/// aquí mismo recursaría).
fn run_tray_drain<R: Runtime>(app: &AppHandle<R>) {
    match tray_dispatch::drain(&TRAY_COORDINATOR, |pending| {
        apply_tray_pending(app, pending)
    }) {
        DrainOutcome::Done { panics, .. } => {
            if panics > 0 {
                tracing::error!(
                    panics,
                    "Tray update panicked; contained so the app keeps running"
                );
            }
        }
        DrainOutcome::Reentrant => {
            tracing::debug!("Tray update re-entered a tray call; deferring it");
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                schedule_tray_drain(&handle);
            });
        }
    }
}

/// Aplica a la bandeja real un lote ya fundido. Cada operación va contenida:
/// el fallo (o panic) de una no impide la otra ni aborta la app.
fn apply_tray_pending<R: Runtime>(app: &AppHandle<R>, pending: TrayPending) {
    let Some(tray) = app.tray_by_id(SYNCIFY_TRAY_ID) else {
        return;
    };
    if let Some(snapshot) = pending.menu {
        let result = tray_dispatch::contain_tray_panic("tray set_menu", || {
            let menu = build_tray_menu(
                app,
                snapshot.is_visible,
                snapshot.is_downloading,
                snapshot.download_count,
                snapshot.sync_service.as_deref(),
            )
            .map_err(|e| e.to_string())?;
            tray.set_menu(Some(menu)).map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            tracing::warn!("Failed to update tray menu: {}", e);
        }
    }
    if let Some(tooltip) = pending.tooltip {
        let result = tray_dispatch::contain_tray_panic("tray set_tooltip", || {
            tray.set_tooltip(Some(tooltip.as_str()))
                .map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            tracing::warn!("Failed to update tray tooltip: {}", e);
        }
    }
}

/// Update tray menu with current status
///
/// No toca la bandeja en el hilo que llama: deja el estado pedido en el
/// coordinador (gana el último) y programa su aplicación en el hilo principal.
pub fn update_tray_menu<R: Runtime>(
    app: &AppHandle<R>,
    is_visible: bool,
    is_downloading: bool,
    download_count: usize,
    sync_service: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Snapshot for rebuild_tray_menu: the notifications toggle re-renders the
    // menu with the same activity state.
    LAST_MENU_DOWNLOADING.store(is_downloading, Ordering::Relaxed);
    LAST_MENU_DOWNLOAD_COUNT.store(download_count, Ordering::Relaxed);
    if let Ok(mut guard) = LAST_MENU_SYNC_SERVICE.lock() {
        *guard = sync_service.map(str::to_string);
    }

    let snapshot = MenuSnapshot {
        is_visible,
        is_downloading,
        download_count,
        sync_service: sync_service.map(str::to_string),
    };
    if TRAY_COORDINATOR.submit_menu(snapshot) {
        schedule_tray_drain(app);
    }
    Ok(())
}

/// Rebuild the tray menu keeping the last known activity state (used by the
/// notifications toggle so the checkmark refreshes in place).
fn rebuild_tray_menu<R: Runtime>(app: &AppHandle<R>) -> Result<(), Box<dyn std::error::Error>> {
    let is_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(true);
    update_tray_menu(
        app,
        is_visible,
        LAST_MENU_DOWNLOADING.load(Ordering::Relaxed),
        LAST_MENU_DOWNLOAD_COUNT.load(Ordering::Relaxed),
        LAST_MENU_SYNC_SERVICE
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .as_deref(),
    )
}

// ─────────────────────────────────────────────────────────────────────────────
// TAURI COMMANDS
// ─────────────────────────────────────────────────────────────────────────────

/// Tauri command to update tray icon from frontend
#[tauri::command]
pub async fn update_tray_icon<R: Runtime>(
    app: AppHandle<R>,
    state: TrayState,
) -> Result<(), String> {
    update_tray_icon_state(&app, state);
    Ok(())
}

/// Tauri command to update tray status (menu & notifications)
#[tauri::command]
pub async fn update_tray_status<R: Runtime>(
    app: AppHandle<R>,
    is_downloading: bool,
    download_count: usize,
    sync_service: Option<String>,
) -> Result<(), String> {
    let is_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(true);

    if let Err(e) = update_tray_menu(
        &app,
        is_visible,
        is_downloading,
        download_count,
        sync_service.as_deref(),
    ) {
        tracing::warn!("Failed to update tray menu: {}", e);
    }
    Ok(())
}

/// Tauri command to update tray settings from frontend
#[tauri::command]
pub async fn update_tray_settings<R: Runtime>(
    app: AppHandle<R>,
    settings: TraySettings,
) -> Result<(), String> {
    let db = app.state::<crate::AppState>().db.clone();
    for (key, value) in [
        (
            KV_NOTIFY_DOWNLOAD_COMPLETE,
            settings.notify_download_complete,
        ),
        (KV_NOTIFY_SYNC_COMPLETE, settings.notify_sync_complete),
        (KV_NOTIFY_ERRORS, settings.notify_errors),
        (KV_NOTIFY_UPDATES, settings.notify_updates),
        (KV_NOTIFICATION_SOUND, settings.notification_sound),
        (KV_NOTIFY_WHEN_VISIBLE, settings.notify_when_visible),
        (KV_NOTIFICATIONS_ENABLED, settings.notifications_enabled),
    ] {
        crate::commands::perform_save_setting(&db, key.to_string(), value.to_string()).await?;
    }
    set_close_to_tray(settings.close_to_tray);
    set_notifications_enabled(settings.notifications_enabled);

    if let Some(tray) = app.tray_by_id(SYNCIFY_TRAY_ID) {
        if let Err(e) = tray.set_visible(settings.show_tray_icon) {
            tracing::warn!("Failed to set tray visibility: {}", e);
        }
    }

    // Ítem 31: `start_on_boot` is persisted by the frontend in the same batch,
    // but the OS entry only exists if it is (re)registered here; a saved
    // preference that was never applied to the system was exactly the dead
    // toggle it looked like. The autostart plugin is the primary mechanism and
    // the manual desktop-entry writer is the fallback.
    if let Err(e) = apply_autostart_via_plugin(&app, settings.start_on_boot) {
        tracing::warn!(
            "Plugin autostart failed ({}), falling back to manual registration",
            e
        );
        let exe = resolve_autostart_exe()?;
        apply_autostart(&exe, settings.start_on_boot)?;
    }

    Ok(())
}

/// Tauri command to retrieve current tray settings
#[tauri::command]
pub async fn get_tray_settings(state: State<'_, crate::AppState>) -> Result<TraySettings, String> {
    let mut settings = try_load_tray_settings(&state.db).await?;
    // The running atomic wins for this one field: it is what the window-close
    // handler actually consults, and the tray-less fallback may have flipped it.
    settings.close_to_tray = is_close_to_tray_enabled();
    Ok(settings)
}

/// Show desktop notification
///
/// Ítem 32: the native desktop notification is delivered through
/// `tauri-plugin-notification` and respects the user preferences — it is
/// skipped when `notifications_enabled` is off, or when `notify_when_visible`
/// is on and the main window is visible (the frontend toast already covers
/// that case). The `tray-notification` event still reaches the UI so the
/// in-app toast pipeline keeps working.
#[tauri::command]
pub async fn show_notification<R: Runtime>(
    app: AppHandle<R>,
    title: String,
    body: String,
) -> Result<(), String> {
    tracing::info!(title = %title, body = %body, "Notification dispatched");

    // El estado se suelta al cerrar el bloque; las preferencias se leen antes
    // de cualquier uso posterior del AppHandle.
    let prefs = {
        let state = app.state::<crate::AppState>();
        load_tray_settings(&state.db).await
    };

    let window_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    let native_allowed =
        prefs.notifications_enabled && !(prefs.notify_when_visible && window_visible);

    if native_allowed {
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = app
            .notification()
            .builder()
            .title(title.clone())
            .body(body.clone())
            .show()
        {
            tracing::warn!("Native desktop notification failed: {}", e);
        }
    }

    let _ = app.emit(
        "tray-notification",
        serde_json::json!({
            "title": title,
            "body": body,
        }),
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{autostart_reconcile, catch_tray_panic, try_load_tray_settings};

    #[tokio::test]
    async fn an_unreadable_preference_is_an_error_not_the_defaults() {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query("DROP TABLE settings")
            .execute(&db)
            .await
            .unwrap();
        assert!(try_load_tray_settings(&db).await.is_err());
    }

    #[test]
    fn startup_reconciles_both_saved_autostart_choices() {
        assert_eq!(autostart_reconcile(Some("true"), false), Some(true));
        assert_eq!(autostart_reconcile(Some("false"), true), Some(false));
        assert_eq!(autostart_reconcile(Some("true"), true), None);
        assert_eq!(autostart_reconcile(Some("false"), false), None);
        assert_eq!(autostart_reconcile(None, true), None);
    }

    /// TASK-154 regression: a panic raised inside the tray initialization FFI
    /// (e.g. `libappindicator-sys` failing to load ayatana-appindicator3)
    /// must be contained and reported as a controlled error, not propagate.
    #[test]
    fn tray_init_panic_is_contained() {
        let result = catch_tray_panic(|| -> Result<(), Box<dyn std::error::Error>> {
            panic!("Failed to load ayatana-appindicator3 or appindicator3 dynamic library");
        });
        let err = result.expect_err("panic must be converted into a controlled error");
        let msg = err.to_string();
        assert!(
            msg.contains("panicked"),
            "error should mention the contained panic, got: {msg}"
        );
        assert!(
            msg.contains("ayatana"),
            "error should carry the original panic message, got: {msg}"
        );
    }
}
