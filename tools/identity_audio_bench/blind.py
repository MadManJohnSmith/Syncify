"""Anonimizador: medidas ciegas por par, sin etiquetas ni procedencia.

Un adjudicador con contexto limpio recibe un fichero por par con `blind_id` y
solo las claves de `BLIND_MEASURE_KEYS`. No ve título, artista, álbum, año,
ruta, nombre de fichero, cuenta ni el veredicto de la regla. La lista es una
allowlist: lo que no está, no viaja.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

from . import SCHEMA
from .measure import BLIND_MEASURE_KEYS

DEFAULT_BLIND_SALT = "identity-audio-bench/blind/v1"


def blind_id(pair_id: str, salt: str = DEFAULT_BLIND_SALT) -> str:
    """Id opaco estable; el salt es separación de dominio, no un secreto."""
    material = f"{salt}\0{pair_id}".encode("utf-8")
    return hashlib.sha256(material).hexdigest()[:12]


def anonymize(record: dict, salt: str = DEFAULT_BLIND_SALT) -> dict:
    """Devuelve el registro ciego: solo id opaco + medidas de la allowlist."""
    measures = record.get("measures") or {}
    filtered = {key: measures[key] for key in BLIND_MEASURE_KEYS if key in measures}
    return {
        "schema": SCHEMA,
        "blind_id": blind_id(record["pair_id"], salt),
        "measures": filtered,
    }


def write_blind_files(
    records: list[dict], out_dir: str | Path, salt: str = DEFAULT_BLIND_SALT
) -> list[Path]:
    """Escribe un `<blind_id>.json` por par y devuelve las rutas."""
    directory = Path(out_dir)
    directory.mkdir(parents=True, exist_ok=True)
    written = []
    for record in records:
        blind = anonymize(record, salt)
        path = directory / f"{blind['blind_id']}.json"
        path.write_text(
            json.dumps(blind, ensure_ascii=False, sort_keys=True, indent=1) + "\n",
            encoding="utf-8",
        )
        written.append(path)
    return written
