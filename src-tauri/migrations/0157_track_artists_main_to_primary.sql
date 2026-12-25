-- Migration 0157: PL-01 — el rol 'main' de track_artists pasa a 'primary'.
--
-- El guardado de Metadata escribía el artista con rol 'main', que el resto de
-- la app no lee ('primary'): la pista salía como «Unknown Artist». Se arregló
-- el guardado; aquí se reparan las filas que ya existían. Si la pista ya tiene
-- un 'primary', la fila 'main' sobra; si no, pasa a 'primary'.
DELETE FROM track_artists
WHERE role = 'main'
  AND EXISTS (
      SELECT 1 FROM track_artists p
      WHERE p.track_id = track_artists.track_id AND p.role = 'primary'
  );

UPDATE OR IGNORE track_artists
SET role = 'primary'
WHERE role = 'main';

-- Las que no pudieron cambiar (mismo artista ya como 'primary') sobran.
DELETE FROM track_artists WHERE role = 'main';
