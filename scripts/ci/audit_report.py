#!/usr/bin/env python3
"""Informe del audit semanal de dependencias (#259).

`.github/workflows/audit.yml` ejecuta `pip-audit`, `npm audit` y `cargo audit`
con salida JSON y delega aqui lo que una expresion de workflow no puede probar:
leer los tres formatos, decidir que es CRITICO y componer UN cuerpo de issue
agrupado.

Politica (decision cerrada 2026-12-04 en #259):
  - Solo una vulnerabilidad critica hace fallar el workflow.
  - Las no criticas no bloquean nada: van a un unico issue `post-beta` por
    semana (el workflow lo abre o lo actualiza con este cuerpo).

Severidad por herramienta:
  - npm audit trae `severity` (info/low/moderate/high/critical).
  - cargo audit trae el vector CVSS v3 del aviso; la puntuacion base se calcula
    aqui (>= 9.0 es critica). Sin vector, o con otra version de CVSS: desconocida.
  - pip-audit no trae severidad. Con `--osv` se consulta OSV (GHSA o CVSS v3);
    si no se puede determinar queda `unknown` y cuenta como no critica, visible
    en el informe. Un `unknown` nunca tumba el job: tumbarlo sin dato seria ruido.

Contrato del CLI (stdout: `critical=N` y `noncritical=M`, tambien en
$GITHUB_OUTPUT si existe):

    audit_report.py --week 2026-W50 --out body.md \
        [--npm ui=ui-audit.json ...] [--pip pip.json] [--cargo cargo.json] [--osv]

Sale 2 si una entrada falta o no se puede leer: una herramienta que no corrio no
es un audit limpio.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from collections.abc import Callable

_CI_DIR = str(Path(__file__).resolve().parent)
if _CI_DIR not in sys.path:
    sys.path.insert(0, _CI_DIR)

from _gh_helpers import emit_github_output

SEVERITY_ORDER = ("critical", "high", "moderate", "low", "unknown")
CRITICAL = "critical"


@dataclass(frozen=True)
class Finding:
    tool: str
    scope: str
    package: str
    version: str
    advisory: str
    title: str
    severity: str
    fix: str = ""


# --- CVSS v3 -----------------------------------------------------------------

_AV = {"N": 0.85, "A": 0.62, "L": 0.55, "P": 0.2}
_AC = {"L": 0.77, "H": 0.44}
_UI = {"N": 0.85, "R": 0.62}
_CIA = {"H": 0.56, "L": 0.22, "N": 0.0}


def _roundup(value: float) -> float:
    scaled = round(value * 100000)
    if scaled % 10000 == 0:
        return scaled / 100000.0
    return (math.floor(scaled / 10000) + 1) / 10.0


def cvss3_base_score(vector: str) -> float | None:
    """Puntuacion base CVSS v3.x de un vector `CVSS:3.1/AV:N/...`; None si no es v3."""
    if not vector.startswith(("CVSS:3.0/", "CVSS:3.1/")):
        return None
    try:
        metrics = dict(part.split(":", 1) for part in vector.split("/")[1:])
        changed = metrics["S"] == "C"
        privileges = {"N": 0.85, "L": 0.68 if changed else 0.62, "H": 0.5 if changed else 0.27}
        iss = 1 - (1 - _CIA[metrics["C"]]) * (1 - _CIA[metrics["I"]]) * (1 - _CIA[metrics["A"]])
        impact = (
            7.52 * (iss - 0.029) - 3.25 * (iss - 0.02) ** 15 if changed else 6.42 * iss
        )
        exploitability = (
            8.22 * _AV[metrics["AV"]] * _AC[metrics["AC"]] * privileges[metrics["PR"]] * _UI[metrics["UI"]]
        )
    except (KeyError, ValueError):
        return None
    if impact <= 0:
        return 0.0
    total = impact + exploitability
    return _roundup(min((1.08 if changed else 1.0) * total, 10.0))


def severity_from_score(score: float | None) -> str:
    if score is None:
        return "unknown"
    if score >= 9.0:
        return "critical"
    if score >= 7.0:
        return "high"
    if score >= 4.0:
        return "moderate"
    if score > 0:
        return "low"
    return "unknown"


def severity_from_cvss_vector(vector: str | None) -> str:
    return severity_from_score(cvss3_base_score(vector)) if vector else "unknown"


# --- Lectores ----------------------------------------------------------------


def parse_npm(scope: str, data: dict) -> list[Finding]:
    if "error" in data:
        raise ValueError(f"npm audit ({scope}) devolvio un error: {data['error']}")
    findings = []
    for name, entry in sorted(data.get("vulnerabilities", {}).items()):
        severity = entry.get("severity", "unknown")
        severity = "moderate" if severity == "info" else severity
        via = [item for item in entry.get("via", []) if isinstance(item, dict)]
        title = via[0].get("title", "") if via else "dependencia transitiva afectada"
        advisory = via[0].get("url", "") if via else ""
        fix = entry.get("fixAvailable")
        findings.append(
            Finding(
                tool="npm audit",
                scope=scope,
                package=name,
                version=entry.get("range", ""),
                advisory=advisory,
                title=title,
                severity=severity if severity in SEVERITY_ORDER else "unknown",
                fix="si (npm audit fix)" if fix else "sin arreglo automatico",
            )
        )
    return findings


def parse_cargo(data: dict) -> list[Finding]:
    findings = []
    for item in data.get("vulnerabilities", {}).get("list", []):
        advisory = item.get("advisory", {})
        package = item.get("package", {})
        patched = item.get("versions", {}).get("patched", [])
        findings.append(
            Finding(
                tool="cargo audit",
                scope="Cargo.lock",
                package=package.get("name", advisory.get("package", "?")),
                version=package.get("version", ""),
                advisory=advisory.get("id", ""),
                title=advisory.get("title", ""),
                severity=severity_from_cvss_vector(advisory.get("cvss")),
                fix=", ".join(patched) if patched else "sin version parcheada",
            )
        )
    return findings


def osv_severity(record: dict) -> str:
    """Severidad de un registro OSV: GHSA (`database_specific.severity`) o CVSS v3."""
    label = str(record.get("database_specific", {}).get("severity", "")).lower()
    if label in ("critical", "high", "moderate", "low"):
        return label
    for entry in record.get("severity", []):
        if entry.get("type") == "CVSS_V3":
            result = severity_from_cvss_vector(entry.get("score"))
            if result != "unknown":
                return result
    return "unknown"


def fetch_osv(vuln_id: str) -> dict | None:
    request = urllib.request.Request(f"https://api.osv.dev/v1/vulns/{vuln_id}")
    try:
        with urllib.request.urlopen(request, timeout=20) as response:  # noqa: S310 - URL fija
            return json.load(response)
    except OSError:
        return None


def parse_pip(data: dict, lookup: Callable[[str], dict | None] | None = None) -> list[Finding]:
    findings = []
    for dep in data.get("dependencies", []):
        for vuln in dep.get("vulns", []):
            severity = "unknown"
            if lookup is not None:
                for candidate in [vuln.get("id", ""), *vuln.get("aliases", [])]:
                    record = lookup(candidate) if candidate else None
                    severity = osv_severity(record) if record else "unknown"
                    if severity != "unknown":
                        break
            fixes = vuln.get("fix_versions", [])
            findings.append(
                Finding(
                    tool="pip-audit",
                    scope="scripts/requirements.txt",
                    package=dep.get("name", "?"),
                    version=dep.get("version", ""),
                    advisory=vuln.get("id", ""),
                    title=(vuln.get("description") or "").strip().split("\n")[0][:160],
                    severity=severity,
                    fix=", ".join(fixes) if fixes else "sin version parcheada",
                )
            )
    return findings


# --- Informe -----------------------------------------------------------------


def split_findings(findings: list[Finding]) -> tuple[list[Finding], list[Finding]]:
    critical = [f for f in findings if f.severity == CRITICAL]
    return critical, [f for f in findings if f.severity != CRITICAL]


def issue_title(week: str) -> str:
    return f"Audit semanal de dependencias {week}"


def render_body(week: str, findings: list[Finding]) -> str:
    critical, noncritical = split_findings(findings)
    lines = [
        f"Audit semanal de dependencias, semana {week} (`.github/workflows/audit.yml`, #259).",
        "",
        "Un solo issue por semana: la corrida siguiente de la misma semana lo reescribe. "
        "Las no criticas no bloquean PRs; una critica hace fallar el workflow.",
        "",
        f"- Criticas: **{len(critical)}**",
        f"- No criticas: **{len(noncritical)}**",
        "",
    ]
    for tool in ("pip-audit", "npm audit", "cargo audit"):
        subset = [f for f in findings if f.tool == tool]
        lines.append(f"### {tool} ({len(subset)})")
        if not subset:
            lines += ["", "Sin hallazgos.", ""]
            continue
        lines += ["", "| Severidad | Paquete | Version | Aviso | Detalle | Arreglo |", "|---|---|---|---|---|---|"]
        ordered = sorted(subset, key=lambda f: (SEVERITY_ORDER.index(f.severity), f.scope, f.package, f.advisory))
        for f in ordered:
            label = "CRITICA" if f.severity == CRITICAL else f.severity
            cells = [label, f"`{f.package}` ({f.scope})", f"`{f.version}`" if f.version else "", f.advisory, f.title, f.fix]
            lines.append("| " + " | ".join(c.replace("|", "\\|") for c in cells) + " |")
        lines.append("")
    lines.append(
        "Severidad `unknown`: la herramienta no la publica y no se pudo deducir; "
        "cuenta como no critica pero conviene mirarla."
    )
    return "\n".join(lines) + "\n"


# --- CLI ---------------------------------------------------------------------


def _load_json(path: str) -> dict:
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ValueError(f"no puedo leer {path}: {error}") from error


def collect(npm: list[str], pip: str | None, cargo: str | None, osv: bool) -> list[Finding]:
    findings: list[Finding] = []
    for spec in npm:
        scope, _, path = spec.partition("=")
        findings += parse_npm(scope, _load_json(path))
    if pip:
        findings += parse_pip(_load_json(pip), fetch_osv if osv else None)
    if cargo:
        findings += parse_cargo(_load_json(cargo))
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--week", required=True, help="clave ISO de semana, p. ej. 2026-W50")
    parser.add_argument("--out", required=True, help="fichero donde escribir el cuerpo del issue")
    parser.add_argument("--npm", action="append", default=[], metavar="SCOPE=JSON")
    parser.add_argument("--pip", metavar="JSON")
    parser.add_argument("--cargo", metavar="JSON")
    parser.add_argument("--osv", action="store_true", help="consultar OSV para la severidad de pip-audit")
    args = parser.parse_args(argv)
    try:
        findings = collect(args.npm, args.pip, args.cargo, args.osv)
    except ValueError as error:
        print(f"audit_report: {error}", file=sys.stderr)
        return 2
    critical, noncritical = split_findings(findings)
    Path(args.out).write_text(render_body(args.week, findings), encoding="utf-8")
    emit_github_output("critical", str(len(critical)))
    emit_github_output("noncritical", str(len(noncritical)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
