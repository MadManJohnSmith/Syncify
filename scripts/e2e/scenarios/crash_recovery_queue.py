"""Arranque tras un corte con descargas a medias: ninguna fila queda «downloading», el journal se cierra y la recuperación no borra nada fuera del staging."""

import sqlite3
import time
from contextlib import closing

from e2e import audio, fixtures

TAGS = {"smoke", "failures"}
PLATFORMS = {"linux"}  # FLAC sintéticos con ffmpeg del sistema


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [{"title": f"Crash {n}", "duration_ms": 2000,
               "path": audio.make_tone_flac(music / f"{n}.flac", 440.0 * n, 2.0)} for n in (1, 2)]
    ids = fixtures.seed_local_library(session.db_path, tracks)
    session.library_file = tracks[1]["path"]
    with closing(sqlite3.connect(session.db_path)) as conn:
        for track_id, staging in ((ids[0], None), (ids[1], str(session.library_file))):
            # La fila 2 apunta, por un estado corrupto, a un fichero de la biblioteca.
            fixtures.insert(conn, "download_queue", {"track_id": track_id, "status": "downloading",
                                                     "progress_percent": 42.0, "staging_path": staging,
                                                     "started_at": "2026-12-01T10:00:00Z"})
        fixtures.insert(conn, "operation_journal", {"operation_id": "e2e-crash-1", "operation_type": "download",
                                                     "track_id": ids[0], "phase": "transfer",
                                                     "status": "checkpointed"})
        conn.commit()


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    end = time.monotonic() + 20
    while time.monotonic() < end:
        stuck = session.query("SELECT COUNT(*) FROM download_queue WHERE status = 'downloading'")[0][0]
        open_ops = session.query("SELECT COUNT(*) FROM operation_journal WHERE operation_id = 'e2e-crash-1'"
                                 " AND status IN ('started', 'checkpointed', 'persisting', 'recovering')")[0][0]
        if not stuck and not open_ops:
            break
        time.sleep(0.5)
    assert session.library_file.exists(), (
        f"la recuperación borró {session.library_file}, que está fuera del staging")
    assert not stuck, f"{stuck} filas siguen en 'downloading' tras arrancar"
    assert not open_ops, "el journal de la operación interrumpida sigue abierto"
    app.goto("/downloads")
    app.screenshot("downloads-after-recovery")
