-- Migration 0172: single-row catalog epoch for caching identity duplicate IDs.
--
-- `find_merge_groups` scans catalog tables independent of user search/filter
-- parameters. Maintaining a monotonic epoch incremented inside the write
-- transaction of every table read by `find_merge_groups` allows in-memory
-- caching of `identity_duplicate_ids` without relying on `PRAGMA data_version`
-- (which does not detect writes on the same pooled connection).

CREATE TABLE IF NOT EXISTS identity_duplicate_epoch (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    epoch INTEGER NOT NULL DEFAULT 1
);

INSERT OR IGNORE INTO identity_duplicate_epoch (id, epoch) VALUES (1, 1);

-- tracks
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_tracks_insert
AFTER INSERT ON tracks
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_tracks_update
AFTER UPDATE ON tracks
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_tracks_delete
AFTER DELETE ON tracks
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- albums
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_albums_insert
AFTER INSERT ON albums
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_albums_update
AFTER UPDATE ON albums
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_albums_delete
AFTER DELETE ON albums
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- track_artists
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_artists_insert
AFTER INSERT ON track_artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_artists_update
AFTER UPDATE ON track_artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_artists_delete
AFTER DELETE ON track_artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- artists
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_artists_insert
AFTER INSERT ON artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_artists_update
AFTER UPDATE ON artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_artists_delete
AFTER DELETE ON artists
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- track_merges
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_merges_insert
AFTER INSERT ON track_merges
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_merges_update
AFTER UPDATE ON track_merges
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_merges_delete
AFTER DELETE ON track_merges
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- track_duplicate_dismissals
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_duplicate_dismissals_insert
AFTER INSERT ON track_duplicate_dismissals
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_duplicate_dismissals_update
AFTER UPDATE ON track_duplicate_dismissals
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_duplicate_dismissals_delete
AFTER DELETE ON track_duplicate_dismissals
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- downloads
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_downloads_insert
AFTER INSERT ON downloads
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_downloads_update
AFTER UPDATE ON downloads
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_downloads_delete
AFTER DELETE ON downloads
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- track_sources
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_sources_insert
AFTER INSERT ON track_sources
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_sources_update
AFTER UPDATE ON track_sources
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_track_sources_delete
AFTER DELETE ON track_sources
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

-- library_memberships
CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_library_memberships_insert
AFTER INSERT ON library_memberships
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_library_memberships_update
AFTER UPDATE ON library_memberships
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS trg_identity_dup_epoch_library_memberships_delete
AFTER DELETE ON library_memberships
BEGIN
    UPDATE identity_duplicate_epoch SET epoch = epoch + 1 WHERE id = 1;
END;
