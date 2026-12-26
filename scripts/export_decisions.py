#!/usr/bin/env python3
"""Exporta a JSONL las decisiones humanas resueltas de Syncify (solo lectura).

Una línea por decisión, con ``store``, ``family``, ``subject_id``,
``decision``, ``polarity`` (positive/negative/neutral), ``recorded_at`` y
``payload``. Lo pendiente, lo cerrado por el sistema (``superseded``) y las
muestras sin etiqueta no salen. ``decision_log`` repite, como ejemplo
congelado, decisiones que también están en su cola: quien consuma el fichero
filtra por ``store``.

La BD se abre siempre en solo lectura (``mode=ro`` + ``query_only``). Abrir
así una BD en WAL sin fichero ``-wal`` crearía ``-wal``/``-shm``; en ese caso,
y solo en ese (no hay nada sin volcar), se añade ``immutable=1``. Con ``-wal``
presente se usa ``mode=ro`` a secas para leer lo no volcado; si falta el
``-shm`` y el directorio no admite escrituras, SQLite no puede abrirla.

El fichero lleva títulos y artistas de la biblioteca: se escribe 0600, y no se
versiona ni se comparte.

Uso: ``tools/export-decisions.sh [--db PATH] [--out-dir DIR | --out FILE]``.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import sqlite3
import sys
import tempfile
import urllib.parse
from pathlib import Path
from typing import Any, Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))
from debug_snapshot import DEFAULT_DATA_DIR  # noqa: E402

DEFAULT_DB = DEFAULT_DATA_DIR / "syncify.db"
DEFAULT_OUT_DIR = Path.home() / ".local/state/syncify-decisions"

# Rutas locales y la respuesta cruda del proveedor no son evidencia de la decisión.
OMITTED_COLUMNS = {"download_result", "quarantined_path", "destination_path"}
JSON_COLUMNS = {"shown", "evidence_json"}

LOG_POLARITY = {
    ("identity", "resolved_merged"): "positive",
    ("identity", "resolved_separate"): "negative",
    ("metadata", "resolved_provider"): "positive",
    ("metadata", "resolved_local"): "negative",
    ("download", "kept"): "positive",
    ("download", "rejected"): "negative",
    ("playlist_duplicate", "merged"): "positive",
    ("playlist_duplicate", "dismissed"): "negative",
    ("track_duplicate", "merged"): "positive",
    ("track_duplicate", "dismissed"): "negative",
    ("signal", "accepted"): "positive",
    ("signal", "dismissed"): "negative",
}

Row = dict[str, Any]


def by_status(positive: str, negative: str) -> Callable[[Row], tuple[str, str]]:
    def decide(row: Row) -> tuple[str, str]:
        status = row["status"]
        return status, {positive: "positive", negative: "negative"}.get(status, "neutral")

    return decide


def flag(column: str, yes: str, no: str) -> Callable[[Row], tuple[str, str]]:
    return lambda row: (yes, "positive") if row[column] else (no, "negative")


# (almacén, familia, filtro de resueltas, sujeto, decisión+polaridad, fecha)
STORES: tuple[tuple[str, str, str, str, Callable[[Row], tuple[str, str]], Callable[[Row], Any]], ...] = (
    ("track_identity_reviews", "identity", "status <> 'pending'", "id",
     by_status("resolved_merged", "resolved_separate"), lambda r: r.get("resolved_at")),
    ("metadata_reviews", "metadata", "status <> 'pending'", "track_id",
     by_status("resolved_provider", "resolved_local"), lambda r: r.get("resolved_at")),
    ("download_reviews", "download", "status IN ('kept', 'rejected')", "track_id",
     by_status("kept", "rejected"), lambda r: r.get("resolved_at")),
    ("playlist_duplicate_reviews", "playlist_duplicate", "status IN ('merged', 'dismissed')", "playlist_low_id",
     by_status("merged", "dismissed"), lambda r: r.get("decided_at")),
    ("playlist_conflict_reviews", "playlist_conflict", "status <> 'needs_review'", "playlist_id",
     by_status("resolved_provider", "resolved_local"), lambda r: r.get("resolved_at")),
    ("library_signal_decisions", "signal", "1", "track_id",
     lambda r: (r["decision"], "positive" if r["decision"] == "accepted" else "negative"),
     lambda r: r.get("decided_at")),
    ("track_merges", "track_duplicate", "1", "target_track_id",
     lambda r: ("merged", "positive") if r["status"] == "applied" else ("undone", "negative"),
     lambda r: r.get("undone_at") or r.get("created_at")),
    ("track_duplicate_dismissals", "track_duplicate", "1", "track_id",
     lambda r: ("dismissed", "negative") if r["undone_at"] is None else ("undone", "neutral"),
     lambda r: r.get("undone_at") or r.get("created_at")),
    ("migration_review_decisions", "migration_match", "1", "source_external_id",
     lambda r: (r["action"], "positive" if r["action"] == "match" else "negative"),
     lambda r: r.get("updated_at")),
    ("favorite_local_overrides", "favorite", "1", "entity_id",
     flag("is_favorite", "favorite", "not_favorite"), lambda r: r.get("updated_at")),
    ("lyrics_deletion_marks", "lyrics_deletion", "1", "track_id",
     lambda r: ("deleted", "negative"), lambda r: None),
)


def open_readonly(db_path: Path) -> sqlite3.Connection:
    resolved = db_path.resolve()
    uri = f"file:{urllib.parse.quote(str(resolved))}?mode=ro"
    with resolved.open("rb") as handle:
        header = handle.read(20)
    wal_format = len(header) == 20 and header[18] == 2
    if wal_format and not Path(f"{resolved}-wal").exists():
        uri += "&immutable=1"
    conn = sqlite3.connect(uri, uri=True, timeout=5, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA query_only = 1")
    return conn


def clean(row: Row) -> Row:
    out: Row = {}
    for key, value in row.items():
        if key in OMITTED_COLUMNS:
            continue
        if key in JSON_COLUMNS and isinstance(value, str):
            try:
                value = json.loads(value)
            except ValueError:
                pass
        elif isinstance(value, bytes):
            value = value.hex()
        out[key] = value
    return out


def record(store: str, family: str, subject: Any, decision: str, polarity: str, at: Any, payload: Row) -> Row:
    return {
        "store": store,
        "family": family,
        "subject_id": subject,
        "decision": decision,
        "polarity": polarity,
        "recorded_at": at,
        "payload": payload,
    }


def collect(conn: sqlite3.Connection) -> tuple[list[Row], dict[str, int], list[str]]:
    existing = {row[0] for row in conn.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    records: list[Row] = []
    counts: dict[str, int] = {}
    missing: list[str] = []
    conn.execute("BEGIN")  # una sola foto para todos los almacenes
    for store, family, where, subject, decide, at in STORES:
        if store not in existing:
            missing.append(store)
            continue
        rows = [dict(r) for r in conn.execute(f"SELECT * FROM {store} WHERE {where} ORDER BY rowid")]
        for row in rows:
            payload = clean(row)
            if store == "track_identity_reviews" and "track_identity_review_candidates" in existing:
                payload["candidates"] = [
                    clean(dict(c))
                    for c in conn.execute(
                        "SELECT * FROM track_identity_review_candidates WHERE review_id = ? ORDER BY track_id",
                        (row["id"],),
                    )
                ]
            decision, polarity = decide(row)
            name = f"signal:{row['code']}" if family == "signal" else family
            records.append(record(store, name, row[subject], decision, polarity, at(row), payload))
        counts[store] = len(rows)
    if "decision_log" in existing:
        rows = conn.execute("SELECT * FROM decision_log WHERE decision IS NOT NULL ORDER BY id").fetchall()
        for raw in rows:
            row = dict(raw)
            kind = "signal" if row["family"].startswith("signal:") else row["family"]
            records.append(
                record(
                    "decision_log",
                    row["family"],
                    row["subject_id"],
                    row["decision"],
                    LOG_POLARITY.get((kind, row["decision"]), "neutral"),
                    row["recorded_at"],
                    clean(row),
                )
            )
        counts["decision_log"] = len(rows)
    else:
        missing.append("decision_log")
    conn.execute("COMMIT")
    return records, counts, missing


def write_private(path: Path, records: list[Row]) -> None:
    """Escribe el JSONL con 0600 y lo coloca de una vez."""
    if not path.parent.exists():
        path.parent.mkdir(parents=True, mode=0o700)
        path.parent.chmod(0o700)
    handle, temporary = tempfile.mkstemp(dir=path.parent, prefix=".decisions-")  # nace 0600
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as out:
            for item in records:
                out.write(json.dumps(item, ensure_ascii=False) + "\n")
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--db", type=Path, default=DEFAULT_DB, help="BD de Syncify")
    target = parser.add_mutually_exclusive_group()
    target.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    target.add_argument("--out", type=Path, default=None, help="fichero de salida explícito")
    args = parser.parse_args(argv)

    if not args.db.is_file():
        print(f"export-decisions: no existe la BD {args.db}", file=sys.stderr)
        return 1
    out = args.out or args.out_dir / f"decisions-{dt.datetime.now():%Y%m%d-%H%M%S}.jsonl"
    protected = [args.db, Path(f"{args.db}-wal"), Path(f"{args.db}-shm")]
    if out.resolve() in [p.resolve() for p in protected] or (out.exists() and os.path.samefile(out, args.db)):
        print("export-decisions: la salida no puede ser la BD", file=sys.stderr)
        return 1
    try:
        conn = open_readonly(args.db)
        try:
            records, counts, missing = collect(conn)
        finally:
            conn.close()
    except sqlite3.Error as error:
        print(f"export-decisions: no se pudo leer la BD en solo lectura: {error}", file=sys.stderr)
        return 1
    write_private(out, records)
    summary = {"output": str(out), "total": len(records), "stores": counts, "missing_tables": missing}
    print(json.dumps(summary, ensure_ascii=False), file=sys.stderr)
    print(out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
