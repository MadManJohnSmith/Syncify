#!/usr/bin/env python3
"""Behavior tests for scripts/install_native_deps.sh (#250).

The native package list used to live twice: ci.yml installed 7 packages and
build-linux.yml installed 15, with a silent overlap. The script is now the
single source and both workflows consume it; both apt caches key on the
script hash, not on the whole workflow.

Every test crosses the script seam: it runs the bash script as a subprocess
with fake `sudo` and `apt-get` first in PATH. The fakes record their argv, so
the assertions read the update+install shape and the installed package list a
runner would execute, never the script's internal text.

No network, no apt, no sudo.
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = REPO_ROOT / "scripts" / "install_native_deps.sh"

# Unión exacta medida el 2026-11-24: build-linux aporta 15, ci aporta 7 y solo
# `flac` cae fuera de los 15 → 16 únicos. El issue hablaba de «superset de 15»;
# manda la unión medida.
EXPECTED_PACKAGES = (
    "build-essential",
    "curl",
    "ffmpeg",
    "file",
    "flac",
    "libasound2-dev",
    "libayatana-appindicator3-dev",
    "libchromaprint-tools",
    "libgtk-3-dev",
    "librsvg2-dev",
    "libssl-dev",
    "libwebkit2gtk-4.1-dev",
    "python3-pip",
    "python3-venv",
    "wget",
    "xvfb",
)

# sudo de verdad ejecutaria el comando; el fake registra la invocacion y delega
# en el apt-get falso que tambien esta primero en PATH.
FAKE_SUDO = r"""#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "${SYNCIFY_FAKE_SUDO_LOG:?}"
exec "$@"
"""

FAKE_APT_GET = r"""#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "${SYNCIFY_FAKE_APT_LOG:?}"
"""


def _write(path: Path, content: bytes, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)
    path.chmod(mode)


# El script es maquinaria apt de Linux; en Windows la pata Python no puede
# ejecutarlo (mismo criterio que el resto de tests de empaquetado POSIX).
@unittest.skipIf(sys.platform.startswith("win"), "Linux apt machinery: POSIX tooling")
class InstallNativeDepsBehaviorTests(unittest.TestCase):
    """«Lista única de paquetes nativos» contra fakes, no contra su texto."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)

        self.fakes = root / "fakes"
        _write(self.fakes / "sudo", FAKE_SUDO.encode(), 0o755)
        _write(self.fakes / "apt-get", FAKE_APT_GET.encode(), 0o755)

        self.apt_log = root / "apt.log"
        self.sudo_log = root / "sudo.log"
        self.apt_log.write_text("", encoding="utf-8")
        self.sudo_log.write_text("", encoding="utf-8")

        self.env = {
            **os.environ,
            "PATH": f"{self.fakes}:{os.environ['PATH']}",
            "SYNCIFY_FAKE_APT_LOG": str(self.apt_log),
            "SYNCIFY_FAKE_SUDO_LOG": str(self.sudo_log),
        }

    def _run(self):
        return subprocess.run(
            ["bash", str(SCRIPT)],
            capture_output=True,
            text=True,
            env=self.env,
            timeout=60,
        )

    def _apt_calls(self):
        """(retries, command, args) por invocacion registrada de apt-get."""
        calls = []
        for line in self.apt_log.read_text(encoding="utf-8").splitlines():
            tokens = line.split()
            retries = None
            while tokens[:1] == ["-o"]:
                retries = tokens[1]
                tokens = tokens[2:]
            self.assertTrue(tokens, f"apt-get sin comando: {line!r}")
            calls.append((retries, tokens[0], tokens[1:]))
        return calls

    def _sudo_calls(self):
        return self.sudo_log.read_text(encoding="utf-8").splitlines()

    def test_runs_update_then_installs_the_full_superset(self):
        proc = self._run()
        self.assertEqual(proc.returncode, 0, proc.stderr)

        calls = self._apt_calls()
        self.assertEqual(
            [command for _, command, _ in calls],
            ["update", "install"],
            f"forma esperada `update` + `install`, medida: {calls}",
        )
        self.assertEqual(len(self._sudo_calls()), 2, self._sudo_calls())

        _, _, args = calls[1]
        self.assertEqual(
            args[0],
            "-y",
            f"`install` debe llevar -y como primer argumento: {args}",
        )
        packages = args[1:]
        self.assertEqual(
            sorted(packages),
            sorted(EXPECTED_PACKAGES),
            "la lista instalada no es la unión medida de ambos workflows",
        )
        self.assertEqual(
            len(packages),
            len(set(packages)),
            f"la lista tiene paquetes duplicados: {packages}",
        )


if __name__ == "__main__":
    unittest.main()
