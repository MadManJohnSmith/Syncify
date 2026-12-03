"""Coste de Downloads en reposo con una cola grande de historial (#601).

Siembra una cola con miles de filas completadas y fallidas y ninguna descarga
activa ni pendiente (el worker arranca al abrir la app y consumiría lo
`queued`: sin red, cada fila falla y ensucia el reposo), y mide sobre la app
real lo que nota quien abre la vista:

- hueco máximo entre frames en reposo: si el hilo principal trabaja sin
  interacción, los frames se alargan (comparado con Library sobre la misma BD);
- nodos DOM en reposo: la ventana virtual de la cola y las secciones acotadas
  del historial deben mantener el árbol plano aunque la cola crezca;
- abrir la vista (el coste que se dispara al releer la cola entera) y
  cambiar de pestaña del filtro;
- una búsqueda dentro de lo cargado;
- scroll del historial completado y de la página.

PERF: deja perf.json (menos es mejor); presupuestos en perf_budgets.json.
"""

from contextlib import closing
import sqlite3

from e2e import fixtures, perf

TAGS = {"perf", "smoke"}
PLATFORMS = {"linux"}  # eval y captura del puente
PERF = True

# Tamaño del historial del propietario según el reporte del issue: miles de
# filas completadas/fallidas y ninguna descarga activa.
TRACKS = 40_000     # biblioteca de la misma BD: Library con tamaño similar
COMPLETED = 32_000
FAILED = 6_000

COMPLETED_ROW = ".completed-item"
COMPLETED_SCROLLER = ("[...document.querySelectorAll('.completed-section div')]"
                      ".find(d => d.scrollHeight > d.clientHeight + 10"
                      " && getComputedStyle(d).overflowY !== 'visible')")
PAGE_SCROLLER = ("[...document.querySelectorAll('.downloads-page div')]"
                 ".find(d => d.scrollHeight > d.clientHeight + 400"
                 " && getComputedStyle(d).overflowY === 'auto')")

# Sonda de reposo: 1,5 s sin interacción, hueco máximo entre frames. En una
# vista sana es un frame lento como mucho; con trabajo continuo se dispara.
FRAME_GAPS = """
  return await new Promise((resolve) => {
    const t0 = performance.now();
    const gaps = []; let last = t0;
    function tick() {
      const now = performance.now();
      gaps.push(now - last); last = now;
      if (now - t0 < 1500) requestAnimationFrame(tick); else resolve(Math.max(...gaps));
    }
    requestAnimationFrame(tick);
  });"""


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, 800, 200)
    with closing(sqlite3.connect(session.db_path)) as conn:
        track_ids = [row[0] for row in conn.execute("SELECT id FROM tracks ORDER BY id")]
        assert len(track_ids) >= COMPLETED + FAILED
        # Misma forma en todas las filas: `_bulk` construye el INSERT desde la
        # primera y `executemany` exige columnas homogéneas.
        rows = []
        for i, track_id in enumerate(track_ids):
            if i < COMPLETED:
                rows.append({"track_id": track_id, "status": "complete", "progress_percent": 100.0,
                             "total_bytes": 25 * 1024 * 1024, "bytes_downloaded": 25 * 1024 * 1024,
                             "retry_count": 0, "error_message": None,
                             "completed_at": f"2026-12-02T10:00:{i % 60:02d}Z"})
            elif i < COMPLETED + FAILED:
                rows.append({"track_id": track_id, "status": "failed", "progress_percent": 0.0,
                             "total_bytes": None, "bytes_downloaded": 0,
                             "retry_count": 2, "error_message": "e2e: source not reachable",
                             "completed_at": f"2026-12-02T11:00:{i % 60:02d}Z"})
        # Sin target_*: la vista resuelve título y artista con el JOIN de la
        # cola, el camino real del historial.
        fixtures._bulk(conn, "download_queue", [{**row, "position": i} for i, row in enumerate(rows)])
        conn.commit()
    counts = dict(session.query("SELECT status, COUNT(*) FROM download_queue GROUP BY status"))
    assert counts.get("complete") == COMPLETED and counts.get("failed") == FAILED


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    metrics = {}

    # Abrir la vista: monta, lee activos/en cola más la ventana de historial.
    metrics["downloads_open_ms"] = app.measure(
        "document.querySelector(\"nav a[href='/downloads']\").click()",
        f"return document.querySelectorAll('{COMPLETED_ROW}').length > 10",
    )
    app.settle(0.8)
    metrics["downloads_dom_nodes"] = app.eval("return document.querySelectorAll('*').length")
    metrics["downloads_idle_max_frame_gap_ms"] = app.eval(FRAME_GAPS)
    app.screenshot("downloads-idle")

    # Comparación: Library sobre la misma BD (8k pistas) — apertura, árbol y
    # la misma sonda de reposo en la máquina y la sesión actuales.
    metrics["library_open_ms"] = app.measure(
        "document.querySelector(\"nav a[href='/library']\").click()",
        "return document.querySelectorAll('.track-row').length > 10",
    )
    app.settle(0.8)
    metrics["library_dom_nodes"] = app.eval("return document.querySelectorAll('*').length")
    metrics["library_idle_max_frame_gap_ms"] = app.eval(FRAME_GAPS)
    app.goto("/downloads")

    # Una tecla de búsqueda recorre la cola cargada (activos/en cola completos
    # e historial en ventana): «Track 00123» está dentro de la ventana inicial.
    metrics["downloads_search_ms"] = app.measure(
        "const i = document.querySelector('input[placeholder^=\"Filter queue\"]');"
        " const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;"
        " set.call(i, 'Track 00123'); i.dispatchEvent(new Event('input', {bubbles: true}));",
        f"const rows = [...document.querySelectorAll('{COMPLETED_ROW}')];"
        " return rows.length > 0 && rows.length <= 3"
        " && rows.every(r => r.innerText.includes('Track 00123'))",
    )

    # Volver al estado sin filtro antes de medir scrolls.
    app.type('input[placeholder^="Filter queue"]', "")
    app.wait_text("Track 00001", timeout=30)

    # Scroll del historial completado (lista acotada, contenedor propio).
    metrics["downloads_completed_scroll_ms"] = app.measure(
        f"const el = {COMPLETED_SCROLLER}; if (!el) throw new Error('sin scroll en completadas');"
        " el.scrollTop = el.scrollHeight;",
        f"const el = {COMPLETED_SCROLLER};"
        " return el.scrollTop + el.clientHeight >= el.scrollHeight - 5",
    )

    # Scroll de la página entera (contenedor principal de la vista).
    metrics["downloads_page_scroll_ms"] = app.measure(
        f"const el = {PAGE_SCROLLER}; if (!el) throw new Error('sin scroll de página');"
        " el.scrollTop = el.scrollHeight;",
        f"const el = {PAGE_SCROLLER};"
        " return el.scrollTop + el.clientHeight >= el.scrollHeight - 5",
    )

    # Clic en la pestaña Completed: se desmontan activa, cola y fallidas.
    metrics["downloads_tab_switch_ms"] = app.measure(
        "__e2e.click({text: 'Completed'})",
        "return !document.querySelector('.active-downloads') && !!document.querySelector('.completed-section')",
    )
    app.screenshot("downloads-completed-tab")

    perf.record(app.artifacts, metrics)
