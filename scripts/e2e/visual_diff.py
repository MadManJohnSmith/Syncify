"""Diff de píxeles entre dos ejecuciones e2e (antes/después de un cambio).

    python -m e2e.visual_diff <base> <actual> [--threshold 0.5] [--out DIR]

Compara cada PNG de `<actual>/<escenario>/` con el del mismo nombre en `<base>`
usando `compare -metric AE` de ImageMagick (con un `-fuzz` pequeño para el
antialiasing). Escribe una imagen de diferencias por captura cambiada y
`VISUAL.md` con el porcentaje de píxeles distintos. Sale 1 si alguna supera
el umbral (en %). Determinista: no interpreta nada, solo cuenta píxeles.

Las dos ejecuciones deben salir de la misma máquina y del mismo tamaño de
ventana: fuentes y WebKit distintos cambian el antialiasing de todo.
"""

from __future__ import annotations

import argparse
import re
import shutil
import struct
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

_NUMBER = re.compile(r"[0-9.]+(?:e[+-]?\d+)?")


@dataclass
class Diff:
    name: str
    status: str  # same | changed | new | missing | size
    percent: float = 0.0
    diff_image: str | None = None


def png_size(path: Path) -> tuple[int, int]:
    with open(path, "rb") as f:
        header = f.read(24)
    if header[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} no es PNG")
    return struct.unpack(">II", header[16:24])


def compare_tool() -> list[str]:
    if shutil.which("magick"):
        return ["magick", "compare"]
    if shutil.which("compare"):
        return ["compare"]
    raise SystemExit("falta ImageMagick (magick o compare)")


def differing_pixels(tool: list[str], base: Path, current: Path, diff_out: Path, fuzz: str) -> int:
    proc = subprocess.run([*tool, "-metric", "AE", "-fuzz", fuzz, str(base), str(current), str(diff_out)],
                          capture_output=True, text=True)
    if proc.returncode not in (0, 1):
        raise RuntimeError(f"compare falló con {base.name}: {proc.stderr.strip()}")
    match = _NUMBER.search(proc.stderr)
    return int(float(match.group(0))) if match else 0


def screenshots(run_dir: Path) -> dict[str, Path]:
    return {p.relative_to(run_dir).as_posix(): p for p in sorted(run_dir.glob("*/*.png"))
            if "sandbox" not in p.parts and "visual-diff" not in p.parts}


def diff_runs(base: Path, current: Path, out: Path, threshold: float, fuzz: str = "2%") -> list[Diff]:
    tool = compare_tool()
    before, after = screenshots(base), screenshots(current)
    out.mkdir(parents=True, exist_ok=True)
    results = []
    for name in sorted(set(before) | set(after)):
        if name not in before:
            results.append(Diff(name, "new"))
            continue
        if name not in after:
            results.append(Diff(name, "missing"))
            continue
        a, b = before[name], after[name]
        if png_size(a) != png_size(b):
            results.append(Diff(name, "size"))
            continue
        width, height = png_size(a)
        diff_image = out / name.replace("/", "__")
        pixels = differing_pixels(tool, a, b, diff_image, fuzz)
        percent = 100.0 * pixels / (width * height)
        if percent > threshold:
            results.append(Diff(name, "changed", round(percent, 3), str(diff_image)))
        else:
            diff_image.unlink(missing_ok=True)
            results.append(Diff(name, "same", round(percent, 3)))
    return results


def write_report(out: Path, results: list[Diff], threshold: float) -> Path:
    lines = [f"# Diff visual (umbral {threshold} %)", "", "| Captura | Estado | Píxeles distintos |", "|---|---|---|"]
    for r in results:
        if r.status != "same":
            lines.append(f"| `{r.name}` | {r.status} | {r.percent} % |")
    same = sum(r.status == "same" for r in results)
    lines += ["", f"{same}/{len(results)} capturas iguales."]
    report = out / "VISUAL.md"
    report.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return report


def failing(results: list[Diff]) -> list[Diff]:
    return [r for r in results if r.status in ("changed", "missing", "size")]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("--threshold", type=float, default=0.5, help="%% de píxeles distintos tolerado")
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args(argv)
    out = args.out or args.current / "visual-diff"
    results = diff_runs(args.base, args.current, out, args.threshold)
    report = write_report(out, results, args.threshold)
    bad = failing(results)
    print(f"{len(results) - len(bad)}/{len(results)} capturas sin cambios por encima de {args.threshold} %. Informe: {report}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
