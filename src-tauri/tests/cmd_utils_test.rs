use syncify_tauri_lib::cmd_utils::{is_executable_file, scripts_dir_from};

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
