-- Migration 0139: nuevo orden de prioridad de fábrica y techos de calidad
-- heredados (#756, #757).
--
-- Fábrica anterior de prioridad: Spotify 1, Qobuz 2, Tidal 3, Deezer 4,
-- SoundCloud 5. Fábrica nueva: Qobuz 1, Tidal 2, Spotify 3, Deezer 4,
-- SoundCloud 5. Fábrica anterior de techo por servicio: Spotify high, Qobuz
-- hires, Tidal master, Deezer lossless, SoundCloud lossy. Fábrica nueva:
-- 'inherit' en los cinco («Inherit Global Ceiling»).
--
-- Solo se cambia lo que el usuario nunca tocó: el orden se reescribe si los
-- cinco servicios siguen exactamente en el orden de fábrica anterior (un
-- orden parcialmente reordenado es una elección del usuario), y el techo de
-- cada servicio se reescribe fila a fila si sigue en su valor de fábrica
-- anterior.

CREATE TEMP TABLE _service_priority_factory_unchanged AS
SELECT 1 AS ok
WHERE (
    SELECT COUNT(*) FROM service_preferences
    WHERE (service_name = 'spotify' AND priority = 1)
       OR (service_name = 'qobuz' AND priority = 2)
       OR (service_name = 'tidal' AND priority = 3)
       OR (service_name = 'deezer' AND priority = 4)
       OR (service_name = 'soundcloud' AND priority = 5)
) = 5;

UPDATE service_preferences
SET priority = CASE service_name
        WHEN 'qobuz' THEN 1
        WHEN 'tidal' THEN 2
        WHEN 'spotify' THEN 3
        ELSE priority
    END,
    updated_at = CURRENT_TIMESTAMP
WHERE service_name IN ('qobuz', 'tidal', 'spotify')
  AND EXISTS (SELECT 1 FROM _service_priority_factory_unchanged);

DROP TABLE _service_priority_factory_unchanged;

UPDATE quality_preferences
SET max_quality = 'inherit',
    updated_at = CURRENT_TIMESTAMP
WHERE (service_name = 'spotify' AND max_quality = 'high')
   OR (service_name = 'qobuz' AND max_quality = 'hires')
   OR (service_name = 'tidal' AND max_quality = 'master')
   OR (service_name = 'deezer' AND max_quality = 'lossless')
   OR (service_name = 'soundcloud' AND max_quality = 'lossy');
