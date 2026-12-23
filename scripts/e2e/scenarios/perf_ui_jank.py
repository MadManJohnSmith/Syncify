"""Tirones con descargas activas (#753): trabajo del hilo de la vista por los avisos de progreso y coste por paso de scroll en Downloads y Ajustes.

La app corre en la ruta de pintado por CPU (sin composición acelerada, la misma
que decide la sonda en el equipo del reporte). Con la cola pausada se siembran
tres filas «downloading» y se emiten desde la vista web los avisos
`syncify:download_progress` al ritmo del backend (4 por segundo y descarga):
pasan por Tauri y llegan a todos los oyentes, como en una descarga real.

PERF: deja perf.json (menos es mejor).
- `*_lag_ms_per_s`: milisegundos por segundo que un temporizador de 10 ms llega
  tarde (lo que tarda en atenderse una pulsación).
- `*_frame_p90_ms`: hueco entre fotogramas (p90).
- `scroll_*_ms`: mediana por paso de scroll de 120 px, hasta el fotograma
  siguiente pintado.
"""

from contextlib import closing
import sqlite3

from e2e import fixtures, perf

TAGS = {"perf"}
PLATFORMS = {"linux"}  # ruta de pintado por CPU de WebKitGTK
PERF = True

TRACKS = 30_000
COMPLETED = 100
FAILED = 25
QUEUED = 300
ACTIVE = 3

# Duración de cada sonda y separación entre avisos: 3 descargas × 4 Hz.
PROBE_MS = 6000
EVENT_EVERY_MS = 83

PROBE = """
  const [durationMs, everyMs, ids] = [%d, %d, %s];
  const lags = [], gaps = [];
  let stop = false;
  const ticker = (async () => {
    while (!stop) {
      const t = performance.now();
      await new Promise((r) => setTimeout(r, 10));
      lags.push(Math.max(0, performance.now() - t - 10));
    }
  })();
  let last = performance.now();
  requestAnimationFrame(function frame() {
    const now = performance.now();
    gaps.push(now - last); last = now;
    if (!stop) requestAnimationFrame(frame);
  });
  const t0 = performance.now();
  let n = 0, sent = 0;
  while (performance.now() - t0 < durationMs) {
    if (ids.length) {
      const id = ids[n %% ids.length];
      const percent = 5 + ((n / ids.length) %% 90);
      await window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {
        event: 'syncify:download_progress',
        payload: {
          queue_id: id, track_id: 0, title: '', artist: '', status: 'downloading',
          progress_percent: percent, percent, bytes_downloaded: Math.round(percent * 262144),
          total_bytes: 26214400, instant_kbps: 2048 + (n %% 7), average_kbps: 2048,
          phase: 'downloading', message: null, terminal: false,
        },
      });
      sent += 1;
    }
    n += 1;
    await new Promise((r) => setTimeout(r, everyMs));
  }
  stop = true;
  await ticker;
  const total = performance.now() - t0;
  const p = (list, q) => [...list].sort((a, b) => a - b)[Math.floor((list.length - 1) * q)] ?? 0;
  return {
    sent,
    lag_per_s: lags.reduce((a, b) => a + b, 0) / (total / 1000),
    lag_max: Math.max(...lags),
    frame_p90: p(gaps, 0.9),
    frame_max: Math.max(...gaps),
    fps: gaps.length / (total / 1000),
  };
"""

# Contenedor desplazable más alto de la vista actual.
SCROLL = """
  const el = [...document.querySelectorAll('#page-content *')]
    .filter((d) => d.scrollHeight > d.clientHeight + 40 && /(auto|scroll)/.test(getComputedStyle(d).overflowY))
    .sort((a, b) => b.clientHeight * b.clientWidth - a.clientHeight * a.clientWidth)[0];
  if (!el) return null;
  const steps = [];
  const next = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)));
  let direction = 1;
  el.scrollTop = 0; await next(); await next();
  for (let i = 0; i < 60; i += 1) {
    const max = el.scrollHeight - el.clientHeight;
    if (el.scrollTop >= max - 1) direction = -1;
    if (el.scrollTop <= 0) direction = 1;
    const t = performance.now();
    el.scrollTop += 120 * direction;
    await next(); await next();
    steps.push(performance.now() - t);
  }
  el.scrollTop = 0;
  steps.sort((a, b) => a - b);
  return { median: steps[30], p90: steps[54] };
"""


def seed(session):
    fixtures.seed_bulk_library(session.db_path, TRACKS, 1500, 400)


def _seed_queue(session) -> list[int]:
    with closing(sqlite3.connect(session.db_path, timeout=30)) as conn:
        tracks = [row[0] for row in conn.execute("SELECT id FROM tracks ORDER BY id LIMIT ?",
                                                 (COMPLETED + FAILED + QUEUED + ACTIVE,))]
        rows = []
        plan = (["complete"] * COMPLETED + ["failed"] * FAILED
                + ["downloading"] * ACTIVE + ["queued"] * QUEUED)
        for i, (track_id, status) in enumerate(zip(tracks, plan)):
            rows.append({"track_id": track_id, "status": status, "position": i,
                         "progress_percent": 100.0 if status == "complete" else 0.0,
                         "total_bytes": 26214400 if status != "queued" else None,
                         "error_message": "e2e: source not reachable" if status == "failed" else None,
                         "completed_at": "2026-12-02T10:00:00Z" if status in ("complete", "failed") else None})
        fixtures._bulk(conn, "download_queue", rows)
        for j in range(5):
            fixtures.insert(conn, "download_jobs", {"kind": "selection", "label": f"E2E job {j}",
                                                    "status": "completed", "requested_count": 25,
                                                    "completed_count": 20, "failed_count": 5})
        conn.commit()
        return [row[0] for row in conn.execute(
            "SELECT id FROM download_queue WHERE status = 'downloading' ORDER BY id")]


def _probe(app, ids, label, metrics, detail):
    result = app.eval(PROBE % (PROBE_MS, EVENT_EVERY_MS, ids), timeout=PROBE_MS / 1000 + 30)
    metrics[f"{label}_lag_ms_per_s"] = round(result["lag_per_s"], 1)
    metrics[f"{label}_frame_p90_ms"] = round(result["frame_p90"], 1)
    detail[label] = result


def _scroll(app, label, metrics, detail):
    result = app.eval(SCROLL, timeout=90)
    assert result is not None, f"{label}: la vista no tiene contenedor con scroll"
    metrics[f"scroll_{label}_ms"] = round(result["median"], 1)
    detail[f"scroll_{label}"] = result


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    app.eval("await window.__TAURI_INTERNALS__.invoke('pause_worker')")
    ids = _seed_queue(session)
    metrics, detail = {}, {}
    detail["render_lite"] = app.eval("return document.documentElement.classList.contains('render-lite')")

    app.goto("/downloads")
    app.wait_for("return document.querySelectorAll('.queue-row').length > 10",
                 timeout=30, what="el historial de Downloads")
    app.settle(1.0)
    _probe(app, [], "downloads_idle", metrics, detail)
    _probe(app, ids, "downloads_progress", metrics, detail)
    _scroll(app, "downloads", metrics, detail)
    app.screenshot("downloads")

    # Los mismos avisos mirando otra pantalla: lo que paga el resto de la app.
    app.goto("/settings")
    app.click(text="Backup & Restore")
    app.wait_text("Export Library Backup", timeout=30)
    app.settle(1.5)
    _probe(app, [], "settings_idle", metrics, detail)
    _probe(app, ids, "settings_progress", metrics, detail)
    _scroll(app, "settings_backup", metrics, detail)
    app.screenshot("settings-backup")

    import json
    (app.artifacts / "jank.json").write_text(json.dumps(detail, indent=2), encoding="utf-8")
    perf.record(app.artifacts, metrics)
