"""Rendimiento con una biblioteca de 20 000 pistas: abrir Library, llegar al final con scroll, filtrar, y abrir Albums y Artists; memoria tras recorrerlo."""

import json
import time

from e2e import fixtures, perf

TAGS = {"perf", "smoke"}
PLATFORMS = {"linux"}  # memoria por /proc
PERF = True
TRACKS, ALBUMS, ARTISTS = 20_000, 2_000, 500
ROW = ".track-row"
COUNT_JS = "document.body.innerText.replace(/[\\s,.\\u00a0\\u202f]/g, '')"
SCROLLER = ("let el = document.querySelector('" + ROW + "');"
            " while (el && !(el.scrollHeight > el.clientHeight + 10 &&"
            " getComputedStyle(el).overflowY !== 'visible')) el = el.parentElement;")
# El número que encabeza cada fila es su índice en la lista completa (1..N).
LAST_INDEX = ("const rows = [...document.querySelectorAll('" + ROW + "')];"
              " const nums = rows.map(r => parseInt((r.innerText.match(/^\\s*(\\d+)/) || [])[1] || '0', 10));"
              " return Math.max(0, ...nums);")
END_FOOTER = "Showing all"


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, ALBUMS, ARTISTS)


def _at_end(app) -> bool:
    return bool(app.eval(f"return __e2e.norm(document.body.innerText).includes({END_FOOTER!r})"))


def _scroll_to_end(app, timeout: float = 300) -> tuple[int, int]:
    """Baja página a página hasta el final de la lista.

    Cada scroll pegado al fondo pide la página siguiente; se espera a que el
    contenedor crezca (o a que aparezca el aviso de final) en vez de dormir.
    Devuelve (páginas pedidas, mayor índice pintado).
    """
    deadline = time.monotonic() + timeout
    pages, last = 0, 0
    while not _at_end(app):
        height = app.eval(SCROLLER + " el.scrollTop = el.scrollHeight; return el ? el.scrollHeight : 0")
        app.wait_for(
            SCROLLER + f" return el.scrollHeight > {height} || __e2e.norm(document.body.innerText)"
            f".includes({END_FOOTER!r});",
            timeout=30, what="la página siguiente o el final de la lista",
        )
        pages += 1
        last = max(last, app.eval(LAST_INDEX))
        assert time.monotonic() < deadline, (
            f"la lista no llegó al final en {timeout:.0f} s: {pages} páginas, índice {last} de {TRACKS}")
    return pages, max(last, app.eval(LAST_INDEX))


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    metrics = {}
    metrics["library_first_rows_ms"] = app.measure(
        "document.querySelector(\"nav a[href='/library']\").click()",
        f"return document.querySelectorAll('{ROW}').length > 10",
    )
    # El separador de miles depende del locale de WebKit («20,000», «20.000», «20000»): solo dígitos.
    app.wait_for(f"return {COUNT_JS}.includes('{TRACKS}Tracks')", what=f"{TRACKS} Tracks", timeout=30)

    # Scroll hasta el final del contenedor virtual: las filas pintadas cambian
    # (la ventana virtual se mueve) y el contenedor queda abajo del todo.
    first_row = app.eval(f"return document.querySelector('{ROW}').innerText")
    metrics["library_scroll_to_end_ms"] = app.measure(
        SCROLLER + " el.scrollTop = el.scrollHeight;",
        # La ventana virtual se movió. El fondo ya no es fijo: al llegar abajo
        # se pide la página siguiente y el contenedor crece.
        "const first = document.querySelector('" + ROW + "');"
        f" return !!first && first.innerText !== {first_row!r};",
    )
    # Recorrido completo del checklist (recorrido 3): pasar de la pista 100 y
    # llegar al final. Hasta el 2026-12-01 la vista leía `has_more` y el
    # backend manda `hasMore`, y se quedaba en la primera página.
    pages, last = _scroll_to_end(app)
    assert last == TRACKS, f"el final pintó el índice {last}, no {TRACKS} (tras {pages} páginas)"
    assert pages > 1, f"llegar al final no pidió páginas nuevas: {pages}"
    (app.artifacts / "library-journey.json").write_text(
        json.dumps({"tracks": TRACKS, "pages": pages, "last_index": last}, indent=2),
        encoding="utf-8",
    )
    app.screenshot("library-end")

    query = "Track 1999"
    metrics["library_filter_ms"] = app.measure(
        "const i = document.querySelector('input[placeholder^=\"Filter by title\"]');"
        " const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;"
        f" set.call(i, {query!r}); i.dispatchEvent(new Event('input', {{bubbles: true}}));",
        "const rows = [...document.querySelectorAll('" + ROW + "')];"
        f" return rows.length > 0 && rows.length <= 20 && rows.every(r => r.innerText.includes({query!r}))",
    )
    app.screenshot("library-filtered")

    # El filtro viaja a las pestañas compatibles (libraryTabQuery): se vacía antes.
    app.type('input[placeholder^="Filter by title"]', "")
    app.wait_text("Track 00001", timeout=15)
    for tab, total in (("albums", f"{ALBUMS}Albums"), ("artists", f"{ARTISTS}Artists")):
        metrics[f"{tab}_view_ms"] = app.measure(
            f"document.querySelector(\"a[href^='/library/{tab}']\").click()",
            f"const t = document.querySelector('[data-testid=library-{tab}-total]');"
            f" return location.pathname === '/library/{tab}' && !!t"
            f" && t.innerText.replace(/[\\s,.\\u00a0\\u202f]/g, '').includes({total!r})",
        )
        app.screenshot(tab)
    app.settle()
    metrics["memory_after_browse_mb"] = session.memory_mb()
    perf.record(app.artifacts, metrics)
