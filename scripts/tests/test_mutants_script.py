#!/usr/bin/env python3
"""Behavior tests for tools/mutants.sh and its nightly workflow (#638, #710).

- #638: un `CARGO_TARGET_DIR` exportado no debe llegar a cargo-mutants. Con
  `-j N`, todos los workers compartirían el mismo target y competirían por los
  mismos artefactos, falseando cazados/timeouts. El test cruza el seam de
  proceso: un cargo-mutants falso registra el entorno que recibe.
- #710: el workflow nocturno debe instalar las herramientas nativas
  (ffmpeg/flac) que necesita la línea base de syncify-flac-writer; sin ellas
  cargo-mutants sale 4 y la puerta no llega a comparar los suelos.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "tools" / "mutants.sh"
WORKFLOW = REPO_ROOT / ".github" / "workflows" / "mutants.yml"

# El fake escribe el CARGO_TARGET_DIR recibido y un outcomes.json válido para
# que la puerta real (scripts/ci/mutants_gate.py) no enmascare el caso.
FAKE_CARGO_MUTANTS = r'''#!/usr/bin/env python3
import json
import os
import sys
from pathlib import Path

log = Path(os.environ["SYNCIFY_FAKE_MUTANTS_LOG"])
log.write_text(os.environ.get("CARGO_TARGET_DIR", "<unset>"), encoding="utf-8")

args = sys.argv[1:]
out = package = None
for i, arg in enumerate(args):
    if arg == "--output" and i + 1 < len(args):
        out = args[i + 1]
    elif arg == "-p" and i + 1 < len(args):
        package = args[i + 1]
if out is None or package is None:
    sys.exit("fake cargo-mutants: falta --output o -p")

out = Path(out)
out.mkdir(parents=True, exist_ok=True)
(out / "outcomes.json").write_text(json.dumps({
    "outcomes": [
        {"scenario": "Baseline", "summary": "Success"},
        {"scenario": {"Mutant": {
            "package": package,
            "file": "crates/x/src/lib.rs",
            "span": {"start": {"line": 1}},
            "function": {"function_name": "f"},
            "replacement": "true",
            "genre": "FnValue",
        }}, "summary": "CaughtMutant"},
    ],
    "total_mutants": 1,
    "caught": 1,
    "missed": 0,
    "timeout": 0,
    "unviable": 0,
    "success": 0,
}), encoding="utf-8")
'''


@unittest.skipIf(sys.platform.startswith("win"), "tools/mutants.sh es maquinaria POSIX")
class CargoTargetDirIsolationTest(unittest.TestCase):
    """El entorno de los workers no hereda el target compartido del worktree."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)

        fakebin = root / "bin"
        fakebin.mkdir()
        fake = fakebin / "cargo-mutants"
        fake.write_text(FAKE_CARGO_MUTANTS, encoding="utf-8")
        fake.chmod(0o755)

        self.log = root / "target-dir.log"
        self.env = {
            **os.environ,
            "PATH": f"{fakebin}{os.pathsep}{os.environ['PATH']}",
            "CARGO_TARGET_DIR": str(root / "shared-target"),
            "MUTANTS_OUT": str(root / "mutants-out"),
            "SYNCIFY_FAKE_MUTANTS_LOG": str(self.log),
        }

    def test_unsets_cargo_target_dir_before_running_cargo_mutants(self):
        proc = subprocess.run(
            ["bash", str(SCRIPT), "syncify-flac-writer"],
            capture_output=True,
            text=True,
            env=self.env,
            timeout=60,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(self.log.exists(), "cargo-mutants no llegó a ejecutarse")
        self.assertEqual(
            self.log.read_text(encoding="utf-8"),
            "<unset>",
            "los workers de cargo-mutants heredarían un CARGO_TARGET_DIR compartido",
        )
        self.assertIn("syncify-flac-writer: 100.0 %", proc.stdout)


class MutantsWorkflowToolsTest(unittest.TestCase):
    """El nocturno instala ffmpeg/flac antes de lanzar la medida."""

    def test_native_tools_installed_before_mutants_script(self):
        workflow = yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))
        steps = workflow["jobs"]["mutants"]["steps"]
        runs = [str(step.get("run", "")) for step in steps]

        script_at = next(
            (i for i, run in enumerate(runs) if "tools/mutants.sh" in run), None
        )
        self.assertIsNotNone(script_at, "mutants.yml no ejecuta tools/mutants.sh")
        install_at = [
            i for i, run in enumerate(runs) if "scripts/install_native_deps.sh" in run
        ]
        self.assertTrue(
            install_at,
            "mutants.yml no instala ffmpeg/flac: la línea base de flac-writer falla",
        )
        self.assertLess(
            min(install_at),
            script_at,
            "las herramientas nativas deben instalarse antes de tools/mutants.sh",
        )


if __name__ == "__main__":
    unittest.main()
