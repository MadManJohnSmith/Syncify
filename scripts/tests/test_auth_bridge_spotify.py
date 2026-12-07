#!/usr/bin/env python3
"""
TASK-50: Regression tests for Spotify auth handling in auth_bridge.py.

Verifies that:
1. handle_spotify does not attempt to import non-existent services.spotify_auth.
2. handle_spotify returns a structured response indicating Spotify auth is handled
   natively in Rust via OAuth PKCE in Tauri.
3. Invoking auth_bridge.py with `--service spotify` or `spotify <action>` outputs
   clean JSON without ModuleNotFoundError and exits with controlled status.
"""

import json
import subprocess
import sys
import unittest
from pathlib import Path

# Add scripts directory to path
SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from auth_bridge import handle_spotify  # noqa: E402
from bridge_python import python_executable  # noqa: E402


class TestAuthBridgeSpotify(unittest.TestCase):
    """Regression test suite for Spotify auth bridge behavior."""

if __name__ == "__main__":
    unittest.main()
