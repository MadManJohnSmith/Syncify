-- Migración 0133 (issue #505, seguimiento de #488): reparar en BDs existentes
-- los álbumes que quedaron fundidos por título.
--
-- #488 corrigió las tres rutas que creaban la mezcla, pero no las filas ya
-- escritas. Esta migración repara solo lo que se puede demostrar con datos:
--
--   A. Filas de compilación / Various Artists que pegaron dos ediciones del
--      mismo título. La firma inequívoca son dos pistas testigo en la misma
--      posición de disco, cada una con un único artista primario distinto y
--      atribuible: una colaboración no prueba la fusión. Esas pistas se
--      reparten por artista primario de pista en álbumes propios; un álbum
--      homónimo ya existente solo se reutiliza si no ocupa esa posición.
--   B. Álbumes a los que un favorito sin UPC añadió el artista de otro
--      homónimo. Se detecta con la fila de `favorites` (título + artista, sin
--      UPC) y se quita el enlace sobrante de `album_artists`, moviendo el
--      favorito al álbum homónimo correcto del mismo artista.
--   C. Stubs vacíos (`is_stub = 1`) duplicados del álbum importado del mismo
--      artista y título. Solo se funden candidatos compatibles (sin UPC ni ids
--      de proveedor en conflicto, prefiriendo el que comparte identificador) y
--      todos los stubs mutuamente compatibles de un destino en la misma pasada.
--
-- Límites deliberados (ver cuerpo del PR): una compilación genuina y una fila
-- fundida sin posiciones de disco repetidas son indistinguibles en SQL puro
-- (el esquema no guarda la edición de origen). Esas filas no se tocan: separar
-- por artista a ciegas destruiría compilaciones reales. Tampoco se borra
-- ninguna pista, track_source ni descarga; solo se reapuntan `tracks.album_id`
-- y, cuando la fusión deja la fila vacía, se elimina la fila de `albums`
-- (sus enlaces `album_artists` caen por CASCADE). Solo se conserva si sigue
-- siendo favorita, y entonces solo con Various Artists.

DROP TABLE IF EXISTS _0133_va;
CREATE TEMP TABLE _0133_va AS
SELECT id AS va_id
FROM artists
WHERE LOWER(TRIM(name)) = 'various artists'
ORDER BY id ASC
LIMIT 1;

-- ============================================================================
-- A. Separar filas de compilación que fundieron dos ediciones
-- ============================================================================

DROP TABLE IF EXISTS _0133_fused;
CREATE TEMP TABLE _0133_fused (
    source_id INTEGER PRIMARY KEY
);

INSERT INTO _0133_fused (source_id)
SELECT a.id
FROM albums a
WHERE EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
  AND (
      a.is_compilation = 1
      OR EXISTS (
          SELECT 1
          FROM album_artists aa
          WHERE aa.album_id = a.id
            AND aa.artist_id = (SELECT va_id FROM _0133_va)
      )
  )
  AND (
      SELECT COUNT(DISTINCT ta.artist_id)
      FROM tracks t
      JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
      WHERE t.album_id = a.id
  ) >= 2
  AND EXISTS (
      -- Posición repetida en el mismo disco con DOS pistas testigo: cada una
      -- con un único artista primario, distinto y atribuible. Dos listas de
      -- pistas pegadas una detrás de otra dejan esa firma; una colaboración
      -- (varias pistas con los mismos dos primarios) no prueba la fusión y
      -- una pista de Various Artists no es atribuible a un artista concreto.
      SELECT 1
      FROM tracks t
      JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
      WHERE t.album_id = a.id
        AND t.track_number IS NOT NULL
        AND ta.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1)
        AND (
            SELECT COUNT(*)
            FROM track_artists ta2
            WHERE ta2.track_id = t.id AND ta2.role = 'primary'
        ) = 1
      GROUP BY COALESCE(t.disc_number, 1), t.track_number
      HAVING COUNT(DISTINCT ta.artist_id) >= 2
  );

-- Pistas con un único artista primario (las ambiguas se quedan en la fila
-- original para no adivinar).
DROP TABLE IF EXISTS _0133_split_tracks;
CREATE TEMP TABLE _0133_split_tracks AS
SELECT x.track_id, x.source_id, x.artist_id
FROM (
    SELECT t.id AS track_id,
           t.album_id AS source_id,
           (
               SELECT ta.artist_id
               FROM track_artists ta
               WHERE ta.track_id = t.id AND ta.role = 'primary'
               ORDER BY ta.artist_id ASC
               LIMIT 1
           ) AS artist_id
    FROM tracks t
    JOIN _0133_fused f ON f.source_id = t.album_id
    WHERE (
        SELECT COUNT(DISTINCT ta.artist_id)
        FROM track_artists ta
        WHERE ta.track_id = t.id AND ta.role = 'primary'
    ) = 1
) x
WHERE x.artist_id IS NOT NULL
  AND x.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1);

DROP TABLE IF EXISTS _0133_split_positions;
CREATE TEMP TABLE _0133_split_positions AS
SELECT st.track_id,
       st.source_id,
       st.artist_id,
       COALESCE(t.disc_number, 1) AS disc_number,
       t.track_number
FROM _0133_split_tracks st
JOIN tracks t ON t.id = st.track_id
WHERE t.track_number IS NOT NULL;

DROP TABLE IF EXISTS _0133_split_targets;
CREATE TEMP TABLE _0133_split_targets AS
SELECT source_id,
       artist_id,
       CAST(NULL AS INTEGER) AS candidate_id,
       CAST(NULL AS INTEGER) AS target_id,
       CAST(0 AS INTEGER) AS new_album_id,
       CAST(0 AS INTEGER) AS repeated_position
FROM _0133_split_tracks
GROUP BY source_id, artist_id;

-- Un grupo que ya repite (disco, número) no puede reutilizar un destino: la
-- fusión dejaría dos pistas en la misma posición. Esas pistas solo pueden ir a
-- un álbum propio.
UPDATE _0133_split_targets
SET repeated_position = 1
WHERE EXISTS (
    SELECT 1
    FROM _0133_split_positions p
    WHERE p.source_id = _0133_split_targets.source_id
      AND p.artist_id = _0133_split_targets.artist_id
    GROUP BY p.disc_number, p.track_number
    HAVING COUNT(*) > 1
);

-- Reutiliza el álbum homónimo del artista si ya existe (el que creó la
-- importación correcta), sin tocar filas de compilación y sin elegir otra fila
-- fundida: dos fuentes homónimas del mismo artista no pueden adoptarse entre sí
-- (se llevarían las pistas de la otra y el reparto dependería del orden).
UPDATE _0133_split_targets
SET candidate_id = (
    SELECT a.id
    FROM albums a
    JOIN album_artists aa
      ON aa.album_id = a.id
     AND aa.artist_id = _0133_split_targets.artist_id
     AND aa.is_primary = 1
    WHERE a.id <> _0133_split_targets.source_id
      AND NOT EXISTS (
          SELECT 1 FROM _0133_fused f WHERE f.source_id = a.id
      )
      AND LOWER(TRIM(a.title)) = (
          SELECT LOWER(TRIM(src.title))
          FROM albums src
          WHERE src.id = _0133_split_targets.source_id
      )
      AND a.is_compilation = 0
      AND COALESCE(a.is_stub, 0) = 0
      AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
    ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) DESC,
             a.id ASC
    LIMIT 1
);

-- El destino reutilizado no puede recibir una pista en un (disco, número) que
-- ya ocupa otra pista suya. Tampoco vale si otro grupo ya lo reclamó con la
-- misma posición: entonces este grupo crea un álbum propio.
DROP TABLE IF EXISTS _0133_split_position_claims;
CREATE TEMP TABLE _0133_split_position_claims AS
SELECT DISTINCT tgt.source_id,
       tgt.artist_id,
       tgt.candidate_id,
       p.disc_number,
       p.track_number
FROM _0133_split_targets tgt
JOIN _0133_split_positions p
  ON p.source_id = tgt.source_id
 AND p.artist_id = tgt.artist_id
JOIN tracks t
  ON t.album_id = tgt.candidate_id
 AND COALESCE(t.disc_number, 1) = p.disc_number
 AND t.track_number = p.track_number
WHERE tgt.candidate_id IS NOT NULL
  -- Una pista que también se muda a otro álbum no ocupa el destino.
  AND NOT EXISTS (
      SELECT 1 FROM _0133_split_tracks st WHERE st.track_id = t.id
  );

DROP TABLE IF EXISTS _0133_split_tokens;
CREATE TEMP TABLE _0133_split_tokens AS
SELECT p.source_id,
       p.artist_id,
       group_concat(
           '|' || tgt.candidate_id || ':' || p.disc_number || ':' || p.track_number || '|',
           ''
       ) AS tokens
FROM _0133_split_positions p
JOIN _0133_split_targets tgt
  ON tgt.source_id = p.source_id
 AND tgt.artist_id = p.artist_id
WHERE tgt.candidate_id IS NOT NULL
GROUP BY p.source_id, p.artist_id;

-- Reparto voraz en orden (origen, artista): el primero que llega conserva el
-- destino reutilizado y los siguientes, si pisan una posición ya reclamada,
-- crean un álbum. Así el resultado no depende de reaplicar la migración.
DROP TABLE IF EXISTS _0133_split_resolved;
CREATE TEMP TABLE _0133_split_resolved AS
WITH RECURSIVE ordered AS (
    SELECT source_id,
           artist_id,
           candidate_id,
           repeated_position,
           ROW_NUMBER() OVER (ORDER BY source_id ASC, artist_id ASC) AS rn
    FROM _0133_split_targets
),
resolved(rn, source_id, artist_id, candidate_id, keep, taken) AS (
    SELECT o.rn,
           o.source_id,
           o.artist_id,
           o.candidate_id,
           CASE
               WHEN o.candidate_id IS NULL THEN 0
               WHEN o.repeated_position = 1 THEN 0
               WHEN EXISTS (
                   SELECT 1
                   FROM _0133_split_position_claims c
                   WHERE c.source_id = o.source_id
                     AND c.artist_id = o.artist_id
               ) THEN 0
               ELSE 1
           END,
           CASE
               WHEN o.candidate_id IS NOT NULL
                AND o.repeated_position = 0
                AND NOT EXISTS (
                    SELECT 1
                    FROM _0133_split_position_claims c
                    WHERE c.source_id = o.source_id
                      AND c.artist_id = o.artist_id
                )
               THEN COALESCE((
                   SELECT tk.tokens
                   FROM _0133_split_tokens tk
                   WHERE tk.source_id = o.source_id
                     AND tk.artist_id = o.artist_id
               ), '')
               ELSE ''
           END
    FROM ordered o
    WHERE o.rn = 1
    UNION ALL
    SELECT o.rn,
           o.source_id,
           o.artist_id,
           o.candidate_id,
           CASE
               WHEN o.candidate_id IS NULL THEN 0
               WHEN o.repeated_position = 1 THEN 0
               WHEN EXISTS (
                   SELECT 1
                   FROM _0133_split_position_claims c
                   WHERE c.source_id = o.source_id
                     AND c.artist_id = o.artist_id
               ) THEN 0
               WHEN EXISTS (
                   SELECT 1
                   FROM _0133_split_positions p
                   WHERE p.source_id = o.source_id
                     AND p.artist_id = o.artist_id
                     AND instr(
                         r.taken,
                         '|' || o.candidate_id || ':' || p.disc_number || ':' || p.track_number || '|'
                     ) > 0
               ) THEN 0
               ELSE 1
           END,
           r.taken || CASE
               WHEN o.candidate_id IS NOT NULL
                AND o.repeated_position = 0
                AND NOT EXISTS (
                    SELECT 1
                    FROM _0133_split_position_claims c
                    WHERE c.source_id = o.source_id
                      AND c.artist_id = o.artist_id
                )
                AND NOT EXISTS (
                    SELECT 1
                    FROM _0133_split_positions p
                    WHERE p.source_id = o.source_id
                      AND p.artist_id = o.artist_id
                      AND instr(
                          r.taken,
                          '|' || o.candidate_id || ':' || p.disc_number || ':' || p.track_number || '|'
                      ) > 0
                )
               THEN COALESCE((
                   SELECT tk.tokens
                   FROM _0133_split_tokens tk
                   WHERE tk.source_id = o.source_id
                     AND tk.artist_id = o.artist_id
               ), '')
               ELSE ''
           END
    FROM resolved r
    JOIN ordered o ON o.rn = r.rn + 1
)
SELECT source_id, artist_id, candidate_id, keep
FROM resolved;

UPDATE _0133_split_targets
SET target_id = (
    SELECT CASE WHEN r.keep = 1 THEN r.candidate_id ELSE NULL END
    FROM _0133_split_resolved r
    WHERE r.source_id = _0133_split_targets.source_id
      AND r.artist_id = _0133_split_targets.artist_id
);

DROP TABLE IF EXISTS _0133_split_resolved;
DROP TABLE IF EXISTS _0133_split_tokens;
DROP TABLE IF EXISTS _0133_split_position_claims;

-- Ids explícitos para los álbumes que hay que crear: así cada grupo
-- (fila fundida, artista) sabe cuál es su fila recién insertada.
UPDATE _0133_split_targets
SET new_album_id = (SELECT COALESCE(MAX(id), 0) FROM albums) + (
    SELECT COUNT(*)
    FROM _0133_split_targets x
    WHERE x.target_id IS NULL
      AND (
          x.source_id < _0133_split_targets.source_id
          OR (
              x.source_id = _0133_split_targets.source_id
              AND x.artist_id <= _0133_split_targets.artist_id
          )
      )
)
WHERE target_id IS NULL;

INSERT INTO albums (id, title, release_date, cover_art_url, label, is_compilation, is_stub)
SELECT tgt.new_album_id,
       src.title,
       src.release_date,
       src.cover_art_url,
       src.label,
       0,
       0
FROM _0133_split_targets tgt
JOIN albums src ON src.id = tgt.source_id
WHERE tgt.target_id IS NULL;

UPDATE _0133_split_targets
SET target_id = new_album_id
WHERE target_id IS NULL;

INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary)
SELECT target_id, artist_id, 1
FROM _0133_split_targets;

UPDATE tracks
SET album_id = (
    SELECT tgt.target_id
    FROM _0133_split_targets tgt
    JOIN _0133_split_tracks st
      ON st.source_id = tgt.source_id
     AND st.artist_id = tgt.artist_id
    WHERE st.track_id = tracks.id
    LIMIT 1
)
WHERE EXISTS (
    SELECT 1 FROM _0133_split_tracks st WHERE st.track_id = tracks.id
);

-- Si la fila era favorita, el favorito pertenece al álbum del artista que
-- reclaman las filas de `favorites`, no a la fila mezclada.
DROP TABLE IF EXISTS _0133_split_favorite_targets;
-- Todas las parejas origen -> destino que reclama alguna fila de `favorites`
-- (si A y B tenían su propio favorito del título mezclado, los dos lo conservan).
CREATE TEMP TABLE _0133_split_favorite_targets AS
SELECT DISTINCT tgt2.source_id, tgt2.target_id AS favorite_target_id
FROM _0133_split_targets tgt2
JOIN albums src ON src.id = tgt2.source_id
JOIN artists ar ON ar.id = tgt2.artist_id
JOIN favorites f
  ON f.item_type = 'album'
 AND LOWER(TRIM(f.artist_name)) = LOWER(TRIM(ar.name))
 AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = LOWER(TRIM(src.title))
WHERE tgt2.target_id IS NOT NULL;

UPDATE albums
SET is_favorite = 1,
    favorite_at = COALESCE(
        favorite_at,
        (
            SELECT s.favorite_at
            FROM _0133_split_favorite_targets ft
            JOIN albums s ON s.id = ft.source_id
            WHERE ft.favorite_target_id = albums.id
              AND s.is_favorite = 1
            LIMIT 1
        )
    )
WHERE id IN (
    SELECT ft.favorite_target_id
    FROM _0133_split_favorite_targets ft
    JOIN albums s ON s.id = ft.source_id
    WHERE ft.favorite_target_id IS NOT NULL
      AND s.is_favorite = 1
);

UPDATE albums
SET is_favorite = 0,
    favorite_at = NULL
WHERE id IN (
    SELECT source_id
    FROM _0133_split_favorite_targets
    WHERE favorite_target_id IS NOT NULL
)
  AND is_favorite = 1
  AND id IN (SELECT source_id FROM _0133_fused)
  -- La compilación puede tener un favorito propio e independiente: una fila de
  -- `favorites` a nombre de Various Artists para su título. Ese favorito no
  -- viaja a los álbumes de los artistas y la fila origen debe conservarlo.
  AND NOT EXISTS (
      SELECT 1
      FROM favorites f
      WHERE f.item_type = 'album'
        AND LOWER(TRIM(f.artist_name)) = COALESCE(
            (SELECT LOWER(TRIM(ar.name))
             FROM artists ar
             WHERE ar.id = (SELECT va_id FROM _0133_va)),
            'various artists'
        )
        AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = LOWER(TRIM(albums.title))
  );

-- La fila fundida que se quedó sin pistas se elimina salvo que siga siendo
-- favorita. Su UPC o id de proveedor eran de una sola de las ediciones
-- mezcladas y no se sabe de cuál: conservarla dejaba en la ficha de cada
-- artista un álbum vacío con todos los artistas (el síntoma de #488, con la
-- biblioteca real: 21 filas). El UPC vuelve con la siguiente sincronización.
-- Las pistas, track_sources y descargas no se tocan.
DROP TABLE IF EXISTS _0133_drop_sources;
CREATE TEMP TABLE _0133_drop_sources AS
SELECT a.id
FROM albums a
JOIN _0133_fused f ON f.source_id = a.id
WHERE NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
  AND a.is_favorite = 0;

DELETE FROM album_artists WHERE album_id IN (SELECT id FROM _0133_drop_sources);
DELETE FROM albums WHERE id IN (SELECT id FROM _0133_drop_sources);
DROP TABLE IF EXISTS _0133_drop_sources;

-- La que sigue favorita y vacía se queda solo con Various Artists: sin pistas
-- de esos artistas, no debe aparecer en sus fichas.
DELETE FROM album_artists
WHERE album_id IN (
    SELECT a.id
    FROM albums a
    JOIN _0133_fused f ON f.source_id = a.id
    WHERE NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
)
  AND artist_id NOT IN (SELECT va_id FROM _0133_va);

DROP TABLE IF EXISTS _0133_split_favorite_targets;
DROP TABLE IF EXISTS _0133_split_targets;
DROP TABLE IF EXISTS _0133_split_positions;
DROP TABLE IF EXISTS _0133_split_tracks;
DROP TABLE IF EXISTS _0133_fused;

-- ============================================================================
-- B. Quitar el artista que añadió un favorito sin UPC a un homónimo
-- ============================================================================

DROP TABLE IF EXISTS _0133_wrong_links;
CREATE TEMP TABLE _0133_wrong_links AS
SELECT aa.album_id AS wrong_album_id,
       aa.artist_id AS artist_id,
       (
           SELECT a2.id
           FROM albums a2
           JOIN album_artists aa2
             ON aa2.album_id = a2.id
            AND aa2.artist_id = aa.artist_id
            AND aa2.is_primary = 1
           JOIN tracks t2 ON t2.album_id = a2.id
           JOIN track_artists ta2
             ON ta2.track_id = t2.id
            AND ta2.role = 'primary'
            AND ta2.artist_id = aa.artist_id
           WHERE a2.id <> aa.album_id
             AND LOWER(TRIM(a2.title)) = (
                 SELECT LOWER(TRIM(a.title))
                 FROM albums a
                 WHERE a.id = aa.album_id
             )
             AND a2.is_compilation = 0
           ORDER BY (SELECT COUNT(*) FROM tracks t2b WHERE t2b.album_id = a2.id) DESC,
                    a2.id ASC
           LIMIT 1
       ) AS correct_album_id
FROM album_artists aa
JOIN artists ar ON ar.id = aa.artist_id
WHERE aa.is_primary = 1
  AND ar.id <> COALESCE((SELECT va_id FROM _0133_va), -1)
  AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = aa.album_id)
  AND NOT EXISTS (
      SELECT 1
      FROM tracks t
      JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
      WHERE t.album_id = aa.album_id
        AND ta.artist_id = aa.artist_id
  )
  AND EXISTS (
      SELECT 1
      FROM favorites f
      WHERE f.item_type = 'album'
        AND COALESCE(TRIM(f.upc), '') = ''
        AND LOWER(TRIM(f.artist_name)) = LOWER(TRIM(ar.name))
        AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = (
            SELECT LOWER(TRIM(a.title))
            FROM albums a
            WHERE a.id = aa.album_id
        )
  )
  AND EXISTS (
      SELECT 1
      FROM albums a2
      JOIN album_artists aa2
        ON aa2.album_id = a2.id
       AND aa2.artist_id = aa.artist_id
       AND aa2.is_primary = 1
      JOIN tracks t2 ON t2.album_id = a2.id
      JOIN track_artists ta2
        ON ta2.track_id = t2.id
       AND ta2.role = 'primary'
       AND ta2.artist_id = aa.artist_id
      WHERE a2.id <> aa.album_id
        AND a2.is_compilation = 0
        AND LOWER(TRIM(a2.title)) = (
            SELECT LOWER(TRIM(a.title))
            FROM albums a
            WHERE a.id = aa.album_id
        )
  );

UPDATE albums
SET is_favorite = 1,
    favorite_at = COALESCE(
        favorite_at,
        (
            SELECT s.favorite_at
            FROM albums s
            JOIN _0133_wrong_links wl ON wl.wrong_album_id = s.id
            WHERE wl.correct_album_id = albums.id
              AND s.is_favorite = 1
            LIMIT 1
        )
    )
WHERE id IN (
    SELECT correct_album_id
    FROM _0133_wrong_links
    WHERE correct_album_id IS NOT NULL
)
  AND EXISTS (
      SELECT 1
      FROM _0133_wrong_links wl
      JOIN albums s ON s.id = wl.wrong_album_id
      WHERE wl.correct_album_id = albums.id
        AND s.is_favorite = 1
  );

-- El álbum equivocado deja de ser favorito salvo que otro de sus artistas
-- con pistas también esté favorito con el mismo título, o que sea una
-- compilación genuina con su propio favorito de Various Artists (que no tiene
-- por qué aparecer como artista primario de ninguna pista).
UPDATE albums
SET is_favorite = 0,
    favorite_at = NULL
WHERE id IN (
    SELECT wrong_album_id
    FROM _0133_wrong_links
    WHERE correct_album_id IS NOT NULL
)
  AND is_favorite = 1
  AND NOT EXISTS (
      SELECT 1
      FROM album_artists aa
      JOIN artists ar ON ar.id = aa.artist_id
      JOIN favorites f
        ON f.item_type = 'album'
       AND LOWER(TRIM(f.artist_name)) = LOWER(TRIM(ar.name))
       AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = LOWER(TRIM(albums.title))
      WHERE aa.album_id = albums.id
        AND aa.is_primary = 1
        -- Con UPC en el favorito y en el álbum, el título y el artista no
        -- bastan: un favorito de otra edición no retiene el flag. Sin UPC en
        -- alguno de los dos se mantiene el respaldo por título + artista.
        AND (
            COALESCE(TRIM(f.upc), '') = ''
            OR COALESCE(TRIM(albums.upc), '') = ''
            OR TRIM(f.upc) = TRIM(albums.upc)
        )
        AND EXISTS (
            SELECT 1
            FROM tracks t
            JOIN track_artists ta
              ON ta.track_id = t.id
             AND ta.role = 'primary'
            WHERE t.album_id = albums.id AND ta.artist_id = aa.artist_id
        )
  )
  AND NOT (
      (
          albums.is_compilation = 1
          OR EXISTS (
              SELECT 1
              FROM album_artists aa
              WHERE aa.album_id = albums.id
                AND aa.artist_id = (SELECT va_id FROM _0133_va)
          )
      )
      AND EXISTS (
          SELECT 1
          FROM favorites f
          WHERE f.item_type = 'album'
            AND LOWER(TRIM(f.artist_name)) = COALESCE(
                (SELECT LOWER(TRIM(ar.name))
                 FROM artists ar
                 WHERE ar.id = (SELECT va_id FROM _0133_va)),
                'various artists'
            )
            AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = LOWER(TRIM(albums.title))
      )
  );

-- Los enlaces que quita B no vuelven por C: un stub que enlazaba al artista
-- sobrante lo reinsertaría al fundirse. Se conservan hasta el final de C.
DROP TABLE IF EXISTS _0133_removed_links;
CREATE TEMP TABLE _0133_removed_links AS
SELECT wrong_album_id AS album_id,
       artist_id
FROM _0133_wrong_links
WHERE correct_album_id IS NOT NULL;

DELETE FROM album_artists
WHERE EXISTS (
    SELECT 1
    FROM _0133_wrong_links wl
    WHERE wl.wrong_album_id = album_artists.album_id
      AND wl.artist_id = album_artists.artist_id
      AND wl.correct_album_id IS NOT NULL
);

DROP TABLE IF EXISTS _0133_wrong_links;

-- ============================================================================
-- C. Fundir stubs vacíos en el álbum importado del mismo artista y título
-- ============================================================================

-- Candidatos compatibles: mismo artista y título, sin contradicción de UPC ni
-- de ids de proveedor. La incompatibilidad se filtra ANTES de ordenar: un
-- candidato con más pistas pero otra edición no puede robarle el destino a uno
-- compatible. `exact_match` prefiere el que comparte algún identificador.
DROP TABLE IF EXISTS _0133_stub_candidates;
CREATE TEMP TABLE _0133_stub_candidates AS
SELECT DISTINCT s.id AS stub_id,
       a.id AS target_id,
       CASE
           WHEN s.musicbrainz_id IS NOT NULL AND s.musicbrainz_id = a.musicbrainz_id THEN 1
           WHEN s.spotify_id IS NOT NULL AND s.spotify_id = a.spotify_id THEN 1
           WHEN s.tidal_id IS NOT NULL AND s.tidal_id = a.tidal_id THEN 1
           WHEN s.qobuz_id IS NOT NULL AND s.qobuz_id = a.qobuz_id THEN 1
           WHEN COALESCE(TRIM(s.upc), '') <> '' AND TRIM(s.upc) = TRIM(a.upc) THEN 1
           ELSE 0
       END AS exact_match,
       (SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) AS track_count
FROM albums s
JOIN albums a
  ON a.id <> s.id
 AND LOWER(TRIM(a.title)) = LOWER(TRIM(s.title))
 AND a.is_compilation = 0
 AND COALESCE(a.is_stub, 0) = 0
JOIN album_artists aa
  ON aa.album_id = a.id
 AND aa.is_primary = 1
JOIN album_artists sa
  ON sa.album_id = s.id
 AND sa.artist_id = aa.artist_id
 AND sa.is_primary = 1
WHERE s.is_stub = 1
  AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = s.id)
  AND aa.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1)
  AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
  AND (s.musicbrainz_id IS NULL OR a.musicbrainz_id IS NULL OR s.musicbrainz_id = a.musicbrainz_id)
  AND (s.spotify_id IS NULL OR a.spotify_id IS NULL OR s.spotify_id = a.spotify_id)
  AND (s.tidal_id IS NULL OR a.tidal_id IS NULL OR s.tidal_id = a.tidal_id)
  AND (s.qobuz_id IS NULL OR a.qobuz_id IS NULL OR s.qobuz_id = a.qobuz_id)
  AND (COALESCE(TRIM(s.upc), '') = '' OR COALESCE(TRIM(a.upc), '') = ''
       OR TRIM(s.upc) = TRIM(a.upc));

DROP TABLE IF EXISTS _0133_stub_pairs;
CREATE TEMP TABLE _0133_stub_pairs AS
SELECT s.id AS stub_id,
       (
           SELECT c.target_id
           FROM _0133_stub_candidates c
           WHERE c.stub_id = s.id
           ORDER BY c.exact_match DESC,
                    c.track_count DESC,
                    c.target_id ASC
           LIMIT 1
       ) AS target_id
FROM albums s
WHERE s.is_stub = 1
  AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = s.id);

ALTER TABLE _0133_stub_pairs ADD COLUMN mergeable INTEGER NOT NULL DEFAULT 0;

-- Reparto voraz por destino, en orden de id de stub: cada stub se funde si sus
-- identificadores no chocan con los que el destino conservará (los suyos más
-- los de los stubs ya aceptados). Así todos los stubs mutuamente compatibles se
-- resuelven en la misma pasada y un stub rechazado sigue chocando al reaplicar.
DROP TABLE IF EXISTS _0133_stub_greedy;
CREATE TEMP TABLE _0133_stub_greedy AS
WITH RECURSIVE ordered AS (
    SELECT p.target_id,
           p.stub_id,
           ROW_NUMBER() OVER (ORDER BY p.target_id ASC, p.stub_id ASC) AS rn,
           NULLIF(TRIM(s.upc), '') AS stub_upc,
           s.musicbrainz_id AS stub_mb,
           s.spotify_id AS stub_spotify,
           s.tidal_id AS stub_tidal,
           s.qobuz_id AS stub_qobuz,
           NULLIF(TRIM(t.upc), '') AS target_upc,
           t.musicbrainz_id AS target_mb,
           t.spotify_id AS target_spotify,
           t.tidal_id AS target_tidal,
           t.qobuz_id AS target_qobuz
    FROM _0133_stub_pairs p
    JOIN albums s ON s.id = p.stub_id
    JOIN albums t ON t.id = p.target_id
    WHERE p.target_id IS NOT NULL
),
resolved(
    rn, target_id, stub_id, keep,
    state_upc, state_mb, state_spotify, state_tidal, state_qobuz,
    stub_upc, stub_mb, stub_spotify, stub_tidal, stub_qobuz
) AS (
    SELECT o.rn,
           o.target_id,
           o.stub_id,
           CASE WHEN
                (o.stub_upc IS NULL OR o.target_upc IS NULL OR o.stub_upc = o.target_upc)
            AND (o.stub_mb IS NULL OR o.target_mb IS NULL OR o.stub_mb = o.target_mb)
            AND (o.stub_spotify IS NULL OR o.target_spotify IS NULL OR o.stub_spotify = o.target_spotify)
            AND (o.stub_tidal IS NULL OR o.target_tidal IS NULL OR o.stub_tidal = o.target_tidal)
            AND (o.stub_qobuz IS NULL OR o.target_qobuz IS NULL OR o.stub_qobuz = o.target_qobuz)
           THEN 1 ELSE 0 END,
           o.target_upc, o.target_mb, o.target_spotify, o.target_tidal, o.target_qobuz,
           o.stub_upc, o.stub_mb, o.stub_spotify, o.stub_tidal, o.stub_qobuz
    FROM ordered o
    WHERE o.rn = 1
    UNION ALL
    SELECT o.rn,
           o.target_id,
           o.stub_id,
           CASE WHEN
                (o.stub_upc IS NULL OR (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_upc, r.stub_upc) ELSE r.state_upc END
                         ELSE o.target_upc
                    END
                ) IS NULL OR o.stub_upc = (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_upc, r.stub_upc) ELSE r.state_upc END
                         ELSE o.target_upc
                    END
                ))
            AND (o.stub_mb IS NULL OR (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_mb, r.stub_mb) ELSE r.state_mb END
                         ELSE o.target_mb
                    END
                ) IS NULL OR o.stub_mb = (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_mb, r.stub_mb) ELSE r.state_mb END
                         ELSE o.target_mb
                    END
                ))
            AND (o.stub_spotify IS NULL OR (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_spotify, r.stub_spotify) ELSE r.state_spotify END
                         ELSE o.target_spotify
                    END
                ) IS NULL OR o.stub_spotify = (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_spotify, r.stub_spotify) ELSE r.state_spotify END
                         ELSE o.target_spotify
                    END
                ))
            AND (o.stub_tidal IS NULL OR (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_tidal, r.stub_tidal) ELSE r.state_tidal END
                         ELSE o.target_tidal
                    END
                ) IS NULL OR o.stub_tidal = (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_tidal, r.stub_tidal) ELSE r.state_tidal END
                         ELSE o.target_tidal
                    END
                ))
            AND (o.stub_qobuz IS NULL OR (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_qobuz, r.stub_qobuz) ELSE r.state_qobuz END
                         ELSE o.target_qobuz
                    END
                ) IS NULL OR o.stub_qobuz = (
                    CASE WHEN r.target_id = o.target_id
                         THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_qobuz, r.stub_qobuz) ELSE r.state_qobuz END
                         ELSE o.target_qobuz
                    END
                ))
           THEN 1 ELSE 0 END,
           CASE WHEN r.target_id = o.target_id
                THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_upc, r.stub_upc) ELSE r.state_upc END
                ELSE o.target_upc
           END,
           CASE WHEN r.target_id = o.target_id
                THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_mb, r.stub_mb) ELSE r.state_mb END
                ELSE o.target_mb
           END,
           CASE WHEN r.target_id = o.target_id
                THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_spotify, r.stub_spotify) ELSE r.state_spotify END
                ELSE o.target_spotify
           END,
           CASE WHEN r.target_id = o.target_id
                THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_tidal, r.stub_tidal) ELSE r.state_tidal END
                ELSE o.target_tidal
           END,
           CASE WHEN r.target_id = o.target_id
                THEN CASE WHEN r.keep = 1 THEN COALESCE(r.state_qobuz, r.stub_qobuz) ELSE r.state_qobuz END
                ELSE o.target_qobuz
           END,
           o.stub_upc, o.stub_mb, o.stub_spotify, o.stub_tidal, o.stub_qobuz
    FROM resolved r
    JOIN ordered o ON o.rn = r.rn + 1
)
SELECT target_id, stub_id, keep FROM resolved;

UPDATE _0133_stub_pairs
SET mergeable = COALESCE(
    (
        SELECT g.keep
        FROM _0133_stub_greedy g
        WHERE g.target_id = _0133_stub_pairs.target_id
          AND g.stub_id = _0133_stub_pairs.stub_id
    ),
    0
);

DROP TABLE IF EXISTS _0133_stub_meta;
CREATE TEMP TABLE _0133_stub_meta AS
SELECT p.stub_id,
       p.target_id,
       s.is_favorite,
       s.favorite_at,
       s.upc,
       s.spotify_id,
       s.tidal_id,
       s.qobuz_id,
       s.musicbrainz_id,
       s.release_date,
       s.cover_art_url,
       s.label
FROM _0133_stub_pairs p
JOIN albums s ON s.id = p.stub_id
WHERE p.mergeable = 1;

-- Los ids de proveedor son únicos: se liberan en el stub antes de copiarlos
-- al álbum destino.
UPDATE albums
SET spotify_id = NULL,
    tidal_id = NULL,
    qobuz_id = NULL,
    musicbrainz_id = NULL
WHERE id IN (SELECT stub_id FROM _0133_stub_meta);

UPDATE albums
SET is_favorite = 1,
    favorite_at = COALESCE(
        favorite_at,
        (
            SELECT m.favorite_at
            FROM _0133_stub_meta m
            WHERE m.target_id = albums.id
              AND m.is_favorite = 1
            ORDER BY m.stub_id ASC
            LIMIT 1
        )
    )
WHERE id IN (
    SELECT target_id
    FROM _0133_stub_meta
    WHERE is_favorite = 1
);

UPDATE albums
SET upc = (
    SELECT m.upc
    FROM _0133_stub_meta m
    WHERE m.target_id = albums.id
      AND COALESCE(TRIM(m.upc), '') <> ''
    ORDER BY m.stub_id ASC
    LIMIT 1
)
WHERE COALESCE(TRIM(upc), '') = ''
  AND id IN (
      SELECT target_id
      FROM _0133_stub_meta
      WHERE COALESCE(TRIM(upc), '') <> ''
  );

UPDATE albums
SET spotify_id = COALESCE(spotify_id, (
        SELECT m.spotify_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.spotify_id IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    tidal_id = COALESCE(tidal_id, (
        SELECT m.tidal_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.tidal_id IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    qobuz_id = COALESCE(qobuz_id, (
        SELECT m.qobuz_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.qobuz_id IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    musicbrainz_id = COALESCE(musicbrainz_id, (
        SELECT m.musicbrainz_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.musicbrainz_id IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    release_date = COALESCE(release_date, (
        SELECT m.release_date FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.release_date IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    cover_art_url = COALESCE(cover_art_url, (
        SELECT m.cover_art_url FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.cover_art_url IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    )),
    label = COALESCE(label, (
        SELECT m.label FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.label IS NOT NULL
        ORDER BY m.stub_id ASC LIMIT 1
    ))
WHERE id IN (SELECT target_id FROM _0133_stub_meta);

-- No se reinserta un enlace que B quitó: el stub pudo enlazar al artista
-- sobrante y fundirse en el mismo álbum del que se retiró. Tampoco se añade un
-- enlace que B habría quitado si ya estuviera: se aplican sus mismos criterios
-- al destino propuesto (álbum con pistas, sin pistas del artista, favorito sin
-- UPC de ese título y artista, y otro álbum homónimo con sus pistas).
INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary)
SELECT p.target_id, aa.artist_id, aa.is_primary
FROM _0133_stub_pairs p
JOIN album_artists aa ON aa.album_id = p.stub_id
WHERE p.mergeable = 1
  AND aa.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1)
  AND NOT EXISTS (
      SELECT 1
      FROM _0133_removed_links rl
      WHERE rl.album_id = p.target_id
        AND rl.artist_id = aa.artist_id
  )
  AND NOT EXISTS (
      SELECT 1
      FROM artists ar
      JOIN albums a ON a.id = p.target_id
      WHERE aa.is_primary = 1
        AND ar.id = aa.artist_id
        AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = p.target_id)
        AND NOT EXISTS (
            SELECT 1
            FROM tracks t
            JOIN track_artists ta
              ON ta.track_id = t.id
             AND ta.role = 'primary'
            WHERE t.album_id = p.target_id
              AND ta.artist_id = aa.artist_id
        )
        AND EXISTS (
            SELECT 1
            FROM favorites f
            WHERE f.item_type = 'album'
              AND COALESCE(TRIM(f.upc), '') = ''
              AND LOWER(TRIM(f.artist_name)) = LOWER(TRIM(ar.name))
              AND LOWER(TRIM(COALESCE(NULLIF(TRIM(f.album_name), ''), f.title))) = LOWER(TRIM(a.title))
        )
        AND EXISTS (
            SELECT 1
            FROM albums a2
            JOIN album_artists aa2
              ON aa2.album_id = a2.id
             AND aa2.artist_id = aa.artist_id
             AND aa2.is_primary = 1
            JOIN tracks t2 ON t2.album_id = a2.id
            JOIN track_artists ta2
              ON ta2.track_id = t2.id
             AND ta2.role = 'primary'
             AND ta2.artist_id = aa.artist_id
            WHERE a2.id <> p.target_id
              AND a2.is_compilation = 0
              AND LOWER(TRIM(a2.title)) = LOWER(TRIM(a.title))
        )
  );

DELETE FROM album_artists
WHERE album_id IN (
    SELECT stub_id FROM _0133_stub_pairs WHERE mergeable = 1
);

DELETE FROM albums
WHERE id IN (
    SELECT stub_id FROM _0133_stub_pairs WHERE mergeable = 1
)
  AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id);

DROP TABLE IF EXISTS _0133_stub_meta;
DROP TABLE IF EXISTS _0133_stub_greedy;
DROP TABLE IF EXISTS _0133_stub_candidates;
DROP TABLE IF EXISTS _0133_stub_pairs;
DROP TABLE IF EXISTS _0133_removed_links;
DROP TABLE IF EXISTS _0133_va;
