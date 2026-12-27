//! Shared pre-creation canonical path confinement validator for file export commands.
//!
//! Prevents CWE-59 symlink directory-creation escapes by canonicalizing and
//! verifying containment of the deepest existing ancestor (and every
//! intermediate existing component under the allowed base) *before* calling
//! `std::fs::create_dir_all`.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// Policy configuration for validating an export destination path.
pub struct WritePathPolicy<'a> {
    pub allowed_extensions: &'a [&'a str],
    pub missing_extension_error: &'a str,
    pub disallowed_extension_error: fn(&str) -> String,
    pub check_protected_system_paths: bool,
}

/// System and credential directories where exports must never be written.
pub fn is_protected_system_path(target_path: &Path) -> bool {
    let path_str = target_path.to_string_lossy().replace('\\', "/");
    let lower = path_str.to_lowercase();
    [
        "/etc", "/proc", "/sys", "/dev", "/var", "/usr", "/bin", "/sbin", "/boot", "/lib",
    ]
    .iter()
    .any(|root| path_str == *root || path_str.starts_with(&format!("{root}/")))
        // /var/home es el home de las distros atómicas (Silverblue, Kinoite).
        && !path_str.starts_with("/var/home/")
        || [
            "/.ssh",
            "/.gnupg",
            "/.aws",
            "/.config/autostart",
            "/.local/bin",
            ":/windows/",
            ":/program files",
        ]
        .iter()
        .any(|part| lower.contains(part))
        || lower.ends_with(":/windows")
}

/// Walk up from `path` using `symlink_metadata` (so dangling symlinks are not
/// skipped) to find the deepest existing entry and the missing relative
/// components beneath it.
fn split_existing_ancestor<'a>(path: &'a Path) -> Result<(&'a Path, Vec<&'a OsStr>), String> {
    let mut existing = path;
    let mut missing: Vec<&'a OsStr> = Vec::new();

    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(name) = existing.file_name() {
                    missing.push(name);
                }
                match existing.parent() {
                    Some(parent) if parent != existing => existing = parent,
                    _ => {
                        return Err(format!(
                            "Could not resolve the folder {}: no existing ancestor found",
                            path.display()
                        ));
                    }
                }
            }
            Err(e) => {
                return Err(format!(
                    "Could not resolve the folder {}: {}",
                    existing.display(),
                    e
                ));
            }
        }
    }

    missing.reverse();
    Ok((existing, missing))
}

/// Canonicalize an allowed base directory.
///
/// Only includes raw uncanonicalized fallback components when `canonicalize`
/// fails because the allowed base does not yet exist on disk.
fn canonicalize_allowed_base(base: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(base) {
        return canon;
    }

    if let Ok((existing, missing)) = split_existing_ancestor(base) {
        if let Ok(mut canon) = std::fs::canonicalize(existing) {
            for comp in missing {
                canon.push(comp);
            }
            return canon;
        }
    }

    base.to_path_buf()
}

/// Validates that a write destination path conforms to sandbox confinement,
/// path traversal restrictions, extension whitelisting, and symlink safety.
///
/// Crucially, this resolves and verifies the deepest existing ancestor and all
/// intermediate existing path components *before* creating any missing
/// directories on disk.
pub fn validate_safe_write_path_with_policy(
    target_path: &Path,
    allowed_bases: &[PathBuf],
    policy: &WritePathPolicy<'_>,
) -> Result<PathBuf, String> {
    // 1. Must be an absolute path
    if !target_path.is_absolute() {
        return Err("Access denied: the path must be absolute".to_string());
    }

    // 2. Reject path traversal sequences (.. or ParentDir)
    for component in target_path.components() {
        if matches!(component, Component::ParentDir) {
            return Err("Access denied: the path contains '..'".to_string());
        }
    }

    // 3. Filename & hidden file check
    let file_name = target_path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or_else(|| "Access denied: invalid file name".to_string())?;

    if file_name.starts_with('.') {
        return Err("Access denied: hidden or configuration files can't be written".to_string());
    }

    // 4. Case-insensitive extension whitelist check
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());

    let ext_str = match &ext {
        Some(e) => e.as_str(),
        None => return Err(policy.missing_extension_error.to_string()),
    };

    if !policy.allowed_extensions.contains(&ext_str) {
        return Err((policy.disallowed_extension_error)(ext_str));
    }

    // 5. Defense in depth: protected system & credential directories
    if policy.check_protected_system_paths && is_protected_system_path(target_path) {
        return Err("Access denied: that is a protected system folder".to_string());
    }

    if allowed_bases.is_empty() {
        return Err("Access denied: no allowed folders are defined".to_string());
    }

    // 6. Lexical containment check against allowed bases
    let matching_bases: Vec<&PathBuf> = allowed_bases
        .iter()
        .filter(|base| target_path.starts_with(base))
        .collect();
    if matching_bases.is_empty() {
        return Err("Access denied: the path is outside the allowed folders".to_string());
    }

    let parent = target_path
        .parent()
        .ok_or_else(|| "Access denied: the path has no valid parent folder".to_string())?;

    // 7. Canonicalize allowed bases without adding raw uncanonicalized clones
    //    for bases that already exist.
    let canonical_allowed_bases: Vec<PathBuf> = allowed_bases
        .iter()
        .map(|b| canonicalize_allowed_base(b))
        .collect();

    // 8. Pre-creation ancestor resolution and containment verification
    let (existing_ancestor, missing_components) = split_existing_ancestor(parent)?;

    let canonical_ancestor = std::fs::canonicalize(existing_ancestor).map_err(|e| {
        format!(
            "Could not resolve the folder {}: {}",
            existing_ancestor.display(),
            e
        )
    })?;

    if !canonical_ancestor.is_dir() {
        return Err(format!(
            "Could not resolve the folder {}: not a directory",
            existing_ancestor.display()
        ));
    }

    let mut resolved_parent = canonical_ancestor.clone();
    for comp in &missing_components {
        resolved_parent.push(comp);
    }

    if !canonical_allowed_bases
        .iter()
        .any(|base| resolved_parent.starts_with(base))
    {
        return Err(
            "Access denied: the destination folder resolves outside the allowed folders"
                .to_string(),
        );
    }

    // Verify that no intermediate existing component at or below a matching
    // allowed base escapes canonical_allowed_bases (e.g. symlink out and back in).
    let mut cur = existing_ancestor;
    while matching_bases.iter().any(|base| cur.starts_with(base)) {
        let canon_cur = std::fs::canonicalize(cur)
            .map_err(|e| format!("Could not resolve the folder {}: {}", cur.display(), e))?;
        if !canonical_allowed_bases
            .iter()
            .any(|base| canon_cur.starts_with(base))
        {
            return Err(
                "Access denied: the destination folder resolves outside the allowed folders"
                    .to_string(),
            );
        }
        match cur.parent() {
            Some(p) if p != cur => cur = p,
            _ => break,
        }
    }

    if policy.check_protected_system_paths && is_protected_system_path(&resolved_parent) {
        return Err("Access denied: that is a protected system folder".to_string());
    }

    // 9. Create missing subdirectories under the verified canonical ancestor
    if !missing_components.is_empty() {
        std::fs::create_dir_all(&resolved_parent).map_err(|e| {
            format!(
                "Could not create the directory {}: {}",
                resolved_parent.display(),
                e
            )
        })?;
    }

    // 10. Re-canonicalize parent and verify containment
    let canonical_parent = std::fs::canonicalize(parent)
        .map_err(|e| format!("Could not resolve the folder {}: {}", parent.display(), e))?;

    if !canonical_allowed_bases
        .iter()
        .any(|base| canonical_parent.starts_with(base))
    {
        return Err(
            "Access denied: the destination folder resolves outside the allowed folders"
                .to_string(),
        );
    }

    if policy.check_protected_system_paths && is_protected_system_path(&canonical_parent) {
        return Err("Access denied: that is a protected system folder".to_string());
    }

    let safe_target = canonical_parent.join(file_name);

    if policy.check_protected_system_paths && is_protected_system_path(&safe_target) {
        return Err("Access denied: that is a protected system folder".to_string());
    }

    // 11. Prevent symlink overwriting or escaping via existing symlinks
    if safe_target.is_symlink()
        || std::fs::symlink_metadata(&safe_target)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    {
        return Err("Access denied: symbolic links can't be overwritten".to_string());
    }

    if safe_target.exists() {
        let canonical_target = std::fs::canonicalize(&safe_target)
            .map_err(|e| format!("Could not resolve the existing file: {}", e))?;
        if policy.check_protected_system_paths && is_protected_system_path(&canonical_target) {
            return Err("Access denied: that is a protected system folder".to_string());
        }
        if !canonical_allowed_bases
            .iter()
            .any(|base| canonical_target.starts_with(base))
        {
            return Err(
                "Access denied: the existing file resolves outside the allowed folders".to_string(),
            );
        }
    }

    Ok(safe_target)
}

#[cfg(test)]
mod tests {
    use crate::commands::backup::validate_safe_backup_export_path_with_bases;
    use crate::commands::playlists::validate_safe_m3u_write_path_with_bases;
    use crate::commands::tools::validate_safe_write_path_with_bases;

    #[test]
    fn valid_nested_paths_succeed_and_create_directories_inside_allowed_base() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let allowed_base = temp.path().join("allowed");
        std::fs::create_dir_all(&allowed_base).expect("create allowed_base");
        let bases = vec![allowed_base.clone()];

        let write_target = allowed_base.join("new_dir/sub_dir/notes.txt");
        let safe_write = validate_safe_write_path_with_bases(&write_target, &bases)
            .expect("nested write path should succeed");
        assert!(allowed_base.join("new_dir/sub_dir").is_dir());
        assert_eq!(
            safe_write.file_name().and_then(|f| f.to_str()),
            Some("notes.txt")
        );

        let m3u_target = allowed_base.join("new_m3u/sub_dir/list.m3u8");
        let safe_m3u = validate_safe_m3u_write_path_with_bases(&m3u_target, &bases)
            .expect("nested m3u path should succeed");
        assert!(allowed_base.join("new_m3u/sub_dir").is_dir());
        assert_eq!(
            safe_m3u.file_name().and_then(|f| f.to_str()),
            Some("list.m3u8")
        );

        let backup_target = allowed_base.join("new_backup/sub_dir/library.json");
        let safe_backup = validate_safe_backup_export_path_with_bases(&backup_target, &bases)
            .expect("nested backup path should succeed");
        assert!(allowed_base.join("new_backup/sub_dir").is_dir());
        assert_eq!(
            safe_backup.file_name().and_then(|f| f.to_str()),
            Some("library.json")
        );
    }

    #[test]
    fn non_existent_allowed_base_allows_creating_nested_directories() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let allowed_base = temp.path().join("future_app_dir");
        assert!(!allowed_base.exists());
        let bases = vec![allowed_base.clone()];

        let target = allowed_base.join("nested/export.json");
        let safe = validate_safe_backup_export_path_with_bases(&target, &bases)
            .expect("non-existent allowed base should be created safely");
        assert!(allowed_base.join("nested").is_dir());
        assert_eq!(
            safe.file_name().and_then(|f| f.to_str()),
            Some("export.json")
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_rejected_without_creating_outside_directory() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let allowed_base = temp.path().join("allowed");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&allowed_base).expect("create allowed_base");
        std::fs::create_dir_all(&outside).expect("create outside");

        let link = allowed_base.join("link");
        std::os::unix::fs::symlink(&outside, &link).expect("create symlink");
        let bases = vec![allowed_base];

        let write_target = link.join("created_outside/escape.txt");
        let write_err = validate_safe_write_path_with_bases(&write_target, &bases)
            .expect_err("write validator must reject symlink escape");
        assert!(
            write_err.contains("Access denied"),
            "unexpected error: {write_err}"
        );
        assert!(
            !outside.join("created_outside").exists(),
            "write validator must not create directories outside allowed base"
        );

        let m3u_target = link.join("created_outside/escape.m3u");
        let m3u_err = validate_safe_m3u_write_path_with_bases(&m3u_target, &bases)
            .expect_err("m3u validator must reject symlink escape");
        assert!(
            m3u_err.contains("Access denied"),
            "unexpected error: {m3u_err}"
        );
        assert!(
            !outside.join("created_outside").exists(),
            "m3u validator must not create directories outside allowed base"
        );

        let backup_target = link.join("created_outside/escape.json");
        let backup_err = validate_safe_backup_export_path_with_bases(&backup_target, &bases)
            .expect_err("backup validator must reject symlink escape");
        assert!(
            backup_err.contains("Access denied"),
            "unexpected error: {backup_err}"
        );
        assert!(
            !outside.join("created_outside").exists(),
            "backup validator must not create directories outside allowed base"
        );
    }

    #[cfg(unix)]
    #[test]
    fn intermediate_symlink_escaping_and_returning_is_rejected() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let allowed_base = temp.path().join("allowed");
        let inner = allowed_base.join("inner");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&inner).expect("create inner");
        std::fs::create_dir_all(&outside).expect("create outside");

        // allowed/out_link -> outside, and outside/back_link -> allowed/inner
        std::os::unix::fs::symlink(&outside, allowed_base.join("out_link"))
            .expect("create out_link");
        std::os::unix::fs::symlink(&inner, outside.join("back_link")).expect("create back_link");

        let bases = vec![allowed_base.clone()];
        let target = allowed_base.join("out_link/back_link/new_sub/file.txt");
        let err = validate_safe_write_path_with_bases(&target, &bases)
            .expect_err("intermediate symlink escaping allowed base must be rejected");
        assert!(err.contains("Access denied"), "unexpected error: {err}");
        assert!(
            !inner.join("new_sub").exists(),
            "must not create directories when an intermediate component escapes"
        );
    }

    #[cfg(unix)]
    #[test]
    fn broken_symlink_rejected_without_creating_directories() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let allowed_base = temp.path().join("allowed");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&allowed_base).expect("create allowed_base");
        std::fs::create_dir_all(&outside).expect("create outside");

        let broken_link = allowed_base.join("dangling");
        std::os::unix::fs::symlink(outside.join("nonexistent"), &broken_link)
            .expect("create dangling symlink");

        let bases = vec![allowed_base];
        let target = broken_link.join("created_outside/file.txt");
        let res = validate_safe_write_path_with_bases(&target, &bases);
        assert!(res.is_err(), "broken symlink must be rejected");
        assert!(!outside.join("nonexistent").exists());
    }
}
