"""Congelación SHA-256 del protocolo y de la herramienta.

El fichero `docs/DT-M-protocolo-audio-identidad.sha256` demuestra que los
umbrales y el código que los aplica existían antes de mirar pares reales. Es
un manifiesto de texto, no una firma: cualquiera puede recalcularlo, y esa es
la propiedad que se busca (reproducibilidad, no autenticidad criptográfica).

Formato, una línea por fichero::

    <sha256>  <ruta relativa a la raíz del repo>

Las líneas que empiezan por `#` son cabecera y se ignoran al verificar.
"""

from __future__ import annotations

import hashlib
from pathlib import Path

from .protocol import PROTOCOL_VERSION

PROTOCOL_REL = "docs/DT-M-protocolo-audio-identidad.md"
FREEZE_REL = "docs/DT-M-protocolo-audio-identidad.sha256"
TOOL_REL = "tools/identity_audio_bench"


def repo_root(start: Path | None = None) -> Path:
    current = (start or Path(__file__)).resolve()
    for candidate in (current, *current.parents):
        if (candidate / "AGENTS.md").is_file() and (candidate / "tools").is_dir():
            return candidate
    raise RuntimeError("repo_root_not_found")


def sha256_file(path: Path) -> str:
    """SHA-256 del contenido canónico, con finales de línea LF.

    Un checkout de Windows con `core.autocrlf=true` entrega los mismos ficheros
    de texto con CRLF. Hashear el contenido canónico evita que el manifiesto
    dependa de la configuración de git de cada máquina.
    """
    canonical = path.read_bytes().replace(b"\r\n", b"\n")
    return hashlib.sha256(canonical).hexdigest()


def tool_files(root: Path) -> list[str]:
    """Módulos de producción congelados: todo `.py` de primer nivel, sin tests."""
    directory = root / TOOL_REL
    return sorted(
        f"{TOOL_REL}/{path.name}"
        for path in directory.glob("*.py")
        if path.is_file()
    )


def manifest_paths(root: Path) -> list[str]:
    return [PROTOCOL_REL, *tool_files(root)]


def render(root: Path, date: str) -> str:
    lines = [
        f"# {PROTOCOL_VERSION} — hashes congelados antes de medir pares reales.",
        f"# Generado por tools/identity_audio_bench/freeze.py el {date}.",
        "# Regenerar solo con una versión nueva del protocolo.",
    ]
    for relative in manifest_paths(root):
        lines.append(f"{sha256_file(root / relative)}  {relative}")
    return "\n".join(lines) + "\n"


def verify(root: Path) -> list[str]:
    """Devuelve una lista de problemas; vacía si el manifiesto cuadra."""
    freeze = root / FREEZE_REL
    if not freeze.is_file():
        return [f"missing {FREEZE_REL}"]
    expected = {}
    for line in freeze.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        parts = stripped.split("  ", 1)
        if len(parts) != 2 or len(parts[0]) != 64:
            return [f"malformed line: {stripped}"]
        expected[parts[1]] = parts[0]
    problems = []
    for relative in manifest_paths(root):
        if relative not in expected:
            problems.append(f"not frozen: {relative}")
            continue
        actual = sha256_file(root / relative)
        if actual != expected[relative]:
            problems.append(f"hash mismatch: {relative}")
    for relative in sorted(set(expected) - set(manifest_paths(root))):
        problems.append(f"frozen but not a tool file: {relative}")
    return problems
