#!/usr/bin/env python3
"""Instantánea de diagnóstico de Syncify para agentes (solo lectura, redactada).

Reúne en un directorio todo lo que un agente necesita para encontrar la raíz
de un fallo reportado sin tocar los datos del usuario:

- ``environment.md``: sistema, sesión gráfica, GPU, WebKitGTK, GStreamer y el
  commit del repo.
- ``logs.md`` + ``logs/``: cola redactada de cada log de la app y de las
  capturas de ``tools/debug-run.sh``/``tools/prueba-limpia.sh``, con las líneas
  WARN/ERROR agrupadas por mensaje.
- ``db.md`` + ``db.json``: estado de la BD abierta en ``mode=ro`` con
  ``query_only``: migraciones, recuentos, cola, jobs, sync, cuentas (sin
  credenciales), revisiones y anomalías de álbumes.
- ``media.md``: censo de los ficheros descargados recientemente (tags, letras
  embebidas y sidecars, tipo de sincronía, restos de créditos).
- ``syncify-redacted.db`` (solo con ``--copy-db``): copia de la BD con
  credenciales anuladas y correos enmascarados, para consultas ad hoc.

Nada sale de la máquina: el directorio se crea con permisos 0700 y no debe
versionarse ni pegarse en issues públicos sin revisarlo.

Uso: ``tools/debug-snapshot.sh [--since 3d] [--copy-db] [--out DIR]``.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import platform
import re
import sqlite3
import subprocess
import sys
from collections import Counter
from pathlib import Path
from typing import Any
from collections.abc import Iterable

HOME = Path.home()
DEFAULT_DATA_DIR = HOME / ".local/share/com.syncify.app"
DEFAULT_OUT_ROOT = HOME / ".local/state/syncify-debug"
DEFAULT_LOG_DIRS = (
    DEFAULT_DATA_DIR / "logs",
    HOME / ".local/state/syncify-manual-test",
)
REPO_ROOT = Path(__file__).resolve().parent.parent

AUDIO_EXTENSIONS = {".flac", ".m4a", ".mp3", ".mp4", ".ogg", ".opus", ".wav", ".aiff"}
REQUIRED_TAGS = (
    "title",
    "artist",
    "album",
    "albumartist",
    "tracknumber",
    "discnumber",
    "date",
    "isrc",
    "musicbrainz_trackid",
    "musicbrainz_albumid",
)

# ── Redacción ────────────────────────────────────────────────────────────────

_EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
_SECRET_KV = re.compile(
    r"(?i)\b(access_token|refresh_token|id_token|token|bearer|authorization|sp_dc|sp_key|"
    r"client_secret|password|passwd|cookie|session_id|x-tidal-sessionid|user_auth_token|"
    r"media-user-token|arl|[a-z0-9_]*api_key|acoustid(?:_key|_client)?|oauth_token|music_user_token)"
    r"\b(\"?\s*[:=]\s*\"?|\s+)((?:(?:bearer|basic)\s+)?[^\s\",;&]+)"
)
_JWT = re.compile(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b")
_LONG_SECRET = re.compile(r"\b[A-Za-z0-9+/_-]{48,}={0,2}\b")
_SIGNED_URL_QUERY = re.compile(r"(https?://[^\s?\"']+)\?[^\s\"']*")


def mask_email(match: re.Match[str]) -> str:
    digest = hashlib.sha256(match.group(0).lower().encode()).hexdigest()[:8]
    return f"<email:{digest}>"


def redact(text: str) -> str:
    """Quita correos, tokens, cookies y firmas de URL de un texto libre."""
    if not text:
        return text
    text = _EMAIL.sub(mask_email, text)
    text = _JWT.sub("[jwt-redactado]", text)
    text = _SECRET_KV.sub(lambda m: f"{m.group(1)}{m.group(2)}[redactado]", text)
    text = _SIGNED_URL_QUERY.sub(lambda m: f"{m.group(1)}?[query-redactada]", text)
    text = _LONG_SECRET.sub("[secreto-redactado]", text)
    return text


def redact_deep(value: Any) -> Any:
    """`redact` aplicado a cada texto de una estructura; números y nulos intactos."""
    if isinstance(value, str):
        return redact(value)
    if isinstance(value, dict):
        return {k: redact_deep(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [redact_deep(v) for v in value]
    return value


SECRET_COLUMN = re.compile(
    r"(?i)(token|secret|password|cookie|credential|artifact|auth_data|api_key|session|refresh)"
)
IDENTITY_COLUMN = re.compile(r"(?i)^(email|display_name|display_name_custom|username|user_name|external_user_id)$")

# ── Utilidades ───────────────────────────────────────────────────────────────


def run(cmd: list[str], timeout: int = 10) -> str:
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False)
        return (out.stdout or out.stderr).strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def parse_since(value: str) -> dt.datetime:
    """`3d`, `12h`, `90m` o una fecha ISO."""
    now = dt.datetime.now()
    match = re.fullmatch(r"(\d+)\s*([dhm])", value.strip())
    if match:
        amount, unit = int(match.group(1)), match.group(2)
        delta = {"d": dt.timedelta(days=amount), "h": dt.timedelta(hours=amount), "m": dt.timedelta(minutes=amount)}[unit]
        return now - delta
    return dt.datetime.fromisoformat(value)


def md_table(rows: list[dict[str, Any]], limit: int | None = None) -> str:
    if not rows:
        return "_(sin filas)_\n"
    rows = rows[:limit] if limit else rows
    headers = list(rows[0].keys())

    def cell(value: Any) -> str:
        text = "" if value is None else str(value)
        text = redact(text).replace("|", "\\|").replace("\n", " ")
        return text[:160]

    lines = ["| " + " | ".join(headers) + " |", "|" + "---|" * len(headers)]
    lines += ["| " + " | ".join(cell(r.get(h)) for h in headers) + " |" for r in rows]
    return "\n".join(lines) + "\n"


# ── Entorno ──────────────────────────────────────────────────────────────────


def collect_environment() -> dict[str, str]:
    os_release = ""
    if Path("/etc/os-release").exists():
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.startswith("PRETTY_NAME="):
                os_release = line.split("=", 1)[1].strip('"')
    webkit = run(["pkg-config", "--modversion", "webkit2gtk-4.1"]) or run(["pacman", "-Q", "webkit2gtk-4.1"])
    return {
        "host": platform.node(),
        "os": os_release or platform.platform(),
        "kernel": platform.release(),
        "session_type": os.environ.get("XDG_SESSION_TYPE", ""),
        "desktop": os.environ.get("XDG_CURRENT_DESKTOP", ""),
        "gpu": run(["sh", "-c", "lspci -nn 2>/dev/null | grep -Ei 'vga|3d|display'"]),
        "webkitgtk": webkit,
        "gstreamer": (run(["gst-inspect-1.0", "--version"]).splitlines() or [""])[0],
        "repo_head": run(["git", "-C", str(REPO_ROOT), "log", "-1", "--format=%h %s"]),
        "repo_branch": run(["git", "-C", str(REPO_ROOT), "rev-parse", "--abbrev-ref", "HEAD"]),
        "python": sys.version.split()[0],
    }


# ── Logs ─────────────────────────────────────────────────────────────────────

_LEVEL = re.compile(r"\b(WARN|ERROR)\b")
_ANSI = re.compile(r"\x1b\[[0-9;]*m")
_NUMBERS = re.compile(r"\b\d+(\.\d+)?\b")


def message_template(line: str) -> str:
    """Normaliza una línea de log para agrupar repeticiones del mismo mensaje."""
    body = _ANSI.sub("", line)
    body = re.sub(r"^\S+Z\s+", "", body)  # timestamp
    body = re.split(r"\s\w+=", body, maxsplit=1)[0]  # campos estructurados
    return _NUMBERS.sub("N", body).strip()[:200]


def collect_logs(log_dirs: Iterable[Path], since: dt.datetime, out_dir: Path, max_lines: int) -> dict[str, Any]:
    files: list[Path] = []
    for directory in log_dirs:
        if directory.is_dir():
            for path in directory.rglob("*"):
                is_log = path.is_file() and (".log" in path.name or path.suffix == ".txt")
                if is_log and dt.datetime.fromtimestamp(path.stat().st_mtime) >= since:
                    files.append(path)
    files.sort(key=lambda p: p.stat().st_mtime)
    logs_out = out_dir / "logs"
    logs_out.mkdir(exist_ok=True)
    problems: Counter[str] = Counter()
    first_seen: dict[str, str] = {}
    summary = []
    for path in files:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        for line in lines:
            if _LEVEL.search(_ANSI.sub("", line)):
                template = message_template(line)
                problems[template] += 1
                first_seen.setdefault(template, redact(_ANSI.sub("", line))[:400])
        tail = [redact(_ANSI.sub("", line)) for line in lines[-max_lines:]]
        target = logs_out / f"{path.parent.name}__{path.name}"
        target.write_text("\n".join(tail) + "\n", encoding="utf-8")
        summary.append({"file": str(path), "lines": len(lines), "copied_tail": len(tail), "saved_as": target.name})
    return {
        "files": summary,
        "problems": [
            {"count": count, "message": template, "example": first_seen[template]}
            for template, count in problems.most_common(60)
        ],
    }


# ── Base de datos ────────────────────────────────────────────────────────────


def open_readonly(db_path: Path) -> sqlite3.Connection:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=5)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA query_only = 1")
    return conn


def columns(conn: sqlite3.Connection, table: str) -> list[str]:
    return [row[1] for row in conn.execute(f"PRAGMA table_info({table})")]


def tables(conn: sqlite3.Connection) -> list[str]:
    return [
        row[0]
        for row in conn.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' "
            "AND name NOT LIKE '%_fts%' ORDER BY name"
        )
    ]


def select_existing(
    conn: sqlite3.Connection, table: str, wanted: list[str], tail: str = "", params: tuple = ()
) -> list[dict[str, Any]]:
    """SELECT solo de las columnas que existan: el esquema cambia con las migraciones."""
    present = set(columns(conn, table))
    if not present:
        return []
    cols = [c for c in wanted if c in present]
    if not cols:
        return []
    sql = f"SELECT {', '.join(cols)} FROM {table} {tail}"
    try:
        return [dict(row) for row in conn.execute(sql, params)]
    except sqlite3.Error as exc:
        return [{"error": f"{type(exc).__name__}: {exc}"}]


def scalar(conn: sqlite3.Connection, sql: str, params: tuple = ()) -> Any:
    try:
        row = conn.execute(sql, params).fetchone()
        return row[0] if row else None
    except sqlite3.Error as exc:
        return f"error: {exc}"


def query(conn: sqlite3.Connection, sql: str, params: tuple = ()) -> list[dict[str, Any]]:
    try:
        return [dict(row) for row in conn.execute(sql, params)]
    except sqlite3.Error as exc:
        return [{"error": f"{type(exc).__name__}: {exc}"}]


def mask_identity_rows(rows: list[dict[str, Any]]) -> list[dict[str, Any]]:
    masked = []
    for row in rows:
        clean = {}
        for key, value in row.items():
            if SECRET_COLUMN.search(key):
                clean[key] = None if value is None else "[redactado]"
            elif IDENTITY_COLUMN.match(key) and value:
                clean[key] = "<" + hashlib.sha256(str(value).lower().encode()).hexdigest()[:8] + ">"
            else:
                clean[key] = value
        masked.append(clean)
    return masked


def collect_db(db_path: Path) -> dict[str, Any]:
    if not db_path.exists():
        return {"error": f"no existe {db_path}"}
    conn = open_readonly(db_path)
    report: dict[str, Any] = {"path": str(db_path), "size_mb": round(db_path.stat().st_size / 1e6, 1)}
    report["integrity"] = scalar(conn, "PRAGMA quick_check")
    report["last_migration"] = query(
        conn, "SELECT version, description, installed_on FROM _sqlx_migrations ORDER BY version DESC LIMIT 3"
    )
    report["counts"] = {t: scalar(conn, f"SELECT COUNT(*) FROM {t}") for t in tables(conn)}
    report["settings_paths"] = query(
        conn,
        "SELECT key, value FROM settings WHERE key LIKE '%path%' OR key LIKE '%dir%' OR key LIKE '%quality%' "
        "OR key LIKE '%composition%' OR key LIKE '%tray%' ORDER BY key",
    )
    report["accounts"] = mask_identity_rows(
        select_existing(
            conn,
            "accounts",
            [
                "id", "service_name", "service_id", "email", "is_active", "state", "credentials_invalid",
                "invalid_reason", "last_auth_error", "last_auth_error_at", "streaming_entitled",
                "subscription_status", "subscription_valid_until", "subscription_checked_at", "last_synced",
            ],
            "ORDER BY id",
        )
    )
    report["queue_by_status"] = query(conn, "SELECT status, COUNT(*) AS n FROM download_queue GROUP BY status ORDER BY n DESC")
    report["queue_failures"] = query(
        conn,
        "SELECT COALESCE(failure_class, '?') AS failure_class, "
        "substr(COALESCE(last_error, error_message, ''), 1, 160) AS error, COUNT(*) AS n "
        "FROM download_queue WHERE status = 'failed' GROUP BY 1, 2 ORDER BY n DESC LIMIT 25",
    )
    report["queue_recent"] = select_existing(
        conn,
        "download_queue",
        [
            "id", "track_id", "status", "service_name", "effective_service", "requested_quality",
            "effective_quality", "effective_format", "quality_decision", "quality_fallback_used",
            "provider_fallback_used", "failure_class", "last_error", "job_id", "resolved_account_id",
            "completed_at",
        ],
        "ORDER BY id DESC LIMIT 30",
    )
    report["download_jobs"] = select_existing(
        conn,
        "download_jobs",
        ["id", "kind", "status", "requested_count", "completed_count", "failed_count", "skipped_count",
         "error", "created_at", "completed_at"],
        "ORDER BY id DESC LIMIT 20",
    )
    report["sync_runs"] = select_existing(
        conn,
        "sync_runs",
        ["id", "account_id", "service_id", "mode", "status", "started_at", "finished_at",
         "reported_total", "imported_total", "error_count"],
        "ORDER BY id DESC LIMIT 20",
    )
    report["sync_errors"] = select_existing(
        conn, "sync_run_errors", ["run_id", "collection", "message", "created_at"], "ORDER BY id DESC LIMIT 30"
    )
    report["journal_open"] = query(
        conn,
        "SELECT operation_type, status, phase, COALESCE(error_taxonomy, '') AS error_taxonomy, COUNT(*) AS n "
        "FROM operation_journal GROUP BY 1, 2, 3, 4 ORDER BY n DESC LIMIT 25",
    )
    report["identity_reviews"] = query(
        conn, "SELECT status, reason, COUNT(*) AS n FROM track_identity_reviews GROUP BY 1, 2 ORDER BY n DESC"
    )
    report["album_anomalies"] = {
        "albums_with_3plus_artists": query(
            conn,
            "SELECT a.id, a.title, a.is_compilation, COUNT(DISTINCT aa.artist_id) AS artists, "
            "(SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) AS tracks "
            "FROM albums a JOIN album_artists aa ON aa.album_id = a.id "
            "GROUP BY a.id HAVING artists >= 3 ORDER BY artists DESC LIMIT 25",
        ),
        "empty_stubs": scalar(
            conn,
            "SELECT COUNT(*) FROM albums a WHERE COALESCE(a.is_stub, 0) = 1 "
            "AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id)",
        ),
        "same_title_same_artist_groups": query(
            conn,
            "SELECT LOWER(TRIM(a.title)) AS title, aa.artist_id, COUNT(DISTINCT a.id) AS rows_ "
            "FROM albums a JOIN album_artists aa ON aa.album_id = a.id AND aa.is_primary = 1 "
            "GROUP BY 1, 2 HAVING rows_ > 1 ORDER BY rows_ DESC LIMIT 25",
        ),
    }
    report["library_by_service"] = query(
        conn, "SELECT COALESCE(service, source_service, '?') AS service, item_type, COUNT(*) AS n "
        "FROM library_items GROUP BY 1, 2 ORDER BY n DESC",
    )
    conn.close()
    return report


def copy_db_redacted(db_path: Path, target: Path) -> dict[str, Any]:
    """Copia con la API de backup (lectura del origen) y anula secretos en la copia."""
    src = open_readonly(db_path)
    dst = sqlite3.connect(target)
    src.backup(dst)
    src.close()
    nulled: list[str] = []
    for table in tables(dst):
        for column in columns(dst, table):
            if SECRET_COLUMN.search(column):
                # NOT NULL/CHECK: se prueba NULL, luego vacío, luego 0.
                for blank in (None, "", 0):
                    try:
                        dst.execute(f'UPDATE "{table}" SET "{column}" = ? WHERE "{column}" IS NOT NULL', (blank,))
                        nulled.append(f"{table}.{column}")
                        break
                    except sqlite3.IntegrityError:
                        continue
            elif IDENTITY_COLUMN.match(column):
                dst.execute(
                    f'UPDATE "{table}" SET "{column}" = \'<masked:\' || "rowid" || \'>\' WHERE "{column}" IS NOT NULL'
                )
                nulled.append(f"{table}.{column} (masked)")
        # Tablas clave-valor (`settings`): el secreto vive en `value` y lo
        # delata `key`, no el nombre de la columna.
        if {"key", "value"} <= set(columns(dst, table)):
            for (key,) in dst.execute(f'SELECT "key" FROM "{table}" WHERE "value" IS NOT NULL').fetchall():
                if isinstance(key, str) and SECRET_COLUMN.search(key):
                    dst.execute(f'UPDATE "{table}" SET "value" = \'\' WHERE "key" = ?', (key,))
                    nulled.append(f"{table}.value[{key}]")
    dst.commit()
    dst.execute("VACUUM")
    dst.close()
    os.chmod(target, 0o600)
    return {"path": str(target), "redacted_columns": nulled}


# ── Medios ───────────────────────────────────────────────────────────────────

_LRC_LINE = re.compile(r"^\s*\[\d{1,3}:\d{2}(?:[.:]\d{1,3})?\]")
_LRC_WORD = re.compile(r"<\d{1,3}:\d{2}(?:[.:]\d{1,3})?>")
_CREDIT = re.compile(
    r"(?i)^\s*(?:\[[^\]]*\]\s*)?(lyrics by|written by|writer|composer|composed by|producer|produced by|"
    r"letra|compositor|作词|作曲|paroles|testo|songtext|\(c\)|©|lyricist)"
)


def classify_lyrics(text: str | None) -> dict[str, Any]:
    """Tipo de letra (palabra/línea/plana) y si arrastra créditos o intro."""
    if not text or not text.strip():
        return {"kind": "none"}
    lines = [line for line in text.splitlines() if line.strip()]
    if any(_LRC_WORD.search(line) for line in lines):
        kind = "word-synced"
    elif sum(1 for line in lines if _LRC_LINE.match(line)) >= max(1, len(lines) // 2):
        kind = "line-synced"
    else:
        kind = "plain"
    head = lines[:6]
    credits = [line.strip()[:80] for line in head if _CREDIT.match(line)]
    return {"kind": kind, "lines": len(lines), "credit_lines_at_top": credits}


def read_tags(path: Path) -> dict[str, Any]:
    try:
        import mutagen  # type: ignore
    except ImportError:
        return {"error": "mutagen no disponible (usa .venv/bin/python)"}
    try:
        audio = mutagen.File(path, easy=False)
    except Exception as exc:  # noqa: BLE001 - un fichero ilegible es un hallazgo, no un fallo
        return {"error": f"ilegible: {type(exc).__name__}"}
    if audio is None:
        return {"error": "formato no reconocido"}
    info = audio.info
    tags = {str(k).lower(): v for k, v in (audio.tags or {}).items()}
    names = set(tags)

    def has(tag: str) -> bool:
        aliases = {
            "title": ("title", "tit2", "\xa9nam"),
            "artist": ("artist", "tpe1", "\xa9art"),
            "album": ("album", "talb", "\xa9alb"),
            "albumartist": ("albumartist", "tpe2", "aart"),
            "tracknumber": ("tracknumber", "trck", "trkn"),
            "discnumber": ("discnumber", "tpos", "disk"),
            "date": ("date", "year", "tdrc", "\xa9day", "originaldate"),
            "isrc": ("isrc", "tsrc", "----:com.apple.itunes:isrc"),
            "musicbrainz_trackid": ("musicbrainz_trackid", "ufid:http://musicbrainz.org",
                                    "----:com.apple.itunes:musicbrainz track id"),
            "musicbrainz_albumid": ("musicbrainz_albumid", "txxx:musicbrainz album id",
                                    "----:com.apple.itunes:musicbrainz album id"),
        }.get(tag, (tag,))
        return any(alias in names for alias in aliases)

    embedded = None
    for key in ("lyrics", "unsyncedlyrics", "\xa9lyr"):
        if key in tags:
            value = tags[key]
            embedded = value[0] if isinstance(value, list) else str(value)
            break
    if embedded is None:
        for key, value in tags.items():
            if key.startswith("uslt") or key.startswith("sylt"):
                embedded = str(value)
                break
    pictures = bool(getattr(audio, "pictures", None)) or any(k.startswith("apic") or k == "covr" for k in names)
    return {
        "codec": type(audio).__name__,  # FLAC, MP4, MP3, OggOpus…
        "bits": getattr(info, "bits_per_sample", None) or getattr(info, "bits_per_raw_sample", None),
        "sample_rate": getattr(info, "sample_rate", None),
        "bitrate": getattr(info, "bitrate", None),
        "missing_tags": [t for t in REQUIRED_TAGS if not has(t)],
        "embedded_cover": pictures,
        "embedded_lyrics": classify_lyrics(embedded),
    }


def collect_media(media_dir: Path | None, since: dt.datetime, limit: int) -> dict[str, Any]:
    if not media_dir or not media_dir.is_dir():
        return {"error": f"carpeta de descargas no encontrada: {media_dir}"}
    found = []
    for path in media_dir.rglob("*"):
        if path.is_file() and path.suffix.lower() in AUDIO_EXTENSIONS:
            if dt.datetime.fromtimestamp(path.stat().st_mtime) >= since:
                found.append(path)
    found.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    rows = []
    for path in found[:limit]:
        entry: dict[str, Any] = {"file": str(path.relative_to(media_dir)), "ext": path.suffix.lower()}
        entry.update(read_tags(path))
        sidecars = {}
        for ext in (".lrc", ".ttml", ".txt"):
            sidecar = path.with_suffix(ext)
            if sidecar.exists():
                sidecars[ext] = classify_lyrics(sidecar.read_text(encoding="utf-8", errors="replace"))
        entry["sidecars"] = sidecars
        entry["folder_cover"] = any((path.parent / name).exists() for name in ("cover.jpg", "folder.jpg", "cover.png"))
        rows.append(entry)
    by_ext = Counter(r["ext"] for r in rows)
    missing = Counter(tag for r in rows for tag in r.get("missing_tags", []))
    lyric_kinds = Counter(
        (r.get("sidecars", {}).get(".lrc") or r.get("embedded_lyrics") or {"kind": "none"}).get("kind", "none")
        for r in rows
    )
    return {
        "media_dir": str(media_dir),
        "files_since": len(found),
        "analyzed": len(rows),
        "by_extension": dict(by_ext),
        "missing_tag_counts": dict(missing),
        "lyrics_kinds": dict(lyric_kinds),
        "files": rows,
    }


def media_dir_from_db(db_path: Path) -> Path | None:
    if not db_path.exists():
        return None
    try:
        conn = open_readonly(db_path)
        for key in ("dl_download_path", "download_path", "download_dir"):
            value = scalar(conn, "SELECT value FROM settings WHERE key = ?", (key,))
            if isinstance(value, str) and value and not value.startswith("error"):
                conn.close()
                return Path(value).expanduser()
        conn.close()
    except sqlite3.Error:
        return None
    return None


# ── Informe ──────────────────────────────────────────────────────────────────


def write_reports(out: Path, env: dict, logs: dict, db: dict, media: dict, problem: str, db_copy: dict | None) -> None:
    (out / "environment.md").write_text(
        "# Entorno\n\n" + "\n".join(f"- **{k}**: {redact(str(v))}" for k, v in env.items()) + "\n",
        encoding="utf-8",
    )

    log_md = ["# Logs\n", "## Ficheros\n", md_table(logs["files"]), "## WARN/ERROR agrupados\n"]
    log_md.append(md_table([{"n": p["count"], "message": p["message"], "example": p["example"]} for p in logs["problems"]]))
    (out / "logs.md").write_text("\n".join(log_md), encoding="utf-8")

    db_md = ["# Base de datos (solo lectura)\n"]
    if "error" in db:
        db_md.append(db["error"])
    else:
        db_md.append(f"- ruta: `{db['path']}` ({db['size_mb']} MB) · quick_check: {db['integrity']}\n")
        for key in ("last_migration", "accounts", "queue_by_status", "queue_failures", "queue_recent",
                    "download_jobs", "sync_runs", "sync_errors", "journal_open", "identity_reviews",
                    "library_by_service", "settings_paths"):
            db_md.append(f"## {key}\n")
            db_md.append(md_table(db.get(key) or []))
        db_md.append("## album_anomalies\n")
        anomalies = db.get("album_anomalies", {})
        db_md.append(f"- stubs vacíos: {anomalies.get('empty_stubs')}\n")
        db_md.append("### álbumes con 3+ artistas\n" + md_table(anomalies.get("albums_with_3plus_artists") or []))
        db_md.append("### título+artista repetidos\n" + md_table(anomalies.get("same_title_same_artist_groups") or []))
        nonzero = {k: v for k, v in db["counts"].items() if v}
        db_md.append("## recuentos (tablas no vacías)\n" + md_table([{"table": k, "rows": v} for k, v in nonzero.items()]))
    (out / "db.md").write_text("\n".join(db_md), encoding="utf-8")
    (out / "db.json").write_text(
        json.dumps(redact_deep(db), indent=1, default=str, ensure_ascii=False), encoding="utf-8"
    )

    media_md = ["# Medios descargados\n"]
    if "error" in media:
        media_md.append(media["error"])
    else:
        media_md.append(
            f"- carpeta: `{media['media_dir']}` · ficheros en ventana: {media['files_since']} · analizados: {media['analyzed']}\n"
            f"- extensiones: {media['by_extension']}\n- tags ausentes: {media['missing_tag_counts']}\n"
            f"- tipo de letra (sidecar .lrc, si no embebida): {media['lyrics_kinds']}\n"
        )
        flat = []
        for row in media["files"]:
            flat.append({
                "file": row["file"], "codec": row.get("codec"), "bits": row.get("bits"),
                "rate": row.get("sample_rate"), "missing": ",".join(row.get("missing_tags", [])),
                "cover": row.get("embedded_cover"),
                "lyr_emb": (row.get("embedded_lyrics") or {}).get("kind"),
                "lrc": (row.get("sidecars", {}).get(".lrc") or {}).get("kind", "-"),
                "credits": "; ".join((row.get("sidecars", {}).get(".lrc") or row.get("embedded_lyrics") or {})
                                      .get("credit_lines_at_top", []))[:80],
                "error": row.get("error", ""),
            })
        media_md.append(md_table(flat))
    (out / "media.md").write_text("\n".join(media_md), encoding="utf-8")
    (out / "media.json").write_text(
        json.dumps(redact_deep(media), indent=1, default=str, ensure_ascii=False), encoding="utf-8"
    )

    headline = []
    if logs["problems"]:
        headline.append(f"- {len(logs['problems'])} mensajes WARN/ERROR distintos; el más frecuente: "
                        f"`{logs['problems'][0]['message'][:120]}` ×{logs['problems'][0]['count']}")
    if isinstance(db.get("queue_by_status"), list):
        headline.append("- cola: " + ", ".join(f"{r.get('status')}={r.get('n')}" for r in db["queue_by_status"]))
    if isinstance(db.get("album_anomalies"), dict):
        many = db["album_anomalies"].get("albums_with_3plus_artists") or []
        headline.append(f"- álbumes con 3+ artistas: {len(many)}; stubs vacíos: {db['album_anomalies'].get('empty_stubs')}")
    if "by_extension" in media:
        headline.append(f"- descargas recientes: {media['by_extension']}; tags ausentes: {media['missing_tag_counts']}")
    summary = [
        f"# Instantánea de diagnóstico · {dt.datetime.now():%Y-%m-%d %H:%M}\n",
        f"**Problema reportado:** {redact(problem) if problem else '_(no indicado)_'}\n",
        "Datos redactados y de solo lectura. No versionar ni publicar sin revisar.\n",
        "## Titulares\n", "\n".join(headline) + "\n",
        "## Ficheros\n",
        "- `environment.md` — sistema, sesión, GPU, WebKitGTK, commit\n"
        "- `logs.md` + `logs/` — WARN/ERROR agrupados y colas redactadas de cada log\n"
        "- `db.md` / `db.json` — cuentas sin credenciales, cola, jobs, sync, journal, revisiones, anomalías\n"
        "- `media.md` / `media.json` — tags, portada, letras (palabra/línea/plana) y créditos de las descargas\n",
    ]
    if db_copy:
        summary.append(f"- `{Path(db_copy['path']).name}` — copia de la BD con {len(db_copy['redacted_columns'])} columnas anuladas o enmascaradas\n")
    summary.append("\nMapa síntoma → código: `docs/agents/debug.md` en el repo.\n")
    (out / "SUMMARY.md").write_text("\n".join(summary), encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--problem", default="", help="descripción del fallo (queda en SUMMARY.md)")
    parser.add_argument("--data-dir", type=Path, default=DEFAULT_DATA_DIR)
    parser.add_argument("--log-dir", type=Path, action="append", default=None,
                        help="carpeta extra de logs (repetible); por defecto los logs de la app y las capturas manuales")
    parser.add_argument("--media-dir", type=Path, default=None, help="por defecto, la carpeta de descargas de la BD")
    parser.add_argument("--since", default="3d", help="ventana de logs y medios: 3d, 12h, 90m o fecha ISO")
    parser.add_argument("--max-log-lines", type=int, default=4000)
    parser.add_argument("--media-limit", type=int, default=400)
    parser.add_argument("--copy-db", action="store_true", help="añade una copia redactada de la BD")
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args(argv)

    since = parse_since(args.since)
    out = args.out or DEFAULT_OUT_ROOT / dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    out.mkdir(parents=True, exist_ok=True)
    os.chmod(out, 0o700)

    db_path = args.data_dir / "syncify.db"
    log_dirs = list(DEFAULT_LOG_DIRS) if args.log_dir is None else list(args.log_dir)
    if args.log_dir is not None and (args.data_dir / "logs") not in log_dirs:
        log_dirs.append(args.data_dir / "logs")

    env = collect_environment()
    logs = collect_logs(log_dirs, since, out, args.max_log_lines)
    db = collect_db(db_path)
    media = collect_media(args.media_dir or media_dir_from_db(db_path), since, args.media_limit)
    db_copy = copy_db_redacted(db_path, out / "syncify-redacted.db") if args.copy_db and db_path.exists() else None
    write_reports(out, env, logs, db, media, args.problem, db_copy)
    print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
