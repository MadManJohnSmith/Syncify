#!/usr/bin/env python3
"""Unit tests for scripts/ci/run_doctests_if_present.py."""

from __future__ import annotations

import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "scripts" / "ci"))

import run_doctests_if_present as doctest_runner  # noqa: E402


def _make_workspace(tmp: Path, crate_files: dict[str, dict[str, str]]) -> Path:
    """Create a minimal Cargo workspace with the given member src/ files."""
    members = ", ".join(f'"{name}"' for name in crate_files)
    (tmp / "Cargo.toml").write_text(
        f"[workspace]\nmembers = [{members}]\nresolver = \"2\"\n",
        encoding="utf-8",
    )
    for crate_name, files in crate_files.items():
        for rel_path, content in files.items():
            target = tmp / crate_name / "src" / rel_path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
    return tmp


class RunDoctestsIfPresentTests(unittest.TestCase):
    """Verify static doctest detection and conditional Cargo invocation."""

    def test_fence_classification(self):
        executable = [
            "",
            "rust",
            "rust,should_panic",
            "no_run",
            "compile_fail",
            "edition2021",
            "rust, edition2024, no_run",
            "standalone_crate",
            # rustdoc runs all of these; unknown tags must not skip Cargo.
            "rust,foo",
            "text,rust",
            "compile_fail,E0277",
            "ignore-windows",
            "rust,ignore-linux",
            "unknown_tag",
        ]
        for info in executable:
            with self.subTest(executable=info):
                self.assertTrue(doctest_runner.is_executable_rustdoc_fence(info))

        non_executable = [
            "text",
            "ignore",
            "rust,ignore",
            "bash",
            "sh",
            "sql",
            "json",
            "yaml",
            "toml",
            "plain",
        ]
        for info in non_executable:
            with self.subTest(non_executable=info):
                self.assertFalse(doctest_runner.is_executable_rustdoc_fence(info))

    def test_skips_cargo_on_text_ignore_and_non_rust_blocks(self):
        source = (
            "//! Module overview.\n"
            "//! ```text\n"
            "//! let not_executed = 1;\n"
            "//! ```\n"
            "/// ```ignore\n"
            "/// let ignored = 2;\n"
            "/// ```\n"
            "/// ```rust,ignore\n"
            "/// let also_ignored = 3;\n"
            "/// ```\n"
            "/// ```sql\n"
            "/// SELECT 1;\n"
            "/// ```\n"
            "//// ```rust\n"
            "//// let not_a_doc_comment = 4;\n"
            "//// ```\n"
            "pub fn f() {}\n"
        )
        invoked: list[tuple[tuple[str, ...], Path]] = []

        def fake_runner(cmd, cwd):
            invoked.append((tuple(cmd), cwd))
            return 0

        with tempfile.TemporaryDirectory() as tmp:
            ws = _make_workspace(Path(tmp), {"crates/demo": {"lib.rs": source}})
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = doctest_runner.run_doctests_if_present(repo_root=ws, runner=fake_runner)

        self.assertEqual(rc, 0)
        self.assertEqual(invoked, [])
        self.assertIn("0 executable doctests across 1 workspace crates", buf.getvalue())

    def test_triggers_cargo_on_fenced_rust_doctest(self):
        cases = [
            ("bare fence", "/// ```\n/// assert_eq!(1 + 1, 2);\n/// ```\npub fn f() {}\n"),
            ("rust fence", "/// ```rust\n/// assert_eq!(1 + 1, 2);\n/// ```\npub fn f() {}\n"),
            ("no_run fence", "//! ```no_run\n//! fn main() {}\n//! ```\n"),
            ("tilde fence", "/// ~~~rust\n/// let x = 1;\n/// ~~~\npub fn f() {}\n"),
            (
                "block doc comment",
                "/**\n * ```rust\n * assert!(true);\n * ```\n */\npub fn f() {}\n",
            ),
            (
                "fence in a list item",
                "/// 1. Step\n///     ```\n///     assert!(true);\n///     ```\npub fn f() {}\n",
            ),
            ("quoted fence", "/// > ```\n/// > assert!(true);\n/// > ```\npub fn f() {}\n"),
            ("doc attribute", '#![doc = include_str!("../README.md")]\npub fn f() {}\n'),
        ]
        for label, source in cases:
            with self.subTest(case=label):
                invoked: list[tuple[tuple[str, ...], Path]] = []

                def fake_runner(cmd, cwd):
                    invoked.append((tuple(cmd), cwd))
                    return 0

                with tempfile.TemporaryDirectory() as tmp:
                    ws = _make_workspace(Path(tmp), {"crates/demo": {"lib.rs": source}})
                    buf = io.StringIO()
                    with redirect_stdout(buf):
                        rc = doctest_runner.run_doctests_if_present(
                            repo_root=ws, runner=fake_runner
                        )

                self.assertEqual(rc, 0)
                self.assertEqual(len(invoked), 1)
                self.assertEqual(invoked[0][0], doctest_runner.CARGO_DOCTEST_CMD)
                self.assertEqual(invoked[0][1], ws)
                self.assertIn("found 1 executable doctest(s)", buf.getvalue())

    def test_triggers_cargo_on_indented_rustdoc_code_block(self):
        source = (
            "/// Example:\n"
            "///\n"
            "///     let x = 2 + 2;\n"
            "///     assert_eq!(x, 4);\n"
            "pub fn add() {}\n"
        )
        invoked: list[tuple[tuple[str, ...], Path]] = []

        def fake_runner(cmd, cwd):
            invoked.append((tuple(cmd), cwd))
            return 0

        with tempfile.TemporaryDirectory() as tmp:
            ws = _make_workspace(Path(tmp), {"crates/demo": {"lib.rs": source}})
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = doctest_runner.run_doctests_if_present(repo_root=ws, runner=fake_runner)

        self.assertEqual(rc, 0)
        self.assertEqual(len(invoked), 1)
        self.assertEqual(invoked[0][0], doctest_runner.CARGO_DOCTEST_CMD)
        self.assertIn("(indented)", buf.getvalue())

    def test_propagates_cargo_exit_code(self):
        source = "/// ```rust\n/// panic!();\n/// ```\npub fn boom() {}\n"
        with tempfile.TemporaryDirectory() as tmp:
            ws = _make_workspace(Path(tmp), {"crates/demo": {"lib.rs": source}})
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = doctest_runner.run_doctests_if_present(
                    repo_root=ws, runner=lambda _cmd, _cwd: 101
                )
        self.assertEqual(rc, 101)

    def test_current_repository_reports_zero_executable_doctests(self):
        invoked: list[tuple[tuple[str, ...], Path]] = []
        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = doctest_runner.run_doctests_if_present(
                repo_root=REPO_ROOT,
                runner=lambda cmd, cwd: invoked.append((tuple(cmd), cwd)) or 0,
            )
        self.assertEqual(rc, 0)
        self.assertEqual(invoked, [])
        self.assertIn("0 executable doctests across 9 workspace crates", buf.getvalue())


if __name__ == "__main__":
    unittest.main()
