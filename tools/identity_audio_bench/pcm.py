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

#: Lóbulos del FIR windowed-sinc por lado. Con 8, un tono de 12 kHz que baja de
#: 48 a 32 kHz deja su imagen de 4 kHz por debajo de −90 dB en el reparto.
RESAMPLE_ZERO_CROSSINGS = 8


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
        if rate <= 0 or channels <= 0 or width <= 0:
            raise DecodeError("wav_invalid_header")
        max_frames = int(MAX_DECODED_SECONDS * rate)
        truncated = frames > max_frames
        raw = handle.readframes(min(frames, max_frames))
    frame_bytes = width * channels
    expected_bytes = min(frames, max_frames) * frame_bytes
    if len(raw) != expected_bytes:
        raise DecodeError("wav_truncated_pcm")
    if width == 1:
        values = [(value - 128) / 128.0 for value in raw]
    elif width == 2:
        data = array.array("h")
        try:
            data.frombytes(raw)
        except ValueError:
            raise DecodeError("wav_malformed_pcm") from None
        if sys.byteorder == "big":
            data.byteswap()
        values = [value / 32768.0 for value in data]
    elif width == 3:
        values = []
        for index in range(0, len(raw), 3):
            value = raw[index] | (raw[index + 1] << 8) | (raw[index + 2] << 16)
            if value & 0x800000:
                value -= 0x1000000
            values.append(value / 8388608.0)
    elif width == 4:
        data = array.array("i")
        try:
            data.frombytes(raw)
        except ValueError:
            raise DecodeError("wav_malformed_pcm") from None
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
    return _resample_and_cap(values, rate, truncated)


def _decode_with_ffmpeg(path: Path) -> Audio:
    binary = ffmpeg_path()
    if binary is None:
        raise DecodeError("ffmpeg_unavailable")
    command = [
        binary, "-v", "error", "-nostdin", "-i", str(path),
        "-map", "0:a:0", "-ac", "1", "-ar", str(ANALYSIS_RATE),
        "-f", "f32le", "-",
    ]
    max_bytes = int(MAX_DECODED_SECONDS * ANALYSIS_RATE) * 4
    with subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    ) as process:
        assert process.stdout is not None
        chunks = []
        remaining = max_bytes + 4
        while remaining > 0:
            chunk = process.stdout.read(remaining)
            if not chunk:
                break
            chunks.append(chunk)
            remaining -= len(chunk)
        payload = b"".join(chunks)
        truncated = len(payload) > max_bytes
        if truncated:
            process.kill()
        returncode = process.wait()
    if not payload or (returncode != 0 and not truncated):
        raise DecodeError("ffmpeg_decode_failed")
    if truncated:
        payload = payload[:max_bytes]
    payload = payload[: len(payload) - (len(payload) % 4)]
    data = array.array("f")
    try:
        data.frombytes(payload)
    except ValueError:
        raise DecodeError("ffmpeg_decode_failed") from None
    if sys.byteorder == "big":
        data.byteswap()
    return _resample_and_cap(list(data), ANALYSIS_RATE, truncated)


def _resample_and_cap(samples: list[float], rate: int, truncated: bool = False) -> Audio:
    source_cap = int(MAX_DECODED_SECONDS * rate)
    if len(samples) > source_cap:
        samples = samples[:source_cap]
        truncated = True
    if rate != ANALYSIS_RATE and samples:
        samples = resample(samples, rate, ANALYSIS_RATE)
        rate = ANALYSIS_RATE
    target_cap = int(MAX_DECODED_SECONDS * ANALYSIS_RATE)
    if len(samples) > target_cap:
        samples = samples[:target_cap]
        truncated = True
    return Audio(tuple(samples), rate, truncated)


def resample(samples: list[float], source_rate: int, target_rate: int) -> list[float]:
    """Remuestreo por FIR windowed-sinc, con anti-aliasing al bajar la tasa.

    La interpolación lineal dejaba una imagen de 4 kHz al convertir un tono de
    12 kHz de 48 a 32 kHz; el balance espectral la contaba como contenido. El
    FIR usa una ventana de Hann y normaliza la suma de pesos para conservar el
    nivel continuo, sin depender de binarios externos.
    """
    if source_rate == target_rate or not samples:
        return list(samples)
    ratio = target_rate / float(source_rate)
    cutoff = min(1.0, ratio)
    half = max(1, int(math.ceil(RESAMPLE_ZERO_CROSSINGS / cutoff)))
    count = max(1, int(round(len(samples) * ratio)))
    step = source_rate / float(target_rate)
    last = len(samples) - 1
    out = []
    for index in range(count):
        position = index * step
        base = int(math.floor(position))
        total = 0.0
        weight_sum = 0.0
        for tap in range(base - half + 1, base + half + 1):
            distance = position - tap
            window = 0.5 + 0.5 * math.cos(math.pi * distance / half)
            if distance == 0.0:
                sinc = 1.0
            else:
                angle = math.pi * cutoff * distance
                sinc = math.sin(angle) / angle
            weight = cutoff * sinc * window
            sample = samples[tap] if 0 <= tap <= last else 0.0
            total += weight * sample
            weight_sum += weight
        out.append(total / weight_sum if weight_sum else 0.0)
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
