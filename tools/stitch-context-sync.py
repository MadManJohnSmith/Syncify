#!/usr/bin/env python3
"""Syncify -> Stitch Loop repeatable custom data-stream publisher.

Collects structured, strictly non-personal project telemetry across five
approved Syncify streams and publishes them to a Stitch Loop workspace via the
Stitch CLI (`stitch create context` / `stitch edit context`), matching the live
CLI JSON Schemas (`--schema`).

Streams:
  1. ci_e2e_telemetry     - GitHub Actions runs (ci.yml, e2e.yml) & E2E flake summary
  2. code_health_ratchets - AGENTS claims, Rust/UI ratchets, ESLint cap, mutants, debt
  3. github_issues_prs    - Open issues (milestone/triage) & open PR counts/age/CI
  4. build_bundle_metrics - ui/dist chunks, sccache hit rate, latest release assets
  5. redacted_e2e_debug   - Parsed e2e-out/REPORT.md scenario metrics + safe file upload

Pure Python 3.11+ stdlib only; zero external pip dependencies.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
from dataclasses import dataclass
from datetime import datetime, timedelta, UTC
from pathlib import Path
from types import ModuleType
from typing import Any
from collections.abc import Callable, Mapping, Sequence

DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_WORKSPACE = "fe666d9f-c317-4ce1-a201-6ea96b717ec9"
DEFAULT_WORKFLOWS = ("ci.yml", "e2e.yml")
TRIAGE_LABELS = (
    "needs-triage",
    "needs-info",
    "ready-for-agent",
    "ready-for-human",
    "wontfix",
)
ALL_STREAMS: tuple[str, ...] = (
    "ci_e2e_telemetry",
    "code_health_ratchets",
    "github_issues_prs",
    "build_bundle_metrics",
    "redacted_e2e_debug",
)
STREAM_DESCRIPTIONS: dict[str, str] = {
    "ci_e2e_telemetry": (
        "Syncify GitHub Actions CI and E2E workflow durations, per-job bottleneck "
        "breakdown (including Rust windows-latest vs ubuntu-latest ratio), pass/fail "
        "counts, and E2E rerun flake rate summary."
    ),
    "code_health_ratchets": (
        "Syncify AGENTS claims, Rust/UI/SQLx ratchet counts vs baselines, ESLint "
        "warning cap, mutation testing baselines, and open tech debt counts."
    ),
    "github_issues_prs": (
        "Syncify open GitHub issue counts by milestone and canonical triage label, "
        "plus open PR counts, age buckets, mergeability, and CI rollup summary."
    ),
    "build_bundle_metrics": (
        "Syncify ui/dist bundle size and largest chunks, sccache hit rate, and "
        "latest GitHub Release asset sizes."
    ),
    "redacted_e2e_debug": (
        "Syncify redacted E2E REPORT.md scenario pass/fail/duration summary and "
        "performance metrics."
    ),
}
STREAM_SCHEMAS: dict[str, dict[str, Any]] = {
    "ci_e2e_telemetry": {
        "type": "object",
        "required": ["stream", "collected_at", "available", "workflows", "e2e_flake_summary"],
        "properties": {
            "stream": {"type": "string", "const": "ci_e2e_telemetry"},
            "collected_at": {"type": "string"},
            "available": {"type": "boolean"},
            "workflows": {"type": "object"},
            "e2e_flake_summary": {"type": "object"},
            "job_bottleneck": {"type": "object"},
        },
    },
    "code_health_ratchets": {
        "type": "object",
        "required": [
            "stream",
            "collected_at",
            "agents_claims",
            "ratchets",
            "eslint_max_warnings",
            "mutants_baseline",
            "tech_debt",
        ],
        "properties": {
            "stream": {"type": "string", "const": "code_health_ratchets"},
            "collected_at": {"type": "string"},
            "agents_claims": {"type": "object"},
            "ratchets": {"type": "object"},
            "eslint_max_warnings": {"type": "object"},
            "mutants_baseline": {"type": "object"},
            "tech_debt": {"type": "object"},
        },
    },
    "github_issues_prs": {
        "type": "object",
        "required": ["stream", "collected_at", "available", "issues", "pull_requests"],
        "properties": {
            "stream": {"type": "string", "const": "github_issues_prs"},
            "collected_at": {"type": "string"},
            "available": {"type": "boolean"},
            "issues": {"type": "object"},
            "pull_requests": {"type": "object"},
        },
    },
    "build_bundle_metrics": {
        "type": "object",
        "required": ["stream", "collected_at", "ui_dist", "sccache", "latest_release"],
        "properties": {
            "stream": {"type": "string", "const": "build_bundle_metrics"},
            "collected_at": {"type": "string"},
            "ui_dist": {"type": "object"},
            "sccache": {"type": "object"},
            "latest_release": {"type": "object"},
        },
    },
    "redacted_e2e_debug": {
        "type": "object",
        "required": ["stream", "collected_at", "available", "summary", "scenarios"],
        "properties": {
            "stream": {"type": "string", "const": "redacted_e2e_debug"},
            "collected_at": {"type": "string"},
            "available": {"type": "boolean"},
            "summary": {"type": "object"},
            "scenarios": {"type": "array"},
            "perf": {"type": "object"},
        },
    },
}

EXPECTED_CREATE_BODY_KEYS = frozenset(
    {"annotations", "data", "dataSource", "description", "expireTime", "schema"}
)
EXPECTED_CREATE_TOP_KEYS = frozenset({"resource", "workspace", "body", "dryRun"})
EXPECTED_EDIT_TOP_KEYS = frozenset({"resource", "id", "workspace", "body", "dryRun"})

# Fail-closed redaction patterns: reject personal paths, credentials/tokens, and non-example emails.
PERSONAL_PATH_PATTERN = re.compile(
    r"(?i)(?:/home/|/users/[a-z0-9._-]+/|[a-z]:[/\\]users[/\\]|com\.syncify\.app)"
)
TOKEN_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "bearer_token",
        re.compile(r"(?i)\bbearer\s+[A-Za-z0-9._\-+/=]{8,}"),
    ),
    (
        "github_token",
        re.compile(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b|\bgithub_pat_[A-Za-z0-9_]{20,}\b"),
    ),
    (
        "google_api_key",
        re.compile(r"\bAIza[0-9A-Za-z\-_]{20,}\b"),
    ),
    (
        "sk_api_key",
        re.compile(r"\bsk-[A-Za-z0-9\-_]{16,}\b"),
    ),
    (
        "jwt_token",
        re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"),
    ),
    (
        "private_key_block",
        re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"),
    ),
    (
        "named_secret_assignment",
        re.compile(
            r"(?i)\b(?:stitch_api_key|api[_-]?key|access[_-]?token|refresh[_-]?token|"
            r"secret[_-]?key|gh_token|github_token|client[_-]?secret)\s*[:=]\s*['\"]?"
            r"[A-Za-z0-9._\-+/=]{12,}"
        ),
    ),
)
EMAIL_PATTERN = re.compile(r"\b[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b")
ALLOWED_EXAMPLE_EMAIL_DOMAINS = frozenset({"example.com", "example.org", "example.net"})

E2E_TABLE_ROW_PATTERN = re.compile(
    r"^\|\s*`?([^`|]+?)`?\s*\|\s*[^|]*?\b(passed|failed|xfail|xpass|skipped)\b\s*"
    r"\|\s*([0-9]+(?:\.[0-9]+)?)\s*(ms|s)\s*\|\s*(.*?)\s*\|$",
    re.IGNORECASE,
)
E2E_PERF_ROW_PATTERN = re.compile(
    r"^\|\s*`?([^`|]+?)`?\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|$"
)
DEBT_ITEM_HEADING = re.compile(r"^###\s+([AD]-\d+)\b")
CLOSED_TABLE_ROW = re.compile(r"^\|\s*(C-\d+)\b")
ESLINT_MAX_WARNINGS = re.compile(r"--max-warnings(?:\s+|=)(\d+)")


class RedactionError(ValueError):
    """Raised when content fails the fail-closed redaction sanity check."""


class StitchCLIError(RuntimeError):
    """Raised when a Stitch CLI command fails or returns invalid output."""


@dataclass(frozen=True)
class CommandResult:
    returncode: int
    stdout: str
    stderr: str


CommandRunner = Callable[[Sequence[str], Path | None], CommandResult]

GH_SECRET_ENV_VARS: tuple[str, ...] = ("GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN")
STITCH_SECRET_ENV_VARS: tuple[str, ...] = ("STITCH_API_KEY",)


def scoped_subprocess_env(
    args: Sequence[str], base_env: Mapping[str, str] | None = None
) -> dict[str, str]:
    """Return a copy of the process environment stripped of unrelated credentials.

    - `stitch` invocations omit GitHub tokens (`GH_TOKEN`, `GITHUB_TOKEN`, `GH_ENTERPRISE_TOKEN`).
    - `gh` invocations omit `STITCH_API_KEY`.
    - Other subprocesses (e.g. `sccache`) omit both credential families.
    """
    env = dict(os.environ if base_env is None else base_env)
    exe = Path(args[0].replace("\\", "/")).stem.lower() if args else ""
    if exe == "gh":
        drop: tuple[str, ...] = STITCH_SECRET_ENV_VARS
    elif exe == "stitch" or "stitch" in exe:
        drop = GH_SECRET_ENV_VARS
    else:
        drop = GH_SECRET_ENV_VARS + STITCH_SECRET_ENV_VARS
    for var in drop:
        env.pop(var, None)
    return env


def default_run_cmd(args: Sequence[str], cwd: Path | None = None) -> CommandResult:
    """Execute a subprocess without shell interpolation and capture text output."""
    try:
        completed = subprocess.run(
            list(args),
            cwd=str(cwd) if cwd is not None else None,
            env=scoped_subprocess_env(args),
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
    except FileNotFoundError as exc:
        return CommandResult(127, "", f"executable not found: {args[0]} ({exc})")
    except (OSError, subprocess.SubprocessError) as exc:
        return CommandResult(1, "", str(exc))
    return CommandResult(completed.returncode, completed.stdout, completed.stderr)


def _utc_now(now: datetime | None = None) -> datetime:
    if now is None:
        return datetime.now(UTC)
    if now.tzinfo is None:
        return now.replace(tzinfo=UTC)
    return now.astimezone(UTC)


def _iso_utc(dt: datetime) -> str:
    return _utc_now(dt).strftime("%Y-%m-%dT%H:%M:%SZ")


def _parse_iso(value: str | None) -> datetime | None:
    if not value or not isinstance(value, str):
        return None
    text = value.strip()
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError:
        return None
    return _utc_now(parsed)


def _is_example_email_domain(domain: str) -> bool:
    lowered = domain.lower().strip(".")
    return lowered in ALLOWED_EXAMPLE_EMAIL_DOMAINS or lowered.endswith(".example")


def check_redaction_safe(text: str) -> list[str]:
    """Return a list of redaction violations (rule + line number, never values)."""
    violations: list[str] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if PERSONAL_PATH_PATTERN.search(line):
            violations.append(f"personal_home_or_app_path at line {lineno}")
        for rule_name, pattern in TOKEN_PATTERNS:
            if pattern.search(line):
                violations.append(f"{rule_name} at line {lineno}")
        for match in EMAIL_PATTERN.finditer(line):
            if not _is_example_email_domain(match.group(1)):
                violations.append(f"non_example_email at line {lineno}")
                break
    return violations


def assert_redaction_safe(text: str, *, label: str = "payload") -> None:
    violations = check_redaction_safe(text)
    if violations:
        summary = "; ".join(violations[:10])
        more = f" (+{len(violations) - 10} more)" if len(violations) > 10 else ""
        raise RedactionError(
            f"Redaction check rejected {label}: {summary}{more}"
        )


def check_file_redaction_safe(path: Path) -> list[str]:
    """Fail-closed redaction check on a file before uploading."""
    if not path.is_file():
        return [f"missing_file: {path.name}"]
    try:
        raw = path.read_bytes()
    except OSError:
        return [f"unreadable_file: {path.name}"]
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return [f"non_utf8_or_binary_file: {path.name}"]
    return check_redaction_safe(text)


def _load_python_module(path: Path, unique_name: str) -> ModuleType:
    spec = importlib.util.spec_from_file_location(unique_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load module from {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[unique_name] = module
    try:
        spec.loader.exec_module(module)
    except Exception:
        sys.modules.pop(unique_name, None)
        raise
    return module


def _gh_cmd(base_args: Sequence[str], repo: str | None) -> list[str]:
    cmd = ["gh", *base_args]
    if repo:
        cmd.extend(["-R", repo])
    return cmd


def _duration_summary(durations: list[float]) -> dict[str, float | None]:
    if not durations:
        return {"min": None, "median": None, "p90": None, "max": None, "mean": None}
    ordered = sorted(durations)
    p90_idx = min(len(ordered) - 1, max(0, int(round(0.9 * (len(ordered) - 1)))))
    return {
        "min": round(ordered[0], 1),
        "median": round(statistics.median(ordered), 1),
        "p90": round(ordered[p90_idx], 1),
        "max": round(ordered[-1], 1),
        "mean": round(statistics.mean(ordered), 1),
    }


# ---------------------------------------------------------------------------
# Stream 1: ci_e2e_telemetry
# ---------------------------------------------------------------------------


def _collect_ci_job_bottleneck(
    repo_root: Path,
    *,
    run_cmd: CommandRunner,
    repo: str | None,
    ci_runs: Sequence[dict[str, Any]],
    max_runs: int = 5,
) -> dict[str, Any]:
    """Summarize per-job CI durations and Rust windows-latest vs ubuntu-latest bottleneck."""
    completed_ids = [
        run.get("databaseId")
        for run in ci_runs
        if isinstance(run, dict)
        and str(run.get("status") or "").lower() == "completed"
        and run.get("databaseId") is not None
    ][:max_runs]

    durations_by_job: dict[str, list[float]] = {}
    sampled_runs = 0
    for run_id in completed_ids:
        cmd = _gh_cmd(["run", "view", str(run_id), "--json", "jobs"], repo)
        res = run_cmd(cmd, repo_root)
        if res.returncode != 0:
            continue
        try:
            parsed = json.loads(res.stdout or "{}")
        except json.JSONDecodeError:
            continue
        jobs = parsed.get("jobs") if isinstance(parsed, dict) else None
        if not isinstance(jobs, list):
            continue
        sampled_runs += 1
        for job in jobs:
            if not isinstance(job, dict):
                continue
            if str(job.get("status") or "").lower() != "completed":
                continue
            name = str(job.get("name") or "").strip()
            started = _parse_iso(job.get("startedAt"))
            completed = _parse_iso(job.get("completedAt"))
            if not name or started is None or completed is None:
                continue
            delta = max(0.0, (completed - started).total_seconds())
            durations_by_job.setdefault(name, []).append(delta)

    if not durations_by_job:
        return {
            "available": False,
            "sample_runs": sampled_runs,
            "rust_ubuntu_seconds": _duration_summary([]),
            "rust_windows_seconds": _duration_summary([]),
            "windows_vs_ubuntu_ratio": None,
            "slowest_job": None,
            "bottleneck_is_windows_rust": False,
            "job_durations_seconds": {},
        }

    job_summaries: dict[str, dict[str, float | None]] = {
        name: _duration_summary(vals) for name, vals in sorted(durations_by_job.items())
    }
    rust_ubuntu_vals = [
        v
        for name, vals in durations_by_job.items()
        if "rust" in name.lower() and "ubuntu" in name.lower()
        for v in vals
    ]
    rust_windows_vals = [
        v
        for name, vals in durations_by_job.items()
        if "rust" in name.lower() and "windows" in name.lower()
        for v in vals
    ]
    rust_ubuntu = _duration_summary(rust_ubuntu_vals)
    rust_windows = _duration_summary(rust_windows_vals)

    win_med = rust_windows["median"]
    ubu_med = rust_ubuntu["median"]
    ratio = (
        round(win_med / ubu_med, 2)
        if win_med is not None and ubu_med is not None and ubu_med > 0
        else None
    )

    slowest_name, slowest_stats = max(
        job_summaries.items(),
        key=lambda item: float(item[1]["median"] or 0.0),
    )
    bottleneck_is_windows_rust = (
        "rust" in slowest_name.lower()
        and "windows" in slowest_name.lower()
        and ratio is not None
        and ratio >= 2.0
    )

    return {
        "available": True,
        "sample_runs": sampled_runs,
        "rust_ubuntu_seconds": rust_ubuntu,
        "rust_windows_seconds": rust_windows,
        "windows_vs_ubuntu_ratio": ratio,
        "slowest_job": {
            "name": slowest_name,
            "median_seconds": slowest_stats["median"],
            "p90_seconds": slowest_stats["p90"],
            "max_seconds": slowest_stats["max"],
        },
        "bottleneck_is_windows_rust": bottleneck_is_windows_rust,
        "job_durations_seconds": job_summaries,
    }


def collect_ci_e2e_telemetry(
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    repo: str | None = None,
    limit: int = 30,
    workflows: Sequence[str] = DEFAULT_WORKFLOWS,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Collect recent GitHub Actions run durations, per-job bottlenecks, and E2E flake summary."""
    collected_at = _iso_utc(_utc_now(now))
    workflow_stats: dict[str, Any] = {}
    ci_runs_raw: list[dict[str, Any]] = []
    errors: dict[str, str] = {}
    any_ok = False

    fields = "databaseId,status,conclusion,createdAt,updatedAt,event,headBranch,attempt"
    for wf in workflows:
        cmd = _gh_cmd(
            ["run", "list", "--workflow", wf, "--limit", str(limit), "--json", fields],
            repo,
        )
        res = run_cmd(cmd, repo_root)
        if res.returncode != 0:
            errors[wf] = (res.stderr or res.stdout or f"gh exited {res.returncode}").strip()[:200]
            continue
        try:
            runs = json.loads(res.stdout or "[]")
        except json.JSONDecodeError as exc:
            errors[wf] = f"invalid JSON from gh run list: {exc}"
            continue
        if not isinstance(runs, list):
            errors[wf] = "unexpected non-list response from gh run list"
            continue

        any_ok = True
        if wf == "ci.yml":
            ci_runs_raw = [r for r in runs if isinstance(r, dict)]
        conclusions: dict[str, int] = {
            "success": 0,
            "failure": 0,
            "cancelled": 0,
            "timed_out": 0,
            "skipped": 0,
            "other": 0,
        }
        durations: list[float] = []
        completed_runs = 0
        in_progress_runs = 0
        rerun_passed = 0
        recent_runs: list[dict[str, Any]] = []

        for run in runs:
            if not isinstance(run, dict):
                continue
            status = str(run.get("status") or "").lower()
            conclusion = str(run.get("conclusion") or "").lower()
            attempt = int(run.get("attempt") or 1)
            created = _parse_iso(run.get("createdAt"))
            updated = _parse_iso(run.get("updatedAt"))
            duration_s: float | None = None
            if status == "completed":
                completed_runs += 1
                if conclusion in conclusions:
                    conclusions[conclusion] += 1
                elif conclusion:
                    conclusions["other"] += 1
                if conclusion == "success" and attempt > 1:
                    rerun_passed += 1
                if created is not None and updated is not None:
                    delta = max(0.0, (updated - created).total_seconds())
                    duration_s = round(delta, 1)
                    durations.append(delta)
            else:
                in_progress_runs += 1

            recent_runs.append(
                {
                    "id": run.get("databaseId"),
                    "event": run.get("event"),
                    "branch": run.get("headBranch"),
                    "status": status,
                    "conclusion": conclusion or None,
                    "attempt": attempt,
                    "duration_seconds": duration_s,
                    "created_at": run.get("createdAt"),
                }
            )

        pass_count = conclusions["success"]
        fail_count = conclusions["failure"] + conclusions["timed_out"]
        pass_rate = round(pass_count / completed_runs, 4) if completed_runs else None

        workflow_stats[wf] = {
            "total_runs": len(recent_runs),
            "completed_runs": completed_runs,
            "in_progress_runs": in_progress_runs,
            "pass_count": pass_count,
            "fail_count": fail_count,
            "pass_rate": pass_rate,
            "rerun_passed_count": rerun_passed,
            "conclusions": conclusions,
            "duration_seconds": _duration_summary(durations),
            "recent_runs": recent_runs[:15],
        }

    e2e = workflow_stats.get("e2e.yml")
    if isinstance(e2e, dict):
        e2e_completed = int(e2e["completed_runs"])
        e2e_rerun = int(e2e["rerun_passed_count"])
        e2e_failed = int(e2e["fail_count"])
        e2e_flake_summary = {
            "available": True,
            "completed_runs": e2e_completed,
            "rerun_passed_count": e2e_rerun,
            "failed_runs": e2e_failed,
            "flake_rate": round(e2e_rerun / e2e_completed, 4) if e2e_completed else None,
            "failure_rate": round(e2e_failed / e2e_completed, 4) if e2e_completed else None,
        }
    else:
        e2e_flake_summary = {
            "available": False,
            "reason": errors.get("e2e.yml", "e2e.yml workflow data unavailable"),
            "completed_runs": 0,
            "rerun_passed_count": 0,
            "failed_runs": 0,
            "flake_rate": None,
            "failure_rate": None,
        }

    job_bottleneck = _collect_ci_job_bottleneck(
        repo_root,
        run_cmd=run_cmd,
        repo=repo,
        ci_runs=ci_runs_raw,
    )

    payload: dict[str, Any] = {
        "stream": "ci_e2e_telemetry",
        "collected_at": collected_at,
        "available": any_ok,
        "workflows": workflow_stats,
        "e2e_flake_summary": e2e_flake_summary,
        "job_bottleneck": job_bottleneck,
    }
    if errors:
        payload["errors"] = errors
    return payload


# ---------------------------------------------------------------------------
# Stream 2: code_health_ratchets
# ---------------------------------------------------------------------------


def _parse_tech_debt_doc(doc_path: Path) -> dict[str, Any]:
    if not doc_path.is_file():
        return {"available": False, "reason": "docs/Deuda_Tecnica_y_UX.md not found"}

    text = doc_path.read_text(encoding="utf-8")
    section = ""
    accepted_risks: list[str] = []
    open_conditioned: list[str] = []
    open_actionable: list[str] = []
    closed_ids: list[str] = []

    for raw_line in text.splitlines():
        line = raw_line.strip()
        if line.startswith("## "):
            heading = line[3:].strip().lower()
            if heading.startswith("riesgos aceptados"):
                section = "accepted"
            elif heading.startswith("deuda abierta accionable"):
                section = "open_actionable"
            elif heading.startswith("deuda abierta"):
                section = "open_conditioned"
            elif heading.startswith("cerrado") or re.match(r"^d-\d+\b.*cerrad", heading):
                section = "closed"
                closed_match = re.match(r"^(D-\d+)\b", line[3:].strip())
                if closed_match:
                    closed_ids.append(closed_match.group(1))
            else:
                section = "other"
            continue

        if section == "accepted":
            m = DEBT_ITEM_HEADING.match(line)
            if m:
                accepted_risks.append(m.group(1))
        elif section == "open_conditioned":
            m = DEBT_ITEM_HEADING.match(line)
            if m:
                open_conditioned.append(m.group(1))
        elif section == "open_actionable":
            m = DEBT_ITEM_HEADING.match(line)
            if m:
                open_actionable.append(m.group(1))
        elif section == "closed":
            m_head = DEBT_ITEM_HEADING.match(line)
            if m_head:
                closed_ids.append(m_head.group(1))
            else:
                m_row = CLOSED_TABLE_ROW.match(line)
                if m_row:
                    closed_ids.append(m_row.group(1))

    return {
        "available": True,
        "open_total": len(open_conditioned) + len(open_actionable),
        "open_actionable_count": len(open_actionable),
        "open_actionable_ids": open_actionable,
        "open_conditioned_count": len(open_conditioned),
        "open_conditioned_ids": open_conditioned,
        "accepted_risks_count": len(accepted_risks),
        "accepted_risks_ids": accepted_risks,
        "closed_entries_count": len(closed_ids),
    }


def _collect_agents_claims(repo_root: Path) -> dict[str, Any]:
    claims_path = repo_root / "scripts" / "agents_claims.py"
    if not claims_path.is_file():
        return {"available": False, "reason": "scripts/agents_claims.py not found"}
    try:
        mod = _load_python_module(claims_path, "_stitch_sync_agents_claims")
    except Exception as exc:  # noqa: BLE001
        return {"available": False, "reason": f"failed to load agents_claims.py: {exc}"}

    agents_path = repo_root / "AGENTS.md"
    agents_text = agents_path.read_text(encoding="utf-8") if agents_path.is_file() else ""

    claimed_map: dict[str, int | None] = {}
    measured_map: dict[str, int | None] = {}
    errors: dict[str, str] = {}

    for spec in mod.CLAIMS:
        claimed_map[spec.key] = mod.claimed(agents_text, spec) if agents_text else None
        measurer = mod.MEASURERS[spec.key]
        try:
            measured_map[spec.key] = int(measurer(repo_root))
        except Exception as exc:  # noqa: BLE001
            measured_map[spec.key] = None
            errors[spec.key] = str(exc)

    in_sync = all(
        claimed_map[k] == measured_map[k]
        for k in claimed_map
        if claimed_map[k] is not None and measured_map[k] is not None
    )
    out: dict[str, Any] = {
        "available": True,
        "claimed": claimed_map,
        "measured": measured_map,
        "in_sync": in_sync,
    }
    if errors:
        out["measurement_errors"] = errors
    return out


def _collect_allow_and_copy_ratchets(repo_root: Path) -> dict[str, Any]:
    ratchet_path = repo_root / "scripts" / "tests" / "test_allow_and_copy_ratchets.py"
    if not ratchet_path.is_file():
        return {"available": False, "reason": "test_allow_and_copy_ratchets.py not found"}
    try:
        mod = _load_python_module(ratchet_path, "_stitch_sync_allow_copy_ratchet")
        mod.REPO_ROOT = repo_root
        mod.VIEWS_SPEC_DIR = repo_root / "ui" / "src" / "__tests__" / "views"
    except Exception as exc:  # noqa: BLE001
        return {"available": False, "reason": f"failed to load ratchet module: {exc}"}

    allow_baseline = int(mod.ALLOW_BASELINE)
    copy_baseline = int(mod.COPY_BASELINE)

    rust_root = repo_root / "src-tauri" / "src"
    if rust_root.is_dir():
        allow_sites = mod._production_allow_sites()
        allow_actual = sum(c for _, c in allow_sites)
        top_allow = [
            {"path": p, "count": c}
            for p, c in sorted(allow_sites, key=lambda item: (-item[1], item[0]))[:10]
        ]
        allow_info: dict[str, Any] = {
            "available": True,
            "actual": allow_actual,
            "baseline": allow_baseline,
            "headroom": allow_baseline - allow_actual,
            "top_sites": top_allow,
        }
    else:
        allow_info = {
            "available": False,
            "baseline": allow_baseline,
            "reason": "src-tauri/src not found",
        }

    views_dir = repo_root / "ui" / "src" / "__tests__" / "views"
    if views_dir.is_dir():
        copy_sites = mod._copy_assert_sites()
        copy_actual = sum(c for _, c in copy_sites)
        top_copy = [
            {"path": p, "count": c}
            for p, c in sorted(copy_sites, key=lambda item: (-item[1], item[0]))[:10]
        ]
        copy_info: dict[str, Any] = {
            "available": True,
            "actual": copy_actual,
            "baseline": copy_baseline,
            "headroom": copy_baseline - copy_actual,
            "top_sites": top_copy,
        }
    else:
        copy_info = {
            "available": False,
            "baseline": copy_baseline,
            "reason": "ui/src/__tests__/views not found",
        }

    return {
        "available": True,
        "production_allows": allow_info,
        "view_copy_asserts": copy_info,
    }


def _collect_dead_code_ratchet(repo_root: Path) -> dict[str, Any]:
    ratchet_path = repo_root / "scripts" / "tests" / "test_dead_code_allow_ratchet.py"
    if not ratchet_path.is_file():
        return {"available": False, "reason": "test_dead_code_allow_ratchet.py not found"}
    try:
        mod = _load_python_module(ratchet_path, "_stitch_sync_dead_code_ratchet")
        mod.REPO_ROOT = repo_root
        rust_root = repo_root / "src-tauri" / "src"
        mod.PRODUCTION_ROOTS = (rust_root,) if rust_root.is_dir() else ()
        sites = mod._allow_sites()
        actual = sum(c for _, c in sites)
        baseline = int(mod.BASELINE)
    except Exception as exc:  # noqa: BLE001
        return {"available": False, "reason": f"failed to evaluate dead-code ratchet: {exc}"}

    return {
        "available": True,
        "actual": actual,
        "baseline": baseline,
        "headroom": baseline - actual,
        "sites": [{"path": p, "count": c} for p, c in sorted(sites)],
    }


def _collect_silent_write_ratchet(repo_root: Path) -> dict[str, Any]:
    ratchet_path = repo_root / "scripts" / "tests" / "test_silent_write_ratchet.py"
    if not ratchet_path.is_file():
        return {"available": False, "reason": "test_silent_write_ratchet.py not found"}
    try:
        mod = _load_python_module(ratchet_path, "_stitch_sync_silent_write_ratchet")
        mod.REPO_ROOT = repo_root
        source_root = repo_root / "src-tauri" / "src"
        mod.SOURCE_ROOT = source_root
        baseline = int(mod.BASELINE)
        if source_root.is_dir():
            actual = int(mod._count_silent_writes())
            swallowed = sum(
                len(mod.SWALLOWED_WRITE.findall(path.read_text(encoding="utf-8")))
                for path in source_root.rglob("*.rs")
            )
        else:
            return {
                "available": False,
                "baseline": baseline,
                "reason": "src-tauri/src not found",
            }
    except Exception as exc:  # noqa: BLE001
        return {"available": False, "reason": f"failed to evaluate silent-write ratchet: {exc}"}

    return {
        "available": True,
        "actual": actual,
        "baseline": baseline,
        "headroom": baseline - actual,
        "swallowed_if_let_writes": swallowed,
    }


def _collect_eslint_max_warnings(repo_root: Path) -> dict[str, Any]:
    pkg_path = repo_root / "ui" / "package.json"
    if not pkg_path.is_file():
        return {"available": False, "reason": "ui/package.json not found"}
    try:
        pkg = json.loads(pkg_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return {"available": False, "reason": f"failed to parse ui/package.json: {exc}"}
    lint_script = str((pkg.get("scripts") or {}).get("lint") or "")
    match = ESLINT_MAX_WARNINGS.search(lint_script)
    return {
        "available": match is not None,
        "max_warnings": int(match.group(1)) if match else None,
        "lint_script": lint_script or None,
    }


def _collect_mutants_baseline(repo_root: Path) -> dict[str, Any]:
    baseline_path = repo_root / "scripts" / "ci" / "mutants_baseline.json"
    if not baseline_path.is_file():
        return {"available": False, "reason": "scripts/ci/mutants_baseline.json not found"}
    try:
        raw = json.loads(baseline_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return {"available": False, "reason": f"failed to parse mutants_baseline.json: {exc}"}
    if not isinstance(raw, dict):
        return {"available": False, "reason": "mutants_baseline.json is not a JSON object"}
    crates = {str(k): float(v) for k, v in sorted(raw.items())}
    scores = list(crates.values())
    return {
        "available": True,
        "crate_count": len(crates),
        "min_score": min(scores) if scores else None,
        "mean_score": round(statistics.mean(scores), 2) if scores else None,
        "crates": crates,
    }


def collect_code_health_ratchets(
    repo_root: Path,
    *,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Collect Syncify code-health ratchets, claims, lint cap, mutants, and tech debt."""
    allow_copy = _collect_allow_and_copy_ratchets(repo_root)
    return {
        "stream": "code_health_ratchets",
        "collected_at": _iso_utc(_utc_now(now)),
        "agents_claims": _collect_agents_claims(repo_root),
        "ratchets": {
            "production_allows": allow_copy.get("production_allows", allow_copy),
            "view_copy_asserts": allow_copy.get("view_copy_asserts", allow_copy),
            "module_dead_code_allows": _collect_dead_code_ratchet(repo_root),
            "silent_sqlx_writes": _collect_silent_write_ratchet(repo_root),
        },
        "eslint_max_warnings": _collect_eslint_max_warnings(repo_root),
        "mutants_baseline": _collect_mutants_baseline(repo_root),
        "tech_debt": _parse_tech_debt_doc(repo_root / "docs" / "Deuda_Tecnica_y_UX.md"),
    }


# ---------------------------------------------------------------------------
# Stream 3: github_issues_prs
# ---------------------------------------------------------------------------


def _summarize_pr_ci(rollup: Any) -> str:
    if not isinstance(rollup, list) or not rollup:
        return "none"
    has_failure = False
    has_pending = False
    for entry in rollup:
        if not isinstance(entry, dict):
            continue
        conclusion = str(entry.get("conclusion") or "").upper()
        status = str(entry.get("status") or "").upper()
        state = str(entry.get("state") or "").upper()
        if conclusion in ("FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"):
            has_failure = True
        elif state in ("FAILURE", "ERROR"):
            has_failure = True
        elif status in ("QUEUED", "IN_PROGRESS", "PENDING", "WAITING", "REQUESTED"):
            has_pending = True
        elif state == "PENDING":
            has_pending = True
    if has_failure:
        return "failing"
    if has_pending:
        return "pending"
    return "passing"


def collect_github_issues_prs(
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    repo: str | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Collect open GitHub issue & PR metadata counts only (never bodies or emails)."""
    ref_now = _utc_now(now)
    collected_at = _iso_utc(ref_now)
    errors: dict[str, str] = {}

    issue_cmd = _gh_cmd(
        ["issue", "list", "--state", "open", "--limit", "500", "--json", "number,labels,milestone,createdAt,updatedAt"],
        repo,
    )
    issue_res = run_cmd(issue_cmd, repo_root)
    issues_section: dict[str, Any]
    if issue_res.returncode == 0:
        try:
            issues = json.loads(issue_res.stdout or "[]")
            if not isinstance(issues, list):
                raise ValueError("expected JSON list")
        except (json.JSONDecodeError, ValueError) as exc:
            errors["issues"] = f"invalid JSON from gh issue list: {exc}"
            issues_section = {"available": False, "reason": errors["issues"]}
        else:
            by_milestone: dict[str, int] = {}
            by_triage: dict[str, int] = {label: 0 for label in TRIAGE_LABELS}
            unlabeled_triage = 0
            by_label: dict[str, int] = {}
            age_buckets = {"<7d": 0, "7d_to_30d": 0, "30d_to_90d": 0, ">90d": 0}

            for item in issues:
                if not isinstance(item, dict):
                    continue
                ms = item.get("milestone")
                ms_title = str(ms.get("title")) if isinstance(ms, dict) and ms.get("title") else "none"
                by_milestone[ms_title] = by_milestone.get(ms_title, 0) + 1

                raw_labels = item.get("labels") or []
                label_names = [
                    str(lbl.get("name"))
                    for lbl in raw_labels
                    if isinstance(lbl, dict) and lbl.get("name")
                ]
                matched_triage = False
                for name in label_names:
                    by_label[name] = by_label.get(name, 0) + 1
                    if name in by_triage:
                        by_triage[name] += 1
                        matched_triage = True
                if not matched_triage:
                    unlabeled_triage += 1

                created = _parse_iso(item.get("createdAt"))
                if created is not None:
                    age_days = max(0.0, (ref_now - created).total_seconds() / 86400.0)
                    if age_days < 7:
                        age_buckets["<7d"] += 1
                    elif age_days < 30:
                        age_buckets["7d_to_30d"] += 1
                    elif age_days < 90:
                        age_buckets["30d_to_90d"] += 1
                    else:
                        age_buckets[">90d"] += 1

            by_triage["unlabeled_triage"] = unlabeled_triage
            top_labels = dict(
                sorted(by_label.items(), key=lambda kv: (-kv[1], kv[0]))[:25]
            )
            issues_section = {
                "available": True,
                "open_total": len(issues),
                "by_milestone": dict(sorted(by_milestone.items())),
                "by_triage_label": by_triage,
                "top_labels": top_labels,
                "age_buckets": age_buckets,
            }
    else:
        errors["issues"] = (issue_res.stderr or issue_res.stdout or f"gh exited {issue_res.returncode}").strip()[:200]
        issues_section = {"available": False, "reason": errors["issues"]}

    pr_cmd = _gh_cmd(
        [
            "pr",
            "list",
            "--state",
            "open",
            "--limit",
            "200",
            "--json",
            "number,createdAt,updatedAt,isDraft,mergeable,reviewDecision,statusCheckRollup,baseRefName",
        ],
        repo,
    )
    pr_res = run_cmd(pr_cmd, repo_root)
    prs_section: dict[str, Any]
    if pr_res.returncode == 0:
        try:
            prs = json.loads(pr_res.stdout or "[]")
            if not isinstance(prs, list):
                raise ValueError("expected JSON list")
        except (json.JSONDecodeError, ValueError) as exc:
            errors["pull_requests"] = f"invalid JSON from gh pr list: {exc}"
            prs_section = {"available": False, "reason": errors["pull_requests"]}
        else:
            draft_count = 0
            age_buckets = {"<1d": 0, "1d_to_7d": 0, "7d_to_30d": 0, ">30d": 0}
            mergeability: dict[str, int] = {"MERGEABLE": 0, "CONFLICTING": 0, "UNKNOWN": 0}
            review_decision: dict[str, int] = {
                "APPROVED": 0,
                "CHANGES_REQUESTED": 0,
                "REVIEW_REQUIRED": 0,
                "NONE": 0,
            }
            ci_summary: dict[str, int] = {"passing": 0, "failing": 0, "pending": 0, "none": 0}
            by_base: dict[str, int] = {}

            for pr in prs:
                if not isinstance(pr, dict):
                    continue
                if pr.get("isDraft"):
                    draft_count += 1
                base = str(pr.get("baseRefName") or "unknown")
                by_base[base] = by_base.get(base, 0) + 1

                m_state = str(pr.get("mergeable") or "UNKNOWN").upper()
                if m_state not in mergeability:
                    m_state = "UNKNOWN"
                mergeability[m_state] += 1

                r_state = str(pr.get("reviewDecision") or "NONE").upper()
                if r_state not in review_decision:
                    r_state = "NONE"
                review_decision[r_state] += 1

                ci_state = _summarize_pr_ci(pr.get("statusCheckRollup"))
                ci_summary[ci_state] += 1

                created = _parse_iso(pr.get("createdAt"))
                if created is not None:
                    age_days = max(0.0, (ref_now - created).total_seconds() / 86400.0)
                    if age_days < 1:
                        age_buckets["<1d"] += 1
                    elif age_days < 7:
                        age_buckets["1d_to_7d"] += 1
                    elif age_days < 30:
                        age_buckets["7d_to_30d"] += 1
                    else:
                        age_buckets[">30d"] += 1

            prs_section = {
                "available": True,
                "open_total": len(prs),
                "draft_count": draft_count,
                "ready_count": len(prs) - draft_count,
                "age_buckets": age_buckets,
                "by_base_branch": dict(sorted(by_base.items())),
                "mergeability": mergeability,
                "review_decision": review_decision,
                "ci_summary": ci_summary,
            }
    else:
        errors["pull_requests"] = (pr_res.stderr or pr_res.stdout or f"gh exited {pr_res.returncode}").strip()[:200]
        prs_section = {"available": False, "reason": errors["pull_requests"]}

    payload: dict[str, Any] = {
        "stream": "github_issues_prs",
        "collected_at": collected_at,
        "available": bool(issues_section.get("available") or prs_section.get("available")),
        "issues": issues_section,
        "pull_requests": prs_section,
    }
    if errors:
        payload["errors"] = errors
    return payload


# ---------------------------------------------------------------------------
# Stream 4: build_bundle_metrics
# ---------------------------------------------------------------------------


def _collect_ui_dist_metrics(repo_root: Path) -> dict[str, Any]:
    dist_dir = repo_root / "ui" / "dist"
    if not dist_dir.is_dir():
        return {"available": False, "reason": "ui/dist directory not present"}

    files: list[tuple[str, int]] = []
    by_ext: dict[str, int] = {}
    for path in sorted(dist_dir.rglob("*")):
        if not path.is_file():
            continue
        size = path.stat().st_size
        rel = path.relative_to(dist_dir).as_posix()
        files.append((rel, size))
        ext = path.suffix.lower() or "(no_ext)"
        by_ext[ext] = by_ext.get(ext, 0) + size

    total_bytes = sum(size for _, size in files)
    largest = [
        {"path": rel, "bytes": size}
        for rel, size in sorted(files, key=lambda item: (-item[1], item[0]))[:10]
    ]
    return {
        "available": True,
        "asset_count": len(files),
        "total_bytes": total_bytes,
        "by_extension_bytes": dict(sorted(by_ext.items())),
        "largest_chunks": largest,
    }


def _parse_sccache_stats_text(output: str) -> dict[str, Any]:
    def _extract_int(pattern: str) -> int | None:
        m = re.search(pattern, output, re.MULTILINE)
        return int(m.group(1)) if m else None

    compile_requests = _extract_int(r"^Compile requests\s+(\d+)")
    cache_hits = _extract_int(r"^Cache hits\s+(\d+)")
    cache_misses = _extract_int(r"^Cache misses\s+(\d+)")
    rate_match = re.search(r"^Cache hits rate\s+([0-9]+(?:\.[0-9]+)?)\s*%", output, re.MULTILINE)
    hit_rate: float | None = float(rate_match.group(1)) if rate_match else None
    if hit_rate is None and cache_hits is not None and cache_misses is not None:
        denom = cache_hits + cache_misses
        hit_rate = round((cache_hits / denom) * 100.0, 2) if denom > 0 else None

    return {
        "available": True,
        "compile_requests": compile_requests,
        "cache_hits": cache_hits,
        "cache_misses": cache_misses,
        "hit_rate_percent": hit_rate,
    }


def _collect_sccache_metrics(
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
) -> dict[str, Any]:
    res = run_cmd(["sccache", "--show-stats"], repo_root)
    if res.returncode != 0:
        return {
            "available": False,
            "reason": (res.stderr or res.stdout or f"sccache exited {res.returncode}").strip()[:200],
        }
    text = res.stdout.strip()
    if text.startswith("{"):
        try:
            parsed = json.loads(text)
            stats = parsed.get("stats") if isinstance(parsed, dict) else None
            if isinstance(stats, dict):
                hits = sum(
                    int(v) for v in (stats.get("cache_hits", {}).get("counts") or {}).values()
                ) if isinstance(stats.get("cache_hits"), dict) else None
                misses = sum(
                    int(v) for v in (stats.get("cache_misses", {}).get("counts") or {}).values()
                ) if isinstance(stats.get("cache_misses"), dict) else None
                denom = (hits or 0) + (misses or 0)
                hit_rate = round((hits / denom) * 100.0, 2) if hits is not None and denom > 0 else None
                return {
                    "available": True,
                    "compile_requests": stats.get("compile_requests"),
                    "cache_hits": hits,
                    "cache_misses": misses,
                    "hit_rate_percent": hit_rate,
                }
        except (json.JSONDecodeError, TypeError, ValueError):
            pass
    return _parse_sccache_stats_text(res.stdout)


def _collect_latest_release_metrics(
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    repo: str | None = None,
) -> dict[str, Any]:
    cmd = _gh_cmd(["release", "view", "--json", "tagName,publishedAt,isPrerelease,assets"], repo)
    res = run_cmd(cmd, repo_root)
    if res.returncode != 0:
        return {
            "available": False,
            "reason": (res.stderr or res.stdout or f"gh release view exited {res.returncode}").strip()[:200],
        }
    try:
        release = json.loads(res.stdout or "{}")
    except json.JSONDecodeError as exc:
        return {"available": False, "reason": f"invalid JSON from gh release view: {exc}"}
    if not isinstance(release, dict):
        return {"available": False, "reason": "unexpected response from gh release view"}

    assets_out: list[dict[str, Any]] = []
    for asset in release.get("assets") or []:
        if not isinstance(asset, dict):
            continue
        assets_out.append(
            {
                "name": str(asset.get("name") or ""),
                "size_bytes": int(asset.get("size") or 0),
                "content_type": asset.get("contentType"),
            }
        )
    assets_out.sort(key=lambda item: (-item["size_bytes"], item["name"]))
    total_bytes = sum(item["size_bytes"] for item in assets_out)
    return {
        "available": True,
        "tag_name": release.get("tagName"),
        "published_at": release.get("publishedAt"),
        "is_prerelease": bool(release.get("isPrerelease")),
        "asset_count": len(assets_out),
        "total_bytes": total_bytes,
        "assets": assets_out,
    }


def collect_build_bundle_metrics(
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    repo: str | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Collect ui/dist bundle metrics, sccache stats, and latest release asset sizes."""
    return {
        "stream": "build_bundle_metrics",
        "collected_at": _iso_utc(_utc_now(now)),
        "ui_dist": _collect_ui_dist_metrics(repo_root),
        "sccache": _collect_sccache_metrics(repo_root, run_cmd=run_cmd),
        "latest_release": _collect_latest_release_metrics(repo_root, run_cmd=run_cmd, repo=repo),
    }


# ---------------------------------------------------------------------------
# Stream 5: redacted_e2e_debug
# ---------------------------------------------------------------------------


def parse_e2e_report_markdown(text: str) -> dict[str, Any]:
    """Parse scripts/e2e/runner.py REPORT.md into scenario pass/fail/duration JSON."""
    scenarios: list[dict[str, Any]] = []
    perf: dict[str, dict[str, str | float]] = {}
    in_perf_section = False

    for raw_line in text.splitlines():
        line = raw_line.strip()
        if line.startswith("## "):
            heading = line[3:].strip().lower()
            in_perf_section = heading in ("rendimiento", "performance")
            continue

        if in_perf_section:
            if not line.startswith("|") or line.startswith("|---") or "Escenario" in line or "Scenario" in line:
                continue
            m_perf = E2E_PERF_ROW_PATTERN.match(line)
            if m_perf:
                sc_name = m_perf.group(1).strip()
                metric = m_perf.group(2).strip()
                val_raw = m_perf.group(3).strip()
                val: str | float
                try:
                    val = float(val_raw)
                except ValueError:
                    val = "[redacted]" if check_redaction_safe(val_raw) else val_raw
                perf.setdefault(sc_name, {})[metric] = val
            continue

        m = E2E_TABLE_ROW_PATTERN.match(line)
        if m:
            name = m.group(1).strip()
            status = m.group(2).lower()
            duration_val = float(m.group(3))
            unit = m.group(4).lower()
            duration_s = round(duration_val / 1000.0, 3) if unit == "ms" else round(duration_val, 3)
            detail_raw = m.group(5).strip()
            detail = "[redacted]" if check_redaction_safe(detail_raw) else detail_raw
            scenarios.append(
                {
                    "name": name,
                    "status": status,
                    "duration_s": duration_s,
                    "detail": detail,
                }
            )

    counts = {"passed": 0, "failed": 0, "xfail": 0, "xpass": 0, "skipped": 0}
    total_duration = 0.0
    for sc in scenarios:
        st = sc["status"]
        if st in counts:
            counts[st] += 1
        total_duration += float(sc["duration_s"])

    total = len(scenarios)
    summary = {
        "total": total,
        **counts,
        "total_duration_s": round(total_duration, 3),
        "pass_rate": round(counts["passed"] / total, 4) if total else None,
    }
    return {"summary": summary, "scenarios": scenarios, "perf": perf}


def collect_redacted_e2e_debug(
    repo_root: Path,
    *,
    report_path: Path | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Parse e2e-out/REPORT.md (or --e2e-report) into redacted scenario telemetry."""
    collected_at = _iso_utc(_utc_now(now))
    target = report_path if report_path is not None else (repo_root / "e2e-out" / "REPORT.md")
    if not target.is_file():
        return {
            "stream": "redacted_e2e_debug",
            "collected_at": collected_at,
            "available": False,
            "reason": f"report not present ({target.name})",
            "summary": {
                "total": 0,
                "passed": 0,
                "failed": 0,
                "xfail": 0,
                "xpass": 0,
                "skipped": 0,
                "total_duration_s": 0.0,
                "pass_rate": None,
            },
            "scenarios": [],
            "perf": {},
        }

    text = target.read_text(encoding="utf-8")
    parsed = parse_e2e_report_markdown(text)
    try:
        rel_report = target.resolve().relative_to(repo_root.resolve()).as_posix()
    except ValueError:
        rel_report = target.name
    return {
        "stream": "redacted_e2e_debug",
        "collected_at": collected_at,
        "available": True,
        "report_name": rel_report,
        "summary": parsed["summary"],
        "scenarios": parsed["scenarios"],
        "perf": parsed["perf"],
    }


def collect_stream(
    stream: str,
    repo_root: Path,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    repo: str | None = None,
    e2e_report: Path | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    if stream == "ci_e2e_telemetry":
        return collect_ci_e2e_telemetry(repo_root, run_cmd=run_cmd, repo=repo, now=now)
    if stream == "code_health_ratchets":
        return collect_code_health_ratchets(repo_root, now=now)
    if stream == "github_issues_prs":
        return collect_github_issues_prs(repo_root, run_cmd=run_cmd, repo=repo, now=now)
    if stream == "build_bundle_metrics":
        return collect_build_bundle_metrics(repo_root, run_cmd=run_cmd, repo=repo, now=now)
    if stream == "redacted_e2e_debug":
        return collect_redacted_e2e_debug(repo_root, report_path=e2e_report, now=now)
    raise ValueError(f"unknown stream: {stream}")


# ---------------------------------------------------------------------------
# Stitch CLI payloads, schema validation, rolling sync, and safe report upload
# ---------------------------------------------------------------------------


def resolve_stitch_bin(explicit: str | None = None) -> str | None:
    if explicit:
        return explicit
    env_bin = os.environ.get("STITCH_BIN")
    if env_bin:
        return env_bin
    found = shutil.which("stitch")
    if found:
        return found
    local_bin = Path.home() / ".local" / "bin" / "stitch"
    if local_bin.is_file() and os.access(local_bin, os.X_OK):
        return str(local_bin)
    return None


def _build_context_body(
    stream: str,
    data: Mapping[str, Any],
    *,
    expire_days: float | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    ref_now = _utc_now(now)
    body: dict[str, Any] = {
        "dataSource": f"syncify.{stream}",
        "description": STREAM_DESCRIPTIONS[stream],
        "data": dict(data),
        "schema": json.dumps(STREAM_SCHEMAS[stream], separators=(",", ":"), sort_keys=True),
        "annotations": {
            "project": "syncify",
            "schema_version": "1",
            "syncify_stream": stream,
            "collected_at": str(data.get("collected_at") or _iso_utc(ref_now)),
        },
    }
    if expire_days is not None:
        if expire_days <= 0:
            raise ValueError("--expire-days must be greater than 0")
        body["expireTime"] = _iso_utc(ref_now + timedelta(days=expire_days))
    return body


def build_create_payload(
    stream: str,
    data: Mapping[str, Any],
    *,
    workspace: str,
    expire_days: float | None = None,
    dry_run: bool = False,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Build a payload conforming strictly to `stitch create context --schema`."""
    payload: dict[str, Any] = {
        "resource": "context",
        "workspace": workspace,
        "body": _build_context_body(stream, data, expire_days=expire_days, now=now),
    }
    if dry_run:
        payload["dryRun"] = True
    assert_redaction_safe(json.dumps(payload, ensure_ascii=False), label=f"stream:{stream}")
    return payload


def build_edit_payload(
    context_id: str,
    stream: str,
    data: Mapping[str, Any],
    *,
    workspace: str,
    expire_days: float | None = None,
    dry_run: bool = False,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Build a payload conforming strictly to `stitch edit context --schema`."""
    if not context_id:
        raise ValueError("context_id must be non-empty for edit payload")
    payload: dict[str, Any] = {
        "resource": "context",
        "id": context_id,
        "workspace": workspace,
        "body": _build_context_body(stream, data, expire_days=expire_days, now=now),
    }
    if dry_run:
        payload["dryRun"] = True
    assert_redaction_safe(json.dumps(payload, ensure_ascii=False), label=f"stream:{stream}")
    return payload


def validate_schema_dict(schema: Mapping[str, Any], *, verb: str) -> list[str]:
    """Validate a Stitch CLI JSON Schema object for create/edit context compatibility."""
    issues: list[str] = []
    props = schema.get("properties")
    if not isinstance(props, Mapping):
        return [f"{verb}: missing top-level properties"]

    expected_top = EXPECTED_CREATE_TOP_KEYS if verb == "create" else EXPECTED_EDIT_TOP_KEYS
    missing_top = sorted(expected_top - set(props.keys()))
    if missing_top:
        issues.append(f"{verb}: missing top-level properties {missing_top}")

    resource_prop = props.get("resource")
    if not isinstance(resource_prop, Mapping) or resource_prop.get("const") != "context":
        issues.append(f"{verb}: resource.const is not 'context'")

    body_prop = props.get("body")
    if not isinstance(body_prop, Mapping) or not isinstance(body_prop.get("properties"), Mapping):
        issues.append(f"{verb}: missing body.properties")
    else:
        missing_body = sorted(EXPECTED_CREATE_BODY_KEYS - set(body_prop["properties"].keys()))
        if missing_body:
            issues.append(f"{verb}: missing body properties {missing_body}")
    return issues


def validate_stitch_schemas(
    stitch_bin: str,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    cwd: Path | None = None,
) -> dict[str, Any]:
    """Run `stitch create context --schema` and `stitch edit context --schema` and verify."""
    issues: list[str] = []
    titles: dict[str, str] = {}
    for verb in ("create", "edit"):
        res = run_cmd([stitch_bin, verb, "context", "--schema"], cwd)
        if res.returncode != 0:
            err = (res.stderr or res.stdout or f"exit {res.returncode}").strip()
            raise StitchCLIError(f"stitch {verb} context --schema failed: {err}")
        try:
            schema = json.loads(res.stdout)
        except json.JSONDecodeError as exc:
            raise StitchCLIError(f"stitch {verb} context --schema returned invalid JSON: {exc}") from exc
        if not isinstance(schema, dict):
            raise StitchCLIError(f"stitch {verb} context --schema did not return a JSON object")
        titles[verb] = str(schema.get("title") or "")
        issues.extend(validate_schema_dict(schema, verb=verb))
    if issues:
        raise StitchCLIError("Stitch CLI schema incompatibility: " + "; ".join(issues))
    return {"compatible": True, "titles": titles}


def _extract_context_items(raw: Any) -> tuple[list[dict[str, Any]], str | None]:
    next_token: str | None = None
    items: Any = []
    if isinstance(raw, list):
        items = raw
    elif isinstance(raw, dict):
        data = raw.get("data")
        if isinstance(data, dict):
            items = data.get("items") or data.get("contexts") or []
            if data.get("isTruncated"):
                next_token = data.get("nextPageToken") or data.get("pageToken")
        elif isinstance(data, list):
            items = data
        else:
            items = raw.get("items") or raw.get("contexts") or []
            next_token = raw.get("nextPageToken") or raw.get("pageToken")
    return [item for item in items if isinstance(item, dict)], (str(next_token) if next_token else None)


def _extract_context_id(item: Mapping[str, Any]) -> str | None:
    cid = item.get("id")
    if isinstance(cid, str) and cid.strip():
        return cid.strip()
    name = item.get("name")
    if isinstance(name, str) and "/contexts/" in name:
        return name.rsplit("/contexts/", 1)[-1].strip() or None
    return None


def find_existing_stream_contexts(
    stitch_bin: str,
    workspace: str,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    cwd: Path | None = None,
    max_pages: int = 20,
) -> dict[str, str]:
    """Inspect `stitch find context --json -w <workspace>` and map syncify_stream -> id."""
    matches: dict[str, tuple[str, str]] = {}
    page_token: str | None = None

    for _ in range(max_pages):
        cmd = [stitch_bin, "find", "context", "--json", "-w", workspace, "--page-size", "100"]
        if page_token:
            cmd.extend(["--page-token", page_token])
        res = run_cmd(cmd, cwd)
        if res.returncode != 0:
            err = (res.stderr or res.stdout or f"exit {res.returncode}").strip()
            raise StitchCLIError(f"stitch find context failed: {err}")
        try:
            parsed = json.loads(res.stdout or "{}")
        except json.JSONDecodeError as exc:
            raise StitchCLIError(f"stitch find context returned invalid JSON: {exc}") from exc

        items, next_token = _extract_context_items(parsed)
        for item in items:
            annotations = item.get("annotations")
            if not isinstance(annotations, Mapping):
                continue
            stream_name = annotations.get("syncify_stream")
            if not isinstance(stream_name, str) or not stream_name:
                continue
            cid = _extract_context_id(item)
            if not cid:
                continue
            sort_key = str(item.get("updateTime") or item.get("createTime") or "")
            prev = matches.get(stream_name)
            if prev is None or sort_key >= prev[0]:
                matches[stream_name] = (sort_key, cid)

        if not next_token:
            break
        page_token = next_token

    return {stream: cid for stream, (_, cid) in matches.items()}


def sync_stream(
    stitch_bin: str,
    stream: str,
    data: Mapping[str, Any],
    *,
    workspace: str,
    mode: str = "rolling",
    existing_contexts: Mapping[str, str] | None = None,
    expire_days: float | None = None,
    dry_run: bool = False,
    run_cmd: CommandRunner = default_run_cmd,
    cwd: Path | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """Send a single stream to Stitch via create or rolling edit."""
    existing_id = existing_contexts.get(stream) if (mode == "rolling" and existing_contexts) else None
    if existing_id:
        action = "edit"
        payload = build_edit_payload(
            existing_id,
            stream,
            data,
            workspace=workspace,
            expire_days=expire_days,
            dry_run=dry_run,
            now=now,
        )
        cmd = [stitch_bin, "edit", "context", existing_id, "--json", json.dumps(payload, separators=(",", ":"))]
    else:
        action = "create"
        payload = build_create_payload(
            stream,
            data,
            workspace=workspace,
            expire_days=expire_days,
            dry_run=dry_run,
            now=now,
        )
        cmd = [stitch_bin, "create", "context", "--json", json.dumps(payload, separators=(",", ":"))]

    res = run_cmd(cmd, cwd)
    if res.returncode != 0:
        err = (res.stderr or res.stdout or f"exit {res.returncode}").strip()
        raise StitchCLIError(f"stitch {action} context failed for {stream}: {err}")

    cli_response: Any
    try:
        cli_response = json.loads(res.stdout) if res.stdout.strip() else {}
    except json.JSONDecodeError:
        cli_response = {"raw": res.stdout.strip()}

    return {
        "stream": stream,
        "action": action,
        "context_id": existing_id,
        "dry_run": dry_run,
        "payload": payload,
        "response": cli_response,
    }


def upload_redacted_report(
    stitch_bin: str,
    report_path: Path,
    *,
    workspace: str,
    dry_run: bool = False,
    description: str | None = None,
    run_cmd: CommandRunner = default_run_cmd,
    cwd: Path | None = None,
) -> dict[str, Any]:
    """Fail-closed redaction gate followed by `stitch upload file <path>`."""
    violations = check_file_redaction_safe(report_path)
    if violations:
        summary = "; ".join(violations[:10])
        more = f" (+{len(violations) - 10} more)" if len(violations) > 10 else ""
        raise RedactionError(
            f"Refusing to upload {report_path.name}; redaction check failed: {summary}{more}"
        )

    cmd = [
        stitch_bin,
        "upload",
        "file",
        str(report_path),
        "-w",
        workspace,
        "--description",
        description or f"Redacted Syncify E2E report ({report_path.name})",
        "--json",
    ]
    if dry_run:
        cmd.append("--dry-run")

    res = run_cmd(cmd, cwd)
    if res.returncode != 0:
        err = (res.stderr or res.stdout or f"exit {res.returncode}").strip()
        raise StitchCLIError(f"stitch upload file failed: {err}")

    try:
        cli_response = json.loads(res.stdout) if res.stdout.strip() else {}
    except json.JSONDecodeError:
        cli_response = {"raw": res.stdout.strip()}

    return {
        "action": "upload_file",
        "file": report_path.name,
        "dry_run": dry_run,
        "response": cli_response,
    }


def parse_streams_arg(value: str) -> list[str]:
    raw = value.strip()
    if raw.lower() == "all":
        return list(ALL_STREAMS)
    chosen: list[str] = []
    for part in raw.split(","):
        name = part.strip()
        if not name:
            continue
        if name not in ALL_STREAMS:
            valid = ", ".join(ALL_STREAMS)
            raise ValueError(f"unknown stream {name!r}; expected one of: {valid}, all")
        if name not in chosen:
            chosen.append(name)
    if not chosen:
        raise ValueError("--streams must select at least one stream")
    return chosen


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Sync Syncify project telemetry streams to a Stitch Loop workspace."
    )
    parser.add_argument(
        "--streams",
        default=None,
        help=f"Comma-separated streams or 'all'. Valid: {', '.join(ALL_STREAMS)}",
    )
    parser.add_argument(
        "--mode",
        choices=("rolling", "create"),
        default="rolling",
        help="rolling updates existing syncify_stream contexts in place (default); create always creates new contexts.",
    )
    parser.add_argument(
        "--workspace",
        default=None,
        help=f"Stitch workspace ID (default: STITCH_WORKSPACE env or {DEFAULT_WORKSPACE}).",
    )
    parser.add_argument(
        "--repo",
        default=None,
        help="GitHub owner/repo for gh commands (default: GITHUB_REPOSITORY env or current git remote).",
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=DEFAULT_REPO_ROOT,
        help="Path to the Syncify repository root.",
    )
    parser.add_argument(
        "--e2e-report",
        type=Path,
        default=None,
        help="Override path to E2E REPORT.md for the redacted_e2e_debug stream.",
    )
    parser.add_argument(
        "--upload-report",
        type=Path,
        default=None,
        help="Upload a redacted report file via `stitch upload file` after fail-closed redaction checks.",
    )
    parser.add_argument(
        "--expire-days",
        type=float,
        default=None,
        help="Optional context TTL in days (encoded as RFC3339 body.expireTime).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Pass dryRun=true to Stitch CLI so payloads validate against the live schema without mutating.",
    )
    parser.add_argument(
        "--print-payloads",
        action="store_true",
        help="Print constructed Stitch JSON payloads to stdout for inspection.",
    )
    parser.add_argument(
        "--validate-schema",
        action="store_true",
        help="Verify compatibility with `stitch create context --schema` and `stitch edit context --schema`.",
    )
    parser.add_argument(
        "--stitch-bin",
        default=None,
        help="Path to the stitch CLI executable (default: STITCH_BIN, PATH, or ~/.local/bin/stitch).",
    )
    return parser


def main(
    argv: Sequence[str] | None = None,
    *,
    run_cmd: CommandRunner = default_run_cmd,
    now: datetime | None = None,
) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)

    repo_root = args.repo_root.resolve()
    workspace = args.workspace or os.environ.get("STITCH_WORKSPACE") or DEFAULT_WORKSPACE
    repo = args.repo or os.environ.get("GITHUB_REPOSITORY") or None

    stitch_bin = resolve_stitch_bin(args.stitch_bin)
    if not stitch_bin:
        print(
            "stitch-context-sync: stitch CLI not found (install @google/stitch or pass --stitch-bin)",
            file=sys.stderr,
        )
        return 2

    if args.expire_days is not None and args.expire_days <= 0:
        print("stitch-context-sync: --expire-days must be > 0", file=sys.stderr)
        return 2

    if args.validate_schema:
        try:
            schema_report = validate_stitch_schemas(stitch_bin, run_cmd=run_cmd, cwd=repo_root)
        except StitchCLIError as exc:
            print(f"stitch-context-sync: {exc}", file=sys.stderr)
            return 1
        print(json.dumps({"schema_validation": schema_report}, indent=2))
        if args.streams is None and args.upload_report is None:
            return 0

    if args.upload_report is not None:
        try:
            upload_res = upload_redacted_report(
                stitch_bin,
                args.upload_report,
                workspace=workspace,
                dry_run=args.dry_run,
                run_cmd=run_cmd,
                cwd=repo_root,
            )
        except (RedactionError, StitchCLIError) as exc:
            print(f"stitch-context-sync: {exc}", file=sys.stderr)
            return 1
        print(json.dumps(upload_res, indent=2))
        if args.streams is None:
            return 0

    streams_spec = args.streams if args.streams is not None else "all"
    try:
        selected_streams = parse_streams_arg(streams_spec)
    except ValueError as exc:
        print(f"stitch-context-sync: {exc}", file=sys.stderr)
        return 2

    existing_contexts: dict[str, str] = {}
    if args.mode == "rolling":
        try:
            existing_contexts = find_existing_stream_contexts(
                stitch_bin, workspace, run_cmd=run_cmd, cwd=repo_root
            )
        except StitchCLIError as exc:
            if args.dry_run:
                print(
                    f"stitch-context-sync: warning: rolling lookup skipped in dry-run ({exc})",
                    file=sys.stderr,
                )
            else:
                print(f"stitch-context-sync: {exc}", file=sys.stderr)
                return 1

    results: list[dict[str, Any]] = []
    for stream in selected_streams:
        try:
            data = collect_stream(
                stream,
                repo_root,
                run_cmd=run_cmd,
                repo=repo,
                e2e_report=args.e2e_report,
                now=now,
            )
            res = sync_stream(
                stitch_bin,
                stream,
                data,
                workspace=workspace,
                mode=args.mode,
                existing_contexts=existing_contexts,
                expire_days=args.expire_days,
                dry_run=args.dry_run,
                run_cmd=run_cmd,
                cwd=repo_root,
                now=now,
            )
        except (RedactionError, StitchCLIError, ValueError) as exc:
            print(f"stitch-context-sync: {exc}", file=sys.stderr)
            return 1

        if args.print_payloads:
            print(json.dumps(res["payload"], indent=2, ensure_ascii=False))
        results.append(
            {
                "stream": res["stream"],
                "action": res["action"],
                "context_id": res["context_id"],
                "dry_run": res["dry_run"],
            }
        )

    print(
        json.dumps(
            {
                "workspace": workspace,
                "mode": args.mode,
                "dry_run": args.dry_run,
                "synced": results,
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
