"""Runner de escenarios e2e: una sesión aislada nueva por escenario.

    python -m e2e.runner --list
    python -m e2e.runner --binary <syncify-tauri con feature e2e> [--out DIR] [--tag smoke] [nombre...]

Lo normal es lanzarlo con `tools/e2e.sh`, que compila el binario y corre todo
en un namespace sin red. Cada escenario es un módulo de `e2e/scenarios/` con:

- docstring: qué comprueba (sale en el informe);
- `TAGS`: conjunto de etiquetas (`smoke` entra en CI);
- `seed(session)` opcional: prepara la BD antes del primer arranque;
- `PLATFORMS` opcional (`{"linux"}`): dónde puede correr; fuera se salta;
- `run(session, app)`: los pasos. Un `assert` o `StepFailure` lo hace fallar;
- `KNOWN_ISSUE = "#NNN"` opcional: fallo conocido con issue abierto. Se
  informa como `xfail` sin tumbar la ejecución, y como `xpass` (que sí la
  tumba) cuando empieza a pasar, para que se quite la marca.

Al terminar, cualquier error de consola de la vista web o línea ERROR/panic
del log de la app también lo hace fallar. Los artefactos (capturas, logs,
`terminal.log`, DOM al fallar e instantánea de `debug_snapshot`) quedan en
`<out>/<escenario>/`, y el resumen en `<out>/REPORT.md` y `report.json`.
"""

from __future__ import annotations

import argparse
import importlib
import json
import pkgutil
import re
import subprocess
import sys
import time
import traceback
from dataclasses import asdict, dataclass, field
from pathlib import Path
from types import ModuleType

from . import scenarios as scenarios_pkg
from . import perf, visual_diff
from .client import Skip
from .session import Session, SessionConfig

SCRIPTS = Path(__file__).resolve().parents[1]
# El nivel del evento, no la palabra suelta: un WARN que cita «ERROR:» de pip
# no es un error de la app. Formato de terminal (`<fecha> ERROR destino: …`),
# formato de fichero (`[ERROR]`) y pánicos.
LOG_FAILURE = re.compile(r"^\S+\s+ERROR\s|\[ERROR\]|panicked at")
ANSI = re.compile(r"\x1b\[[0-9;]*m")


@dataclass
class Result:
    name: str
    description: str
    status: str = "pending"
    duration_s: float = 0.0
    error: str | None = None
    console_errors: list[str] = field(default_factory=list)
    log_errors: list[str] = field(default_factory=list)
    screenshots: list[str] = field(default_factory=list)
    artifacts: str = ""
    perf: dict = field(default_factory=dict)


def discover() -> dict[str, ModuleType]:
    found = {}
    for info in pkgutil.iter_modules(scenarios_pkg.__path__):
        if not info.name.startswith("_"):
            found[info.name] = importlib.import_module(f"{scenarios_pkg.__name__}.{info.name}")
    return dict(sorted(found.items()))


def select(all_scenarios: dict[str, ModuleType], names: list[str], tags: list[str]) -> dict[str, ModuleType]:
    unknown = [n for n in names if n not in all_scenarios]
    if unknown:
        raise SystemExit(f"escenarios desconocidos: {', '.join(unknown)}")
    chosen = {n: all_scenarios[n] for n in names} if names else dict(all_scenarios)
    if tags:
        chosen = {n: m for n, m in chosen.items() if set(tags) & set(getattr(m, "TAGS", ()))}
    return chosen


def log_errors(session: Session, allowed: list[str]) -> list[str]:
    patterns = [re.compile(p) for p in allowed]
    lines = []
    sources = [session.terminal_log, *sorted(session.log_dir.glob("**/*.log"))]
    for path in sources:
        if not path.is_file():
            continue
        for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
            line = ANSI.sub("", raw)
            if LOG_FAILURE.search(line) and not any(p.search(line) for p in patterns):
                lines.append(f"{path.name}: {line.strip()}")
    return list(dict.fromkeys(lines))


def capture_failure(session: Session, artifacts: Path, problem: str) -> None:
    if session.app is not None:
        try:
            session.app.screenshot("failure")
            (artifacts / "failure-dom.txt").write_text(session.app.text(), encoding="utf-8")
            (artifacts / "failure-route.txt").write_text(session.app.route(), encoding="utf-8")
        except Exception as exc:  # la app puede estar caída: se deja constancia y se sigue
            (artifacts / "failure-capture-error.txt").write_text(repr(exc), encoding="utf-8")
    subprocess.run(
        [sys.executable, str(SCRIPTS / "debug_snapshot.py"), "--problem", problem,
         "--data-dir", str(session.data_dir), "--log-dir", str(session.log_dir),
         "--since", "1d", "--out", str(artifacts / "snapshot")],
        check=False, capture_output=True, timeout=120,
    )


def run_one(name: str, module: ModuleType, binary: Path, out: Path, size: tuple[int, int]) -> Result:
    artifacts = out / name
    artifacts.mkdir(parents=True, exist_ok=True)
    result = Result(name=name, description=(module.__doc__ or "").strip().splitlines()[0] if module.__doc__ else "",
                    artifacts=str(artifacts))
    session = Session(SessionConfig(binary=binary, artifacts=artifacts, root=artifacts / "sandbox", size=size,
                                    env=dict(getattr(module, "ENV", {})),
                                    audio=bool(getattr(module, "AUDIO", False)),
                                    desktop=bool(getattr(module, "DESKTOP", False)),
                                    data_tmpfs_kb=getattr(module, "DATA_TMPFS_KB", None)))
    started = time.monotonic()
    failure: str | None = None
    skipped: str | None = None
    platforms = getattr(module, "PLATFORMS", None)
    if platforms and not any(sys.platform.startswith(p) for p in platforms):
        result.status, result.error = "skipped", f"solo {', '.join(sorted(platforms))}"
        return result
    try:
        session.prepare()
        seed = getattr(module, "seed", None)
        if seed:
            seed(session)
        app = session.start_unbridged() if getattr(module, "UNBRIDGED", False) else session.start()
        module.run(session, app)
        if session.app is not None:
            result.console_errors = session.app.console_errors()
            ignore = getattr(module, "IGNORED_CONSOLE_ERRORS", None)
            if ignore is not None:
                result.console_errors = [e for e in result.console_errors if not ignore.search(e)]
    except Skip as exc:
        skipped = str(exc)
    except Exception as exc:
        failure = f"{type(exc).__name__}: {exc}"
        (artifacts / "traceback.txt").write_text(traceback.format_exc(), encoding="utf-8")
        capture_failure(session, artifacts, f"e2e {name}: {failure}")
    finally:
        if session.app is not None:
            result.screenshots = [str(p) for p in session.app.screenshots]
        session.stop()
    result.duration_s = round(time.monotonic() - started, 1)
    result.log_errors = log_errors(session, list(getattr(module, "ALLOWED_LOG_ERRORS", [])))
    if failure is None and skipped is None and getattr(module, "PERF", False):
        # Un escenario saltado no midió nada: juzgarlo contra su presupuesto lo daría por fallido.
        metrics = perf.load(artifacts)
        result.perf = metrics
        over = perf.over_budget(name, metrics)
        if over:
            failure = "fuera de presupuesto de rendimiento: " + "; ".join(over)
    if failure is None and result.console_errors:
        failure = f"{len(result.console_errors)} errores en la consola de la vista web"
    if failure is None and result.log_errors:
        failure = f"{len(result.log_errors)} líneas ERROR/panic en el log de la app"
    known = getattr(module, "KNOWN_ISSUE", None)
    if skipped and not failure:
        result.status = "skipped"
        result.error = skipped
    elif known and failure:
        # Fallo conocido con issue abierto: se informa, no tumba la ejecución.
        result.status = "xfail"
        result.error = f"{known}: {failure}"
    elif known:
        # Ya pasa: hay que quitar KNOWN_ISSUE y cerrar el issue.
        result.status = "xpass"
        result.error = f"pasa pese a KNOWN_ISSUE = {known}: quita la marca y cierra el issue"
    else:
        result.status = "failed" if failure else "passed"
        result.error = failure
    if result.status in ("passed", "skipped"):
        # El árbol desechable pesa (BD, caches de WebKit): solo se guarda si falló.
        subprocess.run(["rm", "-rf", str(artifacts / "sandbox")], check=False)
    return result


def write_report(out: Path, results: list[Result]) -> None:
    (out / "report.json").write_text(json.dumps([asdict(r) for r in results], indent=2, ensure_ascii=False),
                                     encoding="utf-8")
    lines = ["# Informe e2e", "", "| Escenario | Estado | Duración | Detalle |", "|---|---|---|---|"]
    for r in results:
        mark = {"passed": "✅", "xfail": "🟡", "skipped": "⏭️"}.get(r.status, "❌")
        lines.append(f"| `{r.name}` | {mark} {r.status} | {r.duration_s} s | {(r.error or r.description).replace('|', '/')} |")
    measured = [r for r in results if r.perf]
    if measured:
        lines += ["", "## Rendimiento", "", "| Escenario | Métrica | Valor |", "|---|---|---|"]
        lines += [f"| `{r.name}` | {k} | {v} |" for r in measured for k, v in sorted(r.perf.items())]
    for r in results:
        if r.status in ("passed", "xfail", "skipped"):
            continue
        lines += ["", f"## {r.name}", "", f"- Error: {r.error}", f"- Artefactos: `{r.artifacts}`"]
        lines += [f"- Consola: {e}" for e in r.console_errors[:20]]
        lines += [f"- Log: {e}" for e in r.log_errors[:20]]
    (out / "REPORT.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("names", nargs="*", help="escenarios a ejecutar (por defecto, todos)")
    parser.add_argument("--binary", type=Path, help="syncify-tauri compilado con --features e2e")
    parser.add_argument("--out", type=Path, default=Path.home() / ".cache/syncify-e2e" / time.strftime("%Y%m%d-%H%M%S"))
    parser.add_argument("--tag", action="append", default=[], help="filtra por etiqueta (repetible)")
    parser.add_argument("--size", default="1600x1000", help="tamaño de la ventana, p. ej. 1280x800")
    parser.add_argument("--list", action="store_true", help="lista los escenarios y sale")
    parser.add_argument("--baseline", type=Path, default=None,
                        help="ejecución anterior con la que comparar capturas (e2e.visual_diff)")
    parser.add_argument("--visual-threshold", type=float, default=0.5, help="%% de píxeles distintos tolerado")
    parser.add_argument("--perf-tolerance", type=float, default=0.3,
                        help="empeoramiento relativo tolerado frente a --baseline (0.3 = 30 %%)")
    args = parser.parse_args(argv)
    # La consola de Windows usa cp1252: sin esto, «→» o «✅» tumban el runner.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")

    chosen = select(discover(), args.names, args.tag)
    if args.list:
        for name, module in chosen.items():
            doc = (module.__doc__ or "").strip().splitlines()
            print(f"{name:28} [{','.join(sorted(getattr(module, 'TAGS', ())))}] {doc[0] if doc else ''}")
        return 0
    if not args.binary or not args.binary.is_file():
        parser.error("--binary debe apuntar al ejecutable compilado con --features e2e")
    width, height = (int(v) for v in args.size.lower().split("x"))
    args.out.mkdir(parents=True, exist_ok=True)
    results = []
    for name, module in chosen.items():
        print(f"→ {name} …", flush=True)
        result = run_one(name, module, args.binary.resolve(), args.out.resolve(), (width, height))
        print(f"  {result.status} en {result.duration_s} s" + (f": {result.error}" if result.error else ""), flush=True)
        results.append(result)
        write_report(args.out, results)
    failed = [r for r in results if r.status not in ("passed", "xfail", "skipped")]
    known = [r for r in results if r.status == "xfail"]
    extra = f" ({len(known)} fallos conocidos con issue)" if known else ""
    print(f"\n{len(results) - len(failed)}/{len(results)} escenarios correctos{extra}. Informe: {args.out / 'REPORT.md'}")
    visual_failed = False
    if args.baseline:
        diffs = visual_diff.diff_runs(args.baseline, args.out, args.out / "visual-diff", args.visual_threshold)
        report = visual_diff.write_report(args.out / "visual-diff", diffs, args.visual_threshold)
        changed = visual_diff.failing(diffs)
        visual_failed = bool(changed)
        print(f"Diff visual: {len(changed)} capturas cambiadas de {len(diffs)}. Informe: {report}")
        regressions, compared = perf.compare(args.baseline, args.out, args.perf_tolerance)
        if compared:
            report = perf.write_report(args.out, regressions, compared, args.perf_tolerance)
            visual_failed = visual_failed or bool(regressions)
            print(f"Rendimiento: {len(regressions)} regresiones de {len(compared)} métricas. Informe: {report}")
    return 1 if failed or visual_failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
