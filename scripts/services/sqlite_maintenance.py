#!/usr/bin/env python3
"""Shared SQLite maintenance helpers for Syncify repair scripts.

Provides canonical database discovery, 3-tier pre-repair safety backups with
optional verification, read-only/read-write connection setup, pre-commit
integrity verification with rollback, schema probes, and common CLI arguments.
"""

from __future__ import annotations

import argparse
import os
import shutil
import sqlite3
import time
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from .bridge_protocol import BridgeFailure

__all__ = [
    "DEFAULT_DB_CANDIDATES",
    "add_common_maintenance_args",
    "column_exists",
    "create_safety_backup",
    "find_default_db",
    "open_maintenance_connection",
    "table_exists",
    "verify_backup",
    "verify_integrity",
]

DEFAULT_DB_CANDIDATES: list[str] = [
    "~/.local/share/com.syncify.app/syncify.db",
    "src-tauri/syncify.db",
    "syncify.db",
    "workspace/audit_archive/data/syncify.db",
]


def _resolve_candidate(path: str) -> str:
    return os.path.abspath(os.path.expanduser(path))


def _sqlite_uri(db_path: str, query: str) -> str:
    return f"{Path(db_path).resolve().as_uri()}?{query}"


def find_default_db(candidates: Iterable[str] | None = None) -> str:
    """Return the first existing database file in canonical search order."""
    resolved = [
        _resolve_candidate(path)
        for path in (DEFAULT_DB_CANDIDATES if candidates is None else candidates)
    ]
    if not resolved:
        raise ValueError("candidates must not be empty")
    for path in resolved:
        if os.path.isfile(path):
            return path
    return resolved[0]


def column_exists(cur: sqlite3.Cursor, table: str, column: str) -> bool:
    """Return True if ``column`` exists on ``table``."""
    cur.execute(f'PRAGMA table_info("{table}");')
    return any(row[1] == column for row in cur.fetchall())


def table_exists(cur: sqlite3.Cursor, table: str) -> bool:
    """Return True if ``table`` exists in ``sqlite_master``."""
    cur.execute(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?;",
        (table,),
    )
    return cur.fetchone() is not None


def open_maintenance_connection(
    db_path: str,
    *,
    dry_run: bool = False,
    row_factory: Any = None,
) -> sqlite3.Connection:
    """Open a SQLite connection for dry-run (read-only) or live maintenance."""
    if dry_run:
        conn: sqlite3.Connection | None = None
        try:
            conn = sqlite3.connect(_sqlite_uri(db_path, "mode=ro"), uri=True)
            conn.execute("SELECT 1")
        except sqlite3.Error:
            if conn is not None:
                conn.close()
            conn = sqlite3.connect(
                _sqlite_uri(db_path, "mode=ro&immutable=1"),
                uri=True,
            )
    else:
        conn = sqlite3.connect(db_path)
        conn.execute("PRAGMA foreign_keys = ON;")

    if row_factory is not None:
        conn.row_factory = row_factory
    return conn


def verify_backup(
    db_path: str,
    backup_path: str,
    *,
    task_tag: str = "SQLITE",
    tables: Iterable[str] = (),
) -> None:
    """Verify backup readability, ``PRAGMA quick_check``, and optional table row counts."""
    live: sqlite3.Connection | None = None
    copy: sqlite3.Connection | None = None
    try:
        live = open_maintenance_connection(db_path, dry_run=True)
        copy = open_maintenance_connection(backup_path, dry_run=True)
        check_rows = [tuple(row) for row in copy.execute("PRAGMA quick_check;").fetchall()]
        if check_rows != [("ok",)]:
            raise BridgeFailure(
                f"[{task_tag}] Backup check failed (quick_check={check_rows}); "
                "no changes were applied"
            )
        for table in tables:
            live_count = live.execute(f'SELECT COUNT(*) FROM "{table}";').fetchone()[0]
            copy_count = copy.execute(f'SELECT COUNT(*) FROM "{table}";').fetchone()[0]
            if live_count != copy_count:
                raise BridgeFailure(
                    f"[{task_tag}] Backup check failed ({table} copy={copy_count} "
                    f"live={live_count}); no changes were applied"
                )
    except sqlite3.Error as exc:
        raise BridgeFailure(
            f"[{task_tag}] Backup check failed ({exc}); no changes were applied"
        ) from exc
    finally:
        if live is not None:
            live.close()
        if copy is not None:
            copy.close()


def _cleanup_partial_file(path: str) -> None:
    try:
        if os.path.exists(path):
            os.remove(path)
    except OSError:
        pass


def create_safety_backup(
    db_path: str,
    backup_dir: str,
    task_tag: str,
    *,
    verify: bool = False,
    verify_tables: Iterable[str] = (),
) -> str:
    """Create a pre-repair snapshot using 3-tier fallback (VACUUM INTO -> backup -> copy2)."""
    os.makedirs(backup_dir, exist_ok=True)
    timestamp = time.time_ns()
    backup_path = os.path.join(
        backup_dir, f"syncify_backup_pre_repair_{task_tag}_{timestamp}.db"
    )
    while os.path.exists(backup_path):
        timestamp += 1
        backup_path = os.path.join(
            backup_dir, f"syncify_backup_pre_repair_{task_tag}_{timestamp}.db"
        )

    print(f"[{task_tag}] Creating safety snapshot at {backup_path}...")

    created = False

    # Tier 1: VACUUM INTO via read-only URI
    src_conn: sqlite3.Connection | None = None
    try:
        src_conn = sqlite3.connect(_sqlite_uri(db_path, "mode=ro"), uri=True)
        src_conn.execute("VACUUM INTO ?", (backup_path,))
        print(f"[{task_tag}] Safety snapshot created via VACUUM INTO: {backup_path}")
        created = True
    except Exception as exc:
        print(
            f"[{task_tag}] VACUUM INTO fallback ({exc}), attempting sqlite3 backup API..."
        )
    finally:
        if src_conn is not None:
            src_conn.close()
    if not created:
        _cleanup_partial_file(backup_path)

    # Tier 2: sqlite3 online backup API
    if not created:
        src_conn = None
        dst_conn: sqlite3.Connection | None = None
        try:
            src_conn = sqlite3.connect(
                _sqlite_uri(db_path, "mode=ro&immutable=1"),
                uri=True,
            )
            dst_conn = sqlite3.connect(backup_path)
            src_conn.backup(dst_conn)
            print(f"[{task_tag}] Safety snapshot created via backup API: {backup_path}")
            created = True
        except Exception as exc:
            print(
                f"[{task_tag}] Backup API fallback ({exc}), attempting shutil.copy2..."
            )
        finally:
            if dst_conn is not None:
                dst_conn.close()
            if src_conn is not None:
                src_conn.close()
        if not created:
            _cleanup_partial_file(backup_path)

    # Tier 3: direct file copy
    if not created:
        shutil.copy2(db_path, backup_path)
        print(f"[{task_tag}] Safety snapshot created via copy: {backup_path}")

    table_list = tuple(verify_tables)
    if verify or table_list:
        verify_backup(db_path, backup_path, task_tag=task_tag, tables=table_list)

    return backup_path


def verify_integrity(conn: sqlite3.Connection, task_tag: str = "SQLITE") -> None:
    """Validate foreign keys and database integrity, rolling back on failure."""
    cur = conn.cursor()

    fk_violations = cur.execute("PRAGMA foreign_key_check;").fetchall()
    if fk_violations:
        violation_report = "\n".join(
            f"  FK violation: {viol}" for viol in fk_violations[:10]
        )
        if conn.in_transaction:
            conn.rollback()
        raise BridgeFailure(
            f"[{task_tag}] ERROR: PRAGMA foreign_key_check failed with "
            f"{len(fk_violations)} violations!\n{violation_report}"
        )
    print(f"[{task_tag}] PRAGMA foreign_key_check: OK (0 violations)")

    integrity_res = [tuple(row) for row in cur.execute("PRAGMA integrity_check;").fetchall()]
    if integrity_res != [("ok",)]:
        if conn.in_transaction:
            conn.rollback()
        raise BridgeFailure(
            f"[{task_tag}] ERROR: PRAGMA integrity_check failed: {integrity_res}"
        )
    print(f"[{task_tag}] PRAGMA integrity_check: OK (ok)")


def add_common_maintenance_args(
    parser: argparse.ArgumentParser,
    *,
    default_db: str | None = None,
    default_backup_dir: str = "/tmp",
) -> argparse.ArgumentParser:
    """Register standard ``--db-path``, ``--backup-dir``, and ``--dry-run`` flags."""
    resolved_default_db = find_default_db() if default_db is None else default_db
    parser.add_argument(
        "--db-path",
        default=resolved_default_db,
        help=f"Path to syncify.db SQLite database (default: {resolved_default_db})",
    )
    parser.add_argument(
        "--backup-dir",
        default=default_backup_dir,
        help=f"Directory to save pre-repair backup snapshot (default: {default_backup_dir})",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Simulate and report diagnostics without committing changes to disk",
    )
    return parser
