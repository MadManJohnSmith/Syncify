#!/usr/bin/env python3
"""
Conversion Bridge - Audio format conversion via FFmpeg.

Usage:
    python conversion_bridge.py check  # Check if ffmpeg is available

Returns JSON:
    {"success": true/false, "data": {...}, "error": "..."}
"""

import argparse
import sys
import os
import subprocess
import shutil
from pathlib import Path

from services.bridge_protocol import BridgeFailure, load_dev_env, run

load_dev_env(Path(__file__).parent.parent)


def find_ffmpeg():
    """Find ffmpeg binary."""
    # Explicit override (the app injects FFMPEG_PATH for bundled tools)
    env_path = os.getenv("FFMPEG_PATH")
    if env_path and Path(env_path).exists():
        return env_path

    # Bundled copy shipped next to the app
    bundled = Path(__file__).parent.parent / "bin" / "ffmpeg.exe"
    if bundled.exists():
        return str(bundled)

    # Check common locations
    locations = [
        shutil.which("ffmpeg"),
        "C:/ffmpeg/bin/ffmpeg.exe",
        "C:/Program Files/ffmpeg/bin/ffmpeg.exe",
    ]

    for loc in locations:
        if loc and Path(loc).exists():
            return loc

    return shutil.which("ffmpeg")


def check_availability():
    """Check if ffmpeg is available."""
    ffmpeg_path = find_ffmpeg()
    
    if ffmpeg_path:
        try:
            result = subprocess.run(
                [ffmpeg_path, "-version"],
                capture_output=True,
                text=True
            )
            version_line = result.stdout.split('\n')[0] if result.stdout else None
            return {
                "available": True,
                "path": ffmpeg_path,
                "version": version_line,
            }
        except Exception as e:
            return {
                "available": False,
                "error": str(e),
            }
    else:
        return {
            "available": False,
            "path": None,
        }


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Audio format conversion via FFmpeg")
    subparsers = parser.add_subparsers(dest="command", required=True)

    # Check command
    subparsers.add_parser("check", help="Check if ffmpeg is available")

    return parser


def main(argv: list[str] | None = None):
    parser = _build_parser()
    return run(_handle, parse=parser.parse_args, argv=argv)


def _handle(args):
    if args.command == "check":
        return check_availability()
    raise BridgeFailure(f"Unknown command: {args.command}")


if __name__ == "__main__":
    sys.exit(main())
