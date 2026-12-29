-- Migration 0174: Expression index on tracks(LOWER(TRIM(title))) so the
-- preflight loose-title fallback query uses an index lookup instead of
-- scanning the tracks table.
CREATE INDEX IF NOT EXISTS idx_tracks_lower_trim_title
    ON tracks(LOWER(TRIM(title)));
