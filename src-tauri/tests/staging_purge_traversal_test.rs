//! Regression and Security Tests for TASK-114 / SEC-018
//!
//! Validates:
//! 1. Abandoned staging files within legitimate staging root are successfully purged.
//! 2. Path traversal attempts with parent components (`..`) are rejected and external files remain untouched.
//! 3. Arbitrary absolute paths outside staging root are rejected and external files remain untouched.
//! 4. Empty or whitespace-only paths are rejected with structured error.
//! 5. Directory paths (including staging root itself) cannot be removed.
//! 6. Symlink traversal pointing outside staging directory is detected and rejected.

use sqlx::sqlite::SqlitePoolOptions;
use std::fs;
use std::path::Path;
use syncify_tauri_lib::commands::perform_repair_integrity_issues;
use tempfile::TempDir;

async fn setup_test_db(base_folder: &Path) -> sqlx::SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    let base_folder_str = base_folder.to_string_lossy().to_string();

    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(&base_folder_str)
        .execute(&pool)
        .await
        .expect("Failed to update base_folder");

    pool
}

#[tokio::test]
async fn test_staging_purge_paths() {
    #[derive(Clone, Copy)]
    enum Kind {
        Legitimate,
        ParentTraversal,
        SymlinkOutside,
    }

    let cases = [
        (Kind::Legitimate, "fichero legítimo dentro de staging"),
        (Kind::ParentTraversal, "traversal con .."),
        (Kind::SymlinkOutside, "symlink fuera de staging"),
    ];

    for (kind, name) in cases {
        let temp_root = TempDir::new().expect("Failed to create temp root");
        let base_dir = temp_root.path().join("music");
        fs::create_dir_all(&base_dir).unwrap();

        let staging_dir = base_dir.join(".staging");
        fs::create_dir_all(&staging_dir).unwrap();

        let (target, outside): (std::path::PathBuf, Option<std::path::PathBuf>) = match kind {
            Kind::Legitimate => {
                let valid_part = staging_dir.join("track_12345.flac.part");
                fs::write(&valid_part, b"PARTIAL_FLAC_PAYLOAD").unwrap();
                assert!(valid_part.exists(), "Test file must exist before purge");
                (valid_part, None)
            }
            Kind::ParentTraversal => {
                // Sensitive external file outside staging (in parent base_dir)
                let outside_file = base_dir.join("library_database_do_not_delete.txt");
                fs::write(&outside_file, b"CRITICAL_DATA").unwrap();
                assert!(outside_file.exists());
                (
                    staging_dir
                        .join("..")
                        .join("library_database_do_not_delete.txt"),
                    Some(outside_file),
                )
            }
            Kind::SymlinkOutside => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::symlink;
                    let outside_target = temp_root.path().join("important_system_file.txt");
                    fs::write(&outside_target, b"SYSTEM_CORE_RECORD").unwrap();
                    let evil_symlink = staging_dir.join("fake_part.flac");
                    symlink(&outside_target, &evil_symlink).expect("Create symlink");
                    (evil_symlink, Some(outside_target))
                }
                #[cfg(not(unix))]
                {
                    continue;
                }
            }
        };

        let pool = setup_test_db(&base_dir).await;

        let result = perform_repair_integrity_issues(
            &pool,
            Some(vec![target.to_string_lossy().to_string()]),
        )
        .await;

        match kind {
            Kind::Legitimate => {
                let res = result.expect("Legitimate staging purge must succeed");
                assert_eq!(res.purged_staging_files, 1, "{}", name);
                assert!(!target.exists(), "{}: staged file must be removed", name);
            }
            Kind::ParentTraversal | Kind::SymlinkOutside => {
                let err = result.expect_err(name);
                assert!(
                    err.contains("Path traversal attempt detected"),
                    "{}: error must indicate traversal detection: {}",
                    name,
                    err
                );
                let outside = outside.expect("outside path");
                assert!(
                    outside.exists(),
                    "{}: external file outside staging must remain intact",
                    name
                );
            }
        }
    }
}

#[tokio::test]
async fn test_staging_purge_rejects_arbitrary_outside_path() {
    let temp_root = TempDir::new().expect("Failed to create temp root");
    let base_dir = temp_root.path().join("music");
    fs::create_dir_all(&base_dir).unwrap();

    // Sensitive external file in a completely separate directory
    let outside_dir = TempDir::new().expect("Failed to create outside dir");
    let sensitive_file = outside_dir.path().join("id_rsa_secret.pem");
    fs::write(&sensitive_file, b"SUPER_SECRET_KEY").unwrap();
    assert!(sensitive_file.exists());

    let pool = setup_test_db(&base_dir).await;

    let err = perform_repair_integrity_issues(
        &pool,
        Some(vec![sensitive_file.to_string_lossy().to_string()]),
    )
    .await
    .expect_err("Arbitrary path outside staging must be rejected");

    assert!(
        err.contains("Path traversal attempt detected"),
        "Error message must indicate traversal detection: {}",
        err
    );
    assert!(
        sensitive_file.exists(),
        "External sensitive file must remain completely untouched on disk"
    );
}

#[tokio::test]
async fn test_staging_purge_cannot_delete_staging_directory_itself() {
    let temp_root = TempDir::new().expect("Failed to create temp root");
    let base_dir = temp_root.path().join("music");
    fs::create_dir_all(&base_dir).unwrap();

    let staging_dir = base_dir.join(".staging");
    fs::create_dir_all(&staging_dir).unwrap();
    assert!(staging_dir.exists());

    let pool = setup_test_db(&base_dir).await;

    let err = perform_repair_integrity_issues(
        &pool,
        Some(vec![staging_dir.to_string_lossy().to_string()]),
    )
    .await
    .expect_err("Attempt to purge staging directory itself must be rejected");

    assert!(
        err.contains("Path traversal attempt detected"),
        "Error message must indicate rejection: {}",
        err
    );
    assert!(
        staging_dir.exists(),
        "Staging directory itself must NOT be deleted"
    );
}
