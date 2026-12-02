"""Segunda instancia sobre el mismo perfil: no deben quedar dos procesos escribiendo la misma BD (la tormenta SQLITE_BUSY del 2026-08-25)."""

import time

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
KNOWN_ISSUE = "#560"


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    second = session.spawn_extra_instance()
    deadline = time.monotonic() + 20
    while second.poll() is None and time.monotonic() < deadline:
        time.sleep(0.5)
    alive = second.poll() is None
    if alive:
        second.kill()
        second.wait()
    assert session.app_running(), "la primera instancia terminó al abrir la segunda"
    assert not alive, "la segunda instancia sigue viva a los 20 s: dos procesos sobre la misma BD"
