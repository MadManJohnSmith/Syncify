#!/usr/bin/env python3
"""Ratchet de `#![allow(dead_code)]` en modulos de produccion.

Un `#![allow(dead_code)]` a nivel de modulo apaga el lint para todo el
fichero: es la forma de fusionar un modulo grande sin llamador y cerrar el
issue como si el comportamiento ya existiera. La retro del 2026-11-19 (R6)
midio exactamente un caso de produccion: `commands/account_refresh.rs`, cuya
adopcion quedo pendiente en el issue #342. La adopcion aterrizo (A03-ter,
issue #342): los llamadores consumen la puerta y el allow se retiro, asi que
el suelo es 0. Los `#![allow(dead_code)]` de helpers de tests
(`crates/*/tests`, `src-tauri/tests`) no cuentan aqui.

El suelo es 0 y solo puede bajar... y ya no puede bajar mas: uno nuevo obliga
a justificarlo en revision, abrir un issue de adopcion (el precedente es el
propio #342) y citarlo en el doc del modulo. El test congela el recuento para
que la deuda no vuelva por la puerta de atras: si reaparece el allow del caso
conocido o aparece otro, la primera prueba falla con el detalle.
"""

import functools
import unittest
from pathlib import Path

try:
    from scripts.tests.test_allow_and_copy_ratchets import (
        iter_allow_attributes,
        mask_rust,
    )
except ImportError:
    from test_allow_and_copy_ratchets import (
        iter_allow_attributes,
        mask_rust,
    )

REPO_ROOT = Path(__file__).resolve().parents[2]
PRODUCTION_ROOTS = (REPO_ROOT / "src-tauri" / "src",)
CRATE_SOURCE_GLOB = "crates/*/src"
BASELINE = 0
ADOPTION_ISSUE = "#342"
KNOWN_SITE = "src-tauri/src/commands/account_refresh.rs"


def count_module_dead_code_allows(text: str) -> int:
    """Cuenta `dead_code` como token individual dentro de `#![allow(...)]`."""
    masked = mask_rust(text)
    return sum(
        sum(1 for lint in lints if lint == "dead_code")
        for is_inner, lints in iter_allow_attributes(masked)
        if is_inner
    )


def _production_files():
    files = []
    for root in PRODUCTION_ROOTS:
        files.extend(root.rglob("*.rs"))
    for crate_src in sorted(REPO_ROOT.glob(CRATE_SOURCE_GLOB)):
        files.extend(crate_src.rglob("*.rs"))
    return files


@functools.lru_cache(maxsize=1)
def _cached_allow_sites() -> tuple[tuple[str, int], ...]:
    sites: list[tuple[str, int]] = []
    for path in _production_files():
        count = count_module_dead_code_allows(path.read_text(encoding="utf-8", errors="ignore"))
        if count:
            sites.append((path.relative_to(REPO_ROOT).as_posix(), count))
    return tuple(sites)


def _allow_sites():
    """(ruta relativa, numero de allows) por fichero de produccion."""
    return list(_cached_allow_sites())


class DeadCodeAllowRatchetTests(unittest.TestCase):
    def test_module_level_dead_code_allows_do_not_grow(self) -> None:
        sites = _allow_sites()
        total = sum(count for _, count in sites)
        detail = ", ".join(f"{path} ({count})" for path, count in sites) or "ninguno"
        self.assertLessEqual(
            total,
            BASELINE,
            f"hay {total} `#![allow(dead_code)]` de modulo en produccion ({detail}) "
            f"y el suelo del ratchet es {BASELINE}. Un allow nuevo exige un issue "
            f"de adopcion abierto citado en el doc del modulo (precedente: "
            f"account_refresh, follow-up {ADOPTION_ISSUE}). Si la adopcion ya "
            "aterrizo, quita el allow y baja BASELINE en "
            "scripts/tests/test_dead_code_allow_ratchet.py; el suelo solo puede bajar.",
        )

    def test_the_baseline_site_is_the_known_adoption_pending_module(self) -> None:
        sites = _allow_sites()
        if not sites:
            return  # adopcion aterrizada: nada que atar
        self.assertEqual(
            sites,
            [(KNOWN_SITE, 1)],
            "el unico allow de produccion ya no es el caso conocido "
            f"{KNOWN_SITE}: si es un modulo nuevo, abre su issue de adopcion "
            f"(como {ADOPTION_ISSUE}) y actualiza esta prueba; no amplies el baseline.",
        )


class DeadCodeAllowParserTests(unittest.TestCase):
    """El detector debe ver `dead_code` en bloques multi-lint e ignorar texto no ejecutable."""

    def test_detects_dead_code_inside_multi_lint_inner_allow(self) -> None:
        sample = "#![allow(clippy::too_many_arguments, dead_code, clippy::unwrap_used)]\n"
        self.assertEqual(count_module_dead_code_allows(sample), 1)

    def test_handles_multiline_trailing_comma_and_inline_comments(self) -> None:
        source = '''
#![allow(
    clippy::too_many_arguments, // comment with ) and dead_code
    /* block comment with dead_code) */
    dead_code,
)]
'''
        self.assertEqual(count_module_dead_code_allows(source), 1)

    def test_ignores_comments_strings_outer_allows_and_partial_names(self) -> None:
        source = '''
// #![allow(dead_code)]
/// #![allow(clippy::too_many_arguments, dead_code)]
/* #![allow(dead_code)] */
const S: &str = "#![allow(dead_code)]";
const R: &str = r#"#![allow(clippy::too_many_arguments, dead_code)]"#;
#[allow(dead_code)]
fn item_level() {}
#![allow(clippy::too_many_arguments, custom_dead_code)]
'''
        self.assertEqual(count_module_dead_code_allows(source), 0)


if __name__ == "__main__":
    unittest.main()
