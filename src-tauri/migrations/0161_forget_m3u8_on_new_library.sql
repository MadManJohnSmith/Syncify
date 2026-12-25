-- Migration 0161 (#888): cambiar de biblioteca olvida los .m3u8 apuntados.
--
-- El nombre apuntado vale solo en la biblioteca donde se escribió: en otra
-- carpeta, un fichero con ese nombre puede ser del usuario.
CREATE TRIGGER playlists_forget_m3u8_on_new_library
AFTER UPDATE OF base_folder ON folder_settings
WHEN OLD.base_folder IS NOT NEW.base_folder
BEGIN
    UPDATE playlists SET library_m3u8 = NULL WHERE library_m3u8 IS NOT NULL;
END;
