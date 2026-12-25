-- Migration 0156 (#888): envíos confirmados de playlists y fichero .m3u8 propio.
--
-- `playlist_sends` recuerda qué playlist de una cuenta corresponde a una
-- playlist de Syncify que el usuario envió, y con qué id del servicio viajó
-- cada pista. Es la memoria del envío: el siguiente encuentra la copia en vez
-- de crear otra y no repite búsquedas en el catálogo.
--
-- No sustituye a `playlist_sources`. Una playlist importada de otro servicio
-- solo se apunta aquí: si también se enlazara como fuente, el sync de la cuenta
-- de destino la sustituiría por la copia, que puede tener menos pistas.
--
-- `playlists.library_m3u8` es el nombre del fichero que Syncify escribió en
-- `Playlists/` para esa playlist. Sin él, renombrar o borrar dejaba el fichero
-- anterior huérfano. NULL es «no se sabe» (ficheros escritos antes de esto).

CREATE TABLE playlist_sends (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_playlist_id TEXT NOT NULL,
    remote_name TEXT NOT NULL,
    -- {"<tracks.id>": "<id de la pista en el servicio>"}
    track_ids_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(track_ids_json)),
    last_sent_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (playlist_id, account_id)
);

CREATE INDEX idx_playlist_sends_account ON playlist_sends(account_id);

ALTER TABLE playlists ADD COLUMN library_m3u8 TEXT;

-- El nombre apuntado vale solo en la biblioteca donde se escribió: en otra
-- carpeta, un fichero con ese nombre puede ser del usuario.
CREATE TRIGGER playlists_forget_m3u8_on_new_library
AFTER UPDATE OF base_folder ON folder_settings
WHEN OLD.base_folder IS NOT NEW.base_folder
BEGIN
    UPDATE playlists SET library_m3u8 = NULL WHERE library_m3u8 IS NOT NULL;
END;
