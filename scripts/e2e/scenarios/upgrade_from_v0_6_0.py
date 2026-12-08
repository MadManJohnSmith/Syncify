"""Upgrade real de una BD de v0.6.0 con biblioteca: migra hasta el último esquema sin perder filas."""

import re
import sqlite3
import sys
from contextlib import closing

from e2e import fixtures

TAGS = {"smoke", "upgrade"}
FROM_REF = "v0.6.0"
TITLES = ["Upgrade Probe One", "Upgrade Probe Two", "Upgrade Probe Three"]
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def _migration_notice(session):
    """Aviso que el arranque deja al aplicar migraciones pendientes: el
    contrato es que anuncie cuántas aplicó, no que se quede mudo. Acepta el
    formato de consola (`pending=37`) y el de fichero (`"pending":37`)."""
    sources = [session.terminal_log, *sorted(session.log_dir.glob("**/*.log"))]
    text = "\n".join(ANSI.sub("", path.read_text(encoding="utf-8", errors="replace"))
                     for path in sources if path.is_file())
    return re.search(r"Pending migrations applied before opening the window.*?(?:pending=|\"pending\":)(\d+)", text)


def seed(session):
    fixtures.build_db(session.db_path, FROM_REF)
    with closing(sqlite3.connect(session.db_path)) as conn:
        artist = fixtures.insert(conn, "artists", {"name": "E2E Fixture Artist"})
        album = fixtures.insert(conn, "albums", {"title": "E2E Fixture Album"})
        fixtures.insert(conn, "album_artists", {"album_id": album, "artist_id": artist})
        # Cuenta sin credenciales: la pertenencia a su biblioteca es lo que hace
        # visible la pista en Library (sync_quarantine::live_track_sql).
        account = fixtures.insert(conn, "accounts", {"service_id": 1, "display_name": "E2E Fixture",
                                                     "email": "e2e@example.invalid"})
        for n, title in enumerate(TITLES, 1):
            track = fixtures.insert(conn, "tracks", {"title": title, "album_id": album, "track_number": n,
                                                      "duration_ms": 180_000, "isrc": f"QZE2E000000{n}"})
            fixtures.insert(conn, "track_artists", {"track_id": track, "artist_id": artist, "role": "primary"})
            # Una fuente en Spotify: es lo que mete la pista en library_items.
            fixtures.insert(conn, "track_sources", {"track_id": track, "service_id": 1,
                                                     "service_track_id": f"e2e-upgrade-{n}"})
            fixtures.insert(conn, "library_entries", {"account_id": account, "track_id": track})
        conn.commit()


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    [(version,)] = session.query("SELECT MAX(version) FROM _sqlx_migrations")
    titles = [r[0] for r in session.query("SELECT title FROM tracks ORDER BY id")]
    assert version == fixtures.latest_version(), f"esquema en {version}, esperado {fixtures.latest_version()}"
    assert titles == TITLES, f"pistas tras el upgrade: {titles}"
    if sys.platform.startswith("linux"):
        # El aviso de migración se pinta antes de la ventana de Tauri (solo
        # Linux): que el arranque lo registre con un recuento es la prueba
        # offline de que migra avisando en vez de quedarse mudo.
        notice = _migration_notice(session)
        assert notice, "el arranque migró sin dejar el aviso «Pending migrations applied before opening the window»"
        assert int(notice.group(1)) > 0, f"el aviso llegó con pending={notice.group(1)}"
    app.click(selector="nav a[href='/library']")
    app.wait_route("/library")
    app.wait_text(TITLES[0], timeout=20)
    app.screenshot("library-after-upgrade")
