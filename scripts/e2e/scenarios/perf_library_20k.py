"""Rendimiento con una biblioteca de 20 000 pistas: abrir Library, llegar al final con scroll, filtrar, y abrir Albums y Artists; memoria tras recorrerlo."""

import time

from e2e import fixtures, perf

TAGS = {"perf", "smoke"}
PLATFORMS = {"linux"}  # memoria por /proc
PERF = True
TRACKS, ALBUMS, ARTISTS = 20_000, 2_000, 500
ROW = ".track-row"
COUNT_JS = "document.body.innerText.replace(/[\\s,.\\u00a0\\u202f]/g, '')"


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, ALBUMS, ARTISTS)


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
    scroller = ("let el = document.querySelector('" + ROW + "');"
                " while (el && !(el.scrollHeight > el.clientHeight + 10 &&"
                " getComputedStyle(el).overflowY !== 'visible')) el = el.parentElement;")
    first_row = app.eval(f"return document.querySelector('{ROW}').innerText")
    metrics["library_scroll_to_end_ms"] = app.measure(
        scroller + " el.scrollTop = el.scrollHeight;",
        "const first = document.querySelector('" + ROW + "');"
        f" if (!first || first.innerText === {first_row!r}) return false;"
        " " + scroller + " return el.scrollTop + el.clientHeight >= el.scrollHeight - 5;",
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
    time.sleep(2)
    metrics["memory_after_browse_mb"] = session.memory_mb()
    perf.record(app.artifacts, metrics)
