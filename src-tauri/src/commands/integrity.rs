use super::resolve_effective_download_paths;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;
// Integrity Commands - submodule of crate::commands
// Audits library physical files, SQLite consistency, orphan/corrupt files, and abandoned staging

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityAuditReport {
    pub total_tracks_scanned: i64,
    pub verified_files: i64,
    pub missing_files: Vec<String>,
    pub orphan_files: Vec<String>,
    pub corrupt_or_zero_byte_files: Vec<String>,
    pub abandoned_staging_files: Vec<String>,
    pub database_inconsistencies: Vec<String>,
    pub is_healthy: bool,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityRepairResult {
    pub purged_staging_files: i64,
    pub cleaned_database_entries: i64,
    pub message: String,
}

const AUDIO_HEADER_LEN: usize = 12;

struct FilesystemAuditScan {
    verified_files: i64,
    missing_files: Vec<String>,
    orphan_files: Vec<String>,
    corrupt_or_zero_byte_files: Vec<String>,
    abandoned_staging_files: Vec<String>,
    is_healthy: bool,
}

fn read_header_bytes<R: std::io::Read>(
    reader: &mut R,
) -> std::io::Result<([u8; AUDIO_HEADER_LEN], usize)> {
    let mut buf = [0u8; AUDIO_HEADER_LEN];
    let mut filled = 0usize;

    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }

    Ok((buf, filled))
}

fn read_audio_header(path: &std::path::Path) -> std::io::Result<([u8; AUDIO_HEADER_LEN], usize)> {
    let mut file = std::fs::File::open(path)?;
    read_header_bytes(&mut file)
}

/// Run a comprehensive integrity audit across physical files, metadata, and SQLite database
pub async fn perform_run_integrity_audit(
    db: &crate::DbPool,
    download_dir: Option<String>,
) -> Result<IntegrityAuditReport, String> {
    let mut report = IntegrityAuditReport {
        total_tracks_scanned: 0,
        verified_files: 0,
        missing_files: Vec::new(),
        orphan_files: Vec::new(),
        corrupt_or_zero_byte_files: Vec::new(),
        abandoned_staging_files: Vec::new(),
        database_inconsistencies: Vec::new(),
        is_healthy: true,
        timestamp: chrono::Utc::now().to_rfc3339(),
    };

    // 1. Audit downloaded files in SQLite against physical disk
    let downloads: Vec<(i64, Option<i64>, String, Option<String>)> =
        sqlx::query_as("SELECT id, track_id, file_path, file_format FROM downloads")
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to query downloads: {}", e))?;

    report.total_tracks_scanned = downloads.len() as i64;

    // Offload synchronous filesystem checks and directory traversal onto Tokio's blocking pool
    let fs_scan = tokio::task::spawn_blocking(move || {
        let mut scan = FilesystemAuditScan {
            verified_files: 0,
            missing_files: Vec::new(),
            orphan_files: Vec::new(),
            corrupt_or_zero_byte_files: Vec::new(),
            abandoned_staging_files: Vec::new(),
            is_healthy: true,
        };
        let mut known_file_paths: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(downloads.len());

        for (_id, _track_id, file_path, _format) in downloads {
            let p = std::path::Path::new(&file_path);
            known_file_paths.insert(file_path.clone());

            if !p.exists() {
                scan.missing_files.push(format!(
                    "File registered in DB does not exist on disk: {}",
                    file_path
                ));
                scan.is_healthy = false;
                continue;
            }

            // Check file size & magic header (bounded 12-byte stack read)
            match std::fs::metadata(p) {
                Ok(meta) => {
                    if meta.len() == 0 {
                        scan.corrupt_or_zero_byte_files
                            .push(format!("Zero-byte file detected: {}", file_path));
                        scan.is_healthy = false;
                    } else if meta.len() >= 4 {
                        // Check magic bytes
                        if let Ok((header, len)) = read_audio_header(p) {
                            let bytes = &header[..len];
                            let is_flac = bytes.starts_with(b"fLaC");
                            let is_m4a = bytes.len() >= 8
                                && (&bytes[4..8] == b"ftyp" || &bytes[0..4] == b"ftyp");
                            let is_mp3 = bytes.starts_with(b"ID3")
                                || (bytes.len() >= 2
                                    && bytes[0] == 0xFF
                                    && (bytes[1] & 0xE0) == 0xE0);

                            if !is_flac && !is_m4a && !is_mp3 {
                                scan.corrupt_or_zero_byte_files.push(format!(
                                    "Invalid audio container magic header: {}",
                                    file_path
                                ));
                                scan.is_healthy = false;
                            } else {
                                scan.verified_files += 1;
                            }
                        } else {
                            scan.corrupt_or_zero_byte_files
                                .push(format!("Unreadable file: {}", file_path));
                            scan.is_healthy = false;
                        }
                    }
                }
                Err(e) => {
                    scan.missing_files
                        .push(format!("Could not read metadata for {}: {}", file_path, e));
                    scan.is_healthy = false;
                }
            }
        }

        // 2. Check for abandoned staging (.part, .partial) and orphan audio files in staging / output directory
        let search_dir = download_dir
            .or_else(|| dirs::audio_dir().map(|p| p.to_string_lossy().to_string()))
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| ".".to_string());

        let search_path = std::path::Path::new(&search_dir);
        if search_path.exists() {
            for entry in walkdir::WalkDir::new(search_path)
                .max_depth(10)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                let path = entry.path();
                if path.is_file() {
                    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                    if ext.eq_ignore_ascii_case("part") || ext.eq_ignore_ascii_case("partial") {
                        scan.abandoned_staging_files
                            .push(path.to_string_lossy().to_string());
                        scan.is_healthy = false;
                    } else if ext.eq_ignore_ascii_case("flac")
                        || ext.eq_ignore_ascii_case("m4a")
                        || ext.eq_ignore_ascii_case("mp3")
                        || ext.eq_ignore_ascii_case("wav")
                        || ext.eq_ignore_ascii_case("alac")
                        || ext.eq_ignore_ascii_case("aac")
                    {
                        let path_str = path.to_string_lossy().to_string();
                        let in_staging = path.components().any(|c| c.as_os_str() == ".staging");
                        if !in_staging && !known_file_paths.contains(&path_str) {
                            scan.orphan_files.push(path_str);
                            scan.is_healthy = false;
                        }
                    }
                }
            }
        }

        scan
    })
    .await
    .map_err(|e| format!("Integrity audit filesystem scan task failed: {}", e))?;

    report.verified_files = fs_scan.verified_files;
    report.missing_files = fs_scan.missing_files;
    report.orphan_files = fs_scan.orphan_files;
    report.corrupt_or_zero_byte_files = fs_scan.corrupt_or_zero_byte_files;
    report.abandoned_staging_files = fs_scan.abandoned_staging_files;
    if !fs_scan.is_healthy {
        report.is_healthy = false;
    }

    // 3. Database referential consistency checks
    // 3a. Stuck downloading tasks in queue
    let stuck_queue: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id, track_id FROM download_queue WHERE status = 'downloading'")
            .fetch_all(db)
            .await
            .unwrap_or_default();

    for (qid, tid) in stuck_queue {
        report.database_inconsistencies.push(format!(
            "Queue item #{} (track #{}) stuck in 'downloading' status",
            qid, tid
        ));
    }

    // 3b. Tracks referencing non-existent albums
    let orphan_tracks: Vec<(i64, String)> = sqlx::query_as(
        "SELECT t.id, t.title FROM tracks t LEFT JOIN albums a ON a.id = t.album_id WHERE t.album_id IS NOT NULL AND a.id IS NULL"
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();

    for (tid, title) in orphan_tracks {
        report.database_inconsistencies.push(format!(
            "Track #{} ('{}') references non-existent album",
            tid, title
        ));
        report.is_healthy = false;
    }

    Ok(report)
}

/// Run a comprehensive integrity audit across physical files, metadata, and SQLite database
#[tauri::command]
pub async fn run_integrity_audit(
    state: State<'_, AppState>,
    download_dir: Option<String>,
) -> Result<IntegrityAuditReport, String> {
    perform_run_integrity_audit(&state.db, download_dir).await
}

/// Repair detected integrity issues (reset stuck queue items, purge abandoned staging files)
pub async fn perform_repair_integrity_issues(
    db: &crate::DbPool,
    staging_files_to_purge: Option<Vec<String>>,
) -> Result<IntegrityRepairResult, String> {
    let mut purged = 0i64;
    let mut cleaned_db = 0i64;

    // Reset stuck queue items to queued (unica transicion de recuperacion, ADR-0022)
    cleaned_db += crate::download::recover_interrupted_jobs(db).await as i64;

    // Clean staging files if requested, strictly confined to the legitimate staging directory
    if let Some(files) = staging_files_to_purge {
        if !files.is_empty() {
            let eff = resolve_effective_download_paths(db)
                .await
                .map_err(|e| format!("Failed to resolve staging path: {}", e))?;
            let staging_dir = std::path::PathBuf::from(&eff.staging_root);
            if !staging_dir.exists() {
                std::fs::create_dir_all(&staging_dir).map_err(|e| {
                    format!(
                        "Failed to create staging directory '{}': {}",
                        staging_dir.display(),
                        e
                    )
                })?;
            }
            let canonical_staging = std::fs::canonicalize(&staging_dir).map_err(|e| {
                format!(
                    "Failed to canonicalize staging directory '{}': {}",
                    staging_dir.display(),
                    e
                )
            })?;

            for file in files {
                let trimmed = file.trim();
                if trimmed.is_empty() {
                    tracing::warn!(
                        "Path traversal attempt detected: empty path in staging purge list"
                    );
                    return Err(
                        "Path traversal attempt detected: empty path in staging purge list"
                            .to_string(),
                    );
                }

                let p = std::path::Path::new(trimmed);
                if p.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    tracing::warn!(
                        "Path traversal attempt detected: path '{}' contains parent directory traversal ('..')",
                        file
                    );
                    return Err(format!(
                        "Path traversal attempt detected: path '{}' contains parent directory traversal ('..')",
                        file
                    ));
                }

                if !p.exists() {
                    continue;
                }

                let canonical_file = std::fs::canonicalize(p)
                    .map_err(|e| format!("Failed to canonicalize path '{}': {}", file, e))?;

                if canonical_file == canonical_staging
                    || !canonical_file.starts_with(&canonical_staging)
                    || !canonical_file.is_file()
                {
                    tracing::warn!(
                        "Path traversal attempt detected: file '{}' resolved to '{}' which is outside staging directory '{}'",
                        file,
                        canonical_file.display(),
                        canonical_staging.display()
                    );
                    return Err(format!(
                        "Path traversal attempt detected: file '{}' is outside staging directory '{}'",
                        file,
                        canonical_staging.display()
                    ));
                }

                std::fs::remove_file(&canonical_file).map_err(|e| {
                    format!(
                        "Failed to remove staging file '{}': {}",
                        canonical_file.display(),
                        e
                    )
                })?;
                purged += 1;
            }
        }
    }

    Ok(IntegrityRepairResult {
        purged_staging_files: purged,
        cleaned_database_entries: cleaned_db,
        message: format!(
            "Repaired {} database items and purged {} staging files",
            cleaned_db, purged
        ),
    })
}

/// Repair detected integrity issues (reset stuck queue items, purge abandoned staging files)
#[tauri::command]
pub async fn repair_integrity_issues(
    state: State<'_, AppState>,
    staging_files_to_purge: Option<Vec<String>>,
) -> Result<IntegrityRepairResult, String> {
    perform_repair_integrity_issues(&state.db, staging_files_to_purge).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageReconciliationResult {
    pub scanned_audio_files: i64,
    pub relinked_downloads: i64,
    pub purged_staging_files: i64,
    pub ambiguous_files: Vec<String>,
    pub message: String,
}

/// Automatically reconcile orphan audio files on disk into `downloads` and purge `.staging/*.part` residuals.
pub async fn perform_reconcile_downloads_from_storage(
    db: &crate::DbPool,
    music_dir_override: Option<String>,
) -> Result<StorageReconciliationResult, String> {
    let opts = super::ReconciliationOptions {
        dry_run: false,
        scope: super::ReconciliationScope::All,
        missing_file_policy: super::MissingFilePolicy::ReportOnly,
        orphan_policy: super::OrphanPolicy::RelinkIfExactIdentity,
        staging_policy: super::StagingPolicy::PurgeSafeResiduals,
        confirm_delete: Some(false),
        base_folder_override: music_dir_override,
    };

    let report = super::library::perform_reconcile_library_physical_state(db, Some(opts)).await?;

    Ok(StorageReconciliationResult {
        scanned_audio_files: report.before_stats.physical_audio_files as i64,
        relinked_downloads: report.relinked_orphans as i64,
        purged_staging_files: report.cleaned_staging_residuals as i64,
        ambiguous_files: report.ambiguous_orphans,
        message: format!(
            "Scanned {} audio files, successfully relinked {} downloads, purged {} staging residuals",
            report.before_stats.physical_audio_files,
            report.relinked_orphans,
            report.cleaned_staging_residuals
        ),
    })
}

/// Automatically reconcile orphan audio files on disk into `downloads` and purge `.staging/*.part` residuals.
#[tauri::command]
pub async fn reconcile_downloads_from_storage(
    state: State<'_, AppState>,
    music_dir_override: Option<String>,
) -> Result<StorageReconciliationResult, String> {
    // Storage reconciliation performs filesystem walking, hashing, and media metadata inspection.
    // Run the complete operation on Tokio's blocking pool so those calls cannot starve IPC workers.
    let db = state.db.clone();
    let runtime = tokio::runtime::Handle::current();
    let result = tokio::task::spawn_blocking(move || {
        runtime.block_on(perform_reconcile_downloads_from_storage(
            &db,
            music_dir_override,
        ))
    })
    .await;
    state.storage_stats_cache.invalidate_all();
    result.map_err(|e| format!("Storage reconciliation worker failed: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::{read_header_bytes, AUDIO_HEADER_LEN};
    use std::io::{self, Read};

    struct ChunkedInterruptedReader<'a> {
        data: &'a [u8],
        pos: usize,
        chunk_size: usize,
        interrupt_every: usize,
        calls: usize,
    }

    impl Read for ChunkedInterruptedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.calls += 1;
            if self.interrupt_every > 0 && self.calls.is_multiple_of(self.interrupt_every) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "EINTR"));
            }
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let remaining = self.data.len() - self.pos;
            let to_copy = remaining.min(self.chunk_size).min(buf.len());
            buf[..to_copy].copy_from_slice(&self.data[self.pos..self.pos + to_copy]);
            self.pos += to_copy;
            Ok(to_copy)
        }
    }

    #[test]
    fn read_header_bytes_handles_short_reads_and_interrupted() {
        let payload = b"\x00\x00\x00\x20ftypM4A EXTRA_IGNORED_BYTES";
        let mut reader = ChunkedInterruptedReader {
            data: payload,
            pos: 0,
            chunk_size: 2,
            interrupt_every: 2,
            calls: 0,
        };

        let (buf, len) = read_header_bytes(&mut reader).expect("must succeed across EINTR");
        assert_eq!(len, AUDIO_HEADER_LEN);
        assert_eq!(&buf[..len], &payload[..AUDIO_HEADER_LEN]);
        assert_eq!(reader.pos, AUDIO_HEADER_LEN);
    }

    #[test]
    fn read_header_bytes_stops_at_eof_for_short_files() {
        let payload = b"fLaC";
        let mut reader = ChunkedInterruptedReader {
            data: payload,
            pos: 0,
            chunk_size: 1,
            interrupt_every: 3,
            calls: 0,
        };

        let (buf, len) = read_header_bytes(&mut reader).expect("must succeed on short file");
        assert_eq!(len, 4);
        assert_eq!(&buf[..len], b"fLaC");
    }

    #[test]
    fn read_header_bytes_propagates_non_interrupted_errors() {
        struct FailingReader;
        impl Read for FailingReader {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
            }
        }

        let err = read_header_bytes(&mut FailingReader).expect_err("must return error");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
}
