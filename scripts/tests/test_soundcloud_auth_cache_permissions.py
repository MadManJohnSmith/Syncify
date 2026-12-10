"""#671: la caché del token OAuth de SoundCloud solo la lee su dueño."""

import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.soundcloud_auth import SoundCloudAuth  # noqa: E402


@unittest.skipIf(os.name == "nt", "permisos POSIX")
class TokenCachePermissionsTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.cache = Path(self.tmp.name) / ".gui_credentials_cache.json"
        self.previous_umask = os.umask(0o022)

    def tearDown(self):
        os.umask(self.previous_umask)
        self.tmp.cleanup()

    def mode(self):
        return stat.S_IMODE(self.cache.stat().st_mode)

    def test_save_token_creates_the_cache_owner_only(self):
        self.assertTrue(SoundCloudAuth(credentials_file=self.cache).save_token("sc-token"))
        self.assertEqual(self.mode(), 0o600)
        self.assertEqual(SoundCloudAuth(credentials_file=self.cache).get_stored_token(), "sc-token")

    def test_save_token_tightens_a_cache_left_world_readable(self):
        self.cache.write_text('{"tidal": {"access_token": "t"}}')
        os.chmod(self.cache, 0o644)
        self.assertTrue(SoundCloudAuth(credentials_file=self.cache).save_token("sc-token"))
        self.assertEqual(self.mode(), 0o600)
        self.assertIn('"tidal"', self.cache.read_text())

    def test_clear_token_keeps_the_cache_owner_only(self):
        self.cache.write_text('{"soundcloud": {"token": "x"}}')
        os.chmod(self.cache, 0o644)
        self.assertTrue(SoundCloudAuth(credentials_file=self.cache).clear_token())
        self.assertEqual(self.mode(), 0o600)


if __name__ == "__main__":
    unittest.main()
