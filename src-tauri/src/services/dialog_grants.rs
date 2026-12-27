//! Backend-issued short-lived path grants for native OS file/folder dialogs.
//!
//! Only Rust handlers that invoke the native Tauri dialog plugin may mint grants
//! into [`DialogGrantState`]. IPC write/read commands (`write_text_file`,
//! `export_playlist_m3u`, `import_lyrics_file`) require either a path inside
//! the default allowed directories or a matching, unexpired grant issued by a
//! backend native dialog for the exact operation (`Read` vs `Write`).

use crate::commands::tools::is_protected_system_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Default lifetime of a dialog-issued path grant (5 minutes).
pub const DEFAULT_DIALOG_GRANT_TTL: Duration = Duration::from_secs(300);

/// Operation a dialog grant authorizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogGrantOp {
    Read,
    Write,
}

/// Whether the grant authorizes a single exact file (single-use) or a directory
/// picked for batch export (reusable within its short TTL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogGrantScope {
    ExactFile,
    Directory,
}

/// Filter entry forwarded from the frontend to the native OS dialog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Options accepted by the backend native dialog picker commands.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogPathOptions {
    pub title: Option<String>,
    pub default_path: Option<String>,
    pub filters: Option<Vec<DialogFilter>>,
}

/// Result returned to the frontend when the user picks a file or folder in a
/// backend-mediated native OS dialog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DialogPathSelection {
    pub path: String,
    pub grant_token: String,
}

#[derive(Debug, Clone)]
struct DialogPathGrant {
    op: DialogGrantOp,
    scope: DialogGrantScope,
    /// Canonical base directory (parent dir for `ExactFile`, chosen dir for `Directory`).
    canonical_base: PathBuf,
    /// For `ExactFile`, the exact file name approved by the native dialog.
    exact_file_name: Option<String>,
    /// For `ExactFile` `Read`, the canonicalized target file path when known.
    canonical_file: Option<PathBuf>,
    expires_at: Instant,
}

/// Thread-safe backend store of native dialog path grants.
pub struct DialogGrantState {
    grants: Mutex<HashMap<String, DialogPathGrant>>,
    ttl: Duration,
}

impl Default for DialogGrantState {
    fn default() -> Self {
        Self::new(DEFAULT_DIALOG_GRANT_TTL)
    }
}

impl DialogGrantState {
    pub fn new(ttl: Duration) -> Self {
        Self {
            grants: Mutex::new(HashMap::new()),
            ttl,
        }
    }

    /// Mints a single-use grant for an exact file chosen in a native OS dialog.
    ///
    /// Rejects relative paths, `..` components, symlinked parents resolving to
    /// protected system folders, and protected system targets.
    pub fn issue_file_grant(
        &self,
        path: &Path,
        op: DialogGrantOp,
    ) -> Result<DialogPathSelection, String> {
        if !path.is_absolute() {
            return Err("Access denied: the path must be absolute".to_string());
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("Access denied: the path contains '..'".to_string());
        }
        if is_protected_system_path(path) {
            return Err("Access denied: that is a protected system folder".to_string());
        }

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Access denied: invalid file name".to_string())?
            .to_string();

        let parent = path
            .parent()
            .ok_or_else(|| "Access denied: the path has no valid parent folder".to_string())?;

        let canonical_base = std::fs::canonicalize(parent)
            .map_err(|e| format!("Could not resolve the folder {}: {}", parent.display(), e))?;

        if is_protected_system_path(&canonical_base) {
            return Err("Access denied: that is a protected system folder".to_string());
        }

        let canonical_target_preview = canonical_base.join(&file_name);
        if is_protected_system_path(&canonical_target_preview) {
            return Err("Access denied: that is a protected system folder".to_string());
        }

        let (canonical_base, canonical_file, returned_path) = match op {
            DialogGrantOp::Read => {
                let canon = std::fs::canonicalize(path)
                    .map_err(|e| format!("Could not resolve the file {}: {}", path.display(), e))?;
                if is_protected_system_path(&canon) {
                    return Err("Access denied: that is a protected system folder".to_string());
                }
                let canon_parent = canon.parent().ok_or_else(|| {
                    "Access denied: the path has no valid parent folder".to_string()
                })?;
                if is_protected_system_path(canon_parent) {
                    return Err("Access denied: that is a protected system folder".to_string());
                }
                let s = display_dialog_path(&canon);
                (canon_parent.to_path_buf(), Some(canon), s)
            }
            DialogGrantOp::Write => {
                if canonical_target_preview.exists() {
                    if let Ok(canon) = std::fs::canonicalize(&canonical_target_preview) {
                        if is_protected_system_path(&canon) {
                            return Err(
                                "Access denied: that is a protected system folder".to_string()
                            );
                        }
                    }
                }
                (
                    canonical_base,
                    None,
                    display_dialog_path(&canonical_target_preview),
                )
            }
        };

        let token = uuid::Uuid::new_v4().to_string();
        let grant = DialogPathGrant {
            op,
            scope: DialogGrantScope::ExactFile,
            canonical_base,
            exact_file_name: Some(file_name),
            canonical_file,
            expires_at: Instant::now() + self.ttl,
        };

        let mut map = self
            .grants
            .lock()
            .map_err(|_| "Dialog grant store lock poisoned".to_string())?;
        prune_expired(&mut map);
        map.insert(token.clone(), grant);

        Ok(DialogPathSelection {
            path: returned_path,
            grant_token: token,
        })
    }

    /// Mints a short-lived directory grant for a folder chosen in a native OS
    /// folder picker (used for multi-file batch lyrics export).
    pub fn issue_directory_grant(
        &self,
        dir: &Path,
        op: DialogGrantOp,
    ) -> Result<DialogPathSelection, String> {
        if !dir.is_absolute() {
            return Err("Access denied: the path must be absolute".to_string());
        }
        if dir.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("Access denied: the path contains '..'".to_string());
        }
        if is_protected_system_path(dir) {
            return Err("Access denied: that is a protected system folder".to_string());
        }

        let canonical_dir = std::fs::canonicalize(dir)
            .map_err(|e| format!("Could not resolve the folder {}: {}", dir.display(), e))?;
        if !canonical_dir.is_dir() {
            return Err("Access denied: selected path is not a directory".to_string());
        }
        if is_protected_system_path(&canonical_dir) {
            return Err("Access denied: that is a protected system folder".to_string());
        }

        let token = uuid::Uuid::new_v4().to_string();
        let returned_path = display_dialog_path(&canonical_dir);
        let grant = DialogPathGrant {
            op,
            scope: DialogGrantScope::Directory,
            canonical_base: canonical_dir,
            exact_file_name: None,
            canonical_file: None,
            expires_at: Instant::now() + self.ttl,
        };

        let mut map = self
            .grants
            .lock()
            .map_err(|_| "Dialog grant store lock poisoned".to_string())?;
        prune_expired(&mut map);
        map.insert(token.clone(), grant);

        Ok(DialogPathSelection {
            path: returned_path,
            grant_token: token,
        })
    }

    /// Resolves allowed base directories for a file operation.
    ///
    /// - When `grant_token` is `Some` (and non-empty), validates the token
    ///   against `expected_op` and `target_path` (consuming single-use
    ///   `ExactFile` grants) and returns the granted canonical base directory.
    /// - When `grant_token` is `None` (or empty), falls back strictly to
    ///   `default_bases()`.
    pub fn resolve_allowed_bases<F>(
        &self,
        target_path: &Path,
        grant_token: Option<&str>,
        expected_op: DialogGrantOp,
        default_bases: F,
    ) -> Result<Vec<PathBuf>, String>
    where
        F: FnOnce() -> Vec<PathBuf>,
    {
        let trimmed_token = grant_token.map(str::trim).filter(|t| !t.is_empty());
        match trimmed_token {
            Some(token) => self.validate_and_consume_grant(token, expected_op, target_path),
            None => Ok(default_bases()),
        }
    }

    fn validate_and_consume_grant(
        &self,
        token: &str,
        expected_op: DialogGrantOp,
        target_path: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let now = Instant::now();
        let mut map = self
            .grants
            .lock()
            .map_err(|_| "Dialog grant store lock poisoned".to_string())?;
        prune_expired(&mut map);

        let grant = map
            .get(token)
            .ok_or_else(|| "Access denied: invalid or expired dialog path grant".to_string())?;

        if grant.expires_at <= now {
            map.remove(token);
            return Err("Access denied: dialog path grant has expired".to_string());
        }

        if grant.op != expected_op {
            return Err(
                "Access denied: dialog path grant is not authorized for this operation".to_string(),
            );
        }

        match grant.scope {
            DialogGrantScope::ExactFile => {
                if !matches_exact_file_grant(grant, target_path) {
                    return Err(
                        "Access denied: target path does not match the granted dialog path"
                            .to_string(),
                    );
                }
                let base = PathBuf::from(display_dialog_path(&grant.canonical_base));
                // Single-use: consume the grant on match.
                map.remove(token);
                Ok(vec![base])
            }
            DialogGrantScope::Directory => {
                if !directory_grant_contains(&grant.canonical_base, target_path) {
                    return Err(
                        "Access denied: target path is outside the granted dialog folder"
                            .to_string(),
                    );
                }
                Ok(vec![PathBuf::from(display_dialog_path(
                    &grant.canonical_base,
                ))])
            }
        }
    }
}

fn prune_expired(map: &mut HashMap<String, DialogPathGrant>) {
    let now = Instant::now();
    map.retain(|_, grant| grant.expires_at > now);
}

fn matches_exact_file_grant(grant: &DialogPathGrant, target_path: &Path) -> bool {
    if !target_path.is_absolute()
        || target_path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }

    if let Some(ref expected_canon_file) = grant.canonical_file {
        if let Ok(actual_canon) = std::fs::canonicalize(target_path) {
            return &actual_canon == expected_canon_file;
        }
        return false;
    }

    let Some(expected_name) = grant.exact_file_name.as_deref() else {
        return false;
    };
    let Some(actual_name) = target_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if actual_name != expected_name {
        return false;
    }

    let Some(parent) = target_path.parent() else {
        return false;
    };
    match std::fs::canonicalize(parent) {
        Ok(canon_parent) => canon_parent == grant.canonical_base,
        Err(_) => false,
    }
}

/// Strips Windows verbatim prefixes (`\\?\C:\...` -> `C:\...`,
/// `\\?\UNC\server\share` -> `\\server\share`) so returned dialog paths match
/// standard OS paths and avoid Win32 `/` separator issues inside verbatim paths.
fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

fn display_dialog_path(path: &Path) -> String {
    strip_windows_verbatim_prefix(&path.to_string_lossy())
}

fn directory_grant_contains(canonical_base: &Path, target_path: &Path) -> bool {
    if !target_path.is_absolute()
        || target_path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }

    if target_path.starts_with(canonical_base) {
        return true;
    }

    // On Windows, `std::fs::canonicalize` returns a verbatim path (`\\?\C:\...`),
    // while callers may pass a standard drive path (`C:\...`) or mixed slashes.
    // Downstream `validate_safe_write_path_with_bases` enforces full canonical
    // containment against `canonical_base`.
    #[cfg(windows)]
    {
        let norm = |p: &Path| {
            PathBuf::from(strip_windows_verbatim_prefix(&p.to_string_lossy()).replace('/', r"\"))
        };
        return norm(target_path).starts_with(norm(canonical_base));
    }

    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_prefix_handles_disk_unc_and_posix() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Users\me\lyrics"),
            r"C:\Users\me\lyrics"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\lyrics"),
            r"\\server\share\lyrics"
        );
        assert_eq!(
            strip_windows_verbatim_prefix("/home/me/lyrics"),
            "/home/me/lyrics"
        );
    }

    #[test]
    fn directory_grant_contains_rejects_parent_dir_and_outside_paths() {
        let base_dir = std::env::temp_dir().join("syncify_grant_dir");
        let base = base_dir.as_path();
        assert!(directory_grant_contains(base, &base.join("track.lrc")));
        assert!(!directory_grant_contains(base, &base.join("../escape.lrc")));
        assert!(!directory_grant_contains(
            base,
            &base_dir
                .with_file_name("syncify_grant_dir_other")
                .join("track.lrc")
        ));
        assert!(!directory_grant_contains(base, Path::new("track.lrc")));
    }
}
