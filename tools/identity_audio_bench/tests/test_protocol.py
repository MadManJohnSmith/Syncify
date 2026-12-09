"""Regla de decisión: casos S/N/? y sincronía con los umbrales del protocolo."""

from __future__ import annotations

import json
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import protocol

REPO_ROOT = Path(__file__).resolve().parents[3]
PROTOCOL_DOC = REPO_ROOT / "docs" / "DT-M-protocolo-audio-identidad.md"


def measures(
    duration_delta: float = 0.0,
    duration_ratio: float = 0.0,
    duration_available: bool = True,
    residual: float | None = -30.0,
    null_available: bool = True,
    overlap: float = 2.0,
    loudness_delta: float | None = 0.0,
    loudness_available: bool = True,
    fingerprint_similarity: float | None = 0.98,
    fingerprint_available: bool = True,
    spectral_delta: float | None = 0.0,
) -> dict:
    return {
        "duration": {
            "available": duration_available,
            "delta_s": duration_delta,
            "delta_ratio": duration_ratio,
            "reason": None if duration_available else "truncated_at_cap",
        },
        "null_test": {
            "available": null_available,
            "residual_db": residual,
            "overlap_s": overlap,
            "reason": None if null_available else "no_overlap",
        },
        "loudness": {
            "available": loudness_available,
            "delta_lu": loudness_delta,
            "lra_delta_lu": 20.0,
            "reason": None if loudness_available else "loudness_unavailable",
        },
        "fingerprint": {
            "available": fingerprint_available,
            "similarity": fingerprint_similarity,
            "reason": None if fingerprint_available else "fpcalc_unavailable",
        },
        "spectral": {
            "available": spectral_delta is not None,
            "max_abs_delta_db": spectral_delta,
            "reason": None if spectral_delta is not None else "too_short",
        },
    }


class DecisionTests(unittest.TestCase):
    def test_all_evidence_same_is_s(self):
        decision = protocol.decide(measures())
        self.assertEqual(decision["verdict"], "S")
        self.assertEqual(decision["hard_differences"], [])

    def test_three_lu_gain_is_n(self):
        decision = protocol.decide(measures(loudness_delta=3.0, residual=-80.0))
        self.assertEqual(decision["verdict"], "N")
        self.assertIn("loudness", decision["hard_differences"])

    def test_residual_in_the_gray_zone_is_question_mark(self):
        decision = protocol.decide(measures(residual=-12.0))
        self.assertEqual(decision["verdict"], "?")
        self.assertIn("null_residual_ambiguous", decision["blockers"])

    def test_missing_null_test_is_question_mark_even_with_a_good_fingerprint(self):
        decision = protocol.decide(measures(null_available=False))
        self.assertEqual(decision["verdict"], "?")
        self.assertIn("null_test_unavailable", decision["blockers"])

    def test_missing_fingerprint_does_not_block_s(self):
        decision = protocol.decide(
            measures(fingerprint_available=False, fingerprint_similarity=None)
        )
        self.assertEqual(decision["verdict"], "S")

    def test_low_fingerprint_is_n(self):
        decision = protocol.decide(measures(fingerprint_similarity=0.5, residual=-30.0))
        self.assertEqual(decision["verdict"], "N")
        self.assertIn("fingerprint", decision["hard_differences"])

    def test_duration_above_tolerance_is_n(self):
        decision = protocol.decide(measures(duration_delta=1.0))
        self.assertEqual(decision["verdict"], "N")
        self.assertIn("duration", decision["hard_differences"])

    def test_duration_in_the_gray_zone_is_question_mark(self):
        decision = protocol.decide(measures(duration_delta=0.42))
        self.assertEqual(decision["verdict"], "?")
        self.assertIn("duration_ambiguous", decision["blockers"])

    def test_duration_padding_with_a_nonzero_ratio_is_still_same(self):
        decision = protocol.decide(measures(duration_delta=0.03, duration_ratio=0.015))
        self.assertEqual(decision["verdict"], "S")
        self.assertNotIn("duration", decision["hard_differences"])

    def test_ratio_beyond_the_padding_band_is_n(self):
        decision = protocol.decide(measures(duration_delta=0.40, duration_ratio=0.02))
        self.assertEqual(decision["verdict"], "N")
        self.assertIn("duration", decision["hard_differences"])

    def test_large_spectral_delta_is_n(self):
        decision = protocol.decide(measures(spectral_delta=9.0))
        self.assertEqual(decision["verdict"], "N")
        self.assertIn("spectral", decision["hard_differences"])

    def test_spectral_gray_zone_does_not_veto_s(self):
        decision = protocol.decide(measures(spectral_delta=4.0))
        self.assertEqual(decision["verdict"], "S")

    def test_lra_difference_alone_is_not_decisive(self):
        decision = protocol.decide(measures(loudness_delta=0.2))
        self.assertEqual(decision["verdict"], "S")

    def test_truncated_duration_is_question_mark(self):
        decision = protocol.decide(measures(duration_available=False))
        self.assertEqual(decision["verdict"], "?")
        self.assertIn("duration_unavailable", decision["blockers"])

    def test_loudness_gray_zone_is_question_mark(self):
        decision = protocol.decide(measures(loudness_delta=1.5))
        self.assertEqual(decision["verdict"], "?")
        self.assertIn("loudness_ambiguous", decision["blockers"])


class ProtocolDocumentTests(unittest.TestCase):
    def test_document_publishes_exactly_the_code_thresholds(self):
        text = PROTOCOL_DOC.read_text(encoding="utf-8")
        blocks = re.findall(r"```json\n(.*?)\n```", text, flags=re.S)
        published = None
        for block in blocks:
            candidate = json.loads(block)
            if candidate.get("protocol") == protocol.PROTOCOL_VERSION:
                published = candidate
                break
        self.assertIsNotNone(published, "el protocolo no publica el bloque JSON de umbrales")
        self.assertEqual(published["thresholds"], protocol.THRESHOLDS)
