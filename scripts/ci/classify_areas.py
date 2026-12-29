#!/usr/bin/env python3
"""Classify changed repository paths into CI gate areas using .github/filters.yml.

Uses only the Python standard library so local gate scripts (`tools/vm-gate.sh`,
`tools/prepush-check.sh`) can run with bare system `python3` before `.venv`
exists.

Contract:
  - Parses top-level YAML mappings of glob lists from `.github/filters.yml`.
  - Matches paths against the four gate areas in fixed order:
    `("rust", "frontend", "python", "docs")`.
  - Falls back to all four areas whenever:
      * `--base-missing` is passed (unresolved git base ref),
      * the changed path list is empty, or
      * any changed path matches no gate area.
"""

from __future__ import annotations

import argparse
import re
import sys
from collections.abc import Iterable, Mapping, Sequence
from pathlib import Path

AREAS: tuple[str, ...] = ("rust", "frontend", "python", "docs")
DEFAULT_FILTERS_PATH = Path(__file__).resolve().parents[2] / ".github" / "filters.yml"


def _unquote_yaml_scalar(raw: str) -> str:
    value = raw.strip()
    if len(value) >= 2 and value[0] == "'" and value[-1] == "'":
        return value[1:-1].replace("''", "'")
    if len(value) >= 2 and value[0] == '"' and value[-1] == '"':
        return value[1:-1].replace('\\"', '"').replace("\\\\", "\\")
    # Strip inline comment on unquoted scalars when preceded by whitespace.
    comment_idx = value.find(" #")
    if comment_idx != -1:
        value = value[:comment_idx].rstrip()
    return value


def parse_filters_yml(text: str) -> dict[str, list[str]]:
    """Parse plain top-level `area: [list of globs]` mappings from filters.yml."""
    filters: dict[str, list[str]] = {}
    current_area: str | None = None

    for raw_line in text.splitlines():
        stripped = raw_line.strip()
        if not stripped or stripped.startswith("#"):
            continue

        indent = len(raw_line) - len(raw_line.lstrip(" "))
        if indent == 0 and ":" in stripped:
            key, _, rest = stripped.partition(":")
            key = key.strip()
            rest = rest.strip()
            if rest and not rest.startswith("#"):
                # Single-line scalar value (not expected in filters.yml, ignore safely).
                current_area = None
                continue
            current_area = key
            filters.setdefault(current_area, [])
            continue

        if current_area is not None and stripped.startswith("-"):
            item_raw = stripped[1:].strip()
            if item_raw:
                filters[current_area].append(_unquote_yaml_scalar(item_raw))

    return filters


def load_filters(path: Path = DEFAULT_FILTERS_PATH) -> dict[str, list[str]]:
    """Load and parse a `.github/filters.yml` file."""
    return parse_filters_yml(path.read_text(encoding="utf-8"))


def glob_to_regex(pattern: str) -> re.Pattern[str]:
    """Translate a dorny/paths-filter (picomatch-style) glob to a compiled regex."""
    normalized = pattern.strip().replace("\\", "/")
    if normalized.startswith("./"):
        normalized = normalized[2:]

    regex_parts: list[str] = ["^"]
    i = 0
    n = len(normalized)
    while i < n:
        ch = normalized[i]
        if ch == "*":
            if i + 1 < n and normalized[i + 1] == "*":
                # Consume consecutive '*' characters (e.g., '**').
                while i + 1 < n and normalized[i + 1] == "*":
                    i += 1
                if i + 1 < n and normalized[i + 1] == "/":
                    # '**/foo' matches zero or more leading directories.
                    regex_parts.append("(?:.*/)?")
                    i += 2
                    continue
                regex_parts.append(".*")
            else:
                regex_parts.append("[^/]*")
        elif ch == "?":
            regex_parts.append("[^/]")
        else:
            regex_parts.append(re.escape(ch))
        i += 1

    regex_parts.append("$")
    return re.compile("".join(regex_parts))


def _normalize_path(path: str) -> str:
    normalized = path.strip().replace("\\", "/")
    while normalized.startswith("./"):
        normalized = normalized[2:]
    return normalized


def classify_paths(
    paths: Iterable[str],
    filters: Mapping[str, Sequence[str]],
    *,
    base_missing: bool = False,
) -> list[str]:
    """Return matching gate areas in fixed order, or all four areas as fail-safe."""
    if base_missing:
        return list(AREAS)

    cleaned = [_normalize_path(p) for p in paths]
    cleaned = [p for p in cleaned if p]
    if not cleaned:
        return list(AREAS)

    compiled: dict[str, list[re.Pattern[str]]] = {
        area: [glob_to_regex(pat) for pat in filters.get(area, ())]
        for area in AREAS
    }

    matched_areas: set[str] = set()
    for path in cleaned:
        path_matched = False
        for area in AREAS:
            if any(rx.match(path) for rx in compiled[area]):
                matched_areas.add(area)
                path_matched = True
        if not path_matched:
            return list(AREAS)

    if not matched_areas:
        return list(AREAS)

    return [area for area in AREAS if area in matched_areas]


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Classify changed paths into Syncify CI areas from .github/filters.yml."
    )
    parser.add_argument(
        "--filters",
        type=Path,
        default=DEFAULT_FILTERS_PATH,
        help="Path to .github/filters.yml",
    )
    parser.add_argument(
        "--base-missing",
        action="store_true",
        help="Signal that no git base ref could be resolved (triggers all-areas fallback).",
    )
    parser.add_argument(
        "--stdin",
        action="store_true",
        help="Read newline-separated changed paths from stdin.",
    )
    parser.add_argument(
        "paths",
        nargs="*",
        help="Changed paths relative to repository root.",
    )
    args = parser.parse_args(argv)

    input_paths: list[str] = list(args.paths)
    if args.stdin:
        input_paths.extend(sys.stdin.read().splitlines())

    filters = load_filters(args.filters)
    areas = classify_paths(input_paths, filters, base_missing=args.base_missing)
    print(" ".join(areas))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
