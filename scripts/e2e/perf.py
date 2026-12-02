"""Métricas de rendimiento de los escenarios `perf` y su comprobación.

Cada escenario de rendimiento deja `perf.json` (métrica → valor; menos es
mejor: milisegundos, segundos o MB). Hay dos puertas, las dos deterministas:

- **Presupuestos** (`perf_budgets.json`): un techo absoluto por métrica,
  holgado para que la varianza de una máquina o de un runner de CI no lo
  cruce, pero que una regresión grande (un orden de magnitud, una consulta
  sin índice, un render de 20k filas sin virtualizar) sí. El runner falla el
  escenario que lo supere.
- **Comparación con una ejecución anterior** (`--baseline`): señala cada
  métrica que empeora más de un `tolerance` relativo y además más de un
  mínimo absoluto (para no saltar por ruido en métricas pequeñas). Es la
  pregunta «¿mi cambio hizo más lenta la app?» en la misma máquina.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path

BUDGETS = Path(__file__).with_name("perf_budgets.json")
# Diferencia absoluta mínima para considerar una regresión, por unidad.
MIN_DELTA = {"_ms": 50.0, "_s": 0.25, "_mb": 25.0}


def record(artifacts: Path, metrics: dict[str, float]) -> Path:
    path = artifacts / "perf.json"
    path.write_text(json.dumps(metrics, indent=2, sort_keys=True), encoding="utf-8")
    return path


def load(artifacts: Path) -> dict[str, float]:
    path = artifacts / "perf.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def budgets() -> dict[str, dict[str, float]]:
    return json.loads(BUDGETS.read_text(encoding="utf-8"))


def over_budget(scenario: str, metrics: dict[str, float], table: dict | None = None) -> list[str]:
    table = budgets() if table is None else table
    limits = table.get(scenario, {})
    out = []
    for name, limit in limits.items():
        if name.startswith("_"):
            continue
        if name not in metrics:
            out.append(f"{name}: falta la medida")
        elif metrics[name] > limit:
            out.append(f"{name} = {metrics[name]} > presupuesto {limit}")
    return out


def min_delta(metric: str) -> float:
    for suffix, delta in MIN_DELTA.items():
        if metric.endswith(suffix):
            return delta
    return 0.0


@dataclass
class Change:
    scenario: str
    metric: str
    before: float
    after: float

    @property
    def ratio(self) -> float:
        return self.after / self.before if self.before else float("inf")


def compare(base: Path, current: Path, tolerance: float = 0.3) -> tuple[list[Change], list[Change]]:
    """(regresiones, todas las comparadas) entre dos directorios de ejecución."""
    regressions, compared = [], []
    for perf_file in sorted(current.glob("*/perf.json")):
        scenario = perf_file.parent.name
        before = load(base / scenario)
        after = load(perf_file.parent)
        for metric, value in after.items():
            if metric not in before:
                continue
            change = Change(scenario, metric, before[metric], value)
            compared.append(change)
            if value > before[metric] * (1 + tolerance) and value - before[metric] > min_delta(metric):
                regressions.append(change)
    return regressions, compared


def write_report(out: Path, regressions: list[Change], compared: list[Change], tolerance: float) -> Path:
    lines = [f"# Rendimiento frente a la referencia (tolerancia {int(tolerance * 100)} %)", "",
             "| Escenario | Métrica | Antes | Ahora | Cambio |", "|---|---|---|---|---|"]
    flagged = {(c.scenario, c.metric) for c in regressions}
    for c in compared:
        mark = " ⚠️" if (c.scenario, c.metric) in flagged else ""
        lines.append(f"| `{c.scenario}` | {c.metric} | {c.before} | {c.after} | {c.ratio:.2f}×{mark} |")
    lines += ["", f"{len(regressions)} regresiones de {len(compared)} métricas comparadas."]
    path = out / "PERF.md"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path
