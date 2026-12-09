"""Ensamblado de las medidas de un par (A, B), sin metadatos de identidad.

El JSON resultante **no contiene rutas, títulos, artistas, álbumes, años ni
nombres de cuenta**. Solo el `pair_id` opaco (derivado del contenido) y las
medidas. Si un lado no se puede decodificar, la medida se marca no disponible
con un código estable; el mensaje con la ruta se queda en stderr.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

from . import SCHEMA, TOOL_VERSION, dsp, fingerprint, loudness, pcm

#: Campos de medidas que un adjudicador ciego puede ver. La lista es una
#: allowlist: `anonymize` descarta cualquier clave que no esté aquí.
BLIND_MEASURE_KEYS = (
    "duration",
    "fingerprint",
    "loudness",
    "spectral",
    "null_test",
    "source_errors",
    "analysis",
)


def file_digest(path: str | Path, chunk_size: int = 1 << 20) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(chunk_size)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def pair_id(path_a: str | Path, path_b: str | Path) -> str:
    """Id opaco y estable: hash de los dos hashes de contenido, ordenados.

    No deriva del nombre ni de la ruta, así que no filtra títulos; dos parejas
    con el mismo contenido comparten id, que es justo lo que interesa.
    """
    digests = sorted((file_digest(path_a), file_digest(path_b)))
    material = b"identity-audio-bench/v1\0" + digests[0].encode() + b"\0" + digests[1].encode()
    return hashlib.sha256(material).hexdigest()[:16]


def measure_pair(path_a: str | Path, path_b: str | Path) -> dict:
    """Mide un par. Lanza `OSError` solo si un fichero no se puede leer."""
    identifier = pair_id(path_a, path_b)
    audio_a = _decode_safe(path_a)
    audio_b = _decode_safe(path_b)
    measures: dict = {
        "duration": _duration(audio_a, audio_b),
        "fingerprint": _fingerprint(path_a, path_b),
        "loudness": _loudness(path_a, path_b, audio_a, audio_b),
        "spectral": _spectral(audio_a, audio_b),
        "null_test": _null(audio_a, audio_b),
        "source_errors": _source_errors(audio_a, audio_b),
        "analysis": {
            "tool": "identity_audio_bench",
            "tool_version": TOOL_VERSION,
            "schema": SCHEMA,
            "analysis_rate_hz": pcm.ANALYSIS_RATE,
            "null_window_max_s": dsp.MAX_NULL_SECONDS,
            "spectral_window_max_s": dsp.MAX_SPECTRAL_SECONDS,
        },
    }
    return {"schema": SCHEMA, "pair_id": identifier, "measures": measures}


def _decode_safe(path: str | Path) -> pcm.Audio | pcm.DecodeError:
    try:
        return pcm.decode(path)
    except pcm.DecodeError as error:
        return error


def _duration(left: pcm.Audio | pcm.DecodeError, right: pcm.Audio | pcm.DecodeError) -> dict:
    if isinstance(left, pcm.DecodeError) or isinstance(right, pcm.DecodeError):
        return {"available": False, "reason": "decode_failed"}
    delta = right.duration - left.duration
    shorter = min(left.duration, right.duration)
    return {
        "available": not (left.truncated or right.truncated),
        "reason": "truncated_at_cap" if (left.truncated or right.truncated) else None,
        "a_s": round(left.duration, 4),
        "b_s": round(right.duration, 4),
        "delta_s": round(delta, 4),
        "delta_ratio": round(abs(delta) / shorter, 5) if shorter > 0 else None,
        "truncated": left.truncated or right.truncated,
    }


def _fingerprint(path_a: str | Path, path_b: str | Path) -> dict:
    left = fingerprint.fingerprint(str(path_a))
    right = fingerprint.fingerprint(str(path_b))
    similarity = None
    if left.get("available") and right.get("available"):
        similarity = fingerprint.similarity(left["items"], right["items"])
    return {
        "available": similarity is not None,
        "reason": None if similarity is not None else _fingerprint_reason(left, right),
        "similarity": similarity,
        "a_items": len(left["items"]) if left.get("items") else 0,
        "b_items": len(right["items"]) if right.get("items") else 0,
        "method": "chromaprint_fpcalc_raw_hamming",
    }


def _fingerprint_reason(left: dict, right: dict) -> str:
    if not left.get("available"):
        return left.get("reason") or "a_unavailable"
    if not right.get("available"):
        return right.get("reason") or "b_unavailable"
    return "too_short"


def _loudness(
    path_a: str | Path,
    path_b: str | Path,
    left: pcm.Audio | pcm.DecodeError,
    right: pcm.Audio | pcm.DecodeError,
) -> dict:
    if isinstance(left, pcm.DecodeError) or isinstance(right, pcm.DecodeError):
        return {"available": False, "reason": "decode_failed", "delta_lu": None}
    measured_a = loudness.measure(str(path_a), left)
    measured_b = loudness.measure(str(path_b), right)
    delta = loudness.difference(measured_a, measured_b)
    return {
        "available": delta.get("available", False),
        "reason": delta.get("reason"),
        "a": measured_a,
        "b": measured_b,
        "delta_lu": delta.get("delta_lu"),
        "lra_delta_lu": delta.get("lra_delta_lu"),
        "true_peak_delta_db": delta.get("true_peak_delta_db"),
        "method": delta.get("method"),
    }


def _spectral(left: pcm.Audio | pcm.DecodeError, right: pcm.Audio | pcm.DecodeError) -> dict:
    if isinstance(left, pcm.DecodeError) or isinstance(right, pcm.DecodeError):
        return {"available": False, "reason": "decode_failed"}
    measured_a = dsp.spectral_balance(left.samples, left.rate)
    measured_b = dsp.spectral_balance(right.samples, right.rate)
    if not measured_a.get("available") or not measured_b.get("available"):
        return {
            "available": False,
            "reason": measured_a.get("reason") or measured_b.get("reason"),
            "a": measured_a,
            "b": measured_b,
        }
    shared = sorted(set(measured_a["share_db"]) & set(measured_b["share_db"]))
    delta = {
        name: round(measured_b["share_db"][name] - measured_a["share_db"][name], 3)
        for name in shared
    }
    return {
        "available": bool(delta),
        "reason": None if delta else "no_shared_bands",
        "bands_hz": {name: measured_a["bands_hz"][name] for name in shared},
        "a": measured_a,
        "b": measured_b,
        "delta_db": delta,
        "max_abs_delta_db": round(max(abs(value) for value in delta.values()), 3) if delta else None,
    }


def _null(left: pcm.Audio | pcm.DecodeError, right: pcm.Audio | pcm.DecodeError) -> dict:
    if isinstance(left, pcm.DecodeError) or isinstance(right, pcm.DecodeError):
        return {"available": False, "reason": "decode_failed"}
    return dsp.null_test(left.samples, right.samples, left.rate)


def _source_errors(left: pcm.Audio | pcm.DecodeError, right: pcm.Audio | pcm.DecodeError) -> list[dict]:
    errors = []
    if isinstance(left, pcm.DecodeError):
        errors.append({"side": "a", "code": _error_code(left)})
    if isinstance(right, pcm.DecodeError):
        errors.append({"side": "b", "code": _error_code(right)})
    return errors


def _error_code(error: pcm.DecodeError) -> str:
    return str(error).split(":", 1)[0] or "decode_failed"


def dump(record: dict, sort_keys: bool = True) -> str:
    return json.dumps(record, ensure_ascii=False, sort_keys=sort_keys, separators=(",", ":"))
