-- Migration 0132 (issue #82; ADR-0006 decisiones 11-14 y 32): índices para
-- las consultas del sync a escala (30.000 pistas, 192.000 pertenencias).
--
-- Solo añade índices: no cambia filas ni restricciones, así que el upgrade de
-- una BD con datos es la construcción de dos índices y nada más.
--
-- ── Pertenencia de una pista a una colección concreta ───────────────────
-- La fila de playlist y el listado de biblioteca preguntan «¿esta pista tiene
-- pertenencia de playlist en ESTA playlist?» (`sync_quarantine.rs`: la marca
-- de hueco de `PLAYLIST_ENTRIES_BASE` y el NOT EXISTS de
-- `library_tracks_base`). Con `idx_library_memberships_collection`
-- (collection_type, collection_id) cada consulta recorría todas las
-- pertenencias de la playlist: con ~300 por playlist, una playlist entera
-- costaba ~300² filas leídas. Añadir `track_id` al final la vuelve una
-- búsqueda puntual. El índice antiguo se conserva: es prefijo de este y
-- otros planes lo citan.
CREATE INDEX IF NOT EXISTS idx_library_memberships_collection_track
    ON library_memberships(collection_type, collection_id, track_id);

-- ── Errores por corrida ─────────────────────────────────────────────────
-- `sync_run_errors.run_id` no tenía índice: la poda de corridas
-- (`runs::prune_runs`, decisión 22) borra en cascada los errores de cada
-- corrida podada, y SQLite busca los hijos de la FK con
-- `WHERE run_id = ?`, que sin índice es un recorrido completo por corrida.
CREATE INDEX IF NOT EXISTS idx_sync_run_errors_run
    ON sync_run_errors(run_id);
