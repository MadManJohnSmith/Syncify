-- Registro de decisiones manuales: los ejemplos con los que un modelo futuro
-- podría aprender (docs/features/decisiones-tipadas.md). Solo local, sin
-- modelo. `shown` es lo que se veía al decidir, como JSON; `decision` es NULL
-- en las muestras que las reglas no marcaron.
--
-- Sin FK a propósito: el ejemplo se basta solo y sobrevive a que la pista se
-- borre o se fusione. Los triggers cubren las colas sea cual sea el código que
-- las resuelva; las decisiones del sistema (p. ej. 'superseded') no entran.
CREATE TABLE decision_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family TEXT NOT NULL CHECK (length(trim(family)) > 0),
    subject_id INTEGER,
    decision TEXT,
    shown TEXT NOT NULL CHECK (json_valid(shown)),
    rules_version INTEGER,
    recorded_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_decision_log_family ON decision_log(family, decision);

CREATE TRIGGER decision_log_identity AFTER UPDATE OF status ON track_identity_reviews
WHEN OLD.status <> NEW.status AND NEW.status IN ('resolved_merged', 'resolved_separate')
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('identity', NEW.resolved_track_id, NEW.status, json_object(
    'title', NEW.incoming_title, 'artist', NEW.incoming_artist, 'album', NEW.incoming_album,
    'duration_ms', NEW.incoming_duration_ms, 'isrc', NEW.incoming_isrc, 'reason', NEW.reason,
    'candidates', (SELECT json_group_array(json_object('title', c.title, 'artist', c.artist,
        'album', c.album, 'duration_ms', c.duration_ms, 'isrc', c.isrc))
        FROM track_identity_review_candidates c WHERE c.review_id = NEW.id)));
END;

-- Lo ya decidido antes de esta migración.
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'identity', r.resolved_track_id, r.status, json_object(
    'title', r.incoming_title, 'artist', r.incoming_artist, 'album', r.incoming_album,
    'duration_ms', r.incoming_duration_ms, 'isrc', r.incoming_isrc, 'reason', r.reason,
    'candidates', (SELECT json_group_array(json_object('title', c.title, 'artist', c.artist,
        'album', c.album, 'duration_ms', c.duration_ms, 'isrc', c.isrc))
        FROM track_identity_review_candidates c WHERE c.review_id = r.id)), COALESCE(r.resolved_at, CURRENT_TIMESTAMP)
FROM track_identity_reviews r WHERE r.status IN ('resolved_merged', 'resolved_separate');

CREATE TRIGGER decision_log_metadata AFTER UPDATE OF status ON metadata_reviews
WHEN OLD.status <> NEW.status AND NEW.status IN ('resolved_local', 'resolved_provider')
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('metadata', NEW.track_id, NEW.status, json_object('field', NEW.field, 'local', NEW.local_value, 'provider', NEW.provider_value));
END;

-- Lo ya decidido antes de esta migración.
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'metadata', r.track_id, r.status, json_object('field', r.field, 'local', r.local_value, 'provider', r.provider_value), COALESCE(r.resolved_at, CURRENT_TIMESTAMP)
FROM metadata_reviews r WHERE r.status IN ('resolved_local', 'resolved_provider');

CREATE TRIGGER decision_log_download AFTER UPDATE OF status ON download_reviews
WHEN OLD.status <> NEW.status AND NEW.status IN ('kept', 'rejected')
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('download', NEW.track_id, NEW.status, json_object('kind', NEW.kind, 'title', NEW.title, 'artist', NEW.artist,
    'service', NEW.service, 'evidence', NEW.evidence));
END;

-- Lo ya decidido antes de esta migración.
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'download', r.track_id, r.status, json_object('kind', r.kind, 'title', r.title, 'artist', r.artist,
    'service', r.service, 'evidence', r.evidence), COALESCE(r.resolved_at, CURRENT_TIMESTAMP)
FROM download_reviews r WHERE r.status IN ('kept', 'rejected');

CREATE TRIGGER decision_log_playlist_duplicate AFTER UPDATE OF status ON playlist_duplicate_reviews
WHEN OLD.status <> NEW.status AND NEW.status IN ('merged', 'dismissed')
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('playlist_duplicate', NEW.playlist_low_id, NEW.status, json_object('name', NEW.normalized_name, 'shared_tracks', NEW.shared_tracks,
    'union_tracks', NEW.union_tracks));
END;

-- Lo ya decidido antes de esta migración.
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'playlist_duplicate', r.playlist_low_id, r.status, json_object('name', r.normalized_name, 'shared_tracks', r.shared_tracks,
    'union_tracks', r.union_tracks), COALESCE(r.decided_at, CURRENT_TIMESTAMP)
FROM playlist_duplicate_reviews r WHERE r.status IN ('merged', 'dismissed');

-- Duplicados de pista: fusionar y deshacer (todavía no hay «no es duplicado»).
CREATE TRIGGER decision_log_track_merge AFTER INSERT ON track_merges
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('track_duplicate', NEW.target_track_id, 'merged', NEW.evidence_json);
END;
CREATE TRIGGER decision_log_track_merge_undo AFTER UPDATE OF status ON track_merges
WHEN OLD.status <> NEW.status AND NEW.status = 'undone'
BEGIN
    INSERT INTO decision_log (family, subject_id, decision, shown)
    VALUES ('track_duplicate', NEW.target_track_id, 'undone', NEW.evidence_json);
END;
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'track_duplicate', target_track_id,
    CASE status WHEN 'applied' THEN 'merged' ELSE 'undone' END, evidence_json, created_at
FROM track_merges;

-- Señales ya decididas en Reviews → Quality: de ellas solo se guardó esto.
INSERT INTO decision_log (family, subject_id, decision, shown, recorded_at)
SELECT 'signal:' || code, track_id, decision, json_object('evidence', evidence), decided_at
FROM library_signal_decisions;
