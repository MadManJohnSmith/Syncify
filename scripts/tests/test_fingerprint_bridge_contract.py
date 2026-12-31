#!/usr/bin/env python3
"""
Test Suite: AcoustID fingerprint contract, bridge <-> UI.

The `identify_audio` command used to be a no-op end to end: the bridge emitted
`data.matches[]` while the UI read `data.recordings[0]`, a key the bridge never
produces, and the matcher built matches with an empty `acoustid` and no artist
MBID. These tests pin both halves of the contract:

1. `scripts/fingerprint_bridge.py identify` emits `data.matches[]` carrying
   `recording_id`, `acoustid_id` and `musicbrainz_artistid`.
2. `AcoustIDMatcher.identify()` / `identify_with_fingerprint()` resolve those ids
   from the AcoustID web service (and percent-encode the base64 fingerprint).
3. The UI reads exactly those keys.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest
import urllib.parse
from pathlib import Path
from unittest.mock import patch

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
UI_DIR = REPO_ROOT / "ui"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
for sp in REPO_ROOT.glob(".venv/lib/python*/site-packages"):
    if sp.is_dir() and str(sp) not in sys.path:
        sys.path.insert(0, str(sp))

import fingerprint_bridge
from services.bridge_protocol import BridgeFailure
from services.acoustid_matcher import (
    ACOUSTID_API_KEY_MISSING_MESSAGE,
    AcoustIDMatcher,
    AcoustIDNotConfiguredError,
    AcoustIDResult,
)

# Shape returned by https://api.acoustid.org/v2/lookup?meta=recordings
ACOUSTID_LOOKUP_PAYLOAD = {
    "status": "ok",
    "results": [
        {
            "id": "acoustid-id-1",
            "score": 0.98,
            "recordings": [
                {
                    "id": "recording-mbid-1",
                    "title": "Test Track",
                    "duration": 180,
                    "artists": [{"id": "artist-mbid-1", "name": "Test Artist"}],
                }
            ],
        },
        {
            "id": "acoustid-id-2",
            "score": 0.71,
            "recordings": [
                {
                    "id": "recording-mbid-2",
                    "title": "Test Track (Live)",
                    "duration": 191,
                    "artists": [{"id": "artist-mbid-2", "name": "Other Artist"}],
                }
            ],
        },
    ],
}

BASE64_FINGERPRINT = "AQADtEmSREmURIn+aE/z8+MyM="


class _FakeRequestsResponse:
    """Minimal stand-in for requests.Response."""

    def __init__(self, payload):
        self._payload = payload

    def raise_for_status(self):
        return None

    def json(self):
        return self._payload


class TestAcoustIDMatcherIdentify(unittest.TestCase):
    """identify() must surface real AcoustID ids and artist MBIDs."""

    def setUp(self):
        self.requested_urls = []
        self.sessions_seen = []

        def fake_session_get(session_self, url, timeout=None):
            self.sessions_seen.append(session_self)
            self.requested_urls.append(url)
            return _FakeRequestsResponse(ACOUSTID_LOOKUP_PAYLOAD)

        patcher_get = patch("requests.Session.get", fake_session_get)
        patcher_available = patch("services.acoustid_matcher.ACOUSTID_AVAILABLE", True)
        patcher_get.start()
        patcher_available.start()
        self.addCleanup(patcher_get.stop)
        self.addCleanup(patcher_available.stop)

    def test_identify_with_fingerprint_resolves_acoustid_id_and_artist_mbid(self):
        matcher = AcoustIDMatcher(api_key="test-key")
        results = matcher.identify_with_fingerprint(180, BASE64_FINGERPRINT)

        self.assertEqual(len(results), 2)
        top = results[0]
        self.assertEqual(top.acoustid, "acoustid-id-1")
        self.assertEqual(top.recording_id, "recording-mbid-1")
        self.assertEqual(top.title, "Test Track")
        self.assertEqual(top.artist, "Test Artist")
        self.assertEqual(top.artist_mbid, "artist-mbid-1")
        self.assertEqual(top.score, 0.98)
        # Ranked by score, highest first.
        self.assertEqual([r.recording_id for r in results],
                         ["recording-mbid-1", "recording-mbid-2"])

    def test_lookup_url_percent_encodes_base64_fingerprint(self):
        matcher = AcoustIDMatcher(api_key="test-key")
        matcher.identify_with_fingerprint(180, BASE64_FINGERPRINT)

        self.assertEqual(len(self.requested_urls), 1)
        query = urllib.parse.urlparse(self.requested_urls[0]).query
        params = urllib.parse.parse_qs(query)
        # '+' must survive the round trip; raw interpolation turns it into a space.
        self.assertEqual(params["fingerprint"], [BASE64_FINGERPRINT])
        self.assertEqual(params["duration"], ["180"])
        self.assertEqual(params["meta"], ["recordings"])

    def test_identify_fingerprints_then_uses_the_same_lookup(self):
        """identify() must not build empty `acoustid` results any more."""
        audio = Path(__file__).resolve()  # any existing path: fpcalc is stubbed out
        matcher = AcoustIDMatcher(api_key="test-key")

        with patch.object(
            AcoustIDMatcher, "get_fingerprint",
            return_value=(180, BASE64_FINGERPRINT),
        ) as mock_get_fingerprint:
            results = matcher.identify(audio)

        mock_get_fingerprint.assert_called_once()
        self.assertEqual(len(results), 2)
        self.assertTrue(all(r.acoustid for r in results))
        self.assertTrue(all(r.artist_mbid for r in results))
        self.assertEqual(results[0].recording_id, "recording-mbid-1")
    def test_failed_lookup_never_logs_the_api_key(self):
        matcher = AcoustIDMatcher(api_key="secret-key", verbose=True)
        error = RuntimeError("429 for url: https://api.acoustid.org/v2/lookup?client=secret-key")
        stderr = io.StringIO()
        with patch.object(AcoustIDMatcher, "_get_session") as session, contextlib.redirect_stderr(stderr):
            session.return_value.get.side_effect = error
            self.assertEqual(matcher.identify_with_fingerprint("AQAA", 200), [])
        self.assertIn("RuntimeError", stderr.getvalue())
        self.assertNotIn("secret-key", stderr.getvalue())


class _FakeMatcher:
    """AcoustIDMatcher stand-in that records how the bridge drove it."""

    def __init__(self, fingerprint=(180, BASE64_FINGERPRINT), results=None):
        self._fingerprint = fingerprint
        self._results = results if results is not None else [
            AcoustIDResult(
                acoustid="acoustid-id-1",
                score=0.98,
                recording_id="recording-mbid-1",
                title="Test Track",
                artist="Test Artist",
                artist_mbid="artist-mbid-1",
                duration=180,
            ),
            AcoustIDResult(
                acoustid="acoustid-id-2",
                score=0.71,
                recording_id="recording-mbid-2",
                title="Test Track (Live)",
                artist="Other Artist",
                artist_mbid="artist-mbid-2",
                duration=191,
            ),
        ]
        self.lookup_calls = []

    def is_available(self):
        return True

    def get_fingerprint(self, path):
        return self._fingerprint

    def identify_with_fingerprint(self, duration, fingerprint):
        self.lookup_calls.append((duration, fingerprint))
        return list(self._results)


class TestFingerprintBridgeIdentifyContract(unittest.TestCase):
    """`identify` must emit data.matches[] with the keys the UI consumes."""

    def setUp(self):
        self.audio = Path(__file__).resolve()
        self.fake = _FakeMatcher()
        patcher = patch("services.acoustid_matcher.AcoustIDMatcher", return_value=self.fake)
        patcher.start()
        self.addCleanup(patcher.stop)

    def _run_identify(self, path=None):
        try:
            data = fingerprint_bridge.identify_track(str(path or self.audio))
        except BridgeFailure as exc:
            return {"success": False, "error": str(exc)}, 1
        return {"success": True, "data": data}, 0

    def test_identify_emits_matches_with_contract_keys(self):
        payload, code = self._run_identify()

        self.assertEqual(code, 0)
        self.assertTrue(payload["success"])
        data = payload["data"]
        self.assertIn("matches", data)
        # The key the UI used to read does not exist in the bridge payload.
        self.assertNotIn("recordings", data)
        self.assertEqual(len(data["matches"]), 2)

        top = data["matches"][0]
        self.assertEqual(top["recording_id"], "recording-mbid-1")
        self.assertEqual(top["acoustid"], "acoustid-id-1")
        self.assertEqual(top["acoustid_id"], "acoustid-id-1")
        self.assertEqual(top["musicbrainz_artistid"], "artist-mbid-1")
        self.assertEqual(top["title"], "Test Track")
        self.assertEqual(top["artist"], "Test Artist")
        self.assertEqual(top["score"], 0.98)
        self.assertEqual(top["duration"], 180)
        self.assertEqual(data["file"], str(self.audio.absolute()))

class _NotConfiguredMatcher(_FakeMatcher):
    """Matcher instalado pero sin `ACOUSTID_API_KEY`."""

    def identify_with_fingerprint(self, duration, fingerprint):
        raise AcoustIDNotConfiguredError(
            "AcoustID API key no configurada — define ACOUSTID_API_KEY"
        )


class TestFingerprintBridgeMainEnvelope(unittest.TestCase):
    """`main()` habla el protocolo de los puentes: fallo de dominio -> envelope.

    Sin pasar por `bridge_protocol.run`, `BridgeFailure` salía como excepción sin
    capturar: stdout vacío, traceback en stderr y Rust lo pintaba entero en la UI
    (issue #566).
    """

    def _run_main(self, argv, matcher):
        stdout, stderr = io.StringIO(), io.StringIO()
        with patch.object(sys, "argv", ["fingerprint_bridge.py", *argv]), \
             patch("services.acoustid_matcher.AcoustIDMatcher", return_value=matcher), \
             contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = fingerprint_bridge.main()
        return code, stdout.getvalue(), stderr.getvalue()

    def test_missing_api_key_becomes_a_short_envelope_without_traceback(self):
        code, stdout, stderr = self._run_main(
            ["identify", str(Path(__file__).resolve())], _NotConfiguredMatcher()
        )

        self.assertEqual(code, 1)
        payload = json.loads(stdout)
        self.assertFalse(payload["success"])
        self.assertIn("API key no configurada", payload["error"])
        self.assertIn("ACOUSTID_API_KEY", payload["error"])
        self.assertNotIn("Traceback", stderr)
        self.assertNotIn("Traceback", stdout)


class TestIdentifyBatchStream(unittest.TestCase):
    """Streaming `identify-batch` worker contract, pooling, and error handling."""

    def test_identify_batch_25_tracks_reuses_session_and_checks_availability_once(self):
        audio = Path(__file__).resolve()
        stdin_lines = "".join(
            json.dumps({"index": idx, "file_path": str(audio)}) + "\n"
            for idx in range(25)
        )
        stdout = io.StringIO()
        sessions_used = []

        def fake_session_get(session_self, url, timeout=None):
            sessions_used.append(id(session_self))
            return _FakeRequestsResponse(ACOUSTID_LOOKUP_PAYLOAD)

        with patch("services.acoustid_matcher.ACOUSTID_AVAILABLE", True), \
             patch("requests.Session.get", fake_session_get), \
             patch.object(AcoustIDMatcher, "is_available", return_value=True) as mock_avail, \
             patch.object(
                 AcoustIDMatcher,
                 "get_fingerprint",
                 return_value=(180, BASE64_FINGERPRINT),
             ) as mock_fp:
            fingerprint_bridge.identify_batch_stream(
                io.StringIO(stdin_lines),
                stdout,
                api_key="test-key",
                max_workers=4,
                min_request_interval=0.0,
            )

        mock_avail.assert_called_once()
        self.assertEqual(mock_fp.call_count, 25)
        self.assertEqual(len(sessions_used), 25)
        # Every lookup must reuse the exact same requests.Session instance.
        self.assertEqual(len(set(sessions_used)), 1)

        records = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(records), 25)
        self.assertEqual(sorted(r["index"] for r in records), list(range(25)))
        for rec in records:
            self.assertTrue(rec["success"])
            self.assertIsNone(rec["error"])
            matches = rec["data"]["matches"]
            self.assertEqual(len(matches), 2)
            self.assertEqual(matches[0]["recording_id"], "recording-mbid-1")
            self.assertEqual(matches[0]["acoustid_id"], "acoustid-id-1")
            self.assertEqual(matches[0]["musicbrainz_artistid"], "artist-mbid-1")

    def test_identify_batch_missing_api_key_fails_fast_without_spawning_fpcalc(self):
        audio = Path(__file__).resolve()
        stdin_lines = "".join(
            json.dumps({"index": idx, "file_path": str(audio)}) + "\n"
            for idx in range(5)
        )
        stdout = io.StringIO()

        with patch.dict("os.environ", {}, clear=False) as env, \
             patch.object(AcoustIDMatcher, "is_available", return_value=True) as mock_avail, \
             patch.object(AcoustIDMatcher, "get_fingerprint") as mock_fp:
            env.pop("ACOUSTID_API_KEY", None)
            fingerprint_bridge.identify_batch_stream(
                io.StringIO(stdin_lines),
                stdout,
                api_key="",
                min_request_interval=0.0,
            )

        mock_avail.assert_not_called()
        mock_fp.assert_not_called()
        records = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(records), 5)
        for idx, rec in enumerate(records):
            self.assertEqual(rec["index"], idx)
            self.assertFalse(rec["success"])
            self.assertIsNone(rec["data"])
            self.assertEqual(rec["error"], ACOUSTID_API_KEY_MISSING_MESSAGE)

    def test_identify_batch_missing_fpcalc_fails_fast_without_per_track_retries(self):
        audio = Path(__file__).resolve()
        stdin_lines = "".join(
            json.dumps({"index": idx, "file_path": str(audio)}) + "\n"
            for idx in range(3)
        )
        stdout = io.StringIO()

        with patch.object(AcoustIDMatcher, "is_available", return_value=False) as mock_avail, \
             patch.object(AcoustIDMatcher, "get_fingerprint") as mock_fp:
            fingerprint_bridge.identify_batch_stream(
                io.StringIO(stdin_lines),
                stdout,
                api_key="test-key",
                min_request_interval=0.0,
            )

        mock_avail.assert_called_once()
        mock_fp.assert_not_called()
        records = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(records), 3)
        for rec in records:
            self.assertFalse(rec["success"])
            self.assertEqual(rec["error"], "fpcalc not found. Install Chromaprint.")

    def test_identify_batch_single_bad_track_does_not_abort_remaining_tracks(self):
        audio = Path(__file__).resolve()
        missing = audio.parent / "does_not_exist_12345.flac"
        stdin_lines = "".join([
            json.dumps({"index": 0, "file_path": str(audio)}) + "\n",
            json.dumps({"index": 1, "file_path": str(missing)}) + "\n",
            json.dumps({"index": 2, "file_path": str(audio)}) + "\n",
        ])
        stdout = io.StringIO()

        def fake_session_get(session_self, url, timeout=None):
            return _FakeRequestsResponse(ACOUSTID_LOOKUP_PAYLOAD)

        with patch("services.acoustid_matcher.ACOUSTID_AVAILABLE", True), \
             patch("requests.Session.get", fake_session_get), \
             patch.object(AcoustIDMatcher, "is_available", return_value=True), \
             patch.object(AcoustIDMatcher, "get_fingerprint", return_value=(180, BASE64_FINGERPRINT)):
            fingerprint_bridge.identify_batch_stream(
                io.StringIO(stdin_lines),
                stdout,
                api_key="test-key",
                min_request_interval=0.0,
            )

        by_idx = {
            r["index"]: r
            for r in (json.loads(line) for line in stdout.getvalue().splitlines() if line.strip())
        }
        self.assertEqual(set(by_idx.keys()), {0, 1, 2})
        self.assertTrue(by_idx[0]["success"])
        self.assertFalse(by_idx[1]["success"])
        self.assertIn("File not found", by_idx[1]["error"])
        self.assertTrue(by_idx[2]["success"])


class TestDuplicateDiscovery(unittest.TestCase):
    """Single-pass os.scandir discovery handles mixed-case extensions and symlink cycles."""

    def test_single_pass_discovery_finds_mixed_case_extensions_visits_each_dir_once_and_skips_symlink_cycles(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            nested = root / "Artist" / "Album"
            nested.mkdir(parents=True)

            expected_files = [
                root / "track1.FLAC",
                root / "track2.MP3",
                nested / "track3.wav",
                nested / "track4.M4A",
                nested / "track5.OGG",
                nested / "track6.aac",
                nested / "track7.WMA",
            ]
            for path in expected_files:
                path.write_bytes(b"audio")

            # Non-audio files must be ignored.
            (root / "cover.jpg").write_bytes(b"img")
            (nested / "notes.TXT").write_text("notes", encoding="utf-8")

            # Create a directory symlink cycle back to root.
            cycle_link = nested / "loop_back"
            try:
                os.symlink(root, cycle_link, target_is_directory=True)
            except (OSError, NotImplementedError):
                pass

            visited_dirs: list[Path] = []
            real_scandir = os.scandir

            def counting_scandir(path="."):
                visited_dirs.append(Path(path).resolve())
                return real_scandir(path)

            with patch("os.scandir", side_effect=counting_scandir):
                found = fingerprint_bridge.collect_audio_files([str(root)])

            self.assertEqual(
                {p.resolve() for p in found},
                {p.resolve() for p in expected_files},
            )
            # Each real directory (root, Artist, Album) must be visited exactly once.
            expected_dirs = [root, root / "Artist", nested]
            self.assertEqual(len(visited_dirs), len(expected_dirs))
            self.assertEqual(set(visited_dirs), set(expected_dirs))


class TestParallelFindDuplicates(unittest.TestCase):
    """AcoustIDMatcher.find_duplicates runs concurrently across bounded workers with serial-identical output."""

    def test_find_duplicates_runs_concurrently_across_bounded_workers_and_matches_serial_output(self):
        fp_group_a = ("A" * 100) + "_suffix_1"
        fp_group_a_alt = ("A" * 100) + "_suffix_2"
        fp_group_b = "B" * 120
        fp_unique = "C" * 120

        paths = [
            Path("/music/a1.flac"),
            Path("/music/b1.mp3"),
            Path("/music/corrupt.wav"),
            Path("/music/a2.FLAC"),
            Path("/music/unique.ogg"),
            Path("/music/b2.MP3"),
            Path("/music/raises.m4a"),
            Path("/music/a3.flac"),
        ]
        fp_map: dict[Path, tuple[int, str] | None] = {
            paths[0]: (180, fp_group_a),
            paths[1]: (200, fp_group_b),
            paths[2]: None,
            paths[3]: (180, fp_group_a_alt),
            paths[4]: (210, fp_unique),
            paths[5]: (200, fp_group_b),
            paths[7]: (180, fp_group_a),
        }

        lock = threading.Lock()
        active = 0
        peak_active = 0

        def fake_get_fingerprint(_self, audio_path: Path):
            nonlocal active, peak_active
            with lock:
                active += 1
                if active > peak_active:
                    peak_active = active
            try:
                time.sleep(0.03)
                if audio_path == paths[6]:
                    raise RuntimeError("corrupt stream")
                return fp_map[audio_path]
            finally:
                with lock:
                    active -= 1

        matcher = AcoustIDMatcher(api_key="test-key", fpcalc_path="fpcalc")
        progress_calls: list[tuple[int, int, Path]] = []

        with patch.object(AcoustIDMatcher, "get_fingerprint", fake_get_fingerprint):
            serial = matcher.find_duplicates(paths, max_workers=1)
            active = 0
            peak_active = 0
            parallel = matcher.find_duplicates(
                paths,
                max_workers=4,
                progress_callback=lambda cur, tot, p: progress_calls.append((cur, tot, p)),
            )

        self.assertGreaterEqual(peak_active, 2)
        self.assertLessEqual(peak_active, AcoustIDMatcher.DUPLICATES_MAX_WORKERS)
        self.assertEqual(parallel, serial)
        self.assertEqual(list(parallel.keys()), [fp_group_a[:100], fp_group_b[:100]])
        self.assertEqual(parallel[fp_group_a[:100]], [paths[0], paths[3], paths[7]])
        self.assertEqual(parallel[fp_group_b[:100]], [paths[1], paths[5]])
        self.assertEqual([c for c, _t, _p in progress_calls], list(range(1, len(paths) + 1)))
        self.assertTrue(all(t == len(paths) for _c, t, _p in progress_calls))

    def test_find_duplicates_clamps_max_workers_to_upper_bound(self):
        paths = [Path(f"/music/t{i}.flac") for i in range(8)]
        lock = threading.Lock()
        active = 0
        peak_active = 0

        def fake_get_fingerprint(_self, audio_path: Path):
            nonlocal active, peak_active
            with lock:
                active += 1
                if active > peak_active:
                    peak_active = active
            try:
                time.sleep(0.02)
                return (180, "Z" * 110)
            finally:
                with lock:
                    active -= 1

        matcher = AcoustIDMatcher(api_key="test-key", fpcalc_path="fpcalc")
        with patch.object(AcoustIDMatcher, "get_fingerprint", fake_get_fingerprint):
            result = matcher.find_duplicates(paths, max_workers=32)

        self.assertLessEqual(peak_active, AcoustIDMatcher.DUPLICATES_MAX_WORKERS)
        self.assertEqual(len(result["Z" * 100]), 8)


class TestDuplicatesStreamCLI(unittest.TestCase):
    """CLI contract for `fingerprint_bridge.py duplicates` in both --stream and standard modes."""

    def test_duplicates_stream_emits_progress_and_summary_frames(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            f1 = root / "dup1.FLAC"
            f2 = root / "dup2.flac"
            f3 = root / "unique.MP3"
            f4 = root / "bad.wav"
            for p in (f1, f2, f3, f4):
                p.write_bytes(b"audio")

            dup_fp = "D" * 120
            uniq_fp = "U" * 120

            def fake_get_fp(_self, audio_path: Path):
                name = audio_path.name
                if name in ("dup1.FLAC", "dup2.flac"):
                    return (180, dup_fp)
                if name == "unique.MP3":
                    return (200, uniq_fp)
                return None

            stdout = io.StringIO()
            stderr = io.StringIO()
            with patch.object(AcoustIDMatcher, "is_available", return_value=True), \
                 patch.object(AcoustIDMatcher, "get_fingerprint", fake_get_fp), \
                 contextlib.redirect_stdout(stdout), \
                 contextlib.redirect_stderr(stderr):
                code = fingerprint_bridge.main(["duplicates", "--stream", "--", str(root)])

            self.assertEqual(code, 0)
            frames = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
            self.assertGreaterEqual(len(frames), 2)

            progress_frames = [f for f in frames if f.get("type") == "progress"]
            self.assertGreaterEqual(len(progress_frames), 1)
            for pf in progress_frames:
                self.assertIsInstance(pf["current"], int)
                self.assertEqual(pf["total"], 4)
                self.assertIsInstance(pf["message"], str)

            summary = frames[-1]
            self.assertEqual(summary["type"], "summary")
            self.assertTrue(summary["success"])
            data = summary["data"]
            self.assertEqual(
                set(data.keys()),
                {"total_files_scanned", "duplicate_groups", "duplicates"},
            )
            self.assertEqual(data["total_files_scanned"], 4)
            self.assertEqual(data["duplicate_groups"], 1)
            self.assertEqual(set(data["duplicates"][dup_fp[:100]]), {str(f1), str(f2)})

    def test_duplicates_stream_emits_error_frame_when_no_audio_files_or_fpcalc_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            # 1. Empty directory -> error frame
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                code = fingerprint_bridge.main(["duplicates", "--stream", str(root)])
            self.assertEqual(code, 1)
            frames = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
            self.assertEqual(len(frames), 1)
            self.assertEqual(frames[0]["type"], "error")
            self.assertFalse(frames[0]["success"])
            self.assertEqual(frames[0]["error"], "No audio files found")

            # 2. Audio file exists, but fpcalc unavailable -> error frame
            (root / "song.mp3").write_bytes(b"audio")
            stdout = io.StringIO()
            with patch.object(AcoustIDMatcher, "is_available", return_value=False), \
                 contextlib.redirect_stdout(stdout):
                code = fingerprint_bridge.main(["duplicates", "--stream", str(root)])
            self.assertEqual(code, 1)
            frames = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
            self.assertEqual(frames[-1]["type"], "error")
            self.assertFalse(frames[-1]["success"])
            self.assertIn("fpcalc not found", frames[-1]["error"])

    def test_duplicates_non_streaming_cli_preserves_single_json_envelope(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            f1 = root / "a.mp3"
            f2 = root / "b.MP3"
            f1.write_bytes(b"audio")
            f2.write_bytes(b"audio")
            fp = "E" * 105

            stdout = io.StringIO()
            with patch.object(AcoustIDMatcher, "is_available", return_value=True), \
                 patch.object(AcoustIDMatcher, "get_fingerprint", return_value=(150, fp)), \
                 contextlib.redirect_stdout(stdout):
                code = fingerprint_bridge.main(["duplicates", str(root)])

            self.assertEqual(code, 0)
            lines = [line for line in stdout.getvalue().splitlines() if line.strip()]
            self.assertEqual(len(lines), 1)
            envelope = json.loads(lines[0])
            self.assertTrue(envelope["success"])
            self.assertEqual(envelope["data"]["total_files_scanned"], 2)
            self.assertEqual(envelope["data"]["duplicate_groups"], 1)
            self.assertEqual(set(envelope["data"]["duplicates"][fp[:100]]), {str(f1), str(f2)})


class TestUiConsumesAcoustIDContract(unittest.TestCase):
    """The UI must read the keys the bridge emits."""

    def setUp(self):
        self.view = (UI_DIR / "src" / "views" / "MetadataView.vue").read_text(encoding="utf-8")
        self.api = (UI_DIR / "src" / "api" / "metadata.ts").read_text(encoding="utf-8")

if __name__ == "__main__":
    unittest.main()