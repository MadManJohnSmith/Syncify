#!/usr/bin/env bash
# mutants.sh — mutation testing (cargo-mutants) de los crates de dominio.
#
#   tools/mutants.sh                 # todos los crates de la lista, informe en ~/.cache/syncify-mutants/<fecha>/
#   tools/mutants.sh --in-diff       # solo los mutantes de las líneas cambiadas frente a origin/main
#   tools/mutants.sh --no-gate <crate>  # ejecuta cargo-mutants sin lanzar la puerta (usado en matriz CI)
#   tools/mutants.sh syncify-lyrics-domain
#
# La puntuación de cada crate se compara con el suelo de
# scripts/ci/mutants_baseline.json (scripts/ci/mutants_gate.py); el informe
# MUTANTS.md lista los mutantes que sobreviven: los tests que faltan. Es la
# misma puerta del workflow nocturno .github/workflows/mutants.yml.
set -euo pipefail
# AGENTS.md recomienda exportar CARGO_TARGET_DIR para aislar el target de cada
# worktree. Aquí no: los `-j N` workers de cargo-mutants lo compartirían y
# competirían por los mismos artefactos, falseando cazados/timeouts. Sin la
# variable, cargo-mutants aísla el target de cada worker.
unset CARGO_TARGET_DIR
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
crates=(syncify-core-domain syncify-lyrics-domain syncify-metadata-domain syncify-fmp4-flac syncify-flac-writer)
out="${MUTANTS_OUT:-$HOME/.cache/syncify-mutants/$(date +%Y%m%d-%H%M%S)}"
jobs="${MUTANTS_JOBS:-4}"
in_diff=0
no_gate=0
selected=()
for arg in "$@"; do
  case "$arg" in
    --in-diff) in_diff=1 ;;
    --no-gate) no_gate=1 ;;
    -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) selected+=("$arg") ;;
  esac
done
[ ${#selected[@]} -gt 0 ] && crates=("${selected[@]}")
command -v cargo-mutants >/dev/null || { echo "falta cargo-mutants: cargo install --locked cargo-mutants@25.3.1" >&2; exit 2; }
mkdir -p "$out"
cd "$repo"
if [ "$in_diff" = 1 ]; then
  git diff origin/main... -- crates/ > "$out/diff.patch"
  [ -s "$out/diff.patch" ] || { echo "sin cambios en crates/ frente a origin/main"; exit 0; }
  # En modo diff no hay suelo: todo mutante superviviente en código cambiado es un test que falta.
  status=0; cargo mutants --workspace --in-diff "$out/diff.patch" -j "$jobs" --output "$out" || status=$?
  # 0 todo cazado, 2 sobrevivientes, 3 timeouts: ejecución completa. Otro código es un fallo real.
  case $status in 0|2|3) ;; *) echo "cargo-mutants terminó con $status: ejecución incompleta" >&2; exit "$status";; esac
  if [ "$no_gate" = 0 ]; then
    python3 "$repo/scripts/ci/mutants_gate.py" "$out" --report "$out/MUTANTS.md" >/dev/null || true
    echo "Informe: $out/MUTANTS.md"
  fi
  exit 0
fi
dirs=()
for crate in "${crates[@]}"; do
  mkdir -p "$out/$crate"
  log_file="$out/$crate/mutants.log"
  started_at=$SECONDS
  echo "==> cargo mutants: $crate (jobs=$jobs)"
  status=0
  cargo mutants -p "$crate" -j "$jobs" --no-shuffle --output "$out/$crate" 2>&1 | tee "$log_file" || status=$?
  elapsed=$((SECONDS - started_at))
  echo "<== cargo mutants: $crate (status=$status, ${elapsed}s)"
  case $status in 0|2|3) ;; *) echo "cargo-mutants ($crate) terminó con $status: ejecución incompleta" >&2; exit "$status";; esac
  dirs+=("$out/$crate")
done
if [ "$no_gate" = 1 ]; then
  exit 0
fi
python3 "$repo/scripts/ci/mutants_gate.py" "${dirs[@]}" --report "$out/MUTANTS.md"
