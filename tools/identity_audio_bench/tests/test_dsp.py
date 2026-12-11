"""DSP puro: alineación, anulación, bandas y BS.1770 sin binarios externos."""

from __future__ import annotations

import math
import shutil
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import dsp, loudness, pcm
from identity_audio_bench.tests import synth


class FftTests(unittest.TestCase):
    def test_fft_matches_direct_dft(self):
        samples = [0.5, -0.25, 0.75, 0.1, -0.4, 0.2, 0.0, 0.9]
        values = [complex(value, 0.0) for value in samples]
        dsp._fft(values)
        for frequency in range(len(samples)):
            expected = sum(
                samples[index]
                * complex(
                    math.cos(-2.0 * math.pi * frequency * index / len(samples)),
                    math.sin(-2.0 * math.pi * frequency * index / len(samples)),
                )
                for index in range(len(samples))
            )
            self.assertAlmostEqual(values[frequency].real, expected.real, places=9)
            self.assertAlmostEqual(values[frequency].imag, expected.imag, places=9)


class AlignmentTests(unittest.TestCase):
    def test_known_shift_is_recovered_and_cancels(self):
        left = synth.tone(duration=1.5)
        right = synth.prepend_silence(left, 37)
        aligned = dsp.align(left, right, synth.RATE)
        self.assertIsNotNone(aligned)
        lag, ncc = aligned
        self.assertLessEqual(abs(lag - 37), 1)
        self.assertGreater(ncc, 0.99)
        measured = dsp.null_test(left, right, synth.RATE)
        self.assertTrue(measured["available"])
        self.assertLess(measured["residual_db"], -40.0)

    def test_negative_shift_is_recovered_and_cancels(self):
        base = synth.tone(duration=1.5)
        left = synth.prepend_silence(base, 37)
        right = list(base)
        aligned = dsp.align(left, right, synth.RATE)
        self.assertIsNotNone(aligned)
        lag, ncc = aligned
        self.assertLessEqual(abs(lag + 37), 1)
        self.assertGreater(ncc, 0.99)
        measured = dsp.null_test(left, right, synth.RATE)
        self.assertTrue(measured["available"])
        self.assertLess(measured["residual_db"], -40.0)

    def test_silent_pair_returns_no_alignment(self):
        left = [0.0] * int(1.25 * synth.RATE)
        right = [0.0] * int(1.25 * synth.RATE)
        self.assertIsNone(dsp.align(left, right, synth.RATE))
        measured = dsp.null_test(left, right, synth.RATE)
        self.assertFalse(measured["available"])
        self.assertEqual(measured["reason"], "no_overlap")

    def test_all_refinements_silent_returns_no_alignment(self):
        """A tiene núcleo pero B calla: no se elige un lag cuando nada puntúa."""
        left = synth.tone(duration=1.25)
        right = [0.0] * len(left)
        self.assertIsNone(dsp.align(left, right, synth.RATE))
        self.assertEqual(dsp.null_test(left, right, synth.RATE)["reason"], "no_overlap")

    def test_leading_silence_does_not_hide_a_shifted_pair_of_equal_duration(self):
        """#703: 0,75 s de silencio inicial en ambos, desplazados 37 muestras."""
        silence = int(0.75 * synth.RATE)
        for shift in (37, -37):
            with self.subTest(shift=shift):
                body = synth.tone(duration=1.5)
                left = synth.prepend_silence(body, silence + max(0, -shift))
                right = synth.prepend_silence(body, silence + max(0, shift))
                size = min(len(left), len(right))
                left, right = left[:size], right[:size]
                self.assertEqual(len(left), len(right))
                aligned = dsp.align(left, right, synth.RATE)
                self.assertIsNotNone(aligned, "el silencio inicial no puede dar no_overlap")
                lag, ncc = aligned
                self.assertLessEqual(abs(lag - shift), 1)
                self.assertGreater(ncc, 0.99)
                measured = dsp.null_test(left, right, synth.RATE)
                self.assertTrue(measured["available"])
                self.assertLess(measured["residual_db"], -40.0)

    def test_silence_only_on_one_side_still_aligns(self):
        """El caso que antes devolvía no_overlap: A calla 0,75 s más que B."""
        right = synth.tone(duration=1.25)
        left = synth.prepend_silence(right, int(0.75 * synth.RATE))
        aligned = dsp.align(left, right, synth.RATE)
        self.assertIsNotNone(aligned)
        lag, ncc = aligned
        self.assertLessEqual(abs(lag + int(0.75 * synth.RATE)), 1)
        self.assertGreater(ncc, 0.99)

    def test_window_means_are_computed_once(self):
        base = synth.tone(duration=0.2)
        right = synth.prepend_silence(base, 5)
        calls = []
        original = dsp._mean

        def counting(values):
            calls.append(len(values))
            return original(values)

        dsp._mean = counting
        try:
            dsp._waveform_lag_candidates(base, right, synth.RATE, 0)
        finally:
            dsp._mean = original
        self.assertEqual(len(calls), 2, "cada media de ventana debe calcularse una vez")

    def test_different_mix_does_not_cancel(self):
        left = synth.tone(duration=1.5)
        right = synth.tone(duration=1.5, frequencies=(90.0, 400.0, 5000.0, 9000.0))
        measured = dsp.null_test(left, right, synth.RATE)
        self.assertTrue(measured["available"])
        self.assertGreater(measured["residual_db"], -8.0)


class EnergeticCoreTests(unittest.TestCase):
    def test_loud_from_the_first_sample_starts_at_the_window_start(self):
        samples = synth.tone(duration=1.5)
        self.assertEqual(dsp._first_energetic_core(samples, synth.RATE, 0, len(samples)), 0)
        self.assertEqual(
            dsp._first_energetic_core(samples, synth.RATE, 3200, len(samples)), 3200
        )

    def test_core_starts_in_the_last_silent_half_second(self):
        samples = synth.prepend_silence(synth.tone(duration=1.5), int(0.75 * synth.RATE))
        start = dsp._first_energetic_core(samples, synth.RATE, 0, len(samples))
        # El primer paso de 0,1 s cuyo núcleo de 0,5 s ya supera el umbral.
        self.assertEqual(start, 4 * int(0.1 * synth.RATE))
        self.assertLess(start, int(0.75 * synth.RATE))

    def test_digital_silence_and_noise_below_the_floor_have_no_core(self):
        silence = [0.0] * (2 * synth.RATE)
        self.assertIsNone(dsp._first_energetic_core(silence, synth.RATE, 0, len(silence)))
        dither = [0.0004 * (1 if index % 2 else -1) for index in range(2 * synth.RATE)]
        self.assertIsNone(dsp._first_energetic_core(dither, synth.RATE, 0, len(dither)))
        self.assertIsNone(dsp._first_energetic_core(silence, synth.RATE, 0, 0))

    def test_a_quiet_intro_is_skipped_for_the_loud_part(self):
        quiet = synth.tone(duration=1.0, gain_db=-40.0)
        loud = synth.tone(duration=1.0)
        samples = quiet + loud
        start = dsp._first_energetic_core(samples, synth.RATE, 0, len(samples))
        self.assertGreaterEqual(start, int(0.5 * synth.RATE))
        self.assertLessEqual(start, synth.RATE)

    def test_a_window_shorter_than_a_core_still_finds_energy(self):
        samples = synth.tone(duration=0.3)
        self.assertEqual(dsp._first_energetic_core(samples, synth.RATE, 0, len(samples)), 0)


class SpectralTests(unittest.TestCase):
    def test_gain_does_not_change_band_balance(self):
        left = synth.tone(duration=1.5)
        right = synth.tone(duration=1.5, gain_db=3.0)
        first = dsp.spectral_balance(left, synth.RATE)
        second = dsp.spectral_balance(right, synth.RATE)
        self.assertTrue(first["available"])
        for band in first["share_db"]:
            self.assertLess(abs(second["share_db"][band] - first["share_db"][band]), 0.2)

    def test_different_mix_changes_balance(self):
        left = synth.tone(duration=1.5)
        right = synth.tone(duration=1.5, frequencies=(90.0, 400.0, 5000.0, 9000.0))
        first = dsp.spectral_balance(left, synth.RATE)
        second = dsp.spectral_balance(right, synth.RATE)
        difference = max(
            abs(second["share_db"][band] - first["share_db"][band])
            for band in first["share_db"]
        )
        self.assertGreater(difference, 2.0)


class PureLoudnessTests(unittest.TestCase):
    def test_pure_loudness_tracks_a_three_lu_gain(self):
        left = dsp.pure_loudness(synth.tone(duration=2.0), synth.RATE)
        right = dsp.pure_loudness(synth.tone(duration=2.0, gain_db=3.0), synth.RATE)
        self.assertTrue(left["available"])
        self.assertTrue(right["available"])
        self.assertAlmostEqual(right["integrated_lufs"] - left["integrated_lufs"], 3.0, delta=0.15)
        self.assertEqual(left["method"], "bs1770_python")

    @unittest.skipUnless(shutil.which("ffmpeg"), "ffmpeg no disponible: ebur128 no se puede medir")
    def test_ffmpeg_loudness_tracks_the_same_gain(self):
        import tempfile
        from pathlib import Path

        with tempfile.TemporaryDirectory() as directory:
            left_path = synth.write_wav(Path(directory) / "a.wav", synth.tone(2.0))
            right_path = synth.write_wav(Path(directory) / "b.wav", synth.tone(2.0, gain_db=3.0))
            left = loudness.measure(str(left_path), pcm.decode(left_path))
            right = loudness.measure(str(right_path), pcm.decode(right_path))
        self.assertEqual(left["method"], "ffmpeg_ebur128")
        self.assertAlmostEqual(right["integrated_lufs"] - left["integrated_lufs"], 3.0, delta=0.2)
