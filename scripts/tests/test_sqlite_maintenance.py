"""Unit tests for scripts/services/sqlite_maintenance.py."""

from __future__ import annotations

import argparse
import contextlib
import io
import os
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.bridge_protocol import BridgeFailure  # noqa: E402
from services.sqlite_maintenance import (  # noqa: E402
    DEFAULT_DB_CANDIDATES,
    add_common_maintenance_args,
    column_exists,
    create_safety_backup,
    find_default_db,
    open_maintenance_connection,
    table_exists,
    verify_backup,
    verify_integrity,
)


def _create_sample_db(path: Path) -> None:
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        PRAGMA foreign_keys = ON;
        CREATE TABLE albums (id INTEGER PRIMARY KEY, title TEXT NOT NULL);
        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY,
            album_id INTEGER REFERENCES albums(id),
            title TEXT NOT NULL
        );
        INSERT INTO albums (id, title) VALUES (1, 'Alpha'), (2, 'Beta');
        INSERT INTO tracks (id, album_id, title) VALUES (10, 1, 'Song 1');
        """
    )
    conn.commit()
    conn.close()


class CandidateResolutionTests(unittest.TestCase):
    def test_canonical_candidate_order(self):
        self.assertEqual(
            DEFAULT_DB_CANDIDATES,
            [
                "~/.local/share/com.syncify.app/syncify.db",
                "src-tauri/syncify.db",
                "syncify.db",
                "workspace/audit_archive/data/syncify.db",
            ],
        )

    def test_find_default_db_respects_order_and_skips_directories(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # First candidate is a directory, not a file -> must be skipped.
            dir_candidate = root / "home_dir_placeholder"
            dir_candidate.mkdir()
            second = root / "src-tauri" / "syncify.db"
            third = root / "syncify.db"
            fourth = root / "workspace" / "audit_archive" / "data" / "syncify.db"

            third.write_bytes(b"third")
            fourth.parent.mkdir(parents=True)
            fourth.write_bytes(b"fourth")

            candidates = [str(dir_candidate), str(second), str(third), str(fourth)]
            self.assertEqual(find_default_db(candidates), os.path.abspath(str(third)))

            second.parent.mkdir(parents=True)
            second.write_bytes(b"second")
            self.assertEqual(find_default_db(candidates), os.path.abspath(str(second)))

    def test_find_default_db_falls_back_to_first_candidate_when_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            first = Path(tmp) / "first.db"
            second = Path(tmp) / "second.db"
            self.assertEqual(
                find_default_db([str(first), str(second)]),
                os.path.abspath(str(first)),
            )


class SafetyBackupTests(unittest.TestCase):
    def test_tier1_vacuum_into_and_verification(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            backup_dir = Path(tmp) / "backups"
            _create_sample_db(db_path)

            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                backup_path = create_safety_backup(
                    str(db_path),
                    str(backup_dir),
                    task_tag="TEST-T1",
                    verify=True,
                    verify_tables=("albums", "tracks"),
                )

            self.assertTrue(os.path.isfile(backup_path))
            self.assertIn("syncify_backup_pre_repair_TEST-T1_", os.path.basename(backup_path))
            self.assertIn("VACUUM INTO", stdout.getvalue())

            conn = sqlite3.connect(backup_path)
            try:
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0], 2)
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM tracks").fetchone()[0], 1)
            finally:
                conn.close()

    def test_tier2_backup_api_fallback_when_vacuum_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            backup_dir = Path(tmp) / "backups"
            _create_sample_db(db_path)

            real_connect = sqlite3.connect
            call_count = 0

            def fake_connect(*args, **kwargs):
                nonlocal call_count
                call_count += 1
                if call_count == 1:
                    raise sqlite3.OperationalError("simulated VACUUM INTO failure")
                return real_connect(*args, **kwargs)

            stdout = io.StringIO()
            with (
                mock.patch("services.sqlite_maintenance.sqlite3.connect", side_effect=fake_connect),
                contextlib.redirect_stdout(stdout),
            ):
                backup_path = create_safety_backup(
                    str(db_path),
                    str(backup_dir),
                    task_tag="TEST-T2",
                )

            self.assertTrue(os.path.isfile(backup_path))
            self.assertIn("backup API", stdout.getvalue())
            verify_backup(str(db_path), backup_path, task_tag="TEST-T2", tables=("albums",))

    def test_tier3_copy2_fallback_when_vacuum_and_backup_api_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            backup_dir = Path(tmp) / "backups"
            _create_sample_db(db_path)

            stdout = io.StringIO()
            with (
                mock.patch(
                    "services.sqlite_maintenance.sqlite3.connect",
                    side_effect=sqlite3.OperationalError("simulated sqlite failure"),
                ),
                contextlib.redirect_stdout(stdout),
            ):
                backup_path = create_safety_backup(
                    str(db_path),
                    str(backup_dir),
                    task_tag="TEST-T3",
                )

            self.assertTrue(os.path.isfile(backup_path))
            self.assertIn("via copy", stdout.getvalue())
            verify_backup(str(db_path), backup_path, task_tag="TEST-T3", tables=("albums",))

    def test_collision_safe_timestamps(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            backup_dir = Path(tmp) / "backups"
            _create_sample_db(db_path)

            with (
                mock.patch("services.sqlite_maintenance.time.time_ns", return_value=123456789),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                first = create_safety_backup(str(db_path), str(backup_dir), task_tag="TEST-COL")
                second = create_safety_backup(str(db_path), str(backup_dir), task_tag="TEST-COL")

            self.assertNotEqual(first, second)
            self.assertTrue(os.path.isfile(first))
            self.assertTrue(os.path.isfile(second))

    def test_verify_backup_raises_on_corrupt_file_or_row_count_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            corrupt_path = Path(tmp) / "corrupt.db"
            stale_path = Path(tmp) / "stale.db"
            _create_sample_db(db_path)
            corrupt_path.write_bytes(b"not a valid sqlite database")

            with self.assertRaises(BridgeFailure):
                verify_backup(str(db_path), str(corrupt_path), task_tag="TEST-V")

            _create_sample_db(stale_path)
            conn = sqlite3.connect(stale_path)
            conn.execute("DELETE FROM albums WHERE id = 2")
            conn.commit()
            conn.close()

            with self.assertRaises(BridgeFailure):
                verify_backup(str(db_path), str(stale_path), task_tag="TEST-V", tables=("albums",))


class ConnectionAndSchemaTests(unittest.TestCase):
    def test_open_maintenance_connection_dry_run_is_read_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            conn = open_maintenance_connection(str(db_path), dry_run=True)
            try:
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0], 2)
                with self.assertRaises(sqlite3.OperationalError):
                    conn.execute("DELETE FROM albums WHERE id = 2")
            finally:
                conn.close()

    def test_open_maintenance_connection_dry_run_falls_back_to_immutable(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            real_connect = sqlite3.connect
            seen_uris: list[str] = []

            def fake_connect(database, *args, **kwargs):
                seen_uris.append(str(database))
                if len(seen_uris) == 1:
                    raise sqlite3.OperationalError("unable to open without immutable")
                return real_connect(database, *args, **kwargs)

            with mock.patch("services.sqlite_maintenance.sqlite3.connect", side_effect=fake_connect):
                conn = open_maintenance_connection(str(db_path), dry_run=True)
            try:
                self.assertEqual(len(seen_uris), 2)
                self.assertIn("mode=ro", seen_uris[0])
                self.assertIn("mode=ro&immutable=1", seen_uris[1])
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0], 2)
            finally:
                conn.close()

    def test_open_maintenance_connection_live_enables_foreign_keys(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            conn = open_maintenance_connection(str(db_path), dry_run=False, row_factory=sqlite3.Row)
            try:
                fk_state = conn.execute("PRAGMA foreign_keys;").fetchone()[0]
                self.assertEqual(fk_state, 1)
                row = conn.execute("SELECT title FROM albums WHERE id = 1").fetchone()
                self.assertEqual(row["title"], "Alpha")
            finally:
                conn.close()

    def test_column_and_table_exists(self):
        conn = sqlite3.connect(":memory:")
        try:
            cur = conn.cursor()
            cur.execute("CREATE TABLE albums (id INTEGER PRIMARY KEY, title TEXT)")
            self.assertTrue(table_exists(cur, "albums"))
            self.assertFalse(table_exists(cur, "nonexistent"))
            self.assertTrue(column_exists(cur, "albums", "title"))
            self.assertFalse(column_exists(cur, "albums", "is_stub"))
        finally:
            conn.close()

    def test_add_common_maintenance_args(self):
        parser = argparse.ArgumentParser()
        add_common_maintenance_args(parser, default_db="/custom/default.db", default_backup_dir="/var/tmp")
        args = parser.parse_args([])
        self.assertEqual(args.db_path, "/custom/default.db")
        self.assertEqual(args.backup_dir, "/var/tmp")
        self.assertFalse(args.dry_run)

        parsed = parser.parse_args(["--db-path", "/a.db", "--backup-dir", "/b", "--dry-run"])
        self.assertEqual(parsed.db_path, "/a.db")
        self.assertEqual(parsed.backup_dir, "/b")
        self.assertTrue(parsed.dry_run)


class IntegrityRollbackTests(unittest.TestCase):
    def test_verify_integrity_passes_on_clean_db(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            conn = open_maintenance_connection(str(db_path), dry_run=False)
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    verify_integrity(conn, "TEST-OK")
            finally:
                conn.close()

    def test_verify_integrity_passes_with_sqlite_row_factory(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            conn = open_maintenance_connection(
                str(db_path), dry_run=False, row_factory=sqlite3.Row
            )
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    verify_integrity(conn, "TEST-ROW")
            finally:
                conn.close()

    def test_verify_integrity_rolls_back_active_transaction_on_fk_violation(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "library.db"
            _create_sample_db(db_path)

            conn = sqlite3.connect(db_path)
            try:
                # Disable FK enforcement so we can stage an uncommitted FK violation.
                conn.execute("PRAGMA foreign_keys = OFF;")
                conn.execute("BEGIN IMMEDIATE;")
                conn.execute("DELETE FROM albums WHERE id = 1;")
                self.assertTrue(conn.in_transaction)

                with (
                    contextlib.redirect_stdout(io.StringIO()),
                    self.assertRaises(BridgeFailure),
                ):
                    verify_integrity(conn, "TEST-FK")

                self.assertFalse(conn.in_transaction)
            finally:
                conn.close()

            # Confirm the deletion was rolled back and album 1 is still intact.
            check_conn = sqlite3.connect(db_path)
            try:
                ids = [row[0] for row in check_conn.execute("SELECT id FROM albums ORDER BY id")]
                self.assertEqual(ids, [1, 2])
            finally:
                check_conn.close()

    def test_verify_integrity_rolls_back_on_integrity_check_failure(self):
        class _FakeCursor:
            def __init__(self) -> None:
                self._result: list[tuple[str, ...]] = []

            def execute(self, sql: str):
                if "foreign_key_check" in sql:
                    self._result = []
                elif "integrity_check" in sql:
                    self._result = [("row 1 missing from index idx_test",)]
                return self

            def fetchall(self):
                return self._result

        class _FakeConn:
            def __init__(self) -> None:
                self.in_transaction = True
                self.rolled_back = False

            def cursor(self):
                return _FakeCursor()

            def rollback(self):
                self.rolled_back = True
                self.in_transaction = False

        fake_conn = _FakeConn()
        with (
            contextlib.redirect_stdout(io.StringIO()),
            self.assertRaises(BridgeFailure),
        ):
            verify_integrity(fake_conn, "TEST-INT")  # type: ignore[arg-type]

        self.assertTrue(fake_conn.rolled_back)


if __name__ == "__main__":
    unittest.main()
