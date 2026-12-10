-- Migration 0136: índice del orden por defecto de la Biblioteca (#626).
--
-- La consulta de ids de página (`query_library`, orden «fecha de añadido»
-- descendente) ordena por el centinela «sin fecha», la fecha materializada y
-- el título sin mayúsculas. Ningún índice resolvía esas expresiones: cada
-- página evaluaba el filtro de pertenencia viva sobre TODAS las pistas y las
-- ordenaba en un B-tree temporal, aunque pidiera 100 filas.
--
-- Con las tres primeras claves del ORDER BY en un índice (mismas expresiones,
-- en el mismo orden y dirección que `order_clause` en
-- `commands/library_query.rs`), SQLite recorre el índice, evalúa el filtro
-- solo hasta llenar la página y ordena aparte únicamente los desempates
-- (artista e id). Si cambian esas expresiones, este índice deja de servir: lo
-- vigila `tests/library_query_shape_test.rs`.
CREATE INDEX IF NOT EXISTS idx_tracks_library_order ON tracks(
    (library_added_at IS NULL OR library_added_at = ''),
    COALESCE(library_added_at, '') DESC,
    title COLLATE NOCASE
);
