-- Migration 0129 (issue #75, ADR-0006 decisión 34): casi duplicados de playlist.
--
-- Dos playlists remotas con el mismo nombre normalizado y un Jaccard de pistas
-- >= 90 % (sin ser el mismo conjunto exacto, que ya fusiona la canónica de
-- 0116/0117) se registran como par `possible_duplicate`. La detección nunca
-- fusiona: solo la acción manual del usuario pasa el par a `merged`, y entonces
-- la canonicalización agrupa ambas playlists en la misma canónica. Ninguna
-- decisión borra playlists, fuentes ni pistas: la fusión es una agrupación.
--
-- El par se guarda ordenado (`playlist_low_id < playlist_high_id`) para que
-- cada pareja tenga una sola fila. `shared_tracks` y `union_tracks` son la
-- evidencia del Jaccard en la última pasada; el diff pista a pista se calcula
-- al leer desde `playlist_tracks`, así nunca queda una copia desfasada.
--
-- Un par que deja de cumplir el umbral (o deja de compartir nombre) se retira
-- en la siguiente canonicalización, sea cual sea su decisión: una fuente que
-- diverge vuelve a quedar separada.

CREATE TABLE playlist_duplicate_reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    playlist_low_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    playlist_high_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    normalized_name TEXT NOT NULL CHECK (length(trim(normalized_name)) > 0),
    shared_tracks INTEGER NOT NULL CHECK (shared_tracks > 0),
    union_tracks INTEGER NOT NULL CHECK (union_tracks >= shared_tracks),
    status TEXT NOT NULL DEFAULT 'possible_duplicate'
        CHECK (status IN ('possible_duplicate', 'merged', 'dismissed')),
    detected_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    decided_at TEXT,
    CHECK (playlist_low_id < playlist_high_id),
    UNIQUE (playlist_low_id, playlist_high_id)
);

CREATE INDEX idx_playlist_duplicate_reviews_high
    ON playlist_duplicate_reviews(playlist_high_id);

CREATE INDEX idx_playlist_duplicate_reviews_name
    ON playlist_duplicate_reviews(normalized_name);

-- Rollback manual (sqlx no ejecuta down):
-- DROP INDEX IF EXISTS idx_playlist_duplicate_reviews_name;
-- DROP INDEX IF EXISTS idx_playlist_duplicate_reviews_high;
-- DROP TABLE IF EXISTS playlist_duplicate_reviews;
