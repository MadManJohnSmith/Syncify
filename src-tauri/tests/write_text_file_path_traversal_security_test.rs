//! Security Test Suite for [TASK-87] / [SEC-003]
//! Path Traversal Mitigation and Sandbox Confinement in `write_text_file` IPC Command
//!
//! Validates:
//! 1. Absolute path enforcement & rejection of path traversal (`..`) sequences to /etc/, ~/.bashrc, ~/.ssh/.
//! 2. Confinement to allowed user directories (Downloads, Documents, app data).
//! 3. Extension whitelisting (.txt, .json, .csv, .m3u, .m3u8, .log, .lrc, .ttml)
//!    and rejection of dangerous extensions (.sh, .exe, .bat, .bashrc, .desktop, .service).
//! 4. Prevention of symlink hijacking / traversal.
//! 5. Successful writes for legitimate paths and formats with cleanup in allowed directories.

mod common;

use common::{render_ipc_string, resolve_sandbox_test_base, resolve_secondary_sandbox_dir};
use std::fs;
use std::path::PathBuf;
use syncify_tauri_lib::commands::{get_allowed_write_directories, write_text_file};

/// Resolves a writable directory strictly confined to the write sandbox for live tests.
///
/// The base is derived from `get_allowed_write_directories()` rather than from
/// `dirs::document_dir()`, which only reads `$XDG_CONFIG_HOME/user-dirs.dirs`
/// on Linux and returns `None` without it: on the `ubuntu-latest` CI runner
/// these helpers used to panic in `expect` before any assertion ran.
fn resolve_writable_documents_test_dir() -> PathBuf {
    resolve_sandbox_test_base(
        &[get_allowed_write_directories()],
        "syncify_sec003_e2e_tests",
    )
}

/// Returns a second allowed base outside the primary sandbox, so the suite can
/// still assert that legitimate paths outside the primary test directory are
/// accepted. Falls back to the primary base when the platform discovers no
/// further allowed directory, which is the case on a bare CI runner.
fn secondary_allowed_write_dir() -> PathBuf {
    resolve_secondary_sandbox_dir(
        &resolve_writable_documents_test_dir(),
        &[get_allowed_write_directories()],
        "syncify_sec003_e2e_tests",
    )
}

#[tokio::test]
async fn test_rejected_paths_explain_why() {
    let download_dir = secondary_allowed_write_dir();
    let doc_dir = resolve_writable_documents_test_dir();

    let sandbox_errors: &[&str] = &["sandbox violation", "Acceso denegado", "Access denied"];
    let relative_errors: &[&str] = &["absoluta", "absolute"];
    // (ruta, contenido, mensajes de error aceptables)
    let cases: Vec<(String, &str, &[&str])> = vec![
        // Traversal usando componentes .. hacia objetivos sensibles
        // (/etc/, ~/.bashrc, ~/.ssh/). STRING crudo (superficie real de IPC), sin
        // prefijo verbatim: sobre `\\?\` el parseo de components() no clasifica
        // los `..` como ParentDir y el pre-check de traversal no los ve.
        (
            format!("{}/../.bashrc", render_ipc_string(&download_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!("{}/../../etc/passwd.txt", render_ipc_string(&download_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!(
                "{}/../.ssh/authorized_keys",
                render_ipc_string(&download_dir)
            ),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!("{}/sub/../../.profile", render_ipc_string(&download_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!("{}/../../../etc/shadow.log", render_ipc_string(&doc_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!("{}/../.bashrc", render_ipc_string(&doc_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            format!("{}/../.ssh/id_rsa.txt", render_ipc_string(&doc_dir)),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            "/etc/passwd".to_string(),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            "/etc/cron.d/malicious.txt".to_string(),
            "malicious_payload",
            sandbox_errors,
        ),
        (
            "/var/log/audit.log".to_string(),
            "malicious_payload",
            sandbox_errors,
        ),
        // Rutas relativas: deben rechazarse por no ser absolutas.
        ("export.txt".to_string(), "some text", relative_errors),
        ("./export.json".to_string(), "some text", relative_errors),
        ("../export.csv".to_string(), "some text", relative_errors),
        (
            "subdir/export.m3u".to_string(),
            "some text",
            relative_errors,
        ),
    ];

    for (path, content, expected_messages) in cases {
        let result = write_text_file(path.clone(), content.to_string()).await;
        assert!(result.is_err(), "Path must be rejected: {}", path);
        let err = result.unwrap_err();
        assert!(
            expected_messages.iter().any(|msg| err.contains(msg)),
            "Error message for {} must contain one of {:?}, got: {}",
            path,
            expected_messages,
            err
        );
    }
}

#[tokio::test]
async fn test_dangerous_extensions_rejected_in_allowed_directories() {
    let download_dir = secondary_allowed_write_dir();
    let doc_dir = resolve_writable_documents_test_dir();

    let dangerous_files = [
        download_dir.join("malware.sh"),
        download_dir.join("payload.exe"),
        download_dir.join("script.bat"),
        download_dir.join("app.desktop"),
        download_dir.join("daemon.service"),
        download_dir.join(".bashrc"),
        download_dir.join(".bash_profile"),
        download_dir.join(".profile"),
        download_dir.join("exploit.py"),
        download_dir.join("binary.bin"),
        download_dir.join("library.so"),
        download_dir.join("library.dll"),
        doc_dir.join("evil.sh"),
        doc_dir.join("ransomware.exe"),
        doc_dir.join("startup.service"),
        doc_dir.join(".hidden_config"),
    ];

    for path in dangerous_files {
        let path_str = path.to_string_lossy().to_string();
        let result = write_text_file(path_str.clone(), "malicious code".to_string()).await;
        assert!(
            result.is_err(),
            "Dangerous extension/file must be rejected: {}",
            path_str
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("extensión")
                || err.contains("ocultos")
                || err.contains("aren't allowed")
                || err.contains("allowed extension")
                || err.contains("hidden")
                || err.contains("sandbox violation"),
            "Error must identify forbidden extension or hidden file for {}, got: {}",
            path_str,
            err
        );
    }
}

#[tokio::test]
async fn test_empty_path_or_content_rejected() {
    assert_eq!(
        write_text_file("".to_string(), "hello".to_string())
            .await
            .unwrap_err(),
        "The destination path is empty",
        "Empty path must be rejected"
    );
    assert_eq!(
        write_text_file("   ".to_string(), "hello".to_string())
            .await
            .unwrap_err(),
        "The destination path is empty",
        "Whitespace-only path must be rejected"
    );

    let doc_dir = resolve_writable_documents_test_dir();
    let valid_path = doc_dir.join("empty_test.txt").to_string_lossy().to_string();
    assert_eq!(
        write_text_file(valid_path, "".to_string())
            .await
            .unwrap_err(),
        "Nothing to export: the content is empty",
        "Empty content must be rejected"
    );
}

#[tokio::test]
async fn test_nested_subdirectory_creation_in_allowed_directory() {
    let base_test_dir = resolve_writable_documents_test_dir();
    let test_dir = base_test_dir.join("nested_creation_test");
    let nested_dir = test_dir.join("nested_folder");
    let target_file = nested_dir.join("subfolder").join("test_log.log");
    let content = "2026-03-30 12:00:00 [INFO] Syncify test log entry\n";

    let result = write_text_file(
        target_file.to_string_lossy().to_string(),
        content.to_string(),
    )
    .await;

    assert!(
        result.is_ok(),
        "Nested directory creation within allowed directory should succeed: {:?}",
        result.err()
    );

    let read_back = fs::read_to_string(&target_file).expect("File must be readable");
    assert_eq!(read_back, content);

    // Clean up created test folder
    let _ = fs::remove_file(&target_file);
    let _ = fs::remove_dir_all(&test_dir);
}

// El escape por symlink de la prueba es un mecanismo POSIX (std::os::unix);
// en Windows crear el enlace exige privilegio y no hay equivalente portable,
// asi que la defensa se ejercita en la pata unix (la comprobacion de
// symlink_metadata del validador es cross-platform y cubre los symlinks
// NTFS en produccion).
#[cfg(unix)]
#[tokio::test]
async fn test_symlink_overwriting_prevented() {
    let temp_sandbox = tempfile::tempdir().expect("Must create temp sandbox dir");
    let outside_dir = tempfile::tempdir().expect("Must create outside dir");

    let allowed_bases = vec![temp_sandbox.path().to_path_buf()];

    // Create a target file outside the sandbox
    let outside_target = outside_dir.path().join("victim.txt");
    fs::write(&outside_target, "pre-existing victim content").expect("Write outside victim");

    // Create a symlink inside the sandbox pointing to the outside victim file
    let symlink_path = temp_sandbox.path().join("link_to_victim.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside_target, &symlink_path).expect("Create symlink");

    #[cfg(unix)]
    {
        let validation_res = syncify_tauri_lib::commands::validate_safe_write_path_with_bases(
            &symlink_path,
            &allowed_bases,
        );
        assert!(
            validation_res.is_err(),
            "Writing to a symlink must be rejected"
        );
        let err = validation_res.unwrap_err();
        assert!(
            err.contains("enlaces simbólicos")
                || err.contains("symbolic links")
                || err.contains("sandbox violation"),
            "Error message must specify symlink protection, got: {}",
            err
        );

        // Verify victim file was not modified
        let victim_content = fs::read_to_string(&outside_target).expect("Read victim");
        assert_eq!(victim_content, "pre-existing victim content");
    }
}
