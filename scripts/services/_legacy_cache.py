"""Shared helpers for writing and scrubbing legacy JSON credential caches.

Centralizes owner-only (``0o600``) JSON file writes and key scrubbing across
provider authentication modules so logout and legacy cache rewrites enforce
consistent POSIX file permissions without duplicating file I/O logic.
"""

from collections.abc import Iterable
import json
import os
from pathlib import Path
from typing import Any


def write_private_json(path: Path | str, payload: Any) -> None:
    """Write indented JSON to ``path`` with owner-only (``0o600``) permissions.

    Opens the target file with mode ``0o600`` and explicitly calls
    ``os.chmod(..., 0o600)`` so pre-existing files with looser permissions are
    tightened before the JSON payload is written.
    """
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        os.chmod(path, 0o600)
        json.dump(payload, handle, indent=2)


def scrub_json_cache_keys(path: Path | str | None, keys: Iterable[str]) -> bool:
    """Remove ``keys`` from an existing JSON cache file and rewrite privately.

    Returns ``True`` when at least one key was deleted and the file was
    rewritten via :func:`write_private_json`. Returns ``False`` without
    creating or modifying any file when ``path`` is ``None``, does not exist,
    or contains none of the requested keys.
    """
    if path is None:
        return False

    target = Path(path)
    if not target.exists():
        return False

    with open(target, encoding="utf-8") as handle:
        cache = json.load(handle)

    if not isinstance(cache, dict):
        raise TypeError(f"Expected JSON object in {target}, got {type(cache).__name__}")

    modified = False
    for key in keys:
        if key in cache:
            del cache[key]
            modified = True

    if modified:
        write_private_json(target, cache)

    return modified
