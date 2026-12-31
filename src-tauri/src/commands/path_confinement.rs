//! Shared canonical path confinement validators and allowed-directory discovery
//! for file read and export commands.
//!
//! Write validation prevents CWE-59 symlink directory-creation escapes by
//! canonicalizing and verifying containment of the deepest existing ancestor
//! (and every intermediate existing component under the allowed base) *before*
//! calling `std::fs::create_dir_all`.
//!
//! Read validation centralizes path-confinement checks (empty/UNC prefixes,
//! absolute/traversal checks, protected system paths, hidden files, extensions
//! or compound suffixes, size bounds, symlink policy, and canonical base
//! containment) behind a typed [`ReadPathPolicy`] and [`PathConfinementError`].

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// Configuration of standard user and application directories included when
/// building allowed base directory sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AllowedDirectoryScope {
    pub include_audio: bool,
    pub include_home_music: bool,
    pub include_desktop: bool,
}

/// Discovers standard allowed base directories (Downloads, Documents, and
/// `com.syncify.app` under local/roaming data dirs, plus optional Audio,
/// `~/Music`, and Desktop directories), canonicalizing existing paths and
/// returning a sorted, deduplicated list.
pub fn collect_allowed_directories(scope: AllowedDirectoryScope) -> Vec<PathBuf> {
    let mut bases = Vec::new();

    let mut push_dir = |dir: PathBuf| {
        if let Ok(canon) = std::fs::canonicalize(&dir) {
            bases.push(canon);
        }
        bases.push(dir);
    };

    if scope.include_audio {
        if let Some(audio) = dirs::audio_dir() {
            push_dir(audio);
        }
    }

    if scope.include_home_music {
        if let Some(home) = dirs::home_dir() {
            push_dir(home.join("Music"));
        }
    }

    if let Some(download) = dirs::download_dir() {
        push_dir(download);
    }

    if let Some(doc) = dirs::document_dir() {
        push_dir(doc);
    }

    if scope.include_desktop {
        if let Some(desktop) = dirs::desktop_dir() {
            push_dir(desktop);
        }
    }

    if let Some(data_local) = dirs::data_local_dir() {
        push_dir(data_local.join("com.syncify.app"));
    }

    if let Some(data) = dirs::data_dir() {
        push_dir(data.join("com.syncify.app"));
    }

    bases.sort();
    bases.dedup();
    bases
}

/// Returns `true` when `path` uses a Windows UNC or device-namespace prefix
/// (such as `\\server\share`, `//server/share`, `\\.\...`, or `\\?\UNC\...`),
/// while still permitting local verbatim disk paths (`\\?\C:\...`).
pub fn has_disallowed_windows_prefix(path: &Path) -> bool {
    for component in path.components() {
        if let Component::Prefix(prefix) = component {
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(..)
                    | std::path::Prefix::VerbatimUNC(..)
                    | std::path::Prefix::DeviceNS(..)
            ) {
                return true;
            }
        }
    }

    // On non-Windows platforms, std::path::Path does not parse Windows UNC or
    // device-namespace prefixes into Component::Prefix; reject them explicitly
    // before touching the filesystem.
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        let bytes = raw.as_bytes();
        let is_verbatim_disk = bytes.len() >= 7
            && raw.starts_with(r"\\?\")
            && bytes[4].is_ascii_alphabetic()
            && bytes[5] == b':'
            && (bytes[6] == b'\\' || bytes[6] == b'/');
        if !is_verbatim_disk {
            return true;
        }
    }

    false
}

/// Extension or compound suffix rule for [`ReadPathPolicy`].
#[derive(Debug, Clone, Copy)]
pub enum AllowedExtensionRule<'a> {
    /// Case-insensitive single file extension without leading dot (e.g. `"json"`).
    Extensions(&'a [&'a str]),
    /// Case-insensitive filename suffix with leading dot (e.g. `".tar.bz2"`).
    Suffixes(&'a [&'a str]),
}

/// How [`validate_safe_read_path_with_policy`] handles symbolic links and
/// post-canonicalization verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymlinkMode {
    /// Reject any symbolic link or non-regular file via `symlink_metadata`.
    Reject,
    /// Follow symbolic links via `canonicalize`, rechecking size limits and
    /// protected system paths on the canonical target.
    Follow,
    /// Follow symbolic links via `canonicalize`, require the canonical target
    /// to be a regular file, and recheck size limits, protected system paths,
    /// hidden filenames, and extensions on the canonical target.
    FollowAndRecheck,
}

/// Policy configuration for validating a local read path.
#[derive(Debug, Clone, Copy)]
pub struct ReadPathPolicy<'a> {
    pub allowed_extensions: AllowedExtensionRule<'a>,
    pub max_file_size_bytes: Option<u64>,
    pub symlink_mode: SymlinkMode,
    pub reject_empty: bool,
    pub reject_unc_prefix: bool,
    pub reject_hidden_files: bool,
    pub check_protected_system_paths: bool,
    pub check_lexical_containment: bool,
    pub include_raw_bases: bool,
}

/// Typed failure returned by [`validate_safe_read_path_with_policy`] so callers
/// can map each rejection reason to their own IPC JSON or plain-string format.
#[derive(Debug)]
pub enum PathConfinementError {
    EmptyPath,
    DisallowedWindowsPrefix,
    NotAbsolute,
    PathTraversal,
    ProtectedSystemPath {
        path: PathBuf,
        canonical: bool,
    },
    InvalidFileName {
        path: PathBuf,
        canonical: bool,
    },
    HiddenFile {
        path: PathBuf,
        canonical: bool,
    },
    MissingExtension {
        path: PathBuf,
        canonical: bool,
    },
    DisallowedExtension {
        path: PathBuf,
        extension: String,
        canonical: bool,
    },
    NotFound {
        path: PathBuf,
    },
    SymlinkMetadataFailed {
        path: PathBuf,
        source: std::io::Error,
    },
    CanonicalizeFailed {
        path: PathBuf,
        source: std::io::Error,
    },
    TargetMetadataFailed {
        path: PathBuf,
        source: std::io::Error,
    },
    NotRegularFile {
        path: PathBuf,
        rejected_symlink: bool,
    },
    FileTooLarge {
        path: PathBuf,
        actual_bytes: u64,
        max_bytes: u64,
        canonical: bool,
    },
    NoAllowedBases {
        path: PathBuf,
    },
    OutsideAllowedBases {
        path: PathBuf,
    },
}

fn check_read_extension_rule(
    path: &Path,
    file_name: Option<&str>,
    rule: AllowedExtensionRule<'_>,
    canonical: bool,
) -> Result<(), PathConfinementError> {
    match rule {
        AllowedExtensionRule::Extensions(allowed) => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            match ext {
                None => Err(PathConfinementError::MissingExtension {
                    path: path.to_path_buf(),
                    canonical,
                }),
                Some(ext_str) if !allowed.contains(&ext_str.as_str()) => {
                    Err(PathConfinementError::DisallowedExtension {
                        path: path.to_path_buf(),
                        extension: ext_str,
                        canonical,
                    })
                }
                Some(_) => Ok(()),
            }
        }
        AllowedExtensionRule::Suffixes(allowed) => {
            let name = match file_name {
                Some(name) => name,
                None => path.file_name().and_then(|f| f.to_str()).ok_or_else(|| {
                    PathConfinementError::InvalidFileName {
                        path: path.to_path_buf(),
                        canonical,
                    }
                })?,
            };
            let lower_name = name.to_ascii_lowercase();
            if allowed.iter().any(|suffix| lower_name.ends_with(suffix)) {
                Ok(())
            } else {
                let extension = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                Err(PathConfinementError::DisallowedExtension {
                    path: path.to_path_buf(),
                    extension,
                    canonical,
                })
            }
        }
    }
}

fn is_within_canonical_bases(
    canonical_path: &Path,
    allowed_bases: &[PathBuf],
    policy: &ReadPathPolicy<'_>,
) -> Result<(), PathConfinementError> {
    if allowed_bases.is_empty() {
        return Err(PathConfinementError::NoAllowedBases {
            path: canonical_path.to_path_buf(),
        });
    }

    let mut canonical_bases = Vec::new();
    for base in allowed_bases {
        if policy.check_protected_system_paths && is_protected_system_path(base) {
            continue;
        }
        if let Ok(canon) = std::fs::canonicalize(base) {
            if !policy.check_protected_system_paths || !is_protected_system_path(&canon) {
                canonical_bases.push(canon);
            }
        }
        if policy.include_raw_bases {
            canonical_bases.push(base.clone());
        }
    }

    if !canonical_bases
        .iter()
        .any(|base| canonical_path.starts_with(base))
    {
        return Err(PathConfinementError::OutsideAllowedBases {
            path: canonical_path.to_path_buf(),
        });
    }

    Ok(())
}

/// Validates that a local read path conforms to the supplied [`ReadPathPolicy`]
/// and resolves inside at least one directory in `allowed_bases`.
pub fn validate_safe_read_path_with_policy(
    target_path: &Path,
    allowed_bases: &[PathBuf],
    policy: &ReadPathPolicy<'_>,
) -> Result<PathBuf, PathConfinementError> {
    if policy.reject_empty
        && (target_path.as_os_str().is_empty()
            || target_path.to_str().is_some_and(|s| s.trim().is_empty()))
    {
        return Err(PathConfinementError::EmptyPath);
    }

    if policy.reject_unc_prefix && has_disallowed_windows_prefix(target_path) {
        return Err(PathConfinementError::DisallowedWindowsPrefix);
    }

    if !target_path.is_absolute() {
        return Err(PathConfinementError::NotAbsolute);
    }

    if target_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
        || target_path
            .to_string_lossy()
            .split(['/', '\\'])
            .any(|segment| segment == "..")
    {
        return Err(PathConfinementError::PathTraversal);
    }

    if policy.check_protected_system_paths && is_protected_system_path(target_path) {
        return Err(PathConfinementError::ProtectedSystemPath {
            path: target_path.to_path_buf(),
            canonical: false,
        });
    }

    if policy.check_lexical_containment {
        if allowed_bases.is_empty() {
            return Err(PathConfinementError::NoAllowedBases {
                path: target_path.to_path_buf(),
            });
        }
        let lexical_allowed = allowed_bases.iter().any(|base| {
            target_path.starts_with(base)
                || std::fs::canonicalize(base)
                    .map(|canon_base| target_path.starts_with(canon_base))
                    .unwrap_or(false)
        });
        if !lexical_allowed {
            return Err(PathConfinementError::OutsideAllowedBases {
                path: target_path.to_path_buf(),
            });
        }
    }

    let file_name = if policy.reject_hidden_files {
        let name = target_path
            .file_name()
            .and_then(|f| f.to_str())
            .ok_or_else(|| PathConfinementError::InvalidFileName {
                path: target_path.to_path_buf(),
                canonical: false,
            })?;
        if name.starts_with('.') {
            return Err(PathConfinementError::HiddenFile {
                path: target_path.to_path_buf(),
                canonical: false,
            });
        }
        Some(name)
    } else {
        None
    };

    check_read_extension_rule(target_path, file_name, policy.allowed_extensions, false)?;

    match policy.symlink_mode {
        SymlinkMode::Reject => {
            let metadata = std::fs::symlink_metadata(target_path).map_err(|source| {
                PathConfinementError::SymlinkMetadataFailed {
                    path: target_path.to_path_buf(),
                    source,
                }
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(PathConfinementError::NotRegularFile {
                    path: target_path.to_path_buf(),
                    rejected_symlink: metadata.file_type().is_symlink(),
                });
            }

            let canonical_path = std::fs::canonicalize(target_path).map_err(|source| {
                PathConfinementError::CanonicalizeFailed {
                    path: target_path.to_path_buf(),
                    source,
                }
            })?;

            if policy.check_protected_system_paths
                && (is_protected_system_path(&canonical_path)
                    || canonical_path
                        .parent()
                        .is_some_and(is_protected_system_path))
            {
                return Err(PathConfinementError::ProtectedSystemPath {
                    path: canonical_path,
                    canonical: true,
                });
            }

            is_within_canonical_bases(&canonical_path, allowed_bases, policy)?;

            if let Some(max_bytes) = policy.max_file_size_bytes {
                if metadata.len() > max_bytes {
                    return Err(PathConfinementError::FileTooLarge {
                        path: canonical_path,
                        actual_bytes: metadata.len(),
                        max_bytes,
                        canonical: false,
                    });
                }
            }

            Ok(canonical_path)
        }
        SymlinkMode::Follow | SymlinkMode::FollowAndRecheck => {
            if !target_path.exists() {
                return Err(PathConfinementError::NotFound {
                    path: target_path.to_path_buf(),
                });
            }

            if let Some(max_bytes) = policy.max_file_size_bytes {
                let meta = std::fs::symlink_metadata(target_path).map_err(|source| {
                    PathConfinementError::SymlinkMetadataFailed {
                        path: target_path.to_path_buf(),
                        source,
                    }
                })?;
                if meta.len() > max_bytes {
                    return Err(PathConfinementError::FileTooLarge {
                        path: target_path.to_path_buf(),
                        actual_bytes: meta.len(),
                        max_bytes,
                        canonical: false,
                    });
                }
            }

            let canonical_path = std::fs::canonicalize(target_path).map_err(|source| {
                PathConfinementError::CanonicalizeFailed {
                    path: target_path.to_path_buf(),
                    source,
                }
            })?;

            let target_meta = std::fs::metadata(&canonical_path).map_err(|source| {
                PathConfinementError::TargetMetadataFailed {
                    path: canonical_path.clone(),
                    source,
                }
            })?;

            if policy.symlink_mode == SymlinkMode::FollowAndRecheck && !target_meta.is_file() {
                return Err(PathConfinementError::NotRegularFile {
                    path: canonical_path,
                    rejected_symlink: false,
                });
            }

            if let Some(max_bytes) = policy.max_file_size_bytes {
                if target_meta.len() > max_bytes {
                    return Err(PathConfinementError::FileTooLarge {
                        path: canonical_path,
                        actual_bytes: target_meta.len(),
                        max_bytes,
                        canonical: true,
                    });
                }
            }

            if policy.symlink_mode == SymlinkMode::FollowAndRecheck {
                let canonical_name = if policy.reject_hidden_files {
                    let name = canonical_path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .ok_or_else(|| PathConfinementError::InvalidFileName {
                            path: canonical_path.clone(),
                            canonical: true,
                        })?;
                    if name.starts_with('.') {
                        return Err(PathConfinementError::HiddenFile {
                            path: canonical_path,
                            canonical: true,
                        });
                    }
                    Some(name)
                } else {
                    None
                };

                check_read_extension_rule(
                    &canonical_path,
                    canonical_name,
                    policy.allowed_extensions,
                    true,
                )?;
            }

            if policy.check_protected_system_paths
                && (is_protected_system_path(&canonical_path)
                    || canonical_path
                        .parent()
                        .is_some_and(is_protected_system_path))
            {
                return Err(PathConfinementError::ProtectedSystemPath {
                    path: canonical_path,
                    canonical: true,
                });
            }

            is_within_canonical_bases(&canonical_path, allowed_bases, policy)?;

            Ok(canonical_path)
        }
    }
}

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

    fn base_read_policy<'a>(
        allowed_extensions: super::AllowedExtensionRule<'a>,
        symlink_mode: super::SymlinkMode,
    ) -> super::ReadPathPolicy<'a> {
        super::ReadPathPolicy {
            allowed_extensions,
            max_file_size_bytes: None,
            symlink_mode,
            reject_empty: true,
            reject_unc_prefix: true,
            reject_hidden_files: true,
            check_protected_system_paths: true,
            check_lexical_containment: false,
            include_raw_bases: false,
        }
    }

    #[test]
    fn collect_allowed_directories_returns_sorted_deduplicated_paths() {
        let minimal = super::collect_allowed_directories(super::AllowedDirectoryScope::default());
        let mut sorted_minimal = minimal.clone();
        sorted_minimal.sort();
        sorted_minimal.dedup();
        assert_eq!(minimal, sorted_minimal);

        let expanded = super::collect_allowed_directories(super::AllowedDirectoryScope {
            include_audio: true,
            include_home_music: true,
            include_desktop: true,
        });
        let mut sorted_expanded = expanded.clone();
        sorted_expanded.sort();
        sorted_expanded.dedup();
        assert_eq!(expanded, sorted_expanded);
        assert!(expanded.len() >= minimal.len());
    }

    #[test]
    fn read_policy_rejects_empty_unc_relative_traversal_and_protected_paths() {
        use super::{
            validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
            SymlinkMode,
        };

        let temp = tempfile::tempdir().expect("create tempdir");
        let bases = vec![temp.path().to_path_buf()];
        let policy = base_read_policy(
            AllowedExtensionRule::Extensions(&["txt"]),
            SymlinkMode::FollowAndRecheck,
        );

        assert!(matches!(
            validate_safe_read_path_with_policy(std::path::Path::new(""), &bases, &policy),
            Err(PathConfinementError::EmptyPath)
        ));
        assert!(matches!(
            validate_safe_read_path_with_policy(std::path::Path::new("   "), &bases, &policy),
            Err(PathConfinementError::EmptyPath)
        ));

        for unc in [
            r"\\server\share\notes.txt",
            r"\\?\UNC\server\share\notes.txt",
            r"\\.\PhysicalDrive0\notes.txt",
            "//server/share/notes.txt",
        ] {
            assert!(
                matches!(
                    validate_safe_read_path_with_policy(std::path::Path::new(unc), &bases, &policy),
                    Err(PathConfinementError::DisallowedWindowsPrefix)
                ),
                "expected DisallowedWindowsPrefix for {unc}"
            );
        }

        assert!(matches!(
            validate_safe_read_path_with_policy(std::path::Path::new("notes.txt"), &bases, &policy),
            Err(PathConfinementError::NotAbsolute)
        ));

        let traversal = temp.path().join("sub").join("..").join("notes.txt");
        assert!(matches!(
            validate_safe_read_path_with_policy(&traversal, &bases, &policy),
            Err(PathConfinementError::PathTraversal)
        ));

        #[cfg(unix)]
        {
            assert!(matches!(
                validate_safe_read_path_with_policy(
                    std::path::Path::new("/etc/passwd.txt"),
                    &bases,
                    &policy
                ),
                Err(PathConfinementError::ProtectedSystemPath {
                    canonical: false,
                    ..
                })
            ));
        }
    }

    #[test]
    fn read_policy_enforces_hidden_files_extensions_and_compound_suffixes() {
        use super::{
            validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
            SymlinkMode,
        };

        let temp = tempfile::tempdir().expect("create tempdir");
        let bases = vec![temp.path().to_path_buf()];

        let hidden = temp.path().join(".secret.txt");
        std::fs::write(&hidden, b"hidden").expect("write hidden");
        let ext_policy = base_read_policy(
            AllowedExtensionRule::Extensions(&["txt", "lrc"]),
            SymlinkMode::FollowAndRecheck,
        );
        assert!(matches!(
            validate_safe_read_path_with_policy(&hidden, &bases, &ext_policy),
            Err(PathConfinementError::HiddenFile {
                canonical: false,
                ..
            })
        ));

        let no_ext = temp.path().join("README");
        std::fs::write(&no_ext, b"hi").expect("write no_ext");
        assert!(matches!(
            validate_safe_read_path_with_policy(&no_ext, &bases, &ext_policy),
            Err(PathConfinementError::MissingExtension {
                canonical: false,
                ..
            })
        ));

        let wrong_ext = temp.path().join("script.sh");
        std::fs::write(&wrong_ext, b"#!/bin/sh").expect("write wrong_ext");
        assert!(matches!(
            validate_safe_read_path_with_policy(&wrong_ext, &bases, &ext_policy),
            Err(PathConfinementError::DisallowedExtension {
                ref extension,
                canonical: false,
                ..
            }) if extension == "sh"
        ));

        let valid_upper = temp.path().join("SONG.LRC");
        std::fs::write(&valid_upper, b"[00:01.00] hi").expect("write valid_upper");
        let resolved = validate_safe_read_path_with_policy(&valid_upper, &bases, &ext_policy)
            .expect("uppercase allowed extension should pass");
        assert_eq!(resolved, std::fs::canonicalize(&valid_upper).unwrap());

        let suffix_policy = base_read_policy(
            AllowedExtensionRule::Suffixes(&[".tar.bz2", ".tbz2"]),
            SymlinkMode::Reject,
        );
        let valid_archive = temp.path().join("mbdump.TAR.BZ2");
        std::fs::write(&valid_archive, b"archive").expect("write valid_archive");
        assert!(
            validate_safe_read_path_with_policy(&valid_archive, &bases, &suffix_policy).is_ok()
        );

        let bad_archive = temp.path().join("mbdump.tar.gz");
        std::fs::write(&bad_archive, b"archive").expect("write bad_archive");
        assert!(matches!(
            validate_safe_read_path_with_policy(&bad_archive, &bases, &suffix_policy),
            Err(PathConfinementError::DisallowedExtension { .. })
        ));
    }

    #[test]
    fn read_policy_enforces_size_limits_and_base_containment() {
        use super::{
            validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
            SymlinkMode,
        };

        let allowed = tempfile::tempdir().expect("create allowed");
        let outside = tempfile::tempdir().expect("create outside");
        let bases = vec![allowed.path().to_path_buf()];

        let big = allowed.path().join("big.json");
        std::fs::write(&big, vec![b'a'; 128]).expect("write big");

        let mut follow_policy = base_read_policy(
            AllowedExtensionRule::Extensions(&["json"]),
            SymlinkMode::FollowAndRecheck,
        );
        follow_policy.max_file_size_bytes = Some(64);
        assert!(matches!(
            validate_safe_read_path_with_policy(&big, &bases, &follow_policy),
            Err(PathConfinementError::FileTooLarge {
                actual_bytes: 128,
                max_bytes: 64,
                ..
            })
        ));

        let mut reject_policy = base_read_policy(
            AllowedExtensionRule::Extensions(&["json"]),
            SymlinkMode::Reject,
        );
        reject_policy.max_file_size_bytes = Some(64);
        assert!(matches!(
            validate_safe_read_path_with_policy(&big, &bases, &reject_policy),
            Err(PathConfinementError::FileTooLarge {
                actual_bytes: 128,
                max_bytes: 64,
                ..
            })
        ));

        let small_outside = outside.path().join("small.json");
        std::fs::write(&small_outside, b"{}").expect("write small_outside");
        assert!(matches!(
            validate_safe_read_path_with_policy(&small_outside, &bases, &follow_policy),
            Err(PathConfinementError::OutsideAllowedBases { .. })
        ));

        let small_inside = allowed.path().join("small.json");
        std::fs::write(&small_inside, b"{}").expect("write small_inside");
        assert!(matches!(
            validate_safe_read_path_with_policy(&small_inside, &[], &follow_policy),
            Err(PathConfinementError::NoAllowedBases { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn read_policy_handles_symlinks_per_mode() {
        use super::{
            validate_safe_read_path_with_policy, AllowedExtensionRule, PathConfinementError,
            SymlinkMode,
        };
        use std::os::unix::fs::symlink;

        let allowed = tempfile::tempdir().expect("create allowed");
        let outside = tempfile::tempdir().expect("create outside");
        let bases = vec![allowed.path().to_path_buf()];

        let target_inside = allowed.path().join("real.txt");
        std::fs::write(&target_inside, b"hello").expect("write real.txt");
        let link_inside = allowed.path().join("alias.txt");
        symlink(&target_inside, &link_inside).expect("create inside symlink");

        // Reject mode rejects symlinks even inside allowed base.
        let reject_policy = base_read_policy(
            AllowedExtensionRule::Extensions(&["txt"]),
            SymlinkMode::Reject,
        );
        assert!(matches!(
            validate_safe_read_path_with_policy(&link_inside, &bases, &reject_policy),
            Err(PathConfinementError::NotRegularFile {
                rejected_symlink: true,
                ..
            })
        ));

        // FollowAndRecheck allows valid in-base symlinks to matching regular files.
        let follow_recheck = base_read_policy(
            AllowedExtensionRule::Extensions(&["txt"]),
            SymlinkMode::FollowAndRecheck,
        );
        let resolved = validate_safe_read_path_with_policy(&link_inside, &bases, &follow_recheck)
            .expect("in-base symlink to valid file should pass FollowAndRecheck");
        assert_eq!(resolved, std::fs::canonicalize(&target_inside).unwrap());

        // FollowAndRecheck rejects symlinks redirecting to hidden files or disallowed extensions.
        let hidden_target = allowed.path().join(".hidden.txt");
        std::fs::write(&hidden_target, b"secret").expect("write hidden_target");
        let hidden_link = allowed.path().join("visible.txt");
        symlink(&hidden_target, &hidden_link).expect("create hidden symlink");
        assert!(matches!(
            validate_safe_read_path_with_policy(&hidden_link, &bases, &follow_recheck),
            Err(PathConfinementError::HiddenFile {
                canonical: true,
                ..
            })
        ));

        let bad_ext_target = allowed.path().join("payload.sh");
        std::fs::write(&bad_ext_target, b"#!/bin/sh").expect("write payload.sh");
        let ext_swap_link = allowed.path().join("innocent.txt");
        symlink(&bad_ext_target, &ext_swap_link).expect("create ext_swap symlink");
        assert!(matches!(
            validate_safe_read_path_with_policy(&ext_swap_link, &bases, &follow_recheck),
            Err(PathConfinementError::DisallowedExtension {
                canonical: true,
                ..
            })
        ));

        // Both Follow and FollowAndRecheck reject symlinks escaping allowed bases.
        let outside_file = outside.path().join("escape.txt");
        std::fs::write(&outside_file, b"outside").expect("write outside_file");
        let escape_link = allowed.path().join("escape.txt");
        symlink(&outside_file, &escape_link).expect("create escape symlink");
        assert!(matches!(
            validate_safe_read_path_with_policy(&escape_link, &bases, &follow_recheck),
            Err(PathConfinementError::OutsideAllowedBases { .. })
        ));

        let follow_only = base_read_policy(
            AllowedExtensionRule::Extensions(&["txt"]),
            SymlinkMode::Follow,
        );
        assert!(matches!(
            validate_safe_read_path_with_policy(&escape_link, &bases, &follow_only),
            Err(PathConfinementError::OutsideAllowedBases { .. })
        ));
    }
}
