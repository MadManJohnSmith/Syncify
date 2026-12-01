#!/usr/bin/env bash
# e2e.sh — ejecuta los escenarios e2e sobre la app real, aislada y sin red.
#
#   tools/e2e.sh [--no-build] [--online] [--out DIR] [--tag smoke] [escenario...]
#   tools/e2e.sh --list
#
# Compila `syncify-tauri` con `--features e2e` (el puente de
# src-tauri/src/e2e_bridge.rs; release nunca lo lleva) y lanza
# `python -m e2e` (scripts/e2e/). Cada escenario arranca la app en un HOME
# desechable con Xvfb y D-Bus privados: no toca ~/.local/share/com.syncify.app,
# la biblioteca, el audio ni el escritorio del usuario.
#
# Por defecto todo corre en un namespace sin red (`unshare -rn`, solo
# loopback), como la suite de CI; `--online` lo desactiva. Informe en
# <out>/REPORT.md (por defecto ~/.cache/syncify-e2e/<fecha>/).
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$repo")}"

build=1
offline=1
runner_args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) build=0; shift ;;
    --online) offline=0; shift ;;
    --list) build=0; runner_args+=("$1"); shift ;;
    -h|--help) sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) runner_args+=("$1"); shift ;;
  esac
done

python="$repo/.venv/bin/python"
[ -x "$python" ] || python="$(command -v python3)"
binary="$CARGO_TARGET_DIR/debug/syncify-tauri"

if [ "$build" = 1 ]; then
  [ -d "$repo/ui/dist" ] || npm --prefix "$repo/ui" run build
  cargo build --quiet --manifest-path "$repo/src-tauri/Cargo.toml" --locked --features e2e
fi

if ! "$python" -c 'import jeepney' 2>/dev/null; then
  "$python" -m pip install --disable-pip-version-check -q -r "$repo/scripts/e2e/requirements.txt"
fi

for tool in Xvfb dbus-daemon; do
  command -v "$tool" >/dev/null || { echo "falta $tool (ver scripts/install_native_deps.sh)" >&2; exit 2; }
done

cd "$repo/scripts"
cmd=("$python" -m e2e --binary "$binary" "${runner_args[@]}")
if [ "$offline" = 1 ]; then
  exec unshare -rn sh -c 'ip link set lo up && exec "$@"' sh "${cmd[@]}"
fi
exec "${cmd[@]}"
