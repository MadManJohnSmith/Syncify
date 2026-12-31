#!/usr/bin/env python3
"""Hygiene guardrail for Python CLI bridge subcommands.

Matches the dead-command hygiene pattern in `src-tauri/tests/dead_commands_hygiene_test.rs`:
freezes the exact set of exposed CLI subcommands in `conversion_bridge.py` and
`metadata_bridge.py` so uncalled subcommands cannot accumulate in packaged scripts.
"""

from __future__ import annotations

import argparse
import io
import sys
import unittest
from contextlib import redirect_stderr
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import conversion_bridge  # noqa: E402
import metadata_bridge  # noqa: E402

EXPECTED_CONVERSION_SUBCOMMANDS = frozenset({"check"})
EXPECTED_METADATA_SUBCOMMANDS = frozenset({"enrich", "enrich-batch"})


def _extract_subcommands(parser: argparse.ArgumentParser) -> set[str]:
    """Return every subcommand name registered on an argparse parser."""
    subcommands: set[str] = set()
    for action in parser._actions:
        if isinstance(action, argparse._SubParsersAction):
            subcommands.update(action.choices.keys())
    return subcommands


class BridgeSubcommandsHygieneTests(unittest.TestCase):
    """Guardrail ensuring conversion_bridge and metadata_bridge expose only live subcommands."""

    def test_conversion_bridge_exposes_only_check(self):
        actual = _extract_subcommands(conversion_bridge._build_parser())
        self.assertEqual(
            actual,
            set(EXPECTED_CONVERSION_SUBCOMMANDS),
            "conversion_bridge.py must expose only the active 'check' subcommand; "
            f"found {sorted(actual)}",
        )

    def test_metadata_bridge_exposes_only_enrich_and_enrich_batch(self):
        actual = _extract_subcommands(metadata_bridge._build_parser())
        self.assertEqual(
            actual,
            set(EXPECTED_METADATA_SUBCOMMANDS),
            "metadata_bridge.py must expose only 'enrich' and 'enrich-batch'; "
            f"found {sorted(actual)}",
        )

    def test_conversion_bridge_rejects_unregistered_subcommands(self):
        parser = conversion_bridge._build_parser()
        for invalid in ("info", "convert", "unregistered"):
            with self.subTest(subcommand=invalid):
                with redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit) as ctx:
                        parser.parse_args([invalid])
                self.assertNotEqual(ctx.exception.code, 0)

    def test_metadata_bridge_rejects_unregistered_subcommands(self):
        parser = metadata_bridge._build_parser()
        for invalid in ("match", "features", "unregistered"):
            with self.subTest(subcommand=invalid):
                with redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit) as ctx:
                        parser.parse_args([invalid])
                self.assertNotEqual(ctx.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
