-- Capa de decisiones, parte determinista (#527, #528, #529, #532;
-- docs/features/decisiones-tipadas.md).
--
-- DT-06: la familia de género se guarda junto al género del proveedor; la
-- columna `genre` no se toca.
ALTER TABLE tracks ADD COLUMN genre_family TEXT;
ALTER TABLE tracks ADD COLUMN genre_taxonomy_version INTEGER;

-- Decisión humana sobre una señal (también es la etiqueta que calibraría un
-- modelo, DT-C). `evidence` es lo que se vio al decidir: si cambia, la señal
-- vuelve a aparecer.
CREATE TABLE library_signal_decisions (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    code TEXT NOT NULL CHECK (length(trim(code)) > 0),
    evidence TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('accepted', 'dismissed')),
    decided_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (track_id, code, evidence)
);
