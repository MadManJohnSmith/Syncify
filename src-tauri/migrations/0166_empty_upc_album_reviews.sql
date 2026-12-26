-- Migration 0166 (ADR-0027 §6, ADR-0028 §4): los álbumes vacíos con UPC van a
-- Reviews.
--
-- La cola no se guarda: se calcula al leer. Aquí solo queda la decisión humana
-- «conservar» o «descartar», con el UPC que se vio y la clase que tenía. Un UPC
-- distinto es otra evidencia y no hereda la decisión. Deshacer pone
-- `undone_at` y el álbum vuelve a la cola.
--
-- Sin FK a `albums` a propósito: es historia de una decisión humana y
-- sobrevive a la fusión del álbum (`albums.id` es AUTOINCREMENT: no se reusa).
--
-- Upgrade: tabla nueva y vacía; no reescribe filas existentes.

CREATE TABLE IF NOT EXISTS empty_upc_album_decisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    album_id INTEGER NOT NULL,
    upc_key TEXT NOT NULL CHECK (length(trim(upc_key)) > 0),
    decision TEXT NOT NULL CHECK (decision IN ('kept', 'dismissed')),
    reason TEXT NOT NULL CHECK (reason IN ('linkable', 'ambiguous', 'no_twin')),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    undone_at TEXT
);

CREATE UNIQUE INDEX uq_empty_upc_album_decisions_active
    ON empty_upc_album_decisions(album_id, upc_key)
    WHERE undone_at IS NULL;

-- Registro de decisiones (0164).
CREATE TRIGGER decision_log_empty_upc_album AFTER INSERT ON empty_upc_album_decisions
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('empty_upc_album', NEW.album_id, NEW.decision, json_object(
        'upc', NEW.upc_key, 'reason', NEW.reason,
        'title', (SELECT al.title FROM albums al WHERE al.id = NEW.album_id),
        'artist', (SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id
                   WHERE aa.album_id = NEW.album_id
                   ORDER BY aa.is_primary DESC, aa.artist_id LIMIT 1)));
END;

CREATE TRIGGER decision_log_empty_upc_album_undo
AFTER UPDATE OF undone_at ON empty_upc_album_decisions
WHEN OLD.undone_at IS NULL AND NEW.undone_at IS NOT NULL
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('empty_upc_album', NEW.album_id, 'undone', json_object(
        'upc', NEW.upc_key, 'reason', NEW.reason));
END;
