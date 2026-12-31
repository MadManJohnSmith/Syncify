#!/usr/bin/env python3
"""Workflow contract tests ensuring quality ratchet suites run on guarded PRs.

Pull requests that modify only `src-tauri/**`, `crates/**`, `ui/**`, or
`docs/Deuda_Tecnica_y_UX.md` activate the `docs` area (not `python`). This
contract parses `.github/workflows/ci.yml` and its `dorny/paths-filter`
configuration to verify that:

1. Every guarded code path (`src-tauri/**`, `crates/**`, `ui/**`) and
   `docs/Deuda_Tecnica_y_UX.md` activates a CI job that runs all three
   stdlib-only ratchet test modules via `python -m unittest`.
2. The `python` job continues to run full `scripts/tests` unittest discovery
   without adding `src-tauri/**`, `crates/**`, or `ui/**` to the `python`
   path filter.
"""

from __future__ import annotations

import ast
import fnmatch
import importlib.util
import re
import shlex
import sys
import unittest
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
CI_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "ci.yml"
DOCS_CHECK_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "docs-check.yml"

SILENT_WRITE_RATCHET_MODULE = "scripts/tests/test_silent_write_ratchet.py"
RATCHET_MODULES = (
    "scripts/tests/test_allow_and_copy_ratchets.py",
    "scripts/tests/test_dead_code_allow_ratchet.py",
    SILENT_WRITE_RATCHET_MODULE,
)

DOCS_CHECK_GUARDED_PATHS = (
    "docs/Deuda_Tecnica_y_UX.md",
    "docs/DT-M-protocolo-audio-identidad.md",
    "docs/DT-M-protocolo-audio-identidad.sha256",
)

GUARDED_CODE_PATTERNS = (
    "src-tauri/**",
    "crates/**",
    "ui/**",
)

GUARDED_SAMPLE_PATHS = (
    ("rust_src_tauri_only", ["src-tauri/src/lib.rs"]),
    ("rust_crates_only", ["crates/syncify-core/src/lib.rs"]),
    ("ui_only", ["ui/src/App.vue"]),
    ("d06_doc_only", ["docs/Deuda_Tecnica_y_UX.md"]),
)


def _load_resolve_areas():
    module_name = "ci_ratchet_wiring_resolve_areas"
    path = REPO_ROOT / "scripts" / "ci" / "resolve_areas.py"
    spec = importlib.util.spec_from_file_location(module_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    spec.loader.exec_module(module)
    return module


RESOLVE_AREAS = _load_resolve_areas()


def _glob_to_regex(pattern: str) -> re.Pattern[str]:
    """Translate a dorny/paths-filter glob into a full-match regex."""
    tokens: list[str] = ["\\A"]
    i = 0
    length = len(pattern)
    while i < length:
        if pattern.startswith("**/", i):
            tokens.append("(?:.+/)?")
            i += 3
        elif pattern.startswith("**", i):
            tokens.append(".*")
            i += 2
        elif pattern[i] == "*":
            tokens.append("[^/]*")
            i += 1
        elif pattern[i] == "?":
            tokens.append("[^/]")
            i += 1
        else:
            tokens.append(re.escape(pattern[i]))
            i += 1
    tokens.append("\\Z")
    return re.compile("".join(tokens))


def _matches_any(path: str, patterns: list[str]) -> bool:
    normalized = path.removeprefix("./")
    return any(_glob_to_regex(pattern).match(normalized) is not None for pattern in patterns)


def _evaluate_filters(filters: dict[str, list[str]], changed_files: list[str]) -> dict[str, str]:
    return {
        key: "true" if any(_matches_any(path, patterns) for path in changed_files) else "false"
        for key, patterns in filters.items()
    }


def _load_ci_filters(workflow: dict) -> dict[str, list[str]]:
    changed_steps = ((workflow.get("jobs") or {}).get("changed") or {}).get("steps") or []
    filter_step = next(
        (
            step
            for step in changed_steps
            if isinstance(step, dict)
            and str(step.get("uses") or "").strip().startswith("dorny/paths-filter@")
        ),
        None,
    )
    if filter_step is None:
        raise AssertionError("ci.yml must define a dorny/paths-filter step in jobs.changed")
    raw_filters = (filter_step.get("with") or {}).get("filters")
    if not isinstance(raw_filters, str):
        raise AssertionError("dorny/paths-filter step must declare `with.filters`")
    filters_file = REPO_ROOT / raw_filters.strip()
    if "\n" not in raw_filters and filters_file.is_file():
        parsed = yaml.safe_load(filters_file.read_text(encoding="utf-8"))
    else:
        parsed = yaml.safe_load(raw_filters)
    if not isinstance(parsed, dict):
        raise AssertionError("Parsed dorny/paths-filter config must be a mapping")
    return parsed


def _step_runs_for_area(step: dict, area: str) -> bool:
    cond = str(step.get("if") or "")
    return (
        "needs.changed.result == 'success'" in cond
        and f"contains(fromJSON(needs.changed.outputs.areas || '[]'), '{area}')" in cond
        and f"!contains(fromJSON(needs.changed.outputs.areas || '[]'), '{area}')" not in cond
    )


def _extract_discover_pattern(tokens: list[str]) -> str | None:
    """Return the `-p`/`--pattern` argument passed to `unittest discover`, if any."""
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok in ("-p", "--pattern") and i + 1 < len(tokens):
            return tokens[i + 1]
        if tok.startswith("--pattern="):
            return tok.split("=", 1)[1]
        if tok.startswith("-p") and len(tok) > 2:
            return tok[2:].lstrip("=")
        i += 1
    return None


def _is_unfiltered_scripts_tests_discovery(run_cmd: str) -> bool:
    """Return True if `run_cmd` invokes full `unittest discover -s scripts/tests` (no `-p` or default `test_*.py`)."""
    for raw_line in run_cmd.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if "python -m unittest" not in line or "discover -s scripts/tests" not in line:
            continue
        try:
            tokens = shlex.split(line)
        except ValueError:
            continue
        pattern = _extract_discover_pattern(tokens)
        if pattern is None or pattern == "test_*.py":
            return True
    return False


def _job_executes_all_ratchets(job: dict, area: str) -> bool:
    """Return True if `job` runs all three ratchet modules when `area` is active."""
    covered: set[str] = set()
    for step in job.get("steps") or []:
        if not isinstance(step, dict) or not _step_runs_for_area(step, area):
            continue
        run_cmd = str(step.get("run") or "")
        for raw_line in run_cmd.splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#") or "python -m unittest" not in line:
                continue
            if "discover -s scripts/tests" in line:
                try:
                    tokens = shlex.split(line)
                except ValueError:
                    continue
                pattern = _extract_discover_pattern(tokens)
                if pattern is None:
                    covered.update(RATCHET_MODULES)
                else:
                    for module in RATCHET_MODULES:
                        if fnmatch.fnmatch(Path(module).name, pattern):
                            covered.add(module)
                continue
            for module in RATCHET_MODULES:
                if module in line:
                    covered.add(module)
    return covered == set(RATCHET_MODULES)


def _job_runs_unfiltered_discovery(job: dict, area: str) -> bool:
    """Return True if `job` runs full unfiltered `scripts/tests` discovery when `area` is active."""
    for step in job.get("steps") or []:
        if not isinstance(step, dict) or not _step_runs_for_area(step, area):
            continue
        if _is_unfiltered_scripts_tests_discovery(str(step.get("run") or "")):
            return True
    return False


def _step_is_disabled(step: dict) -> bool:
    cond = str(step.get("if") or "").strip().lower()
    return cond in ("false", "${{ false }}")


def _job_executes_unittest_module(job: dict, module: str) -> bool:
    """Return True if an unconditional job runs `module` via `python -m unittest`."""
    module_name = Path(module).name
    for step in job.get("steps") or []:
        if not isinstance(step, dict) or _step_is_disabled(step):
            continue
        run_cmd = str(step.get("run") or "")
        for raw_line in run_cmd.splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#") or "python -m unittest" not in line:
                continue
            if "discover -s scripts/tests" in line:
                try:
                    tokens = shlex.split(line)
                except ValueError:
                    continue
                pattern = _extract_discover_pattern(tokens)
                if pattern is None or fnmatch.fnmatch(module_name, pattern):
                    return True
                continue
            if module in line:
                return True
    return False


def _job_executes_audio_freeze_check(job: dict) -> bool:
    """Return True if an unconditional job runs `identity_audio_bench freeze --check`."""
    job_env = job.get("env") if isinstance(job.get("env"), dict) else {}
    for step in job.get("steps") or []:
        if not isinstance(step, dict) or _step_is_disabled(step):
            continue
        step_env = step.get("env") if isinstance(step.get("env"), dict) else {}
        env_has_tools = "tools" in str(step_env.get("PYTHONPATH") or job_env.get("PYTHONPATH") or "").split(":")
        run_cmd = str(step.get("run") or "")
        for raw_line in run_cmd.splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#"):
                continue
            try:
                tokens = shlex.split(line)
            except ValueError:
                continue
            has_pythonpath = env_has_tools or any(
                tok.startswith("PYTHONPATH=") and "tools" in tok.split("=", 1)[1].split(":")
                for tok in tokens
            )
            if (
                has_pythonpath
                and "identity_audio_bench" in tokens
                and "freeze" in tokens
                and "--check" in tokens
            ):
                return True
    return False


def _workflow_push_paths(workflow: dict) -> list[str]:
    triggers = workflow.get("on") if "on" in workflow else workflow.get(True)
    if not isinstance(triggers, dict):
        return []
    push = triggers.get("push")
    if not isinstance(push, dict):
        return []
    paths = push.get("paths")
    return [str(pattern) for pattern in paths] if isinstance(paths, list) else []


class CiRatchetWiringTests(unittest.TestCase):
    """Contract tests verifying CI runs all three ratchet suites on guarded paths."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow = yaml.safe_load(CI_WORKFLOW_PATH.read_text(encoding="utf-8"))
        cls.filters = _load_ci_filters(cls.workflow)
        cls.jobs = cls.workflow.get("jobs") or {}
        cls.docs_check_workflow = yaml.safe_load(DOCS_CHECK_WORKFLOW_PATH.read_text(encoding="utf-8"))
        cls.docs_check_jobs = cls.docs_check_workflow.get("jobs") or {}

    def test_ratchet_test_files_exist(self) -> None:
        for rel_path in RATCHET_MODULES:
            with self.subTest(module=rel_path):
                self.assertTrue(
                    (REPO_ROOT / rel_path).is_file(),
                    f"Missing ratchet test module: {rel_path}",
                )

    def test_docs_job_executes_all_three_ratchet_suites(self) -> None:
        docs_job = self.jobs.get("docs")
        self.assertIsInstance(docs_job, dict, "ci.yml must define a `docs` job")
        self.assertTrue(
            _job_executes_all_ratchets(docs_job, "docs"),
            "The `docs` job in .github/workflows/ci.yml must run all three ratchet "
            f"modules ({', '.join(RATCHET_MODULES)}) via `python -m unittest` when "
            "the `docs` area is active.",
        )

    def test_every_guarded_path_triggers_a_job_running_all_ratchets(self) -> None:
        for label, changed_files in GUARDED_SAMPLE_PATHS:
            with self.subTest(scenario=label, files=changed_files):
                raw_outputs = _evaluate_filters(self.filters, changed_files)
                active_areas = RESOLVE_AREAS.resolve_areas(raw_outputs)
                self.assertIn(
                    "docs",
                    active_areas,
                    f"Guarded path scenario '{label}' ({changed_files}) must activate "
                    f"the `docs` area; got {active_areas}",
                )
                ratchet_jobs = [
                    area
                    for area in active_areas
                    if isinstance(self.jobs.get(area), dict)
                    and _job_executes_all_ratchets(self.jobs[area], area)
                ]
                self.assertTrue(
                    ratchet_jobs,
                    f"Guarded path scenario '{label}' ({changed_files}) activated "
                    f"areas {active_areas}, none of which execute all three ratchet "
                    f"modules ({', '.join(RATCHET_MODULES)}).",
                )

    def test_python_job_retains_full_discovery_without_code_path_filters(self) -> None:
        python_patterns = set(self.filters.get("python") or [])
        for guarded_pattern in GUARDED_CODE_PATTERNS:
            with self.subTest(pattern=guarded_pattern):
                self.assertNotIn(
                    guarded_pattern,
                    python_patterns,
                    f"`python` path filter must not include `{guarded_pattern}` "
                    "(ratchets belong in the `docs` job, not the full bridge matrix).",
                )
        python_job = self.jobs.get("python")
        self.assertIsInstance(python_job, dict, "ci.yml must define a `python` job")
        self.assertTrue(
            _job_executes_all_ratchets(python_job, "python"),
            "The `python` job must execute all three ratchet modules.",
        )
        self.assertTrue(
            _job_runs_unfiltered_discovery(python_job, "python"),
            "The `python` job must keep unrestricted `discover -s scripts/tests` "
            "(no `-p`/`--pattern` or default `test_*.py`) so non-ratchet Python tests still run.",
        )

    def test_filtered_discovery_does_not_count_unrelated_ratchets(self) -> None:
        synthetic_job = {
            "steps": [
                {
                    "if": "needs.changed.result == 'success' && contains(fromJSON(needs.changed.outputs.areas || '[]'), 'docs')",
                    "run": "python -m unittest discover -s scripts/tests -p 'test_docs_consistency.py' -v",
                }
            ]
        }
        self.assertFalse(_job_executes_all_ratchets(synthetic_job, "docs"))
        self.assertFalse(_job_runs_unfiltered_discovery(synthetic_job, "docs"))

        ratchet_only_job = {
            "steps": [
                {
                    "if": "needs.changed.result == 'success' && contains(fromJSON(needs.changed.outputs.areas || '[]'), 'python')",
                    "run": "python -m unittest -v " + " ".join(RATCHET_MODULES),
                }
            ]
        }
        self.assertTrue(_job_executes_all_ratchets(ratchet_only_job, "python"))
        self.assertFalse(_job_runs_unfiltered_discovery(ratchet_only_job, "python"))

    def test_docs_check_workflow_executes_d06_ratchet_and_audio_freeze(self) -> None:
        docs_job = self.docs_check_jobs.get("docs")
        self.assertIsInstance(docs_job, dict, "docs-check.yml must define a `docs` job")
        self.assertTrue(
            _job_executes_unittest_module(docs_job, SILENT_WRITE_RATCHET_MODULE),
            "The `docs` job in .github/workflows/docs-check.yml must run "
            f"{SILENT_WRITE_RATCHET_MODULE} via `python -m unittest`.",
        )
        self.assertTrue(
            _job_executes_audio_freeze_check(docs_job),
            "The `docs` job in .github/workflows/docs-check.yml must run "
            "`PYTHONPATH=tools python -m identity_audio_bench freeze --check`.",
        )

    def test_docs_check_push_paths_cover_d06_and_audio_protocol_freeze(self) -> None:
        push_paths = _workflow_push_paths(self.docs_check_workflow)
        self.assertTrue(
            push_paths,
            ".github/workflows/docs-check.yml must declare `on.push.paths`.",
        )
        for rel_path in DOCS_CHECK_GUARDED_PATHS:
            with self.subTest(path=rel_path):
                self.assertTrue(
                    _matches_any(rel_path, push_paths),
                    f"docs-check.yml `on.push.paths` ({push_paths}) must match `{rel_path}`.",
                )

    def test_every_test_module_defines_at_least_one_test(self) -> None:
        """Every scripts/tests/test_*.py module must define at least one test or load_tests."""
        tests_dir = REPO_ROOT / "scripts" / "tests"
        test_files = sorted(tests_dir.glob("test_*.py"))
        self.assertTrue(test_files, f"No test_*.py modules found under {tests_dir}")
        empty_modules: list[str] = []
        for path in test_files:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            has_test = any(
                isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
                and (node.name.startswith("test_") or node.name == "load_tests")
                for node in ast.walk(tree)
            )
            if not has_test:
                empty_modules.append(str(path.relative_to(REPO_ROOT)))
        self.assertEqual(
            empty_modules,
            [],
            "Empty test modules under scripts/tests/ pass discovery with zero tests: "
            f"{empty_modules}. Add real test_* functions or remove the empty shell.",
        )


if __name__ == "__main__":
    unittest.main()
