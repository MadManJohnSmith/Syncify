#!/usr/bin/env python3
"""Unit tests for Wave 1 fast-dev gates: tools/vm-gate.sh, tools/prepush-check.sh, and ci.yml."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
VM_GATE = REPO_ROOT / "tools" / "vm-gate.sh"
PREPUSH_CHECK = REPO_ROOT / "tools" / "prepush-check.sh"
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
        timeout=30,
    )


def _init_repo_with_change(tmp_dir: Path, changed_files: dict[str, str] | None) -> Path:
    """Create a minimal git repo with origin/main and optional commit on HEAD."""
    repo = tmp_dir / "repo"
    repo.mkdir(parents=True, exist_ok=True)
    _git(repo, "init", "-b", "main")
    _git(repo, "config", "user.email", "test@example.com")
    _git(repo, "config", "user.name", "Test")

    (repo / "scripts").mkdir()
    (repo / "scripts" / "requirements.txt").write_text("PyYAML>=6.0.1\n", encoding="utf-8")
    (repo / "ui").mkdir()
    (repo / "ui" / "package-lock.json").write_text("{}\n", encoding="utf-8")
    (repo / "README.md").write_text("# Test\n", encoding="utf-8")

    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "initial")
    _git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")

    if changed_files:
        for rel_path, content in changed_files.items():
            target = repo / rel_path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
        _git(repo, "add", ".")
        _git(repo, "commit", "-m", "change")

    return repo


class CiWorkflowFastDevTests(unittest.TestCase):
    """Verify ci.yml fail-fast rustfmt placement and pip caching."""

    def setUp(self):
        self.workflow = yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))

    def test_rustfmt_runs_right_after_rust_toolchain_and_before_frontend_build(self):
        steps = self.workflow["jobs"]["rust"]["steps"]
        names = [step.get("name", "") for step in steps]
        runs = {step.get("name", ""): step.get("run", "") for step in steps}

        toolchain_idx = next(
            i for i, step in enumerate(steps)
            if str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@")
        )
        fmt_idx = names.index("cargo fmt --all -- --check")
        fe_build_idx = names.index("Construir frontend requerido por Tauri")
        check_idx = names.index("cargo check --workspace --all-targets --locked")

        self.assertEqual(fmt_idx, toolchain_idx + 1)
        self.assertLess(fmt_idx, fe_build_idx)
        self.assertLess(fmt_idx, check_idx)
        self.assertEqual(runs["cargo fmt --all -- --check"], "cargo fmt --all -- --check")

    def test_python_and_docs_jobs_enable_pip_cache(self):
        for job_name in ("python", "docs"):
            with self.subTest(job=job_name):
                steps = self.workflow["jobs"][job_name]["steps"]
                setup_python = next(
                    step for step in steps
                    if str(step.get("uses", "")).startswith("actions/setup-python@")
                )
                with_cfg = setup_python.get("with") or {}
                self.assertNotIn("cache", with_cfg)
                restore = next(
                    step for step in steps
                    if str(step.get("uses", "")).startswith("actions/cache/restore@")
                    and str((step.get("with") or {}).get("key", "")).startswith("pip-v2-")
                )
                save = next(
                    step for step in steps
                    if str(step.get("uses", "")).startswith("actions/cache/save@")
                    and str((step.get("with") or {}).get("key", "")).startswith("pip-v2-")
                )
                self.assertIn("scripts/requirements.txt", str((restore.get("with") or {}).get("key", "")))
                self.assertEqual(
                    (restore.get("with") or {}).get("key"),
                    (save.get("with") or {}).get("key"),
                )
                self.assertIn("github.ref == 'refs/heads/main'", str(save.get("if", "")))
                self.assertIn("steps.pip-cache.outputs.cache-hit != 'true'", str(save.get("if", "")))


@unittest.skipIf(sys.platform == "win32", "bash gate scripts require POSIX shell")
class VmGateTests(unittest.TestCase):
    """Deterministic --help and --dry-run tests for tools/vm-gate.sh."""

    def _run(self, *args: str, repo_root: Path | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        if repo_root is not None:
            env["VM_GATE_REPO_ROOT"] = str(repo_root)
        return subprocess.run(
            ["bash", str(VM_GATE), *args],
            capture_output=True,
            text=True,
            env=env,
            timeout=30,
        )

    def _commands(self, stdout: str) -> list[str]:
        return [line[4:] for line in stdout.splitlines() if line.startswith("==> ")]

    def test_help_exits_zero_and_lists_modes(self):
        proc = self._run("--help")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        for flag in ("--auto", "--full", "--fe-only", "--rust-only", "--python-only", "--docs-only", "--bootstrap", "--dry-run"):
            self.assertIn(flag, proc.stdout)

    def test_full_dry_run_enforces_fail_fast_order_and_single_offline_nextest(self):
        proc = self._run("--dry-run", "--full")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("areas=rust frontend python docs", proc.stdout)

        cmds = self._commands(proc.stdout)
        expected = [
            "cargo fmt --all -- --check",
            ".venv/bin/ruff check scripts",
            "npm --prefix ui run lint",
            "npm --prefix ui run build",
            "npm --prefix ui run test:run",
            ".venv/bin/python -m unittest discover -s scripts/tests",
            ".venv/bin/python -m unittest discover -s tools/identity_audio_bench/tests",
            "cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings",
            "cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run",
            "unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers --offline'",
            "cargo test --workspace --locked --doc",
            "cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1",
            "tools/update-agents-claims.sh --check",
        ]
        self.assertEqual(cmds, expected)
        build_nextest_cmds = [
            cmd
            for cmd in cmds
            if "cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run" == cmd
        ]
        exec_nextest_cmds = [cmd for cmd in cmds if "nextest" in cmd and "--no-run" not in cmd]
        self.assertEqual(len(build_nextest_cmds), 1)
        self.assertEqual(len(exec_nextest_cmds), 1)
        self.assertLess(cmds.index(build_nextest_cmds[0]), cmds.index(exec_nextest_cmds[0]))

    def test_explicit_area_modes_and_flags(self):
        cases = [
            (
                "--fe-only",
                "areas=frontend",
                [
                    "npm --prefix ui run lint",
                    "npm --prefix ui run build",
                    "npm --prefix ui run test:run",
                    "tools/update-agents-claims.sh --check",
                ],
            ),
            (
                "--rust-only",
                "areas=rust",
                [
                    "cargo fmt --all -- --check",
                    "cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings",
                    "cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run",
                    "unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers --offline'",
                    "cargo test --workspace --locked --doc",
                    "cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1",
                    "tools/update-agents-claims.sh --check",
                ],
            ),
            (
                "--python-only",
                "areas=python",
                [
                    ".venv/bin/ruff check scripts",
                    ".venv/bin/python -m unittest discover -s scripts/tests",
                    ".venv/bin/python -m unittest discover -s tools/identity_audio_bench/tests",
                    "tools/update-agents-claims.sh --check",
                ],
            ),
            (
                "--docs-only",
                "areas=docs",
                [
                    ".venv/bin/python -m unittest discover -s scripts/tests",
                    "PYTHONPATH=tools .venv/bin/python -m identity_audio_bench freeze --check",
                    "tools/update-agents-claims.sh --check",
                ],
            ),
        ]
        for mode_flag, expected_header, expected_cmds in cases:
            with self.subTest(mode=mode_flag):
                proc = self._run("--dry-run", mode_flag)
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assertIn(expected_header, proc.stdout)
                self.assertEqual(self._commands(proc.stdout), expected_cmds)

    def test_update_claims_and_bootstrap_flags_in_dry_run(self):
        proc = self._run("--dry-run", "--docs-only", "--bootstrap", "--update-claims")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        cmds = self._commands(proc.stdout)
        self.assertTrue(any(cmd.startswith("bootstrap .venv -> ") for cmd in cmds))
        self.assertTrue(any(cmd.startswith("bootstrap ui/node_modules -> ") for cmd in cmds))
        self.assertEqual(cmds[-1], "tools/update-agents-claims.sh")

    def test_auto_mode_detects_changed_areas_and_falls_back_on_empty_or_unknown(self):
        cases = [
            ("frontend", {"ui/src/App.vue": "<template/>\n"}, "areas=frontend"),
            ("rust", {"src-tauri/src/lib.rs": "// test\n"}, "areas=rust"),
            ("python", {"scripts/helper.py": "x = 1\n"}, "areas=python"),
            ("docs", {"docs/note.md": "# Note\n"}, "areas=docs"),
            ("empty fallback", None, "areas=rust frontend python docs"),
            ("unknown fallback", {"UNKNOWN_ROOT_FILE": "hello\n"}, "areas=rust frontend python docs"),
        ]
        for label, files, expected_areas in cases:
            with self.subTest(case=label):
                with tempfile.TemporaryDirectory() as tmp:
                    repo = _init_repo_with_change(Path(tmp), files)
                    proc = self._run("--dry-run", "--auto", repo_root=repo)
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                    self.assertIn(expected_areas, proc.stdout)


@unittest.skipIf(sys.platform == "win32", "bash gate scripts require POSIX shell")
class PrepushCheckTests(unittest.TestCase):
    """Area-aware --help and --dry-run tests for tools/prepush-check.sh."""

    def _run(self, *args: str, repo_root: Path) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        env["PREPUSH_REPO_ROOT"] = str(repo_root)
        return subprocess.run(
            ["bash", str(PREPUSH_CHECK), *args],
            capture_output=True,
            text=True,
            env=env,
            timeout=30,
        )

    def _commands(self, stdout: str) -> list[str]:
        return [line[4:] for line in stdout.splitlines() if line.startswith("==> ")]

    def test_help_exits_zero(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = _init_repo_with_change(Path(tmp), None)
            proc = self._run("--help", repo_root=repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            for flag in ("--with-tests", "--force", "--dry-run"):
                self.assertIn(flag, proc.stdout)

    def test_area_aware_classification_skips_clippy_when_rust_untouched(self):
        with tempfile.TemporaryDirectory() as tmp:
            docs_repo = _init_repo_with_change(Path(tmp) / "docs", {"docs/x.md": "# X\n"})
            proc = self._run("--dry-run", repo_root=docs_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("areas=docs", proc.stdout)
            self.assertNotIn("cargo clippy", proc.stdout)
            self.assertIn("scripts/tests/test_docs_consistency.py", proc.stdout)

            fe_repo = _init_repo_with_change(Path(tmp) / "fe", {"ui/src/View.vue": "<template/>\n"})
            proc = self._run("--dry-run", repo_root=fe_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(
                self._commands(proc.stdout),
                ["npm --prefix ui run lint", "npx --prefix ui vue-tsc --noEmit"],
            )
            proc_tests = self._run("--dry-run", "--with-tests", repo_root=fe_repo)
            self.assertEqual(proc_tests.returncode, 0, proc_tests.stderr)
            self.assertEqual(
                self._commands(proc_tests.stdout),
                [
                    "npm --prefix ui run lint",
                    "npx --prefix ui vue-tsc --noEmit",
                    "npm --prefix ui run test:run",
                ],
            )

            py_repo = _init_repo_with_change(Path(tmp) / "py", {"scripts/x.py": "a = 1\n"})
            proc = self._run("--dry-run", repo_root=py_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(
                self._commands(proc.stdout),
                [
                    ".venv/bin/ruff check scripts tools",
                    ".venv/bin/python -m unittest discover -s scripts/tests",
                ],
            )

    def test_rust_and_force_run_rust_gates(self):
        with tempfile.TemporaryDirectory() as tmp:
            rust_repo = _init_repo_with_change(Path(tmp) / "rs", {"src-tauri/src/a.rs": "// rs\n"})
            proc = self._run("--dry-run", "--with-tests", repo_root=rust_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(
                self._commands(proc.stdout),
                [
                    "cargo fmt --all -- --check",
                    "cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings",
                    "cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers",
                    "cargo test --workspace --locked --doc",
                ],
            )

            docs_repo = _init_repo_with_change(Path(tmp) / "docs", {"docs/x.md": "# X\n"})
            forced = self._run("--dry-run", "--force", repo_root=docs_repo)
            self.assertEqual(forced.returncode, 0, forced.stderr)
            cmds = self._commands(forced.stdout)
            self.assertIn("cargo fmt --all -- --check", cmds)
            self.assertIn(
                "cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings",
                cmds,
            )


if __name__ == "__main__":
    unittest.main()
