-- Migración 0157 (#939, puntos 3 y 4): descargas que una persona decide.
--
-- El gate de entrega rechaza un fichero que no puede confirmar. Dos casos no
-- son un error de la descarga sino una duda que una persona resuelve:
--   * `edition_variant`: misma pista (artista y título), el fichero dura lo que
--     la API declara para el ítem (no es un truncado ni un avance), pero su ISRC
--     o su duración no son los del catálogo. Otra edición o master.
--   * `identity_conflict`: el gate pidió revisión (mismo ISRC, título distinto…).
-- El fichero queda en la cuarentena de rechazos; la fila guarda dónde está,
-- dónde iba y el resultado de la descarga para completarla si la persona elige
-- «Keep anyway». «Reject» borra el fichero de la cuarentena. Un nuevo intento
-- de la misma fila que vuelve a acabar en revisión deja la anterior como
-- `superseded` (su fichero sigue en la cuarentena hasta su límite).
--
-- Sin claves foráneas: la fila de la cola y la pista pueden borrarse (limpiar
-- el historial) y la revisión conserva su propio título y artista.

CREATE TABLE download_reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    queue_id INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('edition_variant', 'identity_conflict')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'kept', 'rejected', 'superseded')),
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    service TEXT,
    service_track_id TEXT,
    evidence TEXT NOT NULL,
    quarantined_path TEXT NOT NULL,
    destination_path TEXT NOT NULL,
    download_result TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    resolved_at TEXT
);

-- Una fila de la cola tiene como mucho una revisión abierta.
CREATE UNIQUE INDEX idx_download_reviews_pending_queue
    ON download_reviews(queue_id) WHERE status = 'pending';
