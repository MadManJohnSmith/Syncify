-- Pruebas de v0.6.6: Migrate traía tres presets de ejemplo sembrados por
-- 0017. El usuario crea los suyos; se borran solo los de ejemplo que siguen
-- intactos (mismo nombre, servicios y opciones), nunca uno editado o propio.
DELETE FROM migration_templates
WHERE (name = 'Spotify to Qobuz (Best Match)' AND source_service = 'spotify' AND destination_service = 'qobuz'
       AND options = '{"match_threshold":0.85,"skip_unmatched":true,"create_playlists":true,"merge_existing":false,"download_matched":true}')
   OR (name = 'Tidal to Qobuz (Lenient)' AND source_service = 'tidal' AND destination_service = 'qobuz'
       AND options = '{"match_threshold":0.70,"skip_unmatched":false,"create_playlists":true,"merge_existing":true,"download_matched":true}')
   OR (name = 'Spotify to Tidal' AND source_service = 'spotify' AND destination_service = 'tidal'
       AND options = '{"match_threshold":0.80,"skip_unmatched":true,"create_playlists":true,"merge_existing":false,"download_matched":false}');
