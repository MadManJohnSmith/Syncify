-- Migration 0123 (PL07a, issue #420; ADR-0012 decisiones 4 y 5):
-- estado y cola del push opt-in de playlists.
--
-- Escribir una playlist en el proveedor es opt-in explícito y en dos niveles:
-- la playlist y cada fuente remota arrancan en `off`, así que ninguna fila
-- existente (ni las que se creen después) se empuja por el hecho de migrar.
-- Una fuente solo es empujable cuando los dos niveles están en `push` y el
-- modo de conflicto de #403 permite escribir: `gana_proveedor` es solo
-- lectura y no encola nada.
--
-- `playlist_push_state` guarda lo que la UI muestra por playlist y cuenta:
-- `pending` (hay cambios sin empujar), `in_progress`, `error` con su causa y
-- `synced` con la última sincronización. `idle` es el estado de una playlist
-- que nunca ha empujado o cuyo modo se apagó.
--
-- `playlist_push_queue` es la cola de reintentos: una fila por playlist y
-- cuenta con los intentos acumulados, el próximo intento y el último error.
-- La fila se borra al tener éxito; un fallo la conserva y suma un intento.
-- Las FK son ON DELETE CASCADE: borrar la playlist, la cuenta o la fuente
-- retira su trabajo pendiente con ella.
--
-- Upgrade: las filas existentes de `playlists` y `playlist_sources` toman el
-- default `off`. Las fuentes ya presentes reciben su estado `idle` para que
-- la UI tenga una fila que leer; la cola nace vacía, así que nada se empuja
-- tras migrar.

ALTER TABLE playlists
    ADD COLUMN push_mode TEXT NOT NULL DEFAULT 'off'
        CHECK (push_mode IN ('off', 'push'));

ALTER TABLE playlist_sources
    ADD COLUMN push_mode TEXT NOT NULL DEFAULT 'off'
        CHECK (push_mode IN ('off', 'push'));

CREATE TABLE playlist_push_state (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'idle'
        CHECK (status IN ('idle', 'pending', 'in_progress', 'error', 'synced')),
    last_synced_at TEXT,
    last_error TEXT,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (playlist_id, account_id),
    CHECK (status != 'error' OR last_error IS NOT NULL),
    CHECK (status != 'synced' OR last_synced_at IS NOT NULL)
);

-- Estado de arranque para las fuentes que ya existen: visible como `idle`,
-- con la última sincronización del proveedor como referencia si la había.
INSERT OR IGNORE INTO playlist_push_state (playlist_id, account_id, last_synced_at)
SELECT ps.playlist_id, ps.account_id, ps.synced_at
FROM playlist_sources ps;

-- Toda fuente nueva nace con su estado `idle` para que la ficha tenga una fila
-- que leer sin inventarla al vuelo.
CREATE TRIGGER trg_playlist_sources_push_state
AFTER INSERT ON playlist_sources
FOR EACH ROW
BEGIN
    INSERT OR IGNORE INTO playlist_push_state (playlist_id, account_id, last_synced_at)
    VALUES (NEW.playlist_id, NEW.account_id, NEW.synced_at);
END;

CREATE TABLE playlist_push_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (playlist_id, account_id)
);

-- El reclamo busca el próximo vencimiento; con la fila única por
-- playlist/cuenta el índice cubre también el filtro por cuenta.
CREATE INDEX idx_playlist_push_queue_due
    ON playlist_push_queue(next_attempt_at, id);

-- Rollback (manual, nunca se ejecuta desde una migración aplicada):
-- DROP INDEX IF EXISTS idx_playlist_push_queue_due;
-- DROP TABLE IF EXISTS playlist_push_queue;
-- DROP TRIGGER IF EXISTS trg_playlist_sources_push_state;
-- DROP TABLE IF EXISTS playlist_push_state;
-- ALTER TABLE playlist_sources DROP COLUMN push_mode;
-- ALTER TABLE playlists DROP COLUMN push_mode;
