"""Accesibilidad con axe-core y su trinquete.

`run_axe(app)` inyecta axe-core (devDependency de ui, versión fijada en
ui/package-lock.json) en la vista web y devuelve {regla: nodos afectados} con
las reglas WCAG 2.x A/AA. `a11y_baseline.json` guarda, por vista, lo que había
cuando se adoptó la puerta: es un techo que solo baja. Una regla nueva o más
nodos que el techo hacen fallar el escenario; menos nodos se señalan para
bajar el techo con

    python -m e2e.a11y --lower-baseline <directorio de la ejecución>

que nunca sube una cifra.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
AXE = REPO / "ui/node_modules/axe-core/axe.min.js"
BASELINE = Path(__file__).with_name("a11y_baseline.json")
TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]
OVERLAY_TAGS = ["wcag22aa"]


def run_axe(app, context: str | None = None, tags: list[str] | None = None) -> dict[str, dict]:
    if not app.eval("return !!window.axe"):
        if not AXE.is_file():
            raise RuntimeError(f"falta {AXE}: npm --prefix ui ci")
        app.eval(AXE.read_text(encoding="utf-8") + "\nreturn !!window.axe", timeout=60)
    target = f"document.querySelector({json.dumps(context)}) || document" if context else "document"
    run_tags = TAGS if tags is None else tags
    result = app.eval(
        f"const r = await axe.run({target}, {{runOnly: {{type: 'tag', values: " + json.dumps(run_tags) + "},"
        " resultTypes: ['violations']});"
        # Se cuentan elementos distintos, no nodos: N filas iguales de una lista
        # (Logs, cola) son un solo defecto. Sin esto la cifra seguía al contenido.
        " const kind = n => n.target.join(' ').replace(/:nth-(child|of-type)\\(\\d+\\)/g, '');"
        " return r.violations.map(v => ({id: v.id, impact: v.impact, help: v.help,"
        " nodes: new Set(v.nodes.map(kind)).size, sample: v.nodes.slice(0, 3).map(n => n.target.join(' '))}))",
        timeout=120,
    )
    return {v["id"]: v for v in result}


def load_baseline() -> dict[str, dict[str, int]]:
    return json.loads(BASELINE.read_text(encoding="utf-8")) if BASELINE.exists() else {}


def check(view: str, found: dict[str, dict], baseline: dict) -> tuple[list[str], list[str]]:
    """(empeoramientos, mejoras) de una vista frente al techo."""
    ceiling = baseline.get(view, {})
    worse, better = [], []
    for rule, info in sorted(found.items()):
        limit = ceiling.get(rule, 0)
        if info["nodes"] > limit:
            worse.append(f"{view}: {rule} ({info['impact']}) {info['nodes']} nodos > techo {limit}: {info['help']}"
                         f" — p. ej. {', '.join(info['sample'])}")
        elif info["nodes"] < limit:
            better.append(f"{view}: {rule} {limit} → {info['nodes']}")
    for rule, limit in sorted(ceiling.items()):
        if rule not in found and limit:
            better.append(f"{view}: {rule} {limit} → 0")
    return worse, better


def lower_baseline(run_dir: Path) -> int:
    report = json.loads((run_dir / "accessibility_views" / "a11y.json").read_text(encoding="utf-8"))
    baseline = load_baseline()
    changed = 0
    for view, rules in baseline.items():
        if view not in report:
            continue  # vista no medida en esta ejecución: su techo no se toca
        found = {r: v["nodes"] for r, v in report[view].items()}
        for rule, limit in list(rules.items()):
            new = min(limit, found.get(rule, 0))
            if new != limit:
                rules[rule] = new
                changed += 1
        baseline[view] = {r: n for r, n in rules.items() if n}
    BASELINE.write_text(json.dumps(baseline, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"{changed} cifras bajadas en {BASELINE}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--lower-baseline", type=Path, metavar="RUN_DIR")
    args = parser.parse_args(argv)
    if args.lower_baseline:
        return lower_baseline(args.lower_baseline)
    parser.print_help()
    return 0


if __name__ == "__main__":
    sys.exit(main())
