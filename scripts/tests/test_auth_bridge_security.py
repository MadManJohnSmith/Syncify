#!/usr/bin/env python3
"""
TASK-149 / SEC-022: Security Test Suite for Auth Bridge.

Verifies:
1. Attempting to pass `sp_dc` as a CLI argument is strictly prohibited and rejected,
   and the cookie never shows up in stdout/stderr.
2. Passing `sp_dc` via stdin (JSON `{"sp_dc": "..."}`) is processed securely without
   leaking the cookie in stdout/stderr.
"""

import json
import os
import subprocess
import unittest
from pathlib import Path

from bridge_python import python_executable

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
SCRIPT_PATH = SCRIPTS_DIR / "auth_bridge.py"


class TestAuthBridgeSecurity(unittest.TestCase):
    def setUp(self):
        # Base environment without pre-existing sp_dc cookies
        self.clean_env = os.environ.copy()
        self.clean_env.pop("SYNCIFY_SP_DC", None)
        self.clean_env.pop("SPOTIFY_SP_DC", None)
        self.clean_env["SYNCIFY_AUTH_MOCK"] = "1"

    def test_refresh_with_cli_positional_sp_dc_prohibited(self):
        """Attempting to pass sp_dc as sys.argv[3] must be blocked and rejected."""
        leaked_secret = "AQB_SUPER_SECRET_COOKIE_LEAKED_IN_ARGV_9999"
        proc = subprocess.run(
            [python_executable(), str(SCRIPT_PATH), "spotify", "refresh", leaked_secret],
            capture_output=True,
            text=True,
            env=self.clean_env,
        )

        self.assertNotEqual(proc.returncode, 0, "CLI arguments with sp_dc must be rejected")
        self.assertNotIn("Traceback", proc.stderr)

        data = json.loads(proc.stdout.strip())
        self.assertFalse(data.get("success"))
        self.assertIn("CLI arguments is strictly prohibited", data.get("error", ""))

        # Verify sensitive cookie value is NOT leaked in stdout or stderr
        self.assertNotIn(leaked_secret, proc.stdout)
        self.assertNotIn(leaked_secret, proc.stderr)

    def test_refresh_with_stdin_json_success(self):
        """Passing {'sp_dc': '...'} through stdin securely refreshes token."""
        secret_cookie = "mock_secret_sp_dc_cookie_payload_123"
        payload = json.dumps({"sp_dc": secret_cookie})

        proc = subprocess.run(
            [python_executable(), str(SCRIPT_PATH), "spotify", "refresh"],
            input=payload,
            capture_output=True,
            text=True,
            env=self.clean_env,
        )

        self.assertEqual(proc.returncode, 0, f"Failed with stderr: {proc.stderr}")
        data = json.loads(proc.stdout.strip())
        self.assertTrue(data.get("success"))
        self.assertIn("data", data)
        self.assertIn("accessToken", data["data"])
        self.assertFalse(data["data"].get("isAnonymous", True))

        # The input cookie must never be echoed in stdout or stderr
        self.assertNotIn(secret_cookie, proc.stdout)
        self.assertNotIn(secret_cookie, proc.stderr)


if __name__ == "__main__":
    unittest.main()
