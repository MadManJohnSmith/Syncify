-- 0174_vocal_lyrics.sql (ADR-0030): letras con cantantes y coros.
--
-- `lyrics_versions.vocal_ttml` es el TTML canónico de la versión, con quién
-- canta cada línea, los coros y el crédito que exige la Fuente. Acompaña a
-- `content`, que sigue siendo el LRC que se escribe en los ficheros. Como la
-- identidad de una versión incluye la huella de `content`, el TTML nunca puede
-- quedar describiendo otro texto. NULL: la letra no distingue voces.
ALTER TABLE lyrics_versions ADD COLUMN vocal_ttml TEXT;

-- Unison entra en el hueco 4 del orden de fábrica, libre desde la 0100. Si el
-- usuario lo ocupa, va al final: su orden no se toca. Con todas las Fuentes
-- apagadas entra apagada: el usuario no quiere peticiones de letras.
INSERT OR IGNORE INTO lyrics_provider_settings
    (provider_id, provider_name, enabled, priority, sync_level)
SELECT 'unison', 'Unison',
       EXISTS (SELECT 1 FROM lyrics_provider_settings WHERE enabled = 1),
       CASE WHEN EXISTS (SELECT 1 FROM lyrics_provider_settings WHERE priority = 4)
            THEN (SELECT MAX(priority) + 1 FROM lyrics_provider_settings)
            ELSE 4 END,
       'syllable';

-- LyricsPlus se busca ahora por ISRC: sus «no encontrada» ya no valen.
DELETE FROM lyrics_resolution_failures WHERE provider_id = 'lyricsplus';
