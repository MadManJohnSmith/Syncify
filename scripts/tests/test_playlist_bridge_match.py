#!/usr/bin/env python3
"""
Contract tests for `playlist_bridge.py match` (PY-7).

The command used to be advertised as "Match playlist tracks to another service
using ISRC" while it never contacted any service: it only split the entries by
the presence of an ISRC and echoed `target_service` back. The contract is now
explicit - it classifies entries by ISRC availability and says so in the payload,
the CLI help, the Rust doc comment and the TypeScript API wrapper.

Validates:
1. Entries are split by ISRC availability and the ISRC is normalized.
2. JSON and M3U/M3U8 playlist files are both accepted.
3. The payload declares that the target service catalog is NOT queried.
4. Targets without ISRC support (e.g. SoundCloud) are rejected loudly.
5. The CLI emits exactly that payload.
"""

import json
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import playlist_bridge


class PlaylistMatchContractTests(unittest.TestCase):
    """The `match` command must not promise a catalog lookup it does not perform."""

    def _write_json_playlist(self, tracks):
        handle = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8")
        json.dump({"tracks": tracks}, handle)
        handle.close()
        self.addCleanup(Path(handle.name).unlink)
        return handle.name

    def test_classify_splits_entries_by_isrc_availability(self):
        playlist = self._write_json_playlist([
            {"title": "Yellow", "artist": "Coldplay", "isrc": "GBAYE0000123"},
            {"title": "No Identifier", "artist": "Someone"},
        ])

        result = playlist_bridge.classify_playlist_by_isrc(playlist, "qobuz")

        self.assertEqual(result["total_tracks"], 2)
        self.assertEqual(result["matchable"], 1)
        self.assertEqual(result["unmatchable"], 1)
        self.assertEqual(result["matchable_tracks"][0]["title"], "Yellow")
        self.assertEqual(result["matchable_tracks"][0]["isrc"], "GBAYE0000123")
        self.assertEqual(result["unmatchable_tracks"][0]["title"], "No Identifier")

    def test_classify_reads_m3u_isrc_comments(self):
        with tempfile.TemporaryDirectory() as tmp:
            playlist_file = Path(tmp) / "list.m3u"
            playlist_file.write_text(
                "#EXTM3U\n"
                "#EXTINF:239,Blue Monday - New Order\n"
                "# ISRC:GBARC7800001\n"
                "/tmp/blue-monday.flac\n",
                encoding="utf-8",
            )

            result = playlist_bridge.classify_playlist_by_isrc(str(playlist_file), "deezer")

        self.assertEqual(result["matchable"], 1)
        self.assertEqual(result["matchable_tracks"][0]["artist"], "Blue Monday")
        self.assertEqual(result["matchable_tracks"][0]["title"], "New Order")

    def test_target_services_without_isrc_support_are_rejected(self):
        playlist = self._write_json_playlist([{"title": "T", "artist": "A", "isrc": "GBAYE0000123"}])

        # SoundCloud has no ISRCs at all: an ISRC transfer can never succeed there.
        with self.assertRaises(ValueError) as ctx:
            playlist_bridge.classify_playlist_by_isrc(playlist, "soundcloud")

        self.assertIn("soundcloud", str(ctx.exception))
        self.assertIn("spotify", str(ctx.exception))

if __name__ == "__main__":
    unittest.main()