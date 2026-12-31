//! Syncify Tauri Application
//!
//! Main entry point for the Tauri desktop application.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub use syncify_tauri_lib::enrichment_worker::{EnrichmentWorker, EnrichmentWorkerState};
pub use syncify_tauri_lib::{
    bridges, cmd_utils, commands, crypto, db, download, enrichment_worker, events, import_cache,
    logs_history, models, services, settings_defaults, sync, sync_scheduler, system_conditions,
    tray, worker, AppState,
};
#[cfg(target_os = "linux")]
use syncify_tauri_lib::{migration_splash, webkit_probe};
use tauri::Manager;
use worker::DownloadWorkerState;

pub use crate::commands::ImportLock;

/// #560: al abrir una segunda instancia, la primera trae su ventana al frente
/// (incluida la que está oculta en la bandeja) y la segunda sale.
fn focus_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Explica por qué no se pudo abrir la BD al arrancar y sale con código 1, en
/// vez de dejar que el `Err` del setup termine en un panic de Tauri (#651).
fn exit_with_database_error(db_path: &std::path::Path, error: &sqlx::Error) -> ! {
    tracing::error!(db = %db_path.display(), %error, "Failed to initialize database");
    eprintln!(
        "Syncify: failed to initialize database {}: {error}",
        db_path.display()
    );
    db::show_startup_db_error_dialog(db_path, &db::startup_db_error_reason(error));
    services::logging::shutdown_global_file_writer(
        services::logging::DEFAULT_FILE_LOG_FLUSH_TIMEOUT,
    );
    std::process::exit(1);
}

fn main() {
    // Endurecimiento de seguridad TASK-112: umask estricto en sistemas Unix
    crate::crypto::set_secure_process_umask();

    // Elevar RLIMIT_NOFILE antes del hijo de la sonda, Tokio y WebKitGTK para
    // evitar GWakeup "Too many open files" cuando la sesión hereda soft=1024.
    #[cfg(target_os = "linux")]
    let raised_nofile = webkit_probe::startup::raise_nofile_soft_limit();

    // WK-02: el modo hijo solo ejecuta GTK/WebKit y escribe su evidencia. Debe
    // salir antes de .env, de los defaults compatibles y de crear Tauri.
    #[cfg(target_os = "linux")]
    if let Some(request) = webkit_probe::child_request_from_args(std::env::args_os().skip(1)) {
        let code = match request {
            Ok(request) => webkit_probe::run_probe_child(&request),
            Err(code) => code,
        };
        std::process::exit(code);
    }

    // .env solo en desarrollo (SEC-010): dotenvy buscaría el archivo en el CWD
    // y sus padres, y en release las credenciales llegan por keyring/UI o por
    // el entorno real del sistema. SYNCIFY_ENV también activa la carga de .env
    // en los puentes Python.
    #[cfg(debug_assertions)]
    {
        if std::env::var_os("SYNCIFY_ENV").is_none() {
            std::env::set_var("SYNCIFY_ENV", "development");
        }
        let _ = dotenvy::dotenv();
    }

    // Initialize unified logging system (rotating file in dev, console, in-memory ring buffer).
    // El subscriber se instala en `setup`, justo antes de las primeras emisiones
    // de logs (ver más abajo); aquí solo se crea el runtime que la lectura
    // previa de ajustes persistidos necesita.
    let rt = tokio::runtime::Runtime::new().expect("Failed to create runtime");

    // #559/#560: una BD dañada no puede llegar al `init_db` de `setup`: allí el
    // fallo de las migraciones cerraba la app sin mensaje. Si otra instancia ya
    // sostiene `<db>.instance.lock`, se omite la comprobación y el builder deja
    // que `tauri-plugin-single-instance` reenvíe el foco y salga. En caso
    // contrario se comprueba la BD antes de crear la ventana y se retiene el
    // lock de instancia durante toda la vida del proceso.
    let startup_check =
        db::app_database_path().map(|db_path| db::check_database_before_window(&rt, &db_path));
    #[cfg(target_os = "linux")]
    let another_instance_running = matches!(
        startup_check,
        Some(db::StartupDbCheck::SkippedAnotherInstanceRunning)
    );
    let instance_lock = match startup_check {
        None | Some(db::StartupDbCheck::SkippedAnotherInstanceRunning) => None,
        Some(db::StartupDbCheck::Proceed(lock)) => lock,
        Some(db::StartupDbCheck::ExitCancelled) => std::process::exit(0),
        Some(db::StartupDbCheck::ExitFailed { path, reason }) => {
            db::show_recovery_error_dialog(&path, &reason);
            std::process::exit(1);
        }
    };

    // WK-02: completar la sonda antes de construir Tauri evita congelar una
    // ventana ya creada. El hijo está aislado y el supervisor acota su espera.
    // La sonda solo corre en `Automático` y reutiliza el veredicto si el
    // entorno no cambió (#54): por eso se leen antes override y preferencia.
    #[cfg(target_os = "linux")]
    let composition_data_dir = webkit_probe::startup::app_local_data_dir();
    #[cfg(target_os = "linux")]
    let composition_override = webkit_probe::policy::launch_override();
    #[cfg(target_os = "linux")]
    let composition_preference = composition_data_dir
        .clone()
        .and_then(|dir| db::existing_db_path_for_logging(dir, std::env::current_exe().ok()))
        .and_then(|path| rt.block_on(webkit_probe::startup::read_persisted_mode(&path)));
    #[cfg(target_os = "linux")]
    // En el primer arranque el directorio aún no existe (Tauri lo crea
    // después): sin él, Automático caía a compatible y el veredicto de la
    // sonda no se guardaba.
    let composition_state_dir =
        composition_data_dir.filter(|dir| std::fs::create_dir_all(dir).is_ok());
    #[cfg(target_os = "linux")]
    let webkit_probe_report = {
        let probe_cache = composition_state_dir
            .as_ref()
            .map(|dir| dir.join(webkit_probe::startup::PROBE_CACHE_FILE));
        rt.block_on(webkit_probe::probe_for_mode(
            webkit_probe::startup::requested_mode(composition_override, composition_preference),
            probe_cache.as_deref(),
        ))
    };

    // ═══════════════════════════════════════════════════════
    // WEBKIT HARDENING (must run BEFORE the webview is created)
    // ═══════════════════════════════════════════════════════
    // WebKitGTK opens an EGL display for the webview's accelerated
    // compositing and ABORTS the whole process when that fails ("Could not
    // create default EGL display: EGL_BAD_PARAMETER. Aborting..." — verified
    // on the AppImage v0.3.0 on an Iris Xe / KDE Wayland host, where the DMABUF
    // workaround alone was not enough).
    //
    // Two switches are needed, not one: WEBKIT_DISABLE_DMABUF_RENDERER only
    // drops the DMABuf renderer, and compositing still creates the EGL display,
    // so WEBKIT_DISABLE_COMPOSITING_MODE is the one that keeps the webview on
    // cairo and never touches EGL. LIBGL_ALWAYS_SOFTWARE would also stop the
    // abort, but it forces llvmpipe on every machine including the ones whose
    // GPU works fine.
    //
    // They have to be set here, in-process: the WebKit UI process inherits the
    // environment when it is spawned, and asking users to export a variable is
    // not an acceptable install experience.
    //
    // #54: esa ruta compatible ya no es incondicional. La decide la política
    // (override de recuperación > preferencia de Settings > sonda), y por
    // defecto sigue siendo la compatible. Un arranque acelerado deja un
    // marcador que solo se borra cuando la página principal carga.
    #[cfg(target_os = "linux")]
    let startup_rendering = {
        let rendering = webkit_probe::startup::StartupRendering::resolve(
            webkit_probe::startup::StartupInputs {
                override_mode: composition_override,
                preference: composition_preference,
                probe: webkit_probe_report.outcome(),
                fingerprint_complete: webkit_probe_report.fingerprint_complete(),
                fingerprint: webkit_probe_report.fingerprint_key(),
                ledger_path: (!another_instance_running)
                    .then_some(composition_state_dir)
                    .flatten()
                    .map(|dir| dir.join(webkit_probe::startup::LEDGER_FILE)),
            },
        );
        rendering.apply_environment();
        std::sync::Arc::new(rendering)
    };
    #[cfg(target_os = "linux")]
    let page_load_rendering = startup_rendering.clone();

    // Migraciones pendientes ANTES de crear la ventana de Tauri: `setup` las
    // corría con el hilo principal bloqueado y la ventana en negro.
    #[cfg(target_os = "linux")]
    // #651: solo migra aquí quien sostiene el lock de instancia. Sin él migra
    // `init_db`, que corre cuando single-instance ya cerró a la segunda.
    let premigration_report = migration_splash::run(&rt, instance_lock.is_some());

    // Create worker state (active by default for background queue execution)
    let worker_state = DownloadWorkerState::new(2); // 2 concurrent downloads
    let worker_state_clone = worker_state.clone();

    let import_lock = crate::commands::ImportLock(tokio::sync::Mutex::new(()));
    let concurrency_manager = services::get_global_concurrency_manager();

    tauri::Builder::default()
        // #560: debe ser el primer plugin: su setup detecta la segunda instancia
        // y la cierra antes de que corra el setup de la app (que abre la BD).
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            focus_main_window(app);
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        // Ítem 31: autoinicio al arrancar el sistema, gobernado por el ajuste
        // existente `start_on_boot` (tray.rs lo aplica con el ManagerExt del plugin).
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        // Ítem 32: notificaciones nativas del escritorio, respetando la
        // preferencia del usuario (`notifications_enabled` en tray.rs).
        .plugin(tauri_plugin_notification::init())
        // La UI necesita la ruta ANTES del primer pintado (renderLite decide
        // si quita desenfoques y animaciones): un script de inicio la deja en
        // `window.__SYNCIFY_RENDER_ROUTE__` antes de cualquier script de la página.
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("syncify-render-route")
                .js_init_script({
                    #[cfg(target_os = "linux")]
                    let route = startup_rendering.decision.route.as_str();
                    #[cfg(not(target_os = "linux"))]
                    let route = "accelerated";
                    format!("window.__SYNCIFY_RENDER_ROUTE__ = {route:?};")
                })
                .build(),
        )
        // #54: la página principal cargó; un arranque acelerado llegó a la UI.
        .on_page_load(move |_webview, payload| {
            #[cfg(target_os = "linux")]
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                page_load_rendering.mark_ui_reached();
            }
            #[cfg(not(target_os = "linux"))]
            let _ = payload;
        })
        .setup(move |app| {
            // Initialize database using AppHandle inside setup
            let init_handle = app.handle().clone();

            // ── LOG-04: leer ajustes persistidos de logging ANTES del subscriber ──
            // El subscriber se instala aquí porque solo `setup` recibe el AppHandle
            // necesario para resolver la ruta real de la BD (ver `get_db_path`).
            // La lectura es SOLO LECTURA: no crea la BD, no ejecuta migraciones y
            // no modifica WAL/journal_mode. Si falta la BD, la fila o hay error,
            // cae a None,None exactamente como antes (defaults dev/release intactos).
            // Sin ruta de datos no hay nada que leer: se conserva el fallback
            // histórico de `init_logging_system(None, None)`.
            let persisted_logging = init_handle
                .path()
                .app_local_data_dir()
                .ok()
                .and_then(|data_dir| {
                    db::existing_db_path_for_logging(data_dir, std::env::current_exe().ok())
                })
                .and_then(|path| rt.block_on(db::read_persisted_logging_settings(&path)));
            let log_config = services::logging::init_logging_system(
                persisted_logging.as_ref().map(|(to_file, _)| *to_file),
                persisted_logging.as_ref().map(|(_, level)| level.as_str()),
            );

            tracing::info!(
                is_dev = log_config.is_development,
                log_to_file = log_config.log_to_file,
                log_level = %log_config.log_level,
                log_dir = %log_config.log_dir.display(),
                "Syncify starting..."
            );
            #[cfg(target_os = "linux")]
            if let Some((from, to)) = raised_nofile {
                tracing::info!(from, to, "Raised RLIMIT_NOFILE soft limit");
            }

            #[cfg(feature = "e2e")]
            syncify_tauri_lib::e2e_bridge::start_from_env(app.handle().clone());

            // Hasta `init_logging_system` no hay subscriber: un `tracing::info!` en
            // el bloque de arriba se perdía sin llegar al log de arranque.
            #[cfg(target_os = "linux")]
            tracing::info!(
                mode = startup_rendering.decision.mode.as_str(),
                route = startup_rendering.decision.route.as_str(),
                reason = startup_rendering.decision.reason,
                dmabuf_disabled = std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER").as_deref() == Ok("1"),
                compositing_disabled =
                    std::env::var("WEBKIT_DISABLE_COMPOSITING_MODE").as_deref() == Ok("1"),
                "WebKit rendering: composition policy applied"
            );

            // WK-02: la sonda ya terminó antes de construir Tauri; aquí se
            // registra su veredicto, que la política de #54 ya consumió.
            #[cfg(target_os = "linux")]
            webkit_probe::log_report(&webkit_probe_report);
            // Los botones «Copy» de la ventana principal: sin este permiso
            // WebKitGTK rechaza la copia (`NotAllowedError`) en cuanto no la ve
            // ligada a una pulsación. Las ventanas de login no lo tienen.
            #[cfg(target_os = "linux")]
            if let Some(main_window) = app.get_webview_window("main") {
                if let Err(error) = main_window.with_webview(|webview| {
                    use webkit2gtk::{SettingsExt, WebViewExt};
                    if let Some(settings) = webview.inner().settings() {
                        settings.set_javascript_can_access_clipboard(true);
                    }
                }) {
                    tracing::warn!(%error, "Could not allow clipboard writes in the main window");
                }
            }
            #[cfg(target_os = "linux")]
            if startup_rendering.tracks_auto_fallback() {
                if let Some(main_window) = app.get_webview_window("main") {
                    let term_rendering = startup_rendering.clone();
                    let resp_rendering = startup_rendering.clone();
                    if let Err(error) = main_window.with_webview(move |webview| {
                        use webkit2gtk::WebViewExt;
                        let inner = webview.inner();
                        inner.connect_web_process_terminated(move |_, reason| {
                            term_rendering
                                .record_runtime_failure(&format!("web-process-terminated:{reason:?}"));
                        });
                        inner.connect_is_web_process_responsive_notify(move |web_view| {
                            if !web_view.is_web_process_responsive() {
                                resp_rendering.record_runtime_failure("web-process-unresponsive");
                            }
                        });
                    }) {
                        tracing::warn!(%error, "Could not attach WebProcess health hooks");
                    }
                }
            }
            #[cfg(target_os = "linux")]
            premigration_report.log();

            services::logging::get_global_log_buffer().set_app_handle(init_handle.clone());
            commands::set_global_app_handle(init_handle.clone());

            // ═══════════════════════════════════════════════════════
            // APPLICATION PROFILE PERMISSIONS HARDENING (TASK-112)
            // Enforce 0700 for dirs and 0600 for files, audit/purge residual localstorage
            // ═══════════════════════════════════════════════════════
            if let Ok(profile_dir) = init_handle.path().app_local_data_dir() {
                match crate::crypto::ensure_secure_profile_permissions(&profile_dir) {
                    Ok(report) => {
                        tracing::info!(
                            dirs_hardened = report.directories_hardened,
                            files_hardened = report.files_hardened,
                            purged_localstorage = report.purged_localstorage_files,
                            "Application profile permissions hardened to 0700/0600"
                        );
                    }
                    Err(e) => {
                        tracing::warn!("Failed to harden application profile permissions: {}", e);
                    }
                }
            }

            let db_pool = match rt.block_on(db::init_db(&init_handle)) {
                Ok(pool) => pool,
                Err(error) if db::is_disk_full_error(&error) => {
                    // #559: con el disco lleno SQLite no puede activar WAL ni
                    // escribir. Se avisa con la causa y la ruta, y se sale limpio
                    // sin tocar la BD, en vez de dejar que el `Err` del setup
                    // termine en un panic de Tauri sin explicación.
                    let db_path = rt.block_on(db::get_db_path(&init_handle));
                    tracing::error!(
                        db = %db_path.display(),
                        %error,
                        "No hay espacio en disco para abrir la base de datos; se avisa y se sale"
                    );
                    eprintln!(
                        "Syncify: no hay espacio en disco para abrir la base de datos: {}",
                        db_path.display()
                    );
                    db::show_disk_full_error_dialog(&db_path);
                    services::logging::shutdown_global_file_writer(
                        services::logging::DEFAULT_FILE_LOG_FLUSH_TIMEOUT,
                    );
                    std::process::exit(0);
                }
                Err(error) if db::is_corruption_error(&error) => {
                    // #559: la comprobación previa no lo vio (carrera con otro
                    // proceso, fichero cambiado entre medias). Se pregunta aquí
                    // en vez de hacer panic; el diálogo nativo no necesita que
                    // el bucle de Tauri esté corriendo.
                    let db_path = rt.block_on(db::get_db_path(&init_handle));
                    tracing::error!(
                        db = %db_path.display(),
                        %error,
                        "La base de datos está dañada; se pide al usuario cómo continuar"
                    );
                    match db::handle_corrupt_database(&rt, &db_path) {
                        db::CorruptDbOutcome::Recovered(_) => {
                            match rt.block_on(db::init_db(&init_handle)) {
                                Ok(pool) => pool,
                                Err(error) => exit_with_database_error(&db_path, &error),
                            }
                        }
                        db::CorruptDbOutcome::Cancelled
                        | db::CorruptDbOutcome::NoLongerDamaged => {
                            services::logging::shutdown_global_file_writer(
                                services::logging::DEFAULT_FILE_LOG_FLUSH_TIMEOUT,
                            );
                            std::process::exit(0);
                        }
                        db::CorruptDbOutcome::Failed(reason) => {
                            db::show_recovery_error_dialog(&db_path, &reason);
                            services::logging::shutdown_global_file_writer(
                                services::logging::DEFAULT_FILE_LOG_FLUSH_TIMEOUT,
                            );
                            std::process::exit(1);
                        }
                    }
                }
                // #651: típicamente una migración que falla tras actualizar.
                Err(error) => {
                    let db_path = rt.block_on(db::get_db_path(&init_handle));
                    exit_with_database_error(&db_path, &error)
                }
            };
            tracing::info!("Database connected");
            rt.block_on(syncify_tauri_lib::services::network_settings::reload(
                &db_pool,
            ));

            // #652: antes de aceptar corridas nuevas, cerrar las que quedaron
            // `running` de un proceso anterior. Es síncrono y previo a
            // `app.manage`: ninguna orden IPC puede arrancar una corrida
            // mientras el barrido está en curso.
            match rt.block_on(syncify_tauri_lib::sync::runs::recover_interrupted_runs(
                &db_pool,
            )) {
                Ok(0) => {}
                Ok(closed) => {
                    tracing::warn!(closed, "Closed sync runs interrupted by a previous process")
                }
                Err(e) => tracing::warn!("Failed to close interrupted sync runs: {}", e),
            }
            rt.block_on(
                syncify_tauri_lib::commands::account_profiles::close_abandoned_login_attempts(
                    &db_pool,
                ),
            );

            // Post-DB initialization check to ensure newly created DB / WAL / SHM files conform to 0600
            if let Ok(profile_dir) = init_handle.path().app_local_data_dir() {
                let _ = crate::crypto::ensure_secure_profile_permissions(&profile_dir);
            }

            let persisted_max_concurrent: usize = rt.block_on(async {
                let val: Option<i64> = sqlx::query_scalar(
                    "SELECT COALESCE(
                        (SELECT max_concurrent_downloads FROM sync_settings WHERE id = 1),
                        (SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'dl_concurrent_downloads'),
                        2
                    )"
                )
                .fetch_optional(&db_pool)
                .await
                .ok()
                .flatten();

                val.map(|v| v.max(1) as usize).unwrap_or(2)
            });

            tracing::info!("Loaded persisted max_concurrent_downloads: {}", persisted_max_concurrent);
            worker_state.set_max_concurrent(persisted_max_concurrent);

            let db_pool_clone = db_pool.clone();
            let enrichment_state = EnrichmentWorkerState::new();
            let enrichment_state_clone = enrichment_state.clone();

            // Manage app state after successful init
            app.manage(AppState {
                db: db_pool.clone(),
                worker_state,
                enrichment_state,
                concurrency_manager: concurrency_manager.clone(),
                identity_duplicates_cache:
                    services::identity_duplicates::IdentityDuplicatesCache::default(),
                storage_stats_cache: commands::storage::StorageStatsCache::default(),
            });
            app.manage(import_lock);
            // Fase 1 del player: motor nativo (rodio + symphonia). El motor de
            // audio se abre perezosamente en la primera `player_load_track`.
            app.manage(services::playback_session::PlayerState::default());
            // Fase 2: sesión de streaming progresivo (caché temporal Qobuz/Tidal).
            app.manage(services::stream_cache::StreamCacheState::default());
            // Backend-issued short-lived path grants for native OS file dialogs.
            app.manage(services::dialog_grants::DialogGrantState::default());
            // MPRIS (Linux): panel de medios del escritorio para el motor nativo.
            app.manage(services::mpris::MprisService::start(&init_handle));
            commands::player::spawn_player_ticker(&init_handle);

            // PAUSE MusicBrainz enrichment as requested (S78) - Commented out to restore user persistence
            /*
            let db_pause = db_pool.clone();
            rt.block_on(async move {
                let _ = sqlx::query("UPDATE metadata_preferences SET enable_musicbrainz = 0 WHERE id = 1")
                    .execute(&db_pause)
                    .await;
            });
            tracing::info!("Background enrichment paused (MusicBrainz disabled)");
            */

            // ═══════════════════════════════════════════════════════
            // KEYCHAIN CRYPTO INITIALIZATION (Sprint 01)
            // Must complete SYNCHRONOUSLY before any command that
            // touches credentials can execute.
            // ═══════════════════════════════════════════════════════
            // Lo que ya está cifrado decide si se puede crear una clave nueva.
            let stored_secrets = rt.block_on(commands::stored_secrets(&db_pool));
            match crate::crypto::init_keychain_crypto(&stored_secrets) {
                Ok(()) => {
                    tracing::info!("Keychain crypto initialized successfully");
                }
                Err(e) => {
                    tracing::error!("FATAL: Keychain initialization failed: {}", e);
                    return Err(Box::from(format!(
                        "Keychain initialization failed: {}. \
                         Syncify requires OS Keychain access to protect credentials.",
                        e
                    )));
                }
            }

            // El portero de las cuentas, antes de lanzar ninguna tarea: sin él
            // no sale ninguna petición con credencial. Necesita la base y el
            // cifrado.
            rt.block_on(syncify_tauri_lib::services::session_verdict::install(
                &db_pool,
            ));

            // ═══════════════════════════════════════════════════════
            // CONFIGURE PATH FOR BUNDLED BINARIES (FFmpeg, fpcalc)
            // ═══════════════════════════════════════════════════════
            let project_root = commands::get_project_root();
            let bin_dir = project_root.join("bin");
            let res_bin_dir = project_root.join("resources").join("bin");
            if let Ok(current_path) = std::env::var("PATH") {
                let sep = if cfg!(windows) { ";" } else { ":" };
                let mut prepends = Vec::new();
                if bin_dir.exists() {
                    prepends.push(bin_dir.to_string_lossy().to_string());
                }
                if res_bin_dir.exists() {
                    prepends.push(res_bin_dir.to_string_lossy().to_string());
                }
                if !prepends.is_empty() {
                    let new_path = format!("{}{}{}", prepends.join(sep), sep, current_path);
                    std::env::set_var("PATH", new_path);
                    tracing::info!("Prepended bundled bin directories to PATH: {:?}", prepends);
                }
            }

            // ═══════════════════════════════════════════════════════
            // GSTREAMER PLUGINS (Linux only)
            // ═══════════════════════════════════════════════════════
            // WebKitGTK reproduce el audio del player vía GStreamer. En el
            // AppImage las librerías vienen de webkit2gtk pero los plugins no,
            // así que hay que apuntar GStreamer a los que empaquetamos.
            #[cfg(target_os = "linux")]
            {
                let mut gst_candidates = vec![
                    project_root.join("usr").join("lib").join("gstreamer-1.0"),
                    project_root.join("lib").join("gstreamer-1.0"),
                ];
                // AppImage: el ejecutable vive en `<AppDir>/usr/bin` y los
                // plugins se inyectan en `<AppDir>/usr/lib/gstreamer-1.0`.
                // `project_root` resuelve a `<AppDir>/resources` (es donde
                // encuentra `scripts/`), así que sin estas rutas el
                // GST_PLUGIN_SYSTEM_PATH_1_0 apuntaba a un directorio inexistente
                // y el audio acababa dependiendo de los plugins del anfitrión.
                // Se descarta lo que cuelgue de `/usr` o `/bin`: ahí el
                // directorio es el del sistema y pisar la variable taparía las
                // rutas que GStreamer añade por defecto (p.ej. multiarch).
                if let Ok(exe) = std::env::current_exe() {
                    if let Some(exe_dir) = exe.parent() {
                        if !exe_dir.starts_with("/usr") && !exe_dir.starts_with("/bin") {
                            gst_candidates.push(exe_dir.join("lib").join("gstreamer-1.0"));
                            if let Some(app_usr) = exe_dir.parent() {
                                gst_candidates.push(app_usr.join("lib").join("gstreamer-1.0"));
                            }
                        }
                    }
                }
                // Un directorio vacío también es peor que no tocar nada:
                // GST_PLUGIN_SYSTEM_PATH_1_0 sustituye la lista por defecto.
                let has_plugins = |dir: &std::path::Path| {
                    dir.is_dir()
                        && std::fs::read_dir(dir)
                            .map(|entries| {
                                entries.flatten().any(|entry| {
                                    entry.path().extension().is_some_and(|ext| ext == "so")
                                })
                            })
                            .unwrap_or(false)
                };
                if let Some(gst_dir) = gst_candidates.iter().find(|d| has_plugins(d)) {
                    let gst_str = gst_dir.to_string_lossy().to_string();
                    let existing = std::env::var("GST_PLUGIN_SYSTEM_PATH_1_0")
                        .unwrap_or_default();
                    let new_path = if existing.is_empty() {
                        gst_str
                    } else if existing.split(':').any(|p| p == gst_str) {
                        existing
                    } else {
                        format!("{}:{}", gst_str, existing)
                    };
                    std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &new_path);
                    tracing::info!(
                        "Bundled GStreamer plugins directory: {}",
                        gst_dir.to_string_lossy()
                    );
                }
            }

            // ═══════════════════════════════════════════════════════
            // NEUTRALIZE PYTHON ENV INJECTED BY LINUXDEPLOY'S APPRUN
            // ═══════════════════════════════════════════════════════
            // AppRun.c:169 de linuxdeploy hace putenv("PYTHONHOME=$APPDIR/usr/")
            // (+ PYTHONPATH=usr/share/pyshared y PYTHONDONTWRITEBYTECODE) aunque
            // el AppImage no empaquete Python, y eso revienta cualquier Python
            // del sistema que la app invoque ("No module named 'encodings'").
            // Este proceso es dueño de su entorno: se limpia siempre; los
            // puentes reciben su PYTHONPATH por comando cuando corresponden.
            {
                let had_python_env = std::env::var_os("PYTHONHOME").is_some()
                    || std::env::var_os("PYTHONPATH").is_some();
                std::env::remove_var("PYTHONHOME");
                std::env::remove_var("PYTHONPATH");
                std::env::remove_var("PYTHONDONTWRITEBYTECODE");
                if had_python_env {
                    tracing::info!("Cleared inherited Python environment variables");
                }
            }

            // ═══════════════════════════════════════════════════════
            // AUTO-DOWNLOAD EXTERNAL DEPENDENCIES IF MISSING (FFmpeg, fpcalc)
            // ═══════════════════════════════════════════════════════
            tauri::async_runtime::spawn(async move {
                let has_ffmpeg = crate::cmd_utils::create_std_command("ffmpeg")
                    .arg("-version")
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);

                if !has_ffmpeg {
                    tracing::info!("FFmpeg/fpcalc not detected, auto-downloading dependencies via dependency_manager...");
                    match commands::install_all_dependencies().await {
                        Ok(bridge_result) => {
                            if !bridge_result.success {
                                let err_msg = bridge_result.error.unwrap_or_else(|| "Unknown error".to_string());
                                tracing::error!("Failed to auto-download dependencies (integrity or installation error): {}", err_msg);
                            } else {
                                tracing::info!("External dependencies successfully verified and installed");
                            }
                        }
                        Err(e) => {
                            tracing::error!("Failed to execute dependency_manager: {}", e);
                        }
                    }
                }
            });

            // ═══════════════════════════════════════════════════════
            // PYTHON DEPENDENCIES CHECK (Sprint 34)
            // ═══════════════════════════════════════════════════════
            let startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tracing::info!("Checking Python dependencies...");
                let python_cmd = commands::get_python_executable();
                let project_root = commands::get_project_root();

                // El runtime empaquetado (AppImage/DEB/instalador NSIS) y el
                // Python del sistema no fallan igual: al primero no le sirve
                // de nada un `pip install` en la máquina del usuario.
                let bundled_python = crate::cmd_utils::bundled_python_candidates(
                    &project_root,
                    &crate::cmd_utils::find_scripts_dir(&project_root),
                )
                .iter()
                .any(|candidate| candidate == std::path::Path::new(&python_cmd));
                let check_mode = crate::cmd_utils::python_startup_check_mode(
                    crate::cmd_utils::is_running_in_appimage(),
                    bundled_python,
                );
                if check_mode
                    == crate::cmd_utils::PythonStartupCheckMode::SkipAppImageWithoutBundledPython
                {
                    tracing::info!(
                        "Running from AppImage without bundled Python runtime; skipping .venv/pip startup check."
                    );
                    return;
                }
                let is_venv = std::path::Path::new(&python_cmd)
                    .starts_with(project_root.join(".venv"))
                    || python_cmd.contains(".venv");

                // Distinguir honestamente si falta el venv (S73)
                // El intérprete del sistema llega resuelto a ruta absoluta (#672 B4):
                // ya no basta comparar con el nombre pelado.
                if !is_venv
                    && !bundled_python
                    && !std::path::Path::new(&python_cmd).starts_with(&project_root)
                {
                    let expected_venv = if cfg!(windows) {
                        project_root.join(".venv").join("Scripts").join("python.exe")
                    } else {
                        project_root.join(".venv").join("bin").join("python")
                    };
                    if !expected_venv.exists() {
                        tracing::warn!(
                            "Python venv no encontrado en '{}'; usando Python del sistema ({}). Se recomienda crear un .venv.",
                            expected_venv.display(),
                            python_cmd
                        );
                    }
                }

                // Run the check with a 5-second timeout.
                let check_result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    crate::cmd_utils::create_tokio_command(&python_cmd)
                        .arg("-c")
                        .arg("import spotipy, acoustid, mutagen, yarl")
                        .output()
                        .await
                })
                .await;

                match check_result {
                    Ok(Ok(output)) => {
                        if !output.status.success() {
                            let stderr = String::from_utf8_lossy(&output.stderr);
                            tracing::warn!(
                                "Python dependencies missing: {}. Verificando entorno para auto-instalación...",
                                stderr.lines().next().unwrap_or("Module import error")
                            );

                            if bundled_python {
                                let bundled_err = "The Python runtime bundled with Syncify is incomplete \
                                    (spotipy, pyacoustid, mutagen or yarl missing). Reinstall the application.";
                                tracing::error!("{}", bundled_err);
                                use tauri::Emitter;
                                let _ = startup_handle.emit(
                                    "python_deps_missing",
                                    serde_json::json!({ "message": bundled_err }),
                                );
                                return;
                            }

                            // 1. Diagnóstico honesto de pip: verificar si pip existe en este intérprete
                            let mut pip_check_cmd = crate::cmd_utils::create_tokio_command(&python_cmd);
                            pip_check_cmd.arg("-m").arg("pip").arg("--version");
                            pip_check_cmd.env_remove("APPIMAGE");
                            pip_check_cmd.env_remove("APPDIR");

                            let mut has_pip = match pip_check_cmd.output().await {
                                Ok(res) => res.status.success(),
                                Err(_) => false,
                            };

                            // Si es un venv y carece de pip, intentar bootstrapping honesto vía ensurepip
                            if !has_pip && is_venv {
                                tracing::warn!(
                                    "[CRASH-PYTHON] El venv en '{}' carece de pip. Intentando bootstrap con ensurepip...",
                                    python_cmd
                                );
                                let mut ensurepip_cmd = crate::cmd_utils::create_tokio_command(&python_cmd);
                                ensurepip_cmd.arg("-m").arg("ensurepip").arg("--default-pip");
                                ensurepip_cmd.env_remove("APPIMAGE");
                                ensurepip_cmd.env_remove("APPDIR");

                                match ensurepip_cmd.output().await {
                                    Ok(ep_res) if ep_res.status.success() => {
                                        tracing::info!("✓ ensurepip instaló pip exitosamente en el .venv");
                                        has_pip = true;
                                    }
                                    Ok(ep_res) => {
                                        let ep_err = String::from_utf8_lossy(&ep_res.stderr);
                                        tracing::warn!(
                                            "ensurepip falló en .venv: {}",
                                            ep_err.lines().last().unwrap_or("(sin stderr)")
                                        );
                                    }
                                    Err(e) => {
                                        tracing::warn!("ensurepip no pudo ejecutarse: {}", e);
                                    }
                                }
                            }

                            // Si no hay pip tras el diagnóstico / bootstrap:
                            if !has_pip {
                                // El texto de recuperacion depende del runtime: al que
                                // tiene el AppImage/instalador no le sirve un
                                // `pip install` en su máquina (contrato verificado por
                                // linux_webkit_startup_and_python_packaging_test).
                                let recovery_hint = if bundled_python {
                                    "The Python runtime bundled with Syncify is incomplete (pip missing). Please reinstall the app."
                                        .to_string()
                                } else {
                                    if is_venv {
                                        "Tu entorno virtual (.venv) no dispone de 'pip'. Ejecuta manualmente en tu terminal: \
                                             'source .venv/bin/activate && python -m ensurepip --default-pip' \
                                             (o regenera el entorno con: 'python3 -m venv --upgrade-deps .venv' y luego 'pip install -r requirements.txt')."
                                            .to_string()
                                    } else {
                                        format!(
                                            "El intérprete de Python del sistema ('{}') no dispone de 'pip'. \
                                             Instala python-pip en tu sistema o crea un entorno virtual recomendado: \
                                             'python3 -m venv .venv && .venv/bin/pip install -r requirements.txt'.",
                                            python_cmd
                                        )
                                    }
                                };
                                tracing::warn!("{}", recovery_hint);
                                use tauri::Emitter;
                                let _ = startup_handle.emit(
                                    "python_deps_missing",
                                    serde_json::json!({ "message": recovery_hint.clone() }),
                                );
                                return;
                            }

                            // 2. pip está disponible: proceder a instalar requirements.txt
                            let req_file = [
                                project_root.join("requirements.txt"),
                                project_root.join("scripts").join("requirements.txt"),
                                crate::cmd_utils::find_scripts_dir(&project_root)
                                    .join("requirements.txt"),
                            ]
                            .into_iter()
                            .find(|p| p.exists());

                            let mut auto_fixed = false;
                            let mut failure_hint = String::new();

                            if let Some(req_file) = req_file {
                                tracing::info!("Intentando auto-instalación de requirements.txt mediante pip...");
                                let mut install_cmd = crate::cmd_utils::create_tokio_command(&python_cmd);
                                install_cmd
                                    .arg("-m")
                                    .arg("pip")
                                    .arg("install")
                                    .arg("-r")
                                    .arg(&req_file);
                                install_cmd.env_remove("APPIMAGE");
                                install_cmd.env_remove("APPDIR");

                                let install_result = install_cmd.output().await;

                                match install_result {
                                    Ok(res) if res.status.success() => {
                                        tracing::info!("✓ Dependencias de Python instaladas exitosamente con pip!");
                                        auto_fixed = true;
                                    }
                                    Ok(res) => {
                                        let stderr = String::from_utf8_lossy(&res.stderr);
                                        let is_pep668 = stderr.contains("externally-managed-environment")
                                            || stderr.contains("PEP 668")
                                            || stderr.contains("break-system-packages");

                                        if is_pep668 {
                                            tracing::warn!(
                                                "pip install falló por PEP 668; reintentando con --break-system-packages"
                                            );
                                            let mut user_cmd = crate::cmd_utils::create_tokio_command(&python_cmd);
                                            user_cmd.arg("-m").arg("pip").arg("install");
                                            if !is_venv {
                                                user_cmd.arg("--user");
                                            }
                                            user_cmd
                                                .arg("--break-system-packages")
                                                .arg("-r")
                                                .arg(&req_file);
                                            user_cmd.env_remove("APPIMAGE");
                                            user_cmd.env_remove("APPDIR");

                                            match user_cmd.output().await {
                                                Ok(ures) if ures.status.success() => {
                                                    tracing::info!("✓ Dependencias instaladas con --user --break-system-packages");
                                                    auto_fixed = true;
                                                }
                                                Ok(ures) => {
                                                    let uerr = String::from_utf8_lossy(&ures.stderr);
                                                    failure_hint = format!(
                                                        "Instalación en Python del sistema bloqueada por PEP 668: {}. \
                                                         Crea un entorno virtual: 'python3 -m venv .venv && .venv/bin/pip install -r requirements.txt'",
                                                        uerr.lines().last().unwrap_or("error")
                                                    );
                                                }
                                                Err(e) => {
                                                    failure_hint = format!("Error al ejecutar pip: {}", e);
                                                }
                                            }
                                        } else {
                                            failure_hint = if is_venv {
                                                format!(
                                                    "pip install falló en .venv: {}. Ejecuta manualmente: '.venv/bin/pip install -r requirements.txt'",
                                                    stderr.lines().last().unwrap_or("(sin stderr)")
                                                )
                                            } else {
                                                format!(
                                                    "pip install falló: {}. Ejecuta manualmente: 'pip install -r requirements.txt'",
                                                    stderr.lines().last().unwrap_or("(sin stderr)")
                                                )
                                            };
                                            tracing::warn!("pip auto-install failed: {}", stderr.lines().last().unwrap_or("(sin stderr)"));
                                        }
                                    }
                                    Err(e) => {
                                        failure_hint = format!("pip auto-install could not run: {}", e);
                                        tracing::warn!("{}", failure_hint);
                                    }
                                }
                            } else {
                                failure_hint = "No se encontró el archivo requirements.txt en el proyecto.".to_string();
                                tracing::warn!("{}", failure_hint);
                            }

                            if !auto_fixed {
                                use tauri::Emitter;
                                let _ = startup_handle.emit(
                                    "python_deps_missing",
                                    serde_json::json!({
                                        "message": failure_hint,
                                    }),
                                );
                            }
                        } else {
                            tracing::info!("Python dependencies checked successfully");
                        }
                    }
                    Ok(Err(e)) => {
                        let err_hint = "Fallo al ejecutar chequeo de Python. Crea un entorno virtual con 'python3 -m venv .venv && .venv/bin/pip install -r requirements.txt'";
                        tracing::warn!("Failed to execute python dependency check: {}", e);
                        use tauri::Emitter;
                        let _ = startup_handle.emit(
                            "python_deps_missing",
                            serde_json::json!({
                                "message": format!("Failed to run python check: {}. {}", e, err_hint),
                            }),
                        );
                    }
                    Err(_) => {
                        tracing::warn!("Python dependency check timed out");
                    }
                }
            });

            // ═══════════════════════════════════════════════════════
            // CREDENCIALES ILEGIBLES AL ARRANQUE
            // La migración desde la clave derivada de la máquina se retiró
            // (#672 B6): una cuenta que aún la use no descifra y se detecta
            // abajo como cualquier otra, con aviso por cuenta.
            // ═══════════════════════════════════════════════════════
            // Beta #42/#43: limpieza única de álbumes vacíos con copia previa y,
            // después, barrido de los que dejen las importaciones.
            let db_for_orphans = db_pool_clone.clone();
            tauri::async_runtime::spawn(async move {
                let backup = crate::services::orphan_albums::default_backup_path(&db_for_orphans).await;
                if let Err(e) =
                    crate::services::orphan_albums::run_startup_cleanup(&db_for_orphans, backup).await
                {
                    tracing::warn!(error = %e, "empty album cleanup did not run; nothing was deleted");
                }
            });

            let db_for_migration = db_pool_clone.clone();
            tauri::async_runtime::spawn(async move {
                // ═══════════════════════════════════════════════════════
                // STALE CREDENTIAL DETECTION
                // Una clave distinta (base restaurada en otra máquina) o una
                // ausente (se generó una clave nueva) no bloquea el arranque:
                // se detecta, la cuenta queda «sin sesión» y su biblioteca se
                // conserva para reautenticar (ADR-0007 decisión 10).
                // ═══════════════════════════════════════════════════════
                match crate::commands::accounts::detect_undecryptable_credentials(
                    &db_for_migration,
                )
                .await
                {
                    Ok(report) => {
                        if !report.recovered_services.is_empty() {
                            tracing::info!(
                                "Startup check: {} account(s) recovered after the key became \
                                 readable again ({:?}).",
                                report.recovered_services.len(),
                                report.recovered_services
                            );
                        }
                        // El aviso al usuario no sale de aquí: un evento
                        // emitido en el arranque llega antes de que la webview
                        // escuche. La UI lo pide al montar con
                        // `purge_stale_credentials` (#672 B6).
                        if !report.undecryptable_account_ids.is_empty() {
                            tracing::warn!(
                                "Startup check: {} account(s) are «sin sesión» because their \
                                 credentials cannot be decrypted on this machine ({:?}). \
                                 Re-authentication required.",
                                report.undecryptable_account_ids.len(),
                                report.undecryptable_services
                            );
                        }
                    }
                    // Un fallo de la comprobación no puede impedir usar la app:
                    // las credenciales ilegibles se quedarán como estén y la
                    // ficha de cada cuenta seguirá guiando la reautenticación.
                    Err(e) => tracing::warn!(
                        "Startup credential detection failed without blocking startup: {}",
                        e
                    ),
                }

                // If valid QOBUZ_USER_TOKEN is in environment, ensure active Qobuz account row uses it
                if let Ok(env_token) = std::env::var("QOBUZ_USER_TOKEN") {
                    let trimmed = env_token.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with("eyJ") {
                        let creds = serde_json::json!({
                            "user_auth_token": trimmed,
                            "auth_token": trimmed,
                            "display_name": "Qobuz User",
                        });
                        if let Ok(encrypted) = crate::crypto::encrypt(&creds.to_string()) {
                            let _ = crate::db::write_or_log(
                                "startup_seed_qobuz_env_token",
                                sqlx::query(
                                    r#"UPDATE accounts
                                       SET credentials_json = ?, credentials_invalid = 0, invalid_reason = NULL, last_auth_error = NULL
                                       WHERE service_id = (SELECT id FROM services WHERE name = 'qobuz')
                                         AND (credentials_invalid = 1 OR credentials_json IS NULL OR credentials_json NOT LIKE '%user_auth_token%')
                                         AND IFNULL(invalid_reason, '') <> 'account_blocked'"#
                                )
                                .bind(&encrypted)
                                .execute(&db_for_migration),
                            )
                            .await;
                        }
                    }
                }
            });

            // ═══════════════════════════════════════════════════════
            // ACCOUNT PROFILE HYGIENE (issue #86)
            // Arranque sin ventana de login abierta: todo lo que quede bajo
            // login-profiles/ es huérfano de un cierre abrupto (texto plano)
            // y se borra; los archivos cifrados sin fila se eliminan y los que
            // no descifran con la clave activa marcan su cuenta «sin sesión»
            // sin bloquear la app.
            // ═══════════════════════════════════════════════════════
            let db_for_profiles = db_pool_clone.clone();
            let profiles_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match crate::commands::account_profiles::profile_bases(&profiles_handle) {
                    Ok((temp_base, archives_base)) => {
                        if let Err(e) = crate::commands::account_profiles::startup_profile_hygiene(
                            &db_for_profiles,
                            &temp_base,
                            &archives_base,
                        )
                        .await
                        {
                            tracing::warn!("Account profile hygiene failed: {}", e);
                        }
                    }
                    Err(e) => {
                        tracing::warn!("Account profile hygiene skipped: {}", e);
                    }
                }
            });

            // ═══════════════════════════════════════════════════════
            // LYRICS BACKGROUND SWEEP (#761): auto-fetch for new tracks and
            // retry of expired failed lookups, driven by lyrics_config.
            // ═══════════════════════════════════════════════════════
            crate::services::lyrics_sweep::spawn_background_sweep(
                db_pool_clone.clone(),
                app.handle().clone(),
            );

            // Retry albums whose animated cover lookup failed transiently (429/5xx)
            // during downloads, completing both sidecars and FLAC embedding.
            crate::services::animated_cover::register_pending_db(db_pool_clone.clone());
            crate::services::animated_cover::spawn_pending_animated_cover_worker(
                db_pool_clone.clone(),
            );

            // ═══════════════════════════════════════════════════════
            // POST-CRASH OPERATION RECONCILIATION (Sprint 167)
            // Automatically reconciles un-terminated operations from
            // the persistent journal and download_queue.
            // ═══════════════════════════════════════════════════════
            let db_for_recovery = db_pool_clone.clone();
            let recovery_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = crate::services::operation_recovery::reconcile_startup_operations(&db_for_recovery, None).await {
                    tracing::warn!("Post-crash startup reconciliation encountered an error: {}", e);
                }
                if let Err(e) = crate::services::operation_recovery::cleanup_staging_and_recover_stuck_queue(&db_for_recovery, None).await {
                    tracing::warn!("Startup staging cleanup and queue recovery encountered an error: {}", e);
                }
                crate::services::operation_recovery::cleanup_orphan_silencetrim_tmp(&db_for_recovery).await;
                recovery_handle.state::<AppState>().storage_stats_cache.invalidate_all();
                // #891: lo que versiones anteriores dejaron en el temporal del sistema.
                let _ = tokio::task::spawn_blocking(|| {
                    let removed = crate::download::staging::sweep_legacy_staging(&std::env::temp_dir());
                    if removed > 0 {
                        tracing::info!(removed, "Abandoned download staging directories removed");
                    }
                })
                .await;
                match crate::services::operation_recovery::recover_interrupted_migrations(&db_for_recovery).await {
                    Ok(job_ids) => {
                        for job_id in job_ids {
                            let db = db_for_recovery.clone();
                            let app = recovery_handle.clone();
                            tauri::async_runtime::spawn(async move {
                                if let Err(e) = crate::commands::migration::resume_migration_job(&app, &db, &job_id).await {
                                    tracing::warn!("Failed to resume migration {} after restart: {}", job_id, e);
                                }
                            });
                        }
                    }
                    Err(e) => tracing::warn!("Failed to list interrupted migration jobs: {}", e),
                }
            });

            // #891: límites de la cuarentena de rechazos. Sin límite elegido por
            // el usuario no borra nada.
            let db_for_retention = db_pool_clone.clone();
            let retention_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match crate::download::rejection_retention::enforce(&db_for_retention).await {
                        Ok(removal) if removal.removed_files > 0 => {
                            retention_handle.state::<AppState>().storage_stats_cache.invalidate_all();
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::warn!(%error, "Rejected downloads limits could not be applied");
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(60 * 60)).await;
                }
            });

            // #738: los jobs que quedaron `running` se cierran ahora, sin
            // avisos de algo que pasó en otra sesión; desde aquí el barrido
            // vigila los que sigan vivos, los haya creado quien los haya creado.
            if let Err(error) = rt.block_on(
                syncify_tauri_lib::download::jobs::reconcile_running_jobs_at_startup(
                    &db_pool_clone,
                ),
            ) {
                tracing::warn!(%error, "Could not reconcile running download jobs");
            }
            syncify_tauri_lib::download::job_events::spawn_job_sweeper(
                app.handle().clone(),
                db_pool_clone.clone(),
            );

            // Start background download worker with supervisor
            let handle = app.handle().clone();
            let db = db_pool_clone.clone();
            let state = worker_state_clone.clone();

            tauri::async_runtime::spawn(async move {
                let mut restart_count: u32 = 0;
                const MAX_RESTARTS: u32 = 3;

                loop {
                    // Clone at the TOP of each iteration — each inner spawn
                    // takes ownership via move, so fresh clones are needed
                    // every iteration to avoid E0382 (use of moved value).
                    let handle_clone = handle.clone();      // → inner spawn (worker)
                    let supervisor_emit = handle.clone();   // → outer loop (emit events)
                    let db_clone = db.clone();
                    let state_clone = state.clone();

                    let worker_handle = tokio::task::spawn(async move {
                        let worker = worker::DownloadWorker::new(db_clone, state_clone)
                            .with_app_handle(handle_clone);
                        Box::pin(worker.run()).await;
                    });

                    match worker_handle.await {
                        Ok(()) => {
                            // Worker exited cleanly (stopped by user)
                            tracing::info!("Download worker exited cleanly");
                            break;
                        }
                        Err(join_error) => {
                            restart_count += 1;
                            tracing::error!(
                                "Download worker panicked (restart {}/{}): {}",
                                restart_count,
                                MAX_RESTARTS,
                                join_error
                            );

                            if restart_count >= MAX_RESTARTS {
                                tracing::error!(
                                    "Download worker exceeded max restarts ({}). \
                                     Worker permanently stopped.",
                                    MAX_RESTARTS
                                );
                                use tauri::Emitter;
                                let _ = supervisor_emit.emit(
                                    "worker_fatal",
                                    serde_json::json!({
                                        "message": "Download worker crashed and could not recover.",
                                        "restart_count": restart_count
                                    }),
                                );
                                break;
                            }

                            // Emit restart event
                            use tauri::Emitter;
                            let _ = supervisor_emit.emit(
                                "worker_restarted",
                                serde_json::json!({
                                    "restart_count": restart_count,
                                    "max_restarts": MAX_RESTARTS
                                }),
                            );

                            // Backoff: 5s first, 30s subsequent
                            let backoff = if restart_count == 1 {
                                std::time::Duration::from_secs(5)
                            } else {
                                std::time::Duration::from_secs(30)
                            };
                            tracing::warn!(
                                "Restarting download worker in {:?}...",
                                backoff
                            );
                            tokio::time::sleep(backoff).await;
                        }
                    }
                }
            });

            tracing::info!("Background download worker started (supervised)");

            // Start background enrichment worker (S97)
            let db_for_enrichment = db_pool_clone.clone();
            let enrichment_handle = app.handle().clone();
            let enrichment_worker_state = enrichment_state_clone.clone();
            tauri::async_runtime::spawn(async move {
                let rate_limiter = std::sync::Arc::new(crate::services::rate_limiter::RateLimiter::new());
                let worker = EnrichmentWorker::new(
                    db_for_enrichment,
                    enrichment_worker_state,
                    rate_limiter,
                )
                .with_app_handle(enrichment_handle);

                worker.run().await;
            });

            tracing::info!("Background enrichment worker started");

            // ═══════════════════════════════════════════════════════
            // ITEM 29: SCHEDULED SYNCHRONIZATION
            // Reads the persisted `sync_settings` interval and fires the same
            // flow as the manual tray sync while the toggle is on.
            // ═══════════════════════════════════════════════════════
            sync_scheduler::start_sync_scheduler(app.handle().clone());

            // ═══════════════════════════════════════════════════════
            // ITEM 28: ENVIRONMENT PAUSES (metered network / low battery)
            // Real D-Bus detection (NetworkManager Metered + UPower) wired to
            // the existing `pause_on_metered` / `pause_on_low_battery` flags.
            // ═══════════════════════════════════════════════════════
            system_conditions::start_environment_watch(app.handle().clone());

            // Initialize system tray (TASK-120), isolating any panic from the
            // appindicator FFI (TASK-154): if libayatana-appindicator3 is
            // missing, libappindicator-sys panics before returning an error.
            // catch_unwind contains it so the app degrades to tray-less mode.
            if let Err(e) = tray::setup_system_tray_isolated(app.handle()) {
                tracing::warn!(
                    "System tray unavailable (libayatana-appindicator3 missing?): tray disabled ({})",
                    e
                );
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Solo la ventana principal va a la bandeja (#486): ocultar una
                // ventana de login la dejaba viva y el intento no se cancelaba.
                if tray::should_hide_on_close(window.label()) {
                    let _ = window.hide();
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            // Library
            commands::get_library,
            #[cfg(debug_assertions)]
            commands::debug_deezer_cookie_probe,
            commands::sync_local_library_cmd,
            commands::import_mb_dump,
            commands::get_mb_dump_state,
            commands::get_library_stats,
            commands::get_dashboard_stats,
            commands::get_health_checks,
            commands::get_duplicate_stats,
            commands::query_library,
            // #619: contadores de cabecera, pedidos después de la primera página.
            commands::query_library_counts,
            // L07 (#104): pestaña de álbumes (una fila por álbum vivo).
            commands::query_library_albums,
            // L08 (#105): pestaña de artistas y detalle paginado de pistas.
            commands::query_library_artists,
            commands::query_library_artist_tracks,
            commands::get_artist_track_ids,
            commands::get_artist_queue_tracks,
            // L05 (#102): vista previa y runner de acciones por lotes.
            commands::preview_library_action,
            commands::run_library_action,
            commands::get_library_track_detail,
            commands::delete_track_audio,
            // L09 (#457): restauración manual por pista desde cuarentena.
            commands::restore_track_from_quarantine,
            commands::reset_database,
            commands::search_tracks,
            commands::search_library,
            commands::get_artist,
            commands::get_album,
            commands::repair_artist_links,
            commands::get_playlists,
            commands::get_playlist,
            commands::add_to_playlist,
            commands::create_playlist,
            commands::update_playlist,
            commands::delete_playlist,
            commands::remove_from_playlist,
            commands::reorder_playlist_tracks,
            commands::move_playlist_track,
            commands::clone_playlist,
            commands::merge_playlists,
            commands::split_playlist,
            commands::sort_playlist_tracks,
            commands::sync_playlists,
            commands::sanitize_playlists,
            commands::preview_smart_playlist_count,
            commands::preview_smart_playlist,
            commands::create_smart_playlist,
            commands::update_smart_playlist,
            commands::remove_track,
            commands::bulk_remove_tracks,
            commands::toggle_favorite,
            commands::set_track_favorite,
            commands::get_favorite_tracks,
            commands::get_favorite_track_ids,
            commands::get_favorites_tracks,
            commands::get_favorite_queue_tracks,
            commands::get_favorites_albums,
            commands::get_favorites_artists,
            commands::sync_favorites,
            // SyncRun: contrato de sincronización con estado (issue #65, ADR-0006)
            commands::start_sync_run,
            commands::cancel_sync_run,
            commands::get_sync_run,
            commands::list_sync_runs,
            commands::get_account_sync_status,
            commands::get_sync_run_coverage,
            // Granularidad del sync manual (issue #78, ADR-0006 decisión 25)
            commands::sync_account_scope,
            commands::refresh_playlist,
            commands::import_tidal_mix,
            commands::import_playlist_url,
            commands::get_sync_profile,
            commands::update_sync_profile,
            commands::sync_all_participating_accounts,
            // Scheduler de auto-sync (#464): estado, pausa y reanudación.
            commands::get_sync_scheduler_state,
            commands::pause_auto_sync,
            commands::resume_auto_sync,
            commands::toggle_album_favorite,
            commands::toggle_artist_favorite,
            commands::push_favorite_to_service,
            commands::set_favorite,
            commands::get_favorite_ids,
            commands::get_favorites_counts,
            commands::enqueue_downloads,
            commands::estimate_download_job,
            commands::get_favorite_track_playlists,
            commands::get_download_free_space,
            commands::get_auto_download_new_favorites,
            commands::set_auto_download_new_favorites,
            commands::get_download_jobs,
            commands::get_download_job,
            commands::cancel_download_job,
            commands::retry_download_job_failed,
            commands::clear_download_jobs,
            commands::run_integrity_audit,
            commands::repair_integrity_issues,
            commands::reconcile_downloads_from_storage,
            commands::export_library,
            commands::import_library,
            commands::emit_test_notification,
            commands::show_in_folder,
            commands::open_local_sidecar,
            commands::get_track_metadata,
            commands::get_playback_animated_cover,
            commands::get_track_sources_availability,
            commands::check_track_availability,
            commands::check_tracks_availability,
            // Downloads & Queue Management (Canonical)
            commands::reconcile_queue,
            commands::preflight_download_batch,
            commands::get_queue,
            commands::get_queue_stats,
            commands::audit_download_queue,
            commands::reorder_queue,
            commands::update_queue_priority,
            commands::cancel_download,
            commands::cancel_queue_item,
            commands::retry_queue_item,
            commands::retry_failed,
            commands::retry_failed_by_class,
            commands::clear_completed,
            commands::clear_queue,
            commands::remove_from_queue,
            commands::count_missing_download_files,
            commands::remove_missing_download_rows,
            commands::restore_interrupted_downloads,
            commands::get_worker_status,
            commands::pause_downloads,
            commands::resume_downloads,
            commands::start_worker,
            commands::resume_worker,
            commands::pause_worker,
            commands::set_max_concurrent_downloads,
            commands::get_download_queue,
            commands::get_failed_downloads,
            commands::retry_failed_downloads,
            commands::clear_failed_downloads,
            // Spotify
            commands::start_spotify_auth,
            commands::spotify_auth_callback,
            commands::import_spotify_library,
            commands::enrich_album_metadata,
            commands::import_spotify_playlists,
            // Qobuz
            commands::import_qobuz_library,
            commands::import_qobuz_purchases,
            commands::import_qobuz_playlists,
            commands::enrich_qobuz_album_metadata,
            // Catalog search (P10b, #409): gateway de #402, fichas y acciones.
            commands::catalog_search,
            commands::catalog_album_tracks,
            commands::get_full_album_tracklist,
            commands::get_album_edition_settings,
            commands::set_album_edition_settings,
            commands::set_album_track_version,
            commands::preview_album_export,
            commands::apply_album_export,
            commands::undo_album_export,
            commands::add_missing_album_tracks,
            commands::get_full_artist_discography,
            commands::add_missing_artist_album,
            commands::catalog_artist_albums,
            // P17 (#148): descarga de un resultado de catálogo como job D07.
            // Tidal
            commands::import_tidal_library,
            // Deezer
            commands::import_deezer_library,
            // SoundCloud
            commands::import_soundcloud_library,
            // Apple Music
            commands::import_apple_music_library,
            // Services
            commands::get_service_statuses,
            commands::import_service,
            // Python Auth Bridge
            commands::start_auth,
            commands::get_auth_status,
            commands::logout_service,
            commands::start_auth_and_save,
            commands::refresh_spotify_session,
            commands::validate_all_sessions,
            commands::spotify_auth_webview,
            // Login dentro de la app por cuenta (issue #84)
            commands::start_account_login,
            commands::cancel_account_login,
            commands::account_login_active,
            commands::account_login_outcome,
            commands::get_tidal_login_link,
            commands::open_tidal_login_in_browser,
            commands::tidal_login_fallback_offered,
            commands::submit_tidal_login_redirect,
            // #449: reautenticar UNA cuenta desde su ficha (mismo webview).
            commands::reauthenticate_account,
            // Lyrics
            commands::resolve_track_lyrics,
            commands::get_lyrics,
            commands::get_all_lyrics,
            commands::get_lyrics_versions,
            commands::pin_lyrics_version,
            commands::unpin_lyrics_version,
            commands::get_lyrics_stats,
            commands::get_lyrics_quality_report,
            commands::save_lyrics,
            commands::import_lyrics_file,
            commands::probe_track_lyrics,
            commands::harvest_missing_lyrics,
            commands::cancel_library_sweep,
            commands::get_lastfm_api_key_status,
            commands::set_lastfm_api_key,
            commands::get_scrobble_status,
            commands::set_scrobble_enabled,
            commands::set_lastfm_api_secret,
            commands::start_lastfm_auth,
            commands::complete_lastfm_auth,
            commands::disconnect_lastfm,
            commands::validate_and_save_listenbrainz_token,
            commands::disconnect_listenbrainz,
            commands::retry_scrobble_queue,
            commands::clear_scrobble_queue,
            commands::delete_lyrics,
            commands::batch_delete_lyrics,
            commands::batch_export_lyrics,
            commands::search_lyrics,
            commands::fetch_and_save_lyrics,
            commands::batch_fetch_lyrics,
            commands::batch_fetch_lyrics_with_progress,
            commands::cancel_batch_fetch_lyrics,
            commands::fetch_missing_lyrics,
            commands::get_missing_lyrics_track_ids,
            commands::embed_lyrics,
            commands::batch_embed_lyrics,
            commands::clean_stored_lyrics,
            // S202: karaoke refetch + animated covers
            commands::refetch_karaoke_lyrics,
            commands::cancel_karaoke_refetch,
            commands::sweep_animated_covers,
            commands::cancel_animated_cover_sweep,
            // TASK-111: Sidecar completeness (LRC & covers)
            commands::materialize_missing_lrc_sidecars,
            commands::materialize_missing_covers,
            // S191: tag editor
            commands::read_track_tags,
            commands::write_track_tags,
            // S202 / TASK-7.1 CR-5: country & region tag repair (dry-run + apply)
            commands::plan_country_tag_repair,
            commands::apply_country_tag_repair,
            // Fase 1 del player: motor nativo (rodio + symphonia)
            commands::player_load_track,
            commands::player_load_queue_entry,
            commands::player_pause,
            commands::player_resume,
            commands::player_stop,
            commands::player_seek,
            commands::player_set_volume,
            commands::player_set_rate,
            commands::player_list_output_devices,
            commands::player_set_output_device,
            // #131 (P00): cola de reproducción persistente en SQLite
            commands::playback_queue_get,
            commands::playback_queue_enqueue,
            commands::playback_queue_enqueue_provider_item,
            commands::playback_queue_remove,
            commands::playback_queue_reorder,
            commands::playback_queue_set_current,
            commands::playback_queue_set_current_entry,
            commands::playback_queue_return_to_pending_and_set_current_entry,
            commands::playback_queue_clear,
            commands::playback_history_clear,
            commands::playback_state_set_position,
            commands::playback_state_set_modes,
            commands::playback_state_set_volume,
            commands::playback_state_reset,
            // Downloads
            // Metadata Enrichment
            commands::enrich_metadata_musicbrainz,
            commands::match_musicbrainz,
            commands::resolve_ghost_artists,
            commands::hydrate_stub_albums,
            commands::hydrate_stub_album,
            commands::recalculate_album_total_tracks,
            commands::purge_orphan_empty_albums,
            commands::enrich_genre_lastfm,
            commands::enrich_track,
            commands::start_enrichment_worker,
            commands::pause_enrichment_worker,
            commands::resume_enrichment_worker,
            commands::get_enrichment_status,
            commands::preview_library_enrichment,
            commands::start_library_enrichment,
            commands::cancel_library_enrichment,
            commands::get_library_enrichment_status,
            // Fingerprinting
            commands::check_fingerprint_available,
            commands::identify_audio,
            commands::batch_identify_audio,
            commands::find_audio_duplicates,
            // Conversion (FFmpeg)
            commands::check_ffmpeg_available,
            // Local Library Scanner
            commands::scan_local_library,
            commands::get_local_track_metadata,
            // Progress-Enabled Commands
            commands::scan_local_library_with_progress,
            // FE-6: detiene el watcher de auto-rescan de una ruta de biblioteca
            commands::stop_library_watcher_command,
            commands::list_library_roots,
            commands::add_library_root,
            commands::remove_library_root,
            commands::batch_enrich_metadata,
            // Playlist Commands
            commands::get_playlist_tracks,
            commands::get_playlist_missing_download_track_ids,
            commands::get_playlist_queue_tracks,
            commands::fetch_remote_playlist_tracks,
            commands::export_playlist,
            commands::match_playlist_to_service,
            // #410: modo de conflicto y revisión de conflictos de playlist
            commands::get_playlist_conflict_state,
            commands::set_playlist_conflict_mode,
            commands::list_playlist_conflict_reviews,
            commands::resolve_playlist_conflict_review,
            // #75: casi duplicados de playlist (diff y fusión manual)
            commands::get_playlist_duplicates,
            commands::get_pending_playlist_duplicates,
            commands::resolve_playlist_duplicate,
            // #447: duplicados de biblioteca por ISRC/huella (grupos, diff,
            // fusión manual y deshacer; la vista vive en /library/duplicates)
            commands::get_track_duplicate_clusters,
            commands::get_track_duplicate_diff,
            commands::merge_track_duplicates,
            commands::get_track_merge_undo_blockers,
            commands::undo_track_merge,
            commands::get_track_merges,
            // #516: «no es duplicado» y su deshacer
            commands::dismiss_track_duplicates,
            commands::list_track_duplicate_dismissals,
            commands::undo_track_duplicate_dismissal,
            // #779: fusiones propuestas por la puerta de identidad
            commands::get_track_merge_proposals,
            commands::apply_track_merge_proposals,
            // #815/#816: álbumes y artistas repetidos (vista previa y fusión)
            commands::preview_library_dedup,
            commands::apply_library_dedup,
            commands::list_empty_upc_albums,
            commands::decide_empty_upc_album,
            commands::undo_empty_upc_album_decision,
            commands::link_empty_upc_album,
            // #81/#890: reparación de datos guardados (vista previa y aplicar)
            commands::preview_library_repair,
            commands::apply_library_repair,
            // #422: push opt-in por playlist y fuente (modo, estado y reintento)
            commands::get_playlist_push_state,
            commands::set_playlist_push_mode,
            commands::set_playlist_source_push_mode,
            // #888: envío a una cuenta, siempre vista previa y confirmación.
            commands::list_playlist_send_accounts,
            commands::preview_playlist_send,
            commands::cancel_playlist_send_preview,
            commands::confirm_playlist_send,
            // Dependency Management
            commands::check_dependencies,
            commands::install_dependency,
            commands::install_all_dependencies,
            commands::ensure_dependency,
            // File export (backend-issued dialog path grants & text writes)
            commands::pick_save_file_path,
            commands::pick_open_file_path,
            commands::pick_export_directory_path,
            commands::write_text_file,
            // Single-Track Direct Pipeline

            // Settings
            commands::get_kv_settings,
            // S203: global download quality ceiling
            commands::get_global_max_quality,
            commands::set_global_max_quality,
            commands::save_setting,
            commands::save_settings_batch,
            // WK03b (#434): composición de WebKitGTK (solo Linux). La política
            // de los tres modos vive en `webkit_probe::policy` (#433).
            #[cfg(target_os = "linux")]
            commands::get_composition_mode,
            #[cfg(target_os = "linux")]
            commands::set_composition_mode,
            // Health Check
            commands::run_health_check,
            // Account Management
            commands::get_services,
            commands::get_accounts,
            commands::get_soundcloud_download_status,
            // #445: vigencia de suscripción por cuenta (lectura aditiva).
            commands::get_accounts_subscription_validity,
            // #449: pausa/backoff por cuenta (lectura aditiva).
            commands::get_account_pauses,
            commands::add_account,
            commands::remove_account,
            commands::set_account_state,
            commands::logout_account,
            commands::delete_account,
            commands::reset_account_sync_data,
            commands::refresh_account_identities,
            commands::set_account_display_name,
            commands::update_account_sync_time,
            commands::toggle_account_active,
            commands::set_active_account,
            commands::purge_stale_credentials,
            commands::get_service_auth_status,
            commands::sync_service,
            // Sprint 1: Service Preferences & Sync Settings
            commands::get_service_preferences,
            commands::update_service_preference,
            commands::reorder_service_priorities,
            commands::get_sync_settings,
            commands::update_sync_settings,
            commands::get_service_sync_settings,
            commands::update_service_sync_settings,
            commands::get_service_import_preferences,
            commands::update_service_import_preferences,
            // D09 (#121): cuenta preferida por servicio (tabla de D00).
            commands::get_service_preferred_accounts,
            commands::set_service_preferred_account,
            // Sprint 2: Downloads + File Settings
            commands::get_quality_preferences,
            commands::update_quality_preference,
            commands::get_folder_settings,
            commands::update_folder_settings,
            commands::preview_folder_path,
            // #197 (SB02): get_duplicate_settings/update_duplicate_settings
            // retirados; la tabla sigue para el reset y la matriz lleva el
            // plan de reapertura de la deduplicacion configurable.
            commands::get_audio_processing_settings,
            commands::get_available_qualities_for_service,
            commands::update_audio_processing_settings,
            // P06b (#414): ajuste de crossfade (KV; 0 = gapless).
            commands::get_crossfade_settings,
            commands::set_crossfade_settings,
            // P07b (#415): ganancia de reproducción, separada del etiquetado.
            commands::get_playback_gain_settings,
            commands::set_playback_gain_settings,
            // P09b (#428): EQ paramétrico persistido y aplicado al motor.
            commands::get_player_eq_settings,
            commands::set_player_eq_settings,
            commands::get_loudness_stats,
            commands::get_download_settings,
            commands::save_download_settings,
            commands::get_effective_download_preferences,
            commands::save_effective_download_preferences,
            commands::update_fallback_action,
            commands::clear_download_history,
            // Sprint 3: Lyrics Tab + Settings
            commands::get_lyrics_providers,
            commands::update_lyrics_provider,
            commands::reorder_lyrics_providers,
            commands::get_lyrics_config,
            commands::update_lyrics_config,
            commands::test_lyrics_provider,
            // LY04b (#419): lyrics source credentials
            commands::get_lyrics_source_credential_status,
            commands::save_lyrics_source_credential,
            commands::clear_lyrics_source_credential,
            commands::test_lyrics_source,
            // Sprint 4: Dashboard + Library Detail Views
            commands::reconcile_library_physical_state,
            commands::get_service_health,
            commands::run_batch_health_check,
            commands::get_dashboard_snapshot,
            commands::get_library_snapshots,
            // Sprint 5: Advanced Settings & Polish
            commands::get_advanced_settings,
            commands::update_advanced_settings,
            commands::get_metadata_preferences,
            commands::update_metadata_preferences,
            commands::vacuum_database,
            commands::run_diagnostics,
            commands::reset_to_defaults,
            // Sprint 6: Migration Tab
            commands::get_migration_history,
            commands::get_migration_details,
            commands::get_migration_items_by_status,
            commands::get_migration_items_page,
            commands::get_migration_item_summary,
            commands::export_migration_unmatched_csv,
            commands::preview_migration,
            commands::preflight_migration,
            commands::preview_migration_page,
            commands::cancel_migration_preview,
            commands::get_migration_destinations,
            commands::get_migration_capabilities,
            commands::start_migration,
            commands::cancel_migration,
            commands::retry_failed_items,
            commands::get_migration_journal,
            commands::undo_migration,
            commands::delete_migration,
            commands::get_migration_templates,
            commands::save_migration_template,
            commands::run_scheduled_migration_template_now,
            commands::set_migration_template_schedule_enabled,
            commands::delete_migration_template,
            commands::use_migration_template,
            commands::search_destination_track,
            commands::manual_match_item,
            commands::review_migration_candidates,
            commands::decide_migration_review_item,
            commands::run_migration_audit,
            // Metadata Tab
            commands::update_track_metadata,
            commands::batch_update_track_metadata,
            commands::get_metadata_stats,
            // 80c (#437): revisión y resolución de contradicciones de metadatos.
            commands::delete_decision_history,
            commands::list_library_signals,
            commands::resolve_library_signal,
            commands::list_metadata_reviews,
            commands::resolve_metadata_reviews,
            commands::ediciones_de_pista,
            commands::resolver_aparicion_de_pista,
            commands::get_tracks_needing_metadata,
            commands::fetch_missing_cover_art,
            commands::get_tidal_repair_dry_run,
            commands::get_repair_history,
            commands::audit_catalog_identity,
            commands::plan_catalog_identity_repair,
            commands::apply_catalog_identity_repair,
            // S143B/S159: retroactive track version disambiguation repair
            commands::plan_disambiguation_repair,
            commands::cancel_disambiguation_plan,
            commands::execute_disambiguation_repair,
            commands::cancel_disambiguation_repair,
            commands::plan_uuid_rename_revert,
            commands::execute_uuid_rename_revert,
            commands::get_recovery_audit_summary,
            commands::trigger_startup_reconciliation,
            commands::get_concurrency_stats_summary,
            commands::get_active_concurrency_locks,
            commands::apply_musicbrainz_match,
            commands::reconcile_musicbrainz_tags,
            commands::get_storage_stats,
            commands::get_missing_downloads,
            commands::forget_missing_downloads,
            commands::find_trimmed_downloads,
            commands::get_rejected_downloads_status,
            commands::save_rejected_downloads_limits,
            commands::delete_rejected_downloads,
            commands::list_download_reviews,
            commands::resolve_download_review,
            commands::get_top_artists,
            commands::get_top_genres,
            commands::get_listening_overview,
            commands::get_similar_tracks,
            commands::get_local_playlist_tracks,
            // S201: playlist download mode A (verify + M3U export)
            commands::export_playlist_m3u,
            commands::export_playlist_file,
            // #874: library .m3u8 on demand when no download job will close.
            commands::write_playlist_m3u8,
            // FE-6: import de playlists desde archivo (.m3u/.m3u8/.csv/.txt)
            commands::import_playlist_from_file,
            commands::get_audio_quality_distribution,
            commands::auto_resolve_duplicates,
            // T08b (#383): revisión y resolución de identidad ambigua.
            commands::list_track_identity_reviews,
            commands::resolve_track_identity_review,
            // Service Settings (Sprint 12)
            commands::get_app_settings,
            commands::service_save_settings,
            commands::get_default_download_path,
            commands::get_default_temp_path,
            commands::validate_directory_path,
            // System Logging (Sprint 170)
            commands::get_system_logs,
            commands::clear_system_logs,
            commands::export_system_logs,
            commands::record_system_log,
            commands::get_logging_status,
            // R15: log history read back from the rotating files on disk
            logs_history::read_log_history,
            logs_history::export_log_range,
            // User Reports from Help panel (FE-8)
            commands::save_user_report,
            // Local BPM & Tempo Analysis (Sprint 173)
            commands::analyze_library_bpm,
            commands::cancel_bpm_analysis,
            commands::update_track_bpm_manual,
            // System Tray & Desktop Notifications (TASK-120)
            tray::update_tray_icon,
            tray::update_tray_status,
            tray::update_tray_settings,
            tray::get_tray_settings,
            tray::show_notification,
        ])

        .run(tauri::generate_context!())
        .expect("error while running tauri application");

    services::logging::shutdown_global_file_writer(
        services::logging::DEFAULT_FILE_LOG_FLUSH_TIMEOUT,
    );

    // Mantener vivo `<db>.instance.lock` durante toda la ejecución de Tauri.
    drop(instance_lock);
}
