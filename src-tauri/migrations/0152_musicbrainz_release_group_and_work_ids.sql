-- Migración 0152 (#857): los IDs de MusicBrainz que el re-etiquetado no tenía
-- de dónde leer.
--
-- `artists.musicbrainz_id` (artista y artista del álbum), `albums.musicbrainz_id`
-- (lanzamiento) y `tracks.musicbrainz_id` (grabación) ya existían. Faltaban el
-- release group (un dato del álbum) y la obra (un dato de la pista): el
-- enriquecimiento los resolvía, los escribía en la descarga y los perdía si
-- MusicBrainz estaba ocupado en ese momento. Solo se añaden columnas nulas;
-- ninguna fila existente cambia.

ALTER TABLE albums ADD COLUMN musicbrainz_release_group_id TEXT;
ALTER TABLE tracks ADD COLUMN musicbrainz_work_id TEXT;
