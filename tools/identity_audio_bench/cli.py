"""CLI del banco de identidad de audio.

Ejemplos::

    python -m identity_audio_bench measure a.flac b.m4a --decide
    python -m identity_audio_bench measure a.flac b.m4a --out par.jsonl
    python -m identity_audio_bench pairs --manifest pares.json --out medidas.jsonl \\
        --blind-dir ciego/ --decide
    python -m identity_audio_bench decide medidas.jsonl
    python -m identity_audio_bench freeze --write
    python -m identity_audio_bench freeze --check
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import sys
from pathlib import Path

from . import SCHEMA
from . import blind, freeze, measure, protocol


def _read_records(path: Path) -> list[dict]:
    text = path.read_text(encoding="utf-8").strip()
    if not text:
        return []
    if text.startswith("["):
        return json.loads(text)
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def _write_records(records: list[dict], path: Path | None) -> None:
    lines = [json.dumps(record, ensure_ascii=False, sort_keys=True) for record in records]
    if path is None:
        for line in lines:
            print(line)
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + ("\n" if lines else ""), encoding="utf-8")


def _attach_decision(record: dict) -> dict:
    enriched = dict(record)
    enriched["decision"] = protocol.decide(record.get("measures") or {})
    return enriched


def _load_manifest(path: Path) -> list[tuple[str, str]]:
    payload = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(payload, list):
        raise ValueError("manifest_must_be_a_list")
    pairs = []
    for index, item in enumerate(payload):
        if isinstance(item, dict):
            left, right = item.get("a"), item.get("b")
        elif isinstance(item, (list, tuple)) and len(item) == 2:
            left, right = item
        else:
            raise ValueError(f"manifest_item_{index}_invalid")
        if not isinstance(left, str) or not isinstance(right, str):
            raise ValueError(f"manifest_item_{index}_invalid")
        pairs.append((left, right))
    return pairs


def _summarize(records: list[dict]) -> dict:
    verdicts = {"S": 0, "N": 0, "?": 0}
    for record in records:
        verdict = (record.get("decision") or {}).get("verdict")
        if verdict in verdicts:
            verdicts[verdict] += 1
    return verdicts


def command_measure(arguments: argparse.Namespace) -> int:
    record = measure.measure_pair(arguments.a, arguments.b)
    if arguments.decide:
        record = _attach_decision(record)
    if arguments.out:
        _write_records([record], Path(arguments.out))
        print(f"par {record['pair_id']}: medidas escritas", file=sys.stderr)
    else:
        print(json.dumps(record, ensure_ascii=False, sort_keys=True, indent=1))
    if arguments.blind_dir:
        written = blind.write_blind_files([record], arguments.blind_dir, arguments.salt)
        print(f"ciego: {len(written)} fichero(s) en {arguments.blind_dir}", file=sys.stderr)
    return 0


def command_pairs(arguments: argparse.Namespace) -> int:
    pairs = _load_manifest(Path(arguments.manifest))
    records = []
    for index, (left, right) in enumerate(pairs, 1):
        record = measure.measure_pair(left, right)
        if arguments.decide:
            record = _attach_decision(record)
        records.append(record)
        print(f"{index}/{len(pairs)} par {record['pair_id']} medido", file=sys.stderr)
    _write_records(records, Path(arguments.out) if arguments.out else None)
    if arguments.blind_dir:
        written = blind.write_blind_files(records, arguments.blind_dir, arguments.salt)
        print(f"ciego: {len(written)} fichero(s) en {arguments.blind_dir}", file=sys.stderr)
    if arguments.decide:
        print(f"veredictos: {_summarize(records)}", file=sys.stderr)
    return 0


def command_decide(arguments: argparse.Namespace) -> int:
    records = _read_records(Path(arguments.input))
    decided = [_attach_decision(record) for record in records]
    _write_records(decided, Path(arguments.out) if arguments.out else None)
    if arguments.out:
        print(f"veredictos: {_summarize(decided)}", file=sys.stderr)
    return 0


def command_freeze(arguments: argparse.Namespace) -> int:
    root = freeze.repo_root(Path.cwd())
    if arguments.check:
        problems = freeze.verify(root)
        if problems:
            for problem in problems:
                print(problem, file=sys.stderr)
            return 1
        print(f"congelado: {len(freeze.manifest_paths(root))} fichero(s) verificados")
        return 0
    date = arguments.date or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d")
    target = root / freeze.FREEZE_REL
    target.write_text(freeze.render(root, date), encoding="utf-8")
    print(f"escrito {freeze.FREEZE_REL}: {len(freeze.manifest_paths(root))} fichero(s)")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="identity_audio_bench",
        description="Medidas objetivas de identidad de audio entre dos ficheros.",
    )
    parser.add_argument("--version", action="version", version=f"%(prog)s 1.0.0 ({SCHEMA})")
    subparsers = parser.add_subparsers(dest="command", required=True)

    single = subparsers.add_parser("measure", help="mide un par A/B")
    single.add_argument("a")
    single.add_argument("b")
    single.add_argument("--out", help="JSONL de salida (por defecto, stdout)")
    single.add_argument("--decide", action="store_true", help="aplica la regla pre-registrada")
    single.add_argument("--blind-dir", help="escribe el fichero ciego del par en este directorio")
    single.add_argument("--salt", default=blind.DEFAULT_BLIND_SALT, help="salt de dominio del id ciego")
    single.set_defaults(handler=command_measure)

    batch = subparsers.add_parser("pairs", help="mide una lista de pares desde un manifiesto")
    batch.add_argument("--manifest", required=True, help='JSON: [{"a": "...", "b": "..."}, ...]')
    batch.add_argument("--out", help="JSONL de salida (por defecto, stdout)")
    batch.add_argument("--decide", action="store_true", help="aplica la regla pre-registrada")
    batch.add_argument("--blind-dir", help="escribe un fichero ciego por par")
    batch.add_argument("--salt", default=blind.DEFAULT_BLIND_SALT, help="salt de dominio del id ciego")
    batch.set_defaults(handler=command_pairs)

    decide = subparsers.add_parser("decide", help="aplica la regla a medidas ya calculadas")
    decide.add_argument("input")
    decide.add_argument("--out", help="JSONL de salida (por defecto, stdout)")
    decide.set_defaults(handler=command_decide)

    frozen = subparsers.add_parser("freeze", help="escribe o verifica los hashes congelados")
    frozen.add_argument("--write", action="store_true", help="reescribe el manifiesto (versión nueva)")
    frozen.add_argument("--check", action="store_true", help="verifica sin escribir")
    frozen.add_argument("--date", help="fecha YYYY-MM-DD para la cabecera")
    frozen.set_defaults(handler=command_freeze)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    arguments = parser.parse_args(argv)
    if arguments.command == "freeze" and not arguments.check:
        arguments.write = True
    try:
        return arguments.handler(arguments)
    except (OSError, ValueError, KeyError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
