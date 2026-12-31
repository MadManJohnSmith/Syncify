#!/usr/bin/env python3
"""Unit tests for Wave 1 fast-dev gates: tools/vm-gate.sh, tools/prepush-check.sh, and ci.yml."""

from __future__ import annotations

import importlib.util
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
VM_GATE = REPO_ROOT / "tools" / "vm-gate.sh"
PREPUSH_CHECK = REPO_ROOT / "tools" / "prepush-check.sh"
DOCTOR_SCRIPT = REPO_ROOT / "tools" / "doctor.sh"
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"
DOCS_GATE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "_docs-gate.yml"
PIP_CACHE_ACTION = REPO_ROOT / ".github" / "actions" / "pip-cache-install" / "action.yml"
FILTERS_YML = REPO_ROOT / ".github" / "filters.yml"
RUST_TOOLCHAIN = REPO_ROOT / "rust-toolchain.toml"
RUFF_VERSION_FILE = REPO_ROOT / "scripts" / "ci" / "ruff-version"
CLASSIFY_AREAS_SCRIPT = REPO_ROOT / "scripts" / "ci" / "classify_areas.py"

EXPECTED_DOCS_GATE_CMDS = [
    ".venv/bin/python scripts/tests/test_docs_consistency.py",
    ".venv/bin/python scripts/tests/test_readme_claims.py",
    ".venv/bin/python scripts/tests/test_agents_claims.py",
    ".venv/bin/python scripts/tests/test_allow_and_copy_ratchets.py",
    ".venv/bin/python scripts/tests/test_dead_code_allow_ratchet.py",
    ".venv/bin/python scripts/tests/test_silent_write_ratchet.py",
    "PYTHONPATH=tools .venv/bin/python -m identity_audio_bench freeze --check",
]

CLIPPY_DEFAULT_CMD = "cargo clippy --workspace --all-targets --locked -- -D warnings"
CLIPPY_TEST_HELPERS_CMD = (
    "cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings"
)


def _load_classify_areas():
    spec = importlib.util.spec_from_file_location("classify_areas", CLASSIFY_AREAS_SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


CLASSIFY_AREAS = _load_classify_areas()


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
        timeout=30,
    )


def _init_repo_with_change(
    tmp_dir: Path,
    changed_files: dict[str, str] | None,
    *,
    with_origin_main: bool = True,
) -> Path:
    """Create a minimal git repo with optional origin/main and commit on HEAD."""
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
    if with_origin_main:
        _git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")

    if changed_files:
        for rel_path, content in changed_files.items():
            target = repo / rel_path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
        _git(repo, "add", ".")
        _git(repo, "commit", "-m", "change")

    return repo


class ClassifyAreasTests(unittest.TestCase):
    """Offline tests for scripts/ci/classify_areas.py stdlib parser and glob matching."""

    def test_stdlib_parser_matches_pyyaml_for_filters_yml(self):
        raw_text = FILTERS_YML.read_text(encoding="utf-8")
        parsed_stdlib = CLASSIFY_AREAS.parse_filters_yml(raw_text)
        parsed_yaml = yaml.safe_load(raw_text)
        self.assertEqual(parsed_stdlib, parsed_yaml)

    def test_glob_matching_and_area_classification(self):
        filters = CLASSIFY_AREAS.load_filters(FILTERS_YML)
        cases = [
            ("rust-toolchain.toml", ["rust-toolchain.toml"], ["rust"]),
            (".github/filters.yml", [".github/filters.yml"], ["rust", "frontend", "python", "docs"]),
            ("src-tauri code", ["src-tauri/src/lib.rs"], ["rust", "docs"]),
            ("crates code", ["crates/syncify-core/src/lib.rs"], ["rust", "docs"]),
            ("Cargo.toml", ["Cargo.toml"], ["rust", "docs"]),
            ("ui code", ["ui/src/App.vue"], ["frontend", "docs"]),
            ("tools script", ["tools/vm-gate.sh"], ["python"]),
            ("root markdown", ["README.md"], ["docs"]),
            ("nested markdown", ["docs/adr/0001-example.md"], ["docs"]),
            ("native deps script", ["scripts/install_native_deps.sh"], ["rust", "python"]),
        ]
        for label, paths, expected in cases:
            with self.subTest(case=label):
                self.assertEqual(CLASSIFY_AREAS.classify_paths(paths, filters), expected)

    def test_fallbacks_on_empty_missing_base_and_unmatched_paths(self):
        filters = CLASSIFY_AREAS.load_filters(FILTERS_YML)
        all_areas = ["rust", "frontend", "python", "docs"]
        self.assertEqual(CLASSIFY_AREAS.classify_paths([], filters), all_areas)
        self.assertEqual(
            CLASSIFY_AREAS.classify_paths(["docs/note.md"], filters, base_missing=True),
            all_areas,
        )
        self.assertEqual(CLASSIFY_AREAS.classify_paths(["UNKNOWN_ROOT_FILE"], filters), all_areas)
        self.assertEqual(
            CLASSIFY_AREAS.classify_paths(["src-tauri/src/lib.rs", "UNKNOWN_ROOT_FILE"], filters),
            all_areas,
        )


class CiWorkflowFastDevTests(unittest.TestCase):
    """Verify ci.yml fail-fast rustfmt placement, pip caching, and local pin parity."""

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
        prebuild_idx = names.index(
            "Compilar binarios de test sin ejecutar (base del manifiesto comctl32)"
        )

        self.assertNotIn("cargo check --workspace --all-targets --locked", names)
        self.assertEqual(fmt_idx, toolchain_idx + 1)
        self.assertLess(fmt_idx, fe_build_idx)
        self.assertLess(fmt_idx, prebuild_idx)
        self.assertEqual(runs["cargo fmt --all -- --check"], "cargo fmt --all -- --check")

    def test_python_and_docs_jobs_enable_pip_cache(self):
        docs_gate_workflow = yaml.safe_load(DOCS_GATE_WORKFLOW.read_text(encoding="utf-8"))
        pip_action = yaml.safe_load(PIP_CACHE_ACTION.read_text(encoding="utf-8"))
        action_steps = pip_action["runs"]["steps"]

        restore = next(
            step for step in action_steps
            if str(step.get("uses", "")).startswith("actions/cache/restore@")
        )
        save = next(
            step for step in action_steps
            if str(step.get("uses", "")).startswith("actions/cache/save@")
        )
        self.assertEqual(restore.get("id"), "pip-cache")
        self.assertEqual((restore.get("with") or {}).get("key"), "${{ inputs.key }}")
        self.assertEqual(
            (restore.get("with") or {}).get("key"),
            (save.get("with") or {}).get("key"),
        )
        self.assertIn("github.ref == 'refs/heads/main'", str(save.get("if", "")))
        self.assertIn("steps.pip-cache.outputs.cache-hit != 'true'", str(save.get("if", "")))

        for job_name in ("python", "docs"):
            with self.subTest(job=job_name):
                job = self.workflow["jobs"][job_name]
                if "steps" in job:
                    steps = job["steps"]
                else:
                    self.assertEqual(job.get("uses"), "./.github/workflows/_docs-gate.yml")
                    steps = docs_gate_workflow["jobs"]["docs"]["steps"]

                setup_python = next(
                    step for step in steps
                    if str(step.get("uses", "")).startswith("actions/setup-python@")
                )
                with_cfg = setup_python.get("with") or {}
                self.assertNotIn("cache", with_cfg)

                pip_cache_step = next(
                    step for step in steps
                    if str(step.get("uses", "")) == "./.github/actions/pip-cache-install"
                )
                pip_key = str((pip_cache_step.get("with") or {}).get("key", ""))
                self.assertTrue(pip_key.startswith("pip-v2-"), f"unexpected pip cache key: {pip_key!r}")
                self.assertIn("scripts/requirements.txt", pip_key)

    def test_rust_and_ruff_pins_match_ci_workflow_and_are_not_hardcoded_in_local_scripts(self):
        ci_text = CI_WORKFLOW.read_text(encoding="utf-8")

        # Ruff pin parity between scripts/ci/ruff-version and ci.yml.
        pinned_ruff = RUFF_VERSION_FILE.read_text(encoding="utf-8").strip()
        self.assertTrue(pinned_ruff, "scripts/ci/ruff-version must not be empty")
        ci_ruff_matches = re.findall(r"ruff==([0-9]+\.[0-9]+\.[0-9]+)", ci_text)
        self.assertTrue(ci_ruff_matches, "ci.yml must pin ruff==<version>")
        self.assertEqual(set(ci_ruff_matches), {pinned_ruff})

        # Local scripts must read scripts/ci/ruff-version instead of hardcoding ruff==<ver>.
        vm_gate_text = VM_GATE.read_text(encoding="utf-8")
        doctor_text = DOCTOR_SCRIPT.read_text(encoding="utf-8")
        self.assertIn("scripts/ci/ruff-version", vm_gate_text)
        self.assertIn("scripts/ci/ruff-version", doctor_text)
        self.assertNotIn(f"ruff=={pinned_ruff}", vm_gate_text)
        self.assertNotIn(f'expected_ruff="{pinned_ruff}"', doctor_text)

        # Rust toolchain pin parity between rust-toolchain.toml and ci.yml.
        rust_toml_text = RUST_TOOLCHAIN.read_text(encoding="utf-8")
        channel_match = re.search(r'^\s*channel\s*=\s*"([^"]+)"', rust_toml_text, re.MULTILINE)
        self.assertIsNotNone(channel_match, "rust-toolchain.toml must declare channel")
        pinned_rust = channel_match.group(1)

        ci_rust_comments = re.findall(
            r"uses:\s*dtolnay/rust-toolchain@[0-9a-f]+\s*#\s*([0-9]+\.[0-9]+\.[0-9]+)",
            ci_text,
        )
        self.assertTrue(ci_rust_comments, "ci.yml must document pinned dtolnay/rust-toolchain version")
        self.assertEqual(set(ci_rust_comments), {pinned_rust})

        # vm-gate.sh must derive RUSTUP_TOOLCHAIN from rust-toolchain.toml, not hardcode it.
        self.assertIn("rust-toolchain.toml", vm_gate_text)
        self.assertNotIn(f"RUSTUP_TOOLCHAIN:-{pinned_rust}", vm_gate_text)

    def test_ci_clippy_and_ruff_commands_match_expected_constants(self):
        rust_steps = self.workflow["jobs"]["rust"]["steps"]
        clippy_step = next(step for step in rust_steps if step.get("name") == "cargo clippy estricto")
        clippy_lines = [line.strip() for line in clippy_step["run"].splitlines() if line.strip()]
        self.assertEqual(clippy_lines, [CLIPPY_DEFAULT_CMD, CLIPPY_TEST_HELPERS_CMD])

        py_steps = self.workflow["jobs"]["python"]["steps"]
        ruff_step = next(step for step in py_steps if "Ruff" in str(step.get("name", "")))
        self.assertIn("ruff check scripts tools", ruff_step["run"])


@unittest.skipIf(sys.platform == "win32", "bash gate scripts require POSIX shell")
class VmGateTests(unittest.TestCase):
    """Deterministic --help and --dry-run tests for tools/vm-gate.sh."""

    def _run(
        self,
        *args: str,
        repo_root: Path | None = None,
        extra_env: dict[str, str | None] | None = None,
    ) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        if repo_root is not None:
            env["VM_GATE_REPO_ROOT"] = str(repo_root)
        if extra_env:
            for key, value in extra_env.items():
                if value is None:
                    env.pop(key, None)
                else:
                    env[key] = value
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
            ".venv/bin/ruff check scripts tools",
            "npm --prefix ui run lint",
            "npm --prefix ui run build",
            "npm --prefix ui run test:run",
            ".venv/bin/python -m unittest discover -s scripts/tests",
            ".venv/bin/python -m unittest discover -s tools/identity_audio_bench/tests",
            CLIPPY_DEFAULT_CMD,
            CLIPPY_TEST_HELPERS_CMD,
            "cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run",
            "unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers --offline'",
            "python3 scripts/ci/run_doctests_if_present.py",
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
                    CLIPPY_DEFAULT_CMD,
                    CLIPPY_TEST_HELPERS_CMD,
                    "cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run",
                    "unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers --offline'",
                    "python3 scripts/ci/run_doctests_if_present.py",
                    "cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1",
                    "tools/update-agents-claims.sh --check",
                ],
            ),
            (
                "--python-only",
                "areas=python",
                [
                    ".venv/bin/ruff check scripts tools",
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
            ("frontend", {"ui/src/App.vue": "<template/>\n"}, "areas=frontend docs"),
            ("rust src-tauri", {"src-tauri/src/lib.rs": "// test\n"}, "areas=rust docs"),
            ("rust crates", {"crates/syncify-core/src/lib.rs": "// test\n"}, "areas=rust docs"),
            ("rust Cargo.toml", {"Cargo.toml": "[workspace]\n"}, "areas=rust docs"),
            ("rust-toolchain.toml", {"rust-toolchain.toml": '[toolchain]\nchannel = "1.98.1"\n'}, "areas=rust "),
            (".github/filters.yml", {".github/filters.yml": FILTERS_YML.read_text(encoding="utf-8")}, "areas=rust frontend python docs"),
            ("python", {"scripts/helper.py": "x = 1\n"}, "areas=python "),
            ("docs", {"docs/note.md": "# Note\n"}, "areas=docs "),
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

    def test_auto_mode_missing_base_falls_back_to_all_areas(self):
        with tempfile.TemporaryDirectory() as tmp:
            # Explicit nonexistent --base
            repo_with_base = _init_repo_with_change(Path(tmp) / "explicit", {"docs/note.md": "# Note\n"})
            proc = self._run("--dry-run", "--auto", "--base", "refs/heads/does-not-exist", repo_root=repo_with_base)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("areas=rust frontend python docs", proc.stdout)

            # Repo with single commit and no origin/main or HEAD~1
            repo_no_base = _init_repo_with_change(Path(tmp) / "nobase", None, with_origin_main=False)
            proc2 = self._run("--dry-run", "--auto", repo_root=repo_no_base)
            self.assertEqual(proc2.returncode, 0, proc2.stderr)
            self.assertIn("areas=rust frontend python docs", proc2.stdout)

    def test_rustup_toolchain_derived_from_rust_toolchain_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = _init_repo_with_change(tmp_path / "fixture", None)
            (repo / "rust-toolchain.toml").write_text(
                '[toolchain]\nchannel = "1.99.9"\n',
                encoding="utf-8",
            )
            fake_home = tmp_path / "home"
            fake_home.mkdir()
            stub_bin = tmp_path / "bin"
            stub_bin.mkdir()
            cargo_stub = stub_bin / "cargo"
            cargo_stub.write_text(
                '#!/usr/bin/env sh\necho "OBSERVED_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-<unset>}"\nexit 99\n',
                encoding="utf-8",
            )
            cargo_stub.chmod(0o755)

            path_with_stub = f"{stub_bin}:{os.environ.get('PATH', '')}"

            # Unset RUSTUP_TOOLCHAIN -> derived from rust-toolchain.toml.
            proc = self._run(
                "--rust-only",
                repo_root=repo,
                extra_env={"HOME": str(fake_home), "RUSTUP_TOOLCHAIN": None, "PATH": path_with_stub},
            )
            self.assertEqual(proc.returncode, 99, proc.stderr)
            self.assertIn("OBSERVED_TOOLCHAIN=1.99.9", proc.stdout)

            # Explicit RUSTUP_TOOLCHAIN in env -> preserved.
            proc_override = self._run(
                "--rust-only",
                repo_root=repo,
                extra_env={"HOME": str(fake_home), "RUSTUP_TOOLCHAIN": "nightly-2026-01-01", "PATH": path_with_stub},
            )
            self.assertEqual(proc_override.returncode, 99, proc_override.stderr)
            self.assertIn("OBSERVED_TOOLCHAIN=nightly-2026-01-01", proc_override.stdout)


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
            self.assertIn("areas=docs ", proc.stdout)
            self.assertNotIn("cargo clippy", proc.stdout)
            cmds = self._commands(proc.stdout)
            for expected_cmd in EXPECTED_DOCS_GATE_CMDS:
                self.assertIn(expected_cmd, cmds)

            fe_repo = _init_repo_with_change(Path(tmp) / "fe", {"ui/src/View.vue": "<template/>\n"})
            proc = self._run("--dry-run", repo_root=fe_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("areas=frontend docs", proc.stdout)
            self.assertEqual(
                self._commands(proc.stdout),
                [
                    "npm --prefix ui run lint",
                    "npx --prefix ui vue-tsc --noEmit",
                    *EXPECTED_DOCS_GATE_CMDS,
                ],
            )
            proc_tests = self._run("--dry-run", "--with-tests", repo_root=fe_repo)
            self.assertEqual(proc_tests.returncode, 0, proc_tests.stderr)
            self.assertEqual(
                self._commands(proc_tests.stdout),
                [
                    "npm --prefix ui run lint",
                    "npx --prefix ui vue-tsc --noEmit",
                    "npm --prefix ui run test:run",
                    *EXPECTED_DOCS_GATE_CMDS,
                ],
            )

            py_repo = _init_repo_with_change(Path(tmp) / "py", {"scripts/x.py": "a = 1\n"})
            proc = self._run("--dry-run", repo_root=py_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("areas=python ", proc.stdout)
            self.assertEqual(
                self._commands(proc.stdout),
                [
                    ".venv/bin/ruff check scripts tools",
                    ".venv/bin/python -m unittest discover -s scripts/tests",
                ],
            )

    def test_rust_and_force_run_dual_feature_clippy_and_docs_gates(self):
        with tempfile.TemporaryDirectory() as tmp:
            rust_repo = _init_repo_with_change(Path(tmp) / "rs", {"src-tauri/src/a.rs": "// rs\n"})
            proc = self._run("--dry-run", "--with-tests", repo_root=rust_repo)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("areas=rust docs", proc.stdout)
            self.assertEqual(
                self._commands(proc.stdout),
                [
                    "cargo fmt --all -- --check",
                    *EXPECTED_DOCS_GATE_CMDS,
                    CLIPPY_DEFAULT_CMD,
                    CLIPPY_TEST_HELPERS_CMD,
                    "cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers",
                    "python3 scripts/ci/run_doctests_if_present.py",
                ],
            )

            docs_repo = _init_repo_with_change(Path(tmp) / "docs", {"docs/x.md": "# X\n"})
            forced = self._run("--dry-run", "--force", repo_root=docs_repo)
            self.assertEqual(forced.returncode, 0, forced.stderr)
            cmds = self._commands(forced.stdout)
            self.assertIn("cargo fmt --all -- --check", cmds)
            self.assertIn(CLIPPY_DEFAULT_CMD, cmds)
            self.assertIn(CLIPPY_TEST_HELPERS_CMD, cmds)
            self.assertLess(cmds.index(CLIPPY_DEFAULT_CMD), cmds.index(CLIPPY_TEST_HELPERS_CMD))

    def test_filter_parity_and_all_areas_fallback_on_unmatched_or_missing_base(self):
        cases = [
            ("rust-toolchain.toml", {"rust-toolchain.toml": '[toolchain]\nchannel = "1.98.1"\n'}, True, "areas=rust "),
            (".github/filters.yml", {".github/filters.yml": FILTERS_YML.read_text(encoding="utf-8")}, True, "areas=rust frontend python docs"),
            ("crates code", {"crates/syncify-core/src/lib.rs": "// rs\n"}, True, "areas=rust docs"),
            ("Cargo.toml", {"Cargo.toml": "[workspace]\n"}, True, "areas=rust docs"),
            ("empty diff fallback", None, True, "areas=rust frontend python docs"),
            ("unmatched path fallback", {"UNKNOWN_ROOT_FILE": "x\n"}, True, "areas=rust frontend python docs"),
            ("missing base fallback", {"docs/x.md": "# X\n"}, False, "areas=rust frontend python docs"),
        ]
        for label, files, with_origin_main, expected_areas in cases:
            with self.subTest(case=label):
                with tempfile.TemporaryDirectory() as tmp:
                    repo = _init_repo_with_change(Path(tmp), files, with_origin_main=with_origin_main)
                    proc = self._run("--dry-run", repo_root=repo)
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                    self.assertIn(expected_areas, proc.stdout)


if __name__ == "__main__":
    unittest.main()
