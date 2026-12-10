//! #670: el protocolo `asset:` no puede leer cualquier fichero del disco.
//!
//! El alcance estático de `tauri.conf.json` se limita a los directorios de la
//! app y de música/descargas del sistema; los sidecars (portada HD, portada
//! animada, booklet) de las carpetas del usuario se habilitan fichero a
//! fichero cuando `get_track_metadata` los devuelve.

use std::path::{Path, PathBuf};
use tauri::Manager;

/// En Linux, `audio_dir`/`download_dir` salen de `user-dirs.dirs`, que un
/// runner sin escritorio no tiene: el test aporta el suyo.
fn provide_xdg_user_dirs() {
    #[cfg(target_os = "linux")]
    {
        static CONFIG: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        CONFIG.get_or_init(|| {
            let dir = tempfile::tempdir().expect("tempdir");
            std::fs::write(
                dir.path().join("user-dirs.dirs"),
                "XDG_MUSIC_DIR=\"$HOME/Music\"\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
            )
            .expect("write user-dirs.dirs");
            std::env::set_var("XDG_CONFIG_HOME", dir.path());
            dir
        });
    }
}

fn app_with_repo_asset_scope() -> tauri::App<tauri::test::MockRuntime> {
    provide_xdg_user_dirs();
    let conf_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
    let raw = std::fs::read_to_string(&conf_path).expect("read tauri.conf.json");
    let repo_config: tauri::Config = serde_json::from_str(&raw).expect("parse tauri.conf.json");

    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.config_mut().app.security.asset_protocol =
        repo_config.app.security.asset_protocol.clone();
    context.config_mut().identifier = repo_config.identifier.clone();
    tauri::test::mock_builder()
        .build(context)
        .expect("build mock app")
}

fn outside_paths() -> Vec<PathBuf> {
    let mut paths = vec![std::env::temp_dir().join("syncify-asset-scope-probe.txt")];
    if cfg!(windows) {
        paths.push(PathBuf::from(r"C:\Windows\System32\drivers\etc\hosts"));
    } else {
        paths.push(PathBuf::from("/etc/passwd"));
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(home.join(".ssh").join("id_ed25519"));
    }
    paths
}

#[test]
fn el_alcance_estatico_no_alcanza_ficheros_fuera_de_las_carpetas_de_la_app() {
    let app = app_with_repo_asset_scope();
    let scope = app.asset_protocol_scope();
    for path in outside_paths() {
        assert!(
            !scope.is_allowed(&path),
            "asset: no debe servir {}",
            path.display()
        );
    }
}

#[test]
fn el_alcance_estatico_cubre_datos_de_la_app_musica_y_descargas() {
    let app = app_with_repo_asset_scope();
    let scope = app.asset_protocol_scope();
    let resolver = app.path();
    for dir in [
        resolver.app_data_dir().expect("app data dir"),
        resolver.audio_dir().expect("audio dir"),
        resolver.download_dir().expect("download dir"),
    ] {
        let cover = dir.join("Artist").join("Album").join("cover.jpg");
        assert!(
            scope.is_allowed(&cover),
            "{} fuera de alcance",
            cover.display()
        );
    }
}
