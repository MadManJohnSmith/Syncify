-- Migration 0135: descarga cuyo fichero ya no está en disco (#647, #674).
--
-- `missing_since` marca, sin borrar nada, una fila de `downloads` cuyo
-- fichero desapareció fuera de la app. La pone la recuperación de arranque
-- solo cuando puede probar la ausencia (la carpeta que lo contenía existe y
-- no está vacía: un disco desmontado no cuenta como borrado) y la quita en
-- cuanto el fichero vuelve. NULL = presente o sin comprobar.
--
-- La fila se conserva: calidad, procedencia y ruta siguen ahí para la purga
-- asistida de la reconciliación física, que pide confirmación.
ALTER TABLE downloads ADD COLUMN missing_since TEXT;

-- Una entrega nueva escribe `file_path` (re-descarga, reubicación, relink):
-- desde ese momento la fila vuelve a apuntar a un fichero que existe.
CREATE TRIGGER trg_downloads_clear_missing_on_path
AFTER UPDATE OF file_path ON downloads
FOR EACH ROW
WHEN NEW.missing_since IS NOT NULL
BEGIN
    UPDATE downloads SET missing_since = NULL WHERE id = NEW.id;
END;
