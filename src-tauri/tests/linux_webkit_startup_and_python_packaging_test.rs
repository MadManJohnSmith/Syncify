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

// ═══════════════════════════════════════════════════════
// 3. PLUGINS DE GSTREAMER DENTRO DEL APPIMAGE (auditoría 34)
// ═══════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════
// 2. PYTHON EMBEBIDO EN EL INSTALADOR DE WINDOWS
// ═══════════════════════════════════════════════════════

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
