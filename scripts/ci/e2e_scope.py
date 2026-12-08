#!/usr/bin/env python3
"""Alcance del workflow E2E: area a correr y pata Windows, fallback incluido.

E2E es un check requerido de `main` (`E2E (Linux · Xvfb · sin red)` y
`E2E (Windows · WebView2)`), asi que el workflow tiene que emitir ambos
contextos en TODOS los PRs, aunque no haya nada que probar: por eso el
`paths:` vive dentro del job `changed` (dorny) y no en el disparador.

La trampa es la misma que en ci.yml (scripts/ci/resolve_areas.py): dorny emite
los STRINGS "true"/"false" y en las expresiones de GitHub cualquier string no
vacio (incluido "false") es truthy. Aqui la deteccion es una comparacion exacta
contra "true" y el fallback (si el filtro no dijo nada, correr E2E) es codigo
probado, no una clausula repetida en el YAML.

Contrato con el workflow:

  Entrada  GITHUB_EVENT_NAME, GITHUB_BASE_REF (base del pull_request),
           GITHUB_REF (rama del push) y FILTER_APP (output crudo del filtro
           `app` de dorny). Se pasan por `env:` y no por interpolacion en
           `run:` para no incrustar expresiones de GitHub dentro de un shell.
  Salida   Dos outputs: `areas`, lista JSON con las areas a ejecutar
           (`["e2e"]` o `[]`), y `run_windows`, "true"/"false" para la pata
           Windows. Ambas lineas se anaden a $GITHUB_OUTPUT cuando existe y se
           imprimen siempre en stdout (log y uso manual).
  Regla    `areas`: fuera de un pull_request (push, schedule,
           workflow_dispatch) siempre E2E. En un pull_request, FILTER_APP
           "true" -> E2E; "false" -> nada; vacio o desconocido -> E2E con
           aviso (no correr nada seria el bug). `run_windows`: las dos patas
           fuera de un pull_request y en PRs con base `main`; solo Linux en
           PRs a `wave/*`, como scripts/ci/rust_matrix.py.

Consumo (pertenencia exacta, sin trampas truthy):

    if: contains(fromJSON(needs.changed.outputs.areas), 'e2e')
    if: needs.changed.outputs.run_windows == 'true'
"""

from __future__ import annotations

import json
import os
import sys

E2E = "e2e"
TRUNK = "main"

FALLBACK_NOTICE = "::notice::El filtro de rutas de E2E no dijo nada; se ejecuta E2E."


def detected(raw_value: str | None) -> bool:
    """True solo cuando el filtro dijo explicitamente "true".

    Comparacion exacta, nunca truthy: el string "false" no detecta nada (esa
    era la trampa que costo 5 commits en ci.yml).
    """
    return (raw_value or "").strip().lower() == "true"


def resolve_areas(event_name: str | None, filter_app: str | None) -> tuple[list[str], bool]:
    """(areas, aviso): E2E a ejecutar para el evento y el output crudo `app`.

    El segundo valor dice si toca emitir el aviso de fallback.
    """
    if event_name != "pull_request":
        # push, schedule y workflow_dispatch: no hay filtro de rutas que
        # consultar (el paso de dorny ni siquiera corre), asi que se ejecuta.
        return [E2E], False
    if detected(filter_app):
        return [E2E], False
    if (filter_app or "").strip().lower() == "false":
        return [], False
    # Vacio o desconocido: correr E2E es el fallo seguro; no correr nada, el bug.
    return [E2E], True


def run_windows(event_name: str | None, base_ref: str | None, ref: str | None = None) -> bool:
    """La pata Windows solo donde su contexto es requerido (main) o no hay PR.

    `ref` viaja en el contrato como en rust_matrix.py (GITHUB_REF), pero la
    regla de E2E no necesita la rama del push: e2e.yml solo empuja a main.
    """
    del ref
    if event_name != "pull_request":
        return True
    return base_ref == TRUNK


def emit(key: str, value: str) -> None:
    """Escribe un output y lo deja tambien en el log."""
    line = f"{key}={value}"
    output_path = os.environ.get("GITHUB_OUTPUT")
    if output_path:
        with open(output_path, "a", encoding="utf-8") as output_file:
            output_file.write(line + "\n")
    print(line, flush=True)


def emit_areas(areas: list[str], notice: bool) -> None:
    if notice:
        print(FALLBACK_NOTICE, flush=True)
    emit("areas", json.dumps(areas))


def emit_run_windows(run: bool) -> None:
    emit("run_windows", "true" if run else "false")


def main(argv: list[str] | None = None) -> int:
    del argv  # sin banderas: la entrada es el entorno, la salida dos outputs
    event_name = os.environ.get("GITHUB_EVENT_NAME")
    base_ref = os.environ.get("GITHUB_BASE_REF")
    ref = os.environ.get("GITHUB_REF")
    areas, notice = resolve_areas(event_name, os.environ.get("FILTER_APP"))
    emit_areas(areas, notice)
    emit_run_windows(run_windows(event_name, base_ref, ref))
    return 0


if __name__ == "__main__":
    sys.exit(main())
