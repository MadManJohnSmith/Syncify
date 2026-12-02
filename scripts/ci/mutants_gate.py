"""Puerta de mutation testing (cargo-mutants) para los crates de dominio.

    python3 scripts/ci/mutants_gate.py <dir> [<dir> …] [--report OUT.md] [--raise-floors]

Cada `<dir>` es la salida de `cargo mutants -p <crate> --output <dir>`. La
puntuación de un crate es caught / (caught + missed): los timeouts y los
unviable no cuentan, igual que en el informe de cargo-mutants.

`scripts/ci/mutants_baseline.json` guarda un suelo por crate que solo sube. Se
adoptó (2026-12-01) un punto por debajo de lo medido: un mutante que en un
runner lento cae en timeout deja de contar y mueve la puntuación unas décimas.
Con el suelo:
- puntuación por debajo del suelo → sale 1 (los tests dejaron de cazar
  mutantes que antes cazaban, o entró código nuevo sin tests);
- puntuación por encima → el informe lo dice y `--raise-floors` sube el suelo.

El informe lista los mutantes que sobreviven por fichero: es la lista de tests
que faltan.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter
from pathlib import Path

BASELINE = Path(__file__).with_name("mutants_baseline.json")


def read_run(directory: Path) -> tuple[str, dict, list[dict]]:
    outcomes = directory / "mutants.out" / "outcomes.json"
    if not outcomes.exists():
        outcomes = directory / "outcomes.json"
    data = json.loads(outcomes.read_text(encoding="utf-8"))
    missed = []
    package = None
    for item in data["outcomes"]:
        mutant = (item.get("scenario") or {}).get("Mutant") if isinstance(item.get("scenario"), dict) else None
        if not mutant:
            continue
        package = package or mutant["package"]
        if item["summary"] == "MissedMutant":
            missed.append({"file": mutant["file"], "line": mutant["span"]["start"]["line"],
                           "function": (mutant.get("function") or {}).get("function_name", ""),
                           "replacement": mutant.get("replacement", ""), "genre": mutant.get("genre", "")})
    if package is None:
        raise SystemExit(f"{outcomes}: sin mutantes")
    return package, data, missed


def score(data: dict) -> float:
    tested = data["caught"] + data["missed"]
    if not tested:
        # Todo inviable o en timeout: no se midió nada, y un 100 % pasaría cualquier suelo.
        raise SystemExit("ningún mutante puntuable (todos inviables o en timeout): ejecución no válida")
    return round(100.0 * data["caught"] / tested, 1)


def evaluate(runs: list[tuple[str, dict, list[dict]]], floors: dict[str, float]) -> tuple[list[str], list[str]]:
    below, above = [], []
    for package, data, _ in runs:
        value, floor = score(data), floors.get(package)
        if floor is None:
            above.append(f"{package}: sin suelo todavía ({value} %)")
        elif value < floor:
            below.append(f"{package}: {value} % < suelo {floor} %")
        elif value > floor:
            above.append(f"{package}: {value} % > suelo {floor} %")
    return below, above


def report(runs, below, above) -> str:
    lines = ["# Mutation testing (cargo-mutants)", "",
             "| Crate | Mutantes | Cazados | Sobreviven | Timeout | Inviables | Puntuación |",
             "|---|---|---|---|---|---|---|"]
    for package, data, _ in runs:
        lines.append(f"| `{package}` | {data['total_mutants']} | {data['caught']} | {data['missed']} | "
                     f"{data['timeout']} | {data['unviable']} | {score(data)} % |")
    if below:
        lines += ["", "## Por debajo del suelo", ""] + [f"- {b}" for b in below]
    if above:
        lines += ["", "## Mejoras (sube el suelo con `--raise-floors`)", ""] + [f"- {a}" for a in above]
    for package, _, missed in runs:
        if not missed:
            continue
        lines += ["", f"## Sobreviven en `{package}` (tests que faltan)", ""]
        for file, count in Counter(m["file"] for m in missed).most_common():
            lines.append(f"- `{file}`: {count}")
        lines += ["", "<details><summary>Lista completa</summary>", ""]
        lines += [f"- `{m['file']}:{m['line']}` {m['function']}: {m['replacement'] or m['genre']}" for m in missed]
        lines += ["", "</details>"]
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dirs", nargs="+", type=Path)
    parser.add_argument("--report", type=Path, default=None)
    parser.add_argument("--raise-floors", action="store_true", help="sube los suelos a lo medido (nunca los baja)")
    args = parser.parse_args(argv)
    runs = [read_run(d) for d in args.dirs]
    floors = json.loads(BASELINE.read_text(encoding="utf-8")) if BASELINE.exists() else {}
    below, above = evaluate(runs, floors)
    text = report(runs, below, above)
    if args.report:
        args.report.write_text(text, encoding="utf-8")
    if args.raise_floors:
        for package, data, _ in runs:
            floors[package] = max(floors.get(package, 0.0), score(data))
        BASELINE.write_text(json.dumps(dict(sorted(floors.items())), indent=2) + "\n", encoding="utf-8")
    for package, data, _ in runs:
        print(f"{package}: {score(data)} % ({data['caught']} cazados, {data['missed']} sobreviven)")
    if below:
        print("Por debajo del suelo:\n" + "\n".join(below), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
