//! Scrobbling orchestrator and SQLite offline retry queue for Last.fm and ListenBrainz.
//!
//! Responsibilities:
//! - Enqueue completed listens into `scrobble_queue` (deduplicated by `(listen_session_id, provider)`).
//! - Send best-effort now-playing updates without queueing on failure.
//! - Flush queued scrobbles asynchronously with exponential backoff.
//! - Cap Last.fm batch sizes to 50 scrobbles per request.
//! - Pause retries on Last.fm error code 9 or ListenBrainz HTTP 401 until the user re-authenticates.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use syncify_core_domain::metadata::{is_placeholder_artist, is_placeholder_title};
use tokio::sync::Mutex;

use crate::services::lastfm::{
    LastFmClient, LastFmError, LastFmNowPlayingTrack, LastFmScrobbleItem, LASTFM_MAX_BATCH_SIZE,
};
use crate::services::listenbrainz::{
    ListenBrainzClient, ListenBrainzError, ListenBrainzListen, ListenBrainzTrackMetadata,
};
use crate::services::playback_promotion::PromotionOutcome;
use crate::services::streaming::StreamTarget;
use crate::DbPool;

pub const SETTING_LASTFM_API_KEY: &str = "lastfm_api_key";
pub const SETTING_LASTFM_API_SECRET: &str = "lastfm_api_secret";
pub const SETTING_LASTFM_SESSION_KEY: &str = "lastfm_session_key";
pub const SETTING_LASTFM_USERNAME: &str = "lastfm_username";
pub const SETTING_SCROBBLE_LASTFM_ENABLED: &str = "scrobble_lastfm_enabled";
pub const SETTING_SCROBBLE_LASTFM_AUTH_PAUSED: &str = "scrobble_lastfm_auth_paused";

pub const SETTING_LISTENBRAINZ_USER_TOKEN: &str = "listenbrainz_user_token";
pub const SETTING_LISTENBRAINZ_USERNAME: &str = "listenbrainz_username";
pub const SETTING_SCROBBLE_LISTENBRAINZ_ENABLED: &str = "scrobble_listenbrainz_enabled";
pub const SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED: &str = "scrobble_listenbrainz_auth_paused";

const LISTENBRAINZ_MAX_BATCH_SIZE: usize = 50;
const BASE_BACKOFF_SECS: i64 = 30;
const MAX_BACKOFF_SECS: i64 = 3600;

/// Supported scrobble providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrobbleProvider {
    LastFm,
    ListenBrainz,
}

impl ScrobbleProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LastFm => "lastfm",
            Self::ListenBrainz => "listenbrainz",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lastfm" | "last.fm" => Some(Self::LastFm),
            "listenbrainz" | "lb" => Some(Self::ListenBrainz),
            _ => None,
        }
    }

    pub fn auth_paused_setting_key(self) -> &'static str {
        match self {
            Self::LastFm => SETTING_SCROBBLE_LASTFM_AUTH_PAUSED,
            Self::ListenBrainz => SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED,
        }
    }
}

/// Resolved metadata ready for scrobbling / now-playing submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrobbleTrackMetadata {
    pub track_id: Option<i64>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub duration_sec: Option<u32>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<u32>,
    pub isrc: Option<String>,
    pub musicbrainz_id: Option<String>,
}

/// Summary of a single queue flush pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlushReport {
    pub lastfm_sent: usize,
    pub lastfm_deferred: usize,
    pub lastfm_failed: usize,
    pub lastfm_auth_paused: bool,
    pub listenbrainz_sent: usize,
    pub listenbrainz_deferred: usize,
    pub listenbrainz_failed: usize,
    pub listenbrainz_auth_paused: bool,
}

impl FlushReport {
    pub fn total_sent(&self) -> usize {
        self.lastfm_sent + self.listenbrainz_sent
    }
}

/// Decrypted runtime scrobbler configuration loaded from SQLite `settings`.
#[derive(Debug, Clone, Default)]
pub struct ScrobbleConfig {
    pub lastfm_enabled: bool,
    pub lastfm_auth_paused: bool,
    pub lastfm_api_key: Option<String>,
    pub lastfm_api_secret: Option<String>,
    pub lastfm_session_key: Option<String>,
    pub listenbrainz_enabled: bool,
    pub listenbrainz_auth_paused: bool,
    pub listenbrainz_user_token: Option<String>,
}

impl ScrobbleConfig {
    pub fn lastfm_ready(&self) -> bool {
        self.lastfm_enabled
            && self
                .lastfm_api_key
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            && self
                .lastfm_api_secret
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            && self
                .lastfm_session_key
                .as_deref()
                .is_some_and(|s| !s.is_empty())
    }

    pub fn listenbrainz_ready(&self) -> bool {
        self.listenbrainz_enabled
            && self
                .listenbrainz_user_token
                .as_deref()
                .is_some_and(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct QueuedScrobbleRow {
    id: i64,
    artist: String,
    track_title: String,
    album: Option<String>,
    album_artist: Option<String>,
    duration_sec: Option<i64>,
    track_number: Option<i64>,
    isrc: Option<String>,
    musicbrainz_id: Option<String>,
    listened_at: i64,
    attempts: i64,
}

fn flush_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Compute exponential backoff delay in seconds: 30s, 60s, 120s, ... capped at 3600s.
pub fn compute_backoff_secs(attempts: u32) -> i64 {
    if attempts == 0 {
        return 0;
    }
    let shift = (attempts - 1).min(7);
    (BASE_BACKOFF_SECS << shift).min(MAX_BACKOFF_SECS)
}

fn parse_bool_setting(value: Option<&String>) -> bool {
    value
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
        .unwrap_or(false)
}

fn decrypt_optional_setting(map: &HashMap<String, String>, key: &str) -> Option<String> {
    let raw = map.get(key)?.trim();
    if raw.is_empty() {
        return None;
    }
    match crate::crypto::decrypt(raw) {
        Ok(plain) => {
            let trimmed = plain.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        Err(e) => {
            tracing::warn!(key = %key, "scrobbler: failed to decrypt setting: {}", e);
            None
        }
    }
}

/// Load decrypted scrobbler configuration from the `settings` table.
pub async fn load_scrobble_config(db: &DbPool) -> Result<ScrobbleConfig, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key IN (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(SETTING_LASTFM_API_KEY)
            .bind(SETTING_LASTFM_API_SECRET)
            .bind(SETTING_LASTFM_SESSION_KEY)
            .bind(SETTING_SCROBBLE_LASTFM_ENABLED)
            .bind(SETTING_SCROBBLE_LASTFM_AUTH_PAUSED)
            .bind(SETTING_LISTENBRAINZ_USER_TOKEN)
            .bind(SETTING_SCROBBLE_LISTENBRAINZ_ENABLED)
            .bind(SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load scrobble settings: {}", e))?;

    let map: HashMap<String, String> = rows.into_iter().collect();

    let lastfm_api_key = map
        .get(SETTING_LASTFM_API_KEY)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("LASTFM_API_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    Ok(ScrobbleConfig {
        lastfm_enabled: parse_bool_setting(map.get(SETTING_SCROBBLE_LASTFM_ENABLED)),
        lastfm_auth_paused: parse_bool_setting(map.get(SETTING_SCROBBLE_LASTFM_AUTH_PAUSED)),
        lastfm_api_key,
        lastfm_api_secret: decrypt_optional_setting(&map, SETTING_LASTFM_API_SECRET),
        lastfm_session_key: decrypt_optional_setting(&map, SETTING_LASTFM_SESSION_KEY),
        listenbrainz_enabled: parse_bool_setting(map.get(SETTING_SCROBBLE_LISTENBRAINZ_ENABLED)),
        listenbrainz_auth_paused: parse_bool_setting(
            map.get(SETTING_SCROBBLE_LISTENBRAINZ_AUTH_PAUSED),
        ),
        listenbrainz_user_token: decrypt_optional_setting(&map, SETTING_LISTENBRAINZ_USER_TOKEN),
    })
}

/// Resolve track metadata from the library DB, returning `None` if artist or title is missing
/// or is a placeholder.
pub async fn resolve_track_metadata(
    db: &DbPool,
    track_id: i64,
) -> Result<Option<ScrobbleTrackMetadata>, String> {
    if track_id <= 0 {
        return Ok(None);
    }
    let meta = crate::commands::library::fetch_track_metadata(db, track_id).await?;
    let title = meta.title.trim().to_string();
    let artist = meta
        .artist_name
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    if title.is_empty()
        || artist.is_empty()
        || is_placeholder_title(&title)
        || is_placeholder_artist(&artist)
    {
        return Ok(None);
    }

    let duration_ms = meta.duration_ms.filter(|&d| d > 0);
    let duration_sec = duration_ms.map(|d| (d / 1000) as u32).filter(|&d| d > 0);
    let track_number = meta.track_number.filter(|&n| n > 0).map(|n| n as u32);

    Ok(Some(ScrobbleTrackMetadata {
        track_id: Some(track_id),
        artist,
        title,
        album: meta
            .album_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        album_artist: meta
            .album_artist
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        duration_sec,
        duration_ms,
        track_number,
        isrc: meta
            .isrc
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        musicbrainz_id: meta
            .musicbrainz_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    }))
}

/// Pause retries for a provider after an invalid session (Last.fm code 9) or HTTP 401
/// (ListenBrainz) until the user re-authenticates.
pub async fn pause_provider_auth(
    db: &DbPool,
    provider: ScrobbleProvider,
    reason: &str,
) -> Result<(), String> {
    let bounded_reason: String = reason.chars().take(500).collect();
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, 'true', datetime('now'))",
    )
    .bind(provider.auth_paused_setting_key())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist auth_paused for {}: {}", provider.as_str(), e))?;

    sqlx::query(
        "UPDATE scrobble_queue \
         SET status = 'auth_paused', last_error = ?, updated_at = datetime('now') \
         WHERE provider = ? AND status = 'pending'",
    )
    .bind(&bounded_reason)
    .bind(provider.as_str())
    .execute(db)
    .await
    .map_err(|e| {
        format!(
            "Failed to pause scrobble_queue for {}: {}",
            provider.as_str(),
            e
        )
    })?;

    tracing::warn!(
        provider = provider.as_str(),
        reason = %bounded_reason,
        "scrobbler: paused retries until user re-authenticates"
    );
    Ok(())
}

/// Clear the auth-paused state for a provider after re-authentication and re-arm any
/// `auth_paused` queue rows so they flush immediately.
pub async fn resume_provider_auth(db: &DbPool, provider: ScrobbleProvider) -> Result<u64, String> {
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, 'false', datetime('now'))",
    )
    .bind(provider.auth_paused_setting_key())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to clear auth_paused for {}: {}", provider.as_str(), e))?;

    let now = now_unix_secs();
    let res = sqlx::query(
        "UPDATE scrobble_queue \
         SET status = 'pending', attempts = 0, next_retry_at = ?, last_error = NULL, updated_at = datetime('now') \
         WHERE provider = ? AND status = 'auth_paused'",
    )
    .bind(now)
    .bind(provider.as_str())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to resume scrobble_queue for {}: {}", provider.as_str(), e))?;

    Ok(res.rows_affected())
}

/// Enqueue a scrobble into `scrobble_queue` for every enabled & configured provider.
/// Deduplicates idempotently on `(listen_session_id, provider)`.
pub async fn enqueue_scrobble_for_track(
    db: &DbPool,
    track_id: i64,
    listen_session_id: &str,
    listened_at: i64,
) -> Result<usize, String> {
    let session_id = listen_session_id.trim();
    if session_id.is_empty() {
        return Ok(0);
    }

    let config = load_scrobble_config(db).await?;
    let mut providers: Vec<(ScrobbleProvider, bool)> = Vec::new();
    if config.lastfm_ready() {
        providers.push((ScrobbleProvider::LastFm, config.lastfm_auth_paused));
    }
    if config.listenbrainz_ready() {
        providers.push((
            ScrobbleProvider::ListenBrainz,
            config.listenbrainz_auth_paused,
        ));
    }
    if providers.is_empty() {
        return Ok(0);
    }

    let Some(meta) = resolve_track_metadata(db, track_id).await? else {
        tracing::debug!(
            track_id,
            "scrobbler: skipping scrobble due to missing or placeholder metadata"
        );
        return Ok(0);
    };

    let now = now_unix_secs();
    let mut inserted = 0usize;
    for (provider, auth_paused) in providers {
        let status = if auth_paused {
            "auth_paused"
        } else {
            "pending"
        };
        let res = sqlx::query(
            "INSERT OR IGNORE INTO scrobble_queue ( \
                listen_session_id, provider, track_id, artist, track_title, album, album_artist, \
                duration_sec, track_number, isrc, musicbrainz_id, listened_at, status, attempts, \
                next_retry_at \
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
        )
        .bind(session_id)
        .bind(provider.as_str())
        .bind(meta.track_id)
        .bind(&meta.artist)
        .bind(&meta.title)
        .bind(&meta.album)
        .bind(&meta.album_artist)
        .bind(meta.duration_sec.map(i64::from))
        .bind(meta.track_number.map(i64::from))
        .bind(&meta.isrc)
        .bind(&meta.musicbrainz_id)
        .bind(listened_at)
        .bind(status)
        .bind(now.min(listened_at))
        .execute(db)
        .await
        .map_err(|e| format!("Failed to enqueue scrobble: {}", e))?;

        inserted += res.rows_affected() as usize;
    }

    Ok(inserted)
}

/// Handle a `PromotionOutcome` produced by `perform_apply_listen_credit`.
///
/// Only enqueues and flushes when the listen was counted (`counted == true`) for
/// `Promoted` or `AlreadyLibrary`. Skips `StillEphemeral` and `counted == false`.
pub async fn handle_listen_credit_outcome(
    db: &DbPool,
    outcome: &PromotionOutcome,
    listen_session_id: &str,
) {
    let track_id = match outcome {
        PromotionOutcome::Promoted {
            track_id,
            counted: true,
        }
        | PromotionOutcome::AlreadyLibrary {
            track_id,
            counted: true,
        } => *track_id,
        PromotionOutcome::Promoted { counted: false, .. }
        | PromotionOutcome::AlreadyLibrary { counted: false, .. }
        | PromotionOutcome::StillEphemeral { .. } => return,
    };

    let listened_at = now_unix_secs();
    match enqueue_scrobble_for_track(db, track_id, listen_session_id, listened_at).await {
        Ok(0) => {}
        Ok(enqueued) => {
            tracing::debug!(
                track_id,
                enqueued,
                listen_session_id = %listen_session_id,
                "scrobbler: enqueued listen credit"
            );
            if let Err(err) = flush_scrobble_queue(db).await {
                tracing::warn!("scrobbler: background flush failed: {}", err);
            }
        }
        Err(err) => {
            tracing::warn!(
                track_id,
                "scrobbler: failed to enqueue listen credit: {}",
                err
            );
        }
    }
}

/// Best-effort now-playing dispatch for a playback target.
///
/// Drops failures without queueing them, and skips unresolved ephemeral items.
pub async fn send_now_playing_for_target(db: &DbPool, target: &StreamTarget) {
    send_now_playing_for_target_with_endpoints(db, target, None, None).await;
}

/// Testable variant of [`send_now_playing_for_target`] allowing custom base URLs.
pub async fn send_now_playing_for_target_with_endpoints(
    db: &DbPool,
    target: &StreamTarget,
    lastfm_base_url: Option<&str>,
    listenbrainz_base_url: Option<&str>,
) {
    let track_id = match target {
        StreamTarget::Library(id) => *id,
        StreamTarget::Provider(item) => {
            let resolved: Result<Option<Option<i64>>, sqlx::Error> = sqlx::query_scalar(
                "SELECT track_id FROM player_queue_entries WHERE entry_id = ? LIMIT 1",
            )
            .bind(&item.entry_id)
            .fetch_optional(db)
            .await;
            match resolved {
                Ok(Some(Some(id))) if id > 0 => id,
                _ => return,
            }
        }
    };

    let config = match load_scrobble_config(db).await {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!("scrobbler: failed to load config for now-playing: {}", err);
            return;
        }
    };

    let send_lastfm = config.lastfm_ready() && !config.lastfm_auth_paused;
    let send_lb = config.listenbrainz_ready() && !config.listenbrainz_auth_paused;
    if !send_lastfm && !send_lb {
        return;
    }

    let meta = match resolve_track_metadata(db, track_id).await {
        Ok(Some(m)) => m,
        Ok(None) => return,
        Err(err) => {
            tracing::debug!(
                track_id,
                "scrobbler: could not resolve metadata for now-playing: {}",
                err
            );
            return;
        }
    };

    if send_lastfm {
        if let (Some(api_key), Some(api_secret), Some(session_key)) = (
            config.lastfm_api_key.clone(),
            config.lastfm_api_secret.clone(),
            config.lastfm_session_key.clone(),
        ) {
            let mut client =
                LastFmClient::with_credentials(api_key, Some(api_secret), Some(session_key));
            if let Some(base) = lastfm_base_url {
                client = client.with_base_url(base);
            }
            let payload = LastFmNowPlayingTrack {
                artist: meta.artist.clone(),
                track: meta.title.clone(),
                album: meta.album.clone(),
                album_artist: meta.album_artist.clone(),
                duration_sec: meta.duration_sec,
                track_number: meta.track_number,
            };
            if let Err(err) = client.update_now_playing(&payload).await {
                if err.is_invalid_session() {
                    if let Err(pause_err) =
                        pause_provider_auth(db, ScrobbleProvider::LastFm, &err.to_string()).await
                    {
                        tracing::warn!("scrobbler: failed to pause Last.fm auth: {}", pause_err);
                    }
                } else {
                    tracing::debug!("scrobbler: Last.fm now-playing skipped: {}", err);
                }
            }
        }
    }

    if send_lb {
        if let Some(token) = config.listenbrainz_user_token.clone() {
            let mut client = ListenBrainzClient::new(token);
            if let Some(base) = listenbrainz_base_url {
                client = client.with_base_url(base);
            }
            let payload = ListenBrainzTrackMetadata {
                artist_name: meta.artist.clone(),
                track_name: meta.title.clone(),
                release_name: meta.album.clone(),
                duration_ms: meta.duration_ms,
                tracknumber: meta.track_number,
                isrc: meta.isrc.clone(),
                recording_mbid: meta.musicbrainz_id.clone(),
            };
            if let Err(err) = client.submit_playing_now(&payload).await {
                if err.is_unauthorized() {
                    if let Err(pause_err) =
                        pause_provider_auth(db, ScrobbleProvider::ListenBrainz, &err.to_string())
                            .await
                    {
                        tracing::warn!(
                            "scrobbler: failed to pause ListenBrainz auth: {}",
                            pause_err
                        );
                    }
                } else {
                    tracing::debug!("scrobbler: ListenBrainz playing_now skipped: {}", err);
                }
            }
        }
    }
}

/// Flush all due pending scrobbles in `scrobble_queue` to enabled providers.
/// Serialized process-wide so concurrent calls do not double-send the same batch.
pub async fn flush_scrobble_queue(db: &DbPool) -> Result<FlushReport, String> {
    let _guard = flush_lock().lock().await;
    flush_scrobble_queue_with_endpoints(db, now_unix_secs(), None, None).await
}

/// Testable flush pass accepting an explicit timestamp and optional mock base URLs.
pub async fn flush_scrobble_queue_with_endpoints(
    db: &DbPool,
    now_ts: i64,
    lastfm_base_url: Option<&str>,
    listenbrainz_base_url: Option<&str>,
) -> Result<FlushReport, String> {
    let config = load_scrobble_config(db).await?;
    let flush_started = std::time::Instant::now();
    let mut report = FlushReport::default();

    if config.lastfm_ready() && !config.lastfm_auth_paused {
        if let (Some(api_key), Some(api_secret), Some(session_key)) = (
            config.lastfm_api_key.clone(),
            config.lastfm_api_secret.clone(),
            config.lastfm_session_key.clone(),
        ) {
            let mut client =
                LastFmClient::with_credentials(api_key, Some(api_secret), Some(session_key));
            if let Some(base) = lastfm_base_url {
                client = client.with_base_url(base);
            }
            flush_lastfm_queue(db, &client, &config, now_ts, flush_started, &mut report).await?;
        }
    }

    if config.listenbrainz_ready() && !config.listenbrainz_auth_paused {
        if let Some(token) = config.listenbrainz_user_token.clone() {
            let mut client = ListenBrainzClient::new(token);
            if let Some(base) = listenbrainz_base_url {
                client = client.with_base_url(base);
            }
            flush_listenbrainz_queue(db, &client, &config, now_ts, flush_started, &mut report)
                .await?;
        }
    }

    Ok(report)
}

async fn fetch_due_batch(
    db: &DbPool,
    provider: ScrobbleProvider,
    now_ts: i64,
    limit: usize,
) -> Result<Vec<QueuedScrobbleRow>, String> {
    sqlx::query_as::<_, QueuedScrobbleRow>(
        "SELECT id, artist, track_title, album, album_artist, duration_sec, track_number, \
                isrc, musicbrainz_id, listened_at, attempts \
         FROM scrobble_queue \
         WHERE provider = ? AND status = 'pending' AND next_retry_at <= ? \
         ORDER BY listened_at ASC, id ASC \
         LIMIT ?",
    )
    .bind(provider.as_str())
    .bind(now_ts)
    .bind(limit as i64)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to fetch due scrobble batch: {}", e))
}

async fn delete_queue_rows(db: &DbPool, ids: &[i64]) -> Result<(), String> {
    for id in ids {
        sqlx::query("DELETE FROM scrobble_queue WHERE id = ?")
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to delete sent scrobble {}: {}", id, e))?;
    }
    Ok(())
}

async fn defer_queue_rows(
    db: &DbPool,
    rows: &[QueuedScrobbleRow],
    now_ts: i64,
    error_msg: &str,
) -> Result<(), String> {
    let bounded: String = error_msg.chars().take(500).collect();
    for row in rows {
        let next_attempts = (row.attempts.max(0) as u32).saturating_add(1);
        let next_retry_at = now_ts + compute_backoff_secs(next_attempts);
        sqlx::query(
            "UPDATE scrobble_queue \
             SET attempts = ?, next_retry_at = ?, last_error = ?, updated_at = datetime('now') \
             WHERE id = ?",
        )
        .bind(i64::from(next_attempts))
        .bind(next_retry_at)
        .bind(&bounded)
        .bind(row.id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to defer scrobble {}: {}", row.id, e))?;
    }
    Ok(())
}

async fn fail_queue_rows(db: &DbPool, ids: &[i64], error_msg: &str) -> Result<(), String> {
    let bounded: String = error_msg.chars().take(500).collect();
    for id in ids {
        sqlx::query(
            "UPDATE scrobble_queue \
             SET status = 'failed', last_error = ?, updated_at = datetime('now') \
             WHERE id = ?",
        )
        .bind(&bounded)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to mark scrobble {} failed: {}", id, e))?;
    }
    Ok(())
}

async fn flush_lastfm_queue(
    db: &DbPool,
    client: &LastFmClient,
    initial_config: &ScrobbleConfig,
    now_ts: i64,
    flush_started: std::time::Instant,
    report: &mut FlushReport,
) -> Result<(), String> {
    let mut first_batch = true;
    loop {
        if !first_batch {
            let latest = load_scrobble_config(db).await?;
            if !latest.lastfm_ready()
                || latest.lastfm_auth_paused
                || latest.lastfm_api_key != initial_config.lastfm_api_key
                || latest.lastfm_api_secret != initial_config.lastfm_api_secret
                || latest.lastfm_session_key != initial_config.lastfm_session_key
            {
                break;
            }
        }
        first_batch = false;
        let batch =
            fetch_due_batch(db, ScrobbleProvider::LastFm, now_ts, LASTFM_MAX_BATCH_SIZE).await?;
        if batch.is_empty() {
            break;
        }
        let ids: Vec<i64> = batch.iter().map(|r| r.id).collect();
        let items: Vec<LastFmScrobbleItem> = batch
            .iter()
            .map(|r| LastFmScrobbleItem {
                artist: r.artist.clone(),
                track: r.track_title.clone(),
                timestamp: r.listened_at,
                album: r.album.clone(),
                album_artist: r.album_artist.clone(),
                duration_sec: r.duration_sec.filter(|&d| d > 0).map(|d| d as u32),
                track_number: r.track_number.filter(|&n| n > 0).map(|n| n as u32),
            })
            .collect();

        match client.scrobble(&items).await {
            Ok(_) => {
                delete_queue_rows(db, &ids).await?;
                report.lastfm_sent += batch.len();
            }
            Err(LastFmError::InvalidSession(msg)) => {
                pause_provider_auth(db, ScrobbleProvider::LastFm, &msg).await?;
                report.lastfm_auth_paused = true;
                break;
            }
            Err(err @ LastFmError::Retryable(_)) | Err(err @ LastFmError::AuthError { .. }) => {
                let failed_at = now_ts + flush_started.elapsed().as_secs() as i64;
                defer_queue_rows(db, &batch, failed_at, &err.to_string()).await?;
                report.lastfm_deferred += batch.len();
                break;
            }
            Err(err @ LastFmError::Permanent { .. }) => {
                fail_queue_rows(db, &ids, &err.to_string()).await?;
                report.lastfm_failed += batch.len();
                break;
            }
        }
    }
    Ok(())
}

async fn flush_listenbrainz_queue(
    db: &DbPool,
    client: &ListenBrainzClient,
    initial_config: &ScrobbleConfig,
    now_ts: i64,
    flush_started: std::time::Instant,
    report: &mut FlushReport,
) -> Result<(), String> {
    let mut first_batch = true;
    loop {
        if !first_batch {
            let latest = load_scrobble_config(db).await?;
            if !latest.listenbrainz_ready()
                || latest.listenbrainz_auth_paused
                || latest.listenbrainz_user_token != initial_config.listenbrainz_user_token
            {
                break;
            }
        }
        first_batch = false;
        let batch = fetch_due_batch(
            db,
            ScrobbleProvider::ListenBrainz,
            now_ts,
            LISTENBRAINZ_MAX_BATCH_SIZE,
        )
        .await?;
        if batch.is_empty() {
            break;
        }
        let ids: Vec<i64> = batch.iter().map(|r| r.id).collect();
        let listens: Vec<ListenBrainzListen> = batch
            .iter()
            .map(|r| ListenBrainzListen {
                listened_at: r.listened_at,
                track_metadata: ListenBrainzTrackMetadata {
                    artist_name: r.artist.clone(),
                    track_name: r.track_title.clone(),
                    release_name: r.album.clone(),
                    duration_ms: r.duration_sec.filter(|&d| d > 0).map(|d| d * 1000),
                    tracknumber: r.track_number.filter(|&n| n > 0).map(|n| n as u32),
                    isrc: r.isrc.clone(),
                    recording_mbid: r.musicbrainz_id.clone(),
                },
            })
            .collect();

        let result = if listens.len() == 1 {
            client.submit_single(&listens[0]).await
        } else {
            client.submit_import(&listens).await
        };

        match result {
            Ok(()) => {
                delete_queue_rows(db, &ids).await?;
                report.listenbrainz_sent += batch.len();
            }
            Err(ListenBrainzError::Unauthorized(msg)) => {
                pause_provider_auth(db, ScrobbleProvider::ListenBrainz, &msg).await?;
                report.listenbrainz_auth_paused = true;
                break;
            }
            Err(err @ ListenBrainzError::Retryable(_)) => {
                let failed_at = now_ts + flush_started.elapsed().as_secs() as i64;
                defer_queue_rows(db, &batch, failed_at, &err.to_string()).await?;
                report.listenbrainz_deferred += batch.len();
                break;
            }
            Err(err @ ListenBrainzError::Permanent(_)) => {
                fail_queue_rows(db, &ids, &err.to_string()).await?;
                report.listenbrainz_failed += batch.len();
                break;
            }
        }
    }
    Ok(())
}

/// Flush all due pending scrobbles in `scrobble_queue` for a single provider.
/// Serialized process-wide so concurrent calls do not double-send the same batch.
pub async fn flush_provider_scrobble_queue(
    db: &DbPool,
    provider: ScrobbleProvider,
) -> Result<FlushReport, String> {
    let _guard = flush_lock().lock().await;
    flush_provider_scrobble_queue_with_endpoints(db, provider, now_unix_secs(), None).await
}

/// Testable single-provider flush pass accepting an explicit timestamp and optional mock base URL.
pub async fn flush_provider_scrobble_queue_with_endpoints(
    db: &DbPool,
    provider: ScrobbleProvider,
    now_ts: i64,
    base_url: Option<&str>,
) -> Result<FlushReport, String> {
    let config = load_scrobble_config(db).await?;
    let flush_started = std::time::Instant::now();
    let mut report = FlushReport::default();

    match provider {
        ScrobbleProvider::LastFm => {
            if config.lastfm_ready() && !config.lastfm_auth_paused {
                if let (Some(api_key), Some(api_secret), Some(session_key)) = (
                    config.lastfm_api_key.clone(),
                    config.lastfm_api_secret.clone(),
                    config.lastfm_session_key.clone(),
                ) {
                    let mut client = LastFmClient::with_credentials(
                        api_key,
                        Some(api_secret),
                        Some(session_key),
                    );
                    if let Some(base) = base_url {
                        client = client.with_base_url(base);
                    }
                    flush_lastfm_queue(db, &client, &config, now_ts, flush_started, &mut report)
                        .await?;
                }
            }
        }
        ScrobbleProvider::ListenBrainz => {
            if config.listenbrainz_ready() && !config.listenbrainz_auth_paused {
                if let Some(token) = config.listenbrainz_user_token.clone() {
                    let mut client = ListenBrainzClient::new(token);
                    if let Some(base) = base_url {
                        client = client.with_base_url(base);
                    }
                    flush_listenbrainz_queue(
                        db,
                        &client,
                        &config,
                        now_ts,
                        flush_started,
                        &mut report,
                    )
                    .await?;
                }
            }
        }
    }

    Ok(report)
}

/// Re-arm backoff-deferred `pending` rows for a provider so a manual retry flushes them immediately.
pub async fn rearm_pending_scrobbles(
    db: &DbPool,
    provider: ScrobbleProvider,
    now_ts: i64,
) -> Result<u64, String> {
    let res = sqlx::query(
        "UPDATE scrobble_queue \
         SET next_retry_at = ?, updated_at = datetime('now') \
         WHERE provider = ? AND status = 'pending' AND next_retry_at > ?",
    )
    .bind(now_ts)
    .bind(provider.as_str())
    .bind(now_ts)
    .execute(db)
    .await
    .map_err(|e| {
        format!(
            "Failed to re-arm pending scrobbles for {}: {}",
            provider.as_str(),
            e
        )
    })?;
    Ok(res.rows_affected())
}

/// Delete all queued scrobbles for a provider.
pub async fn clear_queued_scrobbles(
    db: &DbPool,
    provider: ScrobbleProvider,
) -> Result<u64, String> {
    let res = sqlx::query("DELETE FROM scrobble_queue WHERE provider = ?")
        .bind(provider.as_str())
        .execute(db)
        .await
        .map_err(|e| {
            format!(
                "Failed to clear queued scrobbles for {}: {}",
                provider.as_str(),
                e
            )
        })?;
    Ok(res.rows_affected())
}

/// Count pending (or auth-paused) rows in `scrobble_queue` for a provider.
pub async fn count_queued_scrobbles(
    db: &DbPool,
    provider: ScrobbleProvider,
) -> Result<i64, String> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM scrobble_queue WHERE provider = ? AND status IN ('pending', 'auth_paused')",
    )
    .bind(provider.as_str())
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to count queued scrobbles: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_doubles_and_caps_at_one_hour() {
        assert_eq!(compute_backoff_secs(0), 0);
        assert_eq!(compute_backoff_secs(1), 30);
        assert_eq!(compute_backoff_secs(2), 60);
        assert_eq!(compute_backoff_secs(3), 120);
        assert_eq!(compute_backoff_secs(4), 240);
        assert_eq!(compute_backoff_secs(5), 480);
        assert_eq!(compute_backoff_secs(6), 960);
        assert_eq!(compute_backoff_secs(7), 1920);
        assert_eq!(compute_backoff_secs(8), 3600);
        assert_eq!(compute_backoff_secs(20), 3600);
    }
}
