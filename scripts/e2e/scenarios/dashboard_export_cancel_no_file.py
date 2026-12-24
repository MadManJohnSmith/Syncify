"""#568: exportar el informe de diagnóstico no escribe nada hasta que el usuario elige destino.

El botón vivía en la cabecera del Dashboard («Export Report»); en las pruebas
de v0.6.6 el dueño lo movió a Logs («Export report»). El contrato es el mismo.

El fallo original: WebKitGTK guardaba `<a download>` en el directorio de
trabajo del proceso sin diálogo, así que un clic dejaba
`syncify-dashboard-report-<fecha>.json` donde nadie lo busca. Ahora la ruta
sale del diálogo nativo; cancelar no escribe nada.
"""

import time
from pathlib import Path

from e2e.x11 import XK_ESCAPE, send_keys_to_window, wait_dialog_window

TAGS = {"regression"}
PLATFORMS = {"linux"}  # el diálogo es GTK; en Windows lo cubre el test de UI

REPORT_GLOB = "syncify-*-report-*.json"  # nombre antiguo (dashboard) y actual (diagnostic)


def _reports(root: Path) -> set[Path]:
    return set(root.rglob(REPORT_GLOB))


def run(session, app):
    app.dismiss_hints()
    app.goto("/logs")
    before = _reports(session.root)

    app.click(selector="[data-testid='export-diagnostic-report']")

    # El fallo antiguo escribía solo, sin esperar a nadie. Este margen cubre la
    # descarga silenciosa antes de buscar el diálogo que la sustituye.
    time.sleep(1.0)
    assert _reports(session.root) == before, (
        "el exporte escribió sin preguntar: " + ", ".join(str(p) for p in _reports(session.root) - before)
    )

    # Criterio 1: el clic abre el diálogo de guardar (título propio, distinto
    # del «Save File» por defecto de GTK).
    window = wait_dialog_window(session._display, "Export diagnostic report", timeout=15)

    # Criterio 2: cancelar no deja fichero.
    send_keys_to_window(session._display, window, [XK_ESCAPE])
    app.settle(0.3)
    assert _reports(session.root) == before, (
        "cancelar el diálogo dejó un fichero: " + ", ".join(str(p) for p in _reports(session.root) - before)
    )
