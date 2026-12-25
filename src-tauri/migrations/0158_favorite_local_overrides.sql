-- Migration 0158: L-65 — el corazón manda sobre la sync.
--
-- Al tocar un corazón, Syncify intenta llevar el cambio al servicio
-- (Qobuz, Tidal, Spotify…). Cuando no puede (sin servicio enlazado, servicio
-- sin API para ese tipo, fallo de red), el cambio queda como decisión local:
--   * is_favorite = 0: un "off" local que la próxima sync no debe revertir.
--   * is_favorite = 1 y local_only = 1: un "Local favorite" que la sync o
--     la reconciliación de favoritos tampoco deben apagar.
-- Si el servicio aceptó el cambio no hay fila: manda el servicio.
CREATE TABLE IF NOT EXISTS favorite_local_overrides (
    entity_type TEXT NOT NULL CHECK (entity_type IN ('track', 'album', 'artist')),
    entity_id INTEGER NOT NULL,
    is_favorite INTEGER NOT NULL CHECK (is_favorite IN (0, 1)),
    local_only INTEGER NOT NULL DEFAULT 0 CHECK (local_only IN (0, 1)),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (entity_type, entity_id)
);

-- Cualquier escritura posterior (sync de cada servicio, enriquecimiento,
-- MusicBrainz) que vuelva a encender un favorito apagado a mano se deshace
-- aquí, sin tocar cada camino de escritura. Los triggers no se encadenan
-- (recursive_triggers está apagado), así que el UPDATE interno no reentra.
CREATE TRIGGER IF NOT EXISTS trg_tracks_favorite_local_off
AFTER UPDATE OF is_favorite ON tracks
WHEN NEW.is_favorite = 1 AND OLD.is_favorite = 0
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'track' AND o.entity_id = NEW.id AND o.is_favorite = 0)
BEGIN
    UPDATE tracks SET is_favorite = 0, favorite_at = NULL WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_albums_favorite_local_off
AFTER UPDATE OF is_favorite ON albums
WHEN NEW.is_favorite = 1 AND OLD.is_favorite = 0
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'album' AND o.entity_id = NEW.id AND o.is_favorite = 0)
BEGIN
    UPDATE albums SET is_favorite = 0, favorite_at = NULL WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_artists_favorite_local_off
AFTER UPDATE OF is_favorite ON artists
WHEN NEW.is_favorite = 1 AND OLD.is_favorite = 0
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'artist' AND o.entity_id = NEW.id AND o.is_favorite = 0)
BEGIN
    UPDATE artists SET is_favorite = 0, favorite_at = NULL WHERE id = NEW.id;
END;

-- Y al revés: un "Local favorite" no lo apaga una sync que no lo encuentra
-- en el servicio.
CREATE TRIGGER IF NOT EXISTS trg_tracks_favorite_local_on
AFTER UPDATE OF is_favorite ON tracks
WHEN NEW.is_favorite = 0 AND OLD.is_favorite = 1
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'track' AND o.entity_id = NEW.id AND o.is_favorite = 1)
BEGIN
    UPDATE tracks SET is_favorite = 1, favorite_at = OLD.favorite_at WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_albums_favorite_local_on
AFTER UPDATE OF is_favorite ON albums
WHEN NEW.is_favorite = 0 AND OLD.is_favorite = 1
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'album' AND o.entity_id = NEW.id AND o.is_favorite = 1)
BEGIN
    UPDATE albums SET is_favorite = 1, favorite_at = OLD.favorite_at WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_artists_favorite_local_on
AFTER UPDATE OF is_favorite ON artists
WHEN NEW.is_favorite = 0 AND OLD.is_favorite = 1
 AND EXISTS (SELECT 1 FROM favorite_local_overrides o
             WHERE o.entity_type = 'artist' AND o.entity_id = NEW.id AND o.is_favorite = 1)
BEGIN
    UPDATE artists SET is_favorite = 1, favorite_at = OLD.favorite_at WHERE id = NEW.id;
END;

-- Borrar la entidad borra su decisión (un id reutilizado no la hereda).
CREATE TRIGGER IF NOT EXISTS trg_tracks_favorite_override_cleanup
AFTER DELETE ON tracks
BEGIN
    DELETE FROM favorite_local_overrides WHERE entity_type = 'track' AND entity_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_albums_favorite_override_cleanup
AFTER DELETE ON albums
BEGIN
    DELETE FROM favorite_local_overrides WHERE entity_type = 'album' AND entity_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_artists_favorite_override_cleanup
AFTER DELETE ON artists
BEGIN
    DELETE FROM favorite_local_overrides WHERE entity_type = 'artist' AND entity_id = OLD.id;
END;
