"""CLI: JSONL por par, decisión y ficheros ciegos, sin rutas en la salida."""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import cli
from identity_audio_bench.tests import synth


class CliTests(unittest.TestCase):
    def test_measure_writes_jsonl_and_blind_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = synth.write_wav(root / "a.wav", synth.tone(1.5))
            copy = synth.write_wav(root / "b.wav", synth.tone(1.5))
            output = root / "measure.jsonl"
            blind_dir = root / "blind"
            code = cli.main(
                [
                    "measure", str(base), str(copy),
                    "--out", str(output), "--decide", "--blind-dir", str(blind_dir),
                ]
            )
            self.assertEqual(code, 0)
            record = json.loads(output.read_text(encoding="utf-8").strip())
            self.assertEqual(record["decision"]["verdict"], "S")
            self.assertEqual(len(list(blind_dir.glob("*.json"))), 1)
            serialized = output.read_text(encoding="utf-8")
            self.assertNotIn(str(root), serialized)
            self.assertNotIn("a.wav", serialized)

    def test_pairs_reads_a_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = synth.write_wav(root / "a.wav", synth.tone(1.2))
            other = synth.write_wav(
                root / "b.wav", synth.tone(1.2, frequencies=(90.0, 400.0, 5000.0, 9000.0))
            )
            manifest = root / "pairs.json"
            manifest.write_text(
                json.dumps([{"a": str(base), "b": str(other)}]), encoding="utf-8"
            )
            output = root / "out.jsonl"
            code = cli.main(
                ["pairs", "--manifest", str(manifest), "--out", str(output), "--decide"]
            )
            self.assertEqual(code, 0)
            record = json.loads(output.read_text(encoding="utf-8").strip())
            self.assertEqual(record["decision"]["verdict"], "N")

    def test_measure_stdout_is_a_single_jsonl_record(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = synth.write_wav(root / "a.wav", synth.tone(0.3))
            copy = synth.write_wav(root / "b.wav", synth.tone(0.3))
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                code = cli.main(["measure", str(base), str(copy)])
        self.assertEqual(code, 0)
        lines = output.getvalue().splitlines()
        self.assertEqual(len(lines), 1, "stdout debe ser JSONL: un objeto por línea")
        self.assertIn("pair_id", json.loads(lines[0]))

    def test_freeze_check_passes(self):
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(["freeze", "--check"]), 0)
