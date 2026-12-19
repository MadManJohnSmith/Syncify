-- 0153_lyrics_syllable_priority_defaults.sql
-- Prioritize LyricsPlus V2 (highest active syllable coverage) ahead of line-only LRCLIB
-- and mark syllable-capable sources accurately, preserving custom user reorders.
UPDATE lyrics_provider_settings
SET priority = CASE provider_id
        WHEN 'lyricsplus' THEN 2
        WHEN 'lrclib_synced' THEN 10
    END,
    updated_at = datetime('now')
WHERE provider_id IN ('lyricsplus', 'lrclib_synced')
  AND 'default_pair' IN (
      SELECT 'default_pair'
      WHERE EXISTS (
          SELECT 1 FROM lyrics_provider_settings
          WHERE provider_id = 'lyricsplus' AND priority = 10
      )
      AND EXISTS (
          SELECT 1 FROM lyrics_provider_settings
          WHERE provider_id = 'lrclib_synced' AND priority = 2
      )
  );

UPDATE lyrics_provider_settings
SET sync_level = 'syllable', updated_at = datetime('now')
WHERE provider_id IN ('lyricsplus', 'kugou', 'netease_synced', 'spotify_color')
  AND sync_level != 'syllable';

-- Clear stale negative-cache rows for sources whose fetchers/matching/credentials improved.
DELETE FROM lyrics_resolution_failures
WHERE provider_id IN (
    'lyricsplus', 'kugou', 'netease_synced', 'qqmusic',
    'spotify_color', 'musixmatch_richsync', 'musixmatch_plain',
    'tekstowo_plain', 'lrclib_synced'
);
