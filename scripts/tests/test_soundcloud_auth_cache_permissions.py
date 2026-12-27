"""SoundCloud and Apple Music auth tokens stay in memory only (never written to disk)."""

import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.apple_music_auth import AppleMusicAuth  # noqa: E402
from services.soundcloud_auth import SoundCloudAuth  # noqa: E402


class AuthMemoryOnlyTokenTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.cache = Path(self.tmp.name) / ".gui_credentials_cache.json"
        self.settings = Path(self.tmp.name) / ".gui_settings.json"

    def tearDown(self):
        self.tmp.cleanup()

    def test_soundcloud_save_token_stays_in_memory_only(self):
        default_cache = SCRIPTS_DIR / ".gui_credentials_cache.json"
        canary = "OAuth CANARY_INERT_SOUNDCLOUD_TOKEN_12345"

        with self.subTest(case="default_credentials_file_none"):
            sc = SoundCloudAuth(verbose=False)
            self.assertIsNone(sc.credentials_file)
            self.assertTrue(sc.save_token(canary))
            self.assertEqual(sc.get_stored_token(), canary)
            self.assertFalse(default_cache.exists())
            # Fresh instance does not see another instance's in-memory token
            self.assertIsNone(SoundCloudAuth(verbose=False).get_stored_token())

        with self.subTest(case="explicit_credentials_file_not_created"):
            sc = SoundCloudAuth(credentials_file=self.cache, verbose=False)
            self.assertTrue(sc.save_token("OAuth sc-token"))
            self.assertEqual(sc.get_stored_token(), "OAuth sc-token")
            self.assertFalse(self.cache.exists())

        with self.subTest(case="existing_cache_file_untouched"):
            original = '{"tidal": {"access_token": "t"}}'
            self.cache.write_text(original, encoding="utf-8")
            sc = SoundCloudAuth(credentials_file=self.cache, verbose=False)
            self.assertTrue(sc.save_token("OAuth sc-token"))
            self.assertEqual(self.cache.read_text(encoding="utf-8"), original)

    def test_apple_music_save_token_stays_in_memory_only(self):
        user_token = "CANARY_APPLE_MUSIC_USER_TOKEN_12345"
        dev_token = "CANARY_APPLE_MUSIC_DEV_TOKEN_67890"

        with self.subTest(case="default_settings_file_none"):
            am = AppleMusicAuth(verbose=False)
            self.assertTrue(am.save_token(user_token, dev_token=dev_token))
            self.assertEqual(am.get_stored_token(), user_token)
            self.assertEqual(am._access_token, dev_token)

        with self.subTest(case="explicit_settings_file_not_created"):
            am = AppleMusicAuth(settings_file=self.settings, verbose=False)
            self.assertTrue(am.save_token(user_token, dev_token=dev_token))
            self.assertEqual(am.get_stored_token(), user_token)
            self.assertEqual(am._access_token, dev_token)
            self.assertFalse(self.settings.exists())

        with self.subTest(case="existing_settings_file_untouched"):
            original = '{"theme": "dark"}'
            self.settings.write_text(original, encoding="utf-8")
            am = AppleMusicAuth(settings_file=self.settings, verbose=False)
            self.assertTrue(am.save_token(user_token, dev_token=dev_token))
            self.assertEqual(self.settings.read_text(encoding="utf-8"), original)

    def test_clear_token_scrubs_legacy_plaintext_entries(self):
        with self.subTest(service="soundcloud"):
            self.cache.write_text(
                json.dumps({"soundcloud": {"token": "legacy-sc"}, "tidal": {"access_token": "t"}}),
                encoding="utf-8",
            )
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            sc = SoundCloudAuth(credentials_file=self.cache, verbose=False)
            sc.save_token("in-memory-sc")
            self.assertTrue(sc.clear_token())
            self.assertIsNone(sc.get_stored_token())
            remaining = json.loads(self.cache.read_text(encoding="utf-8"))
            self.assertNotIn("soundcloud", remaining)
            self.assertEqual(remaining.get("tidal"), {"access_token": "t"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o600)

        with self.subTest(service="apple_music"):
            self.settings.write_text(
                json.dumps({
                    "apple_music_token": "legacy-am-token",
                    "apple_music_dev_token": "legacy-am-dev",
                    "theme": "dark",
                }),
                encoding="utf-8",
            )
            am = AppleMusicAuth(settings_file=self.settings, verbose=False)
            am.save_token("in-memory-am", dev_token="in-memory-dev")
            self.assertTrue(am.clear_token())
            self.assertIsNone(am.get_stored_token())
            self.assertIsNone(am._access_token)
            remaining = json.loads(self.settings.read_text(encoding="utf-8"))
            self.assertNotIn("apple_music_token", remaining)
            self.assertNotIn("apple_music_dev_token", remaining)
            self.assertEqual(remaining.get("theme"), "dark")


if __name__ == "__main__":
    unittest.main()
