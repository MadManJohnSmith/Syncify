-- Migración 0130: sanea los ISRC crudos heredados en BD (issue #417, follow-up de #382).
--
-- #382 unificó la normalización en `services/track_identity.rs::normalize_isrc`:
-- mayúsculas y sin guiones ni espacios. La identidad ya compara en forma
-- canónica, pero las filas persistidas siguen guardando la forma del proveedor.
-- Esta migración compacta las copias reales de ISRC del esquema vigente:
--   - tracks.isrc
--   - favorites.isrc
--   - download_queue.target_isrc
--   - track_identity_reviews.incoming_isrc
--   - track_identity_review_candidates.isrc
--   - mb_library_index.isrc (clave de la caché MusicBrainz, 0094)
--
-- No se toca `mb_dump_recording_isrc` (0096): es el catálogo de referencia del
-- dump de MusicBrainz, no una copia del ISRC de un Track y no alimenta la
-- identidad. `migration_items`/`migration_jobs` (0017, 0067, 0113) tampoco
-- guardan ISRC: `match_method` es solo la etiqueta del método de match.
--
-- Expresión canónica: espejo SQL de `normalize_isrc` — `UPPER` + sin `-` y sin
-- espacios. Se quitan además tabulador, CR y LF porque en Rust
-- `char::is_whitespace` los elimina; `TRIM` se mantiene delante para conservar
-- la forma literal que ya usaban 0064 y 0107 con los espacios de borde. Un ISRC
-- que queda vacío al normalizar equivale a «sin ISRC» (`isrc_evidence` filtra
-- la cadena vacía en Rust), así que se persiste como NULL y no choca consigo
-- mismo en los índices únicos.
--
-- Colisiones: el índice único NOCASE de 0064:186 (`idx_tracks_isrc_unique`) y
-- el UNIQUE de la tabla no admiten dos filas con el mismo ISRC. Se elige un
-- ganador determinista por grupo normalizado —primero la fila que ya estaba
-- canónica, luego la que más descargas/fuentes tiene, después el id— y las
-- perdedoras solo pierden el ISRC (NULL), sin borrar ni fusionar Tracks. En
-- `mb_library_index` gana la entrada más reciente (`updated_at`, luego rowid).

-- ── 1. tracks: limpiar ISRC que quedan vacíos (equivalen a ausente) ─────────
UPDATE tracks
SET isrc = NULL
WHERE isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

-- ── 2. tracks: mapa ganador/perdedor por ISRC normalizado ───────────────────
DROP TABLE IF EXISTS _isrc_0130_tracks_map;
CREATE TEMP TABLE _isrc_0130_tracks_map AS
WITH ranked AS (
  SELECT
    id,
    UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) AS norm_isrc,
    ROW_NUMBER() OVER (
      PARTITION BY UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
      ORDER BY
        (isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))) DESC,
        (SELECT count(*) FROM downloads d WHERE d.track_id = tracks.id) DESC,
        (SELECT count(*) FROM track_sources ts WHERE ts.track_id = tracks.id) DESC,
        id ASC
    ) AS rn
  FROM tracks
  WHERE isrc IS NOT NULL
)
SELECT
  loser.id AS loser_id,
  winner.id AS winner_id
FROM ranked loser
JOIN ranked winner
  ON loser.norm_isrc = winner.norm_isrc AND winner.rn = 1
WHERE loser.rn > 1;

-- Las perdedoras sueltan el ISRC antes de compactar las ganadoras: el índice
-- único NOCASE no puede ver dos formas del mismo código a mitad de UPDATE.
UPDATE tracks
SET isrc = NULL
WHERE id IN (SELECT loser_id FROM _isrc_0130_tracks_map);

-- ── 3. tracks: compactar el ISRC de las filas restantes ─────────────────────
-- El trigger `library_fts_update` de 0107 refresca `library_fts.isrc` en cada
-- fila que cambia, así que el índice FTS no necesita un rebuild aparte.
UPDATE tracks
SET isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE isrc IS NOT NULL
  AND isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

DROP TABLE IF EXISTS _isrc_0130_tracks_map;

-- ── 4. Copias de ISRC sin restricciones de unicidad ─────────────────────────
-- En todas, un vacío normalizado se convierte en NULL y el resto se compacta.

UPDATE favorites
SET isrc = NULL
WHERE isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

UPDATE favorites
SET isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE isrc IS NOT NULL
  AND isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

UPDATE download_queue
SET target_isrc = NULL
WHERE target_isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(target_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

UPDATE download_queue
SET target_isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(target_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE target_isrc IS NOT NULL
  AND target_isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(target_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

UPDATE track_identity_reviews
SET incoming_isrc = NULL
WHERE incoming_isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(incoming_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

UPDATE track_identity_reviews
SET incoming_isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(incoming_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE incoming_isrc IS NOT NULL
  AND incoming_isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(incoming_isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

UPDATE track_identity_review_candidates
SET isrc = NULL
WHERE isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

UPDATE track_identity_review_candidates
SET isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE isrc IS NOT NULL
  AND isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

-- ── 5. mb_library_index: clave primaria cacheada, colisión determinista ─────
-- La clave vacía no sirve para buscar y no puede quedar como '' compartido.
DELETE FROM mb_library_index
WHERE isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) = '';

DROP TABLE IF EXISTS _isrc_0130_mb_map;
CREATE TEMP TABLE _isrc_0130_mb_map AS
WITH ranked AS (
  SELECT
    rowid AS rid,
    UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) AS norm_isrc,
    ROW_NUMBER() OVER (
      PARTITION BY UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
      ORDER BY updated_at DESC, rowid DESC
    ) AS rn
  FROM mb_library_index
  WHERE isrc IS NOT NULL
)
SELECT
  loser.rid AS loser_rid,
  winner.rid AS winner_rid
FROM ranked loser
JOIN ranked winner
  ON loser.norm_isrc = winner.norm_isrc AND winner.rn = 1
WHERE loser.rn > 1;

DELETE FROM mb_library_index
WHERE rowid IN (SELECT loser_rid FROM _isrc_0130_mb_map);

UPDATE mb_library_index
SET isrc = UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''))
WHERE isrc IS NOT NULL
  AND isrc <> UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), ''));

DROP TABLE IF EXISTS _isrc_0130_mb_map;
