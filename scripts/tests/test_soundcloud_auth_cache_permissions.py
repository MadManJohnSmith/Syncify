"""Auth token memory-only contracts and legacy JSON cache 0o600 scrubbing."""

import io
import json
import os
import stat
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services._legacy_cache import scrub_json_cache_keys, write_private_json  # noqa: E402
from services.apple_music_auth import AppleMusicAuth  # noqa: E402
from services.deezer_auth import DeezerAuth  # noqa: E402
from services.qobuz_auth import QobuzAuth  # noqa: E402
from services.soundcloud_auth import SoundCloudAuth  # noqa: E402
from services.tidal_auth import TidalAuth  # noqa: E402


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
            if os.name != "nt":
                os.chmod(self.settings, 0o644)
            am = AppleMusicAuth(settings_file=self.settings, verbose=False)
            am.save_token("in-memory-am", dev_token="in-memory-dev")
            self.assertTrue(am.clear_token())
            self.assertIsNone(am.get_stored_token())
            self.assertIsNone(am._access_token)
            remaining = json.loads(self.settings.read_text(encoding="utf-8"))
            self.assertNotIn("apple_music_token", remaining)
            self.assertNotIn("apple_music_dev_token", remaining)
            self.assertEqual(remaining.get("theme"), "dark")
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.settings.stat().st_mode), 0o600)

        with self.subTest(service="deezer"):
            self.cache.write_text(
                json.dumps({"deezer": {"arl": "legacy-arl"}, "tidal": {"access_token": "t"}}),
                encoding="utf-8",
            )
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            dz = DeezerAuth(credentials_file=self.cache, verbose=False)
            dz.save_arl("in-memory-arl")
            self.assertTrue(dz.clear_arl())
            self.assertIsNone(dz.get_stored_arl())
            remaining = json.loads(self.cache.read_text(encoding="utf-8"))
            self.assertNotIn("deezer", remaining)
            self.assertEqual(remaining.get("tidal"), {"access_token": "t"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o600)

        with self.subTest(service="qobuz"):
            self.cache.write_text(
                json.dumps({
                    "qobuz_session": {"auth_token": "legacy-qobuz"},
                    "qobuz": {"username": "u", "password": "p"},
                    "tidal": {"access_token": "t"},
                }),
                encoding="utf-8",
            )
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            qb = QobuzAuth(credentials_file=self.cache, verbose=False)
            qb.save_session({"auth_token": "in-memory-qobuz"})
            self.assertTrue(qb.clear_session())
            self.assertIsNone(qb.get_stored_session())
            remaining = json.loads(self.cache.read_text(encoding="utf-8"))
            self.assertNotIn("qobuz_session", remaining)
            self.assertNotIn("qobuz", remaining)
            self.assertEqual(remaining.get("tidal"), {"access_token": "t"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o600)

        with self.subTest(service="tidal"):
            self.cache.write_text(
                json.dumps({
                    "tidal": {"access_token": "legacy-tidal"},
                    "deezer": {"arl": "keep-me"},
                }),
                encoding="utf-8",
            )
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            td = TidalAuth(credentials_file=self.cache, verbose=False)
            td._stored_tokens = {"access_token": "in-memory-tidal"}
            self.assertTrue(td.clear_tokens())
            self.assertIsNone(td.get_stored_tokens())
            remaining = json.loads(self.cache.read_text(encoding="utf-8"))
            self.assertNotIn("tidal", remaining)
            self.assertEqual(remaining.get("deezer"), {"arl": "keep-me"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o600)

    def test_tidal_save_tokens_enforces_0600_permissions(self):
        with self.subTest(case="none_credentials_file_creates_nothing"):
            td = TidalAuth(credentials_file=None, verbose=False)
            self.assertTrue(td.save_tokens({"access_token": "mem-only"}))
            self.assertEqual(td.get_stored_tokens(), {"access_token": "mem-only"})
            self.assertFalse(self.cache.exists())

        with self.subTest(case="new_credentials_file_created_with_0600"):
            new_cache = Path(self.tmp.name) / "new_tidal_cache.json"
            td = TidalAuth(credentials_file=new_cache, verbose=False)
            self.assertTrue(td.save_tokens({"access_token": "tidal-new"}))
            self.assertTrue(new_cache.exists())
            saved = json.loads(new_cache.read_text(encoding="utf-8"))
            self.assertEqual(saved, {"tidal": {"access_token": "tidal-new"}})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(new_cache.stat().st_mode), 0o600)

        with self.subTest(case="existing_0644_file_tightened_to_0600_and_preserves_siblings"):
            self.cache.write_text(json.dumps({"deezer": {"arl": "keep"}}), encoding="utf-8")
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            td = TidalAuth(credentials_file=self.cache, verbose=False)
            self.assertTrue(td.save_tokens({"access_token": "tidal-updated"}))
            saved = json.loads(self.cache.read_text(encoding="utf-8"))
            self.assertEqual(saved.get("deezer"), {"arl": "keep"})
            self.assertEqual(saved.get("tidal"), {"access_token": "tidal-updated"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o600)

    def test_legacy_cache_helper_and_provider_edge_cases(self):
        self.assertFalse(hasattr(SoundCloudAuth, "_write_cache"))

        with self.subTest(case="scrub_none_or_missing_path_does_not_create_file"):
            self.assertFalse(scrub_json_cache_keys(None, ("tidal",)))
            missing = Path(self.tmp.name) / "does_not_exist.json"
            self.assertFalse(scrub_json_cache_keys(missing, ("tidal",)))
            self.assertFalse(missing.exists())

        with self.subTest(case="scrub_untouched_when_target_keys_absent"):
            original = '{"other": "value"}'
            self.cache.write_text(original, encoding="utf-8")
            if os.name != "nt":
                os.chmod(self.cache, 0o644)
            self.assertFalse(scrub_json_cache_keys(self.cache, ("soundcloud", "deezer")))
            self.assertEqual(self.cache.read_text(encoding="utf-8"), original)
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(self.cache.stat().st_mode), 0o644)

        with self.subTest(case="write_private_json_sets_0600"):
            target = Path(self.tmp.name) / "private.json"
            target.write_text("{}", encoding="utf-8")
            if os.name != "nt":
                os.chmod(target, 0o644)
            write_private_json(target, {"k": "v"})
            self.assertEqual(json.loads(target.read_text(encoding="utf-8")), {"k": "v"})
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o600)

        with self.subTest(case="malformed_json_logs_and_returns_false_for_all_providers"):
            malformed = Path(self.tmp.name) / "malformed.json"
            malformed.write_text("{not-valid-json", encoding="utf-8")
            providers = [
                ("[SoundCloud Auth]", lambda: SoundCloudAuth(credentials_file=malformed, verbose=True).clear_token()),
                ("[Deezer Auth]", lambda: DeezerAuth(credentials_file=malformed, verbose=True).clear_arl()),
                ("[Apple Music Auth]", lambda: AppleMusicAuth(settings_file=malformed, verbose=True).clear_token()),
                ("[Qobuz Auth]", lambda: QobuzAuth(credentials_file=malformed, verbose=True).clear_session()),
                ("[Tidal Auth]", lambda: TidalAuth(credentials_file=malformed, verbose=True).clear_tokens()),
            ]
            for prefix, call in providers:
                buf = io.StringIO()
                with redirect_stdout(buf):
                    result = call()
                self.assertFalse(result, msg=f"Expected False for {prefix}")
                self.assertIn(prefix, buf.getvalue())


if __name__ == "__main__":
    unittest.main()
