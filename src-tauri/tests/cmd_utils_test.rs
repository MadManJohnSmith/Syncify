use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;
use syncify_tauri_lib::cmd_utils::{
    bundled_python_candidates, bundled_tool_candidates, create_python_std_command,
    find_scripts_dir, is_executable_file, packaged_python_candidates, run_command_with_timeout,
    scripts_dir_from, tool_candidates_from,
};

#[test]
fn test_scripts_dir_from_packaged_layouts() {
    let base = std::env::temp_dir().join(format!(
        "syncify_scripts_dir_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    // AppImage/DEB: binario en usr/bin, recursos en usr/lib/<producto>/_up_/scripts
    std::fs::create_dir_all(base.join("appimage/usr/bin")).unwrap();
    std::fs::write(base.join("appimage/usr/bin/syncify-tauri"), b"bin").unwrap();
    std::fs::create_dir_all(base.join("appimage/usr/lib/Syncify/_up_/scripts")).unwrap();
    std::fs::write(
        base.join("appimage/usr/lib/Syncify/_up_/scripts/dependency_manager.py"),
        b"",
    )
    .unwrap();
    assert_eq!(
        scripts_dir_from(Some(&base.join("appimage/usr/bin")), None),
        Some(base.join("appimage/usr/lib/Syncify/_up_/scripts"))
    );

    // Windows NSIS/portable: recursos en _up_/scripts junto al ejecutable
    std::fs::create_dir_all(base.join("nsis/_up_/scripts")).unwrap();
    std::fs::write(base.join("nsis/_up_/scripts/dependency_manager.py"), b"").unwrap();
    assert_eq!(
        scripts_dir_from(Some(&base.join("nsis")), None),
        Some(base.join("nsis/_up_/scripts"))
    );

    // Tarball crudo: scripts/ junto al binario
    std::fs::create_dir_all(base.join("tarball/scripts")).unwrap();
    std::fs::write(base.join("tarball/scripts/dependency_manager.py"), b"").unwrap();
    assert_eq!(
        scripts_dir_from(Some(&base.join("tarball")), None),
        Some(base.join("tarball/scripts"))
    );

    // El override de entorno gana (validado con el marcador)
    assert_eq!(
        scripts_dir_from(
            Some(&base.join("appimage/usr/bin")),
            Some(&base.join("tarball/scripts").to_string_lossy())
        ),
        Some(base.join("tarball/scripts"))
    );

    // Sin ejecutable ni override validado → None (el caller usa el fallback dev)
    assert_eq!(scripts_dir_from(None, None), None);

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn test_find_scripts_dir_falls_back_to_project_root() {
    // Sin layout empaquetado real en el runner de tests, el fallback dev debe
    // preservar el comportamiento histórico: <project_root>/scripts.
    let root = std::env::temp_dir();
    assert_eq!(find_scripts_dir(&root), root.join("scripts"));
}

#[test]
fn the_appimage_python_counts_as_bundled() {
    // En el AppImage el intérprete está en `<AppDir>/resources/python`, pero
    // `scripts/` se resuelve en `usr/lib/Syncify/_up_`: buscar solo junto a
    // `scripts/` lo daba por ausente y el arranque no lo verificaba.
    let root = Path::new("/mnt/AppDir/resources");
    let scripts = Path::new("/mnt/AppDir/usr/lib/Syncify/_up_/scripts");
    let interpreter = if cfg!(windows) {
        "python/python.exe"
    } else {
        "python/bin/python"
    };

    let candidates = bundled_python_candidates(root, scripts);

    assert_eq!(candidates[0], root.join(interpreter));
    // DEB e instalador de Windows: junto a `scripts/`.
    assert!(candidates.contains(&scripts.parent().unwrap().join(interpreter)));
}

#[test]
fn test_packaged_python_candidates_sit_beside_scripts() {
    // El Python empaquetado vive junto al `scripts/` resuelto: es la regla
    // única que cubre `<_up_>/python` (AppImage/DEB) y `<raíz>/python`
    // (tarball crudo). Un renombrado de la convención rompe el arranque con
    // features Python deshabilitadas en todos los paquetes a la vez.
    let scripts = Path::new("/opt/syncify/_up_/scripts");
    let candidates = packaged_python_candidates(scripts);
    assert_eq!(
        candidates.len(),
        1,
        "un candidato por layout: {candidates:?}"
    );
    if cfg!(windows) {
        assert_eq!(
            candidates[0],
            Path::new("/opt/syncify/_up_/python/python.exe")
        );
    } else {
        assert_eq!(
            candidates[0],
            Path::new("/opt/syncify/_up_/python/bin/python")
        );
    }

    // Tarball crudo: scripts/ junto al binario.
    let tarball = packaged_python_candidates(Path::new("/dist/Syncify-Linux-Raw/scripts"));
    if cfg!(windows) {
        assert_eq!(
            tarball[0],
            Path::new("/dist/Syncify-Linux-Raw/python/python.exe")
        );
    } else {
        assert_eq!(
            tarball[0],
            Path::new("/dist/Syncify-Linux-Raw/python/bin/python")
        );
    }

    // En el árbol dev no hay `python/` junto a `scripts/`; el candidato no
    // debe existir para no pisar el `.venv` de desarrollo.
    let repo_scripts = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .join("scripts");
    for candidate in packaged_python_candidates(&repo_scripts) {
        assert!(
            !candidate.exists(),
            "el árbol dev no debe contener Python empaquetado en {candidate:?}"
        );
    }
}

#[test]
fn test_bundled_tool_candidates_cover_exe_dir_and_bin() {
    let candidates = bundled_tool_candidates("ffmpeg");
    let exe_dir = std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("exe directory")
        .to_path_buf();
    let file = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };

    assert!(
        candidates.contains(&exe_dir.join(file)),
        "candidates must include the executable directory: {:?}",
        candidates
    );
    assert!(
        candidates.contains(&exe_dir.join("bin").join(file)),
        "candidates must include bin/ beside the executable: {:?}",
        candidates
    );
    assert!(
        candidates.len() >= 4,
        "candidates must also walk up one level: {:?}",
        candidates
    );
}

/// #672 B1: un `ffmpeg` dejado en la carpeta desde la que se lanza la app
/// (Descargas, un USB) no debe ganar al del sistema. El cwd solo cuenta
/// cuando es un checkout de Syncify (desarrollo: `bin/` del repo).
#[test]
fn test_tool_candidates_ignore_a_cwd_that_is_not_a_syncify_checkout() {
    let exe_dir = tempfile::tempdir().expect("exe dir");
    let cwd = tempfile::tempdir().expect("cwd");
    let file = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };

    let candidates = tool_candidates_from("ffmpeg", Some(exe_dir.path()), Some(cwd.path()));
    assert!(
        candidates.iter().all(|c| !c.starts_with(cwd.path())),
        "un cwd cualquiera no aporta herramientas: {candidates:?}"
    );
    assert!(candidates.contains(&exe_dir.path().join(file)));

    std::fs::create_dir_all(cwd.path().join("scripts")).expect("scripts");
    std::fs::write(cwd.path().join("scripts").join("dependency_manager.py"), "").expect("marker");
    let candidates = tool_candidates_from("ffmpeg", Some(exe_dir.path()), Some(cwd.path()));
    assert!(
        candidates.contains(&cwd.path().join("bin").join(file)),
        "el checkout de desarrollo conserva su bin/: {candidates:?}"
    );
}

#[test]
fn test_resolve_tool_rejects_non_executable_candidate() {
    // tauri-build copies the externalBin placeholders (plain text, mode 644)
    // to target/<profile>/ on every build. The resolver must not accept them
    // as tool binaries, or it would spawn an inert file instead of falling
    // through to the system PATH (BD-2 acoustic test regression).
    let dir = std::env::temp_dir().join("syncify-cmdutils-test-placeholder");
    std::fs::create_dir_all(&dir).expect("create dir");
    let placeholder = dir.join("ffmpeg");
    std::fs::write(&placeholder, b"# PLACEHOLDER").expect("write placeholder");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&placeholder, std::fs::Permissions::from_mode(0o644))
            .expect("clear exec bit");
        assert!(
            !is_executable_file(&placeholder),
            "a mode-644 placeholder must not count as an executable tool"
        );
        std::fs::set_permissions(&placeholder, std::fs::Permissions::from_mode(0o755))
            .expect("set exec bit");
        assert!(
            is_executable_file(&placeholder),
            "a real executable copy must be accepted"
        );
    }

    #[cfg(not(unix))]
    assert!(is_executable_file(&placeholder));

    let _ = std::fs::remove_file(&placeholder);
}

#[test]
fn test_create_python_std_command_env_injection() {
    let scripts_dir = Path::new("/fake/scripts/dir");
    let cmd = create_python_std_command("python", Some(scripts_dir));

    let envs: Vec<(&OsStr, Option<&OsStr>)> = cmd.get_envs().collect();

    assert!(
        envs.iter()
            .any(|(k, v)| *k == "PYTHONUNBUFFERED" && *v == Some(OsStr::new("1"))),
        "PYTHONUNBUFFERED=1 must be set in std::process::Command"
    );

    assert!(
        envs.iter()
            .any(|(k, v)| *k == "PYTHONIOENCODING" && *v == Some(OsStr::new("utf-8"))),
        "PYTHONIOENCODING=utf-8 must be set in std::process::Command"
    );

    assert!(
        envs.iter()
            .any(|(k, v)| *k == "PYTHONPATH" && *v == Some(scripts_dir.as_os_str())),
        "PYTHONPATH must be set when scripts_dir is provided"
    );
}

#[tokio::test]
async fn test_run_command_with_timeout_terminates_cleanly() {
    #[cfg(unix)]
    let mut cmd = tokio::process::Command::new("sleep");
    #[cfg(unix)]
    cmd.arg("5");

    #[cfg(windows)]
    let mut cmd = tokio::process::Command::new("ping");
    #[cfg(windows)]
    cmd.args(["-n", "6", "127.0.0.1"]);

    let start = std::time::Instant::now();
    let res = run_command_with_timeout(cmd, Duration::from_millis(250)).await;
    let elapsed = start.elapsed();

    assert!(res.is_err(), "Command should have timed out");
    let err_msg = res.unwrap_err();
    assert!(
        err_msg.contains("timed out"),
        "Error message should indicate timeout: {}",
        err_msg
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "Execution should abort near timeout duration, elapsed: {:?}",
        elapsed
    );
}

/// #672 B4: el intérprete de reserva se resuelve a ruta absoluta desde el
/// PATH; las entradas relativas (el cwd, `.`) no cuentan, así que un `python`
/// plantado donde se lanza la app no se ejecuta.
#[cfg(unix)]
#[test]
fn find_program_in_path_returns_absolute_paths_and_ignores_relative_entries() {
    // Solo Unix: fuera de él la importación quedaría sin uso y clippy falla.
    use syncify_tauri_lib::cmd_utils::find_program_in_path;

    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!(
        "syncify_path_lookup_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let planted = base.join("cwd");
    let real = base.join("usr/bin");
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    for dir in [&planted, &real] {
        let exe = dir.join("python3");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    // El directorio relativo "." va primero: no puede ganar.
    let path_var = std::env::join_paths([
        std::path::PathBuf::from("."),
        std::path::PathBuf::from(""),
        real.clone(),
    ])
    .unwrap();
    let found = find_program_in_path(&["python3", "python"], Some(&path_var));
    assert_eq!(found, Some(real.join("python3")));
    assert!(found.unwrap().is_absolute());

    // Solo entradas relativas o PATH ausente: nada que ejecutar.
    let relative_only = std::env::join_paths(["."]).unwrap();
    assert_eq!(
        find_program_in_path(&["python3"], Some(&relative_only)),
        None
    );
    assert_eq!(find_program_in_path(&["python3"], None), None);

    // Un fichero sin bit de ejecución no es un intérprete.
    let inert = base.join("inert");
    std::fs::create_dir_all(&inert).unwrap();
    std::fs::write(inert.join("python3"), b"x").unwrap();
    let inert_path = std::env::join_paths([inert]).unwrap();
    assert_eq!(find_program_in_path(&["python3"], Some(&inert_path)), None);

    std::fs::remove_dir_all(&base).ok();
}
