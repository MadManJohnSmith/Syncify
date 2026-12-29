#!/usr/bin/env bash
# vm-gate.sh — puerta determinista y fail-fast para la VM cloud-build y Linux local.
#
#   tools/vm-gate.sh [MODO] [OPCIONES]
#
# Modos (por defecto: --auto):
#   --auto           Detecta áreas (rust, frontend, python, docs) desde git diff
#                    contra origin/main (o HEAD~1); fallback a todas si está vacío
#                    o hay rutas desconocidas (misma filosofía que resolve_areas.py).
#   --full           Ejecuta las cuatro áreas (rust, frontend, python, docs).
#   --fe-only        Solo área frontend.
#   --rust-only      Solo área rust.
#   --python-only    Solo área python.
#   --docs-only      Solo área docs.
#
# Opciones:
#   --bootstrap      Prepara .venv y ui/node_modules desde la caché compartida
#                    $HOME/.cache/syncify-vm-env/ (claveada por sha256 de
#                    scripts/requirements.txt y ui/package-lock.json).
#   --update-claims  Corre tools/update-agents-claims.sh en lugar de --check.
#   --dry-run        Muestra las áreas resueltas y el plan exacto sin ejecutar nada.
#   --base <ref>     Referencia base explícita para --auto (por defecto origin/main o HEAD~1).
#   -h, --help       Muestra esta ayuda.
set -euo pipefail

usage() {
    sed -n '2,23p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

script_repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="${VM_GATE_REPO_ROOT:-$script_repo}"
cd "$repo"

resolve_repo_file() {
    local rel="$1"
    if [ -f "$repo/$rel" ]; then
        printf '%s' "$repo/$rel"
    else
        printf '%s' "$script_repo/$rel"
    fi
}

mode="auto"
bootstrap=0
update_claims=0
dry_run=0
base_override=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --auto) mode="auto" ;;
        --full) mode="full" ;;
        --fe-only) mode="fe-only" ;;
        --rust-only) mode="rust-only" ;;
        --python-only) mode="python-only" ;;
        --docs-only) mode="docs-only" ;;
        --bootstrap) bootstrap=1 ;;
        --update-claims) update_claims=1 ;;
        --dry-run) dry_run=1 ;;
        --base)
            shift
            if [ "$#" -eq 0 ]; then
                echo "Falta argumento para --base" >&2
                exit 2
            fi
            base_override="$1"
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Argumento desconocido: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

sha256_file() {
    local file="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$file" | awk '{print $1}'
    else
        shasum -a 256 "$file" | awk '{print $1}'
    fi
}

activate_node_if_fnm() {
    if [ "$dry_run" -eq 1 ]; then
        return 0
    fi
    if [ -d "$HOME/.local/share/fnm" ]; then
        export PATH="$HOME/.local/share/fnm:$PATH"
    fi
    if command -v fnm >/dev/null 2>&1; then
        eval "$(fnm env)" >/dev/null 2>&1 || true
        fnm use 20 >/dev/null 2>&1 || true
    fi
}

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

# ── 1. Resolver áreas ──────────────────────────────────────────────────

run_rust=0
run_frontend=0
run_python=0
run_docs=0
auto_base=""
auto_base_missing=0

resolve_auto_base() {
    auto_base=""
    auto_base_missing=0
    if [ -n "$base_override" ]; then
        if git rev-parse --verify --quiet "$base_override" >/dev/null 2>&1; then
            auto_base="$base_override"
        else
            echo "AVISO: no encuentro la base '$base_override'; fallback a todas las áreas." >&2
            auto_base_missing=1
        fi
    elif git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
        auto_base="origin/main"
    elif git rev-parse --verify --quiet HEAD~1 >/dev/null 2>&1; then
        auto_base="HEAD~1"
    else
        auto_base_missing=1
    fi
}

collect_changed_files() {
    local files=""
    if [ "$auto_base_missing" -eq 0 ] && [ -n "$auto_base" ]; then
        if [ "$auto_base" = "HEAD~1" ]; then
            files="$(git diff --name-only HEAD~1..HEAD 2>/dev/null || true)"
        else
            files="$(git diff --name-only "$auto_base...HEAD" 2>/dev/null || git diff --name-only "$auto_base..HEAD" 2>/dev/null || true)"
        fi
    fi

    local wt_unstaged wt_staged wt_untracked
    wt_unstaged="$(git diff --name-only 2>/dev/null || true)"
    wt_staged="$(git diff --cached --name-only 2>/dev/null || true)"
    wt_untracked="$(git ls-files --others --exclude-standard 2>/dev/null || true)"

    printf '%s\n%s\n%s\n%s\n' "$files" "$wt_unstaged" "$wt_staged" "$wt_untracked" \
        | sed '/^$/d' | sort -u
}

case "$mode" in
    full)
        run_rust=1; run_frontend=1; run_python=1; run_docs=1
        ;;
    fe-only)
        run_frontend=1
        ;;
    rust-only)
        run_rust=1
        ;;
    python-only)
        run_python=1
        ;;
    docs-only)
        run_docs=1
        ;;
    auto)
        resolve_auto_base
        classify_helper="$(resolve_repo_file "scripts/ci/classify_areas.py")"
        filters_file="$(resolve_repo_file ".github/filters.yml")"
        if [ "$auto_base_missing" -eq 1 ]; then
            classified="$(python3 "$classify_helper" --filters "$filters_file" --base-missing)"
        else
            changed="$(collect_changed_files)"
            classified="$(python3 "$classify_helper" --filters "$filters_file" --stdin <<< "$changed")"
        fi
        for area in $classified; do
            case "$area" in
                rust) run_rust=1 ;;
                frontend) run_frontend=1 ;;
                python) run_python=1 ;;
                docs) run_docs=1 ;;
            esac
        done
        ;;
esac

areas_list=()
[ "$run_rust" -eq 1 ] && areas_list+=("rust")
[ "$run_frontend" -eq 1 ] && areas_list+=("frontend")
[ "$run_python" -eq 1 ] && areas_list+=("python")
[ "$run_docs" -eq 1 ] && areas_list+=("docs")

echo "vm-gate: mode=$mode areas=${areas_list[*]}${auto_base:+ base=$auto_base}"

# ── 2. Bootstrap de entorno compartido (--bootstrap) ───────────────────

bootstrap_env() {
    local cache_root="${VM_ENV_CACHE_DIR:-$HOME/.cache/syncify-vm-env}"
    local req_file="$repo/scripts/requirements.txt"
    local lock_file="$repo/ui/package-lock.json"

    local ruff_version_file ruff_version
    ruff_version_file="$(resolve_repo_file "scripts/ci/ruff-version")"
    ruff_version="$(sed -n 's/#.*//; /^[[:space:]]*$/d; s/^[[:space:]]*//; s/[[:space:]]*$//; p' "$ruff_version_file" | head -n 1)"

    if [ -f "$req_file" ]; then
        local req_hash venv_cache
        req_hash="$(sha256_file "$req_file")"
        venv_cache="$cache_root/venv-$req_hash"
        echo "==> bootstrap .venv -> $venv_cache"
        if [ "$dry_run" -eq 0 ]; then
            mkdir -p "$cache_root"
            if [ ! -f "$venv_cache/.ready" ]; then
                local tmp_venv="$cache_root/.tmp-venv-$req_hash-$$"
                rm -rf "$tmp_venv"
                python3 -m venv "$tmp_venv"
                "$tmp_venv/bin/pip" install --disable-pip-version-check -q -r "$req_file" "ruff==$ruff_version"
                touch "$tmp_venv/.ready"
                if ! mv "$tmp_venv" "$venv_cache" 2>/dev/null; then
                    rm -rf "$tmp_venv"
                fi
            elif [ ! -x "$venv_cache/bin/ruff" ]; then
                "$venv_cache/bin/pip" install --disable-pip-version-check -q "ruff==$ruff_version"
            fi
            if [ -L "$repo/.venv" ] || [ ! -e "$repo/.venv" ]; then
                ln -sfn "$venv_cache" "$repo/.venv"
            else
                echo "  ok     .venv local ya existe (no es symlink; se conserva)"
            fi
        fi
    fi

    if [ -f "$lock_file" ]; then
        local npm_hash npm_cache
        npm_hash="$(sha256_file "$lock_file")"
        npm_cache="$cache_root/ui-node-modules-$npm_hash"
        echo "==> bootstrap ui/node_modules -> $npm_cache"
        if [ "$dry_run" -eq 0 ]; then
            activate_node_if_fnm
            mkdir -p "$cache_root"
            if [ ! -f "$npm_cache/.ready" ]; then
                local tmp_npm="$cache_root/.tmp-npm-$npm_hash-$$"
                rm -rf "$tmp_npm"
                mkdir -p "$tmp_npm"
                cp "$repo/ui/package.json" "$lock_file" "$tmp_npm/"
                (cd "$tmp_npm" && npm ci)
                touch "$tmp_npm/node_modules/.ready"
                if ! mv "$tmp_npm/node_modules" "$npm_cache" 2>/dev/null; then
                    rm -rf "$tmp_npm"
                else
                    rm -rf "$tmp_npm"
                fi
            fi
            if [ -L "$repo/ui/node_modules" ] || [ ! -e "$repo/ui/node_modules" ]; then
                ln -sfn "$npm_cache" "$repo/ui/node_modules"
            else
                echo "  ok     ui/node_modules local ya existe (no es symlink; se conserva)"
            fi
        fi
    fi
}

if [ "$bootstrap" -eq 1 ]; then
    bootstrap_env
fi

# ── 3. Entorno de Rust (exports automáticos + sccache) ─────────────────

# Exportar cargo siempre para que Paso 8 (update-agents-claims.sh -> cargo metadata)
# funcione también en --docs-only/--fe-only/--python-only en shells no-login de la VM.
if [ -d "$HOME/.cargo/bin" ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

if [ "$run_rust" -eq 1 ]; then
    export SYNCIFY_ANIMATED_WEBP_E2E=0
    rust_toolchain_file="$(resolve_repo_file "rust-toolchain.toml")"
    default_rust_toolchain=""
    if [ -f "$rust_toolchain_file" ]; then
        default_rust_toolchain="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$rust_toolchain_file" | head -n 1)"
    fi
    if [ -n "${RUSTUP_TOOLCHAIN:-}" ]; then
        export RUSTUP_TOOLCHAIN
    elif [ -n "$default_rust_toolchain" ]; then
        export RUSTUP_TOOLCHAIN="$default_rust_toolchain"
    fi
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$PWD")}"
    if command -v sccache >/dev/null 2>&1; then
        toplevel="$(git rev-parse --show-toplevel 2>/dev/null || printf '%s' "$repo")"
        export RUSTC_WRAPPER=sccache
        export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-20G}"
        export SCCACHE_BASEDIRS="$toplevel"
        export SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH
    fi
fi

if [ "$run_frontend" -eq 1 ]; then
    activate_node_if_fnm
fi

# ── 4. Ejecución estricta en orden fail-fast ───────────────────────────

# Paso 1: cargo fmt (fail-fast en segundos)
if [ "$run_rust" -eq 1 ]; then
    run_cmd cargo fmt --all -- --check
fi

# Paso 2: ruff (errores reales en scripts/ y tools/)
if [ "$run_python" -eq 1 ]; then
    if [ "$dry_run" -eq 1 ] || [ -x "$repo/.venv/bin/ruff" ]; then
        run_cmd .venv/bin/ruff check scripts tools
    elif command -v ruff >/dev/null 2>&1; then
        echo "AVISO: falta .venv/bin/ruff; se usa ruff del PATH." >&2
        run_cmd ruff check scripts tools
    else
        run_cmd .venv/bin/ruff check scripts tools
    fi
fi

# Paso 3: Frontend (lint + build/vue-tsc + vitest)
if [ "$run_frontend" -eq 1 ]; then
    run_cmd npm --prefix ui run lint
    run_cmd npm --prefix ui run build
    run_cmd npm --prefix ui run test:run
fi

# Paso 4: Tests Python + banco de identidad por audio (o freeze en --docs-only)
if [ "$run_python" -eq 1 ] || [ "$run_docs" -eq 1 ]; then
    if [ "$dry_run" -eq 1 ] || [ -x "$repo/.venv/bin/python" ]; then
        py_bin=".venv/bin/python"
    else
        echo "AVISO: falta .venv/bin/python; se usa python3 y pueden faltar imports." >&2
        py_bin="python3"
    fi
    run_cmd "$py_bin" -m unittest discover -s scripts/tests
    if [ "$run_python" -eq 1 ]; then
        run_cmd "$py_bin" -m unittest discover -s tools/identity_audio_bench/tests
    else
        run_shell "PYTHONPATH=tools $py_bin -m identity_audio_bench freeze --check"
    fi
fi

# Paso 5: cargo clippy estricto
if [ "$run_rust" -eq 1 ]; then
    if [ "$run_frontend" -eq 0 ] && [ "$dry_run" -eq 0 ] && [ ! -d "$repo/ui/dist" ]; then
        activate_node_if_fnm
        echo "==> ui/dist ausente: construyendo frontend para tauri::generate_context!()"
        npm --prefix ui run build
    fi
    run_cmd cargo clippy --workspace --all-targets --locked -- -D warnings
    run_cmd cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings
fi

# Paso 6: Precompilar fuera de unshare (compat con sccache en 127.0.0.1) y
# ejecutar una sola pasada offline de nextest dentro de unshare -rn.
if [ "$run_rust" -eq 1 ]; then
    offline_nextest="unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers --offline'"
    if [ "$dry_run" -eq 1 ]; then
        run_cmd cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run
        echo "==> $offline_nextest"
    elif unshare -rn sh -c 'ip link set lo up' >/dev/null 2>&1; then
        run_cmd cargo nextest run --workspace --locked --features syncify-tauri/test-helpers --no-run
        run_shell "$offline_nextest"
    else
        echo "AVISO: unshare -rn no está disponible en este entorno; ejecutando nextest sin aislamiento de red." >&2
        run_cmd cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers
    fi
fi

# Paso 7: doctests y batch_50 serializado
if [ "$run_rust" -eq 1 ]; then
    run_cmd python3 scripts/ci/run_doctests_if_present.py
    run_cmd cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1
fi

# Paso 8: cifras de AGENTS.md
if [ "$update_claims" -eq 1 ]; then
    run_cmd tools/update-agents-claims.sh
else
    run_cmd tools/update-agents-claims.sh --check
fi

if [ "$dry_run" -eq 1 ]; then
    echo "vm-gate: dry-run completado."
else
    echo "vm-gate: todas las puertas en verde."
fi
