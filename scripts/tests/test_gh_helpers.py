#!/usr/bin/env python3
"""Unit tests for shared CI GitHub helpers (`scripts/ci/_gh_helpers.py`)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[2]
HELPERS_PATH = REPO_ROOT / "scripts" / "ci" / "_gh_helpers.py"


def _load_helpers_module():
    spec = importlib.util.spec_from_file_location("ci_gh_helpers", HELPERS_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {HELPERS_PATH}")
    module = importlib.util.module_from_spec(spec)
    sys.modules["ci_gh_helpers"] = module
    spec.loader.exec_module(module)
    return module


HELPERS = _load_helpers_module()


class ParsePaginatedJsonListTests(unittest.TestCase):
    def test_single_and_multi_page_payloads(self) -> None:
        page1 = json.dumps({"items": [{"id": 1}, {"id": 2}]})
        page2 = json.dumps({"items": [{"id": 3}]})

        self.assertEqual(
            HELPERS.parse_paginated_json_list(page1, "items"),
            [{"id": 1}, {"id": 2}],
        )
        self.assertEqual(
            HELPERS.parse_paginated_json_list(f"{page1}\n{page2}\n", "items"),
            [{"id": 1}, {"id": 2}, {"id": 3}],
        )
        # `gh api --paginate` can concatenate objects with no separator.
        self.assertEqual(
            HELPERS.parse_paginated_json_list(f"{page1}{page2}", "items"),
            [{"id": 1}, {"id": 2}, {"id": 3}],
        )
        self.assertEqual(
            HELPERS.parse_paginated_json_list(json.dumps({"items": []}), "items"),
            [],
        )

    def test_invalid_or_empty_payloads_return_none(self) -> None:
        invalid_cases = [
            "",
            "   \n\t  ",
            "not json",
            json.dumps([{"id": 1}]),
            json.dumps({"other_key": []}),
            json.dumps({"items": "not-a-list"}),
            json.dumps({"items": [1, 2, 3]}),
            json.dumps({"items": [{"id": 1}]}) + "{truncated",
        ]
        for raw in invalid_cases:
            with self.subTest(raw=raw):
                self.assertIsNone(HELPERS.parse_paginated_json_list(raw, "items"))


class ParseFilterBoolTests(unittest.TestCase):
    def test_dorny_boolean_string_values(self) -> None:
        for truthy in ("true", "TRUE", "True", "  true  ", "\tTrue\n"):
            with self.subTest(raw=truthy):
                self.assertTrue(HELPERS.parse_filter_bool(truthy))

        for falsy in (None, "", "   ", "false", "FALSE", "0", "1", "yes", "maybe"):
            with self.subTest(raw=falsy):
                self.assertFalse(HELPERS.parse_filter_bool(falsy))


class EmitAndSubprocessTests(unittest.TestCase):
    def test_emit_error_formats_actions_annotation(self) -> None:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            HELPERS.emit_error("something failed")
        self.assertEqual(buf.getvalue(), "::error::something failed\n")

    def test_run_command_captures_text_stdout_and_stderr(self) -> None:
        proc = HELPERS.run_command(
            [
                sys.executable,
                "-c",
                "import sys; print('hello'); print('warn', file=sys.stderr)",
            ]
        )
        self.assertEqual(proc.returncode, 0)
        self.assertEqual(proc.stdout.strip(), "hello")
        self.assertEqual(proc.stderr.strip(), "warn")

    def test_emit_github_output_appends_utf8_and_prints_stdout(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            output_file = Path(tmpdir) / "github_output.txt"
            output_file.write_text("existing=1\n", encoding="utf-8")

            stdout_buf = io.StringIO()
            with (
                contextlib.redirect_stdout(stdout_buf),
                mock.patch.dict("os.environ", {"GITHUB_OUTPUT": str(output_file)}),
            ):
                HELPERS.emit_github_output("areas", '["rust","python"]')
                HELPERS.emit_github_output("note", "cañón")

            self.assertEqual(
                stdout_buf.getvalue(),
                'areas=["rust","python"]\nnote=cañón\n',
            )
            self.assertEqual(
                output_file.read_text(encoding="utf-8"),
                'existing=1\nareas=["rust","python"]\nnote=cañón\n',
            )

    def test_emit_github_output_without_env_only_prints_stdout(self) -> None:
        stdout_buf = io.StringIO()
        with (
            contextlib.redirect_stdout(stdout_buf),
            mock.patch.dict("os.environ", {}, clear=False) as env,
        ):
            env.pop("GITHUB_OUTPUT", None)
            HELPERS.emit_github_output("count", "0")
        self.assertEqual(stdout_buf.getvalue(), "count=0\n")


if __name__ == "__main__":
    unittest.main()
