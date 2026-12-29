#!/usr/bin/env python3
"""Unit tests for Rust cache pruning and workflow cache consolidation."""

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
    def test_extract_cache_prefix_handles_all_rust_cache_families(self) -> None:
        cases = {
            "v0-rust-Linux-1a2b3c4d-5e6f7a8b": "v0-rust-Linux",
            "v0-rust-Windows-deadbeef-cafebabe": "v0-rust-Windows",
            "v0-rust-e2e-Linux-01234567-89abcdef": "v0-rust-e2e-Linux",
            "v0-rust-e2e-windows-abcdef01-23456789": "v0-rust-e2e-windows",
            "v0-rust-build-linux-11112222-33334444": "v0-rust-build-linux",
            "v0-rust-build-windows-55556666-77778888": "v0-rust-build-windows",
            "v0-rust-mutants-syncify-core-domain-aabbccdd-eeff0011": (
                "v0-rust-mutants-syncify-core-domain"
            ),
            "v0-rust-Linux-1234567890abcdef": "v0-rust-Linux",
            "v0-rust-custom": "v0-rust-custom",
        }
        for key, expected in cases.items():
            with self.subTest(key=key):
                self.assertEqual(PRUNE.extract_cache_prefix(key), expected)

    def test_plan_prune_groups_by_prefix_and_keeps_newest_entries(self) -> None:
        caches = [
            # Three Linux CI generations on main -> keep newest 1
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
            # Two Windows E2E generations on main -> keep newest 1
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
            # Single release cache on main -> kept untouched
            {
                "id": 30,
                "ref": "refs/heads/main",
                "key": "v0-rust-build-linux-66666666-ffffffff",
                "created_at": "2026-12-15T00:00:00Z",
                "last_accessed_at": "2026-12-15T01:00:00Z",
                "size_in_bytes": 900_000_000,
            },
            # PR ref cache -> ignored
            {
                "id": 40,
                "ref": "refs/pull/123/merge",
                "key": "v0-rust-Linux-99999999-00000000",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 700_000_000,
            },
            # Non-Rust caches on main -> ignored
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
                "key": "setup-python-Linux-24.04-pip-abcdef12",
                "created_at": "2026-12-10T00:00:00Z",
                "last_accessed_at": "2026-12-10T01:00:00Z",
                "size_in_bytes": 150_000_000,
            },
        ]

        kept, to_delete = PRUNE.plan_prune(caches, keep=1)
        self.assertEqual(
            set(kept.keys()),
            {"v0-rust-Linux", "v0-rust-e2e-windows", "v0-rust-build-linux"},
        )
        self.assertEqual([e["id"] for e in kept["v0-rust-Linux"]], [12])
        self.assertEqual([e["id"] for e in kept["v0-rust-e2e-windows"]], [21])
        self.assertEqual([e["id"] for e in kept["v0-rust-build-linux"]], [30])
        self.assertEqual(sorted(e["id"] for e in to_delete), [10, 11, 20])

        kept2, to_delete2 = PRUNE.plan_prune(caches, keep=2)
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
            self.assertIn("Rust Cache Prune", summary_text)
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
    def test_cache_prune_workflow_isolation_and_pinning(self) -> None:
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
        self.assertEqual((on_block.get("push") or {}).get("branches"), ["main"])
        self.assertTrue(on_block.get("schedule"), "cache-prune.yml must have a daily schedule")

        # Top-level permissions remain read-only; actions: write is scoped to prune job only
        self.assertEqual(wf.get("permissions"), {"contents": "read"})
        jobs = wf.get("jobs") or {}
        self.assertEqual(list(jobs.keys()), ["prune"])
        prune_job = jobs["prune"]
        self.assertEqual(
            prune_job.get("permissions"),
            {"contents": "read", "actions": "write"},
        )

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

    def test_docs_check_and_e2e_and_release_workflows_use_setup_python_pip_cache(self) -> None:
        def _find_setup_python_steps(wf_name: str, job_id: str) -> list[dict]:
            wf = _load_workflow(wf_name)
            steps = ((wf.get("jobs") or {}).get(job_id) or {}).get("steps") or []
            return [
                s
                for s in steps
                if isinstance(s, dict)
                and str(s.get("uses") or "").startswith("actions/setup-python@")
            ]

        for wf_name, job_id in (
            ("docs-check.yml", "docs"),
            ("e2e.yml", "windows"),
            ("build-windows.yml", "build-windows"),
            ("build-linux.yml", "build-linux"),
        ):
            with self.subTest(workflow=wf_name, job=job_id):
                sp_steps = _find_setup_python_steps(wf_name, job_id)
                self.assertEqual(len(sp_steps), 1)
                with_cfg = sp_steps[0].get("with") or {}
                self.assertEqual(with_cfg.get("cache"), "pip")
                self.assertEqual(
                    str(with_cfg.get("cache-dependency-path") or "").strip(),
                    "scripts/requirements.txt",
                )

        # Linux E2E must include both scripts/requirements.txt and scripts/e2e/requirements.in
        linux_sp = _find_setup_python_steps("e2e.yml", "linux")
        self.assertEqual(len(linux_sp), 1)
        linux_with = linux_sp[0].get("with") or {}
        self.assertEqual(linux_with.get("cache"), "pip")
        dep_paths = {
            line.strip()
            for line in str(linux_with.get("cache-dependency-path") or "").splitlines()
            if line.strip()
        }
        self.assertEqual(
            dep_paths,
            {"scripts/requirements.txt", "scripts/e2e/requirements.in"},
        )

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
