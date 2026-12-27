#!/usr/bin/env python3
"""Puerta de publicación: el único lugar donde se decide si un tag puede existir.

Existe para cerrar un fallo real de proceso: los workflows de build eran
independientes entre sí y sin gating, así que cualquiera podía pulsar
`create_release` y crear el tag/publicar un release sin que existiera CI verde
para ese commit. Esta puerta hace esa comprobación de forma explícita y falla
de forma ruidosa en lugar de dejar que action-gh-release cree el tag.

Los jobs `gate` de build-linux.yml y build-windows.yml invocan este script en
un único paso (`python3 scripts/ci/release_gate.py ...`), y también se puede
ejecutar en local con `gh` autenticado: probar un cambio de la puerta cuesta
0 minutos de runner. Es un paso `run:` normal, no un reusable workflow:
invocar un reusable desde un workflow_dispatch no arranca (el run moría en
startup_failure antes del primer paso; comprobado sustituyendo la puerta por
un reusable mínimo de un solo `run: echo ok` y viendo que el fallo se
repetía).

Tres reglas, evaluadas en este orden (la primera que falla detiene la puerta):

  1. El tag tiene forma vX.Y.Z.
  2. El SHA que se va a publicar tiene todos los check runs requeridos de `main`
     completados con conclusión `success` (los 6 contextos de matriz de `ci.yml`
     y los 2 de `e2e.yml`), consultados vía `gh api .../check-runs --paginate`.
     Solo cuenta el último intento completado en `success` para cada contexto;
     un fallo, un check en curso, un contexto ausente o un error de `gh api`
     detienen la puerta.
  3. El tag no existe todavía, o existe apuntando EXACTAMENTE al mismo SHA.
     Nunca se mueve un tag existente, ni se borra. Para tags anotados se
     consulta la línea peeled (`refs/tags/TAG^{}`): un tag anotado en el
     mismo SHA se permite, en otro SHA se rechaza. Cualquier fallo de
     `git ls-remote` falla cerrado y detiene la puerta.

CLI:

    python3 scripts/ci/release_gate.py --tag v0.2.1 --sha <commit> [--repo owner/name]

`--repo` por defecto sale de `GITHUB_REPOSITORY` (definido en cualquier job de
Actions). El token llega por el entorno (`GH_TOKEN`; en Actions el paso lo
fija a `github.token`). Exit 0 aprueba; exit 1 rechaza emitiendo mensajes
`::error::` con el diagnóstico completo: cada contexto requerido ausente, en
curso o no aprobado, la pista de paths-ignore para commits solo-de-docs y el
comando `gh workflow run` que relanza los workflows bajo demanda. Cualquier
otro código de salida es un error de uso, no un veredicto.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys

TAG_PATTERN = re.compile(r"^v[0-9]+\.[0-9]+\.[0-9]+$")
CI_WORKFLOW = "ci.yml"
E2E_WORKFLOW = "e2e.yml"

# Contextos requeridos por la protección de `main` (6 de ci.yml + 2 de e2e.yml).
# Se verifican contra la API de check-runs sin depender del endpoint de
# branch protection (que exige permisos de administración).
REQUIRED_CHECK_CONTEXTS: tuple[str, ...] = (
    "Rust (src-tauri · check · test · clippy · fmt) (ubuntu-latest)",
    "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)",
    "Frontend (ui · vue-tsc · vitest) (ubuntu-latest)",
    "Frontend (ui · vue-tsc · vitest) (windows-latest)",
    "Python (bridges · tests unitarios) (ubuntu-latest)",
    "Python (bridges · tests unitarios) (windows-latest)",
    "E2E (Linux · Xvfb · sin red)",
    "E2E (Windows · WebView2)",
)


def emit_error(message: str) -> None:
    """Emit an annotation visible as an error in the Actions run log."""
    print(f"::error::{message}", flush=True)


def _run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, capture_output=True, text=True)


def check_tag_format(tag: str) -> bool:
    """Rule 1: the tag must have the vX.Y.Z form."""
    if not TAG_PATTERN.match(tag):
        emit_error(f"El tag '{tag}' no tiene la forma vX.Y.Z. No se publica nada.")
        return False
    print(f"Formato del tag correcto: {tag}", flush=True)
    return True


def _parse_paginated_check_runs(raw_output: str) -> list[dict[str, object]] | None:
    """Parse one or more JSON pages emitted by `gh api .../check-runs --paginate`."""
    decoder = json.JSONDecoder()
    idx = 0
    length = len(raw_output)
    runs: list[dict[str, object]] = []
    parsed_any = False

    while idx < length:
        while idx < length and raw_output[idx].isspace():
            idx += 1
        if idx >= length:
            break
        try:
            payload, next_idx = decoder.raw_decode(raw_output, idx)
        except json.JSONDecodeError:
            return None
        parsed_any = True
        idx = next_idx

        if not isinstance(payload, dict):
            return None
        page_runs = payload.get("check_runs")
        if not isinstance(page_runs, list):
            return None
        for item in page_runs:
            if not isinstance(item, dict):
                return None
            runs.append(item)

    if not parsed_any:
        return None
    return runs


def _fetch_check_runs(repo: str, sha: str) -> list[dict[str, object]] | None:
    """All check runs for the exact SHA via GitHub API, or None on error."""
    proc = _run([
        "gh", "api",
        f"repos/{repo}/commits/{sha}/check-runs",
        "--paginate",
    ])
    if proc.returncode != 0:
        emit_error(
            f"gh api no pudo consultar los check runs de {sha} en {repo} "
            f"(salida {proc.returncode}): {proc.stderr.strip()}"
        )
        return None

    runs = _parse_paginated_check_runs(proc.stdout)
    if runs is None:
        emit_error(
            f"Respuesta JSON invalida de gh api al consultar los check runs de {sha} en {repo}."
        )
        return None
    return runs


def _check_run_sort_key(run: dict[str, object], index: int) -> tuple[int, str, str, int]:
    """Deterministic ordering key to pick the latest attempt for a check context."""
    run_id = run.get("id")
    id_val = run_id if isinstance(run_id, int) and not isinstance(run_id, bool) else -1
    started = run.get("started_at")
    started_val = started if isinstance(started, str) else ""
    completed = run.get("completed_at")
    completed_val = completed if isinstance(completed, str) else ""
    return (id_val, started_val, completed_val, index)


def _latest_check_runs_by_name(
    runs: list[dict[str, object]],
) -> dict[str, dict[str, object]]:
    """Select the latest check run for each context name deterministically."""
    latest: dict[str, tuple[tuple[int, str, str, int], dict[str, object]]] = {}
    for index, run in enumerate(runs):
        name = run.get("name")
        if not isinstance(name, str) or not name:
            continue
        key = _check_run_sort_key(run, index)
        existing = latest.get(name)
        if existing is None or key > existing[0]:
            latest[name] = (key, run)
    return {name: entry[1] for name, entry in latest.items()}


def _current_ref(fallback: str) -> str:
    """Branch to suggest when relaunching CI; the SHA itself if there is no clone."""
    proc = _run(["git", "rev-parse", "--abbrev-ref", "HEAD"])
    if proc.returncode == 0:
        ref = proc.stdout.strip()
        if ref and ref != "HEAD":
            return ref
    return fallback


def check_ci_green(repo: str, sha: str) -> bool:
    """Rule 2: every required main check context has a completed `success` check run."""
    print(f"Verificando check runs requeridos para el commit {sha}", flush=True)
    runs = _fetch_check_runs(repo, sha)
    if runs is None:
        return False

    latest_by_name = _latest_check_runs_by_name(runs)
    problems: list[str] = []
    any_missing = False

    for context in REQUIRED_CHECK_CONTEXTS:
        run = latest_by_name.get(context)
        if run is None:
            any_missing = True
            problems.append(f"{context}: ausente (sin check run registrado)")
            continue
        status = run.get("status")
        conclusion = run.get("conclusion")
        if status != "completed":
            problems.append(f"{context}: no completado (status={status})")
        elif conclusion != "success":
            problems.append(
                f"{context}: no aprobado (status={status}, conclusion={conclusion})"
            )

    if problems:
        emit_error(f"Los checks requeridos de {sha} no estan todos en verde:")
        for problem in problems:
            emit_error(f"  - {problem}")
        if any_missing:
            ref = _current_ref(sha)
            emit_error(
                "Si el commit solo toca .md o docs/, CI no se dispara por paths-ignore "
                "(o una rama de carril omitio las patas de Windows)."
            )
            emit_error("Lanza los workflows requeridos bajo demanda antes de publicar:")
            emit_error(f"  gh workflow run {CI_WORKFLOW} --ref {ref}")
            emit_error(f"  gh workflow run {E2E_WORKFLOW} --ref {ref}")
        return False

    print(
        f"Todos los checks requeridos ({len(REQUIRED_CHECK_CONTEXTS)}/{len(REQUIRED_CHECK_CONTEXTS)}) "
        f"en verde para {sha}",
        flush=True,
    )
    return True


def _ls_remote(repo: str, pattern: str) -> list[str] | None:
    """First field of every `git ls-remote` line for the pattern, or None on failure.

    Falla cerrado: cualquier codigo de salida distinto de cero emite ::error::
    y devuelve None para bloquear la publicacion.
    """
    proc = _run(["git", "ls-remote", "--tags", f"https://github.com/{repo}", pattern])
    if proc.returncode != 0:
        emit_error(
            f"git ls-remote fallo para {pattern} en {repo} "
            f"(salida {proc.returncode}): {proc.stderr.strip()}"
        )
        return None
    return [line.split()[0] for line in proc.stdout.splitlines() if line.split()]


def check_tag_not_moved(repo: str, tag: str, sha: str) -> bool:
    """Rule 3: the tag does not exist yet, or points exactly to this SHA."""
    remote_shas = _ls_remote(repo, f"refs/tags/{tag}")
    if remote_shas is None:
        return False
    if not remote_shas:
        print(f"El tag {tag} no existe todavia. Se creara apuntando a {sha}.", flush=True)
        return True

    # peeled: para tags anotados hay una segunda linea refs/tags/TAG^{}
    peeled_shas = _ls_remote(repo, f"refs/tags/{tag}^{{}}")
    if peeled_shas is None:
        return False
    resolved = peeled_shas[0] if peeled_shas else remote_shas[0]

    if resolved != sha:
        emit_error(f"El tag {tag} ya existe y apunta a {resolved}, no a {sha}.")
        emit_error("No se mueve un tag existente. Publica una version nueva.")
        return False

    print(f"El tag {tag} ya existe y apunta al mismo commit {sha}.", flush=True)
    return True


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Puerta de publicación: formato vX.Y.Z -> CI verde para el SHA exacto "
            "-> tag no movible. Exit 0 aprueba, exit 1 rechaza con ::error::."
        ),
    )
    parser.add_argument("--tag", required=True, help="Tag candidato (debe ser vX.Y.Z)")
    parser.add_argument("--sha", required=True, help="Commit exacto que se va a publicar")
    parser.add_argument(
        "--repo",
        default=os.environ.get("GITHUB_REPOSITORY"),
        help="owner/name (por defecto, GITHUB_REPOSITORY)",
    )
    args = parser.parse_args(argv)
    if not args.repo:
        parser.error("--repo no indicado y GITHUB_REPOSITORY no esta definido")

    approved = (
        check_tag_format(args.tag)
        and check_ci_green(args.repo, args.sha)
        and check_tag_not_moved(args.repo, args.tag, args.sha)
    )
    if approved:
        print(
            f"Puerta de publicación aprobada: commit {args.sha}, tag {args.tag}.",
            flush=True,
        )
    return 0 if approved else 1


if __name__ == "__main__":
    sys.exit(main())
