-- Migration 0142: la búsqueda de biblioteca deja de usar el stemmer (#745).
--
-- Con `porter`, «nothing» se indexaba como «noth»: el prefijo «nothin*» no la
-- encontraba y la palabra completa sí. Sin stemmer, cada palabra escrita es un
-- prefijo literal y alargarla solo puede reducir el resultado.
--
-- Mismas columnas y orden que 0107 (fija los pesos bm25); los triggers de 0107
-- viven en las otras tablas y siguen escribiendo en la recreada.

DROP TABLE library_fts;

CREATE VIRTUAL TABLE library_fts USING fts5(
    title,
    artist,
    album,
    genre,
    isrc,
    tokenize='unicode61 remove_diacritics 2',
    prefix='2 3'
);

INSERT INTO library_fts(rowid, title, artist, album, genre, isrc)
SELECT
    t.id,
    t.title,
    COALESCE(
        (SELECT GROUP_CONCAT(a.name, ' ')
         FROM track_artists ta
         JOIN artists a ON ta.artist_id = a.id
         WHERE ta.track_id = t.id),
        ''
    ),
    COALESCE(al.title, ''),
    COALESCE(t.genre, ''),
    COALESCE(UPPER(REPLACE(t.isrc, '-', '')), '')
FROM tracks t
LEFT JOIN albums al ON t.album_id = al.id;
