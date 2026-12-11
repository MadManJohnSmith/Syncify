-- 0150_lyrics_language_original_default.sql
-- #792: el idioma preferido por defecto era 'en' (0014) y la política de
-- contenido rechazaba toda letra que no detectara como inglesa
-- (`policy_rejected`), aunque la biblioteca es multilingüe. El nuevo valor por
-- defecto es 'original' (acepta cualquier idioma). Solo cambia las filas que
-- siguen con el valor por defecto antiguo; cualquier otra elección del usuario
-- ('es', 'match', 'multi', ...) se conserva. La definición de la columna no se
-- toca: las rutas que insertan la fila (restablecer ajustes) fijan el valor.
UPDATE lyrics_config SET preferred_language = 'original' WHERE preferred_language = 'en';

-- La caché negativa (0114) guarda hasta una semana lo que fallaba bajo la
-- política y el endpoint anteriores. Cambiar el idioma desde Ajustes ya la
-- invalida; esta migración hace lo mismo con la evidencia que deja de ser
-- cierta: los rechazos por idioma y los fallos de LyricsPlus, cuyo endpoint
-- antiguo murió y ahora usa el backend v2. El resto de fallos (cuentas,
-- no encontrado) sigue siendo válido.
DELETE FROM lyrics_resolution_failures
 WHERE reason = 'policy_rejected' OR provider_id = 'lyricsplus';
