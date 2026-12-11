-- #664: la fila de cola guarda qué ruta se intentó, también cuando falla.
-- `effective_service`, `effective_service_track_id` y `match_method` ya
-- existían; faltaba el release del ítem del proveedor.
--
-- Solo se añaden columnas anulables: las filas existentes se conservan y
-- quedan en NULL («no se sabe»).
ALTER TABLE download_queue ADD COLUMN effective_release_id TEXT;
ALTER TABLE download_queue ADD COLUMN effective_release_title TEXT;
