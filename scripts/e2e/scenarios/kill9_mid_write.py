"""Corte brusco (SIGKILL) en mitad de una escritura grande: al reabrir, la BD pasa integrity_check y la operación quedó entera o no quedó.

La escritura es el borrado completo de la biblioteca (`reset_database`, una
transacción BEGIN IMMEDIATE) sobre 20 000 pistas: o siguen todas o no queda
ninguna; nunca un estado a medias.
"""

import sqlite3
import time

from e2e import fixtures

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
TRACKS = 20_000


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, 2_000, 500)


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    wal_path = session.db_path.with_name(session.db_path.name + "-wal")
    wal_before = wal_path.stat().st_size if wal_path.exists() else 0
    # Sin await: el comando sigue en el backend mientras se mata el proceso.
    app.eval("window.__TAURI_INTERNALS__.invoke('reset_database'); return true")
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        wal_now = wal_path.stat().st_size if wal_path.exists() else 0
        if wal_now != wal_before:
            break
        try:
            [(remaining,)] = session.query("SELECT COUNT(*) FROM tracks")
            if remaining == 0:
                break
        except sqlite3.OperationalError:
            # BD bloqueada por BEGIN IMMEDIATE: justo en mitad de la escritura.
            break
        time.sleep(0.02)
    session.kill_app()

    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check tras SIGKILL: {integrity}"
    [(tracks,)] = session.query("SELECT COUNT(*) FROM tracks")
    assert tracks in (0, TRACKS), f"reset a medias: quedan {tracks} de {TRACKS} pistas"

    app = session.launch()
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral tras reabrir")
    [(integrity,)] = session.query("PRAGMA integrity_check")
    assert integrity == "ok", f"integrity_check tras reabrir: {integrity}"
    app.screenshot("reopened")
    (app.artifacts / "outcome.txt").write_text(f"pistas tras el corte: {tracks}\n", encoding="utf-8")
