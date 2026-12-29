#!/usr/bin/env python3
"""Podador aislado de generaciones antiguas y cachés huérfanas/PR en Actions.

Los workflows de `main` generan nuevas claves de caché cuando cambian
`Cargo.lock`, `requirements.txt`, `dependency_manager.py`,
`install_native_deps.sh` o `package-lock.json`, pero GitHub Actions no borra
las generaciones previas hasta que el almacenamiento del repositorio alcanza el
tope de 10 GiB y empieza a expulsar entradas por LRU (incluidas las cachés de
release).

Este script consulta las cachés de Actions del repositorio vía `gh api` y:
1. Para las familias activas en `refs/heads/main` (`v0-rust-*`, `pip-v2-*`,
   `extbin-v1-*`, `apt-v1-*`, `node-cache-*`), agrupa por prefijo lógico y
   conserva únicamente las `N` entradas más recientes por prefijo (por defecto
   `1`), borrando las anteriores.
2. Elimina prefijos legados huérfanos en `refs/heads/main` (`pip-v1-*`,
   `apt-v1-mutants-*`, y `setup-python-*` en cuanto existe `pip-v2-*` para el
   mismo OS; mientras no existe, poda generaciones antiguas de `setup-python-*`
   por prefijo lógico).
3. Elimina cachés residuales de pull requests (`refs/pull/*`).

CLI:

    python3 scripts/ci/prune_rust_caches.py [--repo owner/name] [--ref refs/heads/main] [--keep 1] [--dry-run]

`--repo` por defecto sale de `GITHUB_REPOSITORY`. El token llega por `GH_TOKEN`
(en `.github/workflows/cache-prune.yml` el job aislado concede `actions: write`
únicamente a este paso). Exit 0 si la poda terminó bien (incluso sin entradas
que borrar); exit 1 si falló la consulta o algún borrado no-404.
"""

from __future__ import annotations

import argparse
from collections import defaultdict
import json
import os
import re
import subprocess
import sys
from typing import Any

DEFAULT_REF = "refs/heads/main"
DEFAULT_ACTIVE_PREFIXES: tuple[str, ...] = (
    "v0-rust-",
    "pip-v2-",
    "extbin-v1-",
    "apt-v1-",
    "node-cache-",
)
DEFAULT_ORPHAN_PREFIXES: tuple[str, ...] = (
    "pip-v1-",
    "apt-v1-mutants-",
)
LEGACY_SETUP_PYTHON_PREFIX = "setup-python-"
PR_REF_PREFIX = "refs/pull/"
DEFAULT_KEEP = 1

# Swatinem/rust-cache, actions/cache y setup-node añaden 1 o más segmentos
# hexadecimales (8+ chars) al final de la clave (`<prefix>-<hash>` o
# `<prefix>-<env_hash>-<lock_hash>`). Quitarlos recupera el prefijo lógico de
# cada familia de caché.
_TRAILING_HEX_SEGMENT_RE = re.compile(r"(?:-[0-9a-fA-F]{8,})+$")


def emit_error(message: str) -> None:
    """Emit an Actions error annotation."""
    print(f"::error::{message}", flush=True)


def emit_warning(message: str) -> None:
    """Emit an Actions warning annotation."""
    print(f"::warning::{message}", flush=True)


def _run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, capture_output=True, text=True)


def extract_cache_prefix(key: str) -> str:
    """Extract the logical prefix of a cache key.

    Strips trailing 8+ character hex hash segments while preserving the base
    family identifier (e.g. `v0-rust-Linux`, `pip-v2-Linux-py3.11`,
    `extbin-v1-Windows`, `apt-v1-ci-Linux`, `node-cache-Linux-npm`).
    """
    stripped = _TRAILING_HEX_SEGMENT_RE.sub("", key)
    return stripped if stripped else key


def _extract_pip_v2_os(key: str) -> str | None:
    """Extract normalized OS token from a `pip-v2-*` cache key."""
    if not key.startswith("pip-v2-"):
        return None
    parts = key.split("-")
    # pip-v2-e2e-<OS>-py3.11-<hash> vs pip-v2-<OS>-py3.11-<hash>
    if len(parts) >= 4 and parts[2] == "e2e":
        return parts[3].lower()
    if len(parts) >= 3:
        return parts[2].lower()
    return None


def _extract_setup_python_os(key: str) -> str | None:
    """Extract normalized OS token from a `setup-python-*` cache key."""
    if not key.startswith(LEGACY_SETUP_PYTHON_PREFIX):
        return None
    parts = key.split("-")
    # setup-python-<OS>-...
    if len(parts) >= 3:
        return parts[2].lower()
    return None


def _parse_paginated_caches(raw_output: str) -> list[dict[str, Any]] | None:
    """Parse one or more JSON pages emitted by `gh api .../actions/caches --paginate`."""
    decoder = json.JSONDecoder()
    idx = 0
    length = len(raw_output)
    caches: list[dict[str, Any]] = []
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
        page_caches = payload.get("actions_caches")
        if not isinstance(page_caches, list):
            return None
        for item in page_caches:
            if not isinstance(item, dict):
                return None
            caches.append(item)

    return caches if parsed_any else None


def _sort_key(entry: dict[str, Any]) -> tuple[str, str, int]:
    """Newest-first ordering key: (created_at, last_accessed_at, id)."""
    created_at = str(entry.get("created_at") or "")
    last_accessed_at = str(entry.get("last_accessed_at") or "")
    raw_id = entry.get("id")
    entry_id = raw_id if isinstance(raw_id, int) else 0
    return (created_at, last_accessed_at, entry_id)


def plan_prune(
    caches: list[dict[str, Any]],
    *,
    target_ref: str = DEFAULT_REF,
    key_prefixes: tuple[str, ...] = DEFAULT_ACTIVE_PREFIXES,
    orphan_prefixes: tuple[str, ...] = DEFAULT_ORPHAN_PREFIXES,
    prune_pr_caches: bool = True,
    keep: int = DEFAULT_KEEP,
) -> tuple[dict[str, list[dict[str, Any]]], list[dict[str, Any]]]:
    """Partition caches into kept active entries and entries to delete.

    Returns `(kept_by_prefix, to_delete)` where:
    - Active `target_ref` families matching `key_prefixes` retain the newest
      `keep` entries per logical prefix and schedule older generations for
      deletion.
    - Legacy `orphan_prefixes` on `target_ref` (checked before `key_prefixes`
      so `apt-v1-mutants-*` is never retained under `apt-v1-*`) are always
      scheduled for deletion.
    - Legacy `setup-python-*` entries on `target_ref` are scheduled for
      deletion once a `pip-v2-*` entry exists for the same OS on `target_ref`;
      otherwise older generations per logical prefix are pruned.
    - Residual `refs/pull/*` caches are scheduled for deletion when
      `prune_pr_caches=True`.
    """
    if keep < 1:
        raise ValueError(f"keep must be >= 1, got {keep}")

    active_pip_v2_oses: set[str] = set()
    for entry in caches:
        if entry.get("ref") != target_ref:
            continue
        key = entry.get("key")
        if isinstance(key, str):
            os_name = _extract_pip_v2_os(key)
            if os_name is not None:
                active_pip_v2_oses.add(os_name)

    grouped: dict[str, list[dict[str, Any]]] = defaultdict(list)
    orphan_deletes: list[dict[str, Any]] = []
    pr_deletes: list[dict[str, Any]] = []

    for entry in caches:
        ref = entry.get("ref")
        key = entry.get("key")
        if not isinstance(ref, str) or not isinstance(key, str):
            continue

        if prune_pr_caches and ref.startswith(PR_REF_PREFIX):
            pr_deletes.append(entry)
            continue

        if ref != target_ref:
            continue

        if any(key.startswith(prefix) for prefix in orphan_prefixes):
            orphan_deletes.append(entry)
            continue

        if key.startswith(LEGACY_SETUP_PYTHON_PREFIX):
            os_name = _extract_setup_python_os(key)
            if orphan_prefixes and os_name is not None and os_name in active_pip_v2_oses:
                orphan_deletes.append(entry)
            elif orphan_prefixes:
                grouped[extract_cache_prefix(key)].append(entry)
            continue

        if any(key.startswith(prefix) for prefix in key_prefixes):
            grouped[extract_cache_prefix(key)].append(entry)

    kept_by_prefix: dict[str, list[dict[str, Any]]] = {}
    to_delete: list[dict[str, Any]] = []

    for prefix in sorted(grouped):
        entries = sorted(grouped[prefix], key=_sort_key, reverse=True)
        kept_by_prefix[prefix] = entries[:keep]
        to_delete.extend(entries[keep:])

    orphan_deletes.sort(key=lambda e: (str(e.get("key") or ""), _sort_key(e)))
    to_delete.extend(orphan_deletes)

    pr_deletes.sort(
        key=lambda e: (str(e.get("ref") or ""), str(e.get("key") or ""), _sort_key(e))
    )
    to_delete.extend(pr_deletes)

    return kept_by_prefix, to_delete


def _format_mib(num_bytes: int) -> str:
    return f"{num_bytes / (1024 * 1024):.1f} MiB"


def list_caches(repo: str) -> list[dict[str, Any]] | None:
    """Fetch all Actions caches for `repo` via `gh api --paginate`."""
    proc = _run(
        [
            "gh",
            "api",
            "--paginate",
            "-H",
            "Accept: application/vnd.github+json",
            f"repos/{repo}/actions/caches?per_page=100",
        ]
    )
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()
        emit_error(f"No se pudieron listar las cachés de {repo}: {detail}")
        return None
    caches = _parse_paginated_caches(proc.stdout)
    if caches is None:
        emit_error(f"Respuesta JSON inesperada al listar cachés de {repo}.")
        return None
    return caches


def delete_cache(repo: str, cache_id: int) -> tuple[bool, bool]:
    """Delete a cache entry by ID.

    Returns `(ok, already_gone)`. HTTP 404 is treated as `already_gone=True`
    and `ok=True` to avoid failing on concurrent eviction races.
    """
    proc = _run(
        [
            "gh",
            "api",
            "-X",
            "DELETE",
            "-H",
            "Accept: application/vnd.github+json",
            f"repos/{repo}/actions/caches/{cache_id}",
        ]
    )
    if proc.returncode == 0:
        return True, False
    combined = f"{proc.stderr}\n{proc.stdout}"
    if "HTTP 404" in combined or "Not Found" in combined:
        return True, True
    emit_error(f"Error borrando caché id={cache_id}: {combined.strip()}")
    return False, False


def _render_summary(
    *,
    target_ref: str,
    keep: int,
    dry_run: bool,
    kept_by_prefix: dict[str, list[dict[str, Any]]],
    deleted: list[dict[str, Any]],
    failed_count: int,
) -> str:
    freed_bytes = sum(int(e.get("size_in_bytes") or 0) for e in deleted)
    pr_deleted_count = sum(
        1 for e in deleted if str(e.get("ref") or "").startswith(PR_REF_PREFIX)
    )
    kept_count = sum(len(v) for v in kept_by_prefix.values())
    kept_bytes = sum(
        int(e.get("size_in_bytes") or 0)
        for entries in kept_by_prefix.values()
        for e in entries
    )
    mode = " (dry-run)" if dry_run else ""
    lines = [
        f"### Actions Cache Prune{mode}",
        "",
        f"- **Ref:** `{target_ref}`",
        f"- **Retained per prefix:** `{keep}`",
        f"- **Active prefixes retained:** `{len(kept_by_prefix)}`",
        f"- **Kept entries:** `{kept_count}` ({_format_mib(kept_bytes)})",
        f"- **{'Would delete' if dry_run else 'Deleted'} entries:** `{len(deleted)}` ({_format_mib(freed_bytes)}; PR refs: `{pr_deleted_count}`)",
    ]
    if failed_count:
        lines.append(f"- **Failed deletions:** `{failed_count}`")
    if kept_by_prefix:
        lines.extend(["", "| Prefix | Kept |", "| --- | --- |"])
        for prefix, entries in kept_by_prefix.items():
            keys = ", ".join(f"`{e.get('key', '?')}`" for e in entries)
            lines.append(f"| `{prefix}` | {keys} |")
    return "\n".join(lines) + "\n"


def run_prune(
    *,
    repo: str,
    target_ref: str = DEFAULT_REF,
    key_prefixes: tuple[str, ...] = DEFAULT_ACTIVE_PREFIXES,
    orphan_prefixes: tuple[str, ...] = DEFAULT_ORPHAN_PREFIXES,
    prune_pr_caches: bool = True,
    keep: int = DEFAULT_KEEP,
    dry_run: bool = False,
) -> int:
    caches = list_caches(repo)
    if caches is None:
        return 1

    kept_by_prefix, to_delete = plan_prune(
        caches,
        target_ref=target_ref,
        key_prefixes=key_prefixes,
        orphan_prefixes=orphan_prefixes,
        prune_pr_caches=prune_pr_caches,
        keep=keep,
    )

    print(
        f"Cachés totales: {len(caches)} | Prefijos activos retenidos en {target_ref}: "
        f"{len(kept_by_prefix)} | Candidatas a borrar: {len(to_delete)}",
        flush=True,
    )

    deleted: list[dict[str, Any]] = []
    failed_count = 0

    for entry in to_delete:
        cache_id = entry.get("id")
        ref = entry.get("ref", "<unknown>")
        key = entry.get("key", "<unknown>")
        size_bytes = int(entry.get("size_in_bytes") or 0)
        if not isinstance(cache_id, int):
            emit_warning(f"Entrada sin id numérico omitida: {key}")
            continue
        if dry_run:
            print(
                f"[dry-run] Borraría id={cache_id} ref={ref} key={key} ({_format_mib(size_bytes)})",
                flush=True,
            )
            deleted.append(entry)
            continue
        ok, already_gone = delete_cache(repo, cache_id)
        if not ok:
            failed_count += 1
            continue
        if already_gone:
            emit_warning(f"Caché id={cache_id} ({key}) ya no existía (404).")
        else:
            print(
                f"Borrada id={cache_id} ref={ref} key={key} ({_format_mib(size_bytes)})",
                flush=True,
            )
        deleted.append(entry)

    summary = _render_summary(
        target_ref=target_ref,
        keep=keep,
        dry_run=dry_run,
        kept_by_prefix=kept_by_prefix,
        deleted=deleted,
        failed_count=failed_count,
    )
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a", encoding="utf-8") as fh:
            fh.write(summary)

    return 1 if failed_count else 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(
            "Prune superseded GitHub Actions caches across active main families, "
            "orphaned legacy prefixes, and residual PR caches."
        )
    )
    parser.add_argument(
        "--repo",
        default=os.environ.get("GITHUB_REPOSITORY", ""),
        help="Repository in owner/name format (default: GITHUB_REPOSITORY).",
    )
    parser.add_argument(
        "--ref",
        default=DEFAULT_REF,
        help=f"Git ref to prune (default: {DEFAULT_REF}).",
    )
    parser.add_argument(
        "--prefix",
        action="append",
        dest="prefixes",
        default=None,
        help=(
            "Active cache key prefix to target (repeatable; default: "
            + ", ".join(DEFAULT_ACTIVE_PREFIXES)
            + ")."
        ),
    )
    parser.add_argument(
        "--no-prune-orphans",
        action="store_true",
        help="Skip deleting orphaned legacy cache prefixes.",
    )
    parser.add_argument(
        "--no-prune-pr-caches",
        action="store_true",
        help="Skip deleting residual refs/pull/* caches.",
    )
    parser.add_argument(
        "--keep",
        type=int,
        default=DEFAULT_KEEP,
        help=f"Number of newest entries to retain per prefix (default: {DEFAULT_KEEP}).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print caches that would be deleted without deleting them.",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if not args.repo:
        emit_error("Falta --repo (o la variable de entorno GITHUB_REPOSITORY).")
        return 2
    if args.keep < 1:
        emit_error(f"--keep debe ser >= 1, recibido {args.keep}.")
        return 2
    key_prefixes = tuple(args.prefixes) if args.prefixes else DEFAULT_ACTIVE_PREFIXES
    orphan_prefixes = () if args.no_prune_orphans else DEFAULT_ORPHAN_PREFIXES
    return run_prune(
        repo=args.repo,
        target_ref=args.ref,
        key_prefixes=key_prefixes,
        orphan_prefixes=orphan_prefixes,
        prune_pr_caches=not args.no_prune_pr_caches,
        keep=args.keep,
        dry_run=args.dry_run,
    )


if __name__ == "__main__":
    sys.exit(main())
