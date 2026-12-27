#!/usr/bin/env python3
"""
Security tests for local playlist file read confinement in `scripts/playlist_bridge.py`.

Validates:
1. Valid .json, .m3u, and .m3u8 (including uppercase) files inside allowed directories work.
2. Outside-root paths are rejected with Access denied.
3. Relative paths and '..' traversal segments (POSIX and Windows) are rejected.
4. Symlinks escaping allowed directories or pointing to hidden/disallowed files are rejected.
5. Hidden files ('.hidden.m3u') are rejected.
6. Disallowed extensions ('.conf', '.txt', no extension) are rejected in get, export, and match.
7. Oversized files (> 10 MB) are rejected.
8. Protected system paths are rejected.
9. CLI `get local`, `export local`, and `match` reject outside/hidden canary files and never leak content.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import playlist_bridge
from bridge_python import python_executable


class PlaylistBridgePathConfinementTests(unittest.TestCase):
    def setUp(self):
        self._allowed_root = tempfile.TemporaryDirectory()
        self._outside_root = tempfile.TemporaryDirectory()
        self.addCleanup(self._allowed_root.cleanup)
        self.addCleanup(self._outside_root.cleanup)

        self.allowed_dir = Path(self._allowed_root.name) / "com.syncify.app"
        self.allowed_dir.mkdir(parents=True, exist_ok=True)
        self.outside_dir = Path(self._outside_root.name)

        patcher = patch.dict(os.environ, {"XDG_DATA_HOME": self._allowed_root.name})
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_accepts_valid_extensions_including_uppercase_inside_allowed_base(self):
        for name, content in (
            ("valid.json", json.dumps({"tracks": [{"title": "T", "artist": "A"}]})),
            ("valid.m3u", "#EXTM3U\n#EXTINF:100,A - T\n/music/a.flac\n"),
            ("valid.m3u8", "#EXTM3U\n#EXTINF:100,A - T\n/music/a.flac\n"),
            ("UPPER.JSON", json.dumps({"tracks": [{"title": "T", "artist": "A"}]})),
            ("UPPER.M3U", "#EXTM3U\n#EXTINF:100,A - T\n/music/a.flac\n"),
            ("UPPER.M3U8", "#EXTM3U\n#EXTINF:100,A - T\n/music/a.flac\n"),
        ):
            file_path = self.allowed_dir / name
            file_path.write_text(content, encoding="utf-8")
            with self.subTest(file=name):
                resolved = playlist_bridge._validate_local_playlist_path(str(file_path))
                self.assertEqual(resolved, file_path.resolve())
                tracks = playlist_bridge.get_local_playlist_tracks(str(file_path))
                self.assertEqual(len(tracks), 1)

    def test_rejects_outside_root_path(self):
        outside_m3u = self.outside_dir / "outside.m3u"
        outside_m3u.write_text("#EXTM3U\n/music/secret.flac\n", encoding="utf-8")

        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge.get_local_playlist_tracks(str(outside_m3u))
        self.assertIn("Access denied", str(ctx.exception))

        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge.classify_playlist_by_isrc(str(outside_m3u), "spotify")
        self.assertIn("Access denied", str(ctx.exception))

    def test_rejects_relative_and_parent_traversal_paths(self):
        valid = self.allowed_dir / "ok.m3u"
        valid.write_text("#EXTM3U\n", encoding="utf-8")

        for bad_path in (
            "ok.m3u",
            str(self.allowed_dir / "sub" / ".." / "ok.m3u"),
            f"{self.allowed_dir}\\sub\\..\\ok.m3u",
        ):
            with self.subTest(bad_path=bad_path):
                with self.assertRaises(PermissionError) as ctx:
                    playlist_bridge._validate_local_playlist_path(bad_path)
                self.assertIn("Access denied", str(ctx.exception))

    def test_rejects_hidden_files(self):
        hidden = self.allowed_dir / ".hidden_canary.m3u"
        hidden.write_text("#EXTM3U\nINERT_CANARY\n", encoding="utf-8")

        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge.get_local_playlist_tracks(str(hidden))
        self.assertIn("hidden", str(ctx.exception).lower())

    def test_rejects_disallowed_extensions_including_in_match(self):
        for name in ("canary.conf", "notes.txt", "README"):
            bad_file = self.allowed_dir / name
            bad_file.write_text(json.dumps({"tracks": [{"title": "X"}]}), encoding="utf-8")
            with self.subTest(file=name):
                with self.assertRaises(PermissionError) as ctx:
                    playlist_bridge.classify_playlist_by_isrc(str(bad_file), "spotify")
                self.assertIn("Access denied", str(ctx.exception))

                with self.assertRaises(PermissionError) as ctx:
                    playlist_bridge.get_local_playlist_tracks(str(bad_file))
                self.assertIn("Access denied", str(ctx.exception))

    def test_rejects_oversized_file(self):
        big = self.allowed_dir / "huge.json"
        with open(big, "wb") as f:
            f.truncate(playlist_bridge.MAX_PLAYLIST_FILE_SIZE_BYTES + 1)

        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge._validate_local_playlist_path(str(big))
        self.assertIn("10 MB", str(ctx.exception))

    def test_rejects_symlinks_escaping_allowed_base_or_targeting_hidden_or_bad_ext(self):
        outside_m3u = self.outside_dir / "outside.m3u"
        outside_m3u.write_text("#EXTM3U\n/secret\n", encoding="utf-8")

        escape_link = self.allowed_dir / "escape.m3u"
        try:
            os.symlink(outside_m3u, escape_link)
        except OSError:
            self.skipTest("Symlinks are not permitted in this environment")

        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge._validate_local_playlist_path(str(escape_link))
        self.assertIn("Access denied", str(ctx.exception))

        hidden_inside = self.allowed_dir / ".secret.m3u"
        hidden_inside.write_text("#EXTM3U\n", encoding="utf-8")
        hidden_link = self.allowed_dir / "alias.m3u"
        os.symlink(hidden_inside, hidden_link)
        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge._validate_local_playlist_path(str(hidden_link))
        self.assertIn("hidden", str(ctx.exception).lower())

        bad_ext_inside = self.allowed_dir / "secret.conf"
        bad_ext_inside.write_text("{}", encoding="utf-8")
        bad_ext_link = self.allowed_dir / "alias_ext.json"
        os.symlink(bad_ext_inside, bad_ext_link)
        with self.assertRaises(PermissionError) as ctx:
            playlist_bridge._validate_local_playlist_path(str(bad_ext_link))
        self.assertIn("Access denied", str(ctx.exception))

    def test_rejects_protected_system_paths(self):
        for path in ("/etc/passwd.m3u", "/proc/self/environ.json", "/home/user/.ssh/id.m3u"):
            with self.subTest(path=path):
                self.assertTrue(playlist_bridge._is_protected_system_path(Path(path)))

    def test_cli_blocks_outside_hidden_canary_files_and_never_leaks_content(self):
        canary_m3u = self.outside_dir / ".hidden_canary.m3u"
        canary_m3u.write_text("#EXTM3U\nINERT_CANARY_M3U_LINE_98765\n", encoding="utf-8")

        canary_any_ext = self.outside_dir / ".hidden_canary.conf"
        canary_any_ext.write_text(
            json.dumps({"tracks": [{"title": "INERT_CANARY_JSON_TITLE_54321", "artist": "A"}]}),
            encoding="utf-8",
        )

        script = str(SCRIPTS_DIR / "playlist_bridge.py")
        commands = [
            ([python_executable(), script, "get", "local", str(canary_m3u)], "INERT_CANARY_M3U_LINE_98765"),
            (
                [python_executable(), script, "export", "local", str(canary_m3u), "--format", "json"],
                "INERT_CANARY_M3U_LINE_98765",
            ),
            ([python_executable(), script, "match", str(canary_any_ext), "spotify"], "INERT_CANARY_JSON_TITLE_54321"),
        ]

        for cmd, canary_token in commands:
            with self.subTest(cmd=cmd[2]):
                proc = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
                combined = proc.stdout + proc.stderr
                self.assertNotEqual(proc.returncode, 0, f"Expected failure for {cmd}, got 0: {combined}")
                self.assertNotIn(canary_token, combined)
                payload = json.loads(proc.stdout)
                self.assertFalse(payload["success"])
                self.assertIn("Access denied", payload["error"])


if __name__ == "__main__":
    unittest.main()
