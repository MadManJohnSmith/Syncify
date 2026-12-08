"""Comportamiento de la herramienta sobre pares sintéticos conocidos.

Todos los casos base se generan como WAV PCM con la stdlib: no hay red, ni
audio real, ni dependencia de `ffmpeg`/`fpcalc`. Las dos pruebas de recodificado
usan `ffmpeg` y se saltan de forma controlada si no está, con la razón escrita.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import measure, protocol
from identity_audio_bench.tests import synth

FFMPEG = shutil.which("ffmpeg")


class SyntheticPairTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._directory = tempfile.TemporaryDirectory()
        cls.directory = Path(cls._directory.name)
        base = synth.tone(duration=2.0)
        cls.base = synth.write_wav(cls.directory / "base.wav", base)
        cls.copy = synth.write_wav(cls.directory / "copy.wav", base)
        cls.gain = synth.write_wav(cls.directory / "gain.wav", synth.tone(2.0, gain_db=3.0))
        cls.other_mix = synth.write_wav(
            cls.directory / "other.wav",
            synth.tone(2.0, frequencies=(90.0, 400.0, 5000.0, 9000.0)),
        )
        cls.cut = synth.write_wav(cls.directory / "cut.wav", synth.truncate(base, 1.0))
        cls.noisy = synth.write_wav(
            cls.directory / "noisy.wav", synth.tone(2.0, noise_amplitude=0.3)
        )

    @classmethod
    def tearDownClass(cls):
        cls._directory.cleanup()

    def _measure(self, left: Path, right: Path) -> tuple[dict, dict]:
        record = measure.measure_pair(left, right)
        return record, protocol.decide(record["measures"])

    def test_identical_copy_is_same_master(self):
        record, decision = self._measure(self.base, self.copy)
        self.assertEqual(decision["verdict"], "S", decision)
        self.assertLess(record["measures"]["null_test"]["residual_db"], -40.0)
        self.assertEqual(record["measures"]["duration"]["delta_s"], 0.0)
        self.assertEqual(record["measures"]["spectral"]["max_abs_delta_db"], 0.0)

    def test_gain_remaster_is_different_because_of_loudness(self):
        record, decision = self._measure(self.base, self.gain)
        self.assertEqual(decision["verdict"], "N", decision)
        self.assertIn("loudness", decision["hard_differences"])
        self.assertLess(record["measures"]["null_test"]["residual_db"], -40.0)
        self.assertAlmostEqual(record["measures"]["loudness"]["delta_lu"], 3.0, delta=0.3)

    def test_different_mix_is_different(self):
        record, decision = self._measure(self.base, self.other_mix)
        self.assertEqual(decision["verdict"], "N", decision)
        self.assertIn("null_test", decision["hard_differences"])
        self.assertGreater(record["measures"]["null_test"]["residual_db"], -8.0)

    def test_truncated_file_is_different_because_of_duration(self):
        record, decision = self._measure(self.base, self.cut)
        self.assertEqual(decision["verdict"], "N", decision)
        self.assertIn("duration", decision["hard_differences"])
        self.assertAlmostEqual(record["measures"]["duration"]["delta_s"], -1.0, delta=0.05)

    def test_added_noise_is_different(self):
        record, decision = self._measure(self.base, self.noisy)
        self.assertEqual(decision["verdict"], "N", decision)
        self.assertIn("null_test", decision["hard_differences"])
        self.assertGreater(record["measures"]["null_test"]["residual_db"], -8.0)

    def test_measurement_is_deterministic(self):
        first = measure.measure_pair(self.base, self.gain)
        second = measure.measure_pair(self.base, self.gain)
        self.assertEqual(first, second)

    def test_json_has_no_paths_or_metadata(self):
        record, _ = self._measure(self.base, self.copy)
        serialized = json.dumps(record, ensure_ascii=False)
        self.assertNotIn(str(self.directory), serialized)
        self.assertNotIn("base.wav", serialized)
        self.assertNotIn("copy.wav", serialized)
        for forbidden in ("title", "artist", "album", "year", "filepath", "path\""):
            self.assertNotIn(forbidden, serialized.lower())

    def test_short_fingerprint_is_omitted_with_a_reason(self):
        record, decision = self._measure(self.base, self.copy)
        fingerprint = record["measures"]["fingerprint"]
        self.assertFalse(fingerprint["available"])
        self.assertIsNone(fingerprint["similarity"])
        self.assertIsNotNone(fingerprint["reason"])
        self.assertEqual(decision["verdict"], "S", decision)

    def test_decode_error_does_not_leak_the_path(self):
        broken = self.directory / "broken.flac"
        broken.write_bytes(b"not a flac at all")
        record, decision = self._measure(self.base, broken)
        serialized = json.dumps(record, ensure_ascii=False)
        self.assertNotIn(str(self.directory), serialized)
        self.assertNotIn("broken.flac", serialized)
        self.assertNotEqual(decision["verdict"], "S")
        self.assertTrue(record["measures"]["source_errors"])

    @unittest.skipUnless(FFMPEG, "ffmpeg no disponible: no se puede recodificar a FLAC")
    def test_wav_recoded_to_flac_is_same_master(self):
        target = self.directory / "copy.flac"
        subprocess.run(
            ["ffmpeg", "-v", "error", "-y", "-nostdin", "-i", str(self.base),
             "-c:a", "flac", str(target)],
            check=True,
        )
        _, decision = self._measure(self.base, target)
        self.assertEqual(decision["verdict"], "S", decision)

    @unittest.skipUnless(FFMPEG, "ffmpeg no disponible: no se puede recodificar a AAC")
    def test_wav_recoded_to_aac_is_same_master(self):
        target = self.directory / "copy.m4a"
        subprocess.run(
            ["ffmpeg", "-v", "error", "-y", "-nostdin", "-i", str(self.base),
             "-c:a", "aac", "-b:a", "128k", str(target)],
            check=True,
        )
        record, decision = self._measure(self.base, target)
        self.assertEqual(decision["verdict"], "S", decision)
        self.assertLess(record["measures"]["null_test"]["residual_db"], -18.0)
