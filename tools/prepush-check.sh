#!/usr/bin/env bash
# prepush-check.sh — puerta previa al push por área afectada: las banderas de CI, en caliente.
#
#   tools/prepush-check.sh               puerta rápida según las áreas del diff
#   tools/prepush-check.sh --with-tests  añade nextest+doctests (rust), vitest (frontend) e identity_audio_bench (python)
#   tools/prepush-check.sh --force       fuerza la puerta Rust completa aunque el diff no toque Rust
#   tools/prepush-check.sh --dry-run     imprime áreas detectadas y comandos sin ejecutarlos
#
# Clasifica el diff contra el upstream (o contra origin/main / origin/dev si la
# rama no tiene upstream) en rust, frontend, python y docs:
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

repo="${PREPUSH_REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
cd "$repo"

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
    for gate in test_docs_consistency test_readme_claims test_agents_claims; do
        run_cmd "$python_bin" "scripts/tests/$gate.py"
    done
}

upstream="$(git rev-parse --abbrev-ref --symbolic-full-name '@{u}' 2>/dev/null || true)"
base=""
if [ -n "$upstream" ] && git rev-parse --verify --quiet "$upstream" >/dev/null 2>&1; then
    base="$upstream"
elif git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
    base="origin/main"
elif git rev-parse --verify --quiet origin/dev >/dev/null 2>&1; then
    base="origin/dev"
fi

has_rust=0
has_frontend=0
has_python=0
has_docs=0

if [ -n "$base" ]; then
    changed="$(git diff --name-only "$base...HEAD" 2>/dev/null || true)"
    if [ -n "$changed" ]; then
        while IFS= read -r path; do
            [ -z "$path" ] && continue
            matched=0
            case "$path" in
                src-tauri/*|crates/*|Cargo.toml|Cargo.lock|.cargo/*|.config/*|scripts/install_native_deps.sh|.github/workflows/ci.yml)
                    has_rust=1
                    matched=1
                    ;;
            esac
            case "$path" in
                ui/*|.github/workflows/ci.yml)
                    has_frontend=1
                    matched=1
                    ;;
            esac
            case "$path" in
                scripts/*|tools/*|ruff.toml|.github/workflows/ci.yml)
                    has_python=1
                    matched=1
                    ;;
            esac
            case "$path" in
                docs/*|*.md|AGENTS.md|GLOSSARY.md|.github/workflows/ci.yml|.github/workflows/docs-check.yml)
                    has_docs=1
                    matched=1
                    ;;
            esac
            if [ "$matched" -eq 0 ]; then
                has_rust=1
            fi
        done <<< "$changed"
    else
        has_rust=1
    fi
else
    echo "AVISO: no encuentro upstream, origin/main ni origin/dev; se ejecuta la puerta Rust completa." >&2
    has_rust=1
fi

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

if [ "$has_docs" -eq 1 ] && [ "$has_python" -eq 0 ]; then
    run_docs_gates
fi

if [ "$has_rust" -eq 1 ]; then
    run_cmd cargo clippy --workspace --all-targets --locked -- -D warnings
    if [ "$run_tests" -eq 1 ]; then
        run_cmd cargo nextest run --workspace --locked --no-fail-fast
        run_cmd cargo test --workspace --locked --doc
    fi
fi

echo "Puerta pre-push en verde."
