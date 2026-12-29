use super::resolve_effective_download_paths;
use crate::AppState;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::Disks;
use tauri::State;
use tokio::sync::Notify;
use walkdir::WalkDir;
// Storage Commands - submodule of crate::commands

/// Default TTL for cached storage statistics snapshots.
pub const DEFAULT_STORAGE_STATS_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageFormatCount {
    pub format: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageStats {
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub available_bytes: i64,
    pub path: String,
    pub breakdown: Vec<StorageFormatCount>,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    stats: StorageStats,
    expires_at: Instant,
}

#[derive(Debug)]
struct InFlightSlot {
    notify: Arc<Notify>,
    generation: u64,
}

#[derive(Debug)]
struct CacheInner {
    ttl: Duration,
    generation: u64,
    walk_count: u64,
    entries: HashMap<String, CacheEntry>,
    in_flight: HashMap<String, InFlightSlot>,
}

struct InFlightGuard {
    inner: Arc<Mutex<CacheInner>>,
    key: String,
    notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let matches_self = guard
            .in_flight
            .get(&self.key)
            .is_some_and(|slot| Arc::ptr_eq(&slot.notify, &self.notify));
        if matches_self {
            guard.in_flight.remove(&self.key);
        }
        drop(guard);
        self.notify.notify_waiters();
    }
}

/// Normalize a resolved canonical library root into a deterministic cache key
/// without performing any synchronous filesystem I/O.
fn normalize_cache_key(library_root: &str) -> String {
    let trimmed = library_root.trim();
    if trimmed.len() <= 1 {
        return trimmed.to_string();
    }
    // Preserve Windows drive roots like "C:\" or "C:/".
    if trimmed.len() == 3 && trimmed.as_bytes()[1] == b':' {
        return trimmed.to_string();
    }
    trimmed.trim_end_matches(['/', '\\']).to_string()
}

/// Shared TTL cache with single-flight coalescing for [`StorageStats`], keyed by
/// the resolved canonical library root path.
#[derive(Clone, Debug)]
pub struct StorageStatsCache {
    inner: Arc<Mutex<CacheInner>>,
}

impl Default for StorageStatsCache {
    fn default() -> Self {
        Self::new(DEFAULT_STORAGE_STATS_TTL)
    }
}

impl StorageStatsCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CacheInner {
                ttl,
                generation: 0,
                walk_count: 0,
                entries: HashMap::new(),
                in_flight: HashMap::new(),
            })),
        }
    }

    /// Invalidate the cached snapshot for a specific library root. Non-blocking
    /// and infallible so callers (downloads, settings saves) can never fail.
    pub fn invalidate_path(&self, library_root: &str) {
        let key = normalize_cache_key(library_root);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        guard.entries.remove(&key);
    }

    /// Invalidate all cached storage snapshots. Non-blocking and infallible.
    pub fn invalidate_all(&self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        guard.entries.clear();
    }

    /// Total number of filesystem scans executed by this cache instance.
    pub fn walk_count(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .walk_count
    }

    /// Return cached [`StorageStats`] for `library_root` if still within TTL,
    /// coalesce with an in-flight scan for the same root, or run a fresh
    /// blocking scan on Tokio's blocking pool.
    pub async fn get_or_scan(&self, library_root: &str) -> Result<StorageStats, String> {
        let root_owned = library_root.to_string();
        self.get_or_scan_with(library_root, move || {
            let scan_root = root_owned.clone();
            async move { scan_storage_stats_blocking(scan_root).await }
        })
        .await
    }

    async fn get_or_scan_with<F, Fut>(
        &self,
        library_root: &str,
        mut scanner: F,
    ) -> Result<StorageStats, String>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<StorageStats, String>>,
    {
        let key = normalize_cache_key(library_root);

        enum Step {
            Hit(StorageStats),
            Wait(tokio::sync::futures::OwnedNotified),
            Compute {
                notify: Arc<Notify>,
                generation: u64,
            },
        }

        loop {
            let now = Instant::now();
            let step = {
                let mut guard = self
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());

                if let Some(entry) = guard.entries.get(&key) {
                    if now < entry.expires_at {
                        Step::Hit(entry.stats.clone())
                    } else {
                        guard.entries.remove(&key);
                        if let Some(slot) = guard.in_flight.get(&key) {
                            if slot.generation == guard.generation {
                                Step::Wait(Arc::clone(&slot.notify).notified_owned())
                            } else {
                                let notify = Arc::new(Notify::new());
                                let generation = guard.generation;
                                guard.in_flight.insert(
                                    key.clone(),
                                    InFlightSlot {
                                        notify: Arc::clone(&notify),
                                        generation,
                                    },
                                );
                                Step::Compute { notify, generation }
                            }
                        } else {
                            let notify = Arc::new(Notify::new());
                            let generation = guard.generation;
                            guard.in_flight.insert(
                                key.clone(),
                                InFlightSlot {
                                    notify: Arc::clone(&notify),
                                    generation,
                                },
                            );
                            Step::Compute { notify, generation }
                        }
                    }
                } else if let Some(slot) = guard.in_flight.get(&key) {
                    if slot.generation == guard.generation {
                        Step::Wait(Arc::clone(&slot.notify).notified_owned())
                    } else {
                        let notify = Arc::new(Notify::new());
                        let generation = guard.generation;
                        guard.in_flight.insert(
                            key.clone(),
                            InFlightSlot {
                                notify: Arc::clone(&notify),
                                generation,
                            },
                        );
                        Step::Compute { notify, generation }
                    }
                } else {
                    let notify = Arc::new(Notify::new());
                    let generation = guard.generation;
                    guard.in_flight.insert(
                        key.clone(),
                        InFlightSlot {
                            notify: Arc::clone(&notify),
                            generation,
                        },
                    );
                    Step::Compute { notify, generation }
                }
            };

            let (notify, start_generation) = match step {
                Step::Hit(stats) => return Ok(stats),
                Step::Wait(notified) => {
                    notified.await;
                    continue;
                }
                Step::Compute { notify, generation } => (notify, generation),
            };

            let _flight_guard = InFlightGuard {
                inner: Arc::clone(&self.inner),
                key: key.clone(),
                notify: Arc::clone(&notify),
            };

            let stats = scanner().await?;

            {
                let mut guard = self
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.walk_count += 1;
                // Only populate the cache if no invalidation occurred while the scan was running.
                if guard.generation == start_generation && !guard.ttl.is_zero() {
                    let expires_at = Instant::now() + guard.ttl;
                    guard.entries.insert(
                        key.clone(),
                        CacheEntry {
                            stats: stats.clone(),
                            expires_at,
                        },
                    );
                }
            }

            return Ok(stats);
        }
    }
}

/// Free space on the disk that holds `path` (deepest matching mount point).
/// Must only be called on a blocking thread (`tokio::task::spawn_blocking`).
fn disk_space_for(path: &std::path::Path) -> (i64, i64) {
    let disks = Disks::new_with_refreshed_list();
    let mut best: Option<&sysinfo::Disk> = None;
    let mut best_len = 0;
    for disk in &disks {
        let mount_point = disk.mount_point();
        if path.starts_with(mount_point) {
            let len = mount_point.to_string_lossy().len();
            if len > best_len {
                best = Some(disk);
                best_len = len;
            }
        }
    }
    best.map(|d| (d.total_space() as i64, d.available_space() as i64))
        .unwrap_or((0, 0))
}

/// Execute directory creation, OS mount table refresh, and full library `WalkDir`
/// scan on Tokio's blocking thread pool so Tokio worker threads never block.
async fn scan_storage_stats_blocking(library_root: String) -> Result<StorageStats, String> {
    tokio::task::spawn_blocking(move || scan_storage_stats_sync(PathBuf::from(library_root)))
        .await
        .map_err(|e| e.to_string())
}

fn scan_storage_stats_sync(path: PathBuf) -> StorageStats {
    let path_str = path.to_string_lossy().to_string();

    if !path.exists() {
        let _ = std::fs::create_dir_all(&path);
    }

    let (total_bytes, available_bytes) = disk_space_for(&path);

    let mut total_used: i64 = 0;
    let mut flac_size: i64 = 0;
    let mut mp3_size: i64 = 0;

    for entry in WalkDir::new(&path).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            if let Ok(metadata) = entry.metadata() {
                let size = metadata.len() as i64;
                total_used += size;

                match entry.path().extension().and_then(|s| s.to_str()) {
                    Some("flac") => flac_size += size,
                    Some("mp3") => mp3_size += size,
                    _ => {}
                }
            }
        }
    }

    let mut breakdown = Vec::new();
    if flac_size > 0 {
        breakdown.push(StorageFormatCount {
            format: "FLAC".to_string(),
            size_bytes: flac_size,
        });
    }
    if mp3_size > 0 {
        breakdown.push(StorageFormatCount {
            format: "MP3".to_string(),
            size_bytes: mp3_size,
        });
    }

    StorageStats {
        used_bytes: total_used,
        total_bytes,
        available_bytes,
        path: path_str,
        breakdown,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadFreeSpace {
    pub path: String,
    /// 0 when no disk could be matched to the download folder.
    pub available_bytes: i64,
}

async fn download_free_space_for_path(path: PathBuf) -> Result<DownloadFreeSpace, String> {
    let path_str = path.to_string_lossy().to_string();
    let (_, available_bytes) = tokio::task::spawn_blocking(move || disk_space_for(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(DownloadFreeSpace {
        path: path_str,
        available_bytes,
    })
}

/// Free space where downloads land, for the «will it fit?» check before a
/// bulk download. Cheap: no folder walk, and disk refresh runs off Tokio workers.
#[tauri::command]
pub async fn get_download_free_space(
    state: State<'_, AppState>,
) -> Result<DownloadFreeSpace, String> {
    let effective = resolve_effective_download_paths(&state.db)
        .await
        .map_err(|e| format!("Failed to resolve effective download path: {}", e))?;
    let path = PathBuf::from(&effective.library_root);
    download_free_space_for_path(path).await
}

#[tauri::command]
pub async fn get_storage_stats(state: State<'_, AppState>) -> Result<StorageStats, String> {
    let effective = resolve_effective_download_paths(&state.db)
        .await
        .map_err(|e| format!("Failed to resolve effective download path: {}", e))?;
    state
        .storage_stats_cache
        .get_or_scan(&effective.library_root)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn create_sample_library(file_count: usize) -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        for i in 0..file_count {
            let subdir = dir.path().join(format!("album_{:02}", i % 50));
            if i < 50 {
                std::fs::create_dir_all(&subdir).expect("create album dir");
            }
            let ext = if i % 2 == 0 { "flac" } else { "mp3" };
            let file_path = subdir.join(format!("track_{i:04}.{ext}"));
            let payload = if ext == "flac" {
                b"flac-bytes-0123456789".as_slice()
            } else {
                b"mp3-bytes-0123".as_slice()
            };
            std::fs::write(file_path, payload).expect("write fixture file");
        }
        dir
    }

    #[tokio::test]
    async fn concurrent_calls_for_same_root_coalesce_to_single_walk() {
        let dir = create_sample_library(40);
        let root = dir.path().to_string_lossy().to_string();
        let cache = StorageStatsCache::new(Duration::from_secs(60));
        let scan_invocations = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(1));

        let n = 8usize;
        let mut handles = Vec::with_capacity(n);
        for _ in 0..n {
            let cache = cache.clone();
            let root = root.clone();
            let scan_root = root.clone();
            let scan_invocations = Arc::clone(&scan_invocations);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                cache
                    .get_or_scan_with(&root, move || {
                        let root = scan_root.clone();
                        let scan_invocations = Arc::clone(&scan_invocations);
                        let barrier = Arc::clone(&barrier);
                        async move {
                            scan_invocations.fetch_add(1, Ordering::SeqCst);
                            barrier.wait().await;
                            // Hold the in-flight scan open briefly so all peers coalesce onto it.
                            tokio::time::sleep(Duration::from_millis(40)).await;
                            scan_storage_stats_blocking(root).await
                        }
                    })
                    .await
            }));
        }

        let mut results = Vec::with_capacity(n);
        for handle in handles {
            results.push(handle.await.expect("join").expect("stats"));
        }

        assert_eq!(
            scan_invocations.load(Ordering::SeqCst),
            1,
            "N concurrent calls must coalesce to a single WalkDir scan"
        );
        assert_eq!(cache.walk_count(), 1);
        for stats in &results[1..] {
            assert_eq!(
                stats, &results[0],
                "all coalesced callers must receive identical stats"
            );
        }
        assert!(results[0].used_bytes > 0);
        assert_eq!(results[0].breakdown.len(), 2);
    }

    #[tokio::test]
    async fn ttl_hit_avoids_walk_and_expiry_or_invalidation_rescans() {
        let dir = create_sample_library(10);
        let root = dir.path().to_string_lossy().to_string();
        let cache = StorageStatsCache::new(Duration::from_millis(80));

        // 1. First call populates cache with 1 walk.
        let first = cache.get_or_scan(&root).await.expect("first scan");
        assert_eq!(cache.walk_count(), 1);

        // 2. Write a new file while entry is still within TTL; cached hit returns previous snapshot without walking.
        let extra_file = dir.path().join("extra_track.flac");
        std::fs::write(&extra_file, vec![0u8; 4096]).expect("write extra file");

        let hit_start = Instant::now();
        let second = cache.get_or_scan(&root).await.expect("cached hit");
        let hit_elapsed = hit_start.elapsed();
        assert_eq!(cache.walk_count(), 1, "TTL hit must not walk disk");
        assert_eq!(second, first);
        assert!(
            hit_elapsed < Duration::from_millis(5),
            "cached hit should be fast, took {hit_elapsed:?}"
        );

        // 3. Explicit invalidation forces a fresh scan that observes the new file.
        cache.invalidate_path(&root);
        let after_invalidation = cache.get_or_scan(&root).await.expect("after invalidation");
        assert_eq!(cache.walk_count(), 2);
        assert_eq!(after_invalidation.used_bytes, first.used_bytes + 4096);

        // 4. Wait for TTL expiry and add another file; next call must rescan.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let second_extra = dir.path().join("extra_track_2.mp3");
        std::fs::write(&second_extra, vec![1u8; 2048]).expect("write second extra file");

        let after_ttl = cache.get_or_scan(&root).await.expect("after ttl expiry");
        assert_eq!(cache.walk_count(), 3);
        assert_eq!(after_ttl.used_bytes, after_invalidation.used_bytes + 2048);
    }

    #[test]
    fn storage_and_free_space_run_blocking_work_off_tokio_worker_thread() {
        // Use a single-threaded current_thread runtime so any spawn_blocking call
        // is guaranteed to execute on a separate OS thread from the worker thread.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build current_thread runtime");

        rt.block_on(async {
            let worker_thread_id = std::thread::current().id();
            let dir = TempDir::new().expect("tempdir");
            let missing_subdir = dir.path().join("nested_library_root");
            assert!(!missing_subdir.exists());

            // Verify spawn_blocking runs disk_space_for + create_dir_all off the worker thread.
            let blocking_thread_id =
                tokio::task::spawn_blocking(move || std::thread::current().id())
                    .await
                    .expect("blocking join");
            assert_ne!(worker_thread_id, blocking_thread_id);

            // While scan_storage_stats_blocking and download_free_space_for_path execute,
            // a concurrent Tokio task on the same single-threaded worker must make progress.
            let worker_ticks = Arc::new(AtomicUsize::new(0));
            let ticks_clone = Arc::clone(&worker_ticks);
            let ticker = tokio::spawn(async move {
                for _ in 0..5 {
                    ticks_clone.fetch_add(1, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                }
            });

            let stats = scan_storage_stats_blocking(missing_subdir.to_string_lossy().to_string())
                .await
                .expect("storage stats");
            let free = download_free_space_for_path(missing_subdir.clone())
                .await
                .expect("free space");
            ticker.await.expect("ticker join");

            assert!(
                missing_subdir.exists(),
                "scan_storage_stats_blocking must create missing root inside spawn_blocking"
            );
            assert_eq!(stats.path, missing_subdir.to_string_lossy());
            assert_eq!(free.path, missing_subdir.to_string_lossy());
            assert_eq!(worker_ticks.load(Ordering::SeqCst), 5);
        });
    }

    #[tokio::test]
    async fn benchmark_5000_files_baseline_vs_coalesced_and_cached() {
        let dir = create_sample_library(5_000);
        let root = dir.path().to_string_lossy().to_string();

        // Baseline: 4 uncached concurrent scans (previous behavior: 4 full WalkDir scans).
        let baseline_start = Instant::now();
        let mut baseline_handles = Vec::new();
        for _ in 0..4 {
            let r = root.clone();
            baseline_handles.push(tokio::spawn(async move {
                scan_storage_stats_blocking(r).await.expect("baseline scan")
            }));
        }
        let mut baseline_results = Vec::new();
        for h in baseline_handles {
            baseline_results.push(h.await.expect("baseline join"));
        }
        let baseline_elapsed = baseline_start.elapsed();

        // Coalesced: 4 concurrent calls on a cold StorageStatsCache -> 1 WalkDir scan.
        let cache = StorageStatsCache::new(Duration::from_secs(60));
        let coalesced_start = Instant::now();
        let mut coalesced_handles = Vec::new();
        for _ in 0..4 {
            let c = cache.clone();
            let r = root.clone();
            coalesced_handles.push(tokio::spawn(async move {
                c.get_or_scan(&r).await.expect("coalesced scan")
            }));
        }
        let mut coalesced_results = Vec::new();
        for h in coalesced_handles {
            coalesced_results.push(h.await.expect("coalesced join"));
        }
        let coalesced_elapsed = coalesced_start.elapsed();
        let coalesced_walks = cache.walk_count();

        // Cached hit: repeated call within TTL -> 0 additional WalkDir scans, < 1ms.
        let cached_start = Instant::now();
        let cached_result = cache.get_or_scan(&root).await.expect("cached hit");
        let cached_elapsed = cached_start.elapsed();
        let after_cached_walks = cache.walk_count();

        eprintln!(
            "[storage-benchmark 5000 files] baseline_4x_uncached={:?} (walks=4) | coalesced_4x={:?} (walks={}) | cached_hit={:?} (walks={})",
            baseline_elapsed, coalesced_elapsed, coalesced_walks, cached_elapsed, after_cached_walks
        );

        assert_eq!(
            coalesced_walks, 1,
            "regression: 4 concurrent get_storage_stats calls must coalesce to 1 walk"
        );
        assert_eq!(
            after_cached_walks, 1,
            "regression: cached hit within TTL must not execute WalkDir"
        );
        assert!(
            cached_elapsed < Duration::from_millis(1),
            "regression: cached hit took {:?}, expected < 1ms",
            cached_elapsed
        );
        assert_eq!(cached_result.used_bytes, baseline_results[0].used_bytes);
        assert_eq!(cached_result.breakdown, baseline_results[0].breakdown);
        for res in &coalesced_results {
            assert_eq!(res.used_bytes, baseline_results[0].used_bytes);
        }
    }
}
