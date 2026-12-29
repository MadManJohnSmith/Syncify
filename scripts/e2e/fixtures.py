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

import atexit
import hashlib
import re
import shutil
import sqlite3
import subprocess
import tempfile
import threading
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MIGRATIONS = "src-tauri/migrations"
_NAME = re.compile(r"^(\d+)_(.+)\.sql$")

_TEMPLATE_LOCK = threading.Lock()
_TEMPLATE_DIR: tempfile.TemporaryDirectory[str] | None = None
_TEMPLATE_CACHE: dict[tuple[tuple[int, str, bytes], ...], Path] = {}


def _cleanup_template_cache() -> None:
    global _TEMPLATE_DIR
    with _TEMPLATE_LOCK:
        _TEMPLATE_CACHE.clear()
        if _TEMPLATE_DIR is not None:
            _TEMPLATE_DIR.cleanup()
            _TEMPLATE_DIR = None


atexit.register(_cleanup_template_cache)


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


def _template_filename(key: tuple[tuple[int, str, bytes], ...]) -> str:
    h = hashlib.sha256()
    for version, description, digest in key:
        h.update(f"{version}:{description}:".encode())
        h.update(digest)
        h.update(b"\0")
    return f"template-{h.hexdigest()[:24]}.db"


def _template_for(applied: list[Migration]) -> Path:
    entries = [(m, hashlib.sha384(m.sql).digest()) for m in applied]
    key = tuple((m.version, m.description, digest) for m, digest in entries)
    with _TEMPLATE_LOCK:
        cached = _TEMPLATE_CACHE.get(key)
        if cached is not None and cached.is_file():
            return cached

        global _TEMPLATE_DIR
        if _TEMPLATE_DIR is None:
            _TEMPLATE_DIR = tempfile.TemporaryDirectory(prefix="syncify-e2e-db-templates-")

        template_path = Path(_TEMPLATE_DIR.name) / _template_filename(key)
        template_path.unlink(missing_ok=True)
        try:
            with closing(sqlite3.connect(":memory:")) as mem:
                mem.executescript(
                    """CREATE TABLE IF NOT EXISTS _sqlx_migrations (
                        version BIGINT PRIMARY KEY,
                        description TEXT NOT NULL,
                        installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
                        success BOOLEAN NOT NULL,
                        checksum BLOB NOT NULL,
                        execution_time BIGINT NOT NULL
                    );"""
                )
                for m, digest in entries:
                    mem.executescript(m.sql.decode("utf-8"))
                    mem.execute(
                        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)"
                        " VALUES (?, ?, 1, ?, 0)",
                        (m.version, m.description, digest),
                    )
                mem.commit()
                with closing(sqlite3.connect(template_path)) as dst:
                    mem.backup(dst)
        except Exception:
            template_path.unlink(missing_ok=True)
            raise

        _TEMPLATE_CACHE[key] = template_path
        return template_path


def build_db(
    path: Path,
    ref: str | None = None,
    repo: Path = REPO,
    max_version: int | None = None,
) -> list[Migration]:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.unlink(missing_ok=True)
    Path(f"{path}-wal").unlink(missing_ok=True)
    Path(f"{path}-shm").unlink(missing_ok=True)
    applied = migrations_at(ref, repo)
    if max_version is not None:
        applied = [m for m in applied if m.version <= max_version]
    template = _template_for(applied)
    shutil.copyfile(template, path)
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


def seed_local_library(db_path: Path, tracks: list[dict], artist: str = "E2E Fixture Artist",
                       album: str = "E2E Fixture Album", ref: str | None = None) -> list[int]:
    """BD con una biblioteca de pistas ya descargadas: cada dict lleva `title`,
    `path` (un fichero real) y opcionalmente `duration_ms`. La cuenta sin
    credenciales y su `library_entries` hacen visibles las pistas en Library;
    `downloads.file_path` es lo que el reproductor abre. `added_at` decrece con
    el orden de la lista, así «Date Added» (descendente) las muestra en ese orden.
    """
    import sqlite3
    from contextlib import closing

    if not db_path.exists():
        build_db(db_path, ref)
    ids = []
    with closing(sqlite3.connect(db_path)) as conn:
        artist_id = insert(conn, "artists", {"name": artist})
        album_id = insert(conn, "albums", {"title": album})
        insert(conn, "album_artists", {"album_id": album_id, "artist_id": artist_id})
        account = insert(conn, "accounts", {"service_id": 1, "display_name": "E2E Fixture",
                                             "email": "e2e-local@example.invalid"})
        for n, track in enumerate(tracks, 1):
            added = f"2026-01-01T00:{60 - n:02d}:00Z"
            track_id = insert(conn, "tracks", {"title": track["title"], "album_id": album_id, "track_number": n,
                                                "duration_ms": track.get("duration_ms", 0), "created_at": added})
            insert(conn, "track_artists", {"track_id": track_id, "artist_id": artist_id, "role": "primary"})
            insert(conn, "track_sources", {"track_id": track_id, "service_id": 1,
                                            "service_track_id": f"e2e-local-{track_id}"})
            insert(conn, "library_entries", {"account_id": account, "track_id": track_id, "added_at": added})
            insert(conn, "downloads", {"track_id": track_id, "file_path": str(track["path"]), "file_format": "FLAC",
                                        "bit_depth": 16, "sample_rate": 44100,
                                        "file_size_bytes": Path(track["path"]).stat().st_size})
            ids.append(track_id)
        conn.commit()
    return ids


def _required_filler(conn, table: str, given: set[str]) -> dict:
    out = {}
    for _, name, declared, notnull, default, pk in conn.execute(f"PRAGMA table_info({table})"):
        if name not in given and notnull and default is None and not pk:
            out[name] = _filler(declared)
    return out


def _bulk(conn, table: str, rows: list[dict]) -> None:
    if not rows:
        return
    filler = _required_filler(conn, table, set(rows[0]))
    cols = list(rows[0]) + list(filler)
    sql = f"INSERT INTO {table} ({', '.join(cols)}) VALUES ({', '.join('?' for _ in cols)})"
    conn.executemany(sql, ([*r.values(), *filler.values()] for r in rows))


def seed_bulk_library(db_path: Path, tracks: int, albums: int, artists: int, ref: str | None = None) -> None:
    """Biblioteca sintética grande para medir rendimiento: `tracks` pistas
    repartidas en `albums` álbumes y `artists` artistas, todas en la biblioteca
    de una cuenta sin credenciales. Títulos deterministas («Track 00042»)."""
    import sqlite3
    from contextlib import closing

    if not db_path.exists():
        build_db(db_path, ref)
    with closing(sqlite3.connect(db_path)) as conn:
        conn.execute("PRAGMA journal_mode = WAL")
        account = insert(conn, "accounts", {"service_id": 1, "display_name": "E2E Perf",
                                             "email": "e2e-perf@example.invalid"})
        base_artist = conn.execute("SELECT COALESCE(MAX(id), 0) FROM artists").fetchone()[0]
        base_album = conn.execute("SELECT COALESCE(MAX(id), 0) FROM albums").fetchone()[0]
        base_track = conn.execute("SELECT COALESCE(MAX(id), 0) FROM tracks").fetchone()[0]
        _bulk(conn, "artists", [{"id": base_artist + i, "name": f"Artist {i:05d}"} for i in range(1, artists + 1)])
        _bulk(conn, "albums", [{"id": base_album + i, "title": f"Album {i:05d}"} for i in range(1, albums + 1)])
        _bulk(conn, "album_artists", [{"album_id": base_album + i, "artist_id": base_artist + 1 + (i % artists)}
                                      for i in range(1, albums + 1)])
        rows, links, sources, entries = [], [], [], []
        for i in range(1, tracks + 1):
            track_id = base_track + i
            album = 1 + (i % albums)
            rows.append({"id": track_id, "title": f"Track {i:05d}", "album_id": base_album + album,
                         "track_number": 1 + i // albums, "duration_ms": 180_000 + (i % 120) * 1000,
                         "created_at": f"2026-01-01T00:00:{i % 60:02d}Z"})
            links.append({"track_id": track_id, "artist_id": base_artist + 1 + (album % artists), "role": "primary"})
            sources.append({"track_id": track_id, "service_id": 1, "service_track_id": f"e2e-perf-{track_id}"})
            entries.append({"account_id": account, "track_id": track_id, "added_at": "2026-01-01T00:00:00Z"})
        _bulk(conn, "tracks", rows)
        _bulk(conn, "track_artists", links)
        _bulk(conn, "track_sources", sources)
        _bulk(conn, "library_entries", entries)
        conn.commit()
