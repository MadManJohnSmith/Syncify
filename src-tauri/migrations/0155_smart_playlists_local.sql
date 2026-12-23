-- Migration 0155: P-01 — las smart playlists son locales.
--
-- Se creaban con account_id = 1: borrar esa cuenta las borraba todas por
-- CASCADE y, sin cuenta 1, no se podían crear. Pasan al modelo de playlist
-- local de 0110: sin cuenta y con local_uuid (UUID v4 formado en SQL, como
-- en 0110). service_playlist_id ('smart_…') se conserva.
UPDATE playlists
SET account_id = NULL,
    local_uuid = lower(
        substr(seed.h, 1, 8) || '-' || substr(seed.h, 9, 4) || '-4' ||
        substr(seed.h, 13, 3) || '-' ||
        substr('89ab', seed.v + 1, 1) || substr(seed.h, 17, 3) || '-' ||
        substr(seed.h, 21, 12)
    )
FROM (
    SELECT id, hex(randomblob(16)) AS h, (abs(random()) % 4) AS v
    FROM playlists
    WHERE COALESCE(is_smart, 0) = 1 AND local_uuid IS NULL
) AS seed
WHERE playlists.id = seed.id;
