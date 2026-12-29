-- Migration 0173: Composite covering index on migration_items(job_id, kind, source_track_id, source_playlist_id)
-- so startup snapshot preinsertion and identity lookups avoid quadratic scans on idx_migration_items_job_kind.
CREATE INDEX IF NOT EXISTS idx_migration_items_job_kind_source
    ON migration_items(job_id, kind, source_track_id, source_playlist_id);
