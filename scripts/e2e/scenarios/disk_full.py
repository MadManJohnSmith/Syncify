"""Disco lleno en la carpeta de datos: la app arranca o avisa sin caerse, y la BD no queda corrupta.

La carpeta de datos es un tmpfs de 4 MB; tras sembrar la BD se rellena hasta
no dejar sitio. Luego se usan vistas que escriben (ajustes, biblioteca).
"""

import os

from e2e import fixtures

TAGS = {"failures"}
PLATFORMS = {"linux"}  # tmpfs en un namespace de montaje
KNOWN_ISSUE = "#559"
DATA_TMPFS_KB = 4096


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


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral", timeout=30)
    for href in ("/settings", "/library", "/accounts"):
        app.goto(href)
    app.screenshot("disk-full")
    assert session.app_running(), "la app terminó con el disco lleno"
    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check con el disco lleno: {integrity}"
    (app.artifacts / "free.txt").write_text(f"libre tras sembrar: {session.free_kb} KB\n", encoding="utf-8")
