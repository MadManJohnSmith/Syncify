"""Tests sin app ni red del harness e2e (scripts/e2e/).

El cliente se prueba contra un puente falso que habla el mismo protocolo; los
fixtures, contra las migraciones del árbol; el runner, en su selección de
escenarios y su lectura de logs.
"""

import hashlib
from contextlib import closing
import json
import struct
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import shutil  # noqa: E402
import subprocess  # noqa: E402

import math  # noqa: E402
import wave  # noqa: E402

from e2e import a11y, audio, explore, fixtures, runner, visual_diff  # noqa: E402

class FixturesTest(unittest.TestCase):
    def test_build_db_records_sqlx_checksums_of_the_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "seed.db"
            applied = fixtures.build_db(db)
            # closing(): `with connect()` solo hace commit; en Windows la BD
            # abierta impide borrar el directorio temporal.
            with closing(sqlite3.connect(db)) as conn:
                rows = conn.execute("SELECT version, checksum FROM _sqlx_migrations ORDER BY version").fetchall()
        self.assertEqual([v for v, _ in rows], [m.version for m in applied])
        first = sorted((fixtures.REPO / fixtures.MIGRATIONS).glob("*.sql"))[0]
        self.assertEqual(rows[0][1], hashlib.sha384(first.read_bytes()).digest())
        self.assertEqual(rows[-1][0], fixtures.latest_version())

class RunnerTest(unittest.TestCase):
    def test_log_errors_strips_ansi_and_honours_allowed(self):
        with tempfile.TemporaryDirectory() as tmp:
            artifacts = Path(tmp)
            (artifacts / "logs").mkdir()
            (artifacts / "terminal.log").write_text(
                "2026-12-01T00:00:00Z \x1b[31mERROR\x1b[0m db: boom\n2026-12-01T00:00:01Z  INFO fine\n"
                "2026-12-01T00:00:02Z ERROR expected: offline\n"
                "2026-12-01T00:00:03Z  WARN pip auto-install failed: ERROR: No matching distribution\n"
                "thread 'main' panicked at src/x.rs:1\n",
                encoding="utf-8",
            )

            class FakeSession:
                terminal_log = artifacts / "terminal.log"
                log_dir = artifacts / "logs"

            errors = runner.log_errors(FakeSession(), [r"expected: offline"])
        self.assertEqual(len(errors), 2)
        self.assertIn("ERROR db: boom", errors[0])
        self.assertIn("panicked at", errors[1])


class AudioAnalysisTest(unittest.TestCase):
    def _wav(self, path, parts, rate=48_000):
        frames = bytearray()
        for freq, seconds in parts:
            for i in range(int(rate * seconds)):
                v = int(12000 * math.sin(2 * math.pi * freq * i / rate)) if freq else 0
                frames += struct.pack("<hh", v, v)
        with wave.open(str(path), "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(2)
            w.setframerate(rate)
            w.writeframes(bytes(frames))

    def test_timeline_of_tones_and_silence(self):
        with tempfile.TemporaryDirectory() as tmp:
            wav = Path(tmp) / "t.wav"
            self._wav(wav, [(0, 0.2), (440, 0.5), (0, 0.3), (660, 0.4)])
            segments = audio.merge_short(audio.analyze(wav, {"A": 440.0, "B": 660.0}))
        self.assertEqual([s.label for s in segments], ["silence", "A", "silence", "B"])
        self.assertAlmostEqual(segments[1].start, 0.2, delta=0.03)
        self.assertAlmostEqual(segments[1].duration, 0.5, delta=0.04)
        self.assertAlmostEqual(segments[2].duration, 0.3, delta=0.04)
        self.assertEqual(audio.first(segments, "B").label, "B")


class ExploreTest(unittest.TestCase):
    SNAP = {"route": "/library", "title": "Library", "dialog": False,
            "candidates": [{"id": f"c{i}", "role": "button", "label": f"B{i}"} for i in range(1, 8)]}

    def test_jev_request_offers_only_observed_controls_plus_escape_and_blocked(self):
        state, questions = explore.JevChooser("Open an album.").request(self.SNAP, [])
        allowed = state["allowed_actions"]
        self.assertEqual(set(allowed), {f"c{i}" for i in range(1, 8)} | {"escape", "blocked"})
        self.assertEqual(set(questions["action"]["criteria"]), set(allowed))


class A11yTest(unittest.TestCase):
    def _found(self, **nodes):
        return {rule: {"nodes": n, "impact": "serious", "help": "h", "sample": ["x"]} for rule, n in nodes.items()}

    def test_new_rule_or_more_nodes_is_worse_fewer_is_better(self):
        baseline = {"/v": {"color-contrast": 5, "select-name": 2}}
        worse, better = a11y.check("/v", self._found(**{"color-contrast": 6, "label": 1}), baseline)
        self.assertEqual(len(worse), 2)
        self.assertEqual(sorted(better), ["/v: select-name 2 → 0"])

@unittest.skipUnless(shutil.which("magick") or shutil.which("compare"), "sin ImageMagick")
class VisualDiffTest(unittest.TestCase):
    def _png(self, path, draw=None):
        path.parent.mkdir(parents=True, exist_ok=True)
        cmd = ["magick"] if shutil.which("magick") else ["convert"]
        cmd += ["-size", "100x100", "xc:black"]
        if draw:
            cmd += ["-fill", "white", "-draw", draw]
        subprocess.run([*cmd, str(path)], check=True)

    def test_identical_runs_are_same_and_a_changed_region_is_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            base, cur = Path(tmp) / "base", Path(tmp) / "cur"
            self._png(base / "s" / "01-a.png")
            self._png(cur / "s" / "01-a.png")
            self._png(base / "s" / "02-b.png")
            self._png(cur / "s" / "02-b.png", draw="rectangle 0,0 49,49")
            self._png(cur / "s" / "03-new.png")
            results = {r.name: r for r in visual_diff.diff_runs(base, cur, Path(tmp) / "out", threshold=0.5)}
        self.assertEqual(results["s/01-a.png"].status, "same")
        self.assertEqual(results["s/02-b.png"].status, "changed")
        self.assertAlmostEqual(results["s/02-b.png"].percent, 25.0, delta=0.5)
        self.assertEqual(results["s/03-new.png"].status, "new")
        self.assertEqual([r.name for r in visual_diff.failing(list(results.values()))], ["s/02-b.png"])


if __name__ == "__main__":
    unittest.main()
