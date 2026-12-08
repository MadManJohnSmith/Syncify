"""Decodificación: WAV en stdlib, downmix, ancho de muestra y truncado."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import pcm
from identity_audio_bench.tests import synth


class WavTests(unittest.TestCase):
    def test_stereo_downmix_and_duration(self):
        with tempfile.TemporaryDirectory() as directory:
            path = synth.write_wav(
                Path(directory) / "stereo.wav", [0.5, -0.5], channels=2
            )
            audio = pcm.decode(path)
        self.assertEqual(audio.rate, pcm.ANALYSIS_RATE)
        self.assertAlmostEqual(audio.duration, 2.0 / pcm.ANALYSIS_RATE, places=6)
        self.assertAlmostEqual(audio.samples[0], 0.5, delta=0.001)

    def test_eight_bit_wav_is_supported(self):
        with tempfile.TemporaryDirectory() as directory:
            path = synth.write_wav(Path(directory) / "eight.wav", [0.0, 0.5], width=1)
            audio = pcm.decode(path)
        self.assertEqual(len(audio.samples), 2)
        self.assertAlmostEqual(audio.samples[0], 0.0, delta=0.01)

    def test_missing_ffmpeg_and_unknown_container_reports_a_stable_code(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "not_audio.flac"
            path.write_bytes(b"nope")
            if pcm.ffmpeg_path() is not None:
                with self.assertRaises(pcm.DecodeError) as context:
                    pcm.decode(path)
                self.assertEqual(str(context.exception), "ffmpeg_decode_failed")
            else:
                with self.assertRaises(pcm.DecodeError) as context:
                    pcm.decode(path)
                self.assertEqual(str(context.exception), "ffmpeg_unavailable")

    def test_analysis_cap_duration_is_declared(self):
        original = pcm.MAX_DECODED_SECONDS
        try:
            pcm.MAX_DECODED_SECONDS = 0.001
            with tempfile.TemporaryDirectory() as directory:
                path = synth.write_wav(Path(directory) / "long.wav", synth.tone(0.2))
                audio = pcm.decode(path)
            self.assertTrue(audio.truncated)
            self.assertLessEqual(audio.duration, 0.002)
        finally:
            pcm.MAX_DECODED_SECONDS = original
