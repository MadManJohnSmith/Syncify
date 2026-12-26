"""Tests de scripts/export_decisions.py sobre BD desechables con el esquema real."""

import contextlib
import hashlib
import importlib.util
import io
import json
import os
import sqlite3
import stat
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
MIGRATIONS = REPO_ROOT / "src-tauri" / "migrations"


def _load():
    spec = importlib.util.spec_from_file_location("export_decisions", REPO_ROOT / "scripts" / "export_decisions.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


EXPORT = _load()


def build_db(path: Path, through: int = 10_000) -> None:
    """Aplica las migraciones reales hasta `through` y siembra decisiones."""
    conn = sqlite3.connect(path, isolation_level=None)
    for migration in sorted(MIGRATIONS.glob("*.sql")):
        if int(migration.name.split("_", 1)[0]) <= through:
            conn.executescript(migration.read_text(encoding="utf-8"))
    conn.execute("PRAGMA foreign_keys = OFF")
    conn.execute("INSERT INTO tracks (id, title) VALUES (1, 'One'), (2, 'Two')")
    conn.executemany(
        "INSERT INTO metadata_reviews (track_id, field, service_id, service_track_id, local_value,"
        " provider_value) VALUES (1, ?, 1, 'x', 'a', 'b')",
        [("year",), ("album",), ("artist",)],
    )
    conn.execute(
        "UPDATE metadata_reviews SET status = 'resolved_provider', resolved_value = provider_value,"
        " resolved_at = CURRENT_TIMESTAMP WHERE field = 'year'"
    )
    conn.execute(
        "UPDATE metadata_reviews SET status = 'resolved_local', resolved_value = local_value,"
        " resolved_at = CURRENT_TIMESTAMP WHERE field = 'album'"
    )
    conn.execute(
        "INSERT INTO library_signal_decisions (track_id, code, evidence, decision)"
        " VALUES (1, 'filler', 'e', 'dismissed')"
    )
    if through >= 165:
        conn.execute(
            "INSERT INTO track_duplicate_dismissals (track_id, linked_track_id, reason, key_value)"
            " VALUES (1, 2, 'isrc', 'K')"
        )
    conn.close()


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class ExportDecisionsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.db = self.root / "fixture.db"
        self.out = self.root / "state" / "decisions.jsonl"

    def export(self) -> tuple[list[dict], dict]:
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(EXPORT.main(["--db", str(self.db), "--out", str(self.out)]), 0)
        lines = self.out.read_text(encoding="utf-8").splitlines()
        return [json.loads(line) for line in lines], json.loads(err.getvalue())

    def test_only_resolved_decisions_are_exported_with_their_polarity(self):
        build_db(self.db)
        records, summary = self.export()
        for item in records:
            self.assertEqual(
                set(item),
                {"store", "family", "subject_id", "decision", "polarity", "recorded_at", "payload"},
            )
        got = {(r["store"], r["family"], r["decision"], r["polarity"]) for r in records}
        self.assertEqual(
            got,
            {
                ("metadata_reviews", "metadata", "resolved_provider", "positive"),
                ("metadata_reviews", "metadata", "resolved_local", "negative"),
                ("library_signal_decisions", "signal:filler", "dismissed", "negative"),
                ("track_duplicate_dismissals", "track_duplicate", "dismissed", "negative"),
                ("decision_log", "metadata", "resolved_provider", "positive"),
                ("decision_log", "metadata", "resolved_local", "negative"),
                ("decision_log", "track_duplicate", "dismissed", "negative"),
            },
        )
        self.assertEqual(summary["stores"]["metadata_reviews"], 2)
        self.assertEqual(summary["total"], len(records))

    def test_read_only_database_is_not_touched_and_output_is_private(self):
        build_db(self.db)
        self.db.chmod(0o444)
        before = (digest(self.db), self.db.stat().st_mtime_ns, sorted(os.listdir(self.root)))
        self.export()
        after_listing = sorted(name for name in os.listdir(self.root) if name != "state")
        self.assertEqual((digest(self.db), self.db.stat().st_mtime_ns, after_listing), before)
        self.assertEqual(stat.S_IMODE(self.out.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(self.out.parent.stat().st_mode), 0o700)

    def test_wal_database_leaves_no_sidecars_and_reads_uncheckpointed_rows(self):
        build_db(self.db)
        writer = sqlite3.connect(self.db, isolation_level=None)
        writer.execute("PRAGMA journal_mode = WAL")
        writer.close()
        self.export()
        self.assertFalse(Path(f"{self.db}-wal").exists())
        self.assertFalse(Path(f"{self.db}-shm").exists())

        writer = sqlite3.connect(self.db, isolation_level=None)
        self.addCleanup(writer.close)
        writer.execute("PRAGMA wal_autocheckpoint = 0")
        writer.execute(
            "INSERT INTO library_signal_decisions (track_id, code, evidence, decision)"
            " VALUES (2, 'filler', 'live', 'accepted')"
        )
        records, _ = self.export()
        self.assertIn("live", [r["payload"].get("evidence") for r in records])

    def test_older_schema_reports_missing_tables(self):
        build_db(self.db, through=158)
        records, summary = self.export()
        self.assertIn("decision_log", summary["missing_tables"])
        self.assertIn("track_duplicate_dismissals", summary["missing_tables"])
        self.assertEqual(summary["stores"]["metadata_reviews"], 2)
        self.assertEqual(len(records), 3)

    def test_output_over_the_database_is_refused(self):
        build_db(self.db)
        before = digest(self.db)
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(EXPORT.main(["--db", str(self.db), "--out", str(self.db)]), 1)
        self.assertEqual(digest(self.db), before)


if __name__ == "__main__":
    unittest.main()
