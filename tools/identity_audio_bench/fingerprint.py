"""Huella Chromaprint con `fpcalc`, si existe; comparación por bits con desplazamiento.

`fpcalc -raw` devuelve enteros de 32 bits (cada uno cubre ~0.124 s). La
similitud es `1 − tasa_de_bits_distintos` en el mejor desplazamiento de una
ventana corta, que absorbe el padding de los contenedores. Sin `fpcalc` la
medida se omite con una razón explícita; no se simula.
"""

from __future__ import annotations

import re
import shutil
import subprocess

_FINGERPRINT = re.compile(r"FINGERPRINT=(.*)")
_DURATION = re.compile(r"DURATION=(\d+(?:\.\d+)?)")


def available() -> bool:
    return shutil.which("fpcalc") is not None


def fingerprint(path: str, seconds: int = 120) -> dict:
    if not available():
        return {"available": False, "reason": "fpcalc_unavailable", "items": None}
    command = ["fpcalc", "-raw", "-length", str(seconds), path]
    try:
        completed = subprocess.run(
            command, capture_output=True, text=True, check=False, timeout=120
        )
    except (subprocess.TimeoutExpired, OSError):
        return {"available": False, "reason": "fpcalc_failed", "items": None}
    if completed.returncode != 0:
        return {"available": False, "reason": "fpcalc_failed", "items": None}
    match = _FINGERPRINT.search(completed.stdout)
    if match is None or not match.group(1).strip():
        return {"available": False, "reason": "fpcalc_empty", "items": None}
    try:
        items = [int(part) & 0xFFFFFFFF for part in match.group(1).split(",")]
    except ValueError:
        return {"available": False, "reason": "fpcalc_unparsed", "items": None}
    duration = _DURATION.search(completed.stdout)
    return {
        "available": True,
        "reason": None,
        "items": items,
        "duration_s": float(duration.group(1)) if duration else None,
    }


def similarity(left: list[int], right: list[int], max_shift: int = 24) -> float | None:
    """Mejor `1 − Hamming/(32·n)` probando desplazamientos de ±`max_shift` ítems.

    Devuelve `None` si ninguna ventana tiene los 40 ítems mínimos (~5 s): una
    huella de 3 ítems no distingue másters y no debe convertirse en un 0.0 que
    la regla leería como «distinto».
    """
    if not left or not right:
        return None
    best = 0.0
    compared = False
    for shift in range(-max_shift, max_shift + 1):
        if shift >= 0:
            first, second = left[shift:], right
        else:
            first, second = left, right[-shift:]
        length = min(len(first), len(second))
        if length < 40:
            continue
        compared = True
        differing = 0
        for index in range(length):
            differing += bin((first[index] ^ second[index]) & 0xFFFFFFFF).count("1")
        score = 1.0 - differing / float(32 * length)
        if score > best:
            best = score
    return round(best, 5) if compared else None
