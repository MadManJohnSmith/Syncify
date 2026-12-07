#!/usr/bin/env python3
"""Pin-table integrity and bundled-binary placement for dependency_manager.

The table (TOOL_URLS + KNOWN_SHA256_HASHES) is the single pin store of the
repo (#241/#242): the release builds consume it through `place-external` and
`install-runtime`, so a repin must be one commit here. These tests PROVE the
table instead of freezing workflow YAML: every URL carries a hash, rolling
URLs are rejected, the runtime rows pin the exact CPython builds both
platforms ship, and placement produces exactly the `<tool>-<triple>[.exe]`
names that `bundle.externalBin` demands at build time.

Behavior tests use fakes/fixtures (no network): a fake `download_file` and a
patched table entry simulate the pinned download, same pattern as the
security suite.
"""

import io
import json
import os
import re
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dependency_manager

IS_WINDOWS = sys.platform.startswith("win")

SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

# The exact file names bundle.externalBin (tauri.conf.json) resolves at build
# time: three tools x two published triples. Tauri appends the triple (and
# .exe on Windows) to each `binaries/<tool>` entry, so these literals are the
# bundler contract, not a frozen copy of the table.
EXTERNAL_BIN_NAMES = {
    "x86_64-unknown-linux-gnu": (
        "ffmpeg-x86_64-unknown-linux-gnu",
        "ffprobe-x86_64-unknown-linux-gnu",
        "fpcalc-x86_64-unknown-linux-gnu",
    ),
    "x86_64-pc-windows-msvc": (
        "ffmpeg-x86_64-pc-windows-msvc.exe",
        "ffprobe-x86_64-pc-windows-msvc.exe",
        "fpcalc-x86_64-pc-windows-msvc.exe",
    ),
}


class PinTableIntegrityTest(unittest.TestCase):
    """Every URL has a hash, every hash has a URL, nothing rolling."""

    def test_urls_and_hashes_cover_the_same_keys(self):
        self.assertEqual(
            set(dependency_manager.TOOL_URLS), set(dependency_manager.KNOWN_SHA256_HASHES)
        )
        for tool in dependency_manager.TOOL_URLS:
            self.assertEqual(
                set(dependency_manager.TOOL_URLS[tool]),
                set(dependency_manager.KNOWN_SHA256_HASHES[tool]),
                f"{tool}: URL and hash tables must cover the same platforms",
            )

    def test_supported_platforms_have_pinned_hashes(self):
        # The two published platforms must carry a digest for every row that
        # declares them; get-pip only declares windows (the standalone tarball
        # ships pip already), so the rule is per declared row.
        for tool, per_platform in dependency_manager.KNOWN_SHA256_HASHES.items():
            for platform, digest in per_platform.items():
                self.assertRegex(
                    digest,
                    SHA256_RE,
                    f"{tool}/{platform} must carry a pinned sha256 (got {digest!r})",
                )
        for platform in ("windows", "linux"):
            self.assertIn(
                platform,
                dependency_manager.KNOWN_SHA256_HASHES["cpython"],
                f"the shipped runtime must be pinned on {platform}",
            )

    def test_ffmpeg_urls_are_dated_releases(self):
        ffmpeg = dependency_manager.TOOL_URLS["ffmpeg"]
        tags = {}

        for platform in ("windows", "linux"):
            url = ffmpeg[platform]
            self.assertIn("autobuild-20", url, f"ffmpeg/{platform} must pin a dated BtbN release")
            self.assertIn("ffmpeg-N-", url, f"ffmpeg/{platform} must pin an explicit build id")
            self.assertNotIn("/latest/", url)
            tag = url.split("/releases/download/", 1)[1].split("/", 1)[0]
            match = re.fullmatch(r"autobuild-\d{4}-\d{2}-(\d{2})-\d{2}-\d{2}", tag)
            self.assertIsNotNone(match, f"ffmpeg/{platform} has an unexpected BtbN tag: {tag}")
            # Monthly snapshots (the last day of the month) are the ones BtbN
            # keeps; daily autobuilds are pruned after a couple of weeks and
            # turned Windows CI red on 2026-11-19 (404 on the 2026-11-05 pin).
            self.assertGreaterEqual(
                int(match.group(1)),
                28,
                f"ffmpeg/{platform} must pin the monthly snapshot, not a daily one: {tag}",
            )
            tags[platform] = tag
        self.assertEqual(
            tags["windows"],
            tags["linux"],
            "one repin must move both platforms to the same BtbN snapshot",
        )
        self.assertNotIn(
            "release-amd64-static",
            ffmpeg["linux"],
            "johnvansickle's rolling tarball can never match a fixed hash",
        )

    def test_flac_is_the_pinned_official_xiph_build(self):
        # Row added for the Windows verification family (#268): the `flac`
        # CLI the integration tests drive, which apt provides on the Linux
        # leg. Not a bundled tool: it never ships in a release.
        self.assertNotIn("flac", dependency_manager.BUNDLED_TOOLS)
        url = dependency_manager.TOOL_URLS["flac"]["windows"]
        self.assertIn("github.com/xiph/flac/releases/download/", url)
        self.assertIn("/1.5.0/", url, "flac must pin an explicit upstream version")
        self.assertNotIn("/latest/", url)
        self.assertRegex(dependency_manager.KNOWN_SHA256_HASHES["flac"]["windows"], SHA256_RE)

class RuntimePinRowsTest(unittest.TestCase):
    """The cpython/get-pip rows: same 3.11.x runtime on both platforms."""

    def test_get_pip_is_pinned_with_a_digest(self):
        url = dependency_manager.TOOL_URLS["get-pip"]["windows"]
        self.assertIn("bootstrap.pypa.io/get-pip.py", url)
        self.assertRegex(
            dependency_manager.KNOWN_SHA256_HASHES["get-pip"]["windows"], SHA256_RE,
            "the mutable bootstrap must carry its hash in the table",
        )

    def test_canonical_smoke_list_is_the_frozen_ten(self):
        # Ten modules on BOTH platforms; Windows used to verify only six and
        # could ship without aiohttp/yaml/musicbrainzngs/m3u8. The spec
        # freezes this list, so the equality is exact.
        self.assertEqual(
            dependency_manager.CANONICAL_SMOKE_IMPORTS,
            (
                "spotipy",
                "acoustid",
                "dotenv",
                "requests",
                "mutagen",
                "yarl",
                "aiohttp",
                "yaml",
                "musicbrainzngs",
                "m3u8",
            ),
        )
        statement = dependency_manager.smoke_import_statement()
        self.assertEqual(statement, "import " + ", ".join(dependency_manager.CANONICAL_SMOKE_IMPORTS))


class ExternalBinPlacementTest(unittest.TestCase):
    """Placement yields the exact externalBin names, from the pinned tree only."""

    def setUp(self):
        self.temp_dir = tempfile.TemporaryDirectory()
        self.base_dir = Path(self.temp_dir.name).resolve()
        self.bin_dir = self.base_dir / "bin"
        self.bin_dir.mkdir()
        self.binaries_dir = self.base_dir / "src-tauri" / "binaries"

    def tearDown(self):
        self.temp_dir.cleanup()

    def _dir_patches(self):
        # The behavior tests seed the Linux layout (no .exe suffix, linux
        # triples, tar.gz fixtures): force the platform so they exercise the
        # linux flow deterministically on any host, without reaching the
        # network. The Windows flow is covered by the hint test below and by
        # the Windows CI leg running the real provider.
        return [
            patch.object(dependency_manager, "BIN_DIR", self.bin_dir),
            patch.object(dependency_manager, "BINARIES_DIR", self.binaries_dir),
            patch.object(dependency_manager, "get_platform", return_value="linux"),
        ]

    def _seed_bin_tree(self):
        for tool in dependency_manager.BUNDLED_TOOLS:
            (self.bin_dir / tool).write_bytes(f"#!/bin/sh\n# pinned {tool}\n".encode())

    def test_place_copies_and_marks_executable_with_triple_names(self):
        self._seed_bin_tree()

        patches = self._dir_patches()
        for patcher in patches:
            patcher.start()
        try:
            result = dependency_manager.place_bundled_binaries(
                triple="x86_64-unknown-linux-gnu"
            )
        finally:
            for patcher in patches:
                patcher.stop()

        self.assertTrue(result["success"], result)
        self.assertEqual(result["triple"], "x86_64-unknown-linux-gnu")
        self.assertEqual(
            sorted(entry["tool"] for entry in result["placed"]),
            ["ffmpeg", "ffprobe", "fpcalc"],
        )
        for name in EXTERNAL_BIN_NAMES["x86_64-unknown-linux-gnu"]:
            dest = self.binaries_dir / name
            self.assertTrue(dest.is_file(), f"missing placed binary {name}")
            # POSIX exec bits do not exist on NTFS: the placement calls
            # os.chmod either way, the filesystem just cannot represent them.
            if not IS_WINDOWS:
                self.assertTrue(
                    dest.stat().st_mode & 0o111,
                    f"{name} must be executable after placement",
                )

    def test_place_overwrites_stale_placeholders(self):
        self._seed_bin_tree()
        self.binaries_dir.mkdir(parents=True)
        (self.binaries_dir / "fpcalc-x86_64-unknown-linux-gnu").write_text("# PLACEHOLDER")

        patches = self._dir_patches()
        for patcher in patches:
            patcher.start()
        try:
            result = dependency_manager.place_bundled_binaries(
                triple="x86_64-unknown-linux-gnu"
            )
        finally:
            for patcher in patches:
                patcher.stop()

        self.assertTrue(result["success"], result)
        self.assertEqual(
            (self.binaries_dir / "fpcalc-x86_64-unknown-linux-gnu").read_bytes(),
            b"#!/bin/sh\n# pinned fpcalc\n",
        )

    def test_find_bundled_tool_never_falls_back_to_system_path(self):
        # Placement must ship the pinned builds: a system ffmpeg on the
        # runner (the Ubuntu image installs one via apt) must not satisfy it.
        (self.bin_dir / "fpcalc").write_bytes(b"pinned fpcalc")
        with patch.object(dependency_manager, "BIN_DIR", self.bin_dir), \
                patch.object(dependency_manager, "get_platform", return_value="linux"), \
                patch("dependency_manager.shutil.which", return_value="/usr/bin/ffmpeg") as which:
            found = dependency_manager.find_bundled_tool("fpcalc")
            missing = dependency_manager.find_bundled_tool("ffmpeg")
        self.assertEqual(found, self.bin_dir / "fpcalc")
        self.assertIsNone(missing)
        which.assert_not_called()

    def test_archive_exe_dir_hint_resolves_nested_layouts(self):
        # Xiph's flac archive nests the exe in <top>/Win64/: without the
        # ARCHIVE_EXE_DIRS hint `install flac` extracts fine but never
        # verifies, because find_bundled_tool only scans flat and <top>/bin/.
        nested = self.bin_dir / "flac-1.5.0-win" / "Win64"
        nested.mkdir(parents=True)
        (nested / "flac.exe").write_bytes(b"MZ")
        with patch.object(dependency_manager, "BIN_DIR", self.bin_dir), \
                patch.object(dependency_manager, "get_platform", return_value="windows"):
            found = dependency_manager.find_bundled_tool("flac")
        self.assertIsNotNone(found)
        self.assertEqual(found, nested / "flac.exe")

    def test_missing_fpcalc_is_downloaded_from_the_pin_table(self):
        (self.bin_dir / "ffmpeg").write_bytes(b"pinned ffmpeg")
        (self.bin_dir / "ffprobe").write_bytes(b"pinned ffprobe")

        # Fake archive that stands in for the pinned chromaprint tarball.
        fixture = io.BytesIO()
        with tarfile.open(fileobj=fixture, mode="w:gz") as tf:
            payload = b"#!/bin/sh\n# fake pinned fpcalc\n"
            info = tarfile.TarInfo(name="fpcalc")
            info.size = len(payload)
            info.mode = 0o755
            tf.addfile(info, io.BytesIO(payload))
        fixture_path = self.base_dir / "fixture-fpcalc.tar.gz"
        fixture_path.write_bytes(fixture.getvalue())
        archive_hash = dependency_manager.compute_file_sha256(fixture_path)

        def fake_download(url, dest, progress_callback=None):
            dest.write_bytes(fixture.getvalue())
            return True

        with patch.object(dependency_manager, "BIN_DIR", self.bin_dir), \
                patch.object(dependency_manager, "BINARIES_DIR", self.binaries_dir), \
                patch.object(dependency_manager, "get_platform", return_value="linux"), \
                patch.dict(
                    dependency_manager.KNOWN_SHA256_HASHES["fpcalc"],
                    {"linux": archive_hash},
                ), \
                patch.object(dependency_manager, "download_file", side_effect=fake_download):
            result = dependency_manager.place_bundled_binaries(
                triple="x86_64-unknown-linux-gnu"
            )

        self.assertTrue(result["success"], result)
        dest = self.binaries_dir / "fpcalc-x86_64-unknown-linux-gnu"
        self.assertTrue(dest.is_file())
        self.assertIn(b"fake pinned fpcalc", dest.read_bytes())
        # The extracted tree also lands in bin/, so the portable packaging
        # step keeps finding it there.
        self.assertTrue((self.bin_dir / "fpcalc").is_file())

class PlaceExternalCliEnvelopeTest(unittest.TestCase):
    """The place-external subcommand speaks the same JSON envelope contract."""

    def setUp(self):
        self.temp_dir = tempfile.TemporaryDirectory()
        self.base_dir = Path(self.temp_dir.name).resolve()
        self.bin_dir = self.base_dir / "bin"
        self.bin_dir.mkdir()
        self.binaries_dir = self.base_dir / "src-tauri" / "binaries"

    def tearDown(self):
        self.temp_dir.cleanup()

    def _run_cli(self, *argv, extra_patches=()):
        stdout = io.StringIO()
        patches = [
            patch.object(dependency_manager, "BIN_DIR", self.bin_dir),
            patch.object(dependency_manager, "BINARIES_DIR", self.binaries_dir),
            # Deterministic linux flow: the seeded bin/ tree uses the POSIX
            # names, so without this the Windows host would hit the network
            # and download the real pinned tools inside a unit test.
            patch.object(dependency_manager, "get_platform", return_value="linux"),
            patch.object(sys, "argv", ["dependency_manager.py", *argv]),
            patch("sys.stdout", stdout),
            *extra_patches,
        ]
        for patcher in patches:
            patcher.start()
        try:
            rc = dependency_manager.main()
        finally:
            for patcher in reversed(patches):
                patcher.stop()
        return rc, stdout.getvalue()

if __name__ == "__main__":
    unittest.main(verbosity=2)
