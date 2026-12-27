#!/usr/bin/env python3
"""Hermetic offline unit tests for tools/stitch-context-sync.py.

Covers all 5 telemetry collectors with synthetic/temp fixtures (zero network,
zero real `gh` or `stitch` calls), the fail-closed redaction gate, payload
schema conformance against `stitch create context --schema` and `stitch edit
context --schema`, rolling create-vs-edit selection logic, and `--dry-run`
invocation.
"""

from __future__ import annotations

import importlib.util
import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, UTC
from pathlib import Path
from types import ModuleType
from typing import Any
from collections.abc import Sequence

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "tools" / "stitch-context-sync.py"
FIXED_NOW = datetime(2026, 12, 26, 12, 0, 0, tzinfo=UTC)


def _load_sync_module() -> ModuleType:
    name = "syncify_stitch_context_sync_under_test"
    spec = importlib.util.spec_from_file_location(name, SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


MOD = _load_sync_module()


def _sample_create_schema() -> dict[str, Any]:
    return {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "create context payload schema",
        "type": "object",
        "additionalProperties": False,
        "required": ["resource", "workspace", "body"],
        "properties": {
            "resource": {"type": "string", "const": "context"},
            "workspace": {"type": "string", "minLength": 1},
            "dryRun": {"type": "boolean"},
            "body": {
                "type": "object",
                "additionalProperties": False,
                "required": ["data", "description"],
                "properties": {
                    "annotations": {
                        "type": "object",
                        "additionalProperties": {"type": "string"},
                    },
                    "data": {"type": "object"},
                    "dataSource": {"type": "string"},
                    "description": {"type": "string"},
                    "expireTime": {"type": "string"},
                    "schema": {"type": "string"},
                },
            },
        },
    }


def _sample_edit_schema() -> dict[str, Any]:
    schema = _sample_create_schema()
    schema["title"] = "edit context payload schema"
    schema["required"] = ["resource", "id", "workspace", "body"]
    schema["properties"]["id"] = {"type": "string", "minLength": 1}
    schema["properties"]["updateMask"] = {"type": "string"}
    return schema


def _write(path: Path, content: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


class CollectorTests(unittest.TestCase):
    def test_ci_e2e_telemetry_collects_durations_and_flake_rate(self) -> None:
        ci_runs = [
            {
                "databaseId": 101,
                "status": "completed",
                "conclusion": "success",
                "createdAt": "2026-12-26T10:00:00Z",
                "updatedAt": "2026-12-26T10:10:00Z",
                "event": "push",
                "headBranch": "main",
                "attempt": 1,
            },
            {
                "databaseId": 102,
                "status": "completed",
                "conclusion": "failure",
                "createdAt": "2026-12-26T11:00:00Z",
                "updatedAt": "2026-12-26T11:05:00Z",
                "event": "pull_request",
                "headBranch": "feat/x",
                "attempt": 1,
            },
        ]
        e2e_runs = [
            {
                "databaseId": 201,
                "status": "completed",
                "conclusion": "success",
                "createdAt": "2026-12-26T09:00:00Z",
                "updatedAt": "2026-12-26T09:04:00Z",
                "event": "push",
                "headBranch": "main",
                "attempt": 2,
            },
            {
                "databaseId": 202,
                "status": "completed",
                "conclusion": "success",
                "createdAt": "2026-12-26T08:00:00Z",
                "updatedAt": "2026-12-26T08:02:00Z",
                "event": "push",
                "headBranch": "main",
                "attempt": 1,
            },
        ]

        ci_jobs = {
            "jobs": [
                {
                    "name": "Rust (src-tauri · check · test · clippy · fmt) (ubuntu-latest)",
                    "status": "completed",
                    "conclusion": "success",
                    "startedAt": "2026-12-26T09:00:00Z",
                    "completedAt": "2026-12-26T09:09:00Z",
                },
                {
                    "name": "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)",
                    "status": "completed",
                    "conclusion": "success",
                    "startedAt": "2026-12-26T09:00:00Z",
                    "completedAt": "2026-12-26T09:40:00Z",
                },
            ]
        }

        def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
            if "ci.yml" in args:
                return MOD.CommandResult(0, json.dumps(ci_runs), "")
            if "e2e.yml" in args:
                return MOD.CommandResult(0, json.dumps(e2e_runs), "")
            if "view" in args and "jobs" in args:
                return MOD.CommandResult(0, json.dumps(ci_jobs), "")
            return MOD.CommandResult(1, "", "unexpected command")

        result = MOD.collect_ci_e2e_telemetry(REPO_ROOT, run_cmd=fake_run, now=FIXED_NOW)
        self.assertTrue(result["available"])
        self.assertEqual(result["workflows"]["ci.yml"]["pass_count"], 1)
        self.assertEqual(result["workflows"]["ci.yml"]["fail_count"], 1)
        self.assertEqual(result["workflows"]["ci.yml"]["duration_seconds"]["min"], 300.0)
        self.assertEqual(result["workflows"]["ci.yml"]["duration_seconds"]["max"], 600.0)
        self.assertEqual(result["e2e_flake_summary"]["rerun_passed_count"], 1)
        self.assertEqual(result["e2e_flake_summary"]["flake_rate"], 0.5)
        bottleneck = result["job_bottleneck"]
        self.assertTrue(bottleneck["available"])
        self.assertEqual(bottleneck["rust_ubuntu_seconds"]["median"], 540.0)
        self.assertEqual(bottleneck["rust_windows_seconds"]["median"], 2400.0)
        self.assertEqual(bottleneck["windows_vs_ubuntu_ratio"], 4.44)
        self.assertTrue(bottleneck["bottleneck_is_windows_rust"])
        self.assertIn("windows-latest", bottleneck["slowest_job"]["name"])

    def test_ci_e2e_telemetry_degrades_gracefully_without_gh(self) -> None:
        def missing_gh(args: Sequence[str], cwd: Path | None) -> Any:
            return MOD.CommandResult(127, "", "executable not found: gh")

        result = MOD.collect_ci_e2e_telemetry(REPO_ROOT, run_cmd=missing_gh, now=FIXED_NOW)
        self.assertFalse(result["available"])
        self.assertFalse(result["e2e_flake_summary"]["available"])
        self.assertFalse(result["job_bottleneck"]["available"])
        self.assertIn("errors", result)

    def test_code_health_ratchets_with_synthetic_repo(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Copy the real ratchet & claims scripts into the temp fixture so we test actual reuse.
            for rel in (
                "scripts/agents_claims.py",
                "scripts/tests/test_allow_and_copy_ratchets.py",
                "scripts/tests/test_dead_code_allow_ratchet.py",
                "scripts/tests/test_silent_write_ratchet.py",
            ):
                src = REPO_ROOT / rel
                dst = root / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_text(src.read_text(encoding="utf-8"), encoding="utf-8")

            _write(
                root / "AGENTS.md",
                "41 objetivos de test\n10 tests (0 skipped)\n2 ficheros de test UI\n"
                "los 1 tests `#[ignore]`\n~19 `let _ = sqlx::query\n",
            )
            _write(
                root / "src-tauri/src/lib.rs",
                "#[allow(dead_code)]\nfn a() {}\n"
                "fn b() { let _ = sqlx::query(\"SELECT 1\"); }\n",
            )
            _write(root / "src-tauri/tests/live.rs", "#[test]\n#[ignore]\nfn live() {}\n")
            _write(
                root / "ui/src/__tests__/views/HomeView.spec.ts",
                'expect(x).toContain("hello");\nexpect(y).toContain(\'world\');\n',
            )
            _write(root / "ui/src/__tests__/other.test.ts", "export {};\n")
            _write(
                root / "ui/package.json",
                json.dumps({"scripts": {"lint": "eslint . --max-warnings 7"}}),
            )
            _write(
                root / "scripts/ci/mutants_baseline.json",
                json.dumps({"crate-a": 90.0, "crate-b": 95.0}),
            )
            _write(
                root / "docs/Deuda_Tecnica_y_UX.md",
                "# Deuda\n\n## Riesgos aceptados\n### A-01 — Riesgo\n\n"
                "## Deuda abierta\n### D-01 — Condicionada\n\n"
                "## Deuda abierta accionable (2026-10-19)\n"
                "### D-06 — Silenciosas\n### D-08 — Monstruo\n\n"
                "## Cerrado en esta revisión\n| C-01 | cerrado | ref |\n"
                "### D-02 — Cerrada\n",
            )

            result = MOD.collect_code_health_ratchets(root, now=FIXED_NOW)
            self.assertEqual(result["stream"], "code_health_ratchets")
            self.assertEqual(result["ratchets"]["production_allows"]["actual"], 1)
            self.assertEqual(result["ratchets"]["view_copy_asserts"]["actual"], 2)
            self.assertEqual(result["ratchets"]["module_dead_code_allows"]["actual"], 0)
            self.assertEqual(result["ratchets"]["silent_sqlx_writes"]["actual"], 1)
            self.assertEqual(result["eslint_max_warnings"]["max_warnings"], 7)
            self.assertEqual(result["mutants_baseline"]["crate_count"], 2)
            self.assertEqual(result["mutants_baseline"]["min_score"], 90.0)
            self.assertEqual(result["tech_debt"]["open_total"], 3)
            self.assertEqual(result["tech_debt"]["open_actionable_ids"], ["D-06", "D-08"])
            self.assertEqual(result["tech_debt"]["open_conditioned_ids"], ["D-01"])
            self.assertEqual(result["tech_debt"]["accepted_risks_ids"], ["A-01"])
            self.assertEqual(result["tech_debt"]["closed_entries_count"], 2)
            self.assertEqual(result["agents_claims"]["measured"]["ui_files"], 2)
            self.assertEqual(result["agents_claims"]["measured"]["ignore_tests"], 1)
            self.assertEqual(result["agents_claims"]["measured"]["silent_writes"], 19)

    def test_github_issues_prs_counts_metadata_only(self) -> None:
        issues_payload = [
            {
                "number": 1,
                "labels": [{"name": "ready-for-agent"}, {"name": "bug"}],
                "milestone": {"title": "Beta exit"},
                "createdAt": "2026-12-24T12:00:00Z",
                "updatedAt": "2026-12-25T12:00:00Z",
            },
            {
                "number": 2,
                "labels": [{"name": "post-beta"}],
                "milestone": None,
                "createdAt": "2026-08-01T12:00:00Z",
                "updatedAt": "2026-08-02T12:00:00Z",
            },
        ]
        prs_payload = [
            {
                "number": 10,
                "createdAt": "2026-12-26T06:00:00Z",
                "updatedAt": "2026-12-26T10:00:00Z",
                "isDraft": False,
                "mergeable": "MERGEABLE",
                "reviewDecision": "APPROVED",
                "baseRefName": "main",
                "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}],
            },
            {
                "number": 11,
                "createdAt": "2026-12-10T12:00:00Z",
                "updatedAt": "2026-12-20T12:00:00Z",
                "isDraft": True,
                "mergeable": "CONFLICTING",
                "reviewDecision": "",
                "baseRefName": "main",
                "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "FAILURE"}],
            },
        ]
        seen_cmds: list[list[str]] = []

        def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
            seen_cmds.append(list(args))
            if args[:2] == ["gh", "issue"]:
                return MOD.CommandResult(0, json.dumps(issues_payload), "")
            if args[:2] == ["gh", "pr"]:
                return MOD.CommandResult(0, json.dumps(prs_payload), "")
            return MOD.CommandResult(1, "", "unexpected")

        result = MOD.collect_github_issues_prs(REPO_ROOT, run_cmd=fake_run, now=FIXED_NOW)
        # Verify we never request body or author fields from gh.
        for cmd in seen_cmds:
            joined = " ".join(cmd)
            self.assertNotIn("body", joined)
            self.assertNotIn("author", joined)
            self.assertNotIn("email", joined)

        self.assertTrue(result["available"])
        self.assertEqual(result["issues"]["open_total"], 2)
        self.assertEqual(result["issues"]["by_milestone"], {"Beta exit": 1, "none": 1})
        self.assertEqual(result["issues"]["by_triage_label"]["ready-for-agent"], 1)
        self.assertEqual(result["issues"]["by_triage_label"]["unlabeled_triage"], 1)
        self.assertEqual(result["issues"]["age_buckets"]["<7d"], 1)
        self.assertEqual(result["issues"]["age_buckets"][">90d"], 1)
        self.assertEqual(result["pull_requests"]["open_total"], 2)
        self.assertEqual(result["pull_requests"]["draft_count"], 1)
        self.assertEqual(result["pull_requests"]["mergeability"]["MERGEABLE"], 1)
        self.assertEqual(result["pull_requests"]["mergeability"]["CONFLICTING"], 1)
        self.assertEqual(result["pull_requests"]["ci_summary"]["passing"], 1)
        self.assertEqual(result["pull_requests"]["ci_summary"]["failing"], 1)

    def test_build_bundle_metrics_with_dist_sccache_and_release(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root / "ui/dist/index.html", "<html></html>")
            _write(root / "ui/dist/assets/app.js", "x" * 4096)
            _write(root / "ui/dist/assets/app.css", "y" * 512)

            sccache_out = (
                "Compile requests                      120\n"
                "Cache hits                             90\n"
                "Cache misses                           30\n"
                "Cache hits rate                     75.00 %\n"
            )
            release_out = json.dumps(
                {
                    "tagName": "v0.6.6",
                    "publishedAt": "2026-12-20T00:00:00Z",
                    "isPrerelease": True,
                    "assets": [
                        {"name": "Syncify_0.6.6.AppImage", "size": 90000000, "contentType": "application/octet-stream"},
                        {"name": "Syncify_0.6.6.deb", "size": 70000000, "contentType": "application/vnd.debian.binary-package"},
                    ],
                }
            )

            def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
                if args[0] == "sccache":
                    return MOD.CommandResult(0, sccache_out, "")
                if args[:2] == ["gh", "release"]:
                    return MOD.CommandResult(0, release_out, "")
                return MOD.CommandResult(1, "", "unexpected")

            result = MOD.collect_build_bundle_metrics(root, run_cmd=fake_run, now=FIXED_NOW)
            self.assertTrue(result["ui_dist"]["available"])
            self.assertEqual(result["ui_dist"]["asset_count"], 3)
            self.assertEqual(result["ui_dist"]["largest_chunks"][0]["path"], "assets/app.js")
            self.assertEqual(result["ui_dist"]["largest_chunks"][0]["bytes"], 4096)
            self.assertTrue(result["sccache"]["available"])
            self.assertEqual(result["sccache"]["hit_rate_percent"], 75.0)
            self.assertTrue(result["latest_release"]["available"])
            self.assertEqual(result["latest_release"]["tag_name"], "v0.6.6")
            self.assertEqual(result["latest_release"]["total_bytes"], 160000000)

    def test_build_bundle_metrics_degrades_when_all_optional_absent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def missing(args: Sequence[str], cwd: Path | None) -> Any:
                return MOD.CommandResult(127, "", "not installed")

            result = MOD.collect_build_bundle_metrics(root, run_cmd=missing, now=FIXED_NOW)
            self.assertFalse(result["ui_dist"]["available"])
            self.assertFalse(result["sccache"]["available"])
            self.assertFalse(result["latest_release"]["available"])

    def test_redacted_e2e_debug_parses_report_and_sanitizes_details(self) -> None:
        report_md = (
            "# Informe e2e\n\n"
            "| Escenario | Estado | Duración | Detalle |\n"
            "|---|---|---|---|\n"
            "| `startup_smoke` | ✅ passed | 4.2 s | Arranca sin errores |\n"
            "| `library_filter` | ❌ failed | 12.5 s | error en /home/alice/secret |\n"
            "| `known_bug` | 🟡 xfail | 1.1 s | #400 conocido |\n\n"
            "## Rendimiento\n\n"
            "| Escenario | Métrica | Valor |\n"
            "|---|---|---|\n"
            "| `startup_smoke` | ttfb_ms | 118.5 |\n\n"
            "## library_filter\n\n"
            "- Artefactos: `/home/alice/.cache/syncify-e2e/run1`\n"
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root / "e2e-out/REPORT.md", report_md)
            result = MOD.collect_redacted_e2e_debug(root, now=FIXED_NOW)
            self.assertTrue(result["available"])
            self.assertEqual(result["summary"]["total"], 3)
            self.assertEqual(result["summary"]["passed"], 1)
            self.assertEqual(result["summary"]["failed"], 1)
            self.assertEqual(result["summary"]["xfail"], 1)
            self.assertEqual(result["perf"]["startup_smoke"]["ttfb_ms"], 118.5)
            # Unsafe detail containing /home/... must be redacted in the parsed output.
            failed_row = next(s for s in result["scenarios"] if s["name"] == "library_filter")
            self.assertEqual(failed_row["detail"], "[redacted]")
            self.assertEqual(MOD.check_redaction_safe(json.dumps(result)), [])


class RedactionGateTests(unittest.TestCase):
    def test_blocks_personal_paths_tokens_and_real_emails(self) -> None:
        unsafe_samples = [
            "artifact at /home/alice/.cache/syncify-e2e/run",
            r"saved under C:\Users\Bob\Music\song.flac",
            "db path ~/.local/share/com.syncify.app/library.db",
            "Authorization: Bearer abcdef1234567890xyz",
            "token = ghp_1234567890abcdef1234567890abcdef1234",
            "key = AIzaSyDummyKeyValue1234567890abcdef",
            "STITCH_API_KEY=supersecretvalue123456",
            "contact dev@realcompany.io for help",
        ]
        for sample in unsafe_samples:
            with self.subTest(sample=sample[:30]):
                violations = MOD.check_redaction_safe(sample)
                self.assertTrue(violations, f"expected violation for {sample!r}")

    def test_allows_redacted_report_and_example_emails(self) -> None:
        clean = (
            "# Informe e2e\n\n"
            "| Escenario | Estado | Duración | Detalle |\n"
            "|---|---|---|---|\n"
            "| `startup_smoke` | ✅ passed | 3.1 s | ok for tester@example.com |\n"
            "Fixture user: qa@sandbox.example\n"
            "Relative source: src-tauri/src/main.rs\n"
        )
        self.assertEqual(MOD.check_redaction_safe(clean), [])

    def test_upload_report_fails_closed_before_calling_stitch(self) -> None:
        called: list[list[str]] = []

        def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
            called.append(list(args))
            return MOD.CommandResult(0, json.dumps({"ok": True}), "")

        with tempfile.TemporaryDirectory() as tmp:
            bad_report = Path(tmp) / "REPORT.md"
            bad_report.write_text("Artefactos: /home/alan/.cache/e2e\n", encoding="utf-8")
            with self.assertRaises(MOD.RedactionError):
                MOD.upload_redacted_report(
                    "stitch",
                    bad_report,
                    workspace=MOD.DEFAULT_WORKSPACE,
                    run_cmd=fake_run,
                )
            self.assertEqual(called, [], "stitch must never be invoked when redaction fails")

            binary_file = Path(tmp) / "raw.bin"
            binary_file.write_bytes(b"\xff\xfe\x00\x01")
            with self.assertRaises(MOD.RedactionError):
                MOD.upload_redacted_report(
                    "stitch",
                    binary_file,
                    workspace=MOD.DEFAULT_WORKSPACE,
                    run_cmd=fake_run,
                )
            self.assertEqual(called, [])

            good_report = Path(tmp) / "CLEAN_REPORT.md"
            good_report.write_text("# Informe e2e\n| `smoke` | passed | 1.0 s | ok |\n", encoding="utf-8")
            res = MOD.upload_redacted_report(
                "stitch",
                good_report,
                workspace=MOD.DEFAULT_WORKSPACE,
                dry_run=True,
                run_cmd=fake_run,
            )
            self.assertEqual(res["action"], "upload_file")
            self.assertEqual(len(called), 1)
            self.assertEqual(called[0][:3], ["stitch", "upload", "file"])
            self.assertIn("--dry-run", called[0])


class PayloadSchemaAndRollingTests(unittest.TestCase):
    def test_payload_conforms_strictly_to_create_and_edit_schemas(self) -> None:
        create_schema = _sample_create_schema()
        edit_schema = _sample_edit_schema()
        self.assertEqual(MOD.validate_schema_dict(create_schema, verb="create"), [])
        self.assertEqual(MOD.validate_schema_dict(edit_schema, verb="edit"), [])

        sample_data = {
            "stream": "code_health_ratchets",
            "collected_at": "2026-12-26T12:00:00Z",
            "agents_claims": {},
            "ratchets": {},
            "eslint_max_warnings": {},
            "mutants_baseline": {},
            "tech_debt": {},
        }
        create_payload = MOD.build_create_payload(
            "code_health_ratchets",
            sample_data,
            workspace=MOD.DEFAULT_WORKSPACE,
            expire_days=7,
            dry_run=True,
            now=FIXED_NOW,
        )
        self.assertTrue(set(create_payload.keys()).issubset(set(create_schema["properties"].keys())))
        self.assertEqual(create_payload["resource"], "context")
        self.assertTrue(create_payload["dryRun"])
        body = create_payload["body"]
        self.assertTrue(set(body.keys()).issubset(set(create_schema["properties"]["body"]["properties"].keys())))
        self.assertEqual(body["dataSource"], "syncify.code_health_ratchets")
        self.assertEqual(body["annotations"]["syncify_stream"], "code_health_ratchets")
        self.assertEqual(body["expireTime"], "2027-01-02T12:00:00Z")
        self.assertIsInstance(json.loads(body["schema"]), dict)

        edit_payload = MOD.build_edit_payload(
            "ctx-123",
            "code_health_ratchets",
            sample_data,
            workspace=MOD.DEFAULT_WORKSPACE,
            dry_run=False,
            now=FIXED_NOW,
        )
        self.assertTrue(set(edit_payload.keys()).issubset(set(edit_schema["properties"].keys())))
        self.assertEqual(edit_payload["id"], "ctx-123")
        self.assertNotIn("dryRun", edit_payload)
        self.assertNotIn("expireTime", edit_payload["body"])

    def test_validate_schema_detects_missing_properties(self) -> None:
        bad_schema = {"properties": {"resource": {"const": "other"}, "body": {"properties": {}}}}
        issues = MOD.validate_schema_dict(bad_schema, verb="create")
        self.assertTrue(len(issues) >= 3)

    def test_rolling_mode_selects_edit_or_create_and_passes_dry_run(self) -> None:
        find_response = {
            "success": True,
            "data": {
                "resource": "context",
                "items": [
                    {
                        "id": "ctx-old",
                        "createTime": "2026-12-20T00:00:00Z",
                        "annotations": {"syncify_stream": "build_bundle_metrics"},
                    },
                    {
                        "id": "ctx-latest",
                        "createTime": "2026-12-25T00:00:00Z",
                        "annotations": {"syncify_stream": "build_bundle_metrics"},
                    },
                ],
                "isTruncated": False,
            },
        }
        calls: list[list[str]] = []

        def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
            calls.append(list(args))
            if args[:3] == ["stitch", "find", "context"]:
                return MOD.CommandResult(0, json.dumps(find_response), "")
            if args[:2] == ["stitch", "edit"] or args[:2] == ["stitch", "create"]:
                return MOD.CommandResult(0, json.dumps({"success": True, "data": {"dryRun": True}}), "")
            # Optional external tools absent in offline test.
            return MOD.CommandResult(127, "", "not installed")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stdout_buf = io.StringIO()
            stderr_buf = io.StringIO()
            with redirect_stdout(stdout_buf), redirect_stderr(stderr_buf):
                rc = MOD.main(
                    [
                        "--repo-root",
                        str(root),
                        "--stitch-bin",
                        "stitch",
                        "--streams",
                        "build_bundle_metrics,redacted_e2e_debug",
                        "--mode",
                        "rolling",
                        "--dry-run",
                    ],
                    run_cmd=fake_run,
                    now=FIXED_NOW,
                )
            self.assertEqual(rc, 0, stderr_buf.getvalue())
            summary = json.loads(stdout_buf.getvalue())
            by_stream = {item["stream"]: item for item in summary["synced"]}
            self.assertEqual(by_stream["build_bundle_metrics"]["action"], "edit")
            self.assertEqual(by_stream["build_bundle_metrics"]["context_id"], "ctx-latest")
            self.assertEqual(by_stream["redacted_e2e_debug"]["action"], "create")
            self.assertIsNone(by_stream["redacted_e2e_debug"]["context_id"])

            edit_call = next(c for c in calls if c[:2] == ["stitch", "edit"])
            self.assertEqual(edit_call[2:4], ["context", "ctx-latest"])
            edit_json = json.loads(edit_call[5])
            self.assertTrue(edit_json["dryRun"])
            self.assertEqual(edit_json["id"], "ctx-latest")

            create_call = next(c for c in calls if c[:2] == ["stitch", "create"])
            create_json = json.loads(create_call[4])
            self.assertTrue(create_json["dryRun"])
            self.assertEqual(create_json["body"]["annotations"]["syncify_stream"], "redacted_e2e_debug")

    def test_validate_schema_cli_flag(self) -> None:
        def fake_run(args: Sequence[str], cwd: Path | None) -> Any:
            if args[:4] == ["stitch", "create", "context", "--schema"]:
                return MOD.CommandResult(0, json.dumps(_sample_create_schema()), "")
            if args[:4] == ["stitch", "edit", "context", "--schema"]:
                return MOD.CommandResult(0, json.dumps(_sample_edit_schema()), "")
            return MOD.CommandResult(1, "", "unexpected")

        stdout_buf = io.StringIO()
        with redirect_stdout(stdout_buf):
            rc = MOD.main(["--stitch-bin", "stitch", "--validate-schema"], run_cmd=fake_run)
        self.assertEqual(rc, 0)
        parsed = json.loads(stdout_buf.getvalue())
        self.assertTrue(parsed["schema_validation"]["compatible"])


class SubprocessSecretScopingTests(unittest.TestCase):
    def test_scoped_subprocess_env_isolates_stitch_and_gh_secrets(self) -> None:
        base_env = {
            "PATH": "/usr/bin",
            "STITCH_API_KEY": "stitch-secret-value",
            "GH_TOKEN": "gh-secret-value",
            "GITHUB_TOKEN": "github-secret-value",
            "GH_ENTERPRISE_TOKEN": "ghe-secret-value",
            "LANG": "C.UTF-8",
        }

        for stitch_cmd in (
            ["stitch", "find", "context", "--json"],
            ["/workspace/tools/stitch-cli/node_modules/.bin/stitch", "create", "context"],
            ["C:\\repo\\tools\\stitch-cli\\node_modules\\.bin\\stitch.cmd", "edit", "context"],
        ):
            with self.subTest(cmd=stitch_cmd[0]):
                env = MOD.scoped_subprocess_env(stitch_cmd, base_env=base_env)
                self.assertEqual(env.get("STITCH_API_KEY"), "stitch-secret-value")
                self.assertEqual(env.get("PATH"), "/usr/bin")
                self.assertNotIn("GH_TOKEN", env)
                self.assertNotIn("GITHUB_TOKEN", env)
                self.assertNotIn("GH_ENTERPRISE_TOKEN", env)

        for gh_cmd in (
            ["gh", "run", "list", "--workflow", "ci.yml"],
            ["/usr/bin/gh", "issue", "list"],
        ):
            with self.subTest(cmd=gh_cmd[0]):
                env = MOD.scoped_subprocess_env(gh_cmd, base_env=base_env)
                self.assertEqual(env.get("GH_TOKEN"), "gh-secret-value")
                self.assertEqual(env.get("GITHUB_TOKEN"), "github-secret-value")
                self.assertNotIn("STITCH_API_KEY", env)

        other_env = MOD.scoped_subprocess_env(["sccache", "--show-stats"], base_env=base_env)
        self.assertNotIn("STITCH_API_KEY", other_env)
        self.assertNotIn("GH_TOKEN", other_env)
        self.assertNotIn("GITHUB_TOKEN", other_env)
        self.assertNotIn("GH_ENTERPRISE_TOKEN", other_env)
        self.assertEqual(other_env.get("PATH"), "/usr/bin")

    def test_default_run_cmd_passes_scoped_env_to_subprocess(self) -> None:
        from unittest import mock

        captured_envs: list[dict[str, str]] = []

        def fake_subprocess_run(*args: Any, **kwargs: Any) -> Any:
            captured_envs.append(dict(kwargs.get("env") or {}))
            return mock.Mock(returncode=0, stdout="ok", stderr="")

        fake_parent_env = {
            "PATH": "/usr/bin",
            "STITCH_API_KEY": "stitch-secret",
            "GH_TOKEN": "gh-secret",
            "GITHUB_TOKEN": "github-secret",
        }
        with (
            mock.patch.dict(MOD.os.environ, fake_parent_env, clear=True),
            mock.patch.object(MOD.subprocess, "run", side_effect=fake_subprocess_run),
        ):
            stitch_res = MOD.default_run_cmd(
                ["/workspace/tools/stitch-cli/node_modules/.bin/stitch", "find", "context"]
            )
            gh_res = MOD.default_run_cmd(["gh", "pr", "list"])

        self.assertEqual(stitch_res.returncode, 0)
        self.assertEqual(gh_res.returncode, 0)
        self.assertEqual(len(captured_envs), 2)

        stitch_env, gh_env = captured_envs
        self.assertEqual(stitch_env.get("STITCH_API_KEY"), "stitch-secret")
        self.assertNotIn("GH_TOKEN", stitch_env)
        self.assertNotIn("GITHUB_TOKEN", stitch_env)

        self.assertEqual(gh_env.get("GH_TOKEN"), "gh-secret")
        self.assertEqual(gh_env.get("GITHUB_TOKEN"), "github-secret")
        self.assertNotIn("STITCH_API_KEY", gh_env)


if __name__ == "__main__":
    unittest.main()
