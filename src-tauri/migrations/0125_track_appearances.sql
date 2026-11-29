-- Migration 0125 (issue #77; ADR-0006 decisiones 26, 29 y 33; ADR-0005):
-- registro de apariciones de pistas en playlists remotas.
--
-- Una aparición es la evidencia de que una cuenta vio una pista en una de sus
-- playlists del proveedor: pista, cuenta, servicio, posición y fechas de la
-- primera y la última observación. Alimenta el enrutado de descargas del
-- ADR-0005 (decisión 26) y no es pertenencia de biblioteca: esa sigue en
-- `library_memberships` (0112).
--
-- Origen: `playlist_source_id` → `playlist_sources(id)`, la identidad
-- (cuenta, `service_playlist_id`) de la playlist dentro del servicio
-- (decisión 15). `account_id` y `service_id` se copian de esa fila al
-- escribir para que el enrutado filtre por pista y servicio sin pasar por la
-- playlist.
--
-- Identidad: una aparición por (origen, pista). Volver a ver la pista en otra
-- posición actualiza la fila; una pista repetida en la misma playlist es una
-- sola aparición con su primera posición.
--
-- Cuarentena (decisión 29): NO hay columna de estado. La aparición sigue a su
-- origen: queda en cuarentena mientras la fuente de la playlist tenga marca en
-- `sync_quarantine` (0122) o la cuenta esté sin sesión por cierre de sesión
-- (`accounts.invalid_reason = 'logged_out'`, ADR-0007 decisión 9). Retirar
-- la marca o reautenticar la restaura sin tocar esta tabla. La lectura vive en
-- `services/track_appearances.rs`.
--
-- Sin poda (decisión 33): ninguna ruta borra apariciones por antigüedad. Las
-- FK CASCADE solo actúan si desaparece la fila de la que la aparición es
-- evidencia: la pista (fusión de duplicados) o la fuente y la cuenta al
-- ELIMINAR la cuenta (ADR-0007 decisión 3: eliminar quita sus entradas).
--
-- Upgrade: tabla nueva. El backfill traslada la evidencia ya observada para
-- que una BD con playlists sincronizadas no arranque sin apariciones:
-- 1. la última observación del proveedor (`playlist_sources.provider_track_ids`,
--    0120), lista ordenada de track_id locales; un valor corrupto o que no
--    sea un array de enteros se ignora;
-- 2. para las fuentes sin esa huella, las pertenencias de playlist de su
--    cuenta (0112) con la posición de `playlist_tracks`.
-- Ninguna fila existente se lee para reescribirla.

CREATE TABLE track_appearances (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    playlist_source_id INTEGER NOT NULL REFERENCES playlist_sources(id) ON DELETE CASCADE,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    first_seen_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_seen_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (playlist_source_id, track_id)
);

-- Consulta del enrutado: apariciones de una pista en un servicio.
CREATE INDEX idx_track_appearances_track_service
    ON track_appearances(track_id, service_id);
CREATE INDEX idx_track_appearances_account
    ON track_appearances(account_id);

-- Backfill 1: huella del proveedor (posición 1-based en el orden observado).
INSERT OR IGNORE INTO track_appearances
    (track_id, playlist_source_id, account_id, service_id, position, first_seen_at, last_seen_at)
SELECT CAST(j.value AS INTEGER), ps.id, ps.account_id, ps.service_id,
       MIN(CAST(j.key AS INTEGER)) + 1,
       COALESCE(ps.provider_snapshot_at, ps.synced_at, CURRENT_TIMESTAMP),
       COALESCE(ps.provider_snapshot_at, ps.synced_at, CURRENT_TIMESTAMP)
FROM playlist_sources ps,
     json_each(CASE WHEN (CASE WHEN json_valid(ps.provider_track_ids)
                               THEN json_type(ps.provider_track_ids) END) = 'array'
                    THEN ps.provider_track_ids ELSE '[]' END) j
WHERE j.type = 'integer'
  AND EXISTS (SELECT 1 FROM tracks t WHERE t.id = CAST(j.value AS INTEGER))
GROUP BY ps.id, CAST(j.value AS INTEGER);

-- Backfill 2: fuentes sin huella, desde las pertenencias de playlist de su
-- cuenta y la posición local de la pista.
INSERT OR IGNORE INTO track_appearances
    (track_id, playlist_source_id, account_id, service_id, position, first_seen_at, last_seen_at)
SELECT lm.track_id, ps.id, ps.account_id, ps.service_id,
       MIN(pt.position),
       MIN(lm.created_at),
       COALESCE(ps.synced_at, MIN(lm.created_at))
FROM playlist_sources ps
JOIN library_memberships lm
  ON lm.collection_type = 'playlist'
 AND lm.collection_id = ps.playlist_id
 AND lm.account_id = ps.account_id
JOIN playlist_tracks pt
  ON pt.playlist_id = ps.playlist_id
 AND pt.track_id = lm.track_id
 AND pt.position >= 0
WHERE IFNULL(CASE WHEN json_valid(ps.provider_track_ids)
                   THEN json_type(ps.provider_track_ids) END, '') <> 'array'
GROUP BY ps.id, lm.track_id;
