"""Una migración que no cuadra al arrancar se explica en un diálogo nativo y la app sale con código 1, sin panic ni tocar la BD (#651)."""

import sqlite3
import time
from contextlib import closing

from e2e import fixtures
from e2e.x11 import XK_ESCAPE, send_keys_to_window, wait_dialog_window

TAGS = {"smoke", "failures"}
PLATFORMS = {"linux"}  # diálogo GTK nativo, conducido por X11
UNBRIDGED = True
# El arranque no puede migrar: los ERROR que lo explican son la conducta esperada.
ALLOWED_LOG_ERRORS = [r"(?i)failed to initialize database", r"BD-8: versión de migración modificada SIN reparación"]
# Aplicada hace tiempo y fuera de las recicladas (42 y 64), que se reparan solas.
EDITED_VERSION = 100


def seed(session):
    fixtures.build_db(session.db_path)
    with closing(sqlite3.connect(session.db_path)) as conn:
        changed = conn.execute(
            "UPDATE _sqlx_migrations SET checksum = X'00' WHERE version = ?", (EDITED_VERSION,)
        ).rowcount
        conn.commit()
    assert changed == 1, f"la migración {EDITED_VERSION} no está en la BD sembrada"


def _log(session) -> str:
    return session.terminal_log.read_text(encoding="utf-8", errors="replace")


def run(session, app):
    assert app is None, "el arranque de este escenario no debe tener puente"
    deadline = time.monotonic() + 60
    while "failed to initialize database" not in _log(session).lower():
        assert session.app_running(), f"la app terminó sin avisar; log:\n{_log(session)[-2000:]}"
        assert time.monotonic() < deadline, f"no se avisó del fallo; log:\n{_log(session)[-2000:]}"
        time.sleep(0.2)
    assert str(session.db_path) in _log(session), "el aviso debe incluir la ruta de la base de datos"

    dialog = wait_dialog_window(session._display, "database could not be opened")
    send_keys_to_window(session._display, dialog, [XK_ESCAPE])
    exit_code = session.wait_exit(timeout=15)
    log = _log(session)
    assert exit_code == 1, f"debe salir con código 1 (obtenido {exit_code}); log:\n{log[-2000:]}"
    assert "panicked at" not in log, "un fallo de migración no puede hacer panic"

    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check: {integrity}"
    [(applied,)] = session.query("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
    assert applied > EDITED_VERSION, f"la BD perdió migraciones registradas: {applied}"
