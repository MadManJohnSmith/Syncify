"""Q-14 (#266) y L-21: durante la importación, una recarga con Library al fondo conserva las filas, no deja la lista encerrada y sigue cargando.

Siembra una biblioteca grande, baja al fondo de la primera página (con la
segunda ya cargada), inserta pistas como hace la importación y emite
`library-updated`, el evento que dispara la recarga con debounce. Después exige
que el contenedor tenga sitio para seguir bajando y que ese scroll pinte filas
más allá de la primera página.
"""

import json
import sqlite3
from contextlib import closing

from e2e import fixtures

TAGS = {"smoke"}
PLATFORMS = {"linux"}  # BD sembrada y escrituras WAL desde fuera de la app
TRACKS, ALBUMS, ARTISTS = 6_000, 600, 200
IMPORTED = 100
ROW_HEIGHT = 56
ROW = ".track-row"
SCROLLER = ("let el = document.querySelector('" + ROW + "');"
            " while (el && !(el.scrollHeight > el.clientHeight + 10 &&"
            " getComputedStyle(el).overflowY !== 'visible')) el = el.parentElement;")


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, ALBUMS, ARTISTS)


def _state(app):
    """Medidas del contenedor virtual y de la ventana pintada."""
    return app.eval(SCROLLER + """
      const rows = [...document.querySelectorAll('.track-row')];
      const ids = rows.map(r => Number(r.dataset.trackId));
      return {
        rows: rows.length,
        first: ids.length ? Math.min(...ids) : null,
        scrollTop: el ? Math.round(el.scrollTop) : null,
        scrollHeight: el ? el.scrollHeight : null,
        clientHeight: el ? el.clientHeight : null,
        room: el ? el.scrollHeight - el.scrollTop - el.clientHeight : null,
      };""")


def _scroll_to_bottom(app):
    app.eval(SCROLLER + " el.scrollTop = el.scrollHeight; return true")


def _push_event(app, name):
    """Emite un evento de la app desde la vista web, como el backend."""
    return app.eval(f"""
      if (!window.__TAURI_INTERNALS__) throw new Error('sin __TAURI_INTERNALS__');
      await window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {{ event: {name!r}, payload: {{}} }});
      return true;""")


def _insert_tracks(session, first_id, count):
    """Inserta pistas y sus pertenencias mientras la app vive (como la importación)."""
    with closing(sqlite3.connect(session.db_path, timeout=15)) as conn:
        conn.execute("PRAGMA busy_timeout = 15000")
        account = conn.execute("SELECT id FROM accounts LIMIT 1").fetchone()[0]
        for index in range(count):
            track_id = first_id + index
            fixtures.insert(conn, "tracks", {
                "id": track_id, "title": f"Imported {index:05d}", "track_number": 1,
                "duration_ms": 180_000, "created_at": "2026-02-01T00:00:00Z",
            })
            fixtures.insert(conn, "library_entries", {
                "account_id": account, "track_id": track_id, "added_at": "2026-02-01T00:00:00Z",
            })
        conn.commit()


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    app.click(selector="nav a[href='/library']")
    app.wait_route("/library")
    app.wait_for(f"return document.querySelectorAll('{ROW}').length > 10", what="primeras filas de Library")
    app.settle()

    # Fondo físico de la primera página: el evento de scroll pide la siguiente.
    _scroll_to_bottom(app)
    app.wait_for(SCROLLER + f" return el.scrollHeight >= 200 * {ROW_HEIGHT}", timeout=10,
                 what="segunda página cargada")
    before = _state(app)

    # La importación añade pistas nuevas (las de fecha más reciente van primero)
    # y avisa con el mismo evento que usa la app al terminar un sync.
    _insert_tracks(session, TRACKS + 1000, IMPORTED)
    _push_event(app, "library-updated")

    # L-21: un refresco (350 ms de debounce + consulta) conserva las filas que
    # ya estaban y la posición: ni vuelve a la primera página ni salta arriba.
    app.settle(2.5)
    after = _state(app)
    app.screenshot("after-reload")
    assert after["scrollHeight"] >= before["scrollHeight"], (
        f"la recarga quitó filas ya cargadas: antes={before} después={after}")
    assert abs(after["scrollTop"] - before["scrollTop"]) <= 2 * ROW_HEIGHT, (
        f"la recarga movió la lista: antes={before} después={after}")
    # Las pistas importadas (las más recientes) están arriba de la lista.
    app.wait_for(SCROLLER + " el.scrollTop = 0; el.dispatchEvent(new Event('scroll')); return true",
                 what="volver arriba")
    app.wait_for(f"const row = document.querySelector('{ROW}');"
                 f" return !!row && Number(row.dataset.trackId) > {TRACKS}",
                 timeout=10, what="pistas importadas arriba de la lista")

    # Invariante del fallo: con el contenedor pegado al fondo no queda ningún
    # scroll que emitir, así que `maybeLoadMore` no vuelve a pedir páginas.
    assert after["room"] > 0, (
        "la recarga dejó la lista encerrada en la primera página: "
        f"sin sitio para bajar (room={after['room']}) antes={before} después={after}")
    # La ventana pintada sigue cubriendo el viewport (no queda un hueco vacío).
    assert after["rows"] * ROW_HEIGHT >= after["clientHeight"], (
        f"la recarga pintó demasiado pocas filas: {after}")

    # Y se puede seguir avanzando: bajar al fondo pide la página siguiente.
    _scroll_to_bottom(app)
    app.wait_for(SCROLLER + f" el.scrollTop = el.scrollHeight; return el.scrollHeight >= 300 * {ROW_HEIGHT}", timeout=15,
                 what="más filas al seguir bajando")
    app.settle()
    app.screenshot("after-advance")
    (app.artifacts / "rows-during-reload.json").write_text(
        json.dumps({"before": before, "after_reload": after, "after_advance": _state(app)}, indent=2),
        encoding="utf-8")
