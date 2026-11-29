#!/usr/bin/env bash
# Banco local del coste DSP del motor de reproducción (#462, parte de #149).
#
# Uso:
#   tools/bench-player-dsp.sh
#   SYNCIFY_DSP_BENCH_SECONDS=30 SYNCIFY_DSP_BENCH_REPS=9 tools/bench-player-dsp.sh
#
# Es una herramienta local: NO forma parte de la suite normal ni de CI. El
# rendimiento de la máquina no es una puerta; este script solo reproduce la
# evidencia fechada de docs/historico/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$ROOT")}"
export TMPDIR="${TMPDIR:-$HOME/.cache/tmp}"
export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-/usr/lib/openssl-3/pkgconfig}"
mkdir -p "$TMPDIR"

echo "fecha_utc=$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
echo "host=$(uname -n) kernel=$(uname -r) arch=$(uname -m)"
echo "nproc=$(nproc)"
echo "rustc=$(rustc --version)"
echo "cargo=$(cargo --version)"
echo

cargo run --locked --release -p syncify-player --example dsp_bench -- "$@"
