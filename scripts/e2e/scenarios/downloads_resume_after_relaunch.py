"""Cerrar con descargas a medias y reabrir: la cola vuelve a un estado coherente, sin perder ni duplicar filas y sin tocar los estados terminales."""

import sqlite3
import time
from contextlib import closing

from e2e import fixtures

TAGS = {"smoke", "failures"}

# La cuenta del fixture no tiene credenciales a propósito: las tres filas
# recuperadas se reintentan y terminan en `failed` porque la cuenta pide
# autenticación. Es el desenlace esperado, no un fallo de la recuperación.
ALLOWED_LOG_ERRORS = [r"RequiresAuth: Qobuz account authentication required"]

# Estados que la recuperación no debe tocar (ADR-0022).
TERMINAL = {"failed", "cancelled", "complete"}


def _queue(conn, track_id, status, started_at=None, next_attempt_at=None):
    fixtures.insert(conn, "download_queue", {
        "track_id": track_id,
        "status": status,
        "started_at": started_at,
        "next_attempt_at": next_attempt_at,
    })


def seed(session):
    fixtures.build_db(session.db_path)
    with closing(sqlite3.connect(session.db_path)) as conn:
        # Cuenta sin credenciales: evita el onboarding de «conecta una cuenta»,
        # que redirige a /accounts y tapa la navegación normal.
        fixtures.insert(conn, "accounts", {"service_id": 1, "display_name": "E2E Fixture",
                                           "email": "e2e-recovery@example.invalid"})
        tracks = [fixtures.insert(conn, "tracks", {"title": f"Recovery {n}"}) for n in range(1, 6)]
        # Tres descargas que quedaron en vuelo al cerrar la sesión anterior.
        # `started_at` reciente: una fila de hace más de una hora la sanea el
        # barrido de descargas colgadas antes de llegar a la recuperación.
        for track_id in tracks[:3]:
            _queue(conn, track_id, "downloading")
        conn.execute("UPDATE download_queue SET started_at = CURRENT_TIMESTAMP WHERE status = 'downloading'")
        # Un fallo programado con backoff lejano: la recuperación no lo reabre.
        _queue(conn, tracks[3], "failed", next_attempt_at="2035-01-01 00:00:00")
        # Una cancelación del usuario: sigue cancelada.
        _queue(conn, tracks[4], "cancelled")
        conn.commit()
        session.seeded_tracks = tracks


def _snapshot(session):
    return session.query("SELECT id, track_id, status FROM download_queue ORDER BY id")


def _wait_coherent(session, label, timeout=60):
    """Espera a que se cumpla el invariante entero (condición, no un sleep fijo):
    ninguna fila en 'downloading', ni perdida ni duplicada, y los estados
    terminales intactos. Devuelve en cuanto el estado es coherente."""
    end = time.monotonic() + timeout
    rows = []
    while time.monotonic() < end:
        rows = _snapshot(session)
        track_ids = [r[1] for r in rows]
        status = {r[1]: r[2] for r in rows}
        coherent = (
            sorted(track_ids) == sorted(session.seeded_tracks)
            and status.get(session.seeded_tracks[3]) == "failed"
            and status.get(session.seeded_tracks[4]) == "cancelled"
            and all(v != "downloading" for v in status.values())
            and set(status.values()) <= TERMINAL | {"queued"}
        )
        if coherent:
            return
        time.sleep(0.5)
    raise AssertionError(f"{label}: la cola no quedó coherente: {rows}")


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    _wait_coherent(session, "primer arranque")
    app.goto("/downloads")
    app.screenshot("downloads-after-recovery")

    code = session.quit_app()
    assert code == 0, f"la app salió con código {code}"

    app = session.launch()
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral tras reabrir")
    _wait_coherent(session, "tras reabrir")
