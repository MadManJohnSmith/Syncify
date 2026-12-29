#!/usr/bin/env python3
"""
Scanner Bridge - Scan local music library and extract metadata.

Usage:
    python scanner_bridge.py scan <directory> [--recursive] [--limit N] [--min-size-bytes N]
    python scanner_bridge.py metadata <audio_file>

Returns JSON:
    {"success": true/false, "data": {...}, "error": "..."}
"""

import argparse
import concurrent.futures
import json
import sys
import os
import hashlib
import shutil
import subprocess
import traceback
from collections.abc import Callable
from pathlib import Path
from dataclasses import dataclass, asdict

# .env is loaded only in development runs (SYNCIFY_ENV=development);
# release builds rely on the OS environment / keyring for credentials.
if os.getenv("SYNCIFY_ENV", "").strip().lower() in ("development", "dev"):
    try:
        from dotenv import load_dotenv
        load_dotenv(Path(__file__).parent.parent / ".env")
    except ImportError:
        pass

try:
    from mutagen import File as MutagenFile
    MUTAGEN_AVAILABLE = True
except ImportError:
    MUTAGEN_AVAILABLE = False


AUDIO_EXTENSIONS = {'.mp3', '.flac', '.m4a', '.wav', '.ogg', '.aac', '.wma', '.opus'}
DEFAULT_SCAN_WORKERS = min(8, max(2, os.cpu_count() or 4))
MAX_SCAN_WORKERS = 32
PROGRESS_DISCOVERY_INTERVAL = 500


from services.bridge_protocol import BridgeFailure, _force_utf8_stdio, run  # noqa: E402


@dataclass
class TrackInfo:
    """Extracted track information."""
    file_path: str
    file_name: str
    file_size: int
    format: str
    title: str | None = None
    artist: str | None = None
    album: str | None = None
    album_artist: str | None = None
    track_number: int | None = None
    disc_number: int | None = None
    year: int | None = None
    genre: str | None = None
    duration_seconds: float | None = None
    bitrate: int | None = None
    sample_rate: int | None = None
    channels: int | None = None
    has_cover_art: bool = False
    isrc: str | None = None
    bit_depth: int | None = None
    file_hash: str | None = None
    audio_source: str | None = None


def compute_sha256(file_path: Path) -> str:
    """Compute SHA256 of a file."""
    h = hashlib.sha256()
    with open(file_path, "rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest()


def resolve_ffprobe_path() -> str:
    """Absolute path of the ffprobe the app shipped, or the bare name.

    The packaged app publishes `FFPROBE_PATH` (and `FFMPEG_PATH`) for its
    bundled tools; without this lookup the fallback below only worked when
    ffprobe happened to be on PATH, which is not the case on a Windows
    install (the bundled binary lives next to the executable).
    """
    env_path = os.getenv("FFPROBE_PATH")
    if env_path and Path(env_path).exists():
        return env_path

    ffmpeg_env = os.getenv("FFMPEG_PATH")
    if ffmpeg_env:
        sibling = Path(ffmpeg_env).parent / (
            "ffprobe.exe" if os.name == "nt" else "ffprobe"
        )
        if sibling.exists():
            return str(sibling)

    return shutil.which("ffprobe") or "ffprobe"


def _first_value(mapping, key: str):
    """Return the first item of a sequence tag value, or None."""
    values = mapping.get(key)
    if not values:
        return None
    if isinstance(values, (list, tuple)):
        return values[0]
    return values


def _id3_text(tags, key: str) -> str | None:
    """Extract the first text value from an ID3 frame."""
    frame = tags.get(key)
    if frame is None:
        return None
    if key == "TCON":
        genres = getattr(frame, "genres", None)
        if genres:
            return str(genres[0])
    text = getattr(frame, "text", None)
    if text:
        return str(text[0])
    return None


def _parse_leading_int(
    value, *, split_slash: bool = False, prefix_len: int | None = None
) -> int | None:
    """Parse an integer from a tag string such as '3/12' or '2024-05-01'."""
    if value is None:
        return None
    raw = str(value)
    if split_slash:
        raw = raw.split("/")[0]
    if prefix_len is not None:
        raw = raw[:prefix_len]
    try:
        return int(raw)
    except (ValueError, TypeError):
        return None


def extract_metadata_ffprobe(
    file_path: Path, file_size: int | None = None
) -> TrackInfo | None:
    """Extract metadata using ffprobe if mutagen is missing or fails."""
    try:
        resolved_path = Path(file_path).resolve()
        cmd = [
            resolve_ffprobe_path(),
            "-v", "quiet",
            "-print_format", "json",
            "-show_format",
            "-show_streams",
            "-i",
            str(resolved_path),
        ]
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
        if res.returncode != 0:
            return None
        data = json.loads(res.stdout)
        format_info = data.get("format", {})
        raw_tags = format_info.get("tags", {})
        tags = {k.upper(): v for k, v in raw_tags.items()}

        streams = data.get("streams", [])
        audio_stream = next((s for s in streams if s.get("codec_type") == "audio"), None)
        if not audio_stream and streams:
            audio_stream = streams[0]

        info = TrackInfo(
            file_path=str(file_path.absolute()),
            file_name=file_path.name,
            file_size=file_size if file_size is not None else file_path.stat().st_size,
            format=file_path.suffix[1:].lower(),
            title=tags.get("TITLE"),
            artist=tags.get("ARTIST"),
            album=tags.get("ALBUM"),
            album_artist=tags.get("ALBUMARTIST") or tags.get("ALBUM_ARTIST"),
            genre=tags.get("GENRE"),
            isrc=tags.get("ISRC"),
            audio_source=tags.get("SYNCIFY_AUDIO_SOURCE") or tags.get("SOURCE"),
        )

        if "TRACK" in tags:
            try:
                info.track_number = int(str(tags["TRACK"]).split("/")[0])
            except Exception:
                pass
        if "DISC" in tags:
            try:
                info.disc_number = int(str(tags["DISC"]).split("/")[0])
            except Exception:
                pass
        if "DATE" in tags:
            try:
                info.year = int(str(tags["DATE"])[:4])
            except Exception:
                pass

        if audio_stream:
            if "sample_rate" in audio_stream:
                try:
                    info.sample_rate = int(audio_stream["sample_rate"])
                except Exception:
                    pass
            if "channels" in audio_stream:
                try:
                    info.channels = int(audio_stream["channels"])
                except Exception:
                    pass
            raw_bits = audio_stream.get("bits_per_raw_sample") or tags.get("BITDEPTH")
            if raw_bits:
                try:
                    info.bit_depth = int(raw_bits)
                except Exception:
                    pass
            if "bit_rate" in audio_stream:
                try:
                    info.bitrate = int(audio_stream["bit_rate"])
                except Exception:
                    pass

        if "duration" in format_info:
            try:
                info.duration_seconds = float(format_info["duration"])
            except Exception:
                pass
        if not info.bitrate and "bit_rate" in format_info:
            try:
                info.bitrate = int(format_info["bit_rate"])
            except Exception:
                pass

        return info
    except Exception:
        return None


def extract_metadata(
    file_path: Path, file_size: int | None = None
) -> TrackInfo | None:
    """Extract metadata from an audio file."""
    if not MUTAGEN_AVAILABLE:
        ff_info = extract_metadata_ffprobe(file_path, file_size=file_size)
        if ff_info:
            return ff_info
        return TrackInfo(
            file_path=str(file_path.absolute()),
            file_name=file_path.name,
            file_size=file_size if file_size is not None else file_path.stat().st_size,
            format=file_path.suffix[1:].lower(),
        )

    try:
        audio = MutagenFile(str(file_path))
        if audio is None:
            ff_info = extract_metadata_ffprobe(file_path, file_size=file_size)
            if ff_info:
                return ff_info
            return None

        info = TrackInfo(
            file_path=str(file_path.absolute()),
            file_name=file_path.name,
            file_size=file_size if file_size is not None else file_path.stat().st_size,
            format=file_path.suffix[1:].lower(),
        )

        # Get audio info
        if hasattr(audio, "info"):
            if hasattr(audio.info, "length"):
                info.duration_seconds = audio.info.length
            if hasattr(audio.info, "bitrate"):
                info.bitrate = audio.info.bitrate
            if hasattr(audio.info, "sample_rate"):
                info.sample_rate = audio.info.sample_rate
            if hasattr(audio.info, "channels"):
                info.channels = audio.info.channels
            if hasattr(audio.info, "bits_per_sample"):
                info.bit_depth = audio.info.bits_per_sample

        suffix = file_path.suffix.lower()
        tags = getattr(audio, "tags", None)

        # Extract tags directly from the already-opened MutagenFile handle
        if suffix == ".mp3":
            if tags and hasattr(tags, "get"):
                info.title = _id3_text(tags, "TIT2")
                info.artist = _id3_text(tags, "TPE1")
                info.album = _id3_text(tags, "TALB")
                info.album_artist = _id3_text(tags, "TPE2")
                info.genre = _id3_text(tags, "TCON")
                info.track_number = _parse_leading_int(
                    _id3_text(tags, "TRCK"), split_slash=True
                )
                info.disc_number = _parse_leading_int(
                    _id3_text(tags, "TPOS"), split_slash=True
                )
                date = _id3_text(tags, "TDRC") or _id3_text(tags, "TYER")
                info.year = _parse_leading_int(date, prefix_len=4)
                info.has_cover_art = any(
                    str(k).startswith("APIC") for k in tags.keys()
                )
                info.isrc = _id3_text(tags, "TSRC")

        elif suffix == ".flac":
            tag_source = tags if (tags is not None and hasattr(tags, "get")) else None
            if tag_source is not None:
                info.title = _first_value(tag_source, "title")
                info.artist = _first_value(tag_source, "artist")
                info.album = _first_value(tag_source, "album")
                info.album_artist = _first_value(tag_source, "albumartist")
                info.genre = _first_value(tag_source, "genre")
                info.isrc = _first_value(tag_source, "isrc")
                info.audio_source = (
                    _first_value(tag_source, "syncify_audio_source")
                    or _first_value(tag_source, "source")
                )
                info.track_number = _parse_leading_int(
                    _first_value(tag_source, "tracknumber"), split_slash=True
                )
                info.disc_number = _parse_leading_int(
                    _first_value(tag_source, "discnumber"), split_slash=True
                )
                info.year = _parse_leading_int(
                    _first_value(tag_source, "date"), prefix_len=4
                )
            pictures = getattr(audio, "pictures", None)
            info.has_cover_art = bool(pictures)

        elif suffix in (".m4a", ".mp4", ".aac"):
            if tags and hasattr(tags, "get"):
                title = _first_value(tags, "\xa9nam")
                artist = _first_value(tags, "\xa9ART")
                album = _first_value(tags, "\xa9alb")
                album_artist = _first_value(tags, "aART")
                genre = _first_value(tags, "\xa9gen")
                info.title = str(title) if title is not None else None
                info.artist = str(artist) if artist is not None else None
                info.album = str(album) if album is not None else None
                info.album_artist = (
                    str(album_artist) if album_artist is not None else None
                )
                info.genre = str(genre) if genre is not None else None

                isrc_raw = _first_value(tags, "----:com.apple.iTunes:ISRC")
                if isrc_raw:
                    info.isrc = (
                        isrc_raw.decode("utf-8", errors="ignore")
                        if isinstance(isrc_raw, bytes)
                        else str(isrc_raw)
                    )
                src_raw = _first_value(tags, "----:com.apple.iTunes:SOURCE")
                if src_raw:
                    info.audio_source = (
                        src_raw.decode("utf-8", errors="ignore")
                        if isinstance(src_raw, bytes)
                        else str(src_raw)
                    )

                track = _first_value(tags, "trkn")
                if isinstance(track, (tuple, list)) and track and track[0]:
                    info.track_number = _parse_leading_int(track[0])

                disc = _first_value(tags, "disk")
                if isinstance(disc, (tuple, list)) and disc and disc[0]:
                    info.disc_number = _parse_leading_int(disc[0])

                date = _first_value(tags, "\xa9day")
                info.year = _parse_leading_int(date, prefix_len=4)

                info.has_cover_art = "covr" in tags

        return info

    except Exception as e:
        print(f"Error extracting metadata from {file_path}: {e}", file=sys.stderr)
        return None


def _resolve_workers(workers: int | None) -> int:
    """Clamp worker count to a safe bounded range."""
    if workers is None:
        return DEFAULT_SCAN_WORKERS
    return max(1, min(int(workers), MAX_SCAN_WORKERS))


def _write_stream_frame(frame: dict) -> None:
    """Write a single NDJSON frame to stdout and flush immediately."""
    sys.stdout.write(json.dumps(frame, ensure_ascii=False, default=str) + "\n")
    sys.stdout.flush()


def _extract_one(
    item: tuple[Path, int | None],
) -> tuple[Path, TrackInfo | None, str | None]:
    """Worker helper to extract metadata for a single audio file."""
    file_path, file_size = item
    try:
        info = extract_metadata(file_path, file_size=file_size)
        return file_path, info, None
    except Exception as e:
        return file_path, None, str(e)


def _collect_changed_audio_files(
    dir_path: Path,
    changed_paths: list[str],
    recursive: bool,
    enforce_min_size: bool,
    min_size_bytes: int,
) -> tuple[list[tuple[Path, int | None]], int]:
    """Filter an explicit list of changed paths instead of walking dir_path."""
    audio_files: list[tuple[Path, int | None]] = []
    skipped_small_files = 0
    seen: set[str] = set()

    for raw in changed_paths:
        cleaned = raw.strip()
        if not cleaned:
            continue
        candidate = Path(cleaned)
        if not candidate.is_absolute():
            candidate = dir_path / candidate

        if candidate.suffix.lower() not in AUDIO_EXTENSIONS:
            continue

        try:
            resolved = candidate.resolve()
        except OSError:
            resolved = candidate

        if not recursive and resolved.parent != dir_path:
            continue

        dedup_key = str(resolved)
        if dedup_key in seen:
            continue
        seen.add(dedup_key)

        try:
            if not candidate.is_file():
                continue
        except OSError:
            continue

        file_size: int | None
        try:
            file_size = candidate.stat().st_size
        except OSError:
            file_size = None

        if (
            enforce_min_size
            and file_size is not None
            and file_size < min_size_bytes
        ):
            skipped_small_files += 1
            continue

        audio_files.append((candidate, file_size))

    return audio_files, skipped_small_files


def scan_directory(
    directory: str,
    recursive: bool = True,
    limit: int | None = None,
    min_size_bytes: int = 0,
    *,
    workers: int | None = None,
    summary_only: bool = False,
    changed_paths: list[str] | None = None,
    emit_frame: Callable[[dict], None] | None = None,
):
    """Scan a directory for audio files."""
    dir_path = Path(directory).resolve()
    if not dir_path.exists():
        raise BridgeFailure(f"Directory not found: {directory}")

    if not dir_path.is_dir():
        raise BridgeFailure(f"Not a directory: {directory}")

    errors: list[dict[str, str]] = []
    enforce_min_size = bool(min_size_bytes and min_size_bytes > 0)

    if changed_paths is not None:
        audio_files, skipped_small_files = _collect_changed_audio_files(
            dir_path,
            changed_paths,
            recursive,
            enforce_min_size,
            min_size_bytes,
        )
    else:
        # Single-pass os.scandir traversal with inline extension and size filtering.
        # Files whose size cannot be read are kept rather than silently dropped.
        audio_files = []
        skipped_small_files = 0
        pending: list[Path] = [dir_path]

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
                            if recursive:
                                pending.append(Path(entry.path))
                            continue

                        _, ext = os.path.splitext(entry.name)
                        if ext.lower() not in AUDIO_EXTENSIONS:
                            continue

                        try:
                            if not entry.is_file():
                                continue
                        except OSError:
                            continue

                        file_size: int | None
                        try:
                            file_size = entry.stat().st_size
                        except OSError:
                            file_size = None

                        if (
                            enforce_min_size
                            and file_size is not None
                            and file_size < min_size_bytes
                        ):
                            skipped_small_files += 1
                            continue

                        audio_files.append((Path(entry.path), file_size))
                        if (
                            emit_frame is not None
                            and len(audio_files) % PROGRESS_DISCOVERY_INTERVAL == 0
                        ):
                            emit_frame(
                                {
                                    "type": "progress",
                                    "current": len(audio_files),
                                    "total": 0,
                                    "message": f"Discovering audio files ({len(audio_files)} found)...",
                                }
                            )
            except OSError as e:
                # Undecodable bytes in a name would break the UTF-8 envelope.
                shown = str(current_dir).encode("utf-8", "backslashreplace").decode("utf-8")
                errors.append({"file": shown, "error": str(e)})
                continue

    # Apply limit
    if limit:
        audio_files = audio_files[:limit]

    total_files = len(audio_files)

    if summary_only:
        if emit_frame is not None:
            emit_frame(
                {
                    "type": "progress",
                    "current": total_files,
                    "total": total_files,
                    "message": f"Scanned {total_files} files",
                }
            )
        return {
            "directory": str(dir_path.absolute()),
            "total_files": total_files,
            "skipped_small_files": skipped_small_files,
            "tracks": [],
            "errors": errors if errors else None,
        }

    # Extract metadata (bounded parallel when multiple files and workers > 1)
    effective_workers = _resolve_workers(workers)
    tracks: list[dict] = []
    processed = 0
    progress_step = max(1, total_files // 50)

    def _record_result(
        file_path: Path, info: TrackInfo | None, err_msg: str | None
    ) -> None:
        nonlocal processed
        processed += 1
        if err_msg is not None:
            errors.append({"file": str(file_path), "error": err_msg})
        elif info is not None:
            track_dict = asdict(info)
            if emit_frame is not None:
                emit_frame({"type": "track", "track": track_dict})
            else:
                tracks.append(track_dict)

        if emit_frame is not None and (
            processed % progress_step == 0 or processed == total_files
        ):
            emit_frame(
                {
                    "type": "progress",
                    "current": processed,
                    "total": total_files,
                    "message": f"Scanning {processed}/{total_files} files",
                }
            )

    if effective_workers <= 1 or total_files <= 1:
        for item in audio_files:
            file_path, info, err_msg = _extract_one(item)
            _record_result(file_path, info, err_msg)
    else:
        batch_size = effective_workers * 16
        with concurrent.futures.ThreadPoolExecutor(
            max_workers=effective_workers
        ) as executor:
            for start in range(0, total_files, batch_size):
                batch = audio_files[start : start + batch_size]
                for file_path, info, err_msg in executor.map(_extract_one, batch):
                    _record_result(file_path, info, err_msg)

    if total_files == 0 and emit_frame is not None:
        emit_frame(
            {
                "type": "progress",
                "current": 0,
                "total": 0,
                "message": "Scanned 0 files",
            }
        )

    return {
        "directory": str(dir_path.absolute()),
        "total_files": total_files,
        "skipped_small_files": skipped_small_files,
        "tracks": tracks,
        "errors": errors if errors else None,
    }


def get_file_metadata(audio_path: str):
    """Get metadata for a single audio file."""
    path = Path(audio_path).resolve()
    if not path.exists():
        raise BridgeFailure(f"File not found: {audio_path}")
    
    if path.suffix.lower() not in AUDIO_EXTENSIONS:
        raise BridgeFailure(f"Not an audio file: {audio_path}")
    
    info = extract_metadata(path)
    if info:
        return asdict(info)
    else:
        raise BridgeFailure("Failed to extract metadata")


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Scan local music library")
    subparsers = parser.add_subparsers(dest="command", required=True)

    # Scan command
    scan_parser = subparsers.add_parser("scan", help="Scan directory for audio files")
    scan_parser.add_argument("directory", help="Directory to scan")
    scan_parser.add_argument("--recursive", "-r", action="store_true", default=True,
                             help="Scan subdirectories")
    scan_parser.add_argument("--no-recursive", dest="recursive", action="store_false",
                             help="Don't scan subdirectories")
    scan_parser.add_argument("--limit", "-l", type=int, help="Limit number of files")
    scan_parser.add_argument("--min-size-bytes", type=int, default=0,
                             help="Skip audio files smaller than this many bytes "
                                  "(e.g. 1048576 = 1 MB)")
    scan_parser.add_argument(
        "--workers",
        type=int,
        default=None,
        help=f"Max worker threads for metadata extraction (default: {DEFAULT_SCAN_WORKERS})",
    )
    scan_parser.add_argument(
        "--summary-only",
        action="store_true",
        default=False,
        help="Return counts and errors only with an empty tracks list",
    )
    scan_parser.add_argument(
        "--paths-stdin",
        action="store_true",
        default=False,
        help="Read newline-delimited changed file paths from stdin instead of walking directory",
    )
    scan_parser.add_argument(
        "--changed-paths",
        action="append",
        default=None,
        help="Explicit changed file path to scan (repeatable)",
    )
    scan_parser.add_argument(
        "--stream",
        action="store_true",
        default=False,
        help="Emit newline-delimited JSON progress, track, and summary frames to stdout",
    )

    # Metadata command
    meta_parser = subparsers.add_parser("metadata", help="Get file metadata")
    meta_parser.add_argument("audio_file", help="Path to audio file")

    return parser


def _resolve_changed_paths(args) -> list[str] | None:
    """Collect incremental changed paths from --paths-stdin and/or --changed-paths."""
    use_stdin = bool(getattr(args, "paths_stdin", False))
    cli_paths = getattr(args, "changed_paths", None)
    if not use_stdin and cli_paths is None:
        return None
    paths: list[str] = []
    if cli_paths:
        paths.extend(cli_paths)
    if use_stdin:
        for line in sys.stdin:
            stripped = line.strip()
            if stripped:
                paths.append(stripped)
    return paths


def _run_stream(args) -> int:
    """Execute a streaming scan, emitting NDJSON frames directly to stdout."""
    _force_utf8_stdio()
    try:
        changed = _resolve_changed_paths(args)
        summary = scan_directory(
            args.directory,
            args.recursive,
            args.limit,
            args.min_size_bytes,
            workers=args.workers,
            summary_only=args.summary_only,
            changed_paths=changed,
            emit_frame=_write_stream_frame,
        )
        _write_stream_frame({"type": "summary", "success": True, "data": summary})
        return 0
    except BridgeFailure as exc:
        _write_stream_frame({"type": "error", "success": False, "error": str(exc)})
        return 1
    except Exception:  # noqa: BLE001 - unexpected bridge bug: traceback to stderr, exit 1
        traceback.print_exc(file=sys.stderr)
        return 1


def main(argv: list[str] | None = None):
    parser = _build_parser()
    raw_argv = list(sys.argv[1:] if argv is None else argv)
    args = parser.parse_args(raw_argv)
    if args.command == "scan" and args.stream:
        return _run_stream(args)
    return run(_handle, parse=lambda _: args, argv=raw_argv)


def _handle(args):
    if args.command == "scan":
        changed = _resolve_changed_paths(args)
        return scan_directory(
            args.directory,
            args.recursive,
            args.limit,
            args.min_size_bytes,
            workers=args.workers,
            summary_only=args.summary_only,
            changed_paths=changed,
        )
    elif args.command == "metadata":
        return get_file_metadata(args.audio_file)
    raise BridgeFailure(f"Unknown command: {args.command}")


if __name__ == "__main__":
    sys.exit(main())
