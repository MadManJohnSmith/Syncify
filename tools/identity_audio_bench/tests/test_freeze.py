"""El freeze SHA-256 cubre protocolo y módulos, y verifica el árbol actual."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from identity_audio_bench import freeze, protocol

REPO_ROOT = Path(__file__).resolve().parents[3]


class FreezeTests(unittest.TestCase):
    def test_manifest_covers_protocol_and_every_production_module(self):
        paths = freeze.manifest_paths(REPO_ROOT)
        self.assertEqual(paths[0], freeze.PROTOCOL_REL)
        for relative in freeze.tool_files(REPO_ROOT):
            self.assertIn(relative, paths)
        self.assertIn("tools/identity_audio_bench/protocol.py", paths)
        self.assertIn("tools/identity_audio_bench/dsp.py", paths)
        self.assertNotIn("tools/identity_audio_bench/tests/test_protocol.py", paths)

    def test_frozen_hashes_match_the_tree(self):
        problems = freeze.verify(REPO_ROOT)
        self.assertEqual(
            problems,
            [],
            "el protocolo o la herramienta cambiaron después del freeze; "
            "una versión nueva exige un manifiesto nuevo",
        )


class FreezeFormatTests(unittest.TestCase):
    def test_sha256_file_matches_known_vector(self):
        import tempfile

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "payload"
            path.write_bytes(b"abc")
            self.assertEqual(
                freeze.sha256_file(path),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            )

    def test_crlf_checkout_hashes_like_lf(self):
        """Un checkout Windows (CRLF) no cambia el hash de los ficheros de texto."""
        import tempfile

        with tempfile.TemporaryDirectory() as directory:
            lf = Path(directory) / "lf.py"
            crlf = Path(directory) / "crlf.py"
            lf.write_bytes(b"primera\nsegunda\n")
            crlf.write_bytes(b"primera\r\nsegunda\r\n")
            self.assertEqual(
                freeze.sha256_file(lf),
                freeze.sha256_file(crlf),
                "el hash congelado no puede depender de core.autocrlf",
            )

    def test_render_has_one_hash_per_manifest_path(self):
        text = freeze.render(REPO_ROOT, "2026-12-08")
        lines = [
            line for line in text.splitlines() if line and not line.startswith("#")
        ]
        self.assertEqual(len(lines), len(freeze.manifest_paths(REPO_ROOT)))
        for line in lines:
            digest, relative = line.split("  ", 1)
            self.assertEqual(len(digest), 64)
            self.assertIn(relative, freeze.manifest_paths(REPO_ROOT))

    def test_manifest_header_names_the_current_protocol_version(self):
        text = freeze.render(REPO_ROOT, "2026-12-10")
        self.assertIn(f"# {protocol.PROTOCOL_VERSION} — hashes congelados", text)
