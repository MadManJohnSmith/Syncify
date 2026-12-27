"""Biblioteca con la forma de datos real: una copia redactada de una BD real (no la viva) en la sesión aislada.
Mide la primera carga y comprueba que el scroll carga más allá de la primera página.
Se salta si SYNCIFY_E2E_LIBRARY_DB no apunta a un fichero; nunca corre en CI."""

import os
import re
import shutil
from pathlib import Path

from e2e import client, perf

TAGS = {"local-data", "perf"}
PLATFORMS = {"linux"}  # copia local de una BD real; nunca corre en CI
PERF = True
ROW = ".track-row"
# La copia redactada no tiene credenciales: la reproducción que restaura al
# arrancar falla, y eso no es lo que mide este escenario.
IGNORED_CONSOLE_ERRORS = re.compile(r'Command "player_load_track" failed')
SOURCE = os.environ.get("SYNCIFY_E2E_LIBRARY_DB", "")
SCROLLER = ("let el = document.querySelector('" + ROW + "');"
            " while (el && !(el.scrollHeight > el.clientHeight + 10 &&"
            " getComputedStyle(el).overflowY !== 'visible')) el = el.parentElement;")
LAST_INDEX = ("const rows = [...document.querySelectorAll('" + ROW + "')];"
              " const nums = rows.map(r => parseInt((r.innerText.match(/^\\s*(\\d+)/) || [])[1] || '0', 10));"
              " return Math.max(0, ...nums);")


def seed(session):
    if not SOURCE or not Path(SOURCE).is_file():
        raise client.Skip("SYNCIFY_E2E_LIBRARY_DB no apunta a una copia de BD")
    shutil.copy2(SOURCE, session.db_path)


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    metrics = {"library_first_rows_ms": app.measure(
        "document.querySelector(\"nav a[href='/library']\").click()",
        f"return document.querySelectorAll('{ROW}').length > 10",
        timeout=120,
    )}
    app.settle()
    prev = app.eval(LAST_INDEX)
    seen = []
    for _ in range(8):
        app.eval(SCROLLER + " el.scrollTop = el.scrollHeight; return true")
        try:
            current = app.wait_for(
                f"const idx = (() => {{ {LAST_INDEX} }})(); return idx > {prev} ? idx : false;",
                timeout=5.0,
                what=f"avance del scroll más allá de {prev}",
            )
        except client.StepFailure:
            app.settle(0.3)
            current = app.eval(LAST_INDEX)
        seen.append(current)
        prev = max(prev, current)
    metrics["library_last_index_after_scroll"] = max(seen)
    perf.record(app.artifacts, metrics)
    app.screenshot("library-after-scroll")
    assert max(seen) > 100, f"el scroll no pasa de la primera página: últimos índices {seen}"
