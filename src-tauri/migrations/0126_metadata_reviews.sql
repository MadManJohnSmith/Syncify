-- Migration 0126 (80a, issue #435; ADR-0006 decisión 8): cola `needs_review`
-- de contradicciones de metadatos.
--
-- El refresco de metadatos rellena huecos y nunca pisa un valor no nulo del
-- catálogo local. Cuando el proveedor contradice un campo material que ya
-- tiene valor (artista, álbum o año), la contradicción queda aquí con la
-- evidencia de ambos lados, congelada en el momento de la detección. Un hueco
-- (valor local vacío) no es contradicción y no genera fila: el CHECK exige
-- los dos valores y que difieran.
--
-- La revisión es un registro aparte: ninguna columna de `tracks`, `albums`,
-- `artists`, `track_artists`, `track_sources` ni `downloads` cambia al abrir
-- o cerrar una revisión, y el audio no se toca. Aplicar el valor elegido al
-- catálogo es de la resolución con rastro (#437); esta tabla guarda la
-- decisión (`status`, `resolved_value`, `resolved_at`) para que ese paso no
-- vuelva a tocar el esquema.
--
-- El sujeto es la pista: artista, álbum y año son lo que el proveedor publica
-- de su ítem (`service_track_id`), aunque en el catálogo vivan en
-- `track_artists` o `albums`. `field` es vocabulario del núcleo y es cerrado:
-- añadir un campo material es una decisión de ADR y una migración, no un
-- valor libre.
--
-- `status` es la máquina de estados:
--   pending           → la detección la dejó abierta, nadie ha decidido
--   resolved_local    → una persona eligió el valor local
--   resolved_provider → una persona eligió el valor del proveedor
--   dismissed         → la evidencia dejó de aplicar (p. ej. la pista se
--                       fusionó con otra en la revisión de identidad)
-- `resolved_value` es el valor elegido, copiado de su lado; solo existe en
-- las dos resoluciones que eligen valor.
--
-- Idempotencia: como mucho una revisión `pending` por (pista, campo,
-- servicio). Volver a detectar la misma contradicción refresca la evidencia
-- de esa fila; una decisión ya tomada sobre la misma evidencia no se reabre
-- sola (`services/metadata_review.rs`).
--
-- FK: la pista es ON DELETE CASCADE porque la evidencia sin pista no tiene
-- sujeto; la fusión de identidad (0115) la traslada antes de borrar
-- (`TRACK_REFERENCE_TABLES`). La cuenta es ON DELETE SET NULL: eliminar una
-- cuenta no borra la decisión tomada.
--
-- Upgrade: tabla nueva, vacía. No lee ni reescribe filas existentes, así que
-- una BD con datos sale de 0125 a 0126 con el catálogo intacto.

CREATE TABLE metadata_reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    field TEXT NOT NULL CHECK (field IN ('artist', 'album', 'year')),
    service_id INTEGER NOT NULL REFERENCES services(id),
    account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    service_track_id TEXT NOT NULL CHECK (length(trim(service_track_id)) > 0),
    local_value TEXT NOT NULL CHECK (length(trim(local_value)) > 0),
    provider_value TEXT NOT NULL CHECK (length(trim(provider_value)) > 0),
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'resolved_local', 'resolved_provider', 'dismissed')),
    resolved_value TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    resolved_at TEXT,
    CHECK (local_value <> provider_value),
    CHECK ((status = 'pending') = (resolved_at IS NULL)),
    CHECK (
        (status = 'resolved_local' AND resolved_value = local_value)
        OR (status = 'resolved_provider' AND resolved_value = provider_value)
        OR (status IN ('pending', 'dismissed') AND resolved_value IS NULL)
    )
);

CREATE UNIQUE INDEX uq_metadata_reviews_pending
    ON metadata_reviews(track_id, field, service_id)
    WHERE status = 'pending';

CREATE INDEX idx_metadata_reviews_status
    ON metadata_reviews(status, created_at DESC);

-- La FK CASCADE y la fusión de identidad buscan por pista sin filtrar estado;
-- el índice único parcial solo cubre las `pending`.
CREATE INDEX idx_metadata_reviews_track
    ON metadata_reviews(track_id);
