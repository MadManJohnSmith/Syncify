#!/usr/bin/env python3
"""
Fingerprint Bridge - CLI interface for audio fingerprinting via AcoustID.

Usage:
    python fingerprint_bridge.py identify <audio_file>
    python fingerprint_bridge.py fingerprint <audio_file>
    python fingerprint_bridge.py duplicates <dir_or_file> [<dir_or_file>...]
    python fingerprint_bridge.py check  # Check if fpcalc is available

Returns JSON:
    {"success": true/false, "data": {...}, "error": "..."}

Requirements:
    - fpcalc binary (from Chromaprint) in PATH or ./bin/
    - pyacoustid package
"""

import argparse
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import sys
import time
import traceback
from typing import Any, TextIO

# Add local services to path (S43: relocated from adjacent_tools/Syncify-test)
SCRIPTS_DIR = Path(__file__).parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.bridge_protocol import (  # noqa: E402
    BridgeFailure,
    _force_utf8_stdio,
    inject_venv_site_packages,
    load_dev_env,
    run,
    write_ndjson_line,
)

inject_venv_site_packages(REPO_ROOT)
load_dev_env(REPO_ROOT)


def check_availability():
    """Check if fpcalc is available."""
    from services.acoustid_matcher import AcoustIDMatcher
    
    matcher = AcoustIDMatcher(verbose=True)
    available = matcher.is_available()
    
    return {
        "available": available,
        "fpcalc_path": str(matcher.fpcalc_path) if matcher.fpcalc_path else None,
    }


def get_fingerprint(audio_path: str):
    """Generate fingerprint for an audio file."""
    from services.acoustid_matcher import AcoustIDMatcher
    
    path = Path(audio_path).resolve()
    if not path.exists():
        raise BridgeFailure(f"File not found: {audio_path}")
    
    api_key = os.getenv("ACOUSTID_API_KEY")
    matcher = AcoustIDMatcher(api_key=api_key, verbose=True)
    
    if not matcher.is_available():
        raise BridgeFailure("fpcalc not found. Install Chromaprint.")
    
    try:
        result = matcher.get_fingerprint(path)

        if result:
            duration, fingerprint = result
            import hashlib
            h = hashlib.md5(fingerprint.encode("utf-8")).hexdigest()
            derived_id = f"{h[0:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:32]}"
            return {
                "duration": duration,
                "fingerprint": fingerprint,
                # TASK-75 contract keys: stable AcoustID (UUID-shaped MD5 of the
                # fingerprint) + the raw Chromaprint fingerprint under its canonical name.
                "acoustid_id": derived_id,
                "acoustid_fingerprint": fingerprint,
                "file": str(path.absolute()),
            }
        else:
            raise BridgeFailure("Failed to generate fingerprint")
            
    except Exception as e:
        raise BridgeFailure(str(e))


BATCH_MIN_WORKERS = 2
BATCH_MAX_WORKERS = 4
# AcoustID web service enforces a 3 requests/second rate limit per API key.
ACOUSTID_MAX_REQUESTS_PER_SECOND = 3.0
ACOUSTID_DEFAULT_MIN_REQUEST_INTERVAL = 1.0 / ACOUSTID_MAX_REQUESTS_PER_SECOND


def _format_matches(results: list[Any], path: Path, duration: int) -> dict[str, Any]:
    """Serialize top-5 AcoustID matches using the canonical bridge contract."""
    matches = []
    for r in results[:5]:  # Top 5 matches
        matches.append({
            "acoustid": r.acoustid,
            "score": r.score,
            "recording_id": r.recording_id,
            "title": r.title,
            "artist": r.artist,
            # TASK-75 contract keys: AcoustID identifier and the matched
            # artist's MusicBrainz MBID (feeds MUSICBRAINZ_ARTISTID tagging).
            "acoustid_id": r.acoustid or None,
            "musicbrainz_artistid": r.artist_mbid,
            "album": r.album,
            "duration": r.duration,
        })

    return {
        "matches": matches,
        "file": str(path.absolute()),
        "duration": duration,
    }


def identify_track(audio_path: str):
    """Identify a track using audio fingerprint."""
    from services.acoustid_matcher import AcoustIDMatcher
    
    path = Path(audio_path).resolve()
    if not path.exists():
        raise BridgeFailure(f"File not found: {audio_path}")
    
    api_key = os.getenv("ACOUSTID_API_KEY")
    matcher = AcoustIDMatcher(api_key=api_key, verbose=True)
    
    if not matcher.is_available():
        raise BridgeFailure("fpcalc not found. Install Chromaprint.")
    
    try:
        # Fingerprint first, then look the fingerprint up: identify_with_fingerprint()
        # is the only lookup that returns real AcoustID ids and artist MBIDs.
        fingerprint = matcher.get_fingerprint(path)

        if fingerprint is None:
            raise BridgeFailure("Failed to generate fingerprint")

        duration, fingerprint_data = fingerprint
        results = matcher.identify_with_fingerprint(duration, fingerprint_data)

        if results:
            return _format_matches(results, path, duration)
        else:
            raise BridgeFailure("No matches found")
            
    except Exception as e:
        raise BridgeFailure(str(e))
    finally:
        if hasattr(matcher, "close"):
            matcher.close()


def _fingerprint_file(matcher: Any, audio_path: str) -> tuple[Path, tuple[int, str] | None, str | None]:
    """Compute a local Chromaprint fingerprint for a single file path."""
    path = Path(audio_path).resolve()
    if not path.exists():
        return path, None, f"File not found: {audio_path}"
    try:
        fingerprint = matcher.get_fingerprint(path)
    except Exception as exc:
        return path, None, str(exc)
    if fingerprint is None:
        return path, None, "Failed to generate fingerprint"
    return path, fingerprint, None


def identify_batch_stream(
    input_stream: TextIO,
    output_stream: TextIO,
    *,
    api_key: str | None = None,
    max_workers: int = BATCH_MAX_WORKERS,
    min_request_interval: float | None = None,
) -> None:
    """Read NDJSON track records from input_stream and stream flushed NDJSON results.

    Initializes AcoustIDMatcher once, validates ACOUSTID_API_KEY and fpcalc once,
    runs local fpcalc fingerprinting across a bounded ThreadPoolExecutor (2-4 workers),
    and paces AcoustID web API lookups to at most 3 requests/second on a single
    pooled requests.Session.
    """
    from services.acoustid_matcher import (
        ACOUSTID_API_KEY_MISSING_MESSAGE,
        AcoustIDMatcher,
    )

    resolved_api_key = api_key if api_key is not None else os.getenv("ACOUSTID_API_KEY")
    if isinstance(resolved_api_key, str):
        resolved_api_key = resolved_api_key.strip() or None

    if min_request_interval is None:
        env_interval = os.getenv("ACOUSTID_MIN_REQUEST_INTERVAL")
        if env_interval is not None:
            try:
                min_request_interval = max(0.0, float(env_interval))
            except ValueError:
                min_request_interval = ACOUSTID_DEFAULT_MIN_REQUEST_INTERVAL
        else:
            min_request_interval = ACOUSTID_DEFAULT_MIN_REQUEST_INTERVAL

    bounded_workers = max(BATCH_MIN_WORKERS, min(BATCH_MAX_WORKERS, int(max_workers)))

    matcher = AcoustIDMatcher(api_key=resolved_api_key, verbose=True)
    try:
        startup_error: str | None = None
        if not resolved_api_key:
            startup_error = ACOUSTID_API_KEY_MISSING_MESSAGE
        elif not matcher.is_available():
            startup_error = "fpcalc not found. Install Chromaprint."

        pending_items: list[tuple[Any, str]] = []

        while True:
            raw_line = input_stream.readline()
            if not raw_line:
                break
            line = raw_line.strip()
            if not line:
                continue

            try:
                item = json.loads(line)
                if not isinstance(item, dict):
                    raise ValueError("Batch item must be a JSON object")
            except Exception as exc:
                write_ndjson_line(
                    output_stream,
                    {
                        "index": None,
                        "success": False,
                        "data": None,
                        "error": f"Invalid JSON input: {exc}",
                    },
                )
                continue

            index = item.get("index")

            if startup_error is not None:
                write_ndjson_line(
                    output_stream,
                    {
                        "index": index,
                        "success": False,
                        "data": None,
                        "error": startup_error,
                    },
                )
                continue

            file_path_raw = item.get("file_path")
            file_path = str(file_path_raw).strip() if file_path_raw is not None else ""
            if not file_path:
                write_ndjson_line(
                    output_stream,
                    {
                        "index": index,
                        "success": False,
                        "data": None,
                        "error": "Missing file_path",
                    },
                )
                continue

            pending_items.append((index, file_path))

        if startup_error is not None or not pending_items:
            return

        last_request_ts: float | None = None

        with ThreadPoolExecutor(max_workers=bounded_workers) as executor:
            future_to_index = {
                executor.submit(_fingerprint_file, matcher, file_path): index
                for index, file_path in pending_items
            }

            for future in as_completed(future_to_index):
                index = future_to_index[future]
                try:
                    path, fingerprint, fp_error = future.result()
                except Exception as exc:
                    write_ndjson_line(
                        output_stream,
                        {
                            "index": index,
                            "success": False,
                            "data": None,
                            "error": str(exc),
                        },
                    )
                    continue

                if fp_error is not None or fingerprint is None:
                    write_ndjson_line(
                        output_stream,
                        {
                            "index": index,
                            "success": False,
                            "data": None,
                            "error": fp_error or "Failed to generate fingerprint",
                        },
                    )
                    continue

                duration, fingerprint_data = fingerprint

                if min_request_interval > 0 and last_request_ts is not None:
                    elapsed = time.monotonic() - last_request_ts
                    remaining = min_request_interval - elapsed
                    if remaining > 0:
                        time.sleep(remaining)
                last_request_ts = time.monotonic()

                try:
                    results = matcher.identify_with_fingerprint(duration, fingerprint_data)
                    if results:
                        write_ndjson_line(
                            output_stream,
                            {
                                "index": index,
                                "success": True,
                                "data": _format_matches(results, path, duration),
                                "error": None,
                            },
                        )
                    else:
                        write_ndjson_line(
                            output_stream,
                            {
                                "index": index,
                                "success": False,
                                "data": None,
                                "error": "No matches found",
                            },
                        )
                except Exception as exc:
                    write_ndjson_line(
                        output_stream,
                        {
                            "index": index,
                            "success": False,
                            "data": None,
                            "error": str(exc),
                        },
                    )
    finally:
        if hasattr(matcher, "close"):
            matcher.close()


def run_identify_batch(
    input_stream: TextIO | None = None,
    output_stream: TextIO | None = None,
) -> int:
    """Run the streaming identify-batch subcommand."""
    for stream in (sys.stdin, sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")  # type: ignore[union-attr]
        except (AttributeError, ValueError):
            pass

    identify_batch_stream(
        input_stream if input_stream is not None else sys.stdin,
        output_stream if output_stream is not None else sys.stdout,
    )
    return 0


DUPLICATE_AUDIO_EXTENSIONS = frozenset({
    ".mp3",
    ".flac",
    ".m4a",
    ".wav",
    ".ogg",
    ".aac",
    ".wma",
})
DUPLICATES_DISCOVERY_PROGRESS_INTERVAL = 500
DUPLICATES_PROGRESS_MIN_INTERVAL_SECONDS = 0.1


def collect_audio_files(
    paths: list[str],
    *,
    emit_frame: Callable[[dict[str, Any]], None] | None = None,
) -> list[Path]:
    """Discover supported audio files in a single-pass iterative os.scandir walk.

    Matches all supported extensions case-insensitively and avoids following
    directory symlinks to prevent symlink cycles.
    """
    audio_files: list[Path] = []

    for path_str in paths:
        path = Path(path_str).resolve()
        if path.is_file():
            if path.suffix.lower() in DUPLICATE_AUDIO_EXTENSIONS:
                audio_files.append(path)
        elif path.is_dir():
            pending: list[Path] = [path]
            while pending:
                current_dir = pending.pop()
                try:
                    with os.scandir(current_dir) as entries:
                        for entry in entries:
                            try:
                                is_dir = entry.is_dir(follow_symlinks=False)
                            except OSError:
                                continue
                            if is_dir:
                                pending.append(Path(entry.path))
                                continue

                            _, ext = os.path.splitext(entry.name)
                            if ext.lower() not in DUPLICATE_AUDIO_EXTENSIONS:
                                continue

                            try:
                                if not entry.is_file():
                                    continue
                            except OSError:
                                continue

                            audio_files.append(Path(entry.path))
                            if (
                                emit_frame is not None
                                and len(audio_files) % DUPLICATES_DISCOVERY_PROGRESS_INTERVAL == 0
                            ):
                                emit_frame(
                                    {
                                        "type": "progress",
                                        "current": 0,
                                        "total": len(audio_files),
                                        "message": f"Discovering audio files ({len(audio_files)} found)...",
                                    }
                                )
                except OSError:
                    continue

    return audio_files


def find_duplicates(
    paths: list[str],
    *,
    emit_frame: Callable[[dict[str, Any]], None] | None = None,
    max_workers: int | None = None,
    progress_interval: float = DUPLICATES_PROGRESS_MIN_INTERVAL_SECONDS,
):
    """Find duplicate audio files based on fingerprints."""
    from services.acoustid_matcher import AcoustIDMatcher

    audio_files = collect_audio_files(paths, emit_frame=emit_frame)

    if not audio_files:
        raise BridgeFailure("No audio files found")

    api_key = os.getenv("ACOUSTID_API_KEY")
    matcher = AcoustIDMatcher(api_key=api_key, verbose=True)

    try:
        if not matcher.is_available():
            raise BridgeFailure("fpcalc not found. Install Chromaprint.")

        total_files = len(audio_files)
        last_emit_ts = 0.0

        def _on_progress(current: int, total: int, _path: Path) -> None:
            nonlocal last_emit_ts
            if emit_frame is None:
                return
            now = time.monotonic()
            if (
                current == 1
                or current == total
                or progress_interval <= 0
                or (now - last_emit_ts) >= progress_interval
            ):
                last_emit_ts = now
                emit_frame(
                    {
                        "type": "progress",
                        "current": current,
                        "total": total,
                        "message": f"Fingerprinting {current}/{total} audio files...",
                    }
                )

        if emit_frame is not None:
            emit_frame(
                {
                    "type": "progress",
                    "current": 0,
                    "total": total_files,
                    "message": f"Fingerprinting 0/{total_files} audio files...",
                }
            )

        kwargs: dict[str, Any] = {}
        if max_workers is not None:
            kwargs["max_workers"] = max_workers
        if emit_frame is not None:
            kwargs["progress_callback"] = _on_progress

        duplicates = matcher.find_duplicates(audio_files, **kwargs)

        # Filter to only groups with 2+ files (actual duplicates)
        dup_groups = {
            fp: [str(p) for p in files]
            for fp, files in duplicates.items()
            if len(files) > 1
        }

        return {
            "total_files_scanned": total_files,
            "duplicate_groups": len(dup_groups),
            "duplicates": dup_groups,
        }

    except BridgeFailure:
        raise
    except Exception as e:
        raise BridgeFailure(str(e))
    finally:
        if hasattr(matcher, "close"):
            matcher.close()


def run_duplicates_stream(
    paths: list[str],
    output_stream: TextIO | None = None,
    *,
    max_workers: int | None = None,
    progress_interval: float = DUPLICATES_PROGRESS_MIN_INTERVAL_SECONDS,
) -> int:
    """Execute duplicate scanning in NDJSON streaming mode."""
    if output_stream is None:
        _force_utf8_stdio()
        out = sys.stdout
    else:
        out = output_stream

    def _emit(frame: dict[str, Any]) -> None:
        write_ndjson_line(out, frame)

    try:
        data = find_duplicates(
            paths,
            emit_frame=_emit,
            max_workers=max_workers,
            progress_interval=progress_interval,
        )
        _emit({"type": "summary", "success": True, "data": data})
        return 0
    except BridgeFailure as exc:
        _emit({"type": "error", "success": False, "error": str(exc)})
        return 1
    except Exception:  # noqa: BLE001 - unexpected bridge bug: traceback to stderr, exit 1
        traceback.print_exc(file=sys.stderr)
        return 1


def _handle(args):
    if args.command == "check":
        return check_availability()
    if args.command == "fingerprint":
        return get_fingerprint(args.audio_file)
    if args.command == "identify":
        return identify_track(args.audio_file)
    if args.command == "duplicates":
        return find_duplicates(args.paths)
    raise BridgeFailure(f"Unknown command: {args.command}")


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Audio fingerprinting via AcoustID")
    subparsers = parser.add_subparsers(dest="command", required=True)
    
    # Check command
    subparsers.add_parser("check", help="Check if fpcalc is available")
    
    # Fingerprint command
    fp_parser = subparsers.add_parser("fingerprint", help="Generate audio fingerprint")
    fp_parser.add_argument("audio_file", help="Path to audio file")
    
    # Identify command
    id_parser = subparsers.add_parser("identify", help="Identify track via AcoustID")
    id_parser.add_argument("audio_file", help="Path to audio file")

    # Batch identify command (NDJSON over stdin/stdout)
    subparsers.add_parser(
        "identify-batch",
        help="Batch identify tracks from NDJSON stdin and stream NDJSON results to stdout",
    )
    
    # Duplicates command
    dup_parser = subparsers.add_parser("duplicates", help="Find duplicate audio files")
    dup_parser.add_argument(
        "--stream",
        action="store_true",
        default=False,
        help="Emit newline-delimited JSON progress, summary, and error frames to stdout",
    )
    dup_parser.add_argument("paths", nargs="+", help="Files or directories to scan")

    return parser


def main(argv: list[str] | None = None):
    parser = _build_parser()
    raw = list(sys.argv[1:] if argv is None else argv)
    args = parser.parse_args(raw)
    if args.command == "identify-batch":
        return run_identify_batch()
    if args.command == "duplicates" and args.stream:
        return run_duplicates_stream(args.paths)
    return run(_handle, parse=lambda _raw: args, argv=raw)


if __name__ == "__main__":
    sys.exit(main())
