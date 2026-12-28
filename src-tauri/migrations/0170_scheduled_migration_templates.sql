-- Migration 0170: Extend migration_templates with optional recurring add-only playlist sync schedule.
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

-- Disable any active schedule if a bound source or destination account is
-- deleted (ON DELETE SET NULL would otherwise let the scheduler silently fall
-- back to a different active account for the same service).
CREATE TRIGGER IF NOT EXISTS trg_migration_templates_disable_on_source_account_unlink
AFTER UPDATE OF source_account_id ON migration_templates
WHEN OLD.source_account_id IS NOT NULL AND NEW.source_account_id IS NULL AND NEW.schedule_enabled = 1
BEGIN
    UPDATE migration_templates
    SET schedule_enabled = 0
    WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_migration_templates_disable_on_dest_account_unlink
AFTER UPDATE OF destination_account_id ON migration_templates
WHEN OLD.destination_account_id IS NOT NULL AND NEW.destination_account_id IS NULL AND NEW.schedule_enabled = 1
BEGIN
    UPDATE migration_templates
    SET schedule_enabled = 0
    WHERE id = NEW.id;
END;
