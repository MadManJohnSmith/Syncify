-- Migration 0131 (107a, issue #446; split de #107): clústeres de pistas
-- duplicadas por ISRC o huella acústica y registro de fusiones reversible.
--
-- ── Clústeres ────────────────────────────────────────────────────────────
-- Dos pistas son duplicadas si comparten una clave fuerte no vacía:
--   isrc         `tracks.isrc` en forma canónica (espejo SQL de
--                `services/track_identity.rs::normalize_isrc`, el mismo que
--                usó 0130: TRIM + UPPER, sin `-`, espacios, tab, CR ni LF)
--   fingerprint  `tracks.acoustid_fingerprint` sin espacios de borde
-- El clúster es la componente conexa de la unión de ambas relaciones: si A y
-- B comparten ISRC y B y C comparten huella, A, B y C son un solo clúster, y
-- dos pistas que comparten ambas claves no lo duplican. Título y artista no
-- son clave: ninguna de estas vistas los lee, así que nunca agrupan solos.
-- Las tolerancias de identidad son de #73; aquí solo hay igualdad exacta de
-- la clave canónica.
--
-- Las vistas son la única definición: la vista de duplicados, el filtro de
-- `query_library` y el contador leen las mismas filas. No hay tabla de
-- clústeres que pueda quedar desfasada del catálogo.
--
--   track_duplicate_keys      (track_id, reason, key_value) por clave fuerte
--   track_duplicate_links     pares (track_id, linked_track_id) que comparten
--                             una clave, con su motivo y valor
--   track_duplicate_clusters  (track_id, cluster_id); cluster_id es el menor
--                             track_id de la componente
--
-- Una pista plegada por una fusión vigente (`track_merges.status =
-- 'applied'`) sale de las tres vistas: conserva su ISRC y su huella como
-- evidencia, pero ya no es un duplicado pendiente.
--
-- ── Registro de fusiones ─────────────────────────────────────────────────
-- Fusionar es manual (`services/track_duplicates.rs::merge_tracks`): mueve de
-- la pista origen a la destino sus `track_sources`, `library_entries`,
-- `library_memberships`, `playlist_tracks` y `downloads`. La fila de
-- `tracks` origen no se borra y conserva todo lo demás (letras, escuchas,
-- créditos), así que deshacer no tiene que reconstruirla. Cada fila tocada
-- deja un `track_merge_items` con su foto JSON:
--
--   moved     la fila cambió de `track_id` al destino; `before_json` es la
--             foto previa y `after_json` la posterior. Deshacer exige que la
--             fila siga igual que en `after_json`.
--   absorbed  la fila no puede coexistir con una del destino por una clave
--             única (`track_sources(track_id, service_id)`,
--             `library_entries(account_id, track_id)`, la identidad de
--             `library_memberships` o la cuarentena de esa pertenencia): se
--             retira y `before_json` la conserva entera, para que la
--             Evidencia no se pierda. `conflict_row_id` es la fila del
--             destino que la bloqueó. Deshacer la reinserta con su id.
--   kept      la fila no puede moverse (`downloads.track_id` es único y el
--             destino ya tiene descarga) y se queda en la pista origen sin
--             cambios. El audio y su fila no se tocan nunca.
--
-- Deshacer marca `status = 'undone'` con `undone_at` y no borra el registro.
-- Si algo cambió después de la fusión (una fila movida cambió o volvió a
-- moverse, una clave única ya está ocupada, una pista ya no existe), no se
-- restaura nada: el registro sigue `applied`.
--
-- Sin FK a `tracks` a propósito: el registro es historia y debe sobrevivir a
-- un borrado posterior de cualquiera de las dos pistas (que entonces impide
-- deshacer). Los ids de `tracks` son AUTOINCREMENT y no se reutilizan.
-- `table_name` es vocabulario cerrado: mover otra tabla es una decisión
-- nueva y una migración, no un valor libre.
--
-- Upgrade: tablas nuevas y vacías y vistas de solo lectura. No lee ni
-- reescribe filas existentes, así que una BD con datos sale de 0130 a 0131
-- con el catálogo intacto.

CREATE TABLE track_merges (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_track_id INTEGER NOT NULL,
    target_track_id INTEGER NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('isrc', 'fingerprint', 'isrc_fingerprint')),
    evidence_json TEXT NOT NULL CHECK (json_valid(evidence_json)),
    status TEXT NOT NULL DEFAULT 'applied' CHECK (status IN ('applied', 'undone')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    undone_at TEXT,
    CHECK (source_track_id <> target_track_id),
    CHECK ((status = 'applied') = (undone_at IS NULL))
);

-- Una pista solo puede estar plegada en una fusión vigente a la vez.
CREATE UNIQUE INDEX uq_track_merges_applied_source
    ON track_merges(source_track_id)
    WHERE status = 'applied';

CREATE INDEX idx_track_merges_target
    ON track_merges(target_track_id, status);

CREATE INDEX idx_track_merges_created
    ON track_merges(created_at DESC, id DESC);

CREATE TABLE track_merge_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    merge_id INTEGER NOT NULL REFERENCES track_merges(id) ON DELETE CASCADE,
    table_name TEXT NOT NULL CHECK (table_name IN (
        'track_sources', 'library_entries', 'library_memberships',
        'sync_quarantine', 'playlist_tracks', 'downloads'
    )),
    row_id INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('moved', 'absorbed', 'kept')),
    before_json TEXT NOT NULL CHECK (json_valid(before_json)),
    after_json TEXT CHECK (after_json IS NULL OR json_valid(after_json)),
    conflict_row_id INTEGER,
    CHECK ((action = 'moved') = (after_json IS NOT NULL)),
    CHECK ((action = 'moved') = (conflict_row_id IS NULL)),
    UNIQUE (merge_id, table_name, row_id)
);

CREATE INDEX idx_track_merge_items_row
    ON track_merge_items(table_name, row_id);

CREATE VIEW track_duplicate_keys AS
SELECT
    t.id AS track_id,
    'isrc' AS reason,
    UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(t.isrc),
        '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) AS key_value
FROM tracks t
WHERE t.isrc IS NOT NULL
  AND UPPER(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(TRIM(t.isrc),
        '-', ''), ' ', ''), char(9), ''), char(10), ''), char(13), '')) <> ''
  AND NOT EXISTS (
      SELECT 1 FROM track_merges m
      WHERE m.source_track_id = t.id AND m.status = 'applied'
  )
UNION ALL
SELECT
    t.id AS track_id,
    'fingerprint' AS reason,
    TRIM(t.acoustid_fingerprint) AS key_value
FROM tracks t
WHERE t.acoustid_fingerprint IS NOT NULL
  AND TRIM(t.acoustid_fingerprint) <> ''
  AND NOT EXISTS (
      SELECT 1 FROM track_merges m
      WHERE m.source_track_id = t.id AND m.status = 'applied'
  );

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
 AND b.track_id <> a.track_id;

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
