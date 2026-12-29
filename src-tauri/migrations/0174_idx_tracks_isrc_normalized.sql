-- Migration 0174: Non-unique partial expression index on normalized tracks.isrc
-- so track_identity::resolve_identity fallback lookups use a covering index
-- instead of scanning tracks on every ISRC miss.
CREATE INDEX IF NOT EXISTS idx_tracks_isrc_normalized
    ON tracks(UPPER(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', '')))
    WHERE isrc IS NOT NULL;
