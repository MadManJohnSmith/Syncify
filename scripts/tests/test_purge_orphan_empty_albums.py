"""The empty album purge only deletes rows with nothing to lose."""

import contextlib
import io
import os
import sqlite3
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from purge_orphan_empty_albums import purge_orphan_empty_albums  # noqa: E402

SCHEMA = """
CREATE TABLE albums (
    id INTEGER PRIMARY KEY, title TEXT, upc TEXT, musicbrainz_id TEXT,
    musicbrainz_release_group_id TEXT, spotify_id TEXT, tidal_id TEXT,
    qobuz_id TEXT, is_favorite INTEGER DEFAULT 0, is_stub INTEGER DEFAULT 0
);
CREATE TABLE tracks (id INTEGER PRIMARY KEY, album_id INTEGER REFERENCES albums(id));
CREATE TABLE track_album_links (track_id INTEGER, album_id INTEGER);
CREATE TABLE library_memberships (collection_type TEXT, collection_id INTEGER);
CREATE TABLE album_artists (album_id INTEGER, artist_id INTEGER);
INSERT INTO albums (id, title) VALUES (1, 'Ghost'), (8, 'Linked'), (9, 'Saved'), (10, 'Full');
INSERT INTO albums (id, title, upc) VALUES (2, 'Upc', '123');
INSERT INTO albums (id, title, spotify_id) VALUES (3, 'Spotify', 's');
INSERT INTO albums (id, title, musicbrainz_id) VALUES (4, 'Mb', 'm');
INSERT INTO albums (id, title, qobuz_id) VALUES (5, 'Qobuz', 'q');
INSERT INTO albums (id, title, is_favorite) VALUES (6, 'Fav', 1);
INSERT INTO albums (id, title, is_stub) VALUES (7, 'Stub', 1);
INSERT INTO tracks (id, album_id) VALUES (1, 10);
INSERT INTO track_album_links VALUES (1, 8);
INSERT INTO library_memberships VALUES ('album', 9);
INSERT INTO album_artists VALUES (1, 1), (2, 1);
"""


class PurgeOrphanEmptyAlbumsTest(unittest.TestCase):
    def test_only_the_album_with_nothing_to_lose_is_deleted_after_a_backup(self):
        with tempfile.TemporaryDirectory() as folder:
            db = os.path.join(folder, "library.db")
            conn = sqlite3.connect(db)
            conn.executescript(SCHEMA)
            conn.close()
            backups = os.path.join(folder, "backups")

            with contextlib.redirect_stdout(io.StringIO()):
                purge_orphan_empty_albums(db, backup_dir=backups)

            conn = sqlite3.connect(db)
            kept = [row[0] for row in conn.execute("SELECT id FROM albums ORDER BY id")]
            credits = conn.execute("SELECT album_id FROM album_artists").fetchall()
            conn.close()
            self.assertEqual(kept, [2, 3, 4, 5, 6, 7, 8, 9, 10])
            self.assertEqual(credits, [(2,)])
            (copy,) = os.listdir(backups)
            conn = sqlite3.connect(os.path.join(backups, copy))
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0], 10)
            conn.close()


if __name__ == "__main__":
    unittest.main()
