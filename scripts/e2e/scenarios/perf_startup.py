"""Rendimiento de arranque: primer arranque (BD nueva, todas las migraciones) y tres arranques en caliente, más la memoria en reposo."""

import statistics
import time

from e2e import perf

TAGS = {"perf", "smoke"}
PLATFORMS = {"linux"}  # memoria por /proc
PERF = True


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    cold = session.timings[0]
    warm = []
    for _ in range(3):
        session.restart()
        warm.append(session.timings[-1])
    session.app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    time.sleep(3)  # reposo: que terminen las tareas de arranque antes de medir memoria
    metrics = {
        "cold_bridge_s": cold["bridge_s"],
        "cold_ready_s": cold["ready_s"],
        "warm_ready_s": statistics.median(t["ready_s"] for t in warm),
        "idle_memory_mb": session.memory_mb(),
    }
    perf.record(session.app.artifacts, metrics)
