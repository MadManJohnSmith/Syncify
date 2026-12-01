"""BD de partida para los escenarios.

`build_db(path, ref)` aplica las migraciones tal como estaban en `ref` (un tag
o commit de git, o el árbol de trabajo con `ref=None`) y registra cada una en
`_sqlx_migrations` con el mismo checksum que calcula sqlx (SHA-384 del
fichero). Así la app arranca sobre una BD «instalada por una versión
anterior» y aplica de verdad el upgrade, que es lo que una BD `:memory:` no
demuestra (AGENTS.md, «Minas»).

`insert(conn, table, values)` rellena las columnas NOT NULL sin default con
valores neutros según su tipo: los escenarios solo nombran lo que les importa
y la semilla sobrevive a migraciones que añaden columnas obligatorias.
"""

from __future__ import annotations

import hashlib
import re
import sqlite3
import subprocess
from dataclasses import dataclass
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MIGRATIONS = "src-tauri/migrations"
_NAME = re.compile(r"^(\d+)_(.+)\.sql$")


@dataclass(frozen=True)
class Migration:
    version: int
    description: str
    sql: bytes


def migrations_at(ref: str | None, repo: Path = REPO) -> list[Migration]:
    if ref is None:
        files = {p.name: p.read_bytes() for p in (repo / MIGRATIONS).glob("*.sql")}
    else:
        listing = subprocess.run(
            ["git", "-C", str(repo), "ls-tree", "--name-only", f"{ref}:{MIGRATIONS}"],
            check=True, capture_output=True, text=True,
        ).stdout.split()
        files = {
            name: subprocess.run(
                ["git", "-C", str(repo), "show", f"{ref}:{MIGRATIONS}/{name}"],
                check=True, capture_output=True,
            ).stdout
            for name in listing if name.endswith(".sql")
        }
    out = []
    for name, sql in files.items():
        match = _NAME.match(name)
        if match:
            out.append(Migration(int(match[1]), match[2].replace("_", " "), sql))
    return sorted(out, key=lambda m: m.version)


def build_db(path: Path, ref: str | None = None, repo: Path = REPO) -> list[Migration]:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.unlink(missing_ok=True)
    applied = migrations_at(ref, repo)
    conn = sqlite3.connect(path)
    try:
        conn.executescript(
            """CREATE TABLE IF NOT EXISTS _sqlx_migrations (
                version BIGINT PRIMARY KEY,
                description TEXT NOT NULL,
                installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
                success BOOLEAN NOT NULL,
                checksum BLOB NOT NULL,
                execution_time BIGINT NOT NULL
            );"""
        )
        for m in applied:
            conn.executescript(m.sql.decode("utf-8"))
            conn.execute(
                "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)"
                " VALUES (?, ?, 1, ?, 0)",
                (m.version, m.description, hashlib.sha384(m.sql).digest()),
            )
        conn.commit()
    finally:
        conn.close()
    return applied


def _filler(declared_type: str):
    t = (declared_type or "").upper()
    if any(k in t for k in ("INT", "BOOL")):
        return 0
    if any(k in t for k in ("REAL", "FLOA", "DOUB", "NUM")):
        return 0.0
    if "BLOB" in t:
        return b""
    return ""


def insert(conn: sqlite3.Connection, table: str, values: dict) -> int:
    row = dict(values)
    for _, name, declared, notnull, default, pk in conn.execute(f"PRAGMA table_info({table})"):
        if name in row or not notnull or default is not None or pk:
            continue
        row[name] = _filler(declared)
    cols = ", ".join(row)
    marks = ", ".join("?" for _ in row)
    cur = conn.execute(f"INSERT INTO {table} ({cols}) VALUES ({marks})", tuple(row.values()))
    return int(cur.lastrowid)


def latest_version(repo: Path = REPO) -> int:
    return migrations_at(None, repo)[-1].version
