-- #673: el enriquecimiento actualizaba la BD pero no reescribía las etiquetas
-- del fichero (género, sello, MBID, ReplayGain...). Dos ajustes gobiernan ahora
-- esa escritura:
--
-- * write_enriched_tags_to_downloads: ficheros que descargó Syncify. Por
--   defecto ACTIVADO (decisión del dueño, 2026-12-11).
-- * write_enriched_tags_to_external: ficheros importados de la biblioteca local
--   (downloads.effective_service = 'local'). Por defecto APAGADO.
--
-- Solo se añaden columnas con default: una BD existente conserva la fila y
-- cada ajuste aterriza en su valor de fábrica.
ALTER TABLE metadata_preferences
    ADD COLUMN write_enriched_tags_to_downloads INTEGER NOT NULL DEFAULT 1;
ALTER TABLE metadata_preferences
    ADD COLUMN write_enriched_tags_to_external INTEGER NOT NULL DEFAULT 0;
