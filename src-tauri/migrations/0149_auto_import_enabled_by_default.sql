-- Migration 0149: «Auto-import favorites» activado de fábrica (#782).
--
-- Las semillas de 0007 lo dejaban en FALSE mientras nada leía el ajuste. Al
-- cablearlo, la decisión SP-02 (activado por defecto) tiene que estar en la
-- BD: se enciende en todas las filas, porque hasta ahora apagarlo no hacía
-- nada.
UPDATE service_preferences
SET auto_import_enabled = TRUE, updated_at = CURRENT_TIMESTAMP;
