-- Migración 0148 (#779): fusión de filas que son la misma grabación aunque
-- una no tenga ISRC.
--
-- 0131 cerró el vocabulario del registro de fusiones a las claves fuertes y a
-- las seis tablas que movía. La fusión por la puerta de identidad
-- (`services/identity_duplicates.rs`) añade:
--
--   reason      'identity'
--   action      'updated'  columnas de una fila existente; `before_json` y
--                          `after_json` solo llevan las columnas cambiadas
--               'inserted' fila creada por la fusión (enlace del ledger,
--                          artista, aparición en álbum); `after_json` entera
--   table_name  el resto de tablas que cuelgan de `tracks`
--
-- SQLite no cambia un CHECK: las dos tablas se reconstruyen con sus filas y
-- sus ids, y las vistas de 0131 se recrean sin cambios porque leen
-- `track_merges`.
--
-- `track_album_links` es nueva: una pista canónica apunta a UN álbum
-- (`tracks.album_id`), así que al plegar la fila de otro lanzamiento su
-- álbum perdería la pista. El enlace la conserva en ese álbum (#742).

DROP VIEW track_duplicate_clusters;
DROP VIEW track_duplicate_links;
DROP VIEW track_duplicate_keys;

CREATE TABLE track_merges_0148 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_track_id INTEGER NOT NULL,
    target_track_id INTEGER NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN
        ('isrc', 'fingerprint', 'isrc_fingerprint', 'identity')),
    evidence_json TEXT NOT NULL CHECK (json_valid(evidence_json)),
    status TEXT NOT NULL DEFAULT 'applied' CHECK (status IN ('applied', 'undone')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    undone_at TEXT,
    CHECK (source_track_id <> target_track_id),
    CHECK ((status = 'applied') = (undone_at IS NULL))
);

INSERT INTO track_merges_0148
    (id, source_track_id, target_track_id, reason, evidence_json, status, created_at, undone_at)
SELECT id, source_track_id, target_track_id, reason, evidence_json, status, created_at, undone_at
FROM track_merges;

CREATE TABLE track_merge_items_0148 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    merge_id INTEGER NOT NULL REFERENCES track_merges_0148(id) ON DELETE CASCADE,
    table_name TEXT NOT NULL CHECK (table_name IN (
        'track_sources', 'library_entries', 'library_memberships',
        'sync_quarantine', 'playlist_tracks', 'downloads',
        'tracks', 'download_queue', 'download_entitlements',
        'playback_listens', 'player_queue_entries', 'lyrics',
        'lyrics_versions', 'lyrics_deletion_marks', 'lyrics_restored_formats',
        'track_appearances', 'metadata_reviews',
        'track_identity_review_candidates', 'track_artists', 'track_credits',
        'edition_provider_items', 'edition_item_tracks', 'track_album_links'
    )),
    row_id INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN
        ('moved', 'absorbed', 'kept', 'updated', 'inserted')),
    before_json TEXT NOT NULL CHECK (json_valid(before_json)),
    after_json TEXT CHECK (after_json IS NULL OR json_valid(after_json)),
    conflict_row_id INTEGER,
    CHECK ((action IN ('moved', 'updated', 'inserted')) = (after_json IS NOT NULL)),
    CHECK ((action IN ('absorbed', 'kept')) = (conflict_row_id IS NOT NULL)),
    -- Una fila puede cambiar una columna y moverse en la misma fusión.
    UNIQUE (merge_id, table_name, row_id, action)
);

INSERT INTO track_merge_items_0148
    (id, merge_id, table_name, row_id, action, before_json, after_json, conflict_row_id)
SELECT id, merge_id, table_name, row_id, action, before_json, after_json, conflict_row_id
FROM track_merge_items;

DROP TABLE track_merge_items;
DROP TABLE track_merges;
ALTER TABLE track_merges_0148 RENAME TO track_merges;
ALTER TABLE track_merge_items_0148 RENAME TO track_merge_items;

CREATE UNIQUE INDEX uq_track_merges_applied_source
    ON track_merges(source_track_id)
    WHERE status = 'applied';

CREATE INDEX idx_track_merges_target
    ON track_merges(target_track_id, status);

CREATE INDEX idx_track_merges_created
    ON track_merges(created_at DESC, id DESC);

CREATE INDEX idx_track_merge_items_row
    ON track_merge_items(table_name, row_id);

CREATE TABLE track_album_links (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    track_number INTEGER,
    disc_number INTEGER,
    PRIMARY KEY (album_id, track_id)
);

CREATE INDEX idx_track_album_links_track
    ON track_album_links(track_id);

CREATE VIEW track_duplicate_keys AS
SELECT
    t.id AS track_id,
    'isrc' AS reason,
    UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(t.isrc),
        '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) AS key_value
FROM tracks t
WHERE t.isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(t.isrc),
        '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) <> ''
  AND NOT EXISTS (
      SELECT 1 FROM track_merges m
      WHERE m.source_track_id = t.id AND m.status = 'applied'
  )
UNION ALL
SELECT
    t.id AS track_id,
    'fingerprint' AS reason,
    TRIM(t.acoustid_fingerprint) AS key_value
FROM tracks t
WHERE t.acoustid_fingerprint IS NOT NULL
  AND TRIM(t.acoustid_fingerprint) <> ''
  AND NOT EXISTS (
      SELECT 1 FROM track_merges m
      WHERE m.source_track_id = t.id AND m.status = 'applied'
  );

CREATE VIEW track_duplicate_links AS
SELECT DISTINCT
    a.track_id AS track_id,
    b.track_id AS linked_track_id,
    a.reason AS reason,
    a.key_value AS key_value
FROM track_duplicate_keys a
JOIN track_duplicate_keys b
  ON b.reason = a.reason
 AND b.key_value = a.key_value
 AND b.track_id <> a.track_id;

CREATE VIEW track_duplicate_clusters AS
WITH RECURSIVE
    links(track_id, linked_track_id) AS MATERIALIZED (
        SELECT DISTINCT track_id, linked_track_id FROM track_duplicate_links
    ),
    reach(track_id, member_id) AS (
        SELECT DISTINCT track_id, track_id FROM links
        UNION
        SELECT reach.track_id, links.linked_track_id
        FROM reach
        JOIN links ON links.track_id = reach.member_id
    )
SELECT track_id, MIN(member_id) AS cluster_id
FROM reach
GROUP BY track_id;
