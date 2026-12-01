"""Corte brusco (SIGKILL) en mitad de una escritura grande: al reabrir, la BD pasa integrity_check y la operación quedó entera o no quedó.

La escritura es el borrado completo de la biblioteca (`reset_database`, una
transacción BEGIN IMMEDIATE) sobre 20 000 pistas: o siguen todas o no queda
ninguna; nunca un estado a medias.
"""

import time

from e2e import fixtures

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
TRACKS = 20_000


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, 2_000, 500)


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    # Sin await: el comando sigue en el backend mientras se mata el proceso.
    app.eval("window.__TAURI_INTERNALS__.invoke('reset_database'); return true")
    time.sleep(0.15)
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
