//! linux_webkit_startup_and_python_packaging_test.rs
//!
//! Congela los dos arreglos del carril Linux/paquetado:
//!
//! 1. R7 — el arranque en Linux no puede depender de que WebKitGTK consiga un
//!    display EGL. En el AppImage v0.3.0 el proceso moría entero con
//!    "Could not create default EGL display: EGL_BAD_PARAMETER. Aborting..."
//!    (Iris Xe / KDE Wayland). `WEBKIT_DISABLE_DMABUF_RENDERER` solo apaga el
//!    renderer DMABuf y NO basta: el que evita abrir EGL es
//!    `WEBKIT_DISABLE_COMPOSITING_MODE`. Las dos tienen que fijarse en el
//!    proceso, antes de que exista la webview, porque el proceso UI de WebKit
//!    hereda el entorno albornarse.
//!
//! 2. Auditoría 1 — el instalador NSIS de Windows tiene que llevar el runtime
//!    de Python embebido. `tauri.windows.conf.json` lo declara como recurso y
//!    Tauri lo instala en `<exe>/_up_/python/`, que es exactamente donde
//!    `cmd_utils::packaged_python_candidates` lo busca a partir del `scripts/`
//!    que resuelve `cmd_utils::scripts_dir_from`. Si esa cadena se rompe, la
//!    instalación limpia vuelve al Python del sistema en silencio.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use syncify_tauri_lib::cmd_utils::{packaged_python_candidates, scripts_dir_from};
use tempfile::TempDir;

fn src_tauri_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Lee un fuente con saltos de línea LF: en Windows el checkout los convierte
/// a CRLF y las búsquedas de `"\n    }\n"` fallaban solo ahí.
fn read_src(relative: &str) -> String {
    let path = src_tauri_dir().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("No se pudo leer {}: {}", path.display(), e))
        .replace("\r\n", "\n")
}

/// Traducción del recurso de Tauri al path dentro del paquete: cada `..` del
/// glob se convierte en el directorio `_up_` (`resource_relpath` en
/// tauri-utils). Se replica aquí para comprobar, sin depender de tauri-utils,
/// dónde acaba cada recurso que declara la configuración.
fn resource_relpath(path: &Path) -> PathBuf {
    let mut dest = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) => {}
            Component::RootDir => dest.push("_root_"),
            Component::CurDir => {}
            Component::ParentDir => dest.push("_up_"),
            Component::Normal(segment) => dest.push(segment),
        }
    }
    dest
}

// ═══════════════════════════════════════════════════════
// 1. ARRANQUE EN LINUX SIN EGL
// ═══════════════════════════════════════════════════════

#[test]
fn linux_startup_disables_dmabuf_and_compositing_before_the_webview_exists() {
    // #54: la ruta compatible ya no es incondicional; la decide la política y
    // la aplica `StartupRendering::apply_environment`. Lo que no cambia: las
    // dos variables son la ruta compatible y se fijan antes del Builder.
    let startup = read_src("src/webkit_probe/startup.rs");
    let env_at = startup
        .find("pub const COMPATIBLE_ENV")
        .expect("startup.rs declara las variables de la ruta compatible");
    let env_block = &startup[env_at..env_at + 200];
    assert!(
        env_block.contains("\"WEBKIT_DISABLE_DMABUF_RENDERER\""),
        "La ruta compatible sigue desactivando el renderer DMABUF de WebKitGTK"
    );
    assert!(
        env_block.contains("\"WEBKIT_DISABLE_COMPOSITING_MODE\""),
        "La ruta compatible desactiva WEBKIT_DISABLE_COMPOSITING_MODE: sin esto WebKitGTK sigue abriendo EGL y aborta el proceso"
    );
    let apply_at = startup
        .find("pub fn apply_environment")
        .expect("startup.rs aplica la ruta al proceso");
    assert!(
        startup[apply_at..].contains("set_var"),
        "Las variables se fijan con std::env::set_var"
    );

    let src = read_src("src/main.rs");
    let applied_at = src
        .find("rendering.apply_environment()")
        .expect("main.rs aplica la ruta decidida");
    let builder_at = src
        .find("tauri::Builder::default()")
        .expect("main.rs debe seguir montando el Builder de Tauri");
    assert!(
        applied_at < builder_at,
        "Las variables de WebKitGTK se fijan en main() antes de tauri::Builder: el proceso UI de WebKit hereda el entorno al nacerse ({applied_at} vs {builder_at})"
    );
    let block_at = src
        .find("let startup_rendering =")
        .expect("main.rs resuelve la ruta de pintado");
    let linux_cfg_at = src[..block_at]
        .rfind("#[cfg(target_os = \"linux\")]")
        .expect("El bloque de WebKitGTK debe estar detrás de un #[cfg(target_os = \"linux\")]");
    assert!(
        block_at - linux_cfg_at < 100,
        "El cfg de Linux debe seguir pegado a la resolución de la ruta"
    );
}

#[test]
fn linux_startup_does_not_force_software_rendering_on_every_machine() {
    let src = read_src("src/main.rs");
    let webkit_block_end = src
        .find("tauri::Builder::default()")
        .expect("main.rs debe seguir montando el Builder de Tauri");
    let webkit_block = &src[..webkit_block_end];

    // Solo cuenta que se fije la variable: el comentario que explica por qué NO
    // se fuerza sí la nombra.
    assert!(
        !webkit_block.contains("set_var(\"LIBGL_ALWAYS_SOFTWARE\""),
        "Forzar llvmpipe globalmente degrada el render en las máquinas cuya GPU sí funciona: la salida del abort es WEBKIT_DISABLE_COMPOSITING_MODE"
    );
}

#[test]
fn linux_startup_preserves_explicit_webkit_overrides() {
    let startup = read_src("src/webkit_probe/startup.rs");
    let apply_at = startup
        .find("pub fn apply_environment")
        .expect("startup.rs aplica la ruta al proceso");
    let apply = &startup[apply_at..];
    let apply = &apply[..apply
        .find("\n    }\n")
        .expect("cuerpo de apply_environment")];
    assert!(
        apply.contains("std::env::var_os(var).is_none()"),
        "Un override explícito de WEBKIT_DISABLE_* debe prevalecer sobre el default de arranque"
    );
    assert!(
        apply.contains("std::env::set_var(var, \"1\")"),
        "El default solo se fija cuando la variable no estaba definida"
    );
}

#[test]
fn wk01_characterization_separates_web_frames_from_presentation() {
    let src_tauri = src_tauri_dir();
    let repo_root = src_tauri.parent().unwrap();
    let probe = fs::read_to_string(repo_root.join("tools/wk01/webkit_probe.py"))
        .expect("WK-01 deja una sonda aislada reutilizable");
    let fixture = fs::read_to_string(repo_root.join("tools/wk01/fixture.html"))
        .expect("WK-01 deja una fixture fija");

    assert!(
        probe.contains("clock.connect(\"after-paint\""),
        "La presentación se observa con after-paint de GTK, no con requestAnimationFrame"
    );
    assert!(
        probe.contains("Gdk.pixbuf_get_from_window("),
        "X11 aporta además evidencia de píxeles de la ventana"
    );
    assert!(
        fixture.contains("requestAnimationFrame(frame)"),
        "requestAnimationFrame se conserva como señal del proceso web, separada de la presentación"
    );
    assert!(
        probe.contains("hard_deadline_ms"),
        "La sonda tiene un deadline propio además del timeout del supervisor"
    );
}

#[test]
fn wk01_characterization_flushes_partial_evidence_before_a_kill() {
    let src_tauri = src_tauri_dir();
    let repo_root = src_tauri.parent().unwrap();
    let probe = fs::read_to_string(repo_root.join("tools/wk01/webkit_probe.py"))
        .expect("WK-01 deja una sonda aislada reutilizable");

    assert!(
        probe.contains("self.handle.flush()"),
        "Un abort o kill no debe llevarse la evidencia ya emitida"
    );
    assert!(
        probe.contains("json.dumps(payload, sort_keys=True)"),
        "Cada evento es JSON autónomo para poder leer evidencia parcial"
    );
}

#[test]
fn linux_probe_child_bypasses_app_initialization_and_compatibility_defaults() {
    let src = read_src("src/main.rs");
    let dispatch_at = src
        .find("webkit_probe::child_request_from_args")
        .expect("main.rs debe despachar el modo hijo de la sonda");
    let dotenv_at = src
        .find("dotenvy::dotenv()")
        .expect("main.rs sigue cargando .env en desarrollo");
    let hardening_at = src
        .find("WEBKIT HARDENING")
        .expect("main.rs sigue configurando la ruta compatible");

    assert!(
        dispatch_at < dotenv_at && dispatch_at < hardening_at,
        "El hijo debe salir antes de cargar ajustes o fijar WEBKIT_DISABLE_*: debe probar la ruta acelerada aislada"
    );
    assert!(
        src[dispatch_at..hardening_at].contains("webkit_probe::run_probe_child"),
        "El modo hijo ejecuta GTK/WebKit sin entrar en el arranque de Tauri"
    );
    assert!(
        src[dispatch_at..hardening_at].contains("std::process::exit"),
        "El hijo devuelve su código sin continuar con la app principal"
    );
}

#[test]
fn linux_startup_finishes_the_probe_before_building_tauri_and_logs_it() {
    let src = read_src("src/main.rs");
    let probe_at = src
        .find("webkit_probe::probe_for_mode")
        .expect("El arranque de Linux ejecuta la sonda supervisada");
    let hardening_at = src
        .find("WEBKIT HARDENING")
        .expect("El arranque sigue configurando la ruta compatible");
    let builder_at = src
        .find("tauri::Builder::default()")
        .expect("main.rs debe seguir montando el Builder de Tauri");
    let log_at = src
        .find("webkit_probe::log_report")
        .expect("El veredicto y el fingerprint se registran");
    let db_at = src
        .find("db::init_db(&init_handle)")
        .expect("El arranque sigue inicializando la base de datos");

    assert!(
        probe_at < hardening_at && hardening_at < builder_at && builder_at < log_at && log_at < db_at,
        "La sonda termina antes de crear Tauri (no congela una ventana ya creada); los defaults compatibles siguen antes del Builder y el reporte se registra antes de abrir la base"
    );
    let probe_block_on = src[..probe_at]
        .rfind("rt.block_on")
        .expect("La sonda se ejecuta con el runtime existente, sin crear otro");
    assert!(
        probe_block_on < probe_at && probe_at - probe_block_on < 100,
        "La sonda se ejecuta con el runtime existente, sin crear otro"
    );
}

// ═══════════════════════════════════════════════════════
// 3. PLUGINS DE GSTREAMER DENTRO DEL APPIMAGE (auditoría 34)
// ═══════════════════════════════════════════════════════

/// Bloque de configuración de GStreamer dentro de `main.rs`: desde su banner
/// hasta el banner del bloque siguiente.
fn gstreamer_block() -> String {
    let src = read_src("src/main.rs");
    let start = src
        .find("GSTREAMER PLUGINS")
        .expect("main.rs debe seguir configurando GST_PLUGIN_SYSTEM_PATH_1_0");
    let end = src[start..]
        .find("NEUTRALIZE PYTHON ENV")
        .map(|offset| start + offset)
        .expect("El bloque de GStreamer debe seguir seguido por el de Python");
    src[start..end].to_string()
}

#[test]
fn appimage_still_injects_gstreamer_plugins_under_usr_lib() {
    // Desde #276 la cadena del AppImage vive en el script de packaging: la
    // inyección de GStreamer dejó de estar inline en build-linux.yml.
    let script_path = src_tauri_dir()
        .parent()
        .unwrap()
        .join("scripts/ci/package_appimage.sh");
    let script = fs::read_to_string(&script_path)
        .unwrap_or_else(|e| panic!("No se pudo leer {}: {}", script_path.display(), e));
    let plugdir = script
        .lines()
        .find(|line| line.trim_start().starts_with("PLUGDIR="))
        .expect("package_appimage.sh debe seguir inyectando los plugins con PLUGDIR=");

    assert!(
        plugdir.contains("usr/lib/gstreamer-1.0"),
        "El AppImage guarda los plugins en <AppDir>/usr/lib/gstreamer-1.0, que es la ruta que main.rs tiene que buscar: {}",
        plugdir.trim()
    );
}

#[test]
fn gstreamer_search_reaches_the_appimage_layout_without_touching_system_dirs() {
    let block = gstreamer_block();

    // El ejecutable del AppImage vive en <AppDir>/usr/bin: los plugins están un
    // nivel más arriba, en <AppDir>/usr/lib, y NO cuelgan de `project_root`
    // (que resuelve a <AppDir>/resources por los scripts).
    assert!(
        block.contains("current_exe()"),
        "La búsqueda tiene que mirar junto al ejecutable, no solo junto a project_root"
    );
    assert!(
        block.contains("exe_dir.parent()"),
        "Sin exe_dir.parent() el AppImage sigue sin encontrar sus plugins"
    );
    assert!(
        block.contains(".join(\"lib\").join(\"gstreamer-1.0\")"),
        "El sufijo tiene que seguir siendo lib/gstreamer-1.0"
    );
    assert!(
        block.contains("starts_with(\"/usr\")"),
        "Un DEB instala el binario en /usr/bin: apuntar ahí la variable taparía las rutas por defecto de GStreamer"
    );
}

#[test]
fn gstreamer_env_var_is_only_set_to_a_directory_that_has_plugins() {
    let block = gstreamer_block();

    assert!(
        block.contains("read_dir("),
        "Un directorio de plugins vacío es peor que no tocar nada: GST_PLUGIN_SYSTEM_PATH_1_0 sustituye la lista por defecto"
    );
    assert!(
        !block.contains("find(|d| d.is_dir())"),
        "El criterio de selección sigue siendo `is_dir()`, que acepta un directorio vacío"
    );
}

// ═══════════════════════════════════════════════════════
// 2. PYTHON EMBEBIDO EN EL INSTALADOR DE WINDOWS
// ═══════════════════════════════════════════════════════

fn config_resources(name: &str) -> Vec<String> {
    let path = src_tauri_dir().join(name);
    let content = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("No se pudo leer {}: {}", path.display(), e));
    let json: Value = serde_json::from_str(&content)
        .unwrap_or_else(|e| panic!("JSON inválido en {}: {}", path.display(), e));
    json.get("bundle")
        .and_then(|bundle| bundle.get("resources"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{} debe declarar bundle.resources", path.display()))
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .unwrap_or_else(|| panic!("bundle.resources solo admite strings: {}", entry))
                .to_string()
        })
        .collect()
}

#[test]
fn windows_bundle_ships_the_embedded_python_runtime() {
    let resources = config_resources("tauri.windows.conf.json");

    assert!(
        resources.iter().any(|r| r.starts_with("../python/")),
        "El instalador de Windows tiene que empaquetar el runtime embebido: {:?}",
        resources
    );
    assert!(
        !resources.iter().any(|r| r == "../python"),
        "Un glob recursivo evita que un archivo suelto en la raíz de python/ quede fuera: {:?}",
        resources
    );
}

#[test]
fn windows_resources_keep_everything_the_shared_config_declares() {
    // La CLI fusiona `tauri.windows.conf.json` con json_patch::merge, que
    // SUSTITUYE los arrays: lo que no se repita aquí desaparece del instalador.
    let shared = config_resources("tauri.conf.json");
    let windows = config_resources("tauri.windows.conf.json");

    for entry in &shared {
        assert!(
            windows.contains(entry),
            "tauri.windows.conf.json reemplaza bundle.resources y se ha perdido {:?}",
            entry
        );
    }
}

#[test]
fn bundled_python_lands_where_the_resolver_looks_for_it_on_windows() {
    let temp = TempDir::new().unwrap();
    let exe_dir = temp.path().join("Syncify");
    let up_scripts = exe_dir.join("_up_").join("scripts");
    fs::create_dir_all(&up_scripts).unwrap();
    // Marcador con el que `scripts_dir_from` valida un candidate (cmd_utils.rs).
    fs::write(up_scripts.join("dependency_manager.py"), "").unwrap();

    let scripts_dir = scripts_dir_from(Some(&exe_dir), None)
        .expect("El layout del instalador (scripts en _up_/scripts) debe resolverse");
    assert_eq!(scripts_dir, up_scripts);

    // En Windows el candidato es `<padre del scripts>/python/python.exe`
    // (cmd_utils.rs, rama `cfg!(windows)` de packaged_python_candidates).
    let cmd_utils = read_src("src/cmd_utils.rs");
    assert!(
        cmd_utils.contains(r#"const TAURI_UP_DIR: &str = "_up_";"#),
        "cmd_utils.rs debe seguir mapeando `..` al directorio _up_ de Tauri"
    );
    let windows_branch = cmd_utils
        .split("pub fn packaged_python_candidates")
        .nth(1)
        .and_then(|tail| tail.split("candidates.push").nth(1))
        .expect("Debe existir packaged_python_candidates");
    assert!(
        windows_branch.contains(r#"base.join("python").join("python.exe")"#),
        "La rama de Windows de packaged_python_candidates debe seguir apuntando a <_up_>/python/python.exe: {:?}",
        windows_branch
    );

    // Y el recurso declarado en la configuración acaba exactamente ahí.
    let installed = resource_relpath(Path::new("../python/python.exe"));
    assert_eq!(
        installed,
        Path::new("_up_").join("python").join("python.exe")
    );
    assert_eq!(
        exe_dir.join(&installed),
        scripts_dir
            .parent()
            .unwrap()
            .join("python")
            .join("python.exe"),
        "El runtime instalado y el que busca el resolutor tienen que ser el mismo fichero"
    );

    // Comprobación funcional del resolutor con el layout real de la instalación.
    let candidates = packaged_python_candidates(&scripts_dir);
    let expected = if cfg!(windows) {
        exe_dir.join("_up_").join("python").join("python.exe")
    } else {
        exe_dir
            .join("_up_")
            .join("python")
            .join("bin")
            .join("python")
    };
    assert!(
        candidates.contains(&expected),
        "packaged_python_candidates debe ofrecer {:?}, offertas: {:?}",
        expected,
        candidates
    );
}

// ═══════════════════════════════════════════════════════
// 4. RECUPERACIÓN ADECUADA AL PAQUETE (auditoría 36)
// ═══════════════════════════════════════════════════════

#[test]
fn bundled_python_failure_does_not_ask_the_user_for_a_system_pip() {
    let src = read_src("src/main.rs");

    // La detección de runtime empaquetado tiene que usar el mismo resolutor que
    // usa la app, no una heurística nueva.
    assert!(
        src.contains("packaged_python_candidates("),
        "main.rs debe saber si el Python resuelto es el empaquetado antes de redactar la recuperación"
    );

    let recovery_start = src
        .find("let recovery_hint =")
        .expect("main.rs debe elegir el texto de recuperación según el runtime");
    let recovery_end = src[recovery_start..]
        .find("};")
        .map(|offset| recovery_start + offset)
        .expect("El bloque de recovery_hint debe terminar");
    let recovery = &src[recovery_start..recovery_end];

    let bundled_branch = recovery
        .split("if bundled_python {")
        .nth(1)
        .and_then(|tail| tail.split("} else {").next())
        .expect("recovery_hint debe distinguir el runtime empaquetado");
    assert!(
        bundled_branch.contains("reinstall the app"),
        "Al usuario del AppImage/instalador no le sirve un `pip install` en su máquina: {:?}",
        bundled_branch
    );
    assert!(
        !bundled_branch.contains("--break-system-packages"),
        "El texto del runtime empaquetado no debe pedir tocar el Python del sistema: {:?}",
        bundled_branch
    );
    assert!(
        src.contains("\"message\": recovery_hint"),
        "El evento python_deps_missing debe llevar la recuperación elegida, no una fija"
    );
}
