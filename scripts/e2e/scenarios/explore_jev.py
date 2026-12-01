"""Exploración guiada por Jev (`jev-act`): recorridos con objetivo; el oráculo sigue siendo determinista.

Cada objetivo es un recorrido que el aleatorio rara vez completa. Jev solo
elige la siguiente acción válida; los fallos los detecta el mismo oráculo
(consola, log, caída, cuelgue) y `replay.py` los repite sin Jev. Se salta si
no hay ruta de Jev configurada (`SYNCIFY_JEV_PROVIDER`).
"""

import os

from e2e import audio, explore, fixtures
from e2e.client import Skip

# Lo que el sandbox provoca (sin credenciales, sin red) y los hallazgos ya conocidos.
IGNORED_CONSOLE_ERRORS = explore.ignored_console()
TAGS = {"explore-jev"}
PLATFORMS = {"linux"}  # nocturno en Gallifrey/Linux
STEPS_PER_GOAL = 25
GOALS = [
    "Open an album from the library and start playing it.",
    "Open the lyrics view, select a track and open its lyrics editor.",
    "Open settings and look through every settings section.",
    "Open the metadata view, pick a track and open its metadata editor.",
    "Find the downloads view and inspect the queue filters.",
]


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [{"title": f"Guided {n}", "duration_ms": 3000,
               "path": audio.make_tone_flac(music / f"{n}.flac", 300.0 + 110 * n, 3.0, title=f"Guided {n}")}
              for n in range(1, 6)]
    fixtures.seed_local_library(session.db_path, tracks)


def run(session, app):
    if not os.environ.get("SYNCIFY_JEV_PROVIDER"):
        raise Skip("sin ruta de Jev (SYNCIFY_JEV_PROVIDER)")
    app.dismiss_hints()
    summary = []
    for i, goal in enumerate(GOALS, 1):
        app.goto("/dashboard")
        artifacts = app.artifacts / f"goal-{i}"
        artifacts.mkdir(exist_ok=True)
        chooser = explore.JevChooser(goal)
        outcome = explore.explore(session, app, chooser, STEPS_PER_GOAL, artifacts)
        summary.append(f"{goal} → {len(outcome.steps)} pasos, rutas {sorted(outcome.routes)}, {chooser.calls} llamadas")
        assert not outcome.problem, f"objetivo {i}: {outcome.problem}"
    (app.artifacts / "coverage.txt").write_text("\n".join(summary) + "\n", encoding="utf-8")
