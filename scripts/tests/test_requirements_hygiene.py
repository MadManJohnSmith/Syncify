#!/usr/bin/env python3
"""Hygiene guardrail for Python requirements manifests.

Enforces two invariants without network access or third-party dependencies:
1. `requirements.txt` and `scripts/requirements.txt` stay byte-identical.
2. Every package declared in `scripts/requirements.txt` has at least one static
   import (`import ...` or `from ... import ...`) in `scripts/` or `tools/`.
"""

from __future__ import annotations

import ast
import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
ROOT_REQUIREMENTS = REPO_ROOT / "requirements.txt"
SCRIPTS_REQUIREMENTS = REPO_ROOT / "scripts" / "requirements.txt"
SOURCE_DIRS = ("scripts", "tools")
IGNORED_DIRS = frozenset({"__pycache__", ".venv", "node_modules", "target"})

# Explicit distribution-name -> top-level import-name mapping for packages
# whose PyPI distribution name differs from their importable module name.
DISTRIBUTION_TO_IMPORT: dict[str, str] = {
    "python-dotenv": "dotenv",
    "pyyaml": "yaml",
    "pyacoustid": "acoustid",
}

REQUIREMENT_NAME_RE = re.compile(r"^([A-Za-z0-9][A-Za-z0-9._-]*)")


def parse_declared_packages(requirements_path: Path) -> list[str]:
    """Return declared distribution names from a requirements.txt file."""
    packages: list[str] = []
    for raw_line in requirements_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line or line.startswith("-"):
            continue
        match = REQUIREMENT_NAME_RE.match(line)
        if match:
            packages.append(match.group(1))
    return packages


def distribution_to_import_name(distribution: str) -> str:
    """Resolve a PyPI distribution name to its top-level Python import name."""
    normalized = re.sub(r"[-_.]+", "-", distribution).lower()
    if normalized in DISTRIBUTION_TO_IMPORT:
        return DISTRIBUTION_TO_IMPORT[normalized]
    return distribution.lower().replace("-", "_")


def collect_static_imports(repo_root: Path) -> set[str]:
    """Collect all top-level static import names across `scripts/` and `tools/`."""
    imports: set[str] = set()
    for rel_dir in SOURCE_DIRS:
        base_dir = repo_root / rel_dir
        if not base_dir.is_dir():
            continue
        for py_file in base_dir.rglob("*.py"):
            if any(part in IGNORED_DIRS for part in py_file.parts):
                continue
            tree = ast.parse(py_file.read_text(encoding="utf-8"), filename=str(py_file))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        imports.add(alias.name.split(".", 1)[0])
                elif isinstance(node, ast.ImportFrom):
                    if node.level == 0 and node.module:
                        imports.add(node.module.split(".", 1)[0])
    return imports


class RequirementsHygieneTests(unittest.TestCase):
    """Guardrail preventing manifest drift and dead Python dependencies."""

    def test_requirements_files_are_byte_identical(self):
        self.assertEqual(
            ROOT_REQUIREMENTS.read_bytes(),
            SCRIPTS_REQUIREMENTS.read_bytes(),
            "requirements.txt and scripts/requirements.txt have diverged; keep them byte-identical",
        )

    def test_all_declared_requirements_are_imported(self):
        declared = parse_declared_packages(SCRIPTS_REQUIREMENTS)
        self.assertTrue(declared, "scripts/requirements.txt declared no packages")

        imported_modules = collect_static_imports(REPO_ROOT)
        unused: list[str] = []
        for package in declared:
            import_name = distribution_to_import_name(package)
            if import_name not in imported_modules:
                unused.append(f"{package} (expected import '{import_name}')")

        self.assertEqual(
            unused,
            [],
            "Unused packages declared in scripts/requirements.txt with zero static imports "
            f"in scripts/ or tools/: {', '.join(unused)}",
        )


if __name__ == "__main__":
    unittest.main()
