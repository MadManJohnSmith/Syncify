//! Security Test Suite for [TASK-87] / [SEC-003]
//! Path Traversal Mitigation and Sandbox Confinement in `write_text_file` IPC Command
//!
//! Validates:
//! 1. Absolute path enforcement & rejection of path traversal (`..`) sequences to /etc/, ~/.bashrc, ~/.ssh/.
//! 2. Rejection of dangerous extensions (.sh, .exe, .bat, .bashrc, .desktop, .service) in allowed directories.
//! 3. Prevention of symlink hijacking / traversal.

mod common;

use common::{render_ipc_string, resolve_sandbox_test_base, resolve_secondary_sandbox_dir};
use std::fs;
use std::path::PathBuf;
use syncify_tauri_lib::commands::{
    get_allowed_write_directories, validate_safe_write_path_with_bases, write_text_file,
};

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
async fn test_path_traversal_sequences_rejected() {
    let download_dir = secondary_allowed_write_dir();
    let doc_dir = resolve_writable_documents_test_dir();

    // Traversal using .. components toward sensitive targets (/etc/, ~/.bashrc, ~/.ssh/)
    let traversal_cases = [
        // STRING crudo (superficie real de IPC), sin prefijo verbatim: sobre
        // `\\?\` el parseo de components() no clasifica los `..` como
        // ParentDir y el pre-check de traversal del validador no los ve.
        format!("{}/../.bashrc", render_ipc_string(&download_dir)),
        format!("{}/../../etc/passwd.txt", render_ipc_string(&download_dir)),
        format!(
            "{}/../.ssh/authorized_keys",
            render_ipc_string(&download_dir)
        ),
        format!("{}/sub/../../.profile", render_ipc_string(&download_dir)),
        // STRING crudo (superficie real de IPC), sin prefijo verbatim: sobre
        // `\\?\` el parseo de components() no clasifica los `..` como
        // ParentDir y el pre-check de traversal del validador no los ve.
        format!("{}/../../../etc/shadow.log", render_ipc_string(&doc_dir)),
        format!("{}/../.bashrc", render_ipc_string(&doc_dir)),
        format!("{}/../.ssh/id_rsa.txt", render_ipc_string(&doc_dir)),
        "/etc/passwd".to_string(),
        "/etc/cron.d/malicious.txt".to_string(),
        "/var/log/audit.log".to_string(),
    ];

    for path in traversal_cases {
        let result = write_text_file(path.clone(), "malicious_payload".to_string()).await;
        assert!(
            result.is_err(),
            "Path traversal attempt must be rejected for path: {}",
            path
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("sandbox violation") || err.contains("Acceso denegado"),
            "Error message for {} must indicate sandbox violation or access denied, got: {}",
            path,
            err
        );
    }
}

#[tokio::test]
async fn test_relative_paths_rejected() {
    let relative_cases = [
        "export.txt".to_string(),
        "./export.json".to_string(),
        "../export.csv".to_string(),
        "subdir/export.m3u".to_string(),
    ];

    for path in relative_cases {
        let result = write_text_file(path.clone(), "some text".to_string()).await;
        assert!(result.is_err(), "Relative path must be rejected: {}", path);
        let err = result.unwrap_err();
        assert!(
            err.contains("absoluta"),
            "Error should mention absolute path requirement for {}, got: {}",
            path,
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
                || err.contains("sandbox violation"),
            "Error must identify forbidden extension or hidden file for {}, got: {}",
            path_str,
            err
        );
    }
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
        let validation_res = validate_safe_write_path_with_bases(&symlink_path, &allowed_bases);
        assert!(
            validation_res.is_err(),
            "Writing to a symlink must be rejected"
        );
        let err = validation_res.unwrap_err();
        assert!(
            err.contains("enlaces simbólicos") || err.contains("sandbox violation"),
            "Error message must specify symlink protection, got: {}",
            err
        );

        // Verify victim file was not modified
        let victim_content = fs::read_to_string(&outside_target).expect("Read victim");
        assert_eq!(victim_content, "pre-existing victim content");
    }
}
