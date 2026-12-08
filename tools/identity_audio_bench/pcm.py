"""Decodificación a PCM mono y utilidades de forma de onda.

El camino normal es `ffmpeg` (FLAC, M4A/AAC, MP3, Opus, ...). Los WAV se leen
con el módulo `wave` de la stdlib **siempre que se pueda**, para que los tests
sean deterministas y no dependan de un binario externo. Si el WAV usa un
formato que `wave` no entiende, se intenta `ffmpeg`; si tampoco está, se lanza
`DecodeError` con una razón estable.
"""

from __future__ import annotations

import array
import math
import shutil
import subprocess
import sys
import wave
from dataclasses import dataclass
from pathlib import Path

#: Frecuencia de análisis común. 32 kHz conserva el grueso del contenido
#: audible (hasta 16 kHz) y hace comparables ficheros con distinto sample rate.
ANALYSIS_RATE = 32_000

#: Tope de audio decodificado. Un FLAC de 24/192 estéreo de una hora son ~5 GB
#: de RAM en listas de Python; el banco es para pares de QA, no para lotes
#: masivos. Se recorta y se declara en las medidas.
MAX_DECODED_SECONDS = 300


class DecodeError(RuntimeError):
    """El audio no se pudo decodificar; el mensaje no contiene rutas."""


@dataclass(frozen=True)
class Audio:
    samples: tuple[float, ...]
    rate: int
    truncated: bool = False

    @property
    def duration(self) -> float:
        return len(self.samples) / float(self.rate)


def ffmpeg_path() -> str | None:
    return shutil.which("ffmpeg")


def _decode_wav(path: Path) -> Audio:
    with wave.open(str(path), "rb") as handle:
        channels = handle.getnchannels()
        width = handle.getsampwidth()
        rate = handle.getframerate()
        frames = handle.getnframes()
        if rate <= 0 or channels <= 0:
            raise DecodeError("wav_invalid_header")
        raw = handle.readframes(frames)
    if width == 1:
        values = [(value - 128) / 128.0 for value in raw]
    elif width == 2:
        data = array.array("h")
        data.frombytes(raw)
        if sys.byteorder == "big":
            data.byteswap()
        values = [value / 32768.0 for value in data]
    elif width == 3:
        values = []
        for index in range(0, len(raw) - 2, 3):
            value = raw[index] | (raw[index + 1] << 8) | (raw[index + 2] << 16)
            if value & 0x800000:
                value -= 0x1000000
            values.append(value / 8388608.0)
    elif width == 4:
        data = array.array("i")
        data.frombytes(raw)
        if sys.byteorder == "big":
            data.byteswap()
        values = [value / 2147483648.0 for value in data]
    else:
        raise DecodeError("wav_unsupported_width")
    if channels > 1:
        mono = []
        for index in range(0, len(values) - channels + 1, channels):
            mono.append(math.fsum(values[index:index + channels]) / channels)
        values = mono
    return _resample_and_cap(values, rate)


def _decode_with_ffmpeg(path: Path) -> Audio:
    binary = ffmpeg_path()
    if binary is None:
        raise DecodeError("ffmpeg_unavailable")
    command = [
        binary, "-v", "error", "-nostdin", "-i", str(path),
        "-map", "0:a:0", "-ac", "1", "-ar", str(ANALYSIS_RATE),
        "-f", "f32le", "-",
    ]
    completed = subprocess.run(command, capture_output=True, check=False)
    if completed.returncode != 0 or not completed.stdout:
        raise DecodeError("ffmpeg_decode_failed")
    data = array.array("f")
    data.frombytes(completed.stdout)
    if sys.byteorder == "big":
        data.byteswap()
    return _resample_and_cap(list(data), ANALYSIS_RATE)


def _resample_and_cap(samples: list[float], rate: int) -> Audio:
    truncated = len(samples) > int(MAX_DECODED_SECONDS * rate)
    if truncated:
        samples = samples[: int(MAX_DECODED_SECONDS * rate)]
    if rate != ANALYSIS_RATE and samples:
        samples = resample_linear(samples, rate, ANALYSIS_RATE)
        rate = ANALYSIS_RATE
    return Audio(tuple(samples), rate, truncated)


def resample_linear(samples: list[float], source_rate: int, target_rate: int) -> list[float]:
    """Remuestreo lineal determinista; suficiente para comparar, no para masterizar."""
    if source_rate == target_rate or not samples:
        return list(samples)
    count = max(1, int(round(len(samples) * target_rate / source_rate)))
    step = source_rate / float(target_rate)
    out = []
    last = len(samples) - 1
    for index in range(count):
        position = index * step
        left = int(position)
        if left >= last:
            out.append(samples[last])
            continue
        fraction = position - left
        out.append(samples[left] * (1.0 - fraction) + samples[left + 1] * fraction)
    return out


def decode(path: str | Path) -> Audio:
    """Decodifica a mono 32 kHz. No incluye la ruta en los errores."""
    candidate = Path(path)
    try:
        if candidate.suffix.lower() == ".wav":
            return _decode_wav(candidate)
    except (wave.Error, EOFError, DecodeError) as error:
        if ffmpeg_path() is None:
            raise DecodeError(f"wav_unreadable:{type(error).__name__}") from None
    return _decode_with_ffmpeg(candidate)
