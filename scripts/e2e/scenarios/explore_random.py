"""Exploración aleatoria con semilla: 150 acciones válidas sobre una biblioteca pequeña sin errores de consola, ERROR en el log, caídas ni cuelgues.

La semilla sale de `SYNCIFY_EXPLORE_SEED` (por defecto, la fecha: cada noche
explora otro camino y el mismo día repite el mismo). Ante un fallo deja
`trace.json` y `replay.py`, que repite la traza sin azar.
"""

import os
import time

from e2e import audio, explore, fixtures

# Lo que el sandbox provoca (sin credenciales, sin red) y los hallazgos ya conocidos.
IGNORED_CONSOLE_ERRORS = explore.ignored_console()
TAGS = {"explore"}
PLATFORMS = {"linux"}  # nocturno en Gallifrey/Linux
STEPS = 150
DEFAULT_DETERMINISTIC_SEED = 20261227


def resolve_seed(env=None) -> int:
    """Resuelve la semilla: fija en push/PR para evitar fallos por fecha, rotativa en nocturnos."""
    source = os.environ if env is None else env
    override = source.get("SYNCIFY_EXPLORE_SEED")
    if override:
        return int(override)
    if source.get("GITHUB_EVENT_NAME") in ("push", "pull_request"):
        return DEFAULT_DETERMINISTIC_SEED
    return int(time.strftime("%Y%m%d"))


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [{"title": f"Explore {n}", "duration_ms": 3000,
               "path": audio.make_tone_flac(music / f"{n}.flac", 300.0 + 110 * n, 3.0, title=f"Explore {n}")}
              for n in range(1, 6)]
    fixtures.seed_local_library(session.db_path, tracks)


def run(session, app):
    seed_value = resolve_seed()
    app.dismiss_hints()
    outcome = explore.explore(session, app, explore.RandomChooser(seed_value), STEPS, app.artifacts)
    (app.artifacts / "coverage.txt").write_text(
        f"semilla {seed_value}: {len(outcome.steps)} pasos, {len(outcome.routes)} rutas, "
        f"{len(outcome.actions)} acciones distintas, conocidos {outcome.known_hits}\n", encoding="utf-8")
    assert not outcome.problem, f"semilla {seed_value}: {outcome.problem}"
