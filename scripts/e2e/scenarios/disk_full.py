"""Disco lleno en la carpeta de datos: la app avisa y sale limpia, y la BD no queda corrupta.

La carpeta de datos es un tmpfs de 4 MB; tras sembrar la BD se rellena hasta
no dejar sitio. El arranque no puede activar WAL ni escribir: debe mostrar el
aviso de disco lleno (con la ruta de la BD) y salir con código 0 sin tocarla.
"""

import os
import time

from e2e import fixtures
from e2e.x11 import XK_ESCAPE, send_keys_to_window, wait_dialog_window

TAGS = {"smoke", "failures"}
PLATFORMS = {"linux"}  # tmpfs en un namespace de montaje y diálogo GTK nativo
UNBRIDGED = True
DATA_TMPFS_KB = 4096
# El arranque no puede abrir la BD: el ERROR que lo explica es la conducta
# esperada. El escenario comprueba que el aviso nombra la causa y la ruta.
ALLOWED_LOG_ERRORS = [r"(?i)no hay espacio en disco"]


def seed(session):
    fixtures.build_db(session.db_path)
    fd = os.open(session.data_dir / "filler.bin", os.O_WRONLY | os.O_CREAT, 0o600)
    try:
        while os.write(fd, b"\0" * 65536):
            pass
    except OSError:
        pass  # ENOSPC: lleno, que es lo que se busca
    finally:
        os.close(fd)
    st = os.statvfs(session.data_dir)
    session.free_kb = st.f_bavail * st.f_frsize // 1024


def _wait_disk_full_notice(session) -> tuple[str, int]:
    deadline = time.monotonic() + 30
    log = ""
    while time.monotonic() < deadline:
        log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
        if "no hay espacio en disco" in log.lower():
            break
        if not session.app_running():
            break
        time.sleep(0.2)

    assert session.app_running(), f"la app terminó sin avisar del disco lleno; log:\n{log[-2000:]}"
    assert "no hay espacio en disco" in log.lower(), (
        f"no se avisó del disco lleno; log:\n{log[-2000:]}"
    )
    assert str(session.db_path) in log, "el aviso debe incluir la ruta de la base de datos"
    assert "panicked at" not in log, "el arranque no puede hacer panic"
    assert session._display, "la sesión debe tener Xvfb activo"
    dialog_win = wait_dialog_window(session._display, "disco lleno")
    return log, dialog_win


def run(session, app):
    assert app is None, "el arranque de este escenario no debe tener puente"
    _, dialog_win = _wait_disk_full_notice(session)
    send_keys_to_window(session._display, dialog_win, [XK_ESCAPE])

    exit_code = session.wait_exit(timeout=15)
    quit_log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
    assert exit_code == 0, (
        f"el aviso de disco lleno debe salir con código 0 (obtenido {exit_code}); "
        f"log:\n{quit_log[-2000:]}"
    )
    assert "panicked at" not in quit_log, "el aviso de disco lleno no puede hacer panic"

    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check con el disco lleno: {integrity}"
    (session.config.artifacts / "free.txt").write_text(
        f"libre tras sembrar: {session.free_kb} KB\n", encoding="utf-8"
    )
