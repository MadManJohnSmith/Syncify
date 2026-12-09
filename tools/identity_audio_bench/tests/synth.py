"""Señales sintéticas deterministas para los tests: sin red y sin audio real."""

from __future__ import annotations

import math
import struct
import wave
from pathlib import Path

RATE = 32_000


def tone(
    duration: float = 2.0,
    gain_db: float = 0.0,
    noise_amplitude: float = 0.0,
    frequencies: tuple[float, ...] = (220.0, 440.0, 880.0, 3000.0),
    rate: int = RATE,
    seed: int = 12345,
) -> list[float]:
    """Suma de tonos con envolvente fija y ruido determinista opcional."""
    count = int(duration * rate)
    gain = 10.0 ** (gain_db / 20.0)
    amplitudes = (0.22, 0.15, 0.10, 0.05)
    output = []
    for index in range(count):
        time = index / rate
        value = 0.0
        for partial, frequency in enumerate(frequencies):
            value += amplitudes[partial % len(amplitudes)] * math.sin(
                2.0 * math.pi * frequency * time + partial * 0.37
            )
        seed = (1103515245 * seed + 12345) & 0x7FFFFFFF
        noise = (seed / 0x7FFFFFFF) * 2.0 - 1.0
        value += 0.004 * noise
        if noise_amplitude:
            value += noise_amplitude * noise
        output.append(max(-1.0, min(1.0, gain * value)))
    return output


def truncate(samples: list[float], duration: float, rate: int = RATE) -> list[float]:
    return samples[: int(duration * rate)]


def prepend_silence(samples: list[float], count: int) -> list[float]:
    return [0.0] * count + list(samples)


def write_wav(
    path: str | Path,
    samples: list[float],
    rate: int = RATE,
    channels: int = 1,
    width: int = 2,
) -> Path:
    target = Path(path)
    with wave.open(str(target), "wb") as handle:
        handle.setnchannels(channels)
        handle.setsampwidth(width)
        handle.setframerate(rate)
        frames = bytearray()
        for value in samples:
            clipped = max(-1.0, min(1.0, value))
            if channels == 2:
                sample = clipped
                frames.extend(_pack_sample(sample, width))
                frames.extend(_pack_sample(sample, width))
            else:
                frames.extend(_pack_sample(clipped, width))
        handle.writeframes(bytes(frames))
    return target


def _pack_sample(value: float, width: int) -> bytes:
    if width == 1:
        return bytes([int(round((value + 1.0) * 127.5))])
    if width == 2:
        return struct.pack("<h", int(round(value * 32767.0)))
    if width == 3:
        integer = int(round(value * 8388607.0))
        return bytes(
            [
                integer & 0xFF,
                (integer >> 8) & 0xFF,
                (integer >> 16) & 0xFF,
            ]
        )
    raise ValueError("unsupported_test_width")
