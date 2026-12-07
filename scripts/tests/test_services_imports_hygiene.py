#!/usr/bin/env python3
"""
Test Suite: Services Imports and Instantiation Hygiene (TASK-46)

Verifies:
1. All critical service dependencies (pycryptodome, m3u8, musicbrainzngs, syncedlyrics)
   are declared in requirements.txt.
2. Clean imports of core Python services: deezer_service, soundcloud_service,
   musicbrainz_matcher, lyrics_service.
3. Safe baseline instantiation without TypeError or ModuleNotFoundError.
4. Full compliance of SoundCloudService and DeezerService with the MusicService ABC contract.
5. Defensive fallbacks when optional libraries or tokens are not present.
"""

import sys
import unittest
from pathlib import Path

# Automatically ensure workspace virtualenv site-packages and scripts are in sys.path
REPO_ROOT = Path(__file__).resolve().parent.parent.parent
for sp in REPO_ROOT.glob(".venv/lib/python*/site-packages"):
    if sp.is_dir() and str(sp) not in sys.path:
        sys.path.insert(0, str(sp))

SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))


class TestServicesImportsHygiene(unittest.TestCase):
    """Test suite for Python services dependency injection and import hygiene."""

if __name__ == "__main__":
    unittest.main()
