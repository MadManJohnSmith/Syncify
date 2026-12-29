#!/usr/bin/env bash
# Doctor de entorno: comprueba los prerrequisitos locales de las puertas del
# repo y avisa cuales quedaran solo para CI. Informativo: siempre sale 0.
#
# Motivo (retro 2026-11-11): webkit2gtk ausente costo un ciclo de CI de
# 33 min por un warning que el clippy local habria cazado, y el mismo
# diagnostico (venv, cargo, node_modules, OpenSSL) se repitio tres veces en
# hilos distintos de la misma semana.
set -u

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
repo_name="$(basename "$repo")"

fail=0
ok()   { printf '  ok     %s\n' "$1"; }
warn() { printf '  FALTA  %s\n' "$1"; fail=1; }

# --- Puertas Rust -----------------------------------------------------------
if command -v cargo >/dev/null 2>&1; then
  ok "cargo en PATH ($(cargo --version 2>/dev/null | head -1))"
else
  warn "cargo no esta en PATH: fmt, check, clippy y tests corren solo en CI"
fi

expected_rust=""
if [ -f "$repo/rust-toolchain.toml" ]; then
  expected_rust="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$repo/rust-toolchain.toml" | head -n 1)"
fi
if command -v rustc >/dev/null 2>&1; then
  rustc_version="$(rustc --version 2>/dev/null | awk '{print $2}')"
  if [ -n "$expected_rust" ]; then
    if [ "$rustc_version" = "$expected_rust" ]; then
      ok "rustc $rustc_version coincide con rust-toolchain.toml ($expected_rust)"
    else
      warn "rustc activo es ${rustc_version:-desconocido}, pero rust-toolchain.toml fija $expected_rust (instala con 'rustup toolchain install $expected_rust --component clippy --component rustfmt')"
    fi
  else
    ok "rustc en PATH (${rustc_version:-desconocido})"
  fi
else
  warn "rustc no esta en PATH (rust-toolchain.toml fija ${expected_rust:-toolchain del repo}): instala con rustup"
fi

if cargo clippy --version >/dev/null 2>&1; then
  ok "clippy instalado ($(cargo clippy --version 2>/dev/null | head -1))"
else
  warn "falta el componente clippy: instala con 'rustup component add clippy'"
fi

if cargo fmt --version >/dev/null 2>&1; then
  ok "rustfmt instalado ($(cargo fmt --version 2>/dev/null | head -1))"
else
  warn "falta el componente rustfmt: instala con 'rustup component add rustfmt'"
fi

if cargo nextest --version >/dev/null 2>&1; then
  ok "cargo-nextest instalado ($(cargo nextest --version 2>/dev/null | head -1))"
else
  warn "cargo-nextest no esta instalado: la suite (cargo nextest run) corre solo en CI; instala con 'cargo install cargo-nextest --locked'"
fi

if pkg-config --exists webkit2gtk-4.1 2>/dev/null && pkg-config --exists javascriptcoregtk-4.1 2>/dev/null; then
  ok "webkit2gtk-4.1 y javascriptcoregtk-4.1: check/clippy locales posibles"
else
  warn "webkit2gtk-4.1 o javascriptcoregtk-4.1: cargo check/clippy locales no compilan la app (instala los paquetes -devel de tu distro)"
fi

openssl_version=$(pkg-config --modversion openssl 2>/dev/null || true)
if [ -z "$openssl_version" ]; then
  warn "openssl no responde a pkg-config: openssl-sys no compilara"
elif [ "${openssl_version%%.*}" = "4" ]; then
  warn "pkg-config resuelve openssl $openssl_version, que openssl-sys rechaza: exporta PKG_CONFIG_PATH=/usr/lib/openssl-3/pkgconfig antes de pushear"
else
  ok "openssl $openssl_version via pkg-config"
fi

# --- Herramientas nativas de audio ------------------------------------------
if command -v flac >/dev/null 2>&1; then
  ok "flac en PATH ($(flac --version 2>/dev/null | head -1))"
else
  warn "falta flac en PATH: los tests de syncify-flac-writer fallan en local (instala el paquete flac de tu distro)"
fi

if command -v ffmpeg >/dev/null 2>&1; then
  ok "ffmpeg en PATH ($(ffmpeg -version 2>/dev/null | head -1))"
else
  warn "falta ffmpeg en PATH: los tests multimedia y de WebP animado fallan en local (instala el paquete ffmpeg de tu distro)"
fi

# --- Target de Rust ---------------------------------------------------------
# Un target por checkout fuera de tmpfs (retro 2026-11-19, R3): /tmp es un
# tmpfs de 12 GB que se llena y un target compartido mezcla fingerprints de
# otros worktrees. Es informativo: el default de los scripts ya lo respeta.
resolved_target="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$repo_name}"
probe="$resolved_target"
while [ ! -e "$probe" ] && [ "$probe" != "/" ]; do
  probe="$(dirname "$probe")"
done
target_fstype="$(stat -f -c %T "$probe" 2>/dev/null || true)"
if [ "$target_fstype" = "tmpfs" ]; then
  warn "CARGO_TARGET_DIR=$resolved_target cae en tmpfs: un build grande puede morir con ENOSPC (usa \$HOME/.cache/syncify-target-$repo_name)"
else
  ok "target de Rust en $resolved_target ($target_fstype)"
fi

shared_lane=""
while IFS= read -r worktree_path; do
  [ -n "$worktree_path" ] || continue
  [ "$worktree_path" = "$repo" ] && continue
  other_default="$HOME/.cache/syncify-target-$(basename "$worktree_path")"
  if [ "$other_default" = "$resolved_target" ]; then
    shared_lane="$worktree_path"
  fi
done < <(git -C "$repo" worktree list --porcelain 2>/dev/null | sed -n 's/^worktree //p')
if [ -n "$shared_lane" ]; then
  warn "otro worktree ($shared_lane) resuelve al mismo target: exporta un CARGO_TARGET_DIR distinto por carril"
fi

# --- Suite Python -----------------------------------------------------------
if [ -d "$repo/.venv" ]; then
  ok ".venv presente (suite: .venv/bin/python -m unittest discover -s scripts/tests)"
else
  warn "falta .venv: la suite Python pierde modulos con el python3 del sistema (405 de 428, 4 import errors)"
fi

expected_ruff=""
if [ -f "$repo/scripts/ci/ruff-version" ]; then
  expected_ruff="$(sed -n 's/#.*//; /^[[:space:]]*$/d; s/^[[:space:]]*//; s/[[:space:]]*$//; p' "$repo/scripts/ci/ruff-version" | head -n 1)"
fi
ruff_source=""
ruff_version=""
if [ -x "$repo/.venv/bin/ruff" ]; then
  ruff_source=".venv/bin/ruff"
  ruff_version="$("$repo/.venv/bin/ruff" --version 2>/dev/null | awk '{print $2}')"
elif [ -x "$repo/.venv/bin/python" ] && "$repo/.venv/bin/python" -m ruff --version >/dev/null 2>&1; then
  ruff_source=".venv/bin/python -m ruff"
  ruff_version="$("$repo/.venv/bin/python" -m ruff --version 2>/dev/null | awk '{print $2}')"
elif command -v ruff >/dev/null 2>&1; then
  ruff_source="ruff en PATH"
  ruff_version="$(ruff --version 2>/dev/null | awk '{print $2}')"
elif command -v python3 >/dev/null 2>&1 && python3 -m ruff --version >/dev/null 2>&1; then
  ruff_source="python3 -m ruff"
  ruff_version="$(python3 -m ruff --version 2>/dev/null | awk '{print $2}')"
fi

if [ -z "$ruff_source" ]; then
  if [ -n "$expected_ruff" ]; then
    warn "falta ruff (CI fija ruff==$expected_ruff): instala con '.venv/bin/python -m pip install ruff==$expected_ruff'"
  else
    warn "falta ruff: instala ruff en .venv"
  fi
elif [ -n "$expected_ruff" ]; then
  if [ "$ruff_version" = "$expected_ruff" ]; then
    ok "ruff $ruff_version ($ruff_source)"
  else
    warn "ruff ${ruff_version:-desconocido} ($ruff_source), pero CI fija ruff==$expected_ruff: instala con '.venv/bin/python -m pip install ruff==$expected_ruff'"
  fi
else
  ok "ruff ${ruff_version:-desconocido} ($ruff_source)"
fi

# --- UI y shell Tauri -------------------------------------------------------
if command -v node >/dev/null 2>&1; then
  node_version="$(node --version 2>/dev/null | head -1)"
  node_major="${node_version#v}"
  node_major="${node_major%%.*}"
  if [ "$node_major" = "20" ]; then
    ok "node $node_version (paridad con Node 20 de CI)"
  else
    warn "node ${node_version:-desconocido} en PATH, pero CI usa Node 20 (usa Node 20, p. ej. 'nvm use 20')"
  fi
else
  warn "falta node en PATH (CI usa Node 20): las puertas de UI y Tauri no arrancan"
fi

if command -v npm >/dev/null 2>&1; then
  ok "npm en PATH ($(npm --version 2>/dev/null | head -1))"
else
  warn "falta npm en PATH: instala Node 20 con npm para correr las puertas de UI"
fi

if [ -d "$repo/node_modules" ]; then
  ok "node_modules de la raiz (CLI tauri disponible)"
else
  warn "falta node_modules en la raiz: tauri dev falla con \"env: 'tauri': No such file or directory\" (npm ci)"
fi
if [ -d "$repo/ui/node_modules" ]; then
  ok "ui/node_modules presente"
else
  warn "falta ui/node_modules: las puertas de la UI no arrancan (npm --prefix ui ci)"
fi
if [ -d "$repo/ui/dist" ]; then
  ok "ui/dist presente (tauri::generate_context! listo para check/clippy)"
else
  warn "falta ui/dist: tauri::generate_context! panickea en check/clippy (construye con 'npm --prefix ui run build')"
fi

# --- Hooks de git -----------------------------------------------------------
hooks_path="$(git -C "$repo" config --get core.hooksPath 2>/dev/null || true)"
if [ "$hooks_path" = ".githooks" ] || [ "$hooks_path" = "./.githooks" ] || [ "$hooks_path" = "$repo/.githooks" ]; then
  ok "git core.hooksPath=$hooks_path (hooks versionados activos)"
else
  warn "git core.hooksPath no apunta a .githooks (actual: ${hooks_path:-sin configurar}): activa los hooks con 'git config core.hooksPath .githooks'"
fi

printf '\n'
if [ "$fail" -eq 0 ]; then
  echo "Entorno completo: todas las puertas pueden correr en local."
else
  echo "Entorno incompleto: lo marcado FALTA corre solo en CI. Instala lo que uses antes de pushear; el resto lo cubre CI."
fi
exit 0
