"""Disco lleno en la carpeta de datos: la app avisa y sale limpia, y la BD no queda corrupta.

La carpeta de datos es un tmpfs de 4 MB; tras sembrar la BD se rellena hasta
no dejar sitio. El arranque no puede activar WAL ni escribir: debe mostrar el
aviso de disco lleno (con la ruta de la BD) y salir con código 0 sin tocarla.
"""

import os
import sqlite3
import time
from contextlib import closing
from pathlib import Path

from e2e import fixtures
from e2e.runner import log_errors
from e2e.session import Session, SessionConfig
from e2e.x11 import XK_ESCAPE, send_keys_to_window, wait_dialog_window

TAGS = {"smoke", "failures"}
PLATFORMS = {"linux"}  # tmpfs en un namespace de montaje y diálogo GTK nativo
UNBRIDGED = True
DATA_TMPFS_KB = 4096
# El arranque no puede abrir la BD: el ERROR que lo explica es la conducta
# esperada. El escenario comprueba que el aviso nombra la causa y la ruta.
ALLOWED_LOG_ERRORS = [r"(?i)no hay espacio en disco"]


def _fill_disk(data_dir: Path) -> int:
    fd = os.open(data_dir / "filler.bin", os.O_WRONLY | os.O_CREAT, 0o600)
    try:
        for chunk_size in (65536, 4096, 1):
            chunk = b"\0" * chunk_size
            try:
                while os.write(fd, chunk):
                    pass
            except OSError:
                pass  # ENOSPC para este tamaño de bloque
    finally:
        os.close(fd)
    st = os.statvfs(data_dir)
    return st.f_bavail * st.f_frsize // 1024


def seed(session):
    fixtures.build_db(session.db_path)
    session.free_kb = _fill_disk(session.data_dir)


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


def _verify_disk_full_run(session: Session) -> None:
    _, dialog_win = _wait_disk_full_notice(session)
    send_keys_to_window(session._display, dialog_win, [XK_ESCAPE])

    exit_code = session.wait_exit(timeout=15)
    quit_log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
    assert exit_code == 0, (
        f"el aviso de disco lleno debe salir con código 0 (obtenido {exit_code}); "
        f"log:\n{quit_log[-2000:]}"
    )
    assert "panicked at" not in quit_log, "el aviso de disco lleno no puede hacer panic"

    # La app ya ha terminado: liberamos el relleno para que sqlite3 pueda abrir
    # también una BD en modo WAL sin `-shm` al verificar su integridad.
    (session.data_dir / "filler.bin").unlink(missing_ok=True)
    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check con el disco lleno: {integrity}"


def run(session, app):
    assert app is None, "el arranque de este escenario no debe tener puente"
    _verify_disk_full_run(session)

    # Segundo caso (#559): BD ya en modo WAL pero sin fichero `-shm` y disco lleno
    # (SQLite devuelve SQLITE_IOERR_SHMSIZE = 4874 al intentar recrear `-shm`).
    wal_session = Session(
        SessionConfig(
            binary=session.config.binary,
            artifacts=session.config.artifacts / "wal-mode",
            root=session.root.parent / "sandbox-wal",
            size=session.config.size,
            data_tmpfs_kb=DATA_TMPFS_KB,
        )
    )
    wal_free_kb = -1
    try:
        wal_session.prepare()
        fixtures.build_db(wal_session.db_path)
        with closing(sqlite3.connect(wal_session.db_path)) as conn:
            assert conn.execute("PRAGMA journal_mode = WAL").fetchone() == ("wal",)
            conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        assert not (wal_session.data_dir / "syncify.db-shm").exists(), (
            "la BD WAL cerrada limpiamente no debe conservar -shm"
        )
        wal_free_kb = _fill_disk(wal_session.data_dir)
        wal_session.start_unbridged()
        _verify_disk_full_run(wal_session)
        wal_errors = log_errors(wal_session, ALLOWED_LOG_ERRORS)
        assert wal_errors == [], f"errores inesperados en sesión WAL: {wal_errors}"
    finally:
        wal_session.stop()

    (session.config.artifacts / "free.txt").write_text(
        f"libre tras sembrar: rollback={session.free_kb} KB, wal={wal_free_kb} KB\n",
        encoding="utf-8",
    )
