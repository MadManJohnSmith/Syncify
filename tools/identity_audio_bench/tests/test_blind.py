"""Anonimizador: allowlist estricta, ids opacos y un fichero por par."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import blind, measure


def sample_record(pair_id: str = "0123456789abcdef", title: str = "Titulo secreto") -> dict:
    return {
        "schema": "identity-audio-bench/v1",
        "pair_id": pair_id,
        "measures": {
            "duration": {"available": True, "delta_s": 0.0},
            "fingerprint": {"available": False, "reason": "fpcalc_unavailable"},
            "loudness": {"available": True, "delta_lu": 0.0},
            "spectral": {"available": True, "max_abs_delta_db": 0.0},
            "null_test": {"available": True, "residual_db": -80.0},
            "source_errors": [],
            "analysis": {"tool": "identity_audio_bench"},
            "title": title,
            "artist": "Artista secreto",
            "album": "Album secreto",
            "year": 1999,
            "source_path": "/home/alan/Musica/fichero.flac",
        },
        "title": title,
        "verdict": "S",
    }


class BlindTests(unittest.TestCase):
    def test_only_allowlisted_measures_survive(self):
        blind_record = blind.anonymize(sample_record())
        self.assertEqual(set(blind_record), {"schema", "blind_id", "measures"})
        allowed = set(measure.BLIND_MEASURE_KEYS)
        self.assertTrue(set(blind_record["measures"]) <= allowed)

    def test_no_human_labels_or_paths_are_serialized(self):
        serialized = json.dumps(blind.anonymize(sample_record()), ensure_ascii=False).lower()
        for forbidden in (
            "titulo secreto",
            "artista secreto",
            "album secreto",
            "1999",
            "/home/alan",
            "fichero.flac",
            "title",
            "artist",
            "album",
            "source_path",
            "verdict",
        ):
            self.assertNotIn(forbidden, serialized)

    def test_blind_id_is_opaque_stable_and_salt_dependent(self):
        first = blind.blind_id("0123456789abcdef")
        self.assertEqual(first, blind.blind_id("0123456789abcdef"))
        self.assertEqual(len(first), 12)
        int(first, 16)
        self.assertNotEqual(first, blind.blind_id("0123456789abcdef", "otro-salt"))
        self.assertNotEqual(first, "0123456789abcdef")

    def test_writes_one_file_per_pair(self):
        records = [sample_record("a" * 16), sample_record("b" * 16)]
        with tempfile.TemporaryDirectory() as directory:
            written = blind.write_blind_files(records, directory)
            self.assertEqual(len(written), 2)
            self.assertEqual(len(list(Path(directory).glob("*.json"))), 2)
            for path in written:
                payload = json.loads(path.read_text(encoding="utf-8"))
                self.assertNotIn("pair_id", payload)
                self.assertNotIn("verdict", payload)
                self.assertIn("blind_id", payload)
