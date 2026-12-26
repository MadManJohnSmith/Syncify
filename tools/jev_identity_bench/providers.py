"""Cliente con endpoint y modelo configurables para el banco (addendum v3).

Mismo contrato que System One: ``POST {model, state, questions}`` con
``Authorization: Bearer <clave>``. Cada proveedor trae un adaptador mínimo que
solo cambia la **forma** del mensaje, nunca el texto semántico de las
formulaciones (las instrucciones, los criterios y las etiquetas llegan
idénticos a todos los modelos).

Política de errores (pre-registro v3): 429 con retroceso exponencial acotado;
un único reintento ante error de red; cualquier otro fallo es ``needs_review``
sin reintento y sin modelo sustituto. La clave sale de un fichero 600 fuera del
repo, nunca se imprime ni se guarda, y el cuerpo de un error del proveedor no
se registra: solo el código.
"""

from __future__ import annotations

import copy
import json
import re
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from collections.abc import Callable

from .bench import ClientDecision
from .questions import canonical_json

#: Esperas ante 429 (segundos): 5 reintentos como máximo, ~2 min en total.
RATE_LIMIT_WAITS = (5.0, 10.0, 20.0, 40.0, 60.0)
#: Espera antes del único reintento por error de red.
NETWORK_RETRY_WAIT = 2.0
#: Tope a la cabecera ``Retry-After`` del proveedor.
RETRY_AFTER_CAP = 60.0
#: Un 429 cuyo cuerpo habla de un límite diario no se resuelve esperando minutos.
_DAILY_LIMIT = re.compile(r"per[-_ ]day|daily", re.IGNORECASE)


class ProviderUnavailable(RuntimeError):
    """El proveedor no dio nada utilizable: la fila queda en needs_review."""


# --------------------------------------------------------------------------- adaptadores


def adapt_none(state, questions: dict) -> tuple[object, dict]:
    """System One tal cual (``jev-1.13-free``, lingdt)."""
    return copy.deepcopy(state), copy.deepcopy(questions)


def adapt_perplexity(state, questions: dict) -> tuple[object, dict]:
    """Perplexity exige ``instructions`` (o ``criteria``) en toda pregunta ``noul``.

    Las formulaciones del banco ya traen ``instructions``, y el proveedor
    rechaza (400) un ``criteria`` de texto en una ``noul``: se verificó con un
    par sintético antes de medir (fe de erratas del addendum v3). El adaptador
    solo garantiza que ``instructions`` exista, con el mismo texto de la
    pregunta; no añade ``criteria`` y no cambia el wording del banco.
    """
    adapted = copy.deepcopy(questions)
    for question in adapted.values():
        if not question.get("instructions") and isinstance(question.get("criteria"), str):
            question["instructions"] = question["criteria"]
    return copy.deepcopy(state), adapted


def adapt_respan(state, questions: dict) -> tuple[object, dict]:
    """Respan solo acepta preguntas ``noul`` con ``instructions`` en texto plano,
    y ``state`` como string.

    Se serializa el mismo estado como JSON canónico: mismos datos, otra forma.
    Un ``criteria`` de texto en la ``noul`` lo rechaza (400), así que no se
    añade (fe de erratas del addendum v3). Las formulaciones ``choice`` y
    ``score`` no tienen forma que Respan acepte: el orquestador no se las pide
    (``supported_question_ids``).
    """
    text = state if isinstance(state, str) else canonical_json(state)
    return text, copy.deepcopy(questions)


#: Tipos de pregunta que el proveedor acepta; ausente = todos.
SUPPORTED_QUESTION_TYPES: dict[str, frozenset[str]] = {"respan": frozenset({"noul"})}


def supported_question_ids(adapter: str, specs) -> list[str]:
    """Las formulaciones que ese proveedor puede recibir, en el orden del banco."""
    allowed = SUPPORTED_QUESTION_TYPES.get(adapter)
    return [spec["id"] for spec in specs if allowed is None or spec["type"] in allowed]


ADAPTERS: dict[str, Callable] = {
    "none": adapt_none,
    "perplexity": adapt_perplexity,
    "respan": adapt_respan,
}


# --------------------------------------------------------------------------- cliente


@dataclass
class ProviderStats:
    """Contadores de la corrida (hilos): reintentos y esperas, para el informe."""

    rate_limited: int = 0
    network_retried: int = 0
    waited_s: float = 0.0
    _lock: threading.Lock = field(default_factory=threading.Lock, repr=False)

    def add(self, rate_limited: int = 0, network_retried: int = 0, waited_s: float = 0.0) -> None:
        with self._lock:
            self.rate_limited += rate_limited
            self.network_retried += network_retried
            self.waited_s += waited_s


def read_key(path: str | Path) -> str:
    text = Path(path).expanduser().read_text(encoding="utf-8").strip()
    if not text:
        raise ProviderUnavailable("fichero de clave vacío")
    return text


class ProviderClient:
    """Un modelo en un endpoint; ``decide(state, questions)`` es el ``Decide`` del banco."""

    def __init__(self, url: str, model: str, key: str, adapter: str = "none", timeout: float = 90.0,
                 sleep: Callable[[float], None] = time.sleep) -> None:
        if adapter not in ADAPTERS:
            raise KeyError(f"adaptador desconocido: {adapter}")
        self.url, self.model, self.adapter, self.timeout = url, model, adapter, timeout
        self._key = key
        self._sleep = sleep
        self.stats = ProviderStats()
        host = urllib.parse.urlparse(url).hostname or ""
        # Túnel local o servidor de pruebas: nunca por un proxy del entorno.
        handlers = [urllib.request.ProxyHandler({})] if host in {"localhost", "127.0.0.1", "::1"} else []
        self._opener = urllib.request.build_opener(*handlers)

    def _request(self, body: bytes) -> urllib.request.Request:
        return urllib.request.Request(self.url, data=body, method="POST", headers={
            "Authorization": f"Bearer {self._key}",
            "Content-Type": "application/json",
            "User-Agent": "syncify-identity-bench/1",
            "x-session-id": "ses_" + uuid.uuid4().hex[:24],
        })

    def decide(self, state, questions: dict) -> ClientDecision:
        sent_state, sent_questions = ADAPTERS[self.adapter](state, questions)
        body = json.dumps({"model": self.model, "state": sent_state, "questions": sent_questions},
                          ensure_ascii=False).encode("utf-8")
        rate_waits = list(RATE_LIMIT_WAITS)
        network_retried = False
        while True:
            started = time.perf_counter()
            try:
                with self._opener.open(self._request(body), timeout=self.timeout) as response:
                    payload = response.read().decode("utf-8")
                break
            except urllib.error.HTTPError as exc:
                code = exc.code
                retry_after = exc.headers.get("Retry-After") if exc.headers else None
                daily = False
                if code == 429:
                    try:  # el cuerpo solo se inspecciona; no se guarda ni se registra
                        daily = bool(_DAILY_LIMIT.search(exc.read(2048).decode("utf-8", "replace")))
                    except OSError:
                        pass
                exc.close()
                if code != 429:
                    raise ProviderUnavailable(f"HTTP {code}") from None
                if daily:
                    raise ProviderUnavailable("HTTP 429 (límite diario)") from None
                if not rate_waits:
                    raise ProviderUnavailable("HTTP 429") from None
                wait = rate_waits.pop(0)
                try:
                    wait = max(wait, min(float(retry_after), RETRY_AFTER_CAP)) if retry_after else wait
                except ValueError:
                    pass
                self.stats.add(rate_limited=1, waited_s=wait)
                self._sleep(wait)
            except (urllib.error.URLError, TimeoutError, OSError) as exc:
                if network_retried:
                    raise ProviderUnavailable(f"red: {type(exc).__name__}") from None
                network_retried = True
                self.stats.add(network_retried=1, waited_s=NETWORK_RETRY_WAIT)
                self._sleep(NETWORK_RETRY_WAIT)
        latency = int((time.perf_counter() - started) * 1000)
        try:
            data = json.loads(payload)
            answers = data["answers"]
        except (ValueError, KeyError, TypeError):
            raise ProviderUnavailable("respuesta ilegible") from None
        if not isinstance(answers, dict):
            raise ProviderUnavailable("respuesta ilegible: answers no es un objeto")
        usage = data.get("usage") or {}
        billing = usage.get("opencode") if isinstance(usage.get("opencode"), dict) else {}
        return ClientDecision(answers=answers, latency_ms=latency, cost=usage.get("cost"),
                              billing=billing.get("billing_source"), model=data.get("model"))
