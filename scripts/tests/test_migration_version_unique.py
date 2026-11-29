#!/usr/bin/env python3
"""Each migration version prefix appears once in `src-tauri/migrations/`.

Parallel lanes number their migrations from the same base, so two lanes can
each add the next version and only collide once both are merged (Ola 12 shipped
two `0127_*` files and the collision was caught by eye). This gate fails the
merged tree instead. It reuses the ledger script's scanner, so the rule for
reading a version stays in one place. Hermetic: no network, no writes.
"""

import sys
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts" / "maintenance"))

from verify_migration_ledger import scan_migrations_dir  # noqa: E402


class MigrationVersionUniqueTest(unittest.TestCase):
    def test_no_two_migration_files_share_a_version(self):
        files, _warnings = scan_migrations_dir(REPO_ROOT / "src-tauri" / "migrations")
        self.assertTrue(files, "no migrations found: wrong path?")
        duplicates = {
            version: sorted(Path(entry["path"]).name for entry in entries)
            for version, entries in files.items()
            if len(entries) > 1
        }
        self.assertEqual(
            duplicates,
            {},
            "renumber the newer migration to the next free version "
            "(never edit one already applied)",
        )


if __name__ == "__main__":
    unittest.main()
