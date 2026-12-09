"""Decodificación: WAV en stdlib, downmix, ancho de muestra y truncado."""

from __future__ import annotations

import math
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import dsp, pcm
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

    def test_analysis_cap_bounds_the_frames_read_from_a_wav(self):
        original_cap = pcm.MAX_DECODED_SECONDS
        real_open = pcm.wave.open
        requested = []

        class Spy:
            def __init__(self, handle):
                self._handle = handle

            def __getattr__(self, name):
                return getattr(self._handle, name)

            def readframes(self, count):
                requested.append(count)
                return self._handle.readframes(count)

            def __enter__(self):
                return self

            def __exit__(self, *exc_info):
                self._handle.close()

        pcm.MAX_DECODED_SECONDS = 0.001
        pcm.wave.open = lambda *args, **kwargs: Spy(real_open(*args, **kwargs))
        try:
            with tempfile.TemporaryDirectory() as directory:
                samples = synth.tone(0.2, rate=192_000)
                path = synth.write_wav(
                    Path(directory) / "long.wav", samples, rate=192_000
                )
                audio = pcm.decode(path)
        finally:
            pcm.wave.open = real_open
            pcm.MAX_DECODED_SECONDS = original_cap
        self.assertTrue(audio.truncated)
        self.assertEqual(requested, [192])

    def test_truncated_pcm_payload_is_a_decode_error(self):
        with tempfile.TemporaryDirectory() as directory:
            path = synth.write_wav(Path(directory) / "broken.wav", [0.0, 0.25, -0.25])
            original = path.read_bytes()
            for removed in (1, 2):
                with self.subTest(removed=removed):
                    path.write_bytes(original[:-removed])
                    with self.assertRaises(pcm.DecodeError):
                        pcm._decode_wav(path)

    def test_resampling_suppresses_linear_interpolation_images(self):
        def sine(frequency: float, rate: int, duration: float) -> list[float]:
            return [
                0.5 * math.sin(2.0 * math.pi * frequency * index / rate)
                for index in range(int(duration * rate))
            ]

        with tempfile.TemporaryDirectory() as directory:
            path = synth.write_wav(
                Path(directory) / "at48k.wav", sine(12_000.0, 48_000, 1.0), rate=48_000
            )
            audio = pcm.decode(path)
        balance = dsp.spectral_balance(audio.samples, audio.rate)
        self.assertTrue(balance["available"])
        self.assertLess(
            balance["share_db"]["high_mid"],
            -80.0,
            "el remuestreo no debe dejar la imagen de 4 kHz de una interpolación lineal",
        )


class FfmpegDecodeTests(unittest.TestCase):
    def test_ffmpeg_cap_bounds_the_bytes_read(self):
        class FakeStream:
            def __init__(self, payload):
                self._payload = payload
                self.reads = []

            def read(self, size):
                self.reads.append(size)
                chunk, self._payload = self._payload[:size], self._payload[size:]
                return chunk

        class FakeProcess:
            def __init__(self, payload):
                self.stdout = FakeStream(payload)
                self.killed = False
                self.returncode = 0

            def kill(self):
                self.killed = True

            def wait(self):
                return self.returncode

            def __enter__(self):
                return self

            def __exit__(self, *exc_info):
                return False

        original_cap = pcm.MAX_DECODED_SECONDS
        original_popen = pcm.subprocess.Popen
        original_ffmpeg = pcm.ffmpeg_path
        cap_bytes = int(0.001 * pcm.ANALYSIS_RATE) * 4
        process = FakeProcess(b"\0" * (cap_bytes + 8))
        pcm.MAX_DECODED_SECONDS = 0.001
        pcm.ffmpeg_path = lambda: "/usr/bin/ffmpeg"
        pcm.subprocess.Popen = lambda *args, **kwargs: process
        try:
            audio = pcm._decode_with_ffmpeg(Path("ignored.flac"))
        finally:
            pcm.MAX_DECODED_SECONDS = original_cap
            pcm.subprocess.Popen = original_popen
            pcm.ffmpeg_path = original_ffmpeg
        self.assertTrue(audio.truncated)
        self.assertTrue(process.killed)
        self.assertEqual(process.stdout.reads, [cap_bytes + 4])
