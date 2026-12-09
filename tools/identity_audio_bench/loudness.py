"""Sonoridad EBU R128 vía `ffmpeg -af ebur128`, con degradación explícita."""

from __future__ import annotations

import re
import shutil
import subprocess

from . import dsp
from .pcm import Audio

_INTEGRATED = re.compile(r"I:\s+(-?\d+(?:\.\d+)?)\s+LUFS")
_LRA = re.compile(r"LRA:\s+(-?\d+(?:\.\d+)?)\s+LU")
_PEAK = re.compile(r"Peak:\s+(-?\d+(?:\.\d+)?)\s+dBFS")


def ffmpeg_available() -> bool:
    return shutil.which("ffmpeg") is not None


def measure(path: str, audio: Audio) -> dict:
    """Mide el fichero con ebur128; si falta ffmpeg, usa la aproximación stdlib.

    El campo `method` viaja en el JSON y el protocolo prohíbe comparar cifras
    de métodos distintos: una diferencia de loudness entre `ffmpeg-ebur128` y
    `bs1770_python` no es una diferencia entre másters.
    """
    if not ffmpeg_available():
        fallback = dsp.pure_loudness(audio.samples, audio.rate)
        fallback["fallback_reason"] = "ffmpeg_unavailable"
        return fallback
    command = [
        "ffmpeg", "-nostats", "-v", "info", "-nostdin", "-i", path,
        "-map", "0:a:0", "-af", "ebur128=peak=true", "-f", "null", "-",
    ]
    completed = subprocess.run(command, capture_output=True, text=True, check=False)
    text = completed.stderr
    if completed.returncode != 0 or "Summary:" not in text:
        fallback = dsp.pure_loudness(audio.samples, audio.rate)
        fallback["fallback_reason"] = "ffmpeg_ebur128_failed"
        return fallback
    summary = text[text.rfind("Summary:"):]
    integrated = _first_float(_INTEGRATED, summary)
    lra = _first_float(_LRA, summary)
    peak = _first_float(_PEAK, summary)
    if integrated is None:
        fallback = dsp.pure_loudness(audio.samples, audio.rate)
        fallback["fallback_reason"] = "ffmpeg_ebur128_unparsed"
        return fallback
    return {
        "available": True,
        "integrated_lufs": integrated,
        "lra_lu": lra,
        "true_peak_dbtp": peak,
        "true_peak_method": "ffmpeg_ebur128_true_peak",
        "method": "ffmpeg_ebur128",
    }


def _first_float(pattern: re.Pattern[str], text: str) -> float | None:
    match = pattern.search(text)
    return float(match.group(1)) if match else None


def difference(left: dict, right: dict) -> dict:
    """Diferencias B−A. Solo se publican si ambos lados usan el mismo método."""
    result: dict = {"available": False, "reason": None}
    if not left.get("available") or not right.get("available"):
        result["reason"] = "loudness_unavailable"
        return result
    if left.get("method") != right.get("method"):
        result["reason"] = "method_mismatch"
        return result
    integrated = _difference(left.get("integrated_lufs"), right.get("integrated_lufs"))
    lra = _difference(left.get("lra_lu"), right.get("lra_lu"))
    peak = _difference(left.get("true_peak_dbtp"), right.get("true_peak_dbtp"))
    result.update(
        {
            "available": integrated is not None,
            "delta_lu": integrated,
            "lra_delta_lu": lra,
            "true_peak_delta_db": peak,
            "method": left.get("method"),
        }
    )
    if integrated is None:
        result["reason"] = "integrated_unavailable"
    return result


def _difference(left: float | None, right: float | None) -> float | None:
    if left is None or right is None:
        return None
    return round(right - left, 3)
