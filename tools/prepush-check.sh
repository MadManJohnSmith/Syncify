#!/usr/bin/env bash
# prepush-check.sh — puerta previa al push: las banderas de CI, en caliente.
#
#   tools/prepush-check.sh               comprueba las superficies tocadas contra upstream / origin/dev
#   tools/prepush-check.sh --with-tests  añade las suites de tests de las superficies tocadas
#   tools/prepush-check.sh --force       ejecuta todas las superficies aunque el diff sea parcial
#
# Clasifica los ficheros cambiados contra el upstream (o contra origin/dev si la
# rama no tiene upstream) en cuatro superficies (Rust, frontend, Python y docs)
# y ejecuta las puertas de cada superficie tocada:
#   - Rust:     cargo fmt --all -- --check + cargo clippy ... -D warnings
#               (--with-tests añade cargo nextest y doctests)
#   - Frontend: npm --prefix ui run lint + vue-tsc --noEmit
#               (--with-tests añade npm --prefix ui run test:run)
#   - Python:   ruff check --config ruff.toml scripts tools
#               (--with-tests añade unittest en scripts/tests y tools/identity_audio_bench/tests)
#   - Docs:     test_docs_consistency, test_readme_claims y test_agents_claims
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

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$PWD")}"

run_tests=0
force=0
for arg in "$@"; do
    case "$arg" in
        --with-tests) run_tests=1 ;;
        --force) force=1 ;;
        -h|--help)
            sed -n '2,32p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "Uso: tools/prepush-check.sh [--with-tests] [--force]" >&2
            exit 2
            ;;
    esac
done

resolve_python() {
    if [ -x "$repo/.venv/bin/python" ]; then
        echo "$repo/.venv/bin/python"
    else
        echo "AVISO: falta .venv/bin/python; se usa python3 y pueden faltar imports." >&2
        echo "python3"
    fi
}

run_ruff() {
    if [ -x "$repo/.venv/bin/ruff" ]; then
        "$repo/.venv/bin/ruff" "$@"
    elif [ -x "$repo/.venv/bin/python" ] && "$repo/.venv/bin/python" -m ruff --version >/dev/null 2>&1; then
        "$repo/.venv/bin/python" -m ruff "$@"
    elif command -v ruff >/dev/null 2>&1; then
        ruff "$@"
    elif command -v python3 >/dev/null 2>&1 && python3 -m ruff --version >/dev/null 2>&1; then
        python3 -m ruff "$@"
    else
        echo "ERROR: ruff no está disponible (.venv/bin/ruff, ruff en PATH o python3 -m ruff)." >&2
        return 1
    fi
}

run_docs_gates() {
    local python_bin
    python_bin="$(resolve_python)"
    for gate in test_docs_consistency test_readme_claims test_agents_claims; do
        echo "==> $python_bin scripts/tests/$gate.py"
        "$python_bin" "scripts/tests/$gate.py"
    done
}

run_rust_checks() {
    echo "==> cargo fmt --all -- --check"
    cargo fmt --all -- --check

    echo "==> cargo clippy --workspace --all-targets --locked -- -D warnings"
    cargo clippy --workspace --all-targets --locked -- -D warnings

    if [ "$run_tests" -eq 1 ]; then
        echo "==> cargo nextest run --workspace --locked --no-fail-fast"
        cargo nextest run --workspace --locked --no-fail-fast
        echo "==> cargo test --workspace --locked --doc"
        cargo test --workspace --locked --doc
    fi
}

run_frontend_checks() {
    echo "==> npm --prefix ui run lint"
    npm --prefix ui run lint

    echo "==> npx --prefix ui vue-tsc --noEmit"
    (cd "$repo/ui" && npx vue-tsc --noEmit)

    if [ "$run_tests" -eq 1 ]; then
        echo "==> npm --prefix ui run test:run"
        npm --prefix ui run test:run
    fi
}

run_python_checks() {
    echo "==> ruff check --config ruff.toml scripts tools"
    run_ruff check --config "$repo/ruff.toml" scripts tools

    if [ "$run_tests" -eq 1 ]; then
        local python_bin
        python_bin="$(resolve_python)"
        echo "==> $python_bin -m unittest discover -s scripts/tests -p 'test_*.py'"
        "$python_bin" -m unittest discover -s scripts/tests -p 'test_*.py'
        echo "==> $python_bin -m unittest discover -s tools/identity_audio_bench/tests -p 'test_*.py'"
        "$python_bin" -m unittest discover -s tools/identity_audio_bench/tests -p 'test_*.py'
    fi
}

upstream="$(git rev-parse --abbrev-ref --symbolic-full-name '@{u}' 2>/dev/null || true)"
base="${upstream:-origin/dev}"

need_rust=0
need_frontend=0
need_python=0
need_docs=0

if [ "$force" -eq 1 ]; then
    need_rust=1
    need_frontend=1
    need_python=1
    need_docs=1
elif git rev-parse --verify --quiet "$base" >/dev/null; then
    changed="$(git diff --name-only "$base...HEAD" 2>/dev/null || true)"
    if [ -n "$changed" ]; then
        while IFS= read -r path; do
            [ -z "$path" ] && continue
            case "$path" in
                src-tauri/*|crates/*|Cargo.toml|Cargo.lock|.cargo/*|.config/nextest.toml|scripts/install_native_deps.sh|.github/workflows/ci.yml)
                    need_rust=1
                    ;;
            esac
            case "$path" in
                ui/*|.github/workflows/ci.yml)
                    need_frontend=1
                    ;;
            esac
            case "$path" in
                scripts/*|tools/*|ruff.toml|.github/workflows/ci.yml)
                    need_python=1
                    ;;
            esac
            case "$path" in
                docs/*|*.md|AGENTS.md|GLOSSARY.md|.github/workflows/ci.yml|.github/workflows/docs-check.yml)
                    need_docs=1
                    ;;
            esac
        done <<< "$changed"
    fi
    if [ "$need_rust" -eq 0 ] && [ "$need_frontend" -eq 0 ] && [ "$need_python" -eq 0 ] && [ "$need_docs" -eq 0 ]; then
        echo "AVISO: sin superficies clasificadas en el diff contra $base; se ejecuta la puerta completa." >&2
        need_rust=1
        need_frontend=1
        need_python=1
        need_docs=1
    fi
else
    echo "AVISO: no encuentro $base; se ejecuta la puerta completa." >&2
    need_rust=1
    need_frontend=1
    need_python=1
    need_docs=1
fi

if [ "$need_docs" -eq 1 ] && [ "$need_rust" -eq 0 ] && [ "$need_frontend" -eq 0 ] && [ "$need_python" -eq 0 ]; then
    echo "==> diff contra $base solo toca docs: se saltan Rust, frontend y Python"
    echo "    (usa --force para forzarlos)"
    run_docs_gates
    echo "Puerta pre-push de docs en verde."
    exit 0
fi

if [ "$need_rust" -eq 1 ]; then
    run_rust_checks
fi

if [ "$need_frontend" -eq 1 ]; then
    run_frontend_checks
fi

if [ "$need_python" -eq 1 ]; then
    run_python_checks
fi

if [ "$need_docs" -eq 1 ]; then
    run_docs_gates
fi

echo "Puerta pre-push en verde."
