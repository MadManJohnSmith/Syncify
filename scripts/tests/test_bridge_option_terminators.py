#!/usr/bin/env python3
"""Regression tests for CWE-88 option injection in ffprobe and fpcalc calls.

Audio files or directories whose names start with `-` (e.g. `-version.flac`)
must never be interpreted as CLI flags by `ffprobe`, `fpcalc`, or the bridge
CLI `argparse` parsers.
"""

import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import scanner_bridge
from services.acoustid_matcher import AcoustIDMatcher


def _make_shim(directory: Path, name: str, body: str) -> Path:
    """Create a cross-platform executable Python shim (.cmd wrapper on Windows)."""
    py_script = directory / f"{name}_shim.py"
    py_script.write_text(body, encoding="utf-8")

    if os.name == "nt":
        wrapper = directory / f"{name}.cmd"
        wrapper.write_text(
            f'@echo off\r\n"{sys.executable}" "{py_script}" %*\r\n',
            encoding="utf-8",
        )
        return wrapper

    py_script.write_text(f"#!{sys.executable}\n{body}", encoding="utf-8")
    py_script.chmod(py_script.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return py_script


def _disable_mutagen_env(directory: Path, base_env: dict) -> dict:
    """Return an env dict whose PYTHONPATH forces scanner_bridge to use ffprobe."""
    stub_dir = directory / "no_mutagen"
    stub_dir.mkdir(exist_ok=True)
    (stub_dir / "mutagen.py").write_text(
        "raise ImportError('disabled for ffprobe fallback test')\n",
        encoding="utf-8",
    )
    env = base_env.copy()
    existing = env.get("PYTHONPATH")
    env["PYTHONPATH"] = (
        f"{stub_dir}{os.pathsep}{existing}" if existing else str(stub_dir)
    )
    return env


class TestBridgeOptionTerminators(unittest.TestCase):
    """Verify resolved absolute paths and explicit option terminators (-i / --)."""

    def test_scanner_bridge_scan_dot_passes_dash_i_and_resolved_path_to_ffprobe(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            music_dir = root / "music"
            music_dir.mkdir()
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            argv_log = root / "ffprobe_argv.jsonl"
            shim = _make_shim(
                root,
                "ffprobe",
                (
                    "import json, sys\n"
                    f"with open({str(argv_log)!r}, 'a', encoding='utf-8') as f:\n"
                    "    f.write(json.dumps(sys.argv[1:]) + '\\n')\n"
                    "print(json.dumps({'format': {'duration': '12.5', 'tags': {'title': 'Dash'}}, "
                    "'streams': [{'codec_type': 'audio', 'sample_rate': '44100', 'channels': 2}]}))\n"
                ),
            )

            env = _disable_mutagen_env(root, os.environ)
            env["FFPROBE_PATH"] = str(shim)

            proc = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "scanner_bridge.py"), "scan", "."],
                cwd=str(music_dir),
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )

            self.assertEqual(proc.returncode, 0, msg=proc.stderr)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["success"])
            self.assertEqual(payload["data"]["total_files"], 1)

            calls = [json.loads(line) for line in argv_log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(calls), 1)
            self.assertEqual(calls[0][-2:], ["-i", expected_path])
            self.assertNotIn("-version.flac", calls[0])

    def test_scanner_bridge_metadata_accepts_double_dash_for_leading_dash_filename(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            music_dir = root / "music"
            music_dir.mkdir()
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            argv_log = root / "ffprobe_argv.jsonl"
            shim = _make_shim(
                root,
                "ffprobe",
                (
                    "import json, sys\n"
                    f"with open({str(argv_log)!r}, 'a', encoding='utf-8') as f:\n"
                    "    f.write(json.dumps(sys.argv[1:]) + '\\n')\n"
                    "print(json.dumps({'format': {'duration': '12.5', 'tags': {'title': 'Dash'}}, "
                    "'streams': [{'codec_type': 'audio'}]}))\n"
                ),
            )

            env = _disable_mutagen_env(root, os.environ)
            env["FFPROBE_PATH"] = str(shim)

            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS_DIR / "scanner_bridge.py"),
                    "metadata",
                    "--",
                    "-version.flac",
                ],
                cwd=str(music_dir),
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )

            self.assertEqual(proc.returncode, 0, msg=proc.stderr)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["success"])

            calls = [json.loads(line) for line in argv_log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(calls), 1)
            self.assertEqual(calls[0][-2:], ["-i", expected_path])

    def test_fingerprint_bridge_duplicates_dot_passes_double_dash_and_resolved_path_to_fpcalc(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            music_dir = root / "music"
            music_dir.mkdir()
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            argv_log = root / "fpcalc_argv.jsonl"
            shim = _make_shim(
                root,
                "fpcalc",
                (
                    "import json, sys\n"
                    f"with open({str(argv_log)!r}, 'a', encoding='utf-8') as f:\n"
                    "    f.write(json.dumps(sys.argv[1:]) + '\\n')\n"
                    "if sys.argv[1:] == ['-v']:\n"
                    "    print('fpcalc version 1.5.1')\n"
                    "else:\n"
                    "    print('DURATION=120')\n"
                    "    print('FINGERPRINT=AQAAtestfingerprint')\n"
                ),
            )

            env = os.environ.copy()
            env["FPCALC_PATH"] = str(shim)

            proc = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "fingerprint_bridge.py"), "duplicates", "."],
                cwd=str(music_dir),
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )

            self.assertEqual(proc.returncode, 0, msg=proc.stderr)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["success"])
            self.assertEqual(payload["data"]["total_files_scanned"], 1)

            calls = [json.loads(line) for line in argv_log.read_text(encoding="utf-8").splitlines()]
            fp_calls = [c for c in calls if c != ["-v"]]
            self.assertEqual(fp_calls, [["--", expected_path]])

    def test_fingerprint_bridge_fingerprint_accepts_double_dash_for_leading_dash_filename(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            music_dir = root / "music"
            music_dir.mkdir()
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            argv_log = root / "fpcalc_argv.jsonl"
            shim = _make_shim(
                root,
                "fpcalc",
                (
                    "import json, sys\n"
                    f"with open({str(argv_log)!r}, 'a', encoding='utf-8') as f:\n"
                    "    f.write(json.dumps(sys.argv[1:]) + '\\n')\n"
                    "if sys.argv[1:] == ['-v']:\n"
                    "    print('fpcalc version 1.5.1')\n"
                    "else:\n"
                    "    print('DURATION=120')\n"
                    "    print('FINGERPRINT=AQAAtestfingerprint')\n"
                ),
            )

            env = os.environ.copy()
            env["FPCALC_PATH"] = str(shim)

            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS_DIR / "fingerprint_bridge.py"),
                    "fingerprint",
                    "--",
                    "-version.flac",
                ],
                cwd=str(music_dir),
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )

            self.assertEqual(proc.returncode, 0, msg=proc.stderr)
            payload = json.loads(proc.stdout)
            self.assertTrue(payload["success"])

            calls = [json.loads(line) for line in argv_log.read_text(encoding="utf-8").splitlines()]
            fp_calls = [c for c in calls if c != ["-v"]]
            self.assertEqual(fp_calls, [["--", expected_path]])

    def test_extract_metadata_ffprobe_resolves_relative_leading_dash_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            music_dir = Path(tmp)
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            fake_res = MagicMock(
                returncode=0,
                stdout=json.dumps({"format": {"tags": {}}, "streams": []}),
            )

            old_cwd = os.getcwd()
            try:
                os.chdir(music_dir)
                with patch("scanner_bridge.subprocess.run", return_value=fake_res) as mock_run:
                    info = scanner_bridge.extract_metadata_ffprobe(Path("-version.flac"))
            finally:
                os.chdir(old_cwd)

            self.assertIsNotNone(info)
            cmd = mock_run.call_args[0][0]
            self.assertEqual(cmd[-2:], ["-i", expected_path])

    def test_acoustid_get_fingerprint_resolves_relative_leading_dash_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            music_dir = Path(tmp)
            audio = music_dir / "-version.flac"
            audio.write_bytes(b"inert")
            expected_path = str(audio.resolve())

            fake_res = MagicMock(
                returncode=0,
                stdout="DURATION=120\nFINGERPRINT=AQAAtest\n",
                stderr="",
            )

            matcher = AcoustIDMatcher(api_key="dummy", fpcalc_path="/usr/bin/fpcalc")
            old_cwd = os.getcwd()
            try:
                os.chdir(music_dir)
                with patch("services.acoustid_matcher.subprocess.run", return_value=fake_res) as mock_run:
                    fp = matcher.get_fingerprint(Path("-version.flac"))
            finally:
                os.chdir(old_cwd)

            self.assertEqual(fp, (120, "AQAAtest"))
            cmd = mock_run.call_args[0][0]
            self.assertEqual(cmd, ["/usr/bin/fpcalc", "--", expected_path])


if __name__ == "__main__":
    unittest.main(verbosity=2)
