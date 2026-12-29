//! Background Metadata Enrichment Worker
//!
//! Automatically enriches tracks in the background with MusicBrainz,
//! respecting centralized RateLimiter, backoff, and progress persistence.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::Emitter;
use tokio::sync::Notify;

use crate::services::enrichment::{EnrichmentEngine, MusicBrainzQueryOutcome};
use crate::services::musicbrainz::{
    musicbrainz_cooldown_remaining, musicbrainz_has_priority_demand,
    take_musicbrainz_cooldown_warning,
};
use crate::services::rate_limiter::RateLimiter;

/// Enrichment event payload for UI logs
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichmentProgressEvent {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub service: String,
    pub status: String,
    pub message: String,
    pub timestamp: String,
}

/// Overall enrichment status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichmentStatus {
    pub is_paused: bool,
    pub active_jobs: usize,
    pub pending_count: i64,
    pub completed_count: i64,
    pub failed_count: i64,
}

/// Thread-safe enrichment worker state
#[derive(Clone)]
pub struct EnrichmentWorkerState {
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    active_count: Arc<AtomicUsize>,
    unpause_notify: Arc<Notify>,
}

impl Default for EnrichmentWorkerState {
    fn default() -> Self {
        Self {
            paused: Arc::new(AtomicBool::new(false)),
            stopped: Arc::new(AtomicBool::new(false)),
            active_count: Arc::new(AtomicUsize::new(0)),
            unpause_notify: Arc::new(Notify::new()),
        }
    }
}

impl EnrichmentWorkerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.unpause_notify.notify_waiters();
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.unpause_notify.notify_waiters();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.unpause_notify.notify_waiters();
    }

    pub fn active_jobs(&self) -> usize {
        self.active_count.load(Ordering::SeqCst)
    }

    pub async fn wait_if_paused(&self) {
        while self.is_paused() && !self.is_stopped() {
            self.unpause_notify.notified().await;
        }
    }

    /// Sleep up to `duration`, waking immediately if the worker is paused or stopped.
    pub async fn sleep_interruptible(&self, duration: Duration) {
        if duration.is_zero() || self.is_stopped() || self.is_paused() {
            return;
        }
        let notified = self.unpause_notify.notified();
        tokio::pin!(notified);
        let _ = notified.as_mut().enable();
        if self.is_stopped() || self.is_paused() {
            return;
        }
        tokio::select! {
            _ = notified.as_mut() => {}
            _ = tokio::time::sleep(duration) => {}
        }
    }
}

fn require_one_row(rows: u64, operation: &str) -> Result<(), String> {
    if rows == 1 {
        Ok(())
    } else {
        Err(format!("{operation}: expected one row, updated {rows}"))
    }
}

async fn finish_enrichment(
    db: &SqlitePool,
    track_id: i64,
    mb_id: Option<&str>,
) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    // When MusicBrainz returned no match for a track that is already 'partial',
    // keep 'partial' directly instead of writing 'enriched' and letting
    // migration 0070's trigger immediately rewrite it back to 'partial' (which
    // also fires FTS5 and epoch triggers twice per track).
    let updated_track = sqlx::query(
        "UPDATE tracks
         SET musicbrainz_id = COALESCE(?, musicbrainz_id),
             enrichment_status = CASE
                 WHEN enrichment_status = 'partial' AND ? IS NULL THEN 'partial'
                 ELSE 'enriched'
             END,
             enriched_at = datetime('now')
         WHERE id = ?",
    )
    .bind(mb_id)
    .bind(mb_id)
    .bind(track_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    require_one_row(updated_track.rows_affected(), "tracks enrichment")?;

    let updated_progress = sqlx::query(
        "UPDATE enrichment_progress SET status = 'completed', completed_at = datetime('now'), last_error = NULL WHERE track_id = ? AND service = 'all' AND status = 'in_progress'",
    )
    .bind(track_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    require_one_row(
        updated_progress.rows_affected(),
        "enrichment_progress completion",
    )?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Defers a track when MusicBrainz entered cooldown during its lookup so it is
/// retried once the cooldown ends instead of being falsely marked completed.
async fn defer_enrichment_rate_limited(
    db: &SqlitePool,
    track_id: i64,
    reason: &str,
) -> Result<(), String> {
    let updated = sqlx::query(
        "UPDATE enrichment_progress
         SET status = 'rate_limited', last_attempt = datetime('now'), last_error = ?
         WHERE track_id = ? AND service = 'all' AND status = 'in_progress'",
    )
    .bind(reason)
    .bind(track_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    require_one_row(updated.rows_affected(), "enrichment_progress rate_limited")
}

/// Marks a track as failed with incremented retry_count and timestamp so the
/// selector applies exponential backoff (5 min, 30 min, then stops at 3).
async fn fail_enrichment(db: &SqlitePool, track_id: i64, reason: &str) -> Result<(), String> {
    let updated = sqlx::query(
        "UPDATE enrichment_progress
         SET status = 'failed',
             retry_count = retry_count + 1,
             last_attempt = datetime('now'),
             last_error = ?
         WHERE track_id = ? AND service = 'all' AND status = 'in_progress'",
    )
    .bind(reason)
    .bind(track_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    require_one_row(updated.rows_affected(), "enrichment_progress failure")
}

/// Guarda el release group (en el álbum) y la obra (en la pista) que resolvió
/// MusicBrainz, para que `retag_file_from_db` pueda escribirlos aunque la
/// descarga se hiciera con MusicBrainz ocupado (#857). Solo rellena huecos y
/// nunca falla el enriquecimiento: un error se anota y el resto sigue.
async fn persist_release_group_and_work_ids(
    db: &SqlitePool,
    track_id: i64,
    release_group_id: Option<&str>,
    work_id: Option<&str>,
) {
    if let Some(work_id) = work_id.map(str::trim).filter(|v| !v.is_empty()) {
        let result = sqlx::query(
            "UPDATE tracks SET musicbrainz_work_id = ?
             WHERE id = ? AND (musicbrainz_work_id IS NULL OR musicbrainz_work_id = '')",
        )
        .bind(work_id)
        .bind(track_id)
        .execute(db)
        .await;
        if let Err(error) = result {
            tracing::warn!(track_id, %error, "Could not persist the MusicBrainz work id");
        }
    }
    if let Some(group_id) = release_group_id.map(str::trim).filter(|v| !v.is_empty()) {
        let result = sqlx::query(
            "UPDATE albums SET musicbrainz_release_group_id = ?
             WHERE id = (SELECT album_id FROM tracks WHERE id = ?)
               AND (musicbrainz_release_group_id IS NULL OR musicbrainz_release_group_id = '')",
        )
        .bind(group_id)
        .bind(track_id)
        .execute(db)
        .await;
        if let Err(error) = result {
            tracing::warn!(track_id, %error, "Could not persist the MusicBrainz release group id");
        }
    }
}

#[cfg(test)]
async fn skip_enrichment(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    // The schema has no 'skipped' status; record the terminal no-op as completed.
    let updated = sqlx::query(
        "UPDATE enrichment_progress SET status = 'completed', completed_at = datetime('now'), last_error = 'MusicBrainz enrichment disabled in settings' WHERE track_id = ? AND service = 'all' AND status = 'in_progress'",
    )
    .bind(track_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    require_one_row(updated.rows_affected(), "enrichment_progress skip")
}

async fn recover_interrupted_jobs(db: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE enrichment_progress SET status = 'pending' WHERE service = 'all' AND status = 'in_progress'")
        .execute(db)
        .await?;
    Ok(())
}

/// Background enrichment worker
pub struct EnrichmentWorker {
    db: SqlitePool,
    state: EnrichmentWorkerState,
    rate_limiter: Arc<RateLimiter>,
    engine: EnrichmentEngine,
    app_handle: Option<tauri::AppHandle>,
    last_scanned_track_id: AtomicI64,
}

// Keep the counter balanced on every return path, including database errors.
struct ActiveJob<'a>(&'a AtomicUsize);

impl Drop for ActiveJob<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl EnrichmentWorker {
    pub fn new(
        db: SqlitePool,
        state: EnrichmentWorkerState,
        rate_limiter: Arc<RateLimiter>,
    ) -> Self {
        Self {
            engine: EnrichmentEngine::for_background_worker(db.clone()),
            db,
            state,
            rate_limiter,
            app_handle: None,
            last_scanned_track_id: AtomicI64::new(0),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_mb_base_url(
        db: SqlitePool,
        state: EnrichmentWorkerState,
        rate_limiter: Arc<RateLimiter>,
        api_base: impl Into<String>,
    ) -> Self {
        Self {
            engine: EnrichmentEngine::with_db_and_mb_base_url(db.clone(), api_base),
            db,
            state,
            rate_limiter,
            app_handle: None,
            last_scanned_track_id: AtomicI64::new(0),
        }
    }

    pub fn with_app_handle(mut self, handle: tauri::AppHandle) -> Self {
        self.app_handle = Some(handle);
        self
    }

    fn emit_event(&self, event: EnrichmentProgressEvent) {
        if let Some(handle) = &self.app_handle {
            let _ = handle.emit("syncify:enrichment_event", &event);
            let bg_status = match event.status.as_str() {
                "completed" => "completed",
                "failed" => "error",
                _ => "running",
            };
            let _ = handle.emit(
                "background-enrichment-status",
                serde_json::json!({
                    "type": "musicbrainz",
                    "status": bg_status,
                    "message": event.message.clone(),
                    "track_id": event.track_id,
                    "title": event.title.clone(),
                    "artist": event.artist.clone(),
                    "enriched": if event.status == "completed" { 1 } else { 0 },
                    "processed": 1,
                }),
            );
        }
    }

    /// Run the enrichment worker loop
    pub async fn run(&self) {
        tracing::info!("EnrichmentWorker started");

        // A prior process may have exited mid-request. Requeue only this worker's claims.
        if let Err(error) = recover_interrupted_jobs(&self.db).await {
            tracing::error!("Unable to recover enrichment jobs: {error}");
            return;
        }

        let mut had_work = false;
        while !self.state.is_stopped() {
            self.state.wait_if_paused().await;

            if self.state.is_stopped() {
                break;
            }

            // Yield to active foreground downloads so they get the 1 req/s
            // MusicBrainz slot first instead of colliding into 503 cooldowns.
            if musicbrainz_has_priority_demand() {
                self.state
                    .sleep_interruptible(Duration::from_millis(500))
                    .await;
                continue;
            }

            if let Some(remaining) = musicbrainz_cooldown_remaining() {
                if take_musicbrainz_cooldown_warning().is_some() {
                    tracing::warn!(
                        cooldown_secs = remaining.as_secs().max(1),
                        "[EnrichmentWorker] MusicBrainz in cooldown; sleeping until cooldown expires"
                    );
                }
                self.state.sleep_interruptible(remaining).await;
                continue;
            }

            match self.process_next_track().await {
                Ok(has_work) => {
                    if has_work {
                        had_work = true;
                    } else {
                        // Reset scan cursor when idle so newly imported tracks
                        // or previously failed tracks whose backoff elapsed are found.
                        self.last_scanned_track_id.store(0, Ordering::SeqCst);
                        // The UI keeps a single task alive for the whole run
                        // (per-track completions do not close it), so it needs
                        // this one signal when the pending queue drains.
                        if had_work {
                            self.emit_queue_drained();
                        }
                        had_work = false;
                        self.state.sleep_interruptible(Duration::from_secs(5)).await;
                    }
                }
                Err(e) => {
                    tracing::error!("Error in EnrichmentWorker loop: {}", e);
                    self.state.sleep_interruptible(Duration::from_secs(2)).await;
                }
            }
        }

        tracing::info!("EnrichmentWorker stopped");
    }

    fn emit_queue_drained(&self) {
        if let Some(handle) = &self.app_handle {
            let _ = handle.emit(
                "background-enrichment-status",
                serde_json::json!({
                    "type": "musicbrainz",
                    "status": "waiting",
                    "message": "Enrichment queue empty",
                }),
            );
        }
    }

    async fn fetch_next_candidate(
        &self,
    ) -> Result<Option<(i64, String, Option<String>, Option<String>, Option<String>)>, String> {
        // 1. Check already-tracked pending / rate_limited / backoff-ready failed rows
        // using idx_enrichment_progress_status(status, service) before scanning tracks,
        // prioritizing downloaded tracks so FLAC files receive MBIDs first.
        let retry_ready: Option<(i64, String, Option<String>, Option<String>, Option<String>)> =
            sqlx::query_as(
                r#"
                SELECT t.id, t.title,
                       (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id LIMIT 1) as artist,
                       (SELECT alb.title FROM albums alb WHERE alb.id = t.album_id) as album,
                       t.isrc
                FROM enrichment_progress ep
                JOIN tracks t ON t.id = ep.track_id
                WHERE ep.service = 'all'
                  AND (
                      ep.status IN ('pending', 'rate_limited')
                      OR (
                          ep.status = 'failed'
                          AND ep.retry_count < 3
                          AND (
                              ep.last_attempt IS NULL
                              OR (ep.retry_count <= 0)
                              OR (ep.retry_count = 1 AND datetime(ep.last_attempt, '+5 minutes') <= datetime('now'))
                              OR (ep.retry_count = 2 AND datetime(ep.last_attempt, '+30 minutes') <= datetime('now'))
                          )
                      )
                  )
                ORDER BY
                    EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id) DESC,
                    ep.track_id ASC
                LIMIT 1
                "#,
            )
            .fetch_optional(&self.db)
            .await
            .map_err(|e| e.to_string())?;

        if retry_ready.is_some() {
            return Ok(retry_ready);
        }

        // 2. Prioritize untracked downloaded tracks missing a MusicBrainz ID so
        // physical files downloaded during an MB cooldown get backfilled first.
        let downloaded_missing_mb: Option<(
            i64,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = sqlx::query_as(
            r#"
            SELECT t.id, t.title,
                   (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id LIMIT 1) as artist,
                   (SELECT alb.title FROM albums alb WHERE alb.id = t.album_id) as album,
                   t.isrc
            FROM downloads d
            JOIN tracks t ON t.id = d.track_id
            WHERE (t.musicbrainz_id IS NULL OR t.musicbrainz_id = '')
              AND NOT EXISTS (
                  SELECT 1 FROM enrichment_progress ep
                  WHERE ep.track_id = t.id AND ep.service = 'all'
              )
            ORDER BY d.id ASC
            LIMIT 1
            "#,
        )
        .fetch_optional(&self.db)
        .await
        .map_err(|e| e.to_string())?;

        if downloaded_missing_mb.is_some() {
            return Ok(downloaded_missing_mb);
        }

        // 3. Scan remaining untracked library tracks incrementally from the cursor
        // so large libraries with tens of thousands of completed rows do not rescan from id=1 every second.
        let cursor = self.last_scanned_track_id.load(Ordering::SeqCst);
        let untracked: Option<(i64, String, Option<String>, Option<String>, Option<String>)> =
            sqlx::query_as(
                r#"
                SELECT t.id, t.title,
                       (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id LIMIT 1) as artist,
                       (SELECT alb.title FROM albums alb WHERE alb.id = t.album_id) as album,
                       t.isrc
                FROM tracks t
                WHERE t.id > ?
                  AND NOT EXISTS (
                      SELECT 1 FROM enrichment_progress ep
                      WHERE ep.track_id = t.id AND ep.service = 'all'
                  )
                ORDER BY t.id ASC
                LIMIT 1
                "#,
            )
            .bind(cursor)
            .fetch_optional(&self.db)
            .await
            .map_err(|e| e.to_string())?;

        if let Some((track_id, _, _, _, _)) = &untracked {
            self.last_scanned_track_id
                .store(*track_id, Ordering::SeqCst);
        }
        Ok(untracked)
    }

    /// Process a single track
    pub async fn process_next_track(&self) -> Result<bool, String> {
        // Never claim or discard tracks while MusicBrainz is cooling down.
        if let Some(remaining) = musicbrainz_cooldown_remaining() {
            if take_musicbrainz_cooldown_warning().is_some() {
                tracing::warn!(
                    cooldown_secs = remaining.as_secs().max(1),
                    "[EnrichmentWorker] MusicBrainz in cooldown; sleeping until cooldown expires"
                );
            }
            self.state.sleep_interruptible(remaining).await;
            return Ok(true);
        }

        // MT-01: Check user preferences before scanning or claiming tracks so
        // disabling MusicBrainz sleeps cleanly instead of looping over the whole library.
        let enable_mb: bool = sqlx::query_scalar::<_, bool>(
            "SELECT enable_musicbrainz FROM metadata_preferences WHERE id = 1",
        )
        .fetch_optional(&self.db)
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or(true);

        if !enable_mb {
            return Ok(false);
        }

        // 1. Find next pending track
        let pending = self.fetch_next_candidate().await?;

        let (track_id, title, artist_opt, album_opt, isrc_opt) = match pending {
            Some(row) => row,
            None => return Ok(false), // No pending work
        };

        let artist = artist_opt.unwrap_or_else(|| "Unknown Artist".to_string());
        let album = album_opt.unwrap_or_else(|| "Unknown Album".to_string());

        // 2. Mark in_progress in enrichment_progress
        sqlx::query(
            r#"
            INSERT INTO enrichment_progress (track_id, service, status, last_attempt)
            VALUES (?, 'all', 'in_progress', datetime('now'))
            ON CONFLICT(track_id, service) DO UPDATE SET
                status = 'in_progress',
                last_attempt = datetime('now')
            "#,
        )
        .bind(track_id)
        .execute(&self.db)
        .await
        .map_err(|e| e.to_string())?;

        self.state.active_count.fetch_add(1, Ordering::SeqCst);
        let _active_job = ActiveJob(&self.state.active_count);

        self.emit_event(EnrichmentProgressEvent {
            track_id,
            title: title.clone(),
            artist: artist.clone(),
            service: "all".to_string(),
            status: "in_progress".to_string(),
            message: format!("Enriching '{}' by '{}'", title, artist),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });

        // 3. Acquire rate limiter permit
        self.rate_limiter.acquire("musicbrainz").await;

        // Re-check cooldown after waiting on the rate limiter (another task
        // such as a download worker may have triggered 503/429 in the meantime).
        if let Some(remaining) = musicbrainz_cooldown_remaining() {
            defer_enrichment_rate_limited(
                &self.db,
                track_id,
                "MusicBrainz busy; deferred until cooldown expires",
            )
            .await?;
            if take_musicbrainz_cooldown_warning().is_some() {
                tracing::warn!(
                    cooldown_secs = remaining.as_secs().max(1),
                    "[EnrichmentWorker] MusicBrainz in cooldown; sleeping until cooldown expires"
                );
            }
            self.state.sleep_interruptible(remaining).await;
            return Ok(true);
        }

        // 4. Resolve metadata
        let (result, mb_outcome) = self
            .engine
            .resolve_track_metadata_with_outcome(&artist, &album, &title, isrc_opt.as_deref(), None)
            .await;

        match mb_outcome {
            MusicBrainzQueryOutcome::Cooldown(remaining) => {
                defer_enrichment_rate_limited(
                    &self.db,
                    track_id,
                    "MusicBrainz busy; deferred until cooldown expires",
                )
                .await?;
                self.state.sleep_interruptible(remaining).await;
                return Ok(true);
            }
            MusicBrainzQueryOutcome::Error(err) => {
                fail_enrichment(&self.db, track_id, &err).await?;
                self.emit_event(EnrichmentProgressEvent {
                    track_id,
                    title,
                    artist,
                    service: "all".to_string(),
                    status: "failed".to_string(),
                    message: format!("MusicBrainz enrichment failed: {err}"),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
                return Ok(true);
            }
            MusicBrainzQueryOutcome::Found(_) | MusicBrainzQueryOutcome::NotFound => {}
        }

        // 5. Update database on completion (matched or confirmed not-found)
        let mb_id = result.musicbrainz_recording_id.value();
        finish_enrichment(&self.db, track_id, mb_id).await?;
        persist_release_group_and_work_ids(
            &self.db,
            track_id,
            result.musicbrainz_release_group_id.value(),
            result.musicbrainz_work_id.value(),
        )
        .await;
        if mb_id.is_some() {
            // #673: el MBID hallado también va al fichero.
            crate::services::enriched_file_tags::sync_after_enrichment(&self.db, track_id).await;
        }

        self.emit_event(EnrichmentProgressEvent {
            track_id,
            title,
            artist,
            service: "all".to_string(),
            status: "completed".to_string(),
            message: "Metadata enrichment completed successfully".to_string(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });

        Ok(true)
    }

    /// Get current statistics
    pub async fn get_status(&self) -> Result<EnrichmentStatus, String> {
        let stats: (i64, i64, i64) = sqlx::query_as(
            r#"
            SELECT
                (SELECT COUNT(*) FROM tracks t LEFT JOIN enrichment_progress ep ON ep.track_id = t.id AND ep.service = 'all' WHERE ep.status IS NULL OR ep.status IN ('pending', 'rate_limited') OR (ep.status = 'failed' AND ep.retry_count < 3)) as pending,
                (SELECT COUNT(*) FROM enrichment_progress WHERE service = 'all' AND status = 'completed') as completed,
                (SELECT COUNT(*) FROM enrichment_progress WHERE service = 'all' AND status = 'failed') as failed
            "#
        )
        .fetch_one(&self.db)
        .await
        .map_err(|e| e.to_string())?;

        Ok(EnrichmentStatus {
            is_paused: self.state.is_paused(),
            active_jobs: self.state.active_jobs(),
            pending_count: stats.0,
            completed_count: stats.1,
            failed_count: stats.2,
        })
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn db() -> SqlitePool {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE tracks (id INTEGER PRIMARY KEY, musicbrainz_id TEXT, enrichment_status TEXT, enriched_at TEXT)").execute(&db).await.unwrap();
        sqlx::query("CREATE TABLE enrichment_progress (track_id INTEGER NOT NULL, service TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN ('pending', 'in_progress', 'completed', 'failed', 'rate_limited')), last_error TEXT, completed_at TEXT)").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO tracks(id, enrichment_status) VALUES (1, 'pending')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO enrichment_progress(track_id, service, status) VALUES (1, 'all', 'in_progress'), (1, 'spotify', 'completed')").execute(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn completion_is_atomic_when_progress_write_fails() {
        let db = db().await;
        sqlx::query("CREATE TRIGGER fail_progress BEFORE UPDATE ON enrichment_progress WHEN NEW.status = 'completed' AND NEW.service = 'all' BEGIN SELECT RAISE(ABORT, 'injected write failure'); END").execute(&db).await.unwrap();
        assert!(finish_enrichment(&db, 1, Some("mb-test")).await.is_err());
        let row: (Option<String>, String, String) = sqlx::query_as("SELECT t.musicbrainz_id, t.enrichment_status, ep.status FROM tracks t JOIN enrichment_progress ep ON ep.track_id=t.id AND ep.service='all' WHERE t.id=1").fetch_one(&db).await.unwrap();
        assert_eq!(row, (None, "pending".into(), "in_progress".into()));
    }

    #[tokio::test]
    async fn release_group_and_work_ids_fill_only_empty_slots() {
        let db = db().await;
        sqlx::query("ALTER TABLE tracks ADD COLUMN album_id INTEGER")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("ALTER TABLE tracks ADD COLUMN musicbrainz_work_id TEXT")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE albums (
                 id INTEGER PRIMARY KEY, musicbrainz_release_group_id TEXT)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO albums(id) VALUES (10)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE tracks SET album_id = 10 WHERE id = 1")
            .execute(&db)
            .await
            .unwrap();

        persist_release_group_and_work_ids(&db, 1, Some(" rg-1 "), Some("work-1")).await;
        // Un segundo resultado no pisa el primero.
        persist_release_group_and_work_ids(&db, 1, Some("rg-2"), Some("work-2")).await;
        // Sin valor no se escribe nada.
        persist_release_group_and_work_ids(&db, 1, None, Some("  ")).await;

        let work: Option<String> =
            sqlx::query_scalar("SELECT musicbrainz_work_id FROM tracks WHERE id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
        let group: Option<String> =
            sqlx::query_scalar("SELECT musicbrainz_release_group_id FROM albums WHERE id = 10")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(work.as_deref(), Some("work-1"));
        assert_eq!(group.as_deref(), Some("rg-1"));
    }

    #[tokio::test]
    async fn persisting_the_extra_ids_never_fails_on_a_legacy_schema() {
        // La BD mínima de estos tests no tiene las columnas: solo se anota.
        let db = db().await;
        persist_release_group_and_work_ids(&db, 1, Some("rg"), Some("work")).await;
    }

    #[tokio::test]
    async fn missing_track_or_progress_cannot_complete() {
        let db = db().await;
        assert!(finish_enrichment(&db, 42, Some("mb-test")).await.is_err());
        sqlx::query("DELETE FROM enrichment_progress WHERE service='all'")
            .execute(&db)
            .await
            .unwrap();
        assert!(finish_enrichment(&db, 1, Some("mb-test")).await.is_err());
        let row: (Option<String>, String) =
            sqlx::query_as("SELECT musicbrainz_id, enrichment_status FROM tracks WHERE id=1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(row, (None, "pending".into()));
        assert!(skip_enrichment(&db, 1).await.is_err());
    }

    #[tokio::test]
    async fn status_counts_only_all_and_retryable_jobs() {
        let db = db().await;
        sqlx::query("INSERT INTO tracks(id, enrichment_status) VALUES (2, 'pending'), (3, 'pending'), (4, 'pending')")
            .execute(&db).await.unwrap();
        sqlx::query(
            "ALTER TABLE enrichment_progress ADD COLUMN retry_count INTEGER NOT NULL DEFAULT 0",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO enrichment_progress(track_id, service, status, retry_count) VALUES (2, 'all', 'failed', 2), (3, 'all', 'failed', 3)")
            .execute(&db).await.unwrap();
        let worker = EnrichmentWorker::new(
            db.clone(),
            EnrichmentWorkerState::new(),
            Arc::new(RateLimiter::new()),
        );
        let status = worker.get_status().await.unwrap();
        assert_eq!(
            (
                status.pending_count,
                status.completed_count,
                status.failed_count,
                status.active_jobs
            ),
            (2, 0, 2, 0)
        );
        finish_enrichment(&db, 1, None).await.unwrap();
        let status = worker.get_status().await.unwrap();
        assert_eq!(
            (
                status.pending_count,
                status.completed_count,
                status.failed_count
            ),
            (2, 1, 2)
        );
    }

    #[tokio::test]
    async fn restart_requeues_only_all_in_progress() {
        let db = db().await;
        recover_interrupted_jobs(&db).await.unwrap();
        let statuses: Vec<(String, String)> =
            sqlx::query_as("SELECT service,status FROM enrichment_progress ORDER BY service")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            statuses,
            vec![
                ("all".into(), "pending".into()),
                ("spotify".into(), "completed".into())
            ]
        );
    }

    async fn start_mb_mock_server(status_line: &'static str, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn worker_waits_out_cooldown_without_falsely_completing_tracks() {
        let pool = crate::db::test_migrated_memory_pool().await;
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, enrichment_status) VALUES ('Cooldown Track', 'ZZCD00000001', 'partial') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let worker = EnrichmentWorker::new(
            pool.clone(),
            EnrichmentWorkerState::new(),
            Arc::new(RateLimiter::new()),
        );

        crate::services::musicbrainz::force_busy_cooldown_duration_for_tests(
            Duration::from_millis(120),
        );
        let started = std::time::Instant::now();
        let progressed = worker.process_next_track().await.unwrap();
        let elapsed = started.elapsed();
        crate::services::musicbrainz::clear_busy_cooldown_for_tests();

        assert!(progressed);
        assert!(
            elapsed >= Duration::from_millis(90),
            "worker must sleep until cooldown ends instead of spinning; elapsed={elapsed:?}"
        );

        // Track must NOT have been marked completed while MusicBrainz was cooling down.
        let progress_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM enrichment_progress WHERE track_id = ? AND service = 'all'",
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(progress_count, 0);
    }

    #[tokio::test]
    async fn partial_track_with_no_mb_match_is_not_reprocessed_endlessly() {
        crate::services::musicbrainz::clear_busy_cooldown_for_tests();
        crate::services::musicbrainz::clear_musicbrainz_cache();
        let pool = crate::db::test_migrated_memory_pool().await;
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, enrichment_status) VALUES ('Unmatched Partial', 'ZZNM00000001', 'partial') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let base_url = start_mb_mock_server("200 OK", r#"{"recordings":[]}"#).await;
        let worker = EnrichmentWorker::with_mb_base_url(
            pool.clone(),
            EnrichmentWorkerState::new(),
            Arc::new(RateLimiter::new()),
            base_url,
        );

        assert!(worker.process_next_track().await.unwrap());
        let (ep_status, track_status): (String, String) = sqlx::query_as(
            "SELECT ep.status, t.enrichment_status
             FROM enrichment_progress ep
             JOIN tracks t ON t.id = ep.track_id
             WHERE ep.track_id = ? AND ep.service = 'all'",
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(ep_status, "completed");
        assert_eq!(track_status, "partial");

        // Second pass must find no work instead of endlessly reprocessing the 'partial' track.
        assert!(!worker.process_next_track().await.unwrap());
    }

    #[tokio::test]
    async fn failed_track_backs_off_before_retry() {
        crate::services::musicbrainz::clear_busy_cooldown_for_tests();
        crate::services::musicbrainz::clear_musicbrainz_cache();
        let pool = crate::db::test_migrated_memory_pool().await;
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, enrichment_status) VALUES ('Transient Error Track', 'ZZER00000001', 'partial') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let base_url =
            start_mb_mock_server("500 Internal Server Error", r#"{"error":"boom"}"#).await;
        let worker = EnrichmentWorker::with_mb_base_url(
            pool.clone(),
            EnrichmentWorkerState::new(),
            Arc::new(RateLimiter::new()),
            base_url,
        );

        assert!(worker.process_next_track().await.unwrap());
        let (status, retries): (String, i64) = sqlx::query_as(
            "SELECT status, retry_count FROM enrichment_progress WHERE track_id = ? AND service = 'all'",
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(status, "failed");
        assert_eq!(retries, 1);

        // Immediately afterwards, backoff (5 min for retry_count=1) prevents hot re-selection.
        assert!(!worker.process_next_track().await.unwrap());
    }

    #[tokio::test]
    async fn worker_prioritizes_downloaded_tracks_missing_mbid_over_undownloaded_catalog() {
        crate::services::musicbrainz::clear_busy_cooldown_for_tests();
        crate::services::musicbrainz::clear_musicbrainz_cache();
        let pool = crate::db::test_migrated_memory_pool().await;

        let catalog_only_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, enrichment_status) VALUES ('Catalog Track', 'ZZPR00000001', 'partial') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let downloaded_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, enrichment_status) VALUES ('Downloaded Track', 'ZZPR00000002', 'partial') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, '/tmp/nonexistent-test.flac', 'FLAC')",
        )
        .bind(downloaded_id)
        .execute(&pool)
        .await
        .unwrap();

        let worker = EnrichmentWorker::new(
            pool.clone(),
            EnrichmentWorkerState::new(),
            Arc::new(RateLimiter::new()),
        );
        let next = worker.fetch_next_candidate().await.unwrap().unwrap();
        assert_eq!(
            next.0, downloaded_id,
            "downloaded track (id={downloaded_id}) must be enriched before catalog-only track (id={catalog_only_id})"
        );
    }
}
