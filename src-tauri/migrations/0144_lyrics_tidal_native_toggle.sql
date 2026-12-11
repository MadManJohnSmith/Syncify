-- 0144_lyrics_tidal_native_toggle.sql
-- #762: la letra nativa de Tidal compite dentro del pipeline de descargas de
-- Tidal (ADR-0017 decisión 4). No es una Fuente del catálogo, así que no se
-- prioriza: el usuario solo la activa o la desactiva. Activa por defecto.
ALTER TABLE lyrics_config ADD COLUMN tidal_native_enabled INTEGER NOT NULL DEFAULT 1;
