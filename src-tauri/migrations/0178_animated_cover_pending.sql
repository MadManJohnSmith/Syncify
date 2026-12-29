-- Migration 0178: Durable queue of albums whose animated cover lookup failed
-- transiently (e.g. HTTP 429/5xx/timeout) so a background retry worker can
-- complete sidecars and embed the animated cover into downloaded FLACs later.
CREATE TABLE IF NOT EXISTS animated_cover_pending (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    artist TEXT NOT NULL,
    album TEXT NOT NULL,
    retry_count INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    next_retry_at TEXT NOT NULL DEFAULT (datetime('now')),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(artist COLLATE NOCASE, album COLLATE NOCASE)
);

CREATE INDEX IF NOT EXISTS idx_animated_cover_pending_next_retry
    ON animated_cover_pending(next_retry_at);
