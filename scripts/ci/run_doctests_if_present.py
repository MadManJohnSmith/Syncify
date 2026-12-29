#!/usr/bin/env python3
"""Run Cargo doctests only when executable Rust doctests exist in the workspace.

Scans every workspace member listed in ``Cargo.toml`` under its ``src/`` tree
for rustdoc code blocks that ``cargo test --doc`` would compile or execute:

- Fenced code blocks (```` ``` ```` or ``~~~``), including those nested in lists
  or quotes, unless their info string is ``ignore`` or names only languages in
  ``NON_RUST_LANGUAGES``. Any tag this script does not know runs Cargo: a
  needless run costs minutes, a skipped doctest hides a failure.
- Indented rustdoc code blocks (4+ spaces or a leading tab after a blank doc
  line or at the start of a doc comment block).
- ``#[doc = ...]`` attributes, whose text (for example ``include_str!``) this
  script does not expand.

When zero executable doctests are found, prints a summary and exits 0 without
invoking Cargo. When one or more executable doctests are found, executes::

    cargo test --workspace --locked --doc --features syncify-tauri/test-helpers

Hermetic: uses Python standard library only so it runs without extra package
installs on both Ubuntu and Windows CI runners.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tomllib
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from pathlib import Path

DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[2]
CARGO_DOCTEST_CMD: tuple[str, ...] = (
    "cargo",
    "test",
    "--workspace",
    "--locked",
    "--doc",
    "--features",
    "syncify-tauri/test-helpers",
)

# Tags that make rustdoc treat a fenced block as Rust even next to other tags
# (``rust,foo`` still runs).
RUSTDOC_EXECUTABLE_TOKENS: frozenset[str] = frozenset(
    {
        "rust",
        "should_panic",
        "no_run",
        "compile_fail",
        "edition2015",
        "edition2018",
        "edition2021",
        "edition2024",
        "standalone_crate",
        "test_harness",
    }
)

# Only a block tagged exclusively with these is known not to be a doctest.
NON_RUST_LANGUAGES: frozenset[str] = frozenset(
    {
        "bash",
        "console",
        "css",
        "html",
        "http",
        "ini",
        "javascript",
        "js",
        "json",
        "markdown",
        "md",
        "mermaid",
        "plain",
        "plaintext",
        "python",
        "sh",
        "shell",
        "sql",
        "text",
        "toml",
        "ts",
        "txt",
        "typescript",
        "vue",
        "xml",
        "yaml",
        "yml",
    }
)

# Fences may sit inside list items or block quotes.
_FENCE_OPEN_RE = re.compile(r"^[ \t>]*(?:(?:[-*+]|\d+[.)])[ \t]+)?(`{3,}|~{3,})(.*)$")
_DOC_ATTRIBUTE_RE = re.compile(r"#!?\[\s*(?:cfg_attr\b[^\]]*,\s*)?doc\s*=")
_TOKEN_SPLIT_RE = re.compile(r"[\s,]+")


@dataclass(frozen=True)
class DoctestMatch:
    """Location and kind of a detected executable Rust doctest."""

    path: Path
    line: int
    kind: str  # "fenced", "indented" or "attribute"


@dataclass(frozen=True)
class ScanResult:
    """Aggregate result of scanning a Cargo workspace for executable doctests."""

    crate_count: int
    file_count: int
    matches: tuple[DoctestMatch, ...]


def workspace_members(repo_root: Path) -> list[str]:
    """Return workspace member paths declared in ``Cargo.toml``."""
    cargo_toml = repo_root / "Cargo.toml"
    data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    members = (data.get("workspace") or {}).get("members")
    if not isinstance(members, list) or not all(isinstance(m, str) for m in members):
        raise ValueError(f"{cargo_toml} does not declare a string list for [workspace].members")
    return list(members)


def is_executable_rustdoc_fence(info_string: str) -> bool:
    """Return True if a fenced code block info string executes as a Rust doctest."""
    stripped = info_string.strip()
    if not stripped:
        return True
    tokens = [tok.lower() for tok in _TOKEN_SPLIT_RE.split(stripped) if tok]
    if not tokens:
        return True
    # `ignore-<target>` only skips that target, so it is not `ignore`.
    if "ignore" in tokens:
        return False
    if any(token in RUSTDOC_EXECUTABLE_TOKENS for token in tokens):
        return True
    return not all(token in NON_RUST_LANGUAGES for token in tokens)


def _strip_common_doc_indent(lines: list[tuple[int, str]]) -> list[tuple[int, str]]:
    """Strip common leading spaces across non-empty lines of a doc comment block."""
    indents = [
        len(text) - len(text.lstrip(" "))
        for _, text in lines
        if text.strip()
    ]
    if not indents:
        return lines
    common = min(indents)
    if common == 0:
        return lines
    return [(lineno, text[common:] if len(text) >= common else "") for lineno, text in lines]


def _extract_doc_blocks(source: str) -> Iterable[list[tuple[int, str]]]:
    """Yield contiguous doc comment blocks as ``[(line_number, raw_doc_text), ...]``."""
    raw_lines = source.splitlines()
    current_block: list[tuple[int, str]] = []
    in_block_doc = False

    def flush() -> list[tuple[int, str]] | None:
        nonlocal current_block
        if not current_block:
            return None
        block = current_block
        current_block = []
        return block

    for lineno, line in enumerate(raw_lines, 1):
        stripped = line.lstrip()

        if in_block_doc:
            end_idx = line.find("*/")
            if end_idx != -1:
                body = line[:end_idx]
                body_stripped = body.lstrip()
                if body_stripped.startswith("*"):
                    body = body_stripped[1:]
                if body.strip():
                    current_block.append((lineno, body))
                in_block_doc = False
                block = flush()
                if block is not None:
                    yield block
            else:
                body = stripped[1:] if stripped.startswith("*") else line
                current_block.append((lineno, body))
            continue

        # Outer line doc comment: `///` (but NOT `////`).
        if stripped.startswith("///") and not stripped.startswith("////"):
            current_block.append((lineno, stripped[3:]))
            continue

        # Inner line doc comment: `//!`.
        if stripped.startswith("//!"):
            current_block.append((lineno, stripped[3:]))
            continue

        # Block doc comments: `/** ... */` (not `/***` or `/**/`) and `/*! ... */`.
        is_outer_block = (
            stripped.startswith("/**")
            and not stripped.startswith("/***")
            and not stripped.startswith("/**/")
        )
        is_inner_block = stripped.startswith("/*!")
        if is_outer_block or is_inner_block:
            block = flush()
            if block is not None:
                yield block
            after_open = stripped[3:]
            end_idx = after_open.find("*/")
            if end_idx != -1:
                body = after_open[:end_idx]
                if body.strip():
                    yield [(lineno, body)]
            else:
                if after_open.strip():
                    current_block.append((lineno, after_open))
                in_block_doc = True
            continue

        block = flush()
        if block is not None:
            yield block

    block = flush()
    if block is not None:
        yield block


def scan_rust_source(source: str, path: Path) -> list[DoctestMatch]:
    """Return executable doctest matches found in a single Rust source string."""
    matches: list[DoctestMatch] = [
        DoctestMatch(path=path, line=source.count("\n", 0, found.start()) + 1, kind="attribute")
        for found in _DOC_ATTRIBUTE_RE.finditer(source)
    ]
    for raw_block in _extract_doc_blocks(source):
        block = _strip_common_doc_indent(raw_block)
        in_fence = False
        fence_char = ""
        fence_len = 0
        in_indented = False
        prev_blank = True

        for lineno, text in block:
            if in_fence:
                close_stripped = text.lstrip(" \t>")
                if (
                    close_stripped.startswith(fence_char * fence_len)
                    and close_stripped.strip(fence_char).strip() == ""
                ):
                    in_fence = False
                    fence_char = ""
                    fence_len = 0
                    prev_blank = False
                continue

            if not text.strip():
                prev_blank = True
                continue

            if in_indented:
                if text.startswith("    ") or text.startswith("\t"):
                    prev_blank = False
                    continue
                in_indented = False

            fence_match = _FENCE_OPEN_RE.match(text)
            if fence_match:
                marker, info = fence_match.group(1), fence_match.group(2)
                # Backtick fence info strings cannot contain backticks in CommonMark.
                if marker[0] == "`" and "`" in info:
                    prev_blank = False
                    continue
                in_fence = True
                fence_char = marker[0]
                fence_len = len(marker)
                if is_executable_rustdoc_fence(info):
                    matches.append(DoctestMatch(path=path, line=lineno, kind="fenced"))
                prev_blank = False
                continue

            if prev_blank and (text.startswith("    ") or text.startswith("\t")):
                matches.append(DoctestMatch(path=path, line=lineno, kind="indented"))
                in_indented = True
                prev_blank = False
                continue

            prev_blank = False

    return matches


def scan_workspace_doctests(repo_root: Path) -> ScanResult:
    """Scan all workspace member ``src/`` directories for executable doctests."""
    members = workspace_members(repo_root)
    matches: list[DoctestMatch] = []
    file_count = 0

    for member in members:
        src_dir = repo_root / member / "src"
        if not src_dir.is_dir():
            continue
        for rs_file in sorted(src_dir.rglob("*.rs")):
            file_count += 1
            source = rs_file.read_text(encoding="utf-8", errors="replace")
            matches.extend(scan_rust_source(source, rs_file))

    return ScanResult(
        crate_count=len(members),
        file_count=file_count,
        matches=tuple(matches),
    )


def run_doctests_if_present(
    repo_root: Path = DEFAULT_REPO_ROOT,
    runner: Callable[[Sequence[str], Path], int] | None = None,
) -> int:
    """Scan the workspace and invoke Cargo doctests only if executable doctests exist."""
    result = scan_workspace_doctests(repo_root)
    if not result.matches:
        print(
            f"doctests: 0 executable doctests across {result.crate_count} workspace crates "
            f"({result.file_count} .rs files); skipping cargo test --doc",
            flush=True,
        )
        return 0

    sample = ", ".join(
        f"{m.path.relative_to(repo_root).as_posix()}:{m.line} ({m.kind})"
        for m in result.matches[:5]
    )
    extra = f" (+{len(result.matches) - 5} more)" if len(result.matches) > 5 else ""
    print(
        f"doctests: found {len(result.matches)} executable doctest(s) across "
        f"{result.crate_count} workspace crates: {sample}{extra}",
        flush=True,
    )
    print(f"doctests: running {' '.join(CARGO_DOCTEST_CMD)}", flush=True)

    if runner is not None:
        return runner(CARGO_DOCTEST_CMD, repo_root)

    completed = subprocess.run(CARGO_DOCTEST_CMD, cwd=repo_root)
    return completed.returncode


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run Cargo doctests only when executable Rust doctests exist."
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=DEFAULT_REPO_ROOT,
        help="Path to the Cargo workspace root (defaults to repository root).",
    )
    args = parser.parse_args(argv)
    return run_doctests_if_present(repo_root=args.repo_root.resolve())


if __name__ == "__main__":
    sys.exit(main())
