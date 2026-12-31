#!/usr/bin/env python3
"""Unit tests for Actions cache pruning and workflow cache consolidation."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"
PRUNE_SCRIPT_PATH = REPO_ROOT / "scripts" / "ci" / "prune_rust_caches.py"

_SHA40_RE = re.compile(r"@[0-9a-f]{40}$")


def _load_prune_module():
    spec = importlib.util.spec_from_file_location("ci_prune_rust_caches", PRUNE_SCRIPT_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {PRUNE_SCRIPT_PATH}")
    module = importlib.util.module_from_spec(spec)
    sys.modules["ci_prune_rust_caches"] = module
    spec.loader.exec_module(module)
    return module


PRUNE = _load_prune_module()


def _load_workflow(name: str) -> dict:
    return yaml.safe_load((WORKFLOWS_DIR / name).read_text(encoding="utf-8"))


def _get_on_block(workflow: dict) -> dict:
    on_block = workflow.get("on")
    if on_block is None:
        on_block = workflow.get(True)
    return on_block if isinstance(on_block, dict) else {}


class PruneRustCachesUnitTests(unittest.TestCase):
    def test_extract_cache_prefix_handles_all_cache_families(self) -> None:
        cases = {
            "v0-rust-Linux-1a2b3c4d-5e6f7a8b": "v0-rust-Linux",
            "v0-rust-Windows-deadbeef-cafebabe": "v0-rust-Windows",
            "v0-rust-e2e-Linux-01234567-89abcdef": "v0-rust-e2e-Linux",
            "v0-rust-e2e-windows-abcdef01-23456789": "v0-rust-e2e-windows",
            "v0-rust-build-linux-11112222-33334444": "v0-rust-build-linux",
            "v0-rust-build-windows-55556666-77778888": "v0-rust-build-windows",
            "v0-rust-mutants-aabbccdd-eeff0011": "v0-rust-mutants",
            "v0-rust-mutants-syncify-core-domain-aabbccdd-eeff0011": (
                "v0-rust-mutants-syncify-core-domain"
            ),
            "v0-rust-Linux-1234567890abcdef": "v0-rust-Linux",
            "v0-rust-custom": "v0-rust-custom",
            "pip-v2-Linux-py3.11-abcdef0123456789": "pip-v2-Linux-py3.11",
            "pip-v2-Windows-py3.11-abcdef0123456789": "pip-v2-Windows-py3.11",
            "pip-v2-e2e-Linux-py3.11-abcdef0123456789": "pip-v2-e2e-Linux-py3.11",
            "extbin-v1-Windows-1234567890abcdef": "extbin-v1-Windows",
            "apt-v1-ci-Linux-05c82f135aabbccdd": "apt-v1-ci-Linux",
            "apt-v1-e2e-Linux-05c82f135aabbccdd": "apt-v1-e2e-Linux",
            "apt-v1-build-Linux-05c82f135aabbccdd": "apt-v1-build-Linux",
            "node-cache-Linux-npm-deadbeef01234567": "node-cache-Linux-npm",
            "setup-python-Linux-24.04-Ubuntu-python-3.11.11-pip-abcdef12345678": (
                "setup-python-Linux-24.04-Ubuntu-python-3.11.11-pip"
            ),
        }
        for key, expected in cases.items():
            with self.subTest(key=key):
                self.assertEqual(PRUNE.extract_cache_prefix(key), expected)

    def test_plan_prune_handles_all_active_families_orphans_and_pr_caches(self) -> None:
        caches = [
            # Three Linux Rust CI generations on main -> keep newest 1
            {
                "id": 10,
                "ref": "refs/heads/main",
                "key": "v0-rust-Linux-11111111-aaaaaaaa",
                "created_at": "2026-12-20T00:00:00Z",
                "last_accessed_at": "2026-12-20T01:00:00Z",
                "size_in_bytes": 700_000_000,
            },
            {
                "id": 12,
                "ref": "refs/heads/main",
                "key": "v0-rust-Linux-33333333-cccccccc",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 720_000_000,
            },
            {
                "id": 11,
                "ref": "refs/heads/main",
                "key": "v0-rust-Linux-22222222-bbbbbbbb",
                "created_at": "2026-12-24T00:00:00Z",
                "last_accessed_at": "2026-12-24T01:00:00Z",
                "size_in_bytes": 710_000_000,
            },
            # Two Windows E2E Rust generations on main -> keep newest 1
            {
                "id": 20,
                "ref": "refs/heads/main",
                "key": "v0-rust-e2e-windows-44444444-dddddddd",
                "created_at": "2026-12-21T00:00:00Z",
                "last_accessed_at": "2026-12-21T01:00:00Z",
                "size_in_bytes": 800_000_000,
            },
            {
                "id": 21,
                "ref": "refs/heads/main",
                "key": "v0-rust-e2e-windows-55555555-eeeeeeee",
                "created_at": "2026-12-27T00:00:00Z",
                "last_accessed_at": "2026-12-27T01:00:00Z",
                "size_in_bytes": 810_000_000,
            },
            # Single release Rust cache on main -> kept untouched
            {
                "id": 30,
                "ref": "refs/heads/main",
                "key": "v0-rust-build-linux-66666666-ffffffff",
                "created_at": "2026-12-15T00:00:00Z",
                "last_accessed_at": "2026-12-15T01:00:00Z",
                "size_in_bytes": 900_000_000,
            },
            # Shared mutants registry cache on main -> kept untouched
            {
                "id": 33,
                "ref": "refs/heads/main",
                "key": "v0-rust-mutants-aaaa1111-bbbb2222",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 157_000_000,
            },
            # Active pip-v2-* on Linux (two generations) -> keep newest 1
            {
                "id": 31,
                "ref": "refs/heads/main",
                "key": "pip-v2-Linux-py3.11-11111111aaaa",
                "created_at": "2026-12-26T00:00:00Z",
                "last_accessed_at": "2026-12-26T01:00:00Z",
                "size_in_bytes": 160_000_000,
            },
            {
                "id": 32,
                "ref": "refs/heads/main",
                "key": "pip-v2-Linux-py3.11-22222222bbbb",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 165_000_000,
            },
            # Active extbin-v1-* (two generations) -> keep newest 1
            {
                "id": 50,
                "ref": "refs/heads/main",
                "key": "extbin-v1-Windows-12345678",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 190_000_000,
            },
            {
                "id": 51,
                "ref": "refs/heads/main",
                "key": "extbin-v1-Windows-87654321",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 195_000_000,
            },
            # Active apt-v1-ci-* and node-cache-* (two generations each) -> keep newest 1
            {
                "id": 52,
                "ref": "refs/heads/main",
                "key": "apt-v1-ci-Linux-11111111",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 120_000_000,
            },
            {
                "id": 53,
                "ref": "refs/heads/main",
                "key": "apt-v1-ci-Linux-22222222",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 123_000_000,
            },
            {
                "id": 54,
                "ref": "refs/heads/main",
                "key": "node-cache-Linux-npm-aaaa1111",
                "created_at": "2026-12-12T00:00:00Z",
                "last_accessed_at": "2026-12-12T01:00:00Z",
                "size_in_bytes": 80_000_000,
            },
            {
                "id": 55,
                "ref": "refs/heads/main",
                "key": "node-cache-Linux-npm-bbbb2222",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 85_000_000,
            },
            # Orphaned legacy pip-v1-*, apt-v1-mutants-*, apt-v1-e2e-*, and v0-rust-mutants-syncify-* -> always delete
            {
                "id": 60,
                "ref": "refs/heads/main",
                "key": "pip-v1-Linux-ubuntu-latest-abcdef12",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 160_000_000,
            },
            {
                "id": 61,
                "ref": "refs/heads/main",
                "key": "apt-v1-mutants-Linux-05c82f135",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 125_000_000,
            },
            {
                "id": 65,
                "ref": "refs/heads/main",
                "key": "apt-v1-e2e-Linux-05c82f135",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 153_000_000,
            },
            {
                "id": 66,
                "ref": "refs/heads/main",
                "key": "v0-rust-mutants-syncify-core-domain-11112222-33334444",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 157_000_000,
            },
            # Legacy setup-python-Linux-* superseded by pip-v2-Linux-* -> deleted
            {
                "id": 62,
                "ref": "refs/heads/main",
                "key": "setup-python-Linux-24.04-pip-abcdef12",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 150_000_000,
            },
            # Legacy setup-python-Windows-* (no pip-v2-Windows-* yet) -> keep newest 1, delete older
            {
                "id": 63,
                "ref": "refs/heads/main",
                "key": "setup-python-Windows-2022-pip-11111111",
                "created_at": "2026-12-20T00:00:00Z",
                "last_accessed_at": "2026-12-20T01:00:00Z",
                "size_in_bytes": 140_000_000,
            },
            {
                "id": 64,
                "ref": "refs/heads/main",
                "key": "setup-python-Windows-2022-pip-22222222",
                "created_at": "2026-12-27T00:00:00Z",
                "last_accessed_at": "2026-12-27T01:00:00Z",
                "size_in_bytes": 145_000_000,
            },
            # Residual PR caches -> deleted
            {
                "id": 70,
                "ref": "refs/pull/123/merge",
                "key": "setup-python-Linux-24.04-pip-99999999",
                "created_at": "2026-12-28T00:00:00Z",
                "last_accessed_at": "2026-12-28T01:00:00Z",
                "size_in_bytes": 180_000_000,
            },
            {
                "id": 71,
                "ref": "refs/pull/456/merge",
                "key": "v0-rust-Linux-99999999-00000000",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 700_000_000,
            },
            # Non-PR feature branch cache -> untouched
            {
                "id": 80,
                "ref": "refs/heads/wave/beta",
                "key": "v0-rust-Linux-aaaa0000-bbbb1111",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 700_000_000,
            },
        ]

        kept, to_delete = PRUNE.plan_prune(caches, keep=1)
        self.assertEqual(
            set(kept.keys()),
            {
                "v0-rust-Linux",
                "v0-rust-e2e-windows",
                "v0-rust-build-linux",
                "v0-rust-mutants",
                "pip-v2-Linux-py3.11",
                "extbin-v1-Windows",
                "apt-v1-ci-Linux",
                "node-cache-Linux-npm",
                "setup-python-Windows-2022-pip",
            },
        )
        self.assertEqual([e["id"] for e in kept["v0-rust-Linux"]], [12])
        self.assertEqual([e["id"] for e in kept["v0-rust-e2e-windows"]], [21])
        self.assertEqual([e["id"] for e in kept["v0-rust-build-linux"]], [30])
        self.assertEqual([e["id"] for e in kept["v0-rust-mutants"]], [33])
        self.assertEqual([e["id"] for e in kept["pip-v2-Linux-py3.11"]], [32])
        self.assertEqual([e["id"] for e in kept["extbin-v1-Windows"]], [51])
        self.assertEqual([e["id"] for e in kept["apt-v1-ci-Linux"]], [53])
        self.assertEqual([e["id"] for e in kept["node-cache-Linux-npm"]], [55])
        self.assertEqual([e["id"] for e in kept["setup-python-Windows-2022-pip"]], [64])
        self.assertEqual(
            sorted(e["id"] for e in to_delete),
            [10, 11, 20, 31, 50, 52, 54, 60, 61, 62, 63, 65, 66, 70, 71],
        )

        # Once pip-v2-Windows-* exists, setup-python-Windows-* is also fully deleted
        caches_with_win_pip = [
            *caches,
            {
                "id": 90,
                "ref": "refs/heads/main",
                "key": "pip-v2-Windows-py3.11-33333333cccc",
                "created_at": "2026-12-29T00:00:00Z",
                "last_accessed_at": "2026-12-29T00:00:00Z",
                "size_in_bytes": 150_000_000,
            },
        ]
        kept_win, to_delete_win = PRUNE.plan_prune(caches_with_win_pip, keep=1)
        self.assertNotIn("setup-python-Windows-2022-pip", kept_win)
        self.assertIn(64, {e["id"] for e in to_delete_win})
        self.assertEqual([e["id"] for e in kept_win["pip-v2-Windows-py3.11"]], [90])

        # keep=2 retains 2 entries for v0-rust-Linux
        kept2, to_delete2 = PRUNE.plan_prune(
            caches,
            keep=2,
            orphan_prefixes=(),
            prune_pr_caches=False,
        )
        self.assertEqual([e["id"] for e in kept2["v0-rust-Linux"]], [12, 11])
        self.assertEqual([e["id"] for e in to_delete2], [10])

    def test_parse_paginated_caches_handles_multiple_pages(self) -> None:
        page1 = json.dumps({"actions_caches": [{"id": 1, "key": "a"}]})
        page2 = json.dumps({"actions_caches": [{"id": 2, "key": "b"}]})
        parsed = PRUNE._parse_paginated_caches(f"{page1}\n{page2}\n")
        self.assertEqual(parsed, [{"id": 1, "key": "a"}, {"id": 2, "key": "b"}])
        self.assertIsNone(PRUNE._parse_paginated_caches("not json"))
        self.assertIsNone(PRUNE._parse_paginated_caches(""))

    def test_run_prune_dry_run_and_404_tolerance(self) -> None:
        payload = json.dumps(
            {
                "actions_caches": [
                    {
                        "id": 1,
                        "ref": "refs/heads/main",
                        "key": "v0-rust-Linux-11111111-aaaaaaaa",
                        "created_at": "2026-12-20T00:00:00Z",
                        "last_accessed_at": "2026-12-20T00:00:00Z",
                        "size_in_bytes": 100,
                    },
                    {
                        "id": 2,
                        "ref": "refs/heads/main",
                        "key": "v0-rust-Linux-22222222-bbbbbbbb",
                        "created_at": "2026-12-28T00:00:00Z",
                        "last_accessed_at": "2026-12-28T00:00:00Z",
                        "size_in_bytes": 200,
                    },
                ]
            }
        )

        # Dry-run never invokes DELETE
        dry_stdout = io.StringIO()
        with (
            contextlib.redirect_stdout(dry_stdout),
            mock.patch.object(
                PRUNE,
                "_run",
                return_value=subprocess.CompletedProcess(["gh"], 0, stdout=payload, stderr=""),
            ) as run_mock,
        ):
            rc = PRUNE.run_prune(repo="owner/repo", keep=1, dry_run=True)
            self.assertEqual(rc, 0)
            self.assertEqual(run_mock.call_count, 1)

        # 404 on DELETE is tolerated without failing the job
        responses = [
            subprocess.CompletedProcess(["gh"], 0, stdout=payload, stderr=""),
            subprocess.CompletedProcess(
                ["gh"], 1, stdout="", stderr="gh: Not Found (HTTP 404)"
            ),
        ]
        warn_stdout = io.StringIO()
        with tempfile.TemporaryDirectory() as tmpdir:
            summary_path = Path(tmpdir) / "step_summary.md"
            with (
                contextlib.redirect_stdout(warn_stdout),
                mock.patch.dict("os.environ", {"GITHUB_STEP_SUMMARY": str(summary_path)}),
                mock.patch.object(PRUNE, "_run", side_effect=responses) as run_mock,
            ):
                rc = PRUNE.run_prune(repo="owner/repo", keep=1, dry_run=False)
            self.assertEqual(rc, 0)
            self.assertEqual(run_mock.call_count, 2)
            self.assertIn("::warning::", warn_stdout.getvalue())
            summary_text = summary_path.read_text(encoding="utf-8")
            self.assertIn("Actions Cache Prune", summary_text)
            self.assertIn("v0-rust-Linux", summary_text)

        # Non-404 error on DELETE exits non-zero
        err_responses = [
            subprocess.CompletedProcess(["gh"], 0, stdout=payload, stderr=""),
            subprocess.CompletedProcess(
                ["gh"], 1, stdout="", stderr="gh: Forbidden (HTTP 403)"
            ),
        ]
        err_stdout = io.StringIO()
        with (
            contextlib.redirect_stdout(err_stdout),
            mock.patch.object(PRUNE, "_run", side_effect=err_responses),
        ):
            rc = PRUNE.run_prune(repo="owner/repo", keep=1, dry_run=False)
            self.assertEqual(rc, 1)
        self.assertIn("::error::", err_stdout.getvalue())


class WorkflowCacheConsolidationContractTests(unittest.TestCase):
    def test_cache_prune_workflow_isolation_triggers_and_pinning(self) -> None:
        wf = _load_workflow("cache-prune.yml")
        on_block = _get_on_block(wf)
        self.assertNotIn(
            "pull_request",
            on_block,
            "cache-prune.yml must never trigger on pull_request events",
        )
        self.assertNotIn(
            "pull_request_target",
            on_block,
            "cache-prune.yml must never trigger on pull_request_target events",
        )
        self.assertNotIn(
            "push",
            on_block,
            "cache-prune.yml should trigger on workflow_run after CI/E2E/Mutants, not on push",
        )
        wf_run = on_block.get("workflow_run") or {}
        self.assertEqual(
            wf_run.get("workflows"),
            [
                "CI",
                "E2E",
                "Mutants",
                "Build Linux (AppImage & DEB)",
                "Build Windows (Installer & Portable)",
            ],
        )
        self.assertEqual(wf_run.get("types"), ["completed"])
        self.assertEqual(wf_run.get("branches"), ["main"])
        self.assertTrue(on_block.get("schedule"), "cache-prune.yml must have a daily schedule")
        self.assertIn("workflow_dispatch", on_block)

        # Top-level permissions remain read-only; actions: write is scoped to prune job only
        self.assertEqual(wf.get("permissions"), {"contents": "read"})
        jobs = wf.get("jobs") or {}
        self.assertEqual(list(jobs.keys()), ["prune"])
        prune_job = jobs["prune"]
        self.assertEqual(
            prune_job.get("permissions"),
            {"contents": "read", "actions": "write"},
        )
        job_if = str(prune_job.get("if") or "")
        self.assertIn("head_branch == 'main'", job_if)
        self.assertIn("event != 'pull_request'", job_if)

        for step in prune_job.get("steps") or []:
            uses = step.get("uses")
            if isinstance(uses, str):
                self.assertRegex(
                    uses.strip(),
                    _SHA40_RE,
                    f"Action in cache-prune.yml must be pinned to a full SHA: {uses}",
                )

    def test_no_other_workflow_grants_actions_write(self) -> None:
        for wf_path in sorted(WORKFLOWS_DIR.glob("*.yml")):
            if wf_path.name == "cache-prune.yml":
                continue
            wf = yaml.safe_load(wf_path.read_text(encoding="utf-8"))
            top_perms = wf.get("permissions")
            if isinstance(top_perms, dict):
                self.assertNotEqual(
                    top_perms.get("actions"),
                    "write",
                    f"{wf_path.name} must not grant actions: write at workflow level",
                )
            for job_id, job in (wf.get("jobs") or {}).items():
                if not isinstance(job, dict):
                    continue
                job_perms = job.get("permissions")
                if isinstance(job_perms, dict):
                    self.assertNotEqual(
                        job_perms.get("actions"),
                        "write",
                        f"{wf_path.name} job '{job_id}' must not grant actions: write",
                    )

    def test_no_workflow_keeps_duplicate_pip_v1_cache_keys(self) -> None:
        for wf_path in sorted(WORKFLOWS_DIR.glob("*.yml")):
            text = wf_path.read_text(encoding="utf-8")
            self.assertNotIn(
                "pip-v1-",
                text,
                f"{wf_path.name} still references legacy duplicate pip-v1-* cache key",
            )

    def test_all_pip_caches_use_explicit_restore_and_main_only_save(self) -> None:
        targets = [
            ("ci.yml", "python", ("scripts/requirements.txt",)),
            ("ci.yml", "docs", ("scripts/requirements.txt",)),
            ("e2e.yml", "linux", ("scripts/requirements.txt", "scripts/e2e/requirements.in")),
            ("e2e.yml", "windows", ("scripts/requirements.txt",)),
            ("build-linux.yml", "build-linux", ("scripts/requirements.txt",)),
            ("build-windows.yml", "build-windows", ("scripts/requirements.txt",)),
            ("docs-check.yml", "docs", ("scripts/requirements.txt",)),
        ]

        for wf_name, job_id, req_files in targets:
            with self.subTest(workflow=wf_name, job=job_id):
                wf = _load_workflow(wf_name)
                steps = ((wf.get("jobs") or {}).get(job_id) or {}).get("steps") or []

                setup_python_steps = [
                    s
                    for s in steps
                    if isinstance(s, dict)
                    and str(s.get("uses") or "").startswith("actions/setup-python@")
                ]
                self.assertEqual(len(setup_python_steps), 1)
                sp_with = setup_python_steps[0].get("with") or {}
                self.assertNotIn(
                    "cache",
                    sp_with,
                    f"{wf_name}:{job_id} must not use unguarded setup-python cache: pip",
                )

                restore_steps = [
                    (idx, s)
                    for idx, s in enumerate(steps)
                    if isinstance(s, dict)
                    and str(s.get("uses") or "").startswith("actions/cache/restore@")
                    and str((s.get("with") or {}).get("key") or "").startswith("pip-v2-")
                ]
                save_steps = [
                    (idx, s)
                    for idx, s in enumerate(steps)
                    if isinstance(s, dict)
                    and str(s.get("uses") or "").startswith("actions/cache/save@")
                    and str((s.get("with") or {}).get("key") or "").startswith("pip-v2-")
                ]
                self.assertEqual(len(restore_steps), 1, f"{wf_name}:{job_id} missing pip restore")
                self.assertEqual(len(save_steps), 1, f"{wf_name}:{job_id} missing pip save")

                restore_idx, restore_step = restore_steps[0]
                save_idx, save_step = save_steps[0]
                self.assertLess(restore_idx, save_idx)
                self.assertEqual(restore_step.get("id"), "pip-cache")

                self.assertRegex(str(restore_step.get("uses") or "").strip(), _SHA40_RE)
                self.assertRegex(str(save_step.get("uses") or "").strip(), _SHA40_RE)

                restore_with = restore_step.get("with") or {}
                save_with = save_step.get("with") or {}
                self.assertEqual(restore_with.get("key"), save_with.get("key"))
                self.assertEqual(restore_with.get("path"), save_with.get("path"))
                self.assertTrue(restore_with.get("restore-keys"))
                for req in req_files:
                    self.assertIn(req, str(restore_with.get("key") or ""))

                save_if = str(save_step.get("if") or "")
                self.assertIn("github.ref == 'refs/heads/main'", save_if)
                self.assertIn("steps.pip-cache.outputs.cache-hit != 'true'", save_if)

    def test_mutants_and_e2e_reuse_ci_apt_cache_while_build_remains_separate(self) -> None:
        ci_wf = _load_workflow("ci.yml")
        mutants_wf = _load_workflow("mutants.yml")
        e2e_wf = _load_workflow("e2e.yml")
        build_linux_wf = _load_workflow("build-linux.yml")

        def _apt_cache_steps(wf: dict, job_id: str) -> list[dict]:
            steps = ((wf.get("jobs") or {}).get(job_id) or {}).get("steps") or []
            return [
                step
                for step in steps
                if isinstance(step, dict)
                and str(step.get("uses") or "").startswith("actions/cache")
                and (step.get("with") or {}).get("path") == "/var/cache/apt/archives"
            ]

        def _apt_cache_key(wf: dict, job_id: str, expected_prefix: str) -> str:
            apt_steps = _apt_cache_steps(wf, job_id)
            self.assertEqual(len(apt_steps), 1, f"Expected 1 apt cache step in {job_id}")
            uses = str(apt_steps[0].get("uses") or "").strip()
            self.assertTrue(
                uses.startswith(expected_prefix),
                f"{job_id} apt cache step must use {expected_prefix}, got {uses}",
            )
            self.assertRegex(uses, _SHA40_RE)
            return str((apt_steps[0].get("with") or {}).get("key") or "")

        ci_key = _apt_cache_key(ci_wf, "rust", "actions/cache@")
        mutants_key = _apt_cache_key(mutants_wf, "mutants", "actions/cache@")
        e2e_key = _apt_cache_key(e2e_wf, "linux", "actions/cache/restore@")
        build_key = _apt_cache_key(build_linux_wf, "build-linux", "actions/cache@")

        self.assertEqual(mutants_key, ci_key)
        self.assertEqual(e2e_key, ci_key)
        self.assertTrue(ci_key.startswith("apt-v1-ci-"))
        self.assertNotIn("apt-v1-mutants-", (WORKFLOWS_DIR / "mutants.yml").read_text(encoding="utf-8"))
        self.assertNotIn("apt-v1-e2e-", (WORKFLOWS_DIR / "e2e.yml").read_text(encoding="utf-8"))
        self.assertTrue(build_key.startswith("apt-v1-build-"))

    def test_mutants_uses_single_shared_registry_cache_without_targets(self) -> None:
        mutants_wf = _load_workflow("mutants.yml")
        steps = ((mutants_wf.get("jobs") or {}).get("mutants") or {}).get("steps") or []
        rust_cache_steps = [
            step
            for step in steps
            if isinstance(step, dict)
            and str(step.get("uses") or "").startswith("Swatinem/rust-cache@")
        ]
        self.assertEqual(len(rust_cache_steps), 1)
        with_cfg = rust_cache_steps[0].get("with") or {}
        self.assertEqual(with_cfg.get("shared-key"), "mutants")
        self.assertIs(with_cfg.get("cache-targets"), False)
        self.assertNotIn(
            "shared-key: mutants-${{ matrix.crate }}",
            (WORKFLOWS_DIR / "mutants.yml").read_text(encoding="utf-8"),
        )

    def test_build_windows_isolates_keyring_guard_cargo_target_dir(self) -> None:
        build_win_wf = _load_workflow("build-windows.yml")
        steps = ((build_win_wf.get("jobs") or {}).get("build-windows") or {}).get("steps") or []
        guard_steps = [
            step
            for step in steps
            if isinstance(step, dict)
            and "scripts/ci/guard_keyring.ps1" in str(step.get("run") or "")
        ]
        self.assertEqual(len(guard_steps), 1)
        guard_env = guard_steps[0].get("env") or {}
        target_dir = str(guard_env.get("CARGO_TARGET_DIR") or "")
        self.assertIn("runner.temp", target_dir)
        self.assertNotEqual(target_dir.strip(), "target")

        tauri_build_steps = [
            step
            for step in steps
            if isinstance(step, dict)
            and "tauri build" in str(step.get("run") or "")
        ]
        self.assertEqual(len(tauri_build_steps), 1)
        self.assertNotIn("CARGO_TARGET_DIR", tauri_build_steps[0].get("env") or {})

    def test_ci_windows_rust_caches_extbin_before_installing_flac(self) -> None:
        ci_wf = _load_workflow("ci.yml")
        steps = ((ci_wf.get("jobs") or {}).get("rust") or {}).get("steps") or []

        restore_idx = None
        place_idx = None
        save_idx = None
        flac_idx = None

        for idx, step in enumerate(steps):
            if not isinstance(step, dict):
                continue
            uses = str(step.get("uses") or "")
            run = str(step.get("run") or "")
            with_cfg = step.get("with") or {}
            key = str(with_cfg.get("key") or "")
            if uses.startswith("actions/cache/restore@") and key.startswith("extbin-v1-"):
                restore_idx = idx
            elif "dependency_manager.py place-external" in run:
                place_idx = idx
            elif uses.startswith("actions/cache/save@") and key.startswith("extbin-v1-"):
                save_idx = idx
                self.assertIn(
                    "github.ref == 'refs/heads/main'",
                    str(step.get("if") or ""),
                    "ci.yml extbin cache save must be gated to refs/heads/main",
                )
            elif "dependency_manager.py install flac" in run:
                flac_idx = idx

        self.assertIsNotNone(restore_idx, "ci.yml rust job must restore extbin-v1-* cache")
        self.assertIsNotNone(place_idx, "ci.yml rust job must run place-external")
        self.assertIsNotNone(save_idx, "ci.yml rust job must save extbin-v1-* cache on main")
        self.assertIsNotNone(flac_idx, "ci.yml rust job must install test-only flac")
        self.assertLess(restore_idx, place_idx)
        self.assertLess(place_idx, save_idx)
        self.assertLess(
            save_idx,
            flac_idx,
            "flac must be installed strictly AFTER saving extbin-v1-Windows-* cache",
        )


if __name__ == "__main__":
    unittest.main()
