-- Migración 0151 (#817, #816): tres reparaciones que la auditoría #802
-- verificó sobre una copia de la biblioteca real.
--
--   A. ISRC en minúsculas (49 pistas). 0064 los dejó en mayúsculas, pero
--      varias rutas de importación siguen escribiéndolos tal cual llegan.
--      Se normalizan las filas existentes y se instalan dos disparadores para
--      que ninguna ruta, presente o futura, vuelva a escribirlos sin
--      normalizar. Solo se reescribe si ninguna otra fila ya tiene el código
--      normalizado (el índice único es NOCASE, pero no ignora guiones ni
--      espacios): la que choca queda como está y la ve el detector de
--      duplicados, que sí compara el código canónico.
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
SET isrc = UPPER(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''))
WHERE isrc IS NOT NULL
  AND TRIM(isrc) <> ''
  AND isrc <> UPPER(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', ''))
  AND NOT EXISTS (
      SELECT 1 FROM tracks o
      WHERE o.id <> tracks.id
        AND o.isrc IS NOT NULL
        AND UPPER(REPLACE(REPLACE(TRIM(o.isrc), '-', ''), ' ', ''))
            = UPPER(REPLACE(REPLACE(TRIM(tracks.isrc), '-', ''), ' ', ''))
  );

CREATE TRIGGER trg_tracks_normalize_isrc_ins
AFTER INSERT ON tracks
FOR EACH ROW
WHEN NEW.isrc IS NOT NULL
 AND TRIM(NEW.isrc) <> ''
 AND NEW.isrc <> UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
BEGIN
    UPDATE tracks
    SET isrc = UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
    WHERE id = NEW.id
      AND NOT EXISTS (
          SELECT 1 FROM tracks o
          WHERE o.id <> NEW.id
            AND o.isrc IS NOT NULL
            AND UPPER(REPLACE(REPLACE(TRIM(o.isrc), '-', ''), ' ', ''))
                = UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
      );
END;

CREATE TRIGGER trg_tracks_normalize_isrc_upd
AFTER UPDATE OF isrc ON tracks
FOR EACH ROW
WHEN NEW.isrc IS NOT NULL
 AND TRIM(NEW.isrc) <> ''
 AND NEW.isrc <> UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
BEGIN
    UPDATE tracks
    SET isrc = UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
    WHERE id = NEW.id
      AND NOT EXISTS (
          SELECT 1 FROM tracks o
          WHERE o.id <> NEW.id
            AND o.isrc IS NOT NULL
            AND UPPER(REPLACE(REPLACE(TRIM(o.isrc), '-', ''), ' ', ''))
                = UPPER(REPLACE(REPLACE(TRIM(NEW.isrc), '-', ''), ' ', ''))
      );
END;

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
