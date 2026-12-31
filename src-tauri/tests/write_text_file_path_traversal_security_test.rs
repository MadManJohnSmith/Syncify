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
use std::time::Duration;
use syncify_tauri_lib::commands::{
    get_allowed_write_directories, import_lyrics_file, write_m3u_to_disk, write_text_file,
};
#[cfg(unix)]
use syncify_tauri_lib::commands::{
    validate_safe_lyrics_read_path_with_bases, validate_safe_m3u_write_path_with_bases,
    validate_safe_write_path_with_bases,
};
use syncify_tauri_lib::services::dialog_grants::{DialogGrantOp, DialogGrantState};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

fn make_grant_app() -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(DialogGrantState::default());
    app
}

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

    let app = make_grant_app();
    let grants = app.state::<DialogGrantState>();

    for (path, content, expected_messages) in cases {
        let result = write_text_file(grants.clone(), path.clone(), content.to_string(), None).await;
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

    let app = make_grant_app();
    let grants = app.state::<DialogGrantState>();

    for path in dangerous_files {
        let path_str = path.to_string_lossy().to_string();
        let result = write_text_file(
            grants.clone(),
            path_str.clone(),
            "malicious code".to_string(),
            None,
        )
        .await;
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
    let app = make_grant_app();
    let grants = app.state::<DialogGrantState>();

    assert_eq!(
        write_text_file(grants.clone(), "".to_string(), "hello".to_string(), None)
            .await
            .unwrap_err(),
        "The destination path is empty",
        "Empty path must be rejected"
    );
    assert_eq!(
        write_text_file(grants.clone(), "   ".to_string(), "hello".to_string(), None)
            .await
            .unwrap_err(),
        "The destination path is empty",
        "Whitespace-only path must be rejected"
    );

    let doc_dir = resolve_writable_documents_test_dir();
    let valid_path = doc_dir.join("empty_test.txt").to_string_lossy().to_string();
    assert_eq!(
        write_text_file(grants, valid_path, "".to_string(), None)
            .await
            .unwrap_err(),
        "Nothing to export: the content is empty",
        "Empty content must be rejected"
    );
}

#[tokio::test]
async fn test_nested_subdirectory_creation_in_allowed_directory() {
    let app = make_grant_app();
    let grants = app.state::<DialogGrantState>();
    let base_test_dir = resolve_writable_documents_test_dir();
    let test_dir = base_test_dir.join("nested_creation_test");
    let nested_dir = test_dir.join("nested_folder");
    let target_file = nested_dir.join("subfolder").join("test_log.log");
    let content = "2026-03-30 12:00:00 [INFO] Syncify test log entry\n";

    let result = write_text_file(
        grants,
        target_file.to_string_lossy().to_string(),
        content.to_string(),
        None,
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

#[tokio::test]
async fn test_ungranted_arbitrary_paths_rejected_across_all_three_commands() {
    let outside_dir = tempfile::tempdir().expect("create outside tempdir");
    let write_target = outside_dir.path().join("ungranted.txt");
    let m3u_target = outside_dir.path().join("ungranted.m3u");
    let lyrics_target = outside_dir.path().join("ungranted.lrc");
    fs::write(&lyrics_target, "[00:01.00] Hello world\n").expect("seed lyrics file");

    let app = tauri::test::mock_app();
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(1),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: std::sync::Arc::new(
            syncify_tauri_lib::services::ConcurrencyManager::new(),
        ),
        identity_duplicates_cache:
            syncify_tauri_lib::services::identity_duplicates::IdentityDuplicatesCache::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.manage(DialogGrantState::default());
    let app_state = app.state::<AppState>();
    let grants = app.state::<DialogGrantState>();

    // 1. write_text_file without a backend dialog grant must reject paths outside default bases.
    let write_res = write_text_file(
        grants.clone(),
        write_target.to_string_lossy().into_owned(),
        "untrusted".to_string(),
        None,
    )
    .await;
    assert!(
        write_res.is_err(),
        "write_text_file must reject ungranted path outside default allowed dirs"
    );
    assert!(
        !write_target.exists(),
        "ungranted write_text_file must not create file"
    );

    // Forged grant token must also be rejected.
    let forged_res = write_text_file(
        grants.clone(),
        write_target.to_string_lossy().into_owned(),
        "untrusted".to_string(),
        Some("forged-token-123".to_string()),
    )
    .await;
    assert!(
        forged_res.is_err(),
        "write_text_file must reject forged grant token"
    );

    // 2. write_m3u_to_disk without a backend dialog grant must reject paths outside default bases.
    let m3u_res = write_m3u_to_disk(m3u_target.to_str().unwrap(), "#EXTM3U\n");
    assert!(
        m3u_res.is_err(),
        "write_m3u_to_disk must reject ungranted path outside default allowed dirs"
    );
    assert!(
        !m3u_target.exists(),
        "ungranted write_m3u_to_disk must not create file"
    );

    // 3. import_lyrics_file without a backend dialog grant must reject paths outside default bases.
    let lyrics_res = import_lyrics_file(
        app_state,
        grants,
        1,
        lyrics_target.to_string_lossy().into_owned(),
        None,
    )
    .await;
    let lyrics_err = lyrics_res
        .expect_err("import_lyrics_file must reject ungranted path outside default allowed dirs");
    assert!(
        lyrics_err.contains("Acceso denegado")
            || lyrics_err.contains("Access denied")
            || lyrics_err.contains("LYRICS_PATH_OUTSIDE_ALLOWED"),
        "expected access-rejection error for ungranted import_lyrics_file, got: {lyrics_err}"
    );
}

#[cfg(unix)]
#[test]
fn test_symlinked_parent_directories_to_protected_folders_rejected_for_all_validators() {
    let work = tempfile::tempdir().expect("create work tempdir");
    let sim_home = work.path().join("sim_home");
    let sim_ssh = sim_home.join(".ssh");
    let sim_autostart = sim_home.join(".config").join("autostart");
    let sim_local_bin = sim_home.join(".local").join("bin");
    fs::create_dir_all(&sim_ssh).expect("create sim .ssh");
    fs::create_dir_all(&sim_autostart).expect("create sim .config/autostart");
    fs::create_dir_all(&sim_local_bin).expect("create sim .local/bin");

    // 1. Symlinked parent -> /etc (write_text_file validator)
    let link_to_etc = work.path().join("link_to_etc");
    std::os::unix::fs::symlink("/etc", &link_to_etc).expect("symlink to /etc");
    let etc_via_link = link_to_etc.join("syncify_canary.txt");
    let etc_bases = vec![link_to_etc.clone(), PathBuf::from("/etc")];
    assert!(
        validate_safe_write_path_with_bases(&etc_via_link, &etc_bases).is_err(),
        "write validator must reject symlinked parent pointing to /etc even if in allowed_bases"
    );
    // Also verify M3U validator rejects symlinked parent -> /etc
    let etc_m3u_via_link = link_to_etc.join("syncify_canary.m3u");
    assert!(
        validate_safe_m3u_write_path_with_bases(&etc_m3u_via_link, &etc_bases).is_err(),
        "M3U validator must reject symlinked parent pointing to /etc even if in allowed_bases"
    );

    // 2. Symlinked parent -> sim_home/.ssh (write_m3u_to_disk + validators)
    let link_to_ssh = work.path().join("link_to_ssh");
    std::os::unix::fs::symlink(&sim_ssh, &link_to_ssh).expect("symlink to .ssh");
    let ssh_m3u = link_to_ssh.join("canary.m3u");
    let ssh_bases = vec![link_to_ssh.clone(), sim_ssh.clone()];
    assert!(
        write_m3u_to_disk(ssh_m3u.to_str().unwrap(), "#EXTM3U\n").is_err(),
        "write_m3u_to_disk must reject symlinked parent pointing to /.ssh"
    );
    assert!(
        validate_safe_m3u_write_path_with_bases(&ssh_m3u, &ssh_bases).is_err(),
        "M3U validator must reject symlinked parent pointing to /.ssh even if in allowed_bases"
    );
    let ssh_txt = link_to_ssh.join("canary.txt");
    assert!(
        validate_safe_write_path_with_bases(&ssh_txt, &ssh_bases).is_err(),
        "write validator must reject symlinked parent pointing to /.ssh even if in allowed_bases"
    );
    assert!(
        !sim_ssh.join("canary.m3u").exists(),
        "no file may be written into /.ssh"
    );

    // 3. Symlinked parent -> sim_home/.config/autostart (lyrics import + write + M3U validators)
    let link_to_autostart = work.path().join("link_to_autostart");
    std::os::unix::fs::symlink(&sim_autostart, &link_to_autostart)
        .expect("symlink to .config/autostart");
    let autostart_txt = link_to_autostart.join("canary.txt");
    fs::write(sim_autostart.join("canary.txt"), "lyrics canary").expect("seed canary.txt");
    let autostart_bases = vec![link_to_autostart.clone(), sim_autostart.clone()];
    assert!(
        validate_safe_lyrics_read_path_with_bases(&autostart_txt, &autostart_bases).is_err(),
        "lyrics validator must reject symlinked parent pointing to /.config/autostart even if in allowed_bases"
    );
    assert!(
        validate_safe_write_path_with_bases(&autostart_txt, &autostart_bases).is_err(),
        "write validator must reject symlinked parent pointing to /.config/autostart even if in allowed_bases"
    );
    let autostart_m3u = link_to_autostart.join("canary.m3u");
    assert!(
        validate_safe_m3u_write_path_with_bases(&autostart_m3u, &autostart_bases).is_err(),
        "M3U validator must reject symlinked parent pointing to /.config/autostart even if in allowed_bases"
    );

    // 4. Symlinked parent -> sim_home/.local/bin (covered by unified is_protected_system_path)
    let link_to_local_bin = work.path().join("link_to_local_bin");
    std::os::unix::fs::symlink(&sim_local_bin, &link_to_local_bin).expect("symlink to .local/bin");
    let local_bin_lrc = link_to_local_bin.join("canary.lrc");
    fs::write(sim_local_bin.join("canary.lrc"), "[00:01.00] canary").expect("seed canary.lrc");
    let local_bin_bases = vec![link_to_local_bin.clone(), sim_local_bin.clone()];
    assert!(
        validate_safe_lyrics_read_path_with_bases(&local_bin_lrc, &local_bin_bases).is_err(),
        "lyrics validator must reject symlinked parent pointing to /.local/bin"
    );

    // 5. Symlinked parent escaping a granted base directory into another non-system folder
    let granted_dir = work.path().join("granted");
    let outside_dir = work.path().join("outside");
    fs::create_dir_all(&granted_dir).expect("create granted dir");
    fs::create_dir_all(&outside_dir).expect("create outside dir");
    let escape_link = granted_dir.join("escape_link");
    std::os::unix::fs::symlink(&outside_dir, &escape_link).expect("symlink outside granted dir");
    let escape_nested = escape_link.join("new_sub").join("escape.txt");
    assert!(
        validate_safe_write_path_with_bases(&escape_nested, std::slice::from_ref(&granted_dir))
            .is_err(),
        "write validator must reject symlinked ancestor escaping granted base before creating dirs"
    );
    assert!(
        !outside_dir.join("new_sub").exists(),
        "validator must not create subdirectories through an escaping symlink"
    );
}

#[tokio::test]
async fn test_backend_dialog_grants_single_use_op_bound_and_expiry() {
    let custom_dir = tempfile::tempdir().expect("create custom non-system dir");
    let file_a = custom_dir.path().join("custom_export.lrc");
    let file_b = custom_dir.path().join("other_export.lrc");

    let app = tauri::test::mock_app();
    app.manage(DialogGrantState::default());
    let grants = app.state::<DialogGrantState>();

    // Issue a single-use Write grant for file_a
    let selection = grants
        .issue_file_grant(&file_a, DialogGrantOp::Write)
        .expect("issuing Write grant for non-system dir must succeed");

    // Wrong target path with valid token must fail (and not write file_b).
    let wrong_path_res = write_text_file(
        grants.clone(),
        file_b.to_string_lossy().into_owned(),
        "[00:01.00] Wrong target".to_string(),
        Some(selection.grant_token.clone()),
    )
    .await;
    assert!(
        wrong_path_res.is_err(),
        "token must not authorize a different file path"
    );
    assert!(!file_b.exists());

    // Matching target path with valid Write grant must succeed.
    let ok_res = write_text_file(
        grants.clone(),
        selection.path.clone(),
        "[00:01.00] Custom export".to_string(),
        Some(selection.grant_token.clone()),
    )
    .await;
    assert!(
        ok_res.is_ok(),
        "matching backend Write grant must succeed: {:?}",
        ok_res.err()
    );
    assert_eq!(
        fs::read_to_string(&file_a).unwrap(),
        "[00:01.00] Custom export"
    );

    // Reusing the same single-use token must fail.
    let replay_res = write_text_file(
        grants.clone(),
        selection.path.clone(),
        "[00:02.00] Replay".to_string(),
        Some(selection.grant_token),
    )
    .await;
    assert!(
        replay_res.is_err(),
        "single-use dialog grant must not be reusable"
    );

    // A Read grant must not authorize write_text_file.
    let read_selection = grants
        .issue_file_grant(&file_a, DialogGrantOp::Read)
        .expect("issuing Read grant for existing file must succeed");
    let wrong_op_res = write_text_file(
        grants.clone(),
        read_selection.path,
        "[00:03.00] Wrong op".to_string(),
        Some(read_selection.grant_token),
    )
    .await;
    assert!(
        wrong_op_res.is_err(),
        "Read grant must not authorize write_text_file"
    );

    // Directory grant allows multiple writes inside the chosen folder.
    let batch_dir = custom_dir.path().join("batch_lyrics");
    fs::create_dir_all(&batch_dir).expect("create batch dir");
    let dir_selection = grants
        .issue_directory_grant(&batch_dir, DialogGrantOp::Write)
        .expect("issuing Directory Write grant must succeed");
    for name in ["track1.lrc", "track2.lrc"] {
        let dest = PathBuf::from(&dir_selection.path).join(name);
        let res = write_text_file(
            grants.clone(),
            dest.to_string_lossy().into_owned(),
            "[00:01.00] Batch line".to_string(),
            Some(dir_selection.grant_token.clone()),
        )
        .await;
        assert!(
            res.is_ok(),
            "Directory grant must allow writing {}: {:?}",
            name,
            res.err()
        );
    }

    // Expired grant must be rejected.
    let short_app = tauri::test::mock_app();
    short_app.manage(DialogGrantState::new(Duration::from_millis(1)));
    let short_grants = short_app.state::<DialogGrantState>();
    let expired_target = custom_dir.path().join("expired.txt");
    let expired_sel = short_grants
        .issue_file_grant(&expired_target, DialogGrantOp::Write)
        .expect("issue short-lived grant");
    tokio::time::sleep(Duration::from_millis(15)).await;
    let expired_res = write_text_file(
        short_grants,
        expired_sel.path,
        "too late".to_string(),
        Some(expired_sel.grant_token),
    )
    .await;
    assert!(
        expired_res.is_err(),
        "expired dialog grant must be rejected"
    );
}

#[cfg(unix)]
#[test]
fn test_symlinked_read_grant_returns_target_parent_base() {
    let real_dir = tempfile::tempdir().expect("create real target dir");
    let link_dir = tempfile::tempdir().expect("create symlink parent dir");
    let real_file = real_dir.path().join("song.lrc");
    fs::write(&real_file, "[00:01.00] Hello").expect("write real lyrics");
    let link_path = link_dir.path().join("song_link.lrc");
    std::os::unix::fs::symlink(&real_file, &link_path).expect("create symlink");

    let grants = DialogGrantState::default();
    let selection = grants
        .issue_file_grant(&link_path, DialogGrantOp::Read)
        .expect("issuing Read grant for valid symlinked file must succeed");

    let returned = PathBuf::from(&selection.path);
    let bases = grants
        .resolve_allowed_bases(
            &returned,
            Some(&selection.grant_token),
            DialogGrantOp::Read,
            Vec::new,
        )
        .expect("resolved allowed base must authorize the canonical returned symlink target");
    assert_eq!(bases.len(), 1);
    assert!(
        returned.starts_with(&bases[0]),
        "canonical target {} must sit inside granted base {}",
        returned.display(),
        bases[0].display()
    );
}

#[test]
fn test_protected_windows_root_directory_rejected() {
    use std::path::Path;
    use syncify_tauri_lib::commands::tools::is_protected_system_path;
    assert!(is_protected_system_path(Path::new(r"C:\Windows")));
    assert!(is_protected_system_path(Path::new(r"C:\Windows\System32")));
    assert!(is_protected_system_path(Path::new(r"\\?\C:\Windows")));
    assert!(!is_protected_system_path(Path::new(
        r"C:\Users\me\windows_lyrics"
    )));
}
