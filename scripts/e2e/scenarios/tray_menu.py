"""Bandeja: el icono se registra, su menú ofrece abrir/ocultar/salir, cerrar la ventana la oculta y el menú la devuelve; «Quit» sale limpio.

El StatusNotifierWatcher es falso (`e2e.desktop.run_watcher`, el papel de
plasmashell): se comprueba el contrato D-Bus de la bandeja, no cómo la dibuja
un escritorio concreto.
"""

import time

from e2e.desktop import Tray, wait_registration

TAGS = {"smoke", "desktop"}
PLATFORMS = {"linux"}  # StatusNotifierItem por D-Bus
DESKTOP = True


def run(session, app):
    registration = wait_registration(session.tray_registrations)
    bus = session.bus()
    try:
        tray = Tray(bus, registration)
        assert tray.prop("Status") in ("Active", "Passive"), f"Status = {tray.prop('Status')!r}"
        labels = [i["label"] for i in tray.menu() if i["visible"]]
        for wanted in ("Open Syncify", "Quit Syncify"):
            assert any(wanted in label for label in labels), f"falta «{wanted}» en el menú: {labels}"

        app.close_window()
        deadline = time.monotonic() + 5
        while app.window_visible() and time.monotonic() < deadline:
            time.sleep(0.1)
        assert not app.window_visible(), "cerrar la ventana no la ocultó (cerrar a bandeja)"
        assert session.app_running(), "cerrar la ventana terminó la app"

        tray.click("Open Syncify")
        deadline = time.monotonic() + 5
        while not app.window_visible() and time.monotonic() < deadline:
            time.sleep(0.1)
        assert app.window_visible(), "«Open Syncify» de la bandeja no devolvió la ventana"
        app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="UI tras reabrir")
        app.screenshot("restored-from-tray")

        tray.click("Quit Syncify")
        code = session.wait_exit(timeout=15)
        assert code == 0, f"«Quit Syncify» salió con código {code}"
    finally:
        bus.close()
