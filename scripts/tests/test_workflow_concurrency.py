#!/usr/bin/env python3
"""Workflow contract tests for GitHub Actions concurrency isolation and serialization.

Parses every `.github/workflows/*.yml` file and enforces:
1. No workflow enables `cancel-in-progress` on `main` pushes or `schedule` runs,
   protecting `main`-only cargo/apt/pip cache saves and required release-gate checks.
2. No workflow merges `schedule` and `push` into a single concurrency group.
3. `ci.yml` and `e2e.yml` cancel superseded `pull_request` runs immediately while
   serializing `push`, `schedule`, and `workflow_dispatch` in separate groups.
4. `docs-check.yml` and `mutants.yml` set `cancel-in-progress: false`, and
   `mutants.yml` separates `schedule` from `workflow_dispatch`.
"""

from __future__ import annotations

import fnmatch
import re
import unittest
from pathlib import Path
from typing import Any

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"

_EXPR_WRAPPER_RE = re.compile(r"^\$\{\{\s*(.*?)\s*\}\}$", re.DOTALL)
_INTERPOLATION_RE = re.compile(r"\$\{\{\s*([a-zA-Z0-9_.]+)\s*\}\}")
_COMPARISON_RE = re.compile(
    r"^(github\.(?:event_name|ref|workflow))\s*(==|!=)\s*(['\"])([^'\"]*)\3$"
)


def _workflow_triggers(workflow: dict[str, Any]) -> dict[str, Any]:
    """Return normalized trigger mapping from a parsed workflow dict."""
    raw = workflow.get("on") if "on" in workflow else workflow.get(True)
    if isinstance(raw, str):
        return {raw: None}
    if isinstance(raw, list):
        return {str(item): None for item in raw}
    if isinstance(raw, dict):
        return {str(k): v for k, v in raw.items()}
    return {}


def _triggers_main_push(triggers: dict[str, Any]) -> bool:
    """Return True if the workflow can run on pushes to `main`."""
    if "push" not in triggers:
        return False
    push_cfg = triggers["push"]
    if push_cfg is None or not isinstance(push_cfg, dict):
        return True
    branches = push_cfg.get("branches")
    if isinstance(branches, list):
        return any(fnmatch.fnmatch("main", str(pattern)) for pattern in branches)
    branches_ignore = push_cfg.get("branches-ignore")
    if isinstance(branches_ignore, list):
        return not any(fnmatch.fnmatch("main", str(pattern)) for pattern in branches_ignore)
    return True


def _eval_atom(atom: str, context: dict[str, str]) -> bool:
    """Evaluate a single boolean literal or comparison atom (fail-closed)."""
    expr = atom.strip()
    while expr.startswith("(") and expr.endswith(")"):
        inner = expr[1:-1].strip()
        if not inner:
            raise ValueError(f"Empty parenthesized expression: {atom!r}")
        expr = inner
    if expr.startswith("!"):
        return not _eval_atom(expr[1:], context)
    lowered = expr.lower()
    if lowered == "true":
        return True
    if lowered == "false":
        return False
    match = _COMPARISON_RE.match(expr)
    if match is None:
        raise ValueError(f"Unrecognized concurrency expression atom: {expr!r}")
    lhs_key, op, _, rhs_val = match.groups()
    lhs_val = context[lhs_key]
    return (lhs_val == rhs_val) if op == "==" else (lhs_val != rhs_val)


def evaluate_cancel_in_progress(
    raw_value: Any,
    *,
    event_name: str,
    ref: str,
    workflow_name: str = "Workflow",
) -> bool:
    """Evaluate a workflow's `concurrency.cancel-in-progress` value for a trigger context."""
    if raw_value is None:
        return False
    if isinstance(raw_value, bool):
        return raw_value
    if not isinstance(raw_value, str):
        raise ValueError(f"Unsupported cancel-in-progress type: {type(raw_value).__name__}")

    stripped = raw_value.strip()
    wrapper = _EXPR_WRAPPER_RE.match(stripped)
    expr = wrapper.group(1) if wrapper else stripped
    context = {
        "github.event_name": event_name,
        "github.ref": ref,
        "github.workflow": workflow_name,
    }

    # Evaluate boolean OR of AND-clauses (standard precedence: && binds tighter than ||).
    or_parts = expr.split("||")
    for or_part in or_parts:
        and_parts = or_part.split("&&")
        if all(_eval_atom(part, context) for part in and_parts):
            return True
    return False


def render_concurrency_group(
    raw_group: Any,
    *,
    workflow_name: str,
    event_name: str,
    ref: str,
) -> str:
    """Render a workflow's `concurrency.group` string for a trigger context."""
    if raw_group is None:
        return ""
    text = str(raw_group)
    context = {
        "github.workflow": workflow_name,
        "github.event_name": event_name,
        "github.ref": ref,
    }

    def _replace(match: re.Match[str]) -> str:
        key = match.group(1)
        return context.get(key, match.group(0))

    return _INTERPOLATION_RE.sub(_replace, text)


def check_workflow_concurrency_contract(
    workflow_file: str,
    workflow: dict[str, Any],
) -> list[str]:
    """Return a list of contract violations for a parsed GitHub Actions workflow."""
    violations: list[str] = []
    triggers = _workflow_triggers(workflow)
    concurrency = workflow.get("concurrency")
    if not isinstance(concurrency, dict):
        return violations

    workflow_name = str(workflow.get("name") or workflow_file)
    cancel_raw = concurrency.get("cancel-in-progress")
    group_raw = concurrency.get("group")

    has_main_push = _triggers_main_push(triggers)
    has_schedule = "schedule" in triggers

    if has_main_push:
        try:
            cancels_main_push = evaluate_cancel_in_progress(
                cancel_raw,
                event_name="push",
                ref="refs/heads/main",
                workflow_name=workflow_name,
            )
        except ValueError as exc:
            violations.append(
                f"{workflow_file}: could not safely verify `concurrency.cancel-in-progress` "
                f"({cancel_raw!r}) for main push: {exc}"
            )
        else:
            if cancels_main_push:
                violations.append(
                    f"{workflow_file}: `concurrency.cancel-in-progress` ({cancel_raw!r}) "
                    "must be false for pushes to `main`."
                )

    if has_schedule:
        try:
            cancels_schedule = evaluate_cancel_in_progress(
                cancel_raw,
                event_name="schedule",
                ref="refs/heads/main",
                workflow_name=workflow_name,
            )
        except ValueError as exc:
            violations.append(
                f"{workflow_file}: could not safely verify `concurrency.cancel-in-progress` "
                f"({cancel_raw!r}) for schedule runs: {exc}"
            )
        else:
            if cancels_schedule:
                violations.append(
                    f"{workflow_file}: `concurrency.cancel-in-progress` ({cancel_raw!r}) "
                    "must be false for `schedule` runs."
                )

    if has_schedule and has_main_push:
        push_group = render_concurrency_group(
            group_raw,
            workflow_name=workflow_name,
            event_name="push",
            ref="refs/heads/main",
        )
        schedule_group = render_concurrency_group(
            group_raw,
            workflow_name=workflow_name,
            event_name="schedule",
            ref="refs/heads/main",
        )
        if push_group == schedule_group:
            violations.append(
                f"{workflow_file}: `concurrency.group` ({group_raw!r}) merges `schedule` "
                f"and `push` into the same group ({push_group!r}); include `${{{{ github.event_name }}}}`."
            )

    return violations


class WorkflowConcurrencyContractTests(unittest.TestCase):
    """Contract tests guarding workflow concurrency configuration across `.github/workflows/`."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow_paths = sorted(WORKFLOWS_DIR.glob("*.yml"))
        cls.workflows: dict[str, dict[str, Any]] = {}
        for path in cls.workflow_paths:
            parsed = yaml.safe_load(path.read_text(encoding="utf-8"))
            if isinstance(parsed, dict):
                cls.workflows[path.name] = parsed

    def test_all_workflows_satisfy_concurrency_contract(self) -> None:
        self.assertTrue(self.workflows, f"No workflow files found in {WORKFLOWS_DIR}")
        for filename, workflow in self.workflows.items():
            with self.subTest(workflow=filename):
                violations = check_workflow_concurrency_contract(filename, workflow)
                self.assertEqual(
                    violations,
                    [],
                    "\n".join(violations),
                )

    def test_ci_and_e2e_cancel_only_pull_requests_and_isolate_events(self) -> None:
        for filename in ("ci.yml", "e2e.yml"):
            with self.subTest(workflow=filename):
                workflow = self.workflows[filename]
                concurrency = workflow.get("concurrency")
                self.assertIsInstance(concurrency, dict, f"{filename} must define `concurrency`")
                workflow_name = str(workflow.get("name") or filename)
                cancel_raw = concurrency.get("cancel-in-progress")
                group_raw = concurrency.get("group")

                self.assertTrue(
                    evaluate_cancel_in_progress(
                        cancel_raw,
                        event_name="pull_request",
                        ref="refs/pull/42/merge",
                        workflow_name=workflow_name,
                    ),
                    f"{filename} must cancel superseded `pull_request` runs.",
                )
                for non_pr_event in ("push", "schedule", "workflow_dispatch"):
                    self.assertFalse(
                        evaluate_cancel_in_progress(
                            cancel_raw,
                            event_name=non_pr_event,
                            ref="refs/heads/main",
                            workflow_name=workflow_name,
                        ),
                        f"{filename} must not cancel `{non_pr_event}` runs on `main`.",
                    )

                groups = {
                    event: render_concurrency_group(
                        group_raw,
                        workflow_name=workflow_name,
                        event_name=event,
                        ref="refs/heads/main",
                    )
                    for event in ("push", "schedule", "workflow_dispatch")
                }
                self.assertEqual(
                    len(set(groups.values())),
                    3,
                    f"{filename} must isolate push, schedule, and workflow_dispatch groups; got {groups}",
                )

    def test_docs_check_and_mutants_disable_cancel_in_progress_and_isolate_schedule(self) -> None:
        for filename in ("docs-check.yml", "mutants.yml"):
            with self.subTest(workflow=filename):
                workflow = self.workflows[filename]
                concurrency = workflow.get("concurrency")
                self.assertIsInstance(concurrency, dict, f"{filename} must define `concurrency`")
                self.assertIs(
                    concurrency.get("cancel-in-progress"),
                    False,
                    f"{filename} must set `cancel-in-progress: false`.",
                )

        mutants = self.workflows["mutants.yml"]
        mutants_group = mutants["concurrency"].get("group")
        mutants_name = str(mutants.get("name") or "mutants.yml")
        schedule_group = render_concurrency_group(
            mutants_group,
            workflow_name=mutants_name,
            event_name="schedule",
            ref="refs/heads/main",
        )
        dispatch_group = render_concurrency_group(
            mutants_group,
            workflow_name=mutants_name,
            event_name="workflow_dispatch",
            ref="refs/heads/main",
        )
        self.assertNotEqual(
            schedule_group,
            dispatch_group,
            "mutants.yml must separate `schedule` and `workflow_dispatch` concurrency groups.",
        )

    def test_synthetic_regressions_are_rejected(self) -> None:
        main_push_cancel = {
            "name": "CI",
            "on": {"push": {"branches": ["main"]}, "pull_request": None},
            "concurrency": {
                "group": "${{ github.workflow }}-${{ github.ref }}",
                "cancel-in-progress": True,
            },
        }
        self.assertTrue(
            check_workflow_concurrency_contract("bad-ci.yml", main_push_cancel),
            "Must reject unconditional `cancel-in-progress: true` on main push.",
        )

        schedule_cancel = {
            "name": "Nightly",
            "on": {"schedule": [{"cron": "0 4 * * *"}]},
            "concurrency": {
                "group": "${{ github.workflow }}-${{ github.ref }}",
                "cancel-in-progress": True,
            },
        }
        self.assertTrue(
            check_workflow_concurrency_contract("bad-nightly.yml", schedule_cancel),
            "Must reject unconditional `cancel-in-progress: true` on schedule.",
        )

        merged_schedule_push = {
            "name": "E2E",
            "on": {"push": {"branches": ["main"]}, "schedule": [{"cron": "0 4 * * *"}]},
            "concurrency": {
                "group": "${{ github.workflow }}-${{ github.ref }}",
                "cancel-in-progress": "${{ github.event_name == 'pull_request' }}",
            },
        }
        self.assertTrue(
            check_workflow_concurrency_contract("bad-e2e.yml", merged_schedule_push),
            "Must reject merging `schedule` and `push` into one concurrency group.",
        )

        opaque_expr = {
            "name": "Opaque",
            "on": {"push": {"branches": ["main"]}},
            "concurrency": {
                "group": "${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}",
                "cancel-in-progress": "${{ some.unknown.expr() }}",
            },
        }
        self.assertTrue(
            check_workflow_concurrency_contract("bad-opaque.yml", opaque_expr),
            "Must fail closed on unrecognized `cancel-in-progress` expressions.",
        )


if __name__ == "__main__":
    unittest.main()
