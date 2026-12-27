"""BD bloqueada por otro proceso al arrancar (BEGIN EXCLUSIVE durante 8 s): la app espera o avisa, no se cae, y al liberarse funciona."""

import sqlite3
import threading
import time

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
HOLD_S = 8.0


def seed(session):
    from e2e import fixtures
    fixtures.build_db(session.db_path)
    session.lock_released = threading.Event()
    lock_acquired = threading.Event()

    def hold():
        conn = sqlite3.connect(session.db_path, isolation_level=None, check_same_thread=False)
        conn.execute("PRAGMA journal_mode = WAL")
        conn.execute("BEGIN EXCLUSIVE")
        lock_acquired.set()
        time.sleep(HOLD_S)
        conn.execute("ROLLBACK")
        conn.close()
        session.lock_released.set()

    threading.Thread(target=hold, daemon=True).start()
    assert lock_acquired.wait(10.0), "el hilo de bloqueo no adquirió BEGIN EXCLUSIVE"


def run(session, app):
    assert session.lock_released.wait(HOLD_S + 5), "el bloqueo de prueba no se liberó"
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    app.goto("/library")
    app.goto("/settings")
    assert session.app_running(), "la app terminó"
    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", integrity
    (app.artifacts / "timings.txt").write_text(f"{session.timings}\n", encoding="utf-8")
