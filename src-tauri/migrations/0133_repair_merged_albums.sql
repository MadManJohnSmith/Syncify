-- Migración 0133 (issue #505, seguimiento de #488): reparar en BDs existentes
-- los álbumes que quedaron fundidos por título.
--
-- #488 corrigió las tres rutas que creaban la mezcla, pero no las filas ya
-- escritas. Esta migración repara solo lo que se puede demostrar con datos:
--
--   A. Filas de compilación / Various Artists que pegaron dos ediciones del
--      mismo título. La firma inequívoca es una posición de disco repetida
--      ocupada por artistas primarios distintos: una edición coherente no
--      puede tener dos pistas en el mismo (disco, número). Esas pistas se
--      reparten por artista primario de pista en álbumes propios.
--   B. Álbumes a los que un favorito sin UPC añadió el artista de otro
--      homónimo. Se detecta con la fila de `favorites` (título + artista, sin
--      UPC) y se quita el enlace sobrante de `album_artists`, moviendo el
--      favorito al álbum homónimo correcto del mismo artista.
--   C. Stubs vacíos (`is_stub = 1`) duplicados del álbum importado del mismo
--      artista y título. Se funden en el álbum con pistas conservando favorito,
--      UPC e identificadores de proveedor.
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
      -- Posición repetida en el mismo disco con artistas primarios distintos:
      -- dos listas de pistas pegadas una detrás de otra.
      SELECT 1
      FROM tracks t
      JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
      WHERE t.album_id = a.id
        AND t.track_number IS NOT NULL
      GROUP BY COALESCE(t.disc_number, 1), t.track_number
      -- Varias pistas distintas en la misma posición: una sola colaboración
      -- con dos artistas primarios no es una fusión.
      HAVING COUNT(DISTINCT ta.artist_id) > 1 AND COUNT(DISTINCT t.id) > 1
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

DROP TABLE IF EXISTS _0133_split_targets;
CREATE TEMP TABLE _0133_split_targets AS
SELECT source_id,
       artist_id,
       CAST(NULL AS INTEGER) AS target_id,
       CAST(0 AS INTEGER) AS new_album_id
FROM _0133_split_tracks
GROUP BY source_id, artist_id;

-- Reutiliza el álbum homónimo del artista si ya existe (el que creó la
-- importación correcta), sin tocar filas de compilación.
UPDATE _0133_split_targets
SET target_id = (
    SELECT a.id
    FROM albums a
    JOIN album_artists aa
      ON aa.album_id = a.id
     AND aa.artist_id = _0133_split_targets.artist_id
     AND aa.is_primary = 1
    WHERE a.id <> _0133_split_targets.source_id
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
  AND id IN (SELECT source_id FROM _0133_fused);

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
-- con pistas también esté favorito con el mismo título.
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
        AND EXISTS (
            SELECT 1
            FROM tracks t
            JOIN track_artists ta
              ON ta.track_id = t.id
             AND ta.role = 'primary'
            WHERE t.album_id = albums.id AND ta.artist_id = aa.artist_id
        )
  );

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

DROP TABLE IF EXISTS _0133_stub_pairs;
CREATE TEMP TABLE _0133_stub_pairs AS
SELECT s.id AS stub_id,
       (
           SELECT a.id
           FROM albums a
           JOIN album_artists aa
             ON aa.album_id = a.id
            AND aa.is_primary = 1
           JOIN album_artists sa
             ON sa.album_id = s.id
            AND sa.artist_id = aa.artist_id
            AND sa.is_primary = 1
           WHERE a.id <> s.id
             AND LOWER(TRIM(a.title)) = LOWER(TRIM(s.title))
             AND a.is_compilation = 0
             AND COALESCE(a.is_stub, 0) = 0
             AND aa.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1)
             AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)
           ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) DESC,
                    a.id ASC
           LIMIT 1
       ) AS target_id
FROM albums s
WHERE s.is_stub = 1
  AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = s.id);

ALTER TABLE _0133_stub_pairs ADD COLUMN mergeable INTEGER NOT NULL DEFAULT 0;

-- Solo se borra el stub si sus identificadores de proveedor no chocan con los
-- del álbum destino; así no se pierde identidad de servicio.
UPDATE _0133_stub_pairs
SET mergeable = COALESCE(
    (
        SELECT CASE
            WHEN (s.musicbrainz_id IS NULL OR t.musicbrainz_id IS NULL OR s.musicbrainz_id = t.musicbrainz_id)
             AND (s.spotify_id IS NULL OR t.spotify_id IS NULL OR s.spotify_id = t.spotify_id)
             AND (s.tidal_id IS NULL OR t.tidal_id IS NULL OR s.tidal_id = t.tidal_id)
             AND (s.qobuz_id IS NULL OR t.qobuz_id IS NULL OR s.qobuz_id = t.qobuz_id)
             AND (COALESCE(TRIM(s.upc), '') = '' OR COALESCE(TRIM(t.upc), '') = ''
                  OR TRIM(s.upc) = TRIM(t.upc))
            THEN 1 ELSE 0
        END
        FROM albums s, albums t
        WHERE s.id = _0133_stub_pairs.stub_id
          AND t.id = _0133_stub_pairs.target_id
    ),
    0
)
WHERE target_id IS NOT NULL;

-- Un solo stub por destino: los demás se quedan para no perder sus ids.
UPDATE _0133_stub_pairs
SET mergeable = 0
WHERE mergeable = 1
  AND stub_id <> (
      SELECT MIN(p2.stub_id)
      FROM _0133_stub_pairs p2
      WHERE p2.target_id = _0133_stub_pairs.target_id
        AND p2.mergeable = 1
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
        WHERE m.target_id = albums.id AND m.spotify_id IS NOT NULL LIMIT 1
    )),
    tidal_id = COALESCE(tidal_id, (
        SELECT m.tidal_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.tidal_id IS NOT NULL LIMIT 1
    )),
    qobuz_id = COALESCE(qobuz_id, (
        SELECT m.qobuz_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.qobuz_id IS NOT NULL LIMIT 1
    )),
    musicbrainz_id = COALESCE(musicbrainz_id, (
        SELECT m.musicbrainz_id FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.musicbrainz_id IS NOT NULL LIMIT 1
    )),
    release_date = COALESCE(release_date, (
        SELECT m.release_date FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.release_date IS NOT NULL LIMIT 1
    )),
    cover_art_url = COALESCE(cover_art_url, (
        SELECT m.cover_art_url FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.cover_art_url IS NOT NULL LIMIT 1
    )),
    label = COALESCE(label, (
        SELECT m.label FROM _0133_stub_meta m
        WHERE m.target_id = albums.id AND m.label IS NOT NULL LIMIT 1
    ))
WHERE id IN (SELECT target_id FROM _0133_stub_meta);

INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary)
SELECT p.target_id, aa.artist_id, aa.is_primary
FROM _0133_stub_pairs p
JOIN album_artists aa ON aa.album_id = p.stub_id
WHERE p.mergeable = 1
  AND aa.artist_id <> COALESCE((SELECT va_id FROM _0133_va), -1);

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
DROP TABLE IF EXISTS _0133_stub_pairs;
DROP TABLE IF EXISTS _0133_va;
