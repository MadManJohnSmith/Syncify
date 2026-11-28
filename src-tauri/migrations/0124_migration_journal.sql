-- Migration 0124 (M07a, issue #425): journal of what a migration job writes
-- on the destination, and the per-item outcome of undoing it.
--
-- migration_items records the source side of a job (one row per source
-- track/album/artist) and its terminal status; it cannot say which
-- destination objects the job itself brought into being. Undo needs exactly
-- that: one row per destination object the job touched, with the account it
-- was written to and whether it was already there before the job.
--
-- collection: the destination collection the object lives in.
--   'tracks' | 'albums' | 'artists'  favorites/follows of the account;
--   'playlists'                      a destination playlist;
--   'playlist_tracks'                one track inside a destination playlist
--                                    (container_id is that playlist's id).
-- container_id: '' outside playlist_tracks. NOT NULL so the idempotency key
--   below holds: SQLite treats two NULLs as distinct in a UNIQUE constraint.
-- preexisting: 1 the object was already on the destination before the job;
--   0 the job created it; NULL the job cannot tell (a track appended to a
--   playlist that existed before the job, whose prior membership was never
--   read). Undo only ever touches preexisting = 0.
-- state: 'active' as recorded by the job; 'undone' removed by an undo;
--   'undo_failed' the provider rejected the removal (undo_error says why);
--   'undo_unsupported' the provider cannot remove this kind of object.
--
-- Idempotency is (job_id, collection, container_id, destination_id): a resume
-- or retry that sees the same object again keeps the first observation, so a
-- track the job created and later meets a second time (same track in two
-- source playlists) stays 'created', and one first seen as preexisting is
-- never promoted to undoable.
--
-- Accounts: destination_account_id is the account the write went to. Account
-- removal keeps the journal (ON DELETE SET NULL, the 0090 rule); undo refuses
-- entries whose account is gone instead of guessing another one.

CREATE TABLE IF NOT EXISTS migration_journal (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id TEXT NOT NULL REFERENCES migration_jobs(id) ON DELETE CASCADE,
    item_id INTEGER REFERENCES migration_items(id) ON DELETE SET NULL,
    destination_service TEXT NOT NULL,
    destination_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    collection TEXT NOT NULL CHECK (
        collection IN ('tracks', 'albums', 'artists', 'playlists', 'playlist_tracks')
    ),
    container_id TEXT NOT NULL DEFAULT '',
    destination_id TEXT NOT NULL CHECK (destination_id <> ''),
    preexisting INTEGER CHECK (preexisting IN (0, 1)),
    state TEXT NOT NULL DEFAULT 'active' CHECK (
        state IN ('active', 'undone', 'undo_failed', 'undo_unsupported')
    ),
    undo_error TEXT,
    undo_attempted_at DATETIME,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK ((collection = 'playlist_tracks') = (container_id <> '')),
    UNIQUE (job_id, collection, container_id, destination_id)
);

-- Undo and its failure report read one job at a time, filtered by state.
CREATE INDEX IF NOT EXISTS idx_migration_journal_job_state
    ON migration_journal(job_id, state);
