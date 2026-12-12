"""Carga de pares etiquetados y evidencia estructurada.

Dos entradas:

- Markdown del propietario (``N <izquierda> vs <derecha>`` y una línea final de
  etiquetas ``1S 2N ...``).
- JSONL genérico para la exportación futura de DT-C: una fila por par con
  ``id``/``pair_id``, ``left``/``catalog``, ``right``/``delivered`` y ``label``.

Los pares traen títulos y duraciones redactados; nunca cuentas ni rutas.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from pathlib import Path

#: Palabras que el propietario trata como "otra toma" en su regla determinista.
VARIANT_KEYWORDS = (
    "acoustic",
    "alt",
    "alternate",
    "demo",
    "edit",
    "instrumental",
    "live",
    "mix",
    "mono",
    "outtake",
    "piano",
    "re-recorded",
    "rerecorded",
    "remix",
    "soundtrack",
    "unplugged",
    '12"',
    '7"',
)

_DURATION = re.compile(r"\((\d+):([0-5]\d)\)\s*$")
#: Formato con metadatos: ``Título [3:32, 2005, Álbum, pista 3]``.
_BRACKET_DURATION = re.compile(r"\s*\[(\d+):([0-5]\d),")
_PAIR_LINE = re.compile(r"^(\d+)\s+(.+)$")
_LABEL_TOKEN = re.compile(r"(\d+)\s*([SN?])")
_ABSOLUTE_PATH = re.compile(r"(?<![\w])/(?:home|Users|tmp|var|mnt|media|opt|srv|root)/\S+")
_WINDOWS_PATH = re.compile(r"\b[A-Za-z]:\\\S+")
_EMAIL = re.compile(r"\b[\w.+-]+@[\w-]+\.[\w.-]+\b")
_HANDLE = re.compile(r"(?<![\w])@[A-Za-z0-9_]{2,}")


@dataclass(frozen=True)
class Pair:
    pair_id: int
    left: str
    right: str
    label: str  # "S", "N" o "?" (sin etiqueta)

    @property
    def left_duration_s(self) -> int | None:
        return duration_seconds(self.left)

    @property
    def right_duration_s(self) -> int | None:
        return duration_seconds(self.right)

    @property
    def duration_difference_s(self) -> float | None:
        left, right = self.left_duration_s, self.right_duration_s
        if left is None or right is None:
            return None
        return float(abs(left - right))

    @property
    def variant_keywords(self) -> list[str]:
        return variant_keywords(title_part(self.left) + " " + title_part(self.right))

    @property
    def redacted(self) -> str:
        return f"{redact(self.left)} vs {redact(self.right)}"


def duration_seconds(side: str) -> int | None:
    match = _BRACKET_DURATION.search(side or "") or _DURATION.search(side or "")
    if not match:
        return None
    return int(match.group(1)) * 60 + int(match.group(2))


def title_part(side: str) -> str:
    """El título sin los metadatos entre corchetes (álbum, año): ahí las palabras
    de variante son del disco, no de la grabación."""
    match = _BRACKET_DURATION.search(side or "")
    return side[: match.start()] if match else side


def variant_keywords(text: str) -> list[str]:
    lowered = (text or "").lower()
    found = []
    for keyword in VARIANT_KEYWORDS:
        pattern = r"(?<![\w])" + re.escape(keyword) + r"(?![\w])"
        if re.search(pattern, lowered):
            found.append(keyword)
    return sorted(found)


def redact(text: str) -> str:
    """Quita cuentas y rutas; deja el texto del par intacto."""
    text = _EMAIL.sub("<email>", text)
    text = _ABSOLUTE_PATH.sub("<path>", text)
    text = _WINDOWS_PATH.sub("<path>", text)
    text = _HANDLE.sub("<handle>", text)
    return text


def parse_labels(text: str) -> dict[int, str]:
    """Línea de etiquetas más completa (la última gana en empate).

    El fichero del propietario acumula rondas; la línea final sustituye a las
    anteriores. Se exige al menos un par de tokens para no leer prosa suelta.
    """
    labels: dict[int, str] = {}
    best = 0
    for line in text.splitlines():
        tokens = {int(n): label for n, label in _LABEL_TOKEN.findall(line)}
        if len(tokens) >= 2 and len(tokens) >= best:
            labels, best = tokens, len(tokens)
    return labels


def parse_pairs_markdown(text: str) -> list[Pair]:
    labels = parse_labels(text)
    pairs: dict[int, Pair] = {}
    for line in text.splitlines():
        match = _PAIR_LINE.match(line.strip())
        if not match:
            continue
        pair_id = int(match.group(1))
        body = match.group(2)
        if " vs " not in body:
            continue
        left, right = body.split(" vs ", 1)
        pairs[pair_id] = Pair(pair_id, left.strip(), right.strip(), labels.get(pair_id, "?"))
    return [pairs[key] for key in sorted(pairs)]


def _pair_from_json(row: dict) -> Pair:
    pair_id = row.get("pair_id", row.get("id"))
    left = row.get("left", row.get("catalog", row.get("catalog_item")))
    right = row.get("right", row.get("delivered", row.get("delivered_item")))
    if pair_id is None or left is None or right is None:
        raise ValueError("fila JSONL sin id/left/right")
    label = str(row.get("label", "?")).strip().upper()[:1] or "?"
    return Pair(int(pair_id), str(left), str(right), label if label in {"S", "N"} else "?")


def load_pairs(path: str | Path) -> list[Pair]:
    path = Path(path)
    text = path.read_text(encoding="utf-8")
    if path.suffix == ".jsonl":
        return [_pair_from_json(json.loads(line)) for line in text.splitlines() if line.strip()]
    return parse_pairs_markdown(text)
