#!/usr/bin/env python3
"""
Contract tests for `auth_bridge.py` actions (PY-9).

A handler that returned None made `main()` print nothing while exiting 0 —
indistinguishable from success for every caller of the bridge. This suite
pins that a handler that produces no payload always fails loudly.
"""

import io
import json
import sys
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import auth_bridge


class AuthActionContractTests(unittest.TestCase):
    """No action may answer with silence and exit code 0."""

    def test_main_reports_handlers_that_return_nothing(self):
        buffer = io.StringIO()
        argv = ["auth_bridge.py", "qobuz", "status"]
        with patch.object(sys, "argv", argv), \
             patch.dict(auth_bridge.HANDLERS, {"qobuz": lambda action: None}), \
             redirect_stdout(buffer):
            code = auth_bridge.main()

        self.assertEqual(code, 1)
        payload = json.loads(buffer.getvalue())
        self.assertFalse(payload["success"])
        self.assertIn("No result produced", payload["error"])


if __name__ == "__main__":
    unittest.main()
