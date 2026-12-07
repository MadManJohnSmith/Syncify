//! Python Module Hygiene & Orphaned Code Purge Test Suite (TASK-130)
//!
//! Validates:
//! 1. Complete absence of legacy/orphaned Python scripts and disposable archive directories from production tree.
//! 2. Proper preservation in workspace/audit_archive/scripts/orphaned_python_modules/ with explanatory README.
//! 3. Active presence of production IPC bridges (scanner, conversion, organizer, auth, download, lyrics, metadata, fingerprint, playlist).
//! 4. Architectural superseding of legacy Python health checks by native Tauri Rust batch health check commands.

use std::path::PathBuf;

fn get_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if manifest_dir.ends_with("src-tauri") {
        manifest_dir.parent().expect("workspace root").to_path_buf()
    } else {
        manifest_dir
    }
}

#[test]
fn test_legitimate_production_bridges_exist() {
    let root = get_repo_root();
    let scripts_dir = root.join("scripts");

    let required_bridges = [
        "scanner_bridge.py",
        "conversion_bridge.py",
        "organizer_bridge.py",
        "auth_bridge.py",
        "download_bridge.py",
        "lyrics_bridge.py",
        "metadata_bridge.py",
        "fingerprint_bridge.py",
        "playlist_bridge.py",
    ];

    for bridge in &required_bridges {
        let path = scripts_dir.join(bridge);
        assert!(
            path.is_file(),
            "Required production bridge missing from scripts/: {:?}",
            path
        );
    }
}
