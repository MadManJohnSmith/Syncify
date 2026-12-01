#!/usr/bin/env bash
# debug-run.sh — reproduce un fallo con trazas completas y deja la instantánea.
#
#   tools/debug-run.sh [--appimage RUTA] [--problem "texto"] [--level debug|info|trace]
#
# Sin --appimage arranca `npm run dev` (como tools/prueba-limpia.sh); con
# --appimage lanza ese binario. En ambos casos:
#   - RUST_LOG="syncify=<nivel>": todos los crates del workspace al nivel pedido
#     (el filtro por defecto dejaba syncify_tidal_downloader y compañía en WARN).
#   - SYNCIFY_LOG_DIR apunta a ~/.local/state/syncify-debug/run-<fecha>/, junto
#     con terminal.log (stdout+stderr de la app).
# Al cerrar la app corre tools/debug-snapshot.sh sobre esa captura y la ventana
# de la última hora, y deja el informe dentro del mismo directorio
# (snapshot/SUMMARY.md). Reproduce el fallo, cierra la app y entrega la ruta.
set -uo pipefail
umask 077
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
appimage=""
problem=""
level="debug"
while [ $# -gt 0 ]; do
  case "$1" in
    --appimage) appimage="${2:?--appimage necesita una ruta}"; shift 2 ;;
    --problem) problem="${2:?--problem necesita un texto}"; shift 2 ;;
    --level) level="${2:?--level necesita un nivel}"; shift 2 ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "argumento desconocido: $1" >&2; exit 2 ;;
  esac
done

run_dir="$HOME/.local/state/syncify-debug/run-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$run_dir"
export RUST_LOG="syncify=$level"
export RUST_BACKTRACE=1
export SYNCIFY_LOG_DIR="$run_dir"
[ -n "$problem" ] && printf '%s\n' "$problem" > "$run_dir/problem.txt"

printf 'Captura: %s\nReproduce el fallo y cierra la app; la instantánea se genera al salir.\n' "$run_dir"
started="$(date -Iseconds)"
if [ -n "$appimage" ]; then
  [ -x "$appimage" ] || { echo "no es ejecutable: $appimage" >&2; exit 1; }
  "$appimage" 2>&1 | tee "$run_dir/terminal.log"
  status="${PIPESTATUS[0]}"
else
  export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$repo")}"
  (cd "$repo" && npm run dev) 2>&1 | tee "$run_dir/terminal.log"
  status="${PIPESTATUS[0]}"
fi
printf 'app terminada (exit %s) — %s → %s\n' "$status" "$started" "$(date -Iseconds)" >> "$run_dir/terminal.log"

"$repo/tools/debug-snapshot.sh" --out "$run_dir/snapshot" --log-dir "$run_dir" --since 1h \
  --problem "${problem:-$(cat "$run_dir/problem.txt" 2>/dev/null || true)}"
echo "Informe: $run_dir/snapshot/SUMMARY.md"
exit "$status"
