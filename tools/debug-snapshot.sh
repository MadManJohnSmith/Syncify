#!/usr/bin/env bash
# debug-snapshot.sh — instantánea de diagnóstico para un agente.
#
#   tools/debug-snapshot.sh [--problem "texto"] [--since 3d] [--copy-db] [--out DIR]
#
# Lee en SOLO LECTURA la BD de la app (~/.local/share/com.syncify.app), sus
# logs, las capturas de tools/debug-run.sh y tools/prueba-limpia.sh, y las
# descargas recientes; redacta correos, tokens y cookies, y deja el informe en
# ~/.local/state/syncify-debug/<fecha>/ (0700). Imprime la ruta del informe.
# Empieza por SUMMARY.md. La lógica vive en scripts/debug_snapshot.py; la guía
# de uso para agentes está en docs/agents/debug.md.
#
# No versiones ni publiques el informe sin revisarlo: aunque va redactado,
# describe la biblioteca del usuario.
set -euo pipefail
umask 077
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
python="$repo/.venv/bin/python"
[ -x "$python" ] || python="$(command -v python3)"
exec "$python" "$repo/scripts/debug_snapshot.py" "$@"
