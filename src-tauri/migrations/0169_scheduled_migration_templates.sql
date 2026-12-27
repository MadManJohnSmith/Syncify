-- Migration 0169: Extend migration_templates with optional recurring add-only playlist sync schedule.
-- Existing manual presets remain valid with schedule_enabled = 0 by default.

ALTER TABLE migration_templates ADD COLUMN schedule_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE migration_templates ADD COLUMN schedule_interval_hours INTEGER;
ALTER TABLE migration_templates ADD COLUMN source_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL;
ALTER TABLE migration_templates ADD COLUMN destination_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL;
ALTER TABLE migration_templates ADD COLUMN playlist_ids TEXT;
ALTER TABLE migration_templates ADD COLUMN last_run_at DATETIME;

CREATE INDEX IF NOT EXISTS idx_migration_templates_schedule_enabled
    ON migration_templates(schedule_enabled)
    WHERE schedule_enabled = 1;
