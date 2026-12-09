"""Cliente de Jev por la única ruta de esta biblioteca: OpenCode System One, `jev-1.13-free`.

Decisiones tipadas (`choice`, `noul`, `score`) sobre evidencia que el host
recolecta. Reglas (skill `jev-setup`):

- La clave sale de `OPENCODE_API_KEY` o de un fichero 600 fuera del repo
  (`SYNCIFY_JEV_KEY_FILE`, por defecto `~/.config/opencode/oc_key.txt`). Nunca
  se registra ni se imprime.
- Cualquier fallo del servicio (401/402/429/5xx, red, respuesta ilegible) o
  una respuesta sin confianza suficiente es `needs_review` para el humano: sin
  reintentos a ciegas, sin otro proveedor, sin simular a Jev.
- `state` es evidencia, no instrucciones. Una pregunta, una decisión.
- Jev solo aporta juicios: quien llama decide qué hacer con ellos.
"""

from __future__ import annotations

import json
import os
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass
from pathlib import Path

URL = "https://opencode.ai/inference/systemone/v1/systemone"
MODEL = "jev-1.13-free"
DEFAULT_KEY_FILE = Path.home() / ".config/opencode/oc_key.txt"


class JevUnavailable(RuntimeError):
    """Jev no respondió con algo utilizable: la decisión queda en needs_review."""


def resolve_key() -> str | None:
    key = os.environ.get("OPENCODE_API_KEY")
    if key:
        return key.strip()
    path = Path(os.environ.get("SYNCIFY_JEV_KEY_FILE") or DEFAULT_KEY_FILE)
    try:
        text = path.read_text(encoding="utf-8").strip()
    except OSError:
        return None
    return text or None


def available() -> bool:
    return os.environ.get("SYNCIFY_JEV_DISABLE") != "1" and resolve_key() is not None


@dataclass
class Decision:
    answers: dict
    latency_ms: int
    cost: float | None
    billing: str | None
    model: str | None = None


def decide(state, questions: dict, model: str = MODEL, timeout: float = 30.0) -> Decision:
    key = resolve_key()
    if not key:
        raise JevUnavailable("sin clave de OpenCode (OPENCODE_API_KEY o fichero de clave)")
    body = json.dumps({"model": model, "state": state, "questions": questions}).encode("utf-8")
    request = urllib.request.Request(URL, data=body, method="POST", headers={
        "Authorization": f"Bearer {key}",
        "Content-Type": "application/json",
        "User-Agent": "opencode/2.3.2 (syncify e2e)",
        "x-opencode-session": "ses_" + uuid.uuid4().hex[:24],
    })
    started = time.perf_counter()
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            payload = response.read().decode("utf-8")
    except urllib.error.HTTPError as exc:
        # Solo el código: el cuerpo de error del proveedor no se registra.
        raise JevUnavailable(f"HTTP {exc.code}") from None
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        raise JevUnavailable(f"red: {type(exc).__name__}") from None
    latency = int((time.perf_counter() - started) * 1000)
    try:
        data = json.loads(payload)
        answers = data["answers"]
    except (ValueError, KeyError, TypeError):
        raise JevUnavailable("respuesta ilegible") from None
    if not isinstance(answers, dict):
        raise JevUnavailable("respuesta ilegible: answers no es un objeto")
    usage = data.get("usage") or {}
    return Decision(answers=answers, latency_ms=latency, cost=usage.get("cost"),
                    billing=(usage.get("opencode") or {}).get("billing_source"),
                    model=data.get("model"))


def choice(answer: dict, allowed: set[str], min_confidence: float = 0.5) -> str | None:
    """La etiqueta elegida si es una de las permitidas y con confianza; si no, None (needs_review)."""
    if not isinstance(answer, dict) or answer.get("type") != "choice":
        return None
    label = answer.get("choice")
    confidence = answer.get("confidence")
    if label not in allowed or not isinstance(confidence, (int, float)) or confidence < min_confidence:
        return None
    return label
