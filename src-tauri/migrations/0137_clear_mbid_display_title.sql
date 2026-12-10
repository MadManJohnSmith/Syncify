-- #716: limpia el display_title escrito con el MBID de la grabación como si
-- fuera la desambiguación de MusicBrainz (fallo de #712).
--
-- Solo cae lo demostrable: un display_title idéntico a
-- TRIM(title) || ' (' || <MBID vigente de la pista o centinela> || ')'.
-- NULL es el estado normal: el enriquecimiento lo vuelve a derivar.
-- No toca file_disambiguator, downloads ni el disco: deshacer un renombrado
-- ejecutado exige baseline y rollback (disambiguation_repair), no un UPDATE.
UPDATE tracks
SET display_title = NULL
WHERE display_title IS NOT NULL
  AND (
        (
            musicbrainz_id IS NOT NULL
            AND TRIM(musicbrainz_id) <> ''
            AND display_title = TRIM(title) || ' (' || TRIM(musicbrainz_id) || ')'
        )
        OR display_title = TRIM(title) || ' (NOT_FOUND)'
        OR display_title = TRIM(title) || ' (MISMATCH)'
      );
