-- Migración 0151 (#817, #816): tres reparaciones que la auditoría #802
-- verificó sobre una copia de la biblioteca real.
--
--   A. ISRC en minúsculas (49 pistas). 0064 los dejó en mayúsculas, pero
--      varias rutas de importación siguen escribiéndolos tal cual llegan.
--      Se pasan a mayúsculas las filas existentes, sin quitar guiones ni
--      espacios: el valor guardado sigue siendo el que llegó salvo por la
--      caja. Sin disparadores: las rutas que guardan el ISRC tal cual (y los
--      tests que lo exigen) no cambian; el detector de duplicados ya compara
--      el código canónico.
--
--   B. Álbumes sin ninguna pista y sin `is_stub` (8 375 en la copia, 191
--      favoritos). Un álbum favorito se importa sin pistas: es esperable y no
--      se borra. Se marcan como stub todos los que no tienen pista propia ni
--      enlazada por una fusión (`track_album_links`), para que los
--      contadores y las listas los traten como lo que son. Los disparadores
--      de 0078 los desmarcan cuando recibe una pista. No se borra nada.
--
--   C. El mismo artista dos veces en una pista con el mismo rol
--      ('Albert Hammond Jr' y 'Albert Hammond Jr.'): 41 pistas, origen de los
--      créditos duplicados que rompieron la verificación de entrega (#796).
--      Un disparador descarta la segunda fila si el nombre solo difiere en
--      mayúsculas, puntos o espacios y los ids externos no se contradicen.
--      Con menos de cuatro letras no actúa: 'Air' y 'A.I.R.' son artistas
--      distintos.

-- ============================================================================
-- A. ISRC canónico
-- ============================================================================

UPDATE tracks
SET isrc = UPPER(isrc)
WHERE isrc IS NOT NULL
  AND isrc <> UPPER(isrc)
  AND NOT EXISTS (
      SELECT 1 FROM tracks o
      WHERE o.id <> tracks.id
        AND o.isrc IS NOT NULL
        AND UPPER(o.isrc) = UPPER(tracks.isrc)
  );

-- ============================================================================
-- B. Álbumes vacíos
-- ============================================================================

UPDATE albums
SET is_stub = 1
WHERE COALESCE(is_stub, 0) = 0
  AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id)
  AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = albums.id);

-- ============================================================================
-- C. Artista repetido en una pista
-- ============================================================================

CREATE TRIGGER trg_track_artists_skip_variant_duplicate
BEFORE INSERT ON track_artists
FOR EACH ROW
WHEN EXISTS (
    SELECT 1
    FROM artists new_artist
    JOIN track_artists existing
      ON existing.track_id = NEW.track_id
     AND COALESCE(existing.role, '') = COALESCE(NEW.role, '')
     AND existing.artist_id <> NEW.artist_id
    JOIN artists old_artist ON old_artist.id = existing.artist_id
    WHERE new_artist.id = NEW.artist_id
      AND LENGTH(REPLACE(REPLACE(REPLACE(LOWER(new_artist.name), '.', ''), ' ', ''), '-', '')) >= 4
      AND REPLACE(REPLACE(REPLACE(LOWER(new_artist.name), '.', ''), ' ', ''), '-', '')
        = REPLACE(REPLACE(REPLACE(LOWER(old_artist.name), '.', ''), ' ', ''), '-', '')
      AND NOT (new_artist.spotify_id IS NOT NULL AND old_artist.spotify_id IS NOT NULL
               AND new_artist.spotify_id <> old_artist.spotify_id)
      AND NOT (new_artist.musicbrainz_id IS NOT NULL AND old_artist.musicbrainz_id IS NOT NULL
               AND new_artist.musicbrainz_id <> old_artist.musicbrainz_id)
      AND NOT (new_artist.tidal_id IS NOT NULL AND old_artist.tidal_id IS NOT NULL
               AND new_artist.tidal_id <> old_artist.tidal_id)
      AND NOT (new_artist.qobuz_id IS NOT NULL AND old_artist.qobuz_id IS NOT NULL
               AND new_artist.qobuz_id <> old_artist.qobuz_id)
)
BEGIN
    SELECT RAISE(IGNORE);
END;
