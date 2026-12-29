-- Migration 0169: Offline scrobble retry queue for Last.fm and ListenBrainz.
-- Deduplicates per (listen_session_id, provider) so repeated credit ticks
-- never enqueue duplicate scrobbles.

CREATE TABLE IF NOT EXISTS scrobble_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    listen_session_id TEXT NOT NULL,
    provider TEXT NOT NULL CHECK(provider IN ('lastfm', 'listenbrainz')),
    track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
    artist TEXT NOT NULL,
    track_title TEXT NOT NULL,
    album TEXT,
    album_artist TEXT,
    duration_sec INTEGER,
    track_number INTEGER,
    isrc TEXT,
    musicbrainz_id TEXT,
    listened_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending', 'auth_paused', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    next_retry_at INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(listen_session_id, provider)
);

CREATE INDEX IF NOT EXISTS idx_scrobble_queue_status_retry
    ON scrobble_queue(status, provider, next_retry_at, listened_at);
