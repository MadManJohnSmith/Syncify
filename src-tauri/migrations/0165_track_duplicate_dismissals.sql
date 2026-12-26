-- Migration 0165 (DT-B, #516): «no es duplicado» en la vista de duplicados.
--
-- Un descarte es un par de pistas y la clave que las agrupaba. Las vistas de
-- 0131 se recrean para no enlazar los pares con un descarte vigente
-- (`undone_at IS NULL`); el clúster y el contador salen de ellas. Deshacer
-- pone `undone_at` y el par vuelve. Una clave que cambia (otro ISRC u otra
-- huella) no hereda el descarte: es otra evidencia.
--
-- Sin FK a `tracks` a propósito: es historia de una decisión humana y
-- sobrevive al borrado o la fusión de cualquiera de las dos pistas.
--
-- Upgrade: tabla nueva y vacía; no reescribe filas existentes.

CREATE TABLE IF NOT EXISTS track_duplicate_dismissals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id INTEGER NOT NULL,
    linked_track_id INTEGER NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('isrc', 'fingerprint')),
    key_value TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    undone_at TEXT,
    CHECK (track_id < linked_track_id)
);

CREATE UNIQUE INDEX uq_track_duplicate_dismissals_active
    ON track_duplicate_dismissals(track_id, linked_track_id, reason, key_value)
    WHERE undone_at IS NULL;

DROP VIEW IF EXISTS track_duplicate_clusters;
DROP VIEW IF EXISTS track_duplicate_links;

CREATE VIEW track_duplicate_links AS
SELECT DISTINCT
    a.track_id AS track_id,
    b.track_id AS linked_track_id,
    a.reason AS reason,
    a.key_value AS key_value
FROM track_duplicate_keys a
JOIN track_duplicate_keys b
  ON b.reason = a.reason
 AND b.key_value = a.key_value
 AND b.track_id <> a.track_id
WHERE NOT EXISTS (
    SELECT 1 FROM track_duplicate_dismissals d
    WHERE d.undone_at IS NULL
      AND d.track_id = MIN(a.track_id, b.track_id)
      AND d.linked_track_id = MAX(a.track_id, b.track_id)
      AND d.reason = a.reason
      AND d.key_value = a.key_value
);

CREATE VIEW track_duplicate_clusters AS
WITH RECURSIVE
    links(track_id, linked_track_id) AS MATERIALIZED (
        SELECT DISTINCT track_id, linked_track_id FROM track_duplicate_links
    ),
    reach(track_id, member_id) AS (
        SELECT DISTINCT track_id, track_id FROM links
        UNION
        SELECT reach.track_id, links.linked_track_id
        FROM reach
        JOIN links ON links.track_id = reach.member_id
    )
SELECT track_id, MIN(member_id) AS cluster_id
FROM reach
GROUP BY track_id;

-- Registro de decisiones (0164): descartar y deshacer son ejemplos negativos
-- y su retirada. `shown.tracks` son los dos ids; `shown.details`, lo que
-- identificaba a las pistas (`json()` evita que el array viaje como texto).
CREATE TRIGGER decision_log_track_dismissal AFTER INSERT ON track_duplicate_dismissals
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('track_duplicate', NEW.track_id, 'dismissed', json_object(
        'reason', NEW.reason, 'key_value', NEW.key_value,
        'tracks', json_array(NEW.track_id, NEW.linked_track_id),
        'details', json((SELECT json_group_array(json_object('track_id', t.id, 'title', t.title,
            'artist', (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                       WHERE ta.track_id = t.id
                       ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, a.name LIMIT 1),
            'album', (SELECT al.title FROM albums al WHERE al.id = t.album_id),
            'duration_ms', t.duration_ms, 'isrc', t.isrc))
            FROM tracks t WHERE t.id IN (NEW.track_id, NEW.linked_track_id)))));
END;

CREATE TRIGGER decision_log_track_dismissal_undo
AFTER UPDATE OF undone_at ON track_duplicate_dismissals
WHEN OLD.undone_at IS NULL AND NEW.undone_at IS NOT NULL
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('track_duplicate', NEW.track_id, 'undone', json_object(
        'reason', NEW.reason, 'key_value', NEW.key_value,
        'tracks', json_array(NEW.track_id, NEW.linked_track_id)));
END;
