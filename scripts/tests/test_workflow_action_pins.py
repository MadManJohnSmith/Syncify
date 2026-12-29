#!/usr/bin/env python3
"""Static lint gate enforcing full Node.js 24 commit SHA pins in GitHub workflows.

Parses every YAML workflow under `.github/workflows/` offline and rejects any
external `uses:` step that:
- omits a full 40-character hexadecimal commit SHA (mutable tags, branches, or
  short SHAs),
- matches a denylist of deprecated Node.js 20 action SHAs, or
- carries a legacy major-version inline comment for those upgraded actions.
"""

from __future__ import annotations

import re
import unittest
from dataclasses import dataclass
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"

_FULL_SHA_RE = re.compile(r"^[0-9a-f]{40}$")

# Deprecated Node.js 20 action SHAs that emit forced-runtime warnings on GitHub runners.
DEPRECATED_NODE20_SHAS: dict[str, str] = {
    "a26af69be951a213d495a4c3e4e4022e16d87065": (
        "actions/setup-python v5 (Node.js 20); use "
        "6d4fd22b20465ccc0f7354476588e8df7c9ca0e0 (v7.1.0, Node.js 24)"
    ),
    "0057852bfaa89a56745cba8c7296529d2fc39830": (
        "actions/cache v4 (Node.js 20); use "
        "55cc8345863c7cc4c66a329aec7e433d2d1c52a9 (v6.1.0, Node.js 24)"
    ),
}

# Inline version comments that indicate a stale Node.js 20 major version on
# actions upgraded to Node.js 24.
LEGACY_MAJOR_COMMENT_PATTERNS: dict[str, tuple[re.Pattern[str], str]] = {
    "actions/setup-python": (
        re.compile(r"\bv[1-5](?:\.\d+)*\b", re.IGNORECASE),
        "legacy actions/setup-python comment (expected v7.1.0+ for Node.js 24)",
    ),
    "actions/cache": (
        re.compile(r"\bv[1-4](?:\.\d+)*\b", re.IGNORECASE),
        "legacy actions/cache comment (expected v6.1.0+ for Node.js 24)",
    ),
    "actions/cache/restore": (
        re.compile(r"\bv[1-4](?:\.\d+)*\b", re.IGNORECASE),
        "legacy actions/cache/restore comment (expected v6.1.0+ for Node.js 24)",
    ),
    "actions/cache/save": (
        re.compile(r"\bv[1-4](?:\.\d+)*\b", re.IGNORECASE),
        "legacy actions/cache/save comment (expected v6.1.0+ for Node.js 24)",
    ),
}

EXPECTED_NODE24_SHAS: dict[str, str] = {
    "actions/setup-python": "6d4fd22b20465ccc0f7354476588e8df7c9ca0e0",
    "actions/cache": "55cc8345863c7cc4c66a329aec7e433d2d1c52a9",
    "actions/cache/restore": "55cc8345863c7cc4c66a329aec7e433d2d1c52a9",
    "actions/cache/save": "55cc8345863c7cc4c66a329aec7e433d2d1c52a9",
}


@dataclass(frozen=True)
class ActionUse:
    job_id: str
    step_name: str
    uses: str
    line: int
    comment: str


def _mapping_get(node: yaml.Node, key: str) -> yaml.Node | None:
    if not isinstance(node, yaml.MappingNode):
        return None
    for k_node, v_node in node.value:
        if isinstance(k_node, yaml.ScalarNode) and k_node.value == key:
            return v_node
    return None


def _extract_inline_comment(raw_line: str) -> str:
    """Return the inline `# ...` comment from a YAML `uses:` line, if present."""
    # `uses:` values are action identifiers (`owner/repo@ref`), so any `#` after
    # whitespace starts an inline YAML comment.
    match = re.search(r"\s+#(.*)$", raw_line)
    return match.group(1).strip() if match else ""


def iter_workflow_uses(workflow_text: str) -> list[ActionUse]:
    """Extract all `uses:` references with 1-based line numbers and inline comments."""
    root = yaml.compose(workflow_text, Loader=yaml.SafeLoader)
    if not isinstance(root, yaml.MappingNode):
        return []
    jobs_node = _mapping_get(root, "jobs")
    if not isinstance(jobs_node, yaml.MappingNode):
        return []

    lines = workflow_text.splitlines()
    results: list[ActionUse] = []

    for job_key_node, job_node in jobs_node.value:
        if not isinstance(job_key_node, yaml.ScalarNode) or not isinstance(
            job_node, yaml.MappingNode
        ):
            continue
        job_id = job_key_node.value

        job_uses = _mapping_get(job_node, "uses")
        if isinstance(job_uses, yaml.ScalarNode) and job_uses.value.strip():
            line_no = job_uses.start_mark.line + 1
            raw_line = lines[line_no - 1] if 0 < line_no <= len(lines) else ""
            results.append(
                ActionUse(
                    job_id=job_id,
                    step_name="<reusable-workflow>",
                    uses=job_uses.value.strip(),
                    line=line_no,
                    comment=_extract_inline_comment(raw_line),
                )
            )

        steps_node = _mapping_get(job_node, "steps")
        if not isinstance(steps_node, yaml.SequenceNode):
            continue
        for idx, step_node in enumerate(steps_node.value):
            if not isinstance(step_node, yaml.MappingNode):
                continue
            uses_node = _mapping_get(step_node, "uses")
            if not isinstance(uses_node, yaml.ScalarNode):
                continue
            uses_value = uses_node.value.strip()
            if not uses_value:
                continue
            name_node = _mapping_get(step_node, "name")
            step_name = (
                name_node.value.strip()
                if isinstance(name_node, yaml.ScalarNode) and name_node.value.strip()
                else f"step[{idx}]"
            )
            line_no = uses_node.start_mark.line + 1
            raw_line = lines[line_no - 1] if 0 < line_no <= len(lines) else ""
            results.append(
                ActionUse(
                    job_id=job_id,
                    step_name=step_name,
                    uses=uses_value,
                    line=line_no,
                    comment=_extract_inline_comment(raw_line),
                )
            )

    return results


def find_action_pin_violations(workflow_text: str, filename: str = "<workflow>") -> list[str]:
    """Return human-readable violation strings for any unpinned or deprecated `uses:`."""
    violations: list[str] = []
    for entry in iter_workflow_uses(workflow_text):
        if entry.uses.startswith("./"):
            continue

        loc = f"{filename}:L{entry.line} [{entry.job_id} / {entry.step_name}]"
        if "@" not in entry.uses:
            violations.append(
                f"{loc}: `{entry.uses}` is missing a pinned 40-character commit SHA"
            )
            continue

        action_name, ref = entry.uses.rsplit("@", 1)
        if not _FULL_SHA_RE.match(ref):
            violations.append(
                f"{loc}: `{entry.uses}` must pin a full 40-character lowercase hex SHA (got `{ref}`)"
            )
            continue

        deprecated_reason = DEPRECATED_NODE20_SHAS.get(ref)
        if deprecated_reason is not None:
            violations.append(
                f"{loc}: `{entry.uses}` uses deprecated Node.js 20 SHA ({deprecated_reason})"
            )
            continue

        legacy_comment_rule = LEGACY_MAJOR_COMMENT_PATTERNS.get(action_name)
        if legacy_comment_rule is not None and entry.comment:
            pattern, reason = legacy_comment_rule
            if pattern.search(entry.comment):
                violations.append(
                    f"{loc}: `{entry.uses} # {entry.comment}` has {reason}"
                )

    return violations


class WorkflowActionPinsTests(unittest.TestCase):
    def test_allows_local_actions_and_full_node24_sha_pins(self) -> None:
        sample = """
name: Valid
on: [push]
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - name: Local action
        uses: ./.github/actions/bootstrap
      - name: Setup Python
        uses: actions/setup-python@6d4fd22b20465ccc0f7354476588e8df7c9ca0e0 # v7.1.0
      - name: Restore cache
        uses: actions/cache/restore@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0
      - name: Save cache
        uses: actions/cache/save@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0
      - name: Commented out legacy pin in run script is ignored
        run: |
          # uses: actions/setup-python@v5
          echo "ok"
"""
        self.assertEqual(find_action_pin_violations(sample, "valid.yml"), [])

    def test_rejects_mutable_tags_short_shas_and_missing_refs(self) -> None:
        sample = """
name: Unpinned
on: [push]
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - name: Mutable tag
        uses: actions/setup-python@v7
      - name: Mutable branch
        uses: actions/checkout@main
      - name: Short SHA
        uses: actions/cache/restore@55cc8345863c
      - name: Missing ref
        uses: actions/cache/save
"""
        violations = find_action_pin_violations(sample, "unpinned.yml")
        self.assertEqual(len(violations), 4)
        self.assertIn("unpinned.yml:L9", violations[0])
        self.assertIn("actions/setup-python@v7", violations[0])
        self.assertIn("unpinned.yml:L11", violations[1])
        self.assertIn("actions/checkout@main", violations[1])
        self.assertIn("unpinned.yml:L13", violations[2])
        self.assertIn("55cc8345863c", violations[2])
        self.assertIn("unpinned.yml:L15", violations[3])
        self.assertIn("missing a pinned 40-character commit SHA", violations[3])

    def test_rejects_deprecated_node20_shas(self) -> None:
        sample = """
name: Deprecated
on: [push]
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - name: Deprecated setup-python
        uses: actions/setup-python@a26af69be951a213d495a4c3e4e4022e16d87065 # v5
      - name: Deprecated cache restore
        uses: actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830 # v4
      - name: Deprecated cache save
        uses: actions/cache/save@0057852bfaa89a56745cba8c7296529d2fc39830 # v4
"""
        violations = find_action_pin_violations(sample, "deprecated.yml")
        self.assertEqual(len(violations), 3)
        for violation in violations:
            self.assertIn("deprecated Node.js 20 SHA", violation)
        self.assertIn("deprecated.yml:L9", violations[0])
        self.assertIn("deprecated.yml:L11", violations[1])
        self.assertIn("deprecated.yml:L13", violations[2])

    def test_rejects_legacy_major_version_comments(self) -> None:
        sample = """
name: StaleComments
on: [push]
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - name: Stale setup-python comment
        uses: actions/setup-python@6d4fd22b20465ccc0f7354476588e8df7c9ca0e0 # v5
      - name: Stale cache restore comment
        uses: actions/cache/restore@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v4
      - name: Stale cache save comment
        uses: actions/cache/save@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v4.2.0
"""
        violations = find_action_pin_violations(sample, "stale.yml")
        self.assertEqual(len(violations), 3)
        self.assertIn("legacy actions/setup-python comment", violations[0])
        self.assertIn("legacy actions/cache/restore comment", violations[1])
        self.assertIn("legacy actions/cache/save comment", violations[2])

    def test_all_workflows_have_valid_node24_action_pins(self) -> None:
        workflow_files = sorted(
            list(WORKFLOWS_DIR.glob("*.yml")) + list(WORKFLOWS_DIR.glob("*.yaml"))
        )
        self.assertTrue(workflow_files, "expected workflow files under .github/workflows/")
        findings: list[str] = []
        for wf_path in workflow_files:
            text = wf_path.read_text(encoding="utf-8")
            findings.extend(
                find_action_pin_violations(text, f".github/workflows/{wf_path.name}")
            )
        self.assertEqual(
            findings,
            [],
            "Invalid or deprecated GitHub Action pins found in .github/workflows/:\n"
            + "\n".join(findings),
        )

    def test_setup_python_and_cache_actions_use_expected_node24_shas(self) -> None:
        workflow_files = sorted(
            list(WORKFLOWS_DIR.glob("*.yml")) + list(WORKFLOWS_DIR.glob("*.yaml"))
        )
        mismatches: list[str] = []
        counts: dict[str, int] = {action: 0 for action in EXPECTED_NODE24_SHAS}
        for wf_path in workflow_files:
            text = wf_path.read_text(encoding="utf-8")
            for entry in iter_workflow_uses(text):
                if "@" not in entry.uses:
                    continue
                action_name, ref = entry.uses.rsplit("@", 1)
                expected_sha = EXPECTED_NODE24_SHAS.get(action_name)
                if expected_sha is None:
                    continue
                counts[action_name] += 1
                if ref != expected_sha:
                    mismatches.append(
                        f".github/workflows/{wf_path.name}:L{entry.line}: "
                        f"`{entry.uses}` expected `{expected_sha}`"
                    )
        self.assertEqual(mismatches, [], "\n".join(mismatches))
        self.assertGreaterEqual(counts["actions/setup-python"], 10)
        self.assertGreaterEqual(
            counts["actions/cache/restore"] + counts["actions/cache/save"], 8
        )


if __name__ == "__main__":
    unittest.main()
