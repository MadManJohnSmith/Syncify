#!/usr/bin/env python3
"""Static lint gate rejecting unpinned `npm install` commands in GitHub workflows.

Ensures CI workflows install Node packages reproducibly via `npm ci` against a
committed lockfile with integrity hashes, and verifies `tools/stitch-cli/` pins
`@google/stitch` cleanly for `.github/workflows/stitch-context.yml`.
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path
from typing import Any

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"
STITCH_CLI_DIR = REPO_ROOT / "tools" / "stitch-cli"

# Matches `npm install` or `npm i` (including flags like `--prefix <dir>` or `-g`
# between `npm` and `install`/`i`) as a shell command, ignoring shell comments.
_NPM_INSTALL_RE = re.compile(
    r"(?:^|[;&|]\s*|\$\(\s*)npm\s+(?:(?:--?[A-Za-z0-9_-]+(?:\s+[^\s;&|]+)?)\s+)*(?:install|i)(?:\s|$)"
)
_EXACT_SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")


def find_unpinned_npm_installs(run_script: str) -> list[str]:
    """Return any non-comment lines in a workflow `run:` script invoking `npm install`/`npm i`."""
    violations: list[str] = []
    for raw_line in run_script.splitlines():
        stripped = raw_line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        # Strip inline shell comments outside quotes (best-effort for workflow scripts).
        code_part = re.sub(r"\s+#.*$", "", stripped)
        if _NPM_INSTALL_RE.search(code_part):
            violations.append(stripped)
    return violations


def _iter_workflow_run_steps(workflow_data: Any) -> list[tuple[str, str, str]]:
    """Yield (job_id, step_name, run_script) for every `run:` step in a parsed workflow."""
    if not isinstance(workflow_data, dict):
        return []
    jobs = workflow_data.get("jobs")
    if not isinstance(jobs, dict):
        return []
    results: list[tuple[str, str, str]] = []
    for job_id, job in jobs.items():
        if not isinstance(job, dict):
            continue
        steps = job.get("steps")
        if not isinstance(steps, list):
            continue
        for idx, step in enumerate(steps):
            if not isinstance(step, dict):
                continue
            run_script = step.get("run")
            if isinstance(run_script, str):
                step_name = str(step.get("name") or f"step[{idx}]")
                results.append((str(job_id), step_name, run_script))
    return results


class WorkflowNpmPinningTests(unittest.TestCase):
    def test_detector_flags_npm_install_and_allows_npm_ci(self) -> None:
        self.assertTrue(find_unpinned_npm_installs("npm install -g @google/stitch"))
        self.assertTrue(find_unpinned_npm_installs("npm --prefix tools/stitch-cli install"))
        self.assertTrue(find_unpinned_npm_installs("set -e && npm i foo"))
        self.assertEqual(
            find_unpinned_npm_installs("npm --prefix tools/stitch-cli ci --ignore-scripts"),
            [],
        )
        self.assertEqual(
            find_unpinned_npm_installs("# npm install -g @google/stitch\nnpm ci"),
            [],
        )
        self.assertEqual(
            find_unpinned_npm_installs("npm audit --json > out.json || true"),
            [],
        )

    def test_no_workflow_uses_npm_install(self) -> None:
        workflow_files = sorted(
            list(WORKFLOWS_DIR.glob("*.yml")) + list(WORKFLOWS_DIR.glob("*.yaml"))
        )
        self.assertTrue(workflow_files, "expected workflow files under .github/workflows/")
        findings: list[str] = []
        for wf_path in workflow_files:
            parsed = yaml.safe_load(wf_path.read_text(encoding="utf-8"))
            for job_id, step_name, run_script in _iter_workflow_run_steps(parsed):
                for line in find_unpinned_npm_installs(run_script):
                    findings.append(f"{wf_path.name} [{job_id} / {step_name}]: {line}")
        self.assertEqual(
            findings,
            [],
            "Unpinned `npm install` found in GitHub workflows (use `npm ci` with a committed lockfile):\n"
            + "\n".join(findings),
        )

    def test_stitch_cli_lockfile_is_exact_and_has_sha512_integrity(self) -> None:
        pkg_path = STITCH_CLI_DIR / "package.json"
        lock_path = STITCH_CLI_DIR / "package-lock.json"
        self.assertTrue(pkg_path.is_file(), "tools/stitch-cli/package.json must exist")
        self.assertTrue(lock_path.is_file(), "tools/stitch-cli/package-lock.json must exist")

        pkg = json.loads(pkg_path.read_text(encoding="utf-8"))
        stitch_version = pkg.get("dependencies", {}).get("@google/stitch", "")
        self.assertRegex(
            stitch_version,
            _EXACT_SEMVER_RE,
            f"@google/stitch in tools/stitch-cli/package.json must be an exact version, got {stitch_version!r}",
        )

        lock = json.loads(lock_path.read_text(encoding="utf-8"))
        packages = lock.get("packages", {})
        self.assertIn("node_modules/@google/stitch", packages)
        self.assertEqual(packages["node_modules/@google/stitch"].get("version"), stitch_version)
        for pkg_key, meta in packages.items():
            if pkg_key == "":
                continue
            integrity = meta.get("integrity", "")
            self.assertTrue(
                isinstance(integrity, str) and integrity.startswith("sha512-"),
                f"{pkg_key} in tools/stitch-cli/package-lock.json is missing a sha512 integrity hash",
            )

    def test_stitch_context_workflow_uses_pinned_ci_and_local_bin(self) -> None:
        wf_path = WORKFLOWS_DIR / "stitch-context.yml"
        text = wf_path.read_text(encoding="utf-8")
        self.assertIn("npm --prefix tools/stitch-cli ci --ignore-scripts", text)
        self.assertIn("./tools/stitch-cli/node_modules/.bin/stitch enable loop", text)
        self.assertIn(
            "STITCH_BIN: ${{ github.workspace }}/tools/stitch-cli/node_modules/.bin/stitch",
            text,
        )


if __name__ == "__main__":
    unittest.main()
