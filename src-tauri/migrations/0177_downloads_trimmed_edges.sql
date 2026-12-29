-- Migration 0177: cuánto silencio digital se quitó del fichero descargado
-- (ADR-0030).
--
-- Milisegundos quitados al inicio y al final. 0 = el fichero está como lo
-- entregó el servicio. NULL = descarga anterior a esta migración: el recorte
-- de entonces era automático y no dejaba constancia, así que si le falta algo
-- solo se puede deducir del propio fichero.
--
-- El valor del inicio dice además a qué tiempos están ajustadas las letras
-- sincronizadas guardadas de la pista.
ALTER TABLE downloads ADD COLUMN trimmed_start_ms INTEGER;
ALTER TABLE downloads ADD COLUMN trimmed_end_ms INTEGER;
