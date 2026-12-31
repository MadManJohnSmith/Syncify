#!/usr/bin/env bash
# lane-prune.sh — lista o elimina worktrees de carril ya fusionados.
#
#   tools/lane-prune.sh            dry-run: qué se podaría y con qué target
#   tools/lane-prune.sh --apply    elimina los worktrees y sus targets
#
# Solo entran worktrees cuyo HEAD ya es ancestro de origin/main, que no son el
# checkout principal ni el directorio actual y que están limpios (se toleran
# los symlinks de entorno `.venv`, `node_modules` y `ui/node_modules`). La poda
# se niega con un `cargo` vivo: sus binarios y el lock del target no son
# basura. Los worktrees con cambios sin commitear se conservan y se listan.
#
# No borra ramas. Haz `git fetch origin main` antes si el ref local está viejo.
set -euo pipefail

usage() {
    sed -n '2,15p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

apply=0
for arg in "$@"; do
    case "$arg" in
        --apply) apply=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Uso: tools/lane-prune.sh [--apply]" >&2; exit 2 ;;
    esac
done

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"

git rev-parse --verify --quiet origin/main >/dev/null \
    || { echo "No existe origin/main: ejecuta git fetch origin main." >&2; exit 1; }

if pgrep -x cargo >/dev/null 2>&1; then
    echo "Hay un cargo vivo: no se poda nada." >&2
    pgrep -a cargo >&2 || true
    exit 1
fi

main_worktree="$(git worktree list --porcelain | sed -n 's/^worktree //p' | head -n 1)"
main_worktree="$(cd "$main_worktree" && pwd -P)"
current="$(pwd -P)"

prune_paths=()
prune_branches=()
prune_targets=()
retained_paths=()
retained_branches=()
dirty_paths=()
stale_paths=()
unmerged=0
declare -A retained_targets=()

canonical_path() {
    local p="$1" parent
    if [ -d "$p" ]; then
        (cd "$p" && pwd -P)
        return 0
    fi
    parent="$(dirname "$p")"
    if [ -d "$parent" ]; then
        printf '%s/%s\n' "$(cd "$parent" && pwd -P)" "$(basename "$p")"
        return 0
    fi
    printf '%s\n' "$p"
}

is_retained_target() {
    local canon
    canon="$(canonical_path "$1")"
    [ -n "${retained_targets[$canon]+x}" ]
}

register_retained_targets() {
    local idx rpath rbranch base canon issue candidate old_nullglob
    for idx in "${!retained_paths[@]}"; do
        rpath="${retained_paths[$idx]}"
        rbranch="${retained_branches[$idx]:-}"
        base="$HOME/.cache/syncify-target-$(basename "$rpath")"
        canon="$(canonical_path "$base")"
        retained_targets["$canon"]=1

        if [ ! -d "$base" ]; then
            rbranch="${rbranch#refs/heads/}"
            issue="$(printf '%s' "$rbranch" | grep -oE '[0-9]{1,4}' | head -n 1 || true)"
            if [ -n "$issue" ]; then
                old_nullglob="$(shopt -p nullglob || true)"
                shopt -s nullglob
                for candidate in \
                    "$HOME/.cache/syncify-target-$issue" \
                    "$HOME/.cache/syncify-target-$issue"-* \
                    "$HOME/.cache/syncify-target-$issue"_*; do
                    if [ -d "$candidate" ]; then
                        canon="$(canonical_path "$candidate")"
                        retained_targets["$canon"]=1
                    fi
                done
                eval "$old_nullglob"
            fi
        fi
    done
}

target_for() {
    local path="$1" branch="$2" base issue candidate canon old_nullglob
    local matches=()
    local -A seen=()

    base="$HOME/.cache/syncify-target-$(basename "$path")"
    if [ -d "$base" ]; then
        if is_retained_target "$base"; then
            return 0
        fi
        printf '%s\n' "$base"
        return 0
    fi

    branch="${branch#refs/heads/}"
    issue="$(printf '%s' "$branch" | grep -oE '[0-9]{1,4}' | head -n 1 || true)"
    if [ -n "$issue" ]; then
        old_nullglob="$(shopt -p nullglob || true)"
        shopt -s nullglob
        for candidate in \
            "$HOME/.cache/syncify-target-$issue" \
            "$HOME/.cache/syncify-target-$issue"-* \
            "$HOME/.cache/syncify-target-$issue"_*; do
            [ -d "$candidate" ] || continue
            canon="$(canonical_path "$candidate")"
            [ -z "${seen[$canon]+x}" ] || continue
            seen["$canon"]=1
            if is_retained_target "$canon"; then
                continue
            fi
            matches+=("$candidate")
        done
        eval "$old_nullglob"

        if [ "${#matches[@]}" -eq 1 ]; then
            printf '%s\n' "${matches[0]}"
            return 0
        elif [ "${#matches[@]}" -gt 1 ]; then
            echo "AVISO: target ambiguo para $path (issue $issue); se omite: ${matches[*]}" >&2
            return 0
        fi
    fi
    return 0
}

has_unexpected_changes() {
    local path="$1" line
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        case "$line" in
            # Conservado solo para worktrees legados en commits anteriores a la
            # eliminación de las barras finales de .gitignore.
            "?? .venv"|"?? node_modules"|"?? ui/node_modules") ;;
            *) return 0 ;;
        esac
    done < <(git -C "$path" status --porcelain 2>/dev/null || true)
    return 1
}

while IFS=$'\t' read -r path head branch; do
    [ -n "$path" ] || continue
    if [ ! -d "$path" ]; then
        stale_paths+=("$path")
        echo "AVISO: worktree ausente en disco (se limpiará con git worktree prune): $path" >&2
        continue
    fi
    path="$(cd "$path" && pwd -P)"
    if [ "$path" = "$main_worktree" ] || [ "$path" = "$current" ]; then
        retained_paths+=("$path")
        retained_branches+=("$branch")
        continue
    fi
    if ! git merge-base --is-ancestor "$head" origin/main 2>/dev/null; then
        unmerged=$((unmerged + 1))
        retained_paths+=("$path")
        retained_branches+=("$branch")
        continue
    fi
    if has_unexpected_changes "$path"; then
        dirty_paths+=("$path")
        retained_paths+=("$path")
        retained_branches+=("$branch")
        continue
    fi
    prune_paths+=("$path")
    prune_branches+=("$branch")
done < <(
    git worktree list --porcelain | awk '
        /^worktree / { path = substr($0, 10) }
        /^HEAD /     { head = substr($0, 6) }
        /^branch /   { branch = substr($0, 8) }
        /^$/         { if (path != "") print path "\t" head "\t" branch; path = ""; head = ""; branch = "" }
        END          { if (path != "") print path "\t" head "\t" branch }
    '
)

retained_paths+=("$main_worktree" "$current")
retained_branches+=("" "")
register_retained_targets

for index in "${!prune_paths[@]}"; do
    prune_targets+=("$(target_for "${prune_paths[$index]}" "${prune_branches[$index]}")")
done

echo "Fusionados en origin/main y limpios: ${#prune_paths[@]}"
for index in "${!prune_paths[@]}"; do
    target="${prune_targets[$index]:-}"
    printf '  %s\n' "${prune_paths[$index]}"
    if [ -n "$target" ]; then
        printf '    target: %s\n' "$target"
    else
        printf '    target: sin mapear\n'
    fi
done

if [ "${#dirty_paths[@]}" -gt 0 ]; then
    echo
    echo "Conservados con cambios sin commitear: ${#dirty_paths[@]}"
    printf '  %s\n' "${dirty_paths[@]}"
fi

if [ "${#stale_paths[@]}" -gt 0 ]; then
    echo
    echo "Worktrees ausentes en disco (stale): ${#stale_paths[@]}"
    printf '  %s\n' "${stale_paths[@]}"
fi

echo
echo "Sin fusionar (se conservan): $unmerged"

if [ "$apply" -eq 0 ]; then
    echo "Dry-run: vuelve a ejecutar con --apply para eliminar los fusionados."
    exit 0
fi

if [ "${#prune_paths[@]}" -eq 0 ] && [ "${#stale_paths[@]}" -eq 0 ]; then
    echo "No hay nada que podar."
    exit 0
fi

if pgrep -x cargo >/dev/null 2>&1; then
    echo "Apareció un cargo vivo: no se poda nada." >&2
    pgrep -a cargo >&2 || true
    exit 1
fi

for index in "${!prune_paths[@]}"; do
    path="${prune_paths[$index]}"
    target="${prune_targets[$index]:-}"
    [ "$path" != "$main_worktree" ] || continue
    if has_unexpected_changes "$path"; then
        echo "Conservado (aparecieron cambios): $path" >&2
        continue
    fi
    echo "==> git worktree remove $path"
    git worktree remove --force "$path"
    if [ -n "$target" ] && [ -d "$target" ]; then
        if is_retained_target "$target"; then
            echo "AVISO: no borro un target perteneciente a un worktree conservado: $target" >&2
        else
            case "$target" in
                "$HOME"/.cache/syncify-target*)
                    echo "==> rm -rf $target"
                    rm -rf -- "$target"
                    ;;
                *)
                    echo "AVISO: no borro un target fuera de ~/.cache/syncify-target*: $target" >&2
                    ;;
            esac
        fi
    fi
done

git worktree prune
echo "Poda terminada."
