//! Test suite for Application Profile Permissions Hardening & LocalStorage Audit [TASK-112]
//!
//! Validates:
//! 1. Directory permissions are hardened to 0700 on Unix.
//! 2. Sensitive files (syncify.db, .crypto_key, cookies, locks, etc.) are hardened to 0600 on Unix.
//! 3. Residual Spotify OAuth WebView localstorage databases are audited and purged.
//! 4. Platform compatibility across Unix and non-Unix environments.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use syncify_tauri_lib::crypto::ensure_secure_profile_permissions;

#[test]
fn test_ensure_secure_profile_permissions_hardens_directories_and_files() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let profile_path = temp_dir.path();

    // Create subdirectories with permissive permissions (0755 / 0777)
    let subdirs = [
        profile_path.join("localstorage"),
        profile_path.join("logs"),
        profile_path.join("mediakeys"),
        profile_path.join("storage"),
        profile_path.join("nested").join("deep_dir"),
    ];

    for dir in &subdirs {
        fs::create_dir_all(dir).expect("Failed to create test directory");
        #[cfg(unix)]
        {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755))
                .expect("Failed to set 0755 permissions");
        }
    }

    // Create mock sensitive profile files with permissive 0644 / 0666 permissions
    let test_files = [
        profile_path.join("syncify.db"),
        profile_path.join(".crypto_key"),
        profile_path.join("cookies"),
        profile_path.join("syncify.db-wal"),
        profile_path.join("syncify.db-shm"),
        profile_path.join("sync-spotify-0.writer.lock"),
        profile_path.join("logs").join("syncify.log"),
        profile_path
            .join("localstorage")
            .join("http_localhost_5173.localstorage"),
    ];

    for file_path in &test_files {
        fs::write(file_path, b"mock sensitive content").expect("Failed to write mock file");
        #[cfg(unix)]
        {
            fs::set_permissions(file_path, fs::Permissions::from_mode(0o644))
                .expect("Failed to set 0644 permissions");
        }
    }

    // Create a residual Spotify OAuth localstorage file to verify audit and purge
    let spotify_ls = profile_path
        .join("localstorage")
        .join("https_accounts.spotify.com_0.localstorage");
    fs::write(&spotify_ls, b"mock_spotify_webview_session_artifacts")
        .expect("Failed to create spotify localstorage file");
    assert!(
        spotify_ls.exists(),
        "Pre-condition: spotify localstorage file exists"
    );

    // Execute hardening routine
    let report = ensure_secure_profile_permissions(profile_path)
        .expect("ensure_secure_profile_permissions failed");

    // Verify Spotify localstorage was purged
    assert!(
        !spotify_ls.exists(),
        "Residual Spotify WebView localstorage file must be purged by hardening routine"
    );
    assert!(
        report.purged_localstorage_files >= 1,
        "Report must reflect at least 1 purged localstorage file"
    );

    #[cfg(unix)]
    {
        // 1. Verify root profile directory has 0700
        let root_mode = fs::metadata(profile_path)
            .expect("Failed to read profile root metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            root_mode, 0o700,
            "Root profile directory must have exactly 0700 permissions"
        );

        // 2. Verify all subdirectories have 0700
        for dir in &subdirs {
            let dir_mode = fs::metadata(dir)
                .unwrap_or_else(|e| panic!("Failed to read metadata for {:?}: {}", dir, e))
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                dir_mode, 0o700,
                "Directory {:?} must have strictly 0700 permissions (got 0{:o})",
                dir, dir_mode
            );
        }

        // 3. Verify all files have 0600
        for file_path in &test_files {
            let file_mode = fs::metadata(file_path)
                .unwrap_or_else(|e| panic!("Failed to read metadata for {:?}: {}", file_path, e))
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                file_mode, 0o600,
                "File {:?} must have strictly 0600 permissions (got 0{:o})",
                file_path, file_mode
            );
        }
    }
}
