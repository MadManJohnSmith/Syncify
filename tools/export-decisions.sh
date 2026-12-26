#!/usr/bin/env bash
# export-decisions.sh — JSONL de las decisiones humanas resueltas.
#
#   tools/export-decisions.sh [--db PATH] [--out-dir DIR | --out FILE]
#
# Lee en SOLO LECTURA la BD de la app (~/.local/share/com.syncify.app) y deja
# el fichero (0600) en ~/.local/state/syncify-decisions/ (0700). La lógica vive
# en scripts/export_decisions.py; el inventario de almacenes está en
# docs/features/decisiones-tipadas.md (DT-C).
#
# No versiones ni compartas la salida: describe la biblioteca del usuario.
set -euo pipefail
umask 077
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
python="$repo/.venv/bin/python"
[ -x "$python" ] || python="$(command -v python3)"
exec "$python" "$repo/scripts/export_decisions.py" "$@"
