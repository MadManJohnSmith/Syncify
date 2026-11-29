#!/usr/bin/env bash
# Banco local de carga de 30k entradas en la cola de reproducción (#461).
#
# Uso:
#   tools/bench-queue-30k.sh
#   SYNCIFY_QUEUE_BENCH_ENTRIES=5000 tools/bench-queue-30k.sh
#
# Es una herramienta local: NO forma parte de la suite normal. El guardia
# determinista a escala reducida vive en
# src-tauri/tests/player_queue_load_guard_test.rs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$ROOT")}"
export TMPDIR="${TMPDIR:-$HOME/.cache/tmp}"
export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-/usr/lib/openssl-3/pkgconfig}"
mkdir -p "$TMPDIR"

cargo run --locked --example queue_30k_bench -- "$@"
