"""Dos ratchets de #259: `#[allow(` en produccion y asserts de copy en specs de vistas.

Siguen el patron de `test_silent_write_ratchet.py`: un BASELINE que solo puede
bajar (`assertLessEqual`) y una guardia inversa que falla si el patron deja de
aparecer (el ratchet dejaria de vigilar nada).

Las dos cifras se midieron el 2026-12-11, ANTES de las podas #254 (specs de
copy) y #256 (`#[allow]` justificados): el dueno autorizo congelar hoy y
recalcular tras ellas. Una poda que baje el recuento obliga a bajar BASELINE en
el mismo PR; subirlo exige justificarlo en la revision.
"""

import functools
import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]

# --- Ratchet 1: `#[allow(` en codigo Rust de produccion -----------------------

# Suelo medido sobre `src-tauri/src` y `crates/*/src`, sin ficheros de test ni
# items `#[cfg(test)]`. Cuenta cada lint individual dentro de `#[allow(...)]` y
# `#![allow(...)]` (43 lints en 33 bloques antes de quemar 3 lints de crate en
# `src-tauri/src/lib.rs`, bajado a 40). `INNER_ALLOW_BASELINE` fija ademas un
# techo independiente para `#![allow(...)]` a nivel de crate/modulo (11 -> 8)
# para que los allows de crate no puedan crecer al podar allows de item.
ALLOW_BASELINE = 40
INNER_ALLOW_BASELINE = 8
ALLOW_ATTR_PATTERN = re.compile(r"#\s*(!?)\s*\[\s*allow\s*\(([^)]*)\)\s*\]")
CFG_TEST_PATTERN = re.compile(r"#\s*\[\s*cfg\s*\(\s*(?:all\s*\(\s*)?test\b")
CFG_TEST_OUT_OF_LINE_MOD = re.compile(
    r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;"
)
INNER_CFG_TEST = re.compile(r"#\s*!\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
CHAR_LITERAL = re.compile(
    r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^\\'\n])'"
)
SPECIAL_CHAR = re.compile(r"[/\"'rb]")
RAW_STRING_OPEN = re.compile(r'(?:br|rb|r)(#*)"')
TEST_FILE_NAMES = re.compile(r"(?:^|_)tests?\.rs$")
TEST_DIRS = {"tests", "benches", "examples"}


def mask_rust(text: str) -> str:
    """Sustituye comentarios y literales por espacios (conserva saltos y longitud).

    Asi un `#[allow(` en un doc-comment o un `{` dentro de una cadena no cuentan
    ni desequilibran el emparejado de llaves.
    """
    out = list(text)
    i, n = 0, len(text)

    def blank(start: int, end: int) -> None:
        for k in range(start, end):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        special = SPECIAL_CHAR.search(text, i)
        if special is None:
            break
        i = special.start()
        two = text[i : i + 2]
        if two == "//":
            end = text.find("\n", i)
            end = n if end < 0 else end
            blank(i, end)
            i = end
        elif two == "/*":
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
        elif text[i] in "rb" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")) and (
            raw := RAW_STRING_OPEN.match(text, i)
        ):
            closing = '"' + raw.group(1)
            end = text.find(closing, raw.end())
            end = n if end < 0 else end + len(closing)
            blank(i, end)
            i = end
        elif text[i] == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            blank(i, j + 1)
            i = j + 1
        elif text[i] == "'" and (char := CHAR_LITERAL.match(text, i)):
            blank(i, char.end())
            i = char.end()
        else:
            i += 1
    return "".join(out)


def _item_end(masked: str, start: int) -> int:
    """Fin del item que empieza en `start` (tras sus atributos): `;` o bloque `{..}`."""
    depth_brackets, i, n = 0, start, len(masked)
    while i < n:
        c = masked[i]
        if c in "([":
            depth_brackets += 1
        elif c in ")]":
            depth_brackets -= 1
        elif c == ";" and depth_brackets <= 0:
            return i + 1
        elif c == "{" and depth_brackets <= 0:
            depth = 1
            i += 1
            while i < n and depth:
                depth += (masked[i] == "{") - (masked[i] == "}")
                i += 1
            return i
        i += 1
    return n


def strip_cfg_test_items(masked: str) -> str:
    """Quita los items `#[cfg(test)]` (modulos, fns, impls, `use`...) del texto enmascarado."""
    chars = list(masked)
    for match in CFG_TEST_PATTERN.finditer(masked):
        attr_close = masked.find("]", match.start())
        if attr_close < 0:
            continue
        # Saltar atributos apilados entre `#[cfg(test)]` y el item.
        cursor = attr_close + 1
        while True:
            stacked = re.compile(r"\s*#\s*\[").match(masked, cursor)
            if not stacked:
                break
            cursor = masked.find("]", stacked.end()) + 1
        end = _item_end(masked, cursor)
        for k in range(match.start(), end):
            if chars[k] != "\n":
                chars[k] = " "
    return "".join(chars)


def iter_allow_attributes(masked: str) -> list[tuple[bool, list[str]]]:
    """Devuelve `(es_inner, [lints...])` para cada `#[allow(...)]` / `#![allow(...)]`."""
    attributes: list[tuple[bool, list[str]]] = []
    for match in ALLOW_ATTR_PATTERN.finditer(masked):
        is_inner = bool(match.group(1))
        lints: list[str] = []
        for raw_token in match.group(2).split(","):
            token = raw_token.strip()
            if not token or "=" in token:
                continue
            lints.append(re.sub(r"\s+", "", token))
        attributes.append((is_inner, lints))
    return attributes


def count_production_allows(text: str) -> int:
    masked = mask_rust(text)
    if INNER_CFG_TEST.search(masked):
        return 0
    cleaned = strip_cfg_test_items(masked)
    return sum(len(lints) for _, lints in iter_allow_attributes(cleaned))


def count_inner_production_allows(text: str) -> int:
    masked = mask_rust(text)
    if INNER_CFG_TEST.search(masked):
        return 0
    cleaned = strip_cfg_test_items(masked)
    return sum(len(lints) for is_inner, lints in iter_allow_attributes(cleaned) if is_inner)


@functools.lru_cache(maxsize=1)
def _masked_rust_production_files() -> tuple[tuple[Path, str], ...]:
    roots = [REPO_ROOT / "src-tauri" / "src", *sorted(REPO_ROOT.glob("crates/*/src"))]
    masked_files: list[tuple[Path, str]] = []
    for root in roots:
        for path in sorted(root.rglob("*.rs")):
            relative = path.relative_to(root)
            if TEST_FILE_NAMES.search(path.name) or TEST_DIRS & set(relative.parts[:-1]):
                continue
            masked_files.append((path, mask_rust(path.read_text(encoding="utf-8"))))
    # `#[cfg(test)] mod nombre;` declara un modulo de test en otro fichero.
    test_modules = set()
    for path, masked in masked_files:
        for match in CFG_TEST_OUT_OF_LINE_MOD.finditer(masked):
            test_modules.add((path.parent, match.group(1)))
    return tuple(
        (path, masked)
        for path, masked in masked_files
        if (path.parent, path.stem) not in test_modules
        and (path.parent.parent, path.parent.name) not in test_modules
    )


def _rust_production_files() -> list[Path]:
    return [path for path, _ in _masked_rust_production_files()]


@functools.lru_cache(maxsize=1)
def _production_allow_site_tables() -> tuple[
    tuple[tuple[str, int], ...], tuple[tuple[str, int], ...]
]:
    all_sites: list[tuple[str, int]] = []
    inner_sites: list[tuple[str, int]] = []
    for path, masked in _masked_rust_production_files():
        if INNER_CFG_TEST.search(masked):
            continue
        cleaned = strip_cfg_test_items(masked)
        attrs = iter_allow_attributes(cleaned)
        total = sum(len(lints) for _, lints in attrs)
        inner = sum(len(lints) for is_inner, lints in attrs if is_inner)
        rel = path.relative_to(REPO_ROOT).as_posix()
        if total:
            all_sites.append((rel, total))
        if inner:
            inner_sites.append((rel, inner))
    return tuple(all_sites), tuple(inner_sites)


def _production_allow_sites() -> list[tuple[str, int]]:
    return list(_production_allow_site_tables()[0])


def _inner_production_allow_sites() -> list[tuple[str, int]]:
    return list(_production_allow_site_tables()[1])


# --- Ratchet 2: `toContain(` con texto literal en specs de vistas -------------

# Suelo medido el 2026-12-14 en `ui/src/__tests__/views/`. Es el proxy elegido
# por el dueno (#259, decisiones cerradas 2026-12-04): cada `toContain` con una
# cadena literal congela copy de la interfaz en un test.
COPY_BASELINE = 493
VIEWS_SPEC_DIR = REPO_ROOT / "ui" / "src" / "__tests__" / "views"
COPY_PATTERN = re.compile(r"\.toContain\(\s*(?:'|\"|`)")


def _copy_assert_sites() -> list[tuple[str, int]]:
    sites = []
    for path in sorted(VIEWS_SPEC_DIR.rglob("*.ts")):
        count = len(COPY_PATTERN.findall(path.read_text(encoding="utf-8")))
        if count:
            sites.append((path.relative_to(REPO_ROOT).as_posix(), count))
    return sites


class ProductionAllowRatchetTests(unittest.TestCase):
    def test_production_allows_do_not_grow(self) -> None:
        sites = _production_allow_sites()
        total = sum(count for _, count in sites)
        top = ", ".join(f"{p} ({c})" for p, c in sorted(sites, key=lambda s: -s[1])[:5])
        self.assertLessEqual(
            total,
            ALLOW_BASELINE,
            f"hay {total} `#[allow(` en codigo Rust de produccion y el suelo del "
            f"ratchet es {ALLOW_BASELINE} (mas afectados: {top}). Quita el allow "
            "(arregla el lint o borra el codigo muerto) en vez de silenciarlo. Si "
            "una poda baja el recuento, baja ALLOW_BASELINE en "
            "scripts/tests/test_allow_and_copy_ratchets.py; el suelo solo puede bajar.",
        )

    def test_the_pattern_is_still_present_somewhere(self) -> None:
        """Si el patron desaparece, el ratchet dejo de vigilar nada."""
        self.assertGreater(
            sum(count for _, count in _production_allow_sites()),
            0,
            "el patron ya no aparece: revisa si el ratchet sigue siendo valido",
        )

    def test_the_floor_is_not_stale(self) -> None:
        """Guardia inversa: bajar el recuento sin bajar el suelo dejaria holgura."""
        total = sum(count for _, count in _production_allow_sites())
        self.assertGreaterEqual(
            total,
            ALLOW_BASELINE,
            f"el recuento ({total}) bajo del suelo ({ALLOW_BASELINE}): baja "
            "ALLOW_BASELINE para que el ratchet no deje holgura que se pueda "
            "volver a llenar sin que nadie lo vea.",
        )

    def test_inner_production_allows_do_not_grow(self) -> None:
        sites = _inner_production_allow_sites()
        total = sum(count for _, count in sites)
        detail = ", ".join(f"{p} ({c})" for p, c in sorted(sites, key=lambda s: -s[1])) or "ninguno"
        self.assertLessEqual(
            total,
            INNER_ALLOW_BASELINE,
            f"hay {total} lints en `#![allow(...)]` de crate/modulo en produccion "
            f"({detail}) y el techo es {INNER_ALLOW_BASELINE}. No anadas nuevos "
            "lints a `#![allow(...)]` (ni siquiera si bajan los `#[allow(...)]` "
            "de item); arregla el lint o baja INNER_ALLOW_BASELINE si quemas uno.",
        )

    def test_inner_allow_floor_is_not_stale(self) -> None:
        """Guardia inversa para el techo de `#![allow(...)]` de crate/modulo."""
        total = sum(count for _, count in _inner_production_allow_sites())
        self.assertGreaterEqual(
            total,
            INNER_ALLOW_BASELINE,
            f"el recuento de `#![allow(...)]` ({total}) bajo del suelo "
            f"({INNER_ALLOW_BASELINE}): baja INNER_ALLOW_BASELINE para no dejar holgura.",
        )


class MaskerTests(unittest.TestCase):
    """El contador depende del enmascarado: sus bordes se fijan aqui."""

    def test_ignores_comments_strings_and_cfg_test_items(self) -> None:
        source = '''
#[allow(dead_code)]
fn prod() {}
// #[allow(unused)] en un comentario
/// #[allow(unused)] en un doc-comment
const S: &str = "#[allow(unused)] { en una cadena";
const R: &str = r#"#[allow(unused)] }"#;
const C: char = '{';
#[cfg(test)]
mod tests {
    #[allow(dead_code)]
    fn helper() { let _ = "}"; }
}
#[cfg(test)]
#[allow(unused)]
use std::fmt;
#![allow(clippy::too_many_arguments)]
fn tail<'a>(x: &'a str) {}
#[allow(unused)]
fn after() {}
'''
        self.assertEqual(count_production_allows(source), 3)

    def test_file_level_cfg_test_is_all_test_code(self) -> None:
        self.assertEqual(count_production_allows("#![cfg(test)]\n#[allow(dead_code)]\nfn a() {}"), 0)
        self.assertEqual(
            count_inner_production_allows("#![cfg(test)]\n#![allow(dead_code)]\nfn a() {}"),
            0,
        )

    def test_counts_each_lint_in_multi_lint_and_inner_blocks(self) -> None:
        sample = "#![allow(clippy::too_many_arguments, dead_code, clippy::unwrap_used)]\n"
        self.assertEqual(count_production_allows(sample), 3)
        self.assertEqual(count_inner_production_allows(sample), 3)

        mixed = (
            sample
            + "#[allow(dead_code, unused_variables)]\n"
            + "fn prod() {}\n"
        )
        self.assertEqual(count_production_allows(mixed), 5)
        self.assertEqual(count_inner_production_allows(mixed), 3)

    def test_handles_multiline_trailing_commas_comments_and_reason(self) -> None:
        source = '''
#![allow(
    clippy::too_many_arguments, // comment with , and )
    /* block comment with ) and , */
    clippy::type_complexity,
)]
#[allow(
    dead_code,
    reason = "legacy, keep)",
)]
fn prod() {}
'''
        self.assertEqual(count_production_allows(source), 3)
        self.assertEqual(count_inner_production_allows(source), 2)


class CopyAssertRatchetTests(unittest.TestCase):
    def test_literal_text_to_contain_asserts_do_not_grow(self) -> None:
        sites = _copy_assert_sites()
        total = sum(count for _, count in sites)
        top = ", ".join(f"{p} ({c})" for p, c in sorted(sites, key=lambda s: -s[1])[:5])
        self.assertLessEqual(
            total,
            COPY_BASELINE,
            f"hay {total} `toContain(` con texto literal en ui/src/__tests__/views/ "
            f"y el suelo del ratchet es {COPY_BASELINE} (mas afectados: {top}). Un "
            "assert de copy congela el texto de la interfaz: comprueba el contrato "
            "(rol, testid, estado, evento) y no la frase. Si una poda baja el "
            "recuento, baja COPY_BASELINE en scripts/tests/test_allow_and_copy_ratchets.py; "
            "el suelo solo puede bajar.",
        )

    def test_the_pattern_is_still_present_somewhere(self) -> None:
        self.assertGreater(
            sum(count for _, count in _copy_assert_sites()),
            0,
            "el patron ya no aparece: revisa si el ratchet sigue siendo valido",
        )

    def test_the_floor_is_not_stale(self) -> None:
        total = sum(count for _, count in _copy_assert_sites())
        self.assertGreaterEqual(
            total,
            COPY_BASELINE,
            f"el recuento ({total}) bajo del suelo ({COPY_BASELINE}): baja "
            "COPY_BASELINE para no dejar holgura.",
        )


if __name__ == "__main__":
    unittest.main()
