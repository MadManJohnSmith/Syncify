#!/usr/bin/env python3
"""
Syncify Maintenance Script: Purge Orphan Empty Albums (TASK-70)
==============================================================
Purges orphan empty albums while strictly preserving stub albums
(`is_stub = 1`) and any album with something to lose (UPC, service or
MusicBrainz id, favorite, linked track or collection membership), and cleans
up corresponding orphan references in `album_artists`.

Features:
- Mandatory pre-repair snapshot via `VACUUM INTO` in `--backup-dir` (/tmp default).
- Support for `--dry-run`, `--db-path`, `--backup-dir`.
- Validates `PRAGMA foreign_key_check` (0 violations) and `PRAGMA integrity_check` (ok).

Usage:
    python3 scripts/purge_orphan_empty_albums.py [--db-path PATH] [--backup-dir DIR] [--dry-run]
"""

import argparse
import os
import sqlite3
import sys

from services.bridge_protocol import BridgeFailure, run_cli  # noqa: E402
from services.sqlite_maintenance import (  # noqa: E402
    add_common_maintenance_args,
    column_exists,
    create_safety_backup,
    open_maintenance_connection,
    table_exists,
    verify_integrity,
)


def purge_criterion(cur: sqlite3.Cursor) -> str:
    """WHERE clause over `albums` for rows with nothing to lose.

    Same guards as ORPHAN_ALBUM_SQL in src-tauri/src/services/orphan_albums.rs:
    no tracks by any path, no collection membership, no UPC, no service or
    MusicBrainz id, not a favorite and not a stub. Columns and tables that an
    old schema does not have are skipped.
    """
    guards = ["id NOT IN (SELECT album_id FROM tracks WHERE album_id IS NOT NULL)"]
    if table_exists(cur, "track_album_links"):
        guards.append("id NOT IN (SELECT album_id FROM track_album_links)")
    if table_exists(cur, "library_memberships"):
        guards.append(
            "id NOT IN (SELECT collection_id FROM library_memberships "
            "WHERE collection_type = 'album' AND collection_id IS NOT NULL)"
        )
    for column in (
        "upc",
        "musicbrainz_id",
        "musicbrainz_release_group_id",
        "spotify_id",
        "tidal_id",
        "qobuz_id",
    ):
        if column_exists(cur, "albums", column):
            guards.append(f"NULLIF(TRIM(COALESCE({column}, '')), '') IS NULL")
    for column in ("is_favorite", "is_stub"):
        if column_exists(cur, "albums", column):
            guards.append(f"COALESCE({column}, 0) != 1")
    return " AND ".join(guards)


def purge_orphan_empty_albums(
    db_path: str,
    backup_dir: str = "/tmp",
    dry_run: bool = False,
) -> bool:
    if not os.path.exists(db_path):
        raise BridgeFailure(f"[TASK-70] Error: Database file not found at {db_path}")

    print(f"[TASK-70] Target database: {db_path}")

    # 1. Safety snapshot (if not dry-run)
    if not dry_run:
        create_safety_backup(
            db_path,
            backup_dir,
            task_tag="TASK-70",
            verify=True,
            verify_tables=("albums",),
        )

    # 2. Open connection
    conn = open_maintenance_connection(db_path, dry_run=dry_run)
    try:
        cur = conn.cursor()

        has_is_stub = column_exists(cur, "albums", "is_stub")

        total_albums = cur.execute("SELECT COUNT(*) FROM albums;").fetchone()[0]
        total_tracks = cur.execute("SELECT COUNT(*) FROM tracks;").fetchone()[0]

        empty_albums_count = cur.execute(
            "SELECT COUNT(*) FROM albums WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks WHERE album_id IS NOT NULL);"
        ).fetchone()[0]

        criterion = purge_criterion(cur)
        doomed = f"SELECT id FROM albums WHERE {criterion}"
        if has_is_stub:
            preserved_stubs_count = cur.execute(
                "SELECT COUNT(*) FROM albums WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks WHERE album_id IS NOT NULL) AND is_stub = 1;"
            ).fetchone()[0]
        else:
            preserved_stubs_count = 0
        orphan_albums_to_purge = cur.execute(
            f"SELECT COUNT(*) FROM albums WHERE {criterion};"
        ).fetchone()[0]
        orphan_album_artists_count = cur.execute(
            f"SELECT COUNT(*) FROM album_artists WHERE album_id IN ({doomed}) "
            "OR album_id NOT IN (SELECT id FROM albums);"
        ).fetchone()[0]

        print("\n[TASK-70] ══════════════ DATABASE AUDIT BEFORE PURGE ══════════════")
        print(f"[TASK-70] Total albums in database:          {total_albums}")
        print(f"[TASK-70] Total tracks in database:          {total_tracks}")
        print(f"[TASK-70] Albums without tracks (0 tracks):   {empty_albums_count}")
        print(f"[TASK-70] Preserved stubs (is_stub = 1):      {preserved_stubs_count}")
        print(f"[TASK-70] Orphan empty albums to purge:       {orphan_albums_to_purge}")
        print(f"[TASK-70] Orphan album_artists to purge:     {orphan_album_artists_count}")
        print("[TASK-70] ═══════════════════════════════════════════════════════════\n")

        if dry_run:
            print("[TASK-70] DRY-RUN MODE: No changes committed to database.")
            print("[TASK-70] Running validation checks...")
            verify_integrity(conn, "TASK-70")
        else:
            print("[TASK-70] Applying transactional purge...")
            try:
                cur.execute("BEGIN IMMEDIATE;")

                # 1. Delete orphan album_artists
                cur.execute(
                    f"DELETE FROM album_artists WHERE album_id IN ({doomed}) "
                    "OR album_id NOT IN (SELECT id FROM albums);"
                )
                deleted_album_artists = cur.rowcount

                # 2. Delete orphan empty albums
                cur.execute(f"DELETE FROM albums WHERE {criterion};")
                deleted_albums = cur.rowcount

                # 3. Validation gates before commit
                print("[TASK-70] Running validation checks...")
                verify_integrity(conn, "TASK-70")

                conn.commit()
                print(
                    f"[TASK-70] Successfully purged {deleted_albums} orphan albums "
                    f"and {deleted_album_artists} album_artists references."
                )
            except BridgeFailure:
                raise
            except Exception as e:
                conn.rollback()
                raise BridgeFailure(
                    f"[TASK-70] Error during purge transaction, rolled back: {e}"
                ) from e

        # Post-purge audit
        remaining_total_albums = cur.execute("SELECT COUNT(*) FROM albums;").fetchone()[0]
        remaining_empty_albums = cur.execute(
            "SELECT COUNT(*) FROM albums WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks WHERE album_id IS NOT NULL);"
        ).fetchone()[0]
        remaining_purgeable = cur.execute(
            f"SELECT COUNT(*) FROM albums WHERE {criterion};"
        ).fetchone()[0]

        print("\n[TASK-70] ══════════════ POST-PURGE VERIFICATION ═══════════════")
        print(f"[TASK-70] Remaining total albums:            {remaining_total_albums}")
        print(
            f"[TASK-70] Remaining empty albums:            {remaining_empty_albums} (stubs or albums with identity)"
        )
        print(f"[TASK-70] Remaining purgeable albums:        {remaining_purgeable}")
        print("[TASK-70] ═══════════════════════════════════════════════════════════\n")

        if not dry_run and remaining_purgeable != 0:
            raise BridgeFailure(
                f"[TASK-70] WARNING: {remaining_purgeable} purgeable empty albums remain"
            )

        print("[TASK-70] Purge operation completed successfully.")
        return True
    finally:
        conn.close()


def _build_parser():
    parser = argparse.ArgumentParser(
        description="Syncify TASK-70: Purge Orphan Empty Albums & Clean Album Artists"
    )
    return add_common_maintenance_args(parser)


def _run(args):
    purge_orphan_empty_albums(
        db_path=args.db_path,
        backup_dir=args.backup_dir,
        dry_run=args.dry_run,
    )


def main():
    return run_cli(_run, parse=_build_parser().parse_args)


if __name__ == "__main__":
    sys.exit(main())
