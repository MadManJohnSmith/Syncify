-- Migration 0167 (docs/features/track-browser.md, «Ediciones mezcladas, por
-- pista»): la elección de edición por álbum, la versión elegida por hueco y el
-- historial de exportaciones para deshacer.
--
-- `group_key` es el título base más el artista (normalizados), no un id de
-- `albums`: sobrevive a una sincronización que cree o fusione filas.
--
-- Sin FK a `albums` ni a `tracks` a propósito: es historia de decisiones
-- humanas. Una elección cuya pista ya no está se ignora al leer.
--
-- Upgrade: tablas nuevas y vacías; no reescribe filas existentes.

CREATE TABLE IF NOT EXISTS album_edition_preferences (
    group_key TEXT PRIMARY KEY CHECK (length(trim(group_key)) > 0),
    mode TEXT NOT NULL DEFAULT 'unified_auto'
        CHECK (mode IN ('unified_auto', 'single_edition', 'mixed', 'separate')),
    base_album_id INTEGER,
    export_layout TEXT NOT NULL DEFAULT 'unified'
        CHECK (export_layout IN ('unified', 'by_edition')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS album_edition_track_choices (
    group_key TEXT NOT NULL,
    slot_key TEXT NOT NULL CHECK (length(trim(slot_key)) > 0),
    track_id INTEGER NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (group_key, slot_key)
);

-- Una exportación se apunta entera (`applying`) ANTES de tocar el disco, así
-- un corte a media operación se puede deshacer.
CREATE TABLE IF NOT EXISTS album_export_operations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    group_key TEXT NOT NULL,
    album_id INTEGER NOT NULL,
    layout TEXT NOT NULL CHECK (layout IN ('unified', 'by_edition')),
    library_root TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'applying'
        CHECK (status IN ('applying', 'applied', 'undone')),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    undone_at TEXT
);

CREATE INDEX idx_album_export_operations_group
    ON album_export_operations(group_key, status);

-- `old_tags`: ALBUM, ALBUMARTIST, número de pista y de disco tal como estaban,
-- con sus claves originales; `new_tags`: lo que se escribió. NULL en lo que no
-- se reetiqueta (letras, portada, formatos sin soporte).
CREATE TABLE IF NOT EXISTS album_export_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_id INTEGER NOT NULL
        REFERENCES album_export_operations(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('audio', 'lyrics', 'cover')),
    download_id INTEGER,
    old_path TEXT NOT NULL,
    new_path TEXT NOT NULL,
    -- Dónde está el fichero: `staged` y `returning` son el nombre temporal
    -- intermedio, que permite intercambiar números dentro de una carpeta.
    state TEXT NOT NULL DEFAULT 'planned'
        CHECK (state IN ('planned', 'staged', 'moved', 'returning', 'restored')),
    old_tags TEXT CHECK (old_tags IS NULL OR json_valid(old_tags)),
    new_tags TEXT CHECK (new_tags IS NULL OR json_valid(new_tags))
);

CREATE INDEX idx_album_export_items_operation
    ON album_export_items(operation_id);

-- Registro de decisiones (0164): la edición elegida por álbum y la versión
-- elegida por hueco.
CREATE TRIGGER decision_log_album_edition AFTER INSERT ON album_edition_preferences
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('album_edition', NEW.base_album_id, NEW.mode, json_object(
        'group', NEW.group_key, 'export_layout', NEW.export_layout));
END;

CREATE TRIGGER decision_log_album_edition_change
AFTER UPDATE OF mode, base_album_id, export_layout ON album_edition_preferences
WHEN OLD.mode <> NEW.mode
  OR OLD.base_album_id IS NOT NEW.base_album_id
  OR OLD.export_layout <> NEW.export_layout
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('album_edition', NEW.base_album_id, NEW.mode, json_object(
        'group', NEW.group_key, 'export_layout', NEW.export_layout));
END;

CREATE TRIGGER decision_log_album_track_version AFTER INSERT ON album_edition_track_choices
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('album_track_version', NEW.track_id, 'chosen', json_object(
        'group', NEW.group_key, 'slot', NEW.slot_key));
END;

CREATE TRIGGER decision_log_album_track_version_change
AFTER UPDATE OF track_id ON album_edition_track_choices
WHEN OLD.track_id <> NEW.track_id
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('album_track_version', NEW.track_id, 'chosen', json_object(
        'group', NEW.group_key, 'slot', NEW.slot_key, 'previous', OLD.track_id));
END;
