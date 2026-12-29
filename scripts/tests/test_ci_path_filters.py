#!/usr/bin/env python3
"""Unit tests for shared CI/E2E path filters in .github/filters.yml.

Verifies:
- .github/filters.yml is valid YAML compatible with dorny/paths-filter@v3.
- Both .github/workflows/ci.yml and .github/workflows/e2e.yml point their
  dorny/paths-filter@v3 steps to .github/filters.yml.
- Root Cargo, Rust toolchain, nextest, Python bridge, and shared filter paths
  match the expected filter keys, while documentation-only changes match only
  `docs` and do not trigger `rust`, `frontend`, `python`, or `app`.
- End-to-end PR simulations through scripts/ci/resolve_areas.py and
  scripts/ci/e2e_scope.py emit the expected areas.
"""

from __future__ import annotations

import importlib.util
import re
import sys
import unittest
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
FILTERS_PATH = REPO_ROOT / ".github" / "filters.yml"
CI_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "ci.yml"
E2E_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "e2e.yml"

EXPECTED_FILTER_KEYS = ("rust", "frontend", "python", "docs", "app")


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load module {name} from {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


RESOLVE_AREAS = _load_module("ci_resolve_areas", REPO_ROOT / "scripts" / "ci" / "resolve_areas.py")
E2E_SCOPE = _load_module("ci_e2e_scope", REPO_ROOT / "scripts" / "ci" / "e2e_scope.py")


def _glob_to_regex(pattern: str) -> re.Pattern[str]:
    """Translate a dorny/paths-filter (picomatch) glob into a full-match regex."""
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
    """Simulate dorny/paths-filter outputs ('true'/'false') for changed_files."""
    return {
        key: "true" if any(_matches_any(path, patterns) for path in changed_files) else "false"
        for key, patterns in filters.items()
    }


def _find_paths_filter_steps(workflow: dict) -> list[dict]:
    steps: list[dict] = []
    for job in (workflow.get("jobs") or {}).values():
        for step in job.get("steps") or []:
            uses = step.get("uses", "")
            if isinstance(uses, str) and uses.startswith("dorny/paths-filter@"):
                steps.append(step)
    return steps


class SharedPathFiltersTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.filters = yaml.safe_load(FILTERS_PATH.read_text(encoding="utf-8"))
        cls.ci_workflow = yaml.safe_load(CI_WORKFLOW_PATH.read_text(encoding="utf-8"))
        cls.e2e_workflow = yaml.safe_load(E2E_WORKFLOW_PATH.read_text(encoding="utf-8"))

    def test_filters_file_schema_is_valid_dorny_yaml(self) -> None:
        self.assertIsInstance(self.filters, dict)
        self.assertEqual(set(self.filters.keys()), set(EXPECTED_FILTER_KEYS))
        for key, patterns in self.filters.items():
            with self.subTest(filter=key):
                self.assertIsInstance(patterns, list)
                self.assertTrue(patterns, f"Filter '{key}' must not be empty")
                for pattern in patterns:
                    self.assertIsInstance(pattern, str)
                    self.assertTrue(pattern.strip(), f"Empty pattern in '{key}'")

    def test_workflows_reference_shared_filters_file(self) -> None:
        for name, workflow in (("ci.yml", self.ci_workflow), ("e2e.yml", self.e2e_workflow)):
            with self.subTest(workflow=name):
                steps = _find_paths_filter_steps(workflow)
                self.assertEqual(len(steps), 1, f"Expected one paths-filter step in {name}")
                with_cfg = steps[0].get("with") or {}
                self.assertEqual(with_cfg.get("filters"), ".github/filters.yml")

    def test_root_rust_and_cargo_configs_match_rust_filter(self) -> None:
        root_rust_paths = [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            ".config/nextest.toml",
            "scripts/install_native_deps.sh",
            ".github/workflows/ci.yml",
            "src-tauri/src/main.rs",
            "crates/syncify-core/src/lib.rs",
        ]
        for path in root_rust_paths:
            with self.subTest(path=path):
                self.assertTrue(
                    _matches_any(path, self.filters["rust"]),
                    f"Expected '{path}' to match 'rust' filter",
                )

    def test_root_cargo_and_python_bridge_paths_match_app_filter(self) -> None:
        app_paths = [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "scripts/requirements.txt",
            "scripts/services/spotify_bridge.py",
            "scripts/services/nested/helper.py",
            "scripts/dependency_manager.py",
            "src-tauri/Cargo.toml",
            "crates/syncify-core/Cargo.toml",
            "ui/src/App.vue",
            "scripts/e2e/runner.py",
            "scripts/ci/_gh_helpers.py",
            "scripts/ci/e2e_scope.py",
            "tools/e2e.sh",
            "scripts/install_native_deps.sh",
            ".github/workflows/e2e.yml",
        ]
        for path in app_paths:
            with self.subTest(path=path):
                self.assertTrue(
                    _matches_any(path, self.filters["app"]),
                    f"Expected '{path}' to match 'app' filter",
                )

    def test_shared_filters_file_triggers_all_filters(self) -> None:
        for key in EXPECTED_FILTER_KEYS:
            with self.subTest(filter=key):
                self.assertTrue(
                    _matches_any(".github/filters.yml", self.filters[key]),
                    f"Expected '.github/filters.yml' to match '{key}' filter",
                )

    def test_docs_only_paths_match_only_docs_filter(self) -> None:
        docs_paths = [
            "README.md",
            "docs/guide.md",
            "docs/agents/compilacion.md",
            "AGENTS.md",
            "GLOSSARY.md",
        ]
        for path in docs_paths:
            with self.subTest(path=path):
                outputs = _evaluate_filters(self.filters, [path])
                self.assertEqual(outputs["docs"], "true")
                for non_doc in ("rust", "frontend", "python", "app"):
                    self.assertEqual(
                        outputs[non_doc],
                        "false",
                        f"Docs file '{path}' must not match '{non_doc}' filter",
                    )

    def test_simulated_pr_scenarios_resolve_expected_ci_and_e2e_areas(self) -> None:
        cases = [
            (
                "cargo_toml_and_readme",
                ["Cargo.toml", "README.md"],
                ["rust", "docs"],
                ["e2e"],
            ),
            (
                "cargo_lock_and_ui_lockfile",
                ["Cargo.lock", "ui/package.json", "ui/package-lock.json"],
                ["rust", "frontend", "docs"],
                ["e2e"],
            ),
            (
                "python_requirements",
                ["scripts/requirements.txt"],
                ["python"],
                ["e2e"],
            ),
            (
                "python_bridge_service",
                ["scripts/services/qobuz_bridge.py"],
                ["python"],
                ["e2e"],
            ),
            (
                "readme_only",
                ["README.md"],
                ["docs"],
                [],
            ),
            (
                "shared_ci_gh_helpers",
                ["scripts/ci/_gh_helpers.py"],
                ["python"],
                ["e2e"],
            ),
            (
                "shared_filters_change",
                [".github/filters.yml"],
                ["rust", "frontend", "python", "docs"],
                ["e2e"],
            ),
        ]
        for label, changed_files, expected_ci_areas, expected_e2e_areas in cases:
            with self.subTest(scenario=label):
                raw_outputs = _evaluate_filters(self.filters, changed_files)
                ci_areas = RESOLVE_AREAS.resolve_areas(raw_outputs)
                e2e_areas, notice = E2E_SCOPE.resolve_areas("pull_request", raw_outputs["app"])
                self.assertEqual(ci_areas, expected_ci_areas)
                self.assertEqual(e2e_areas, expected_e2e_areas)
                self.assertFalse(notice)


if __name__ == "__main__":
    unittest.main()
