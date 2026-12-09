"""Regla de decisión pre-registrada (DT-M-audio-identity/v1).

Los umbrales viven aquí y en `docs/DT-M-protocolo-audio-identidad.md`, y el
fichero de hashes congela ambos antes de medir pares reales. Cambiar un umbral
exige una versión nueva del protocolo y un freeze nuevo; no se ajusta a la
vista de los datos.

Clases:

* ``S`` — mismo máster: contenido alineable, residuo de anulación bajo,
  duración y loudness compatibles y huella alta (si está disponible).
* ``N`` — distinto máster: al menos una señal dura de diferencia (residuo
  alto, duración, loudness, huella baja o balance espectral muy distinto).
* ``?`` — incierto: ninguna señal dura, pero falta o queda en zona gris alguna
  medida que S exige. No se convierte a S/N sin audición humana.
"""

from __future__ import annotations

PROTOCOL_VERSION = "DT-M-audio-identity/v1"

#: Segundos de diferencia que absorbe el padding de contenedores/codecs.
DURATION_SAME_MAX_S = 0.35
#: Diferencia de duración que ya no se explica por padding ni por un fade.
DURATION_DIFF_MIN_S = 0.50
#: Cociente de duración que también dispara N (para pares muy largos).
DURATION_DIFF_MIN_RATIO = 0.01

#: Residuo de anulación (B − gA) relativo a gA, en dB.
RESIDUAL_SAME_MAX_DB = -18.0
RESIDUAL_DIFF_MIN_DB = -8.0

#: Diferencia de loudness integrada B−A, en LU.
LOUDNESS_SAME_MAX_LU = 1.0
LOUDNESS_DIFF_MIN_LU = 2.5

#: Similitud Chromaprint en [0, 1].
FINGERPRINT_SAME_MIN = 0.90
FINGERPRINT_DIFF_MAX = 0.65

#: Diferencia máxima por banda del reparto espectral, en dB.
SPECTRAL_SAME_MAX_DB = 2.0
SPECTRAL_DIFF_MIN_DB = 8.0

#: Solape mínimo para aceptar una prueba de anulación.
MIN_NULL_OVERLAP_S = 0.50

THRESHOLDS = {
    "duration_same_max_s": DURATION_SAME_MAX_S,
    "duration_diff_min_s": DURATION_DIFF_MIN_S,
    "duration_diff_min_ratio": DURATION_DIFF_MIN_RATIO,
    "residual_same_max_db": RESIDUAL_SAME_MAX_DB,
    "residual_diff_min_db": RESIDUAL_DIFF_MIN_DB,
    "loudness_same_max_lu": LOUDNESS_SAME_MAX_LU,
    "loudness_diff_min_lu": LOUDNESS_DIFF_MIN_LU,
    "fingerprint_same_min": FINGERPRINT_SAME_MIN,
    "fingerprint_diff_max": FINGERPRINT_DIFF_MAX,
    "spectral_same_max_db": SPECTRAL_SAME_MAX_DB,
    "spectral_diff_min_db": SPECTRAL_DIFF_MIN_DB,
    "min_null_overlap_s": MIN_NULL_OVERLAP_S,
}


def decide(measures: dict) -> dict:
    """Aplica la regla y devuelve veredicto, señales por puerta y umbrales."""
    signals: list[dict] = []
    hard_differences: list[str] = []
    blockers: list[str] = []

    duration = measures.get("duration") or {}
    _duration_signal(duration, signals, hard_differences, blockers)

    null_test = measures.get("null_test") or {}
    _null_signal(null_test, signals, hard_differences, blockers)

    loudness = measures.get("loudness") or {}
    _loudness_signal(loudness, signals, hard_differences, blockers)

    fingerprint = measures.get("fingerprint") or {}
    _fingerprint_signal(fingerprint, signals, hard_differences, blockers)

    spectral = measures.get("spectral") or {}
    _spectral_signal(spectral, signals, hard_differences, blockers)

    null_available = bool(null_test.get("available")) and (
        (null_test.get("overlap_s") or 0.0) >= MIN_NULL_OVERLAP_S
    )

    if hard_differences:
        verdict = "N"
    elif blockers:
        verdict = "?"
    elif null_available:
        verdict = "S"
    else:
        verdict = "?"
        blockers.append("null_test_unavailable")

    return {
        "protocol": PROTOCOL_VERSION,
        "verdict": verdict,
        "label": {
            "S": "mismo master",
            "N": "distinto master",
            "?": "incierto",
        }[verdict],
        "signals": signals,
        "hard_differences": hard_differences,
        "blockers": blockers,
        "thresholds": dict(THRESHOLDS),
    }


def _duration_signal(
    duration: dict, signals: list[dict], hard: list[str], blockers: list[str]
) -> None:
    if not duration.get("available") or duration.get("delta_s") is None:
        signals.append({"gate": "duration", "signal": "unavailable", "reason": duration.get("reason")})
        blockers.append("duration_unavailable")
        return
    delta = abs(float(duration["delta_s"]))
    ratio = duration.get("delta_ratio")
    # El ratio solo puede endurecer la decisión fuera de la banda de padding:
    # 2.00 s + 30 ms de padding de códec da un ratio de 1.5 %, y sigue siendo S.
    if delta > DURATION_DIFF_MIN_S or (
        delta > DURATION_SAME_MAX_S
        and ratio is not None
        and ratio > DURATION_DIFF_MIN_RATIO
    ):
        signals.append({"gate": "duration", "signal": "different", "delta_s": delta})
        hard.append("duration")
    elif delta <= DURATION_SAME_MAX_S:
        signals.append({"gate": "duration", "signal": "same", "delta_s": delta})
    else:
        signals.append({"gate": "duration", "signal": "ambiguous", "delta_s": delta})
        blockers.append("duration_ambiguous")


def _null_signal(
    null_test: dict, signals: list[dict], hard: list[str], blockers: list[str]
) -> None:
    residual = null_test.get("residual_db")
    overlap = null_test.get("overlap_s")
    if not null_test.get("available") or residual is None:
        signals.append(
            {"gate": "null_test", "signal": "unavailable", "reason": null_test.get("reason")}
        )
        blockers.append("null_test_unavailable")
        return
    if overlap is not None and overlap < MIN_NULL_OVERLAP_S:
        signals.append({"gate": "null_test", "signal": "ambiguous", "reason": "overlap_too_short"})
        blockers.append("null_overlap_too_short")
        return
    if residual >= RESIDUAL_DIFF_MIN_DB:
        signals.append({"gate": "null_test", "signal": "different", "residual_db": residual})
        hard.append("null_test")
    elif residual <= RESIDUAL_SAME_MAX_DB:
        signals.append({"gate": "null_test", "signal": "same", "residual_db": residual})
    else:
        signals.append({"gate": "null_test", "signal": "ambiguous", "residual_db": residual})
        blockers.append("null_residual_ambiguous")


def _loudness_signal(
    loudness: dict, signals: list[dict], hard: list[str], blockers: list[str]
) -> None:
    delta = loudness.get("delta_lu")
    if not loudness.get("available") or delta is None:
        signals.append(
            {"gate": "loudness", "signal": "unavailable", "reason": loudness.get("reason")}
        )
        return
    value = abs(float(delta))
    if value >= LOUDNESS_DIFF_MIN_LU:
        signals.append({"gate": "loudness", "signal": "different", "delta_lu": value})
        hard.append("loudness")
    elif value <= LOUDNESS_SAME_MAX_LU:
        signals.append({"gate": "loudness", "signal": "same", "delta_lu": value})
    else:
        signals.append({"gate": "loudness", "signal": "ambiguous", "delta_lu": value})
        blockers.append("loudness_ambiguous")


def _fingerprint_signal(
    fingerprint: dict, signals: list[dict], hard: list[str], blockers: list[str]
) -> None:
    similarity = fingerprint.get("similarity")
    if not fingerprint.get("available") or similarity is None:
        signals.append(
            {"gate": "fingerprint", "signal": "unavailable", "reason": fingerprint.get("reason")}
        )
        return
    if similarity < FINGERPRINT_DIFF_MAX:
        signals.append({"gate": "fingerprint", "signal": "different", "similarity": similarity})
        hard.append("fingerprint")
    elif similarity >= FINGERPRINT_SAME_MIN:
        signals.append({"gate": "fingerprint", "signal": "same", "similarity": similarity})
    else:
        signals.append({"gate": "fingerprint", "signal": "ambiguous", "similarity": similarity})
        blockers.append("fingerprint_ambiguous")


def _spectral_signal(
    spectral: dict, signals: list[dict], hard: list[str], blockers: list[str]
) -> None:
    delta = spectral.get("max_abs_delta_db")
    if not spectral.get("available") or delta is None:
        signals.append(
            {"gate": "spectral", "signal": "unavailable", "reason": spectral.get("reason")}
        )
        return
    value = abs(float(delta))
    if value >= SPECTRAL_DIFF_MIN_DB:
        signals.append({"gate": "spectral", "signal": "different", "max_abs_delta_db": value})
        hard.append("spectral")
    elif value <= SPECTRAL_SAME_MAX_DB:
        signals.append({"gate": "spectral", "signal": "same", "max_abs_delta_db": value})
    else:
        # El balance espectral no veta S por sí solo: un códec con pérdida
        # puede mover bandas sin cambiar el máster. Solo la diferencia grande
        # (≥ 8 dB) dispara N; la zona gris se anota.
        signals.append({"gate": "spectral", "signal": "noted", "max_abs_delta_db": value})
