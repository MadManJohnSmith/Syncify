-- Migration 0122 (72a, issue #406; ADR-0006 decisiones 2, 6, 12-13, 24 y 29):
-- almacén de la cuarentena del modo espejo.
--
-- La cuarentena es una MARCA sobre una fila que ya existe, no un estado de la
-- fila marcada: ninguna columna de `library_memberships`, `playlist_sources`,
-- `playlists`, `playlist_tracks`, `library_entries`, `tracks`,
-- `track_sources` ni `downloads` cambia al entrar o salir de cuarentena, y
-- nada se borra (ADR-0006 decisión 2). Retirar la marca es borrar SU fila de
-- `sync_quarantine`; la entidad marcada queda exactamente como estaba.
--
-- Dos tipos de entidad, cada uno con su FK real:
--
-- - `membership_id` → `library_memberships(id)`: una pertenencia (cuenta,
--   Track, colección de origen) que el proveedor ya no devuelve. Cubre el
--   favorito desmarcado (`collection_type = 'favorite'`), la pista retirada
--   de una playlist (`'playlist'` con el id local de la playlist) y las bajas
--   de álbum o artista. La pista, sus fuentes y su audio no se tocan.
-- - `playlist_source_id` → `playlist_sources(id)`: una playlist que la cuenta
--   ya no expone. La identidad dentro del servicio es (cuenta,
--   `service_playlist_id`) (ADR-0006 decisión 15), que es justo la fila de
--   `playlist_sources`; una playlist con fuentes de varias cuentas sigue viva
--   mientras alguna de ellas lo esté.
--
-- Las FK son ON DELETE CASCADE a propósito: si otra ruta borra la fila
-- marcada (reset de cuenta, fusión de pistas del dedup ISRC), la marca se va
-- con ella. Una marca huérfana ocultaría una pertenencia recreada después por
-- el modo «solo importar», que no concilia y nunca la retiraría. Las escrituras
-- de esas dos tablas son `INSERT OR IGNORE` y `ON CONFLICT DO UPDATE`, que
-- conservan el `id`: la marca sobrevive a cada corrida que repite la fila.
--
-- `quarantined_at` es la fecha de la evidencia (decisión 29): la primera vez
-- que la conciliación vio la ausencia. Repetir la marca no la mueve. No hay
-- poda por antigüedad (decisión 33).
--
-- Upgrade: tabla nueva, vacía. No lee ni reescribe filas existentes, así que
-- una BD con datos sale de 0121 a 0122 con todo visible como antes.

CREATE TABLE sync_quarantine (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    membership_id INTEGER REFERENCES library_memberships(id) ON DELETE CASCADE,
    playlist_source_id INTEGER REFERENCES playlist_sources(id) ON DELETE CASCADE,
    quarantined_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK ((membership_id IS NULL) <> (playlist_source_id IS NULL))
);

-- Una marca como mucho por entidad: la conciliación es idempotente.
CREATE UNIQUE INDEX uq_sync_quarantine_membership
    ON sync_quarantine(membership_id) WHERE membership_id IS NOT NULL;
CREATE UNIQUE INDEX uq_sync_quarantine_playlist_source
    ON sync_quarantine(playlist_source_id) WHERE playlist_source_id IS NOT NULL;

-- La conciliación de una colección filtra pertenencias por
-- (cuenta, tipo, colección); el índice único de 0112 empieza por
-- (account_id, track_id) y no sirve para ese recorrido.
CREATE INDEX idx_library_memberships_account_collection
    ON library_memberships(account_id, collection_type, collection_id);
