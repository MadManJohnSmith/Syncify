-- 0153_lyrics_syllable_priority_defaults.sql
-- Prioritize LyricsPlus V2 (highest active syllable coverage) ahead of line-only LRCLIB
-- and mark syllable-capable sources accurately, preserving custom user reorders.
UPDATE lyrics_provider_settings
SET priority = 2, sync_level = 'syllable', updated_at = datetime('now')
WHERE provider_id = 'lyricsplus' AND priority = 10;

UPDATE lyrics_provider_settings
SET priority = 10, updated_at = datetime('now')
WHERE provider_id = 'lrclib_synced' AND priority = 2;

UPDATE lyrics_provider_settings
SET sync_level = 'syllable', updated_at = datetime('now')
WHERE provider_id IN ('kugou', 'netease_synced', 'spotify_color') AND sync_level != 'syllable';

-- Clear stale negative-cache rows for sources whose fetchers/matching/credentials improved.
DELETE FROM lyrics_resolution_failures
WHERE provider_id IN (
    'lyricsplus', 'kugou', 'netease_synced', 'qqmusic',
    'spotify_color', 'musixmatch_richsync', 'musixmatch_plain', 'tekstowo_plain'
);
