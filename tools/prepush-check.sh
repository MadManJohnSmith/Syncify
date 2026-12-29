#!/usr/bin/env bash
# prepush-check.sh — puerta previa al push por área afectada: las banderas de CI, en caliente.
#
#   tools/prepush-check.sh               puerta rápida según las áreas del diff
#   tools/prepush-check.sh --with-tests  añade nextest+doctests (rust), vitest (frontend) e identity_audio_bench (python)
#   tools/prepush-check.sh --force       fuerza la puerta Rust completa aunque el diff no toque Rust
#   tools/prepush-check.sh --dry-run     imprime áreas detectadas y comandos sin ejecutarlos
#
# Clasifica el diff contra el upstream (o contra origin/main si la rama no
# tiene upstream) en rust, frontend, python y docs:
#   - solo docs:      puertas de docs (sin cargo ni frontend)
#   - frontend:       eslint + vue-tsc (+ vitest con --with-tests), sin clippy
#   - python:         ruff (scripts y tools) + unittest scripts/tests (+ identity_audio_bench con --with-tests), sin clippy
#   - rust / --force: fmt + clippy (+ nextest y doctests con --with-tests) + resto de áreas tocadas
#
# Si no se puede resolver la base o el diff no cae en ninguna superficie, corre
# todas (fail-safe). --force anula el salto por superficie.
#
# Sale 1 al primer fallo. Un push que pasa aquí no gasta un ciclo de CI por un
# error de formato, lint o tipos; las banderas son exactamente las de CI, así
# que no sustituye nada: adelanta el mismo veredicto a la máquina local.
#
# Variables que respeta del entorno: CARGO_TARGET_DIR (por defecto un target
# por checkout bajo ~/.cache, fuera de tmpfs; ver AGENTS.md) y cualquier
# export específico de la máquina (p. ej. PKG_CONFIG_PATH para OpenSSL): ese
# pegamento va en el entorno, nunca en este script ni en los hooks versionados.
#
# Activación de los hooks versionados (una vez por clon):
#   git config core.hooksPath .githooks
set -euo pipefail

script_repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="${PREPUSH_REPO_ROOT:-$script_repo}"
cd "$repo"

resolve_repo_file() {
    local rel="$1"
    if [ -f "$repo/$rel" ]; then
        printf '%s' "$repo/$rel"
    else
        printf '%s' "$script_repo/$rel"
    fi
}

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$PWD")}"

run_tests=0
force=0
dry_run=0
for arg in "$@"; do
    case "$arg" in
        --with-tests) run_tests=1 ;;
        --force) force=1 ;;
        --dry-run) dry_run=1 ;;
        -h|--help)
            sed -n '2,29p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "Uso: tools/prepush-check.sh [--with-tests] [--force] [--dry-run]" >&2
            exit 2
            ;;
    esac
done

run_cmd() {
    echo "==> $*"
    if [ "$dry_run" -eq 0 ]; then
        "$@"
    fi
}

run_shell() {
    local cmd="$1"
    echo "==> $cmd"
    if [ "$dry_run" -eq 0 ]; then
        bash -c "$cmd"
    fi
}

resolve_python() {
    if [ "$dry_run" -eq 1 ] || [ -x "$repo/.venv/bin/python" ]; then
        printf '%s' ".venv/bin/python"
    else
        echo "AVISO: falta .venv/bin/python; las puertas corren con python3 y pueden perder imports." >&2
        printf '%s' "python3"
    fi
}

run_ruff() {
    if [ "$dry_run" -eq 1 ] || [ -x "$repo/.venv/bin/ruff" ]; then
        run_cmd .venv/bin/ruff "$@"
    elif [ -x "$repo/.venv/bin/python" ] && "$repo/.venv/bin/python" -m ruff --version >/dev/null 2>&1; then
        run_cmd .venv/bin/python -m ruff "$@"
    elif command -v ruff >/dev/null 2>&1; then
        echo "AVISO: falta .venv/bin/ruff; se usa ruff del PATH." >&2
        run_cmd ruff "$@"
    elif command -v python3 >/dev/null 2>&1 && python3 -m ruff --version >/dev/null 2>&1; then
        echo "AVISO: falta .venv/bin/ruff; se usa python3 -m ruff." >&2
        run_cmd python3 -m ruff "$@"
    else
        echo "ERROR: ruff no está disponible (.venv/bin/ruff, ruff en PATH o python3 -m ruff)." >&2
        return 1
    fi
}

run_docs_gates() {
    local python_bin
    python_bin="$(resolve_python)"
    for gate in \
        test_docs_consistency \
        test_readme_claims \
        test_agents_claims \
        test_allow_and_copy_ratchets \
        test_dead_code_allow_ratchet \
        test_silent_write_ratchet; do
        run_cmd "$python_bin" "scripts/tests/$gate.py"
    done
    run_shell "PYTHONPATH=tools $python_bin -m identity_audio_bench freeze --check"
}

upstream="$(git rev-parse --abbrev-ref --symbolic-full-name '@{u}' 2>/dev/null || true)"
base=""
if [ -n "$upstream" ] && git rev-parse --verify --quiet "$upstream" >/dev/null 2>&1; then
    base="$upstream"
elif git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
    base="origin/main"
fi

has_rust=0
has_frontend=0
has_python=0
has_docs=0

classify_helper="$(resolve_repo_file "scripts/ci/classify_areas.py")"
filters_file="$(resolve_repo_file ".github/filters.yml")"

if [ -n "$base" ]; then
    changed="$(git diff --name-only "$base...HEAD" 2>/dev/null || true)"
    classified="$(python3 "$classify_helper" --filters "$filters_file" --stdin <<< "$changed")"
else
    echo "AVISO: no encuentro upstream ni origin/main; se ejecutan todas las áreas." >&2
    classified="$(python3 "$classify_helper" --filters "$filters_file" --base-missing)"
fi

for area in $classified; do
    case "$area" in
        rust) has_rust=1 ;;
        frontend) has_frontend=1 ;;
        python) has_python=1 ;;
        docs) has_docs=1 ;;
    esac
done

if [ "$force" -eq 1 ]; then
    has_rust=1
fi

areas_list=()
[ "$has_rust" -eq 1 ] && areas_list+=("rust")
[ "$has_frontend" -eq 1 ] && areas_list+=("frontend")
[ "$has_python" -eq 1 ] && areas_list+=("python")
[ "$has_docs" -eq 1 ] && areas_list+=("docs")
echo "prepush-check: areas=${areas_list[*]}${base:+ base=$base}"

if [ "$has_docs" -eq 1 ] && [ "$has_rust" -eq 0 ] && [ "$has_frontend" -eq 0 ] && [ "$has_python" -eq 0 ]; then
    echo "==> diff contra $base solo toca docs: se saltan cargo fmt, clippy y la suite"
    echo "    (usa --force para forzarlos; el hook real no los necesita para un push de docs)"
    run_docs_gates
    echo "Puerta pre-push de docs en verde."
    exit 0
fi

if [ "$has_rust" -eq 1 ]; then
    run_cmd cargo fmt --all -- --check
fi

if [ "$has_python" -eq 1 ]; then
    run_ruff check scripts tools
    python_bin="$(resolve_python)"
    run_cmd "$python_bin" -m unittest discover -s scripts/tests
    if [ "$run_tests" -eq 1 ]; then
        run_cmd "$python_bin" -m unittest discover -s tools/identity_audio_bench/tests
    fi
fi

if [ "$has_frontend" -eq 1 ]; then
    run_cmd npm --prefix ui run lint
    run_cmd npx --prefix ui vue-tsc --noEmit
    if [ "$run_tests" -eq 1 ]; then
        run_cmd npm --prefix ui run test:run
    fi
fi

if [ "$has_docs" -eq 1 ]; then
    if [ "$has_python" -eq 0 ]; then
        run_docs_gates
    elif [ "$run_tests" -eq 0 ]; then
        python_bin="$(resolve_python)"
        run_shell "PYTHONPATH=tools $python_bin -m identity_audio_bench freeze --check"
    fi
fi

if [ "$has_rust" -eq 1 ]; then
    run_cmd cargo clippy --workspace --all-targets --locked -- -D warnings
    run_cmd cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings
    if [ "$run_tests" -eq 1 ]; then
        run_cmd cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers
        run_cmd python3 scripts/ci/run_doctests_if_present.py
    fi
fi

echo "Puerta pre-push en verde."
