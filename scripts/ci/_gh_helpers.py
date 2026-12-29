"""Shared GitHub Actions and `gh api` helpers for `scripts/ci/` scripts."""

from __future__ import annotations

import json
import os
import subprocess
from typing import Any


def emit_error(message: str) -> None:
    """Emit an Actions error annotation."""
    print(f"::error::{message}", flush=True)


def run_command(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    """Run a subprocess capturing text stdout and stderr."""
    return subprocess.run(cmd, capture_output=True, text=True)


def parse_paginated_json_list(
    raw_output: str,
    list_key: str,
) -> list[dict[str, Any]] | None:
    """Parse one or more JSON pages emitted by `gh api --paginate`.

    Each page must be a JSON object containing a list of dict items under
    `list_key`. Returns `None` if `raw_output` contains no JSON objects or
    if any page or list element fails validation.
    """
    decoder = json.JSONDecoder()
    idx = 0
    length = len(raw_output)
    items: list[dict[str, Any]] = []
    parsed_any = False

    while idx < length:
        while idx < length and raw_output[idx].isspace():
            idx += 1
        if idx >= length:
            break
        try:
            payload, next_idx = decoder.raw_decode(raw_output, idx)
        except json.JSONDecodeError:
            return None
        parsed_any = True
        idx = next_idx

        if not isinstance(payload, dict):
            return None
        page_items = payload.get(list_key)
        if not isinstance(page_items, list):
            return None
        for item in page_items:
            if not isinstance(item, dict):
                return None
            items.append(item)

    return items if parsed_any else None


def parse_filter_bool(raw_value: str | None) -> bool:
    """Return True only when a dorny/paths-filter output is explicitly 'true'.

    Exact comparison (whitespace-trimmed, case-insensitive), never truthy:
    strings like 'false', '0', or '' return False.
    """
    return (raw_value or "").strip().lower() == "true"


def emit_github_output(key: str, value: str) -> None:
    """Append `key=value` to `$GITHUB_OUTPUT` (when set) and print it to stdout."""
    line = f"{key}={value}"
    output_path = os.environ.get("GITHUB_OUTPUT")
    if output_path:
        with open(output_path, "a", encoding="utf-8") as output_file:
            output_file.write(line + "\n")
    print(line, flush=True)
