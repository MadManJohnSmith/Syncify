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
print(f"fake-cargo-mutants: testing {package}")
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

EXPECTED_CRATES = [
    "syncify-core-domain",
    "syncify-lyrics-domain",
    "syncify-metadata-domain",
    "syncify-fmp4-flac",
    "syncify-flac-writer",
]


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

        self.out_dir = root / "mutants-out"
        self.log = root / "target-dir.log"
        self.env = {
            **os.environ,
            "PATH": f"{fakebin}{os.pathsep}{os.environ['PATH']}",
            "CARGO_TARGET_DIR": str(root / "shared-target"),
            "MUTANTS_OUT": str(self.out_dir),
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

    def test_streams_output_logs_timing_and_writes_crate_log(self):
        proc = subprocess.run(
            ["bash", str(SCRIPT), "syncify-flac-writer"],
            capture_output=True,
            text=True,
            env=self.env,
            timeout=60,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("==> cargo mutants: syncify-flac-writer", proc.stdout)
        self.assertIn("fake-cargo-mutants: testing syncify-flac-writer", proc.stdout)
        self.assertRegex(
            proc.stdout,
            r"<== cargo mutants: syncify-flac-writer \(status=0, \d+s\)",
        )
        crate_log = self.out_dir / "syncify-flac-writer" / "mutants.log"
        self.assertTrue(crate_log.is_file(), "debe guardarse el log por crate en $out/$crate/mutants.log")
        self.assertIn(
            "fake-cargo-mutants: testing syncify-flac-writer",
            crate_log.read_text(encoding="utf-8"),
        )

    def test_no_gate_skips_gate_and_report(self):
        proc = subprocess.run(
            ["bash", str(SCRIPT), "--no-gate", "syncify-flac-writer"],
            capture_output=True,
            text=True,
            env=self.env,
            timeout=60,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue((self.out_dir / "syncify-flac-writer" / "outcomes.json").is_file())
        self.assertTrue((self.out_dir / "syncify-flac-writer" / "mutants.log").is_file())
        self.assertFalse(
            (self.out_dir / "MUTANTS.md").exists(),
            "--no-gate no debe ejecutar mutants_gate.py ni generar MUTANTS.md",
        )
        self.assertNotIn("syncify-flac-writer: 100.0 %", proc.stdout)


class MutantsWorkflowToolsTest(unittest.TestCase):
    """El nocturno corre en matriz por crate, instala ffmpeg/flac solo en flac-writer y agrega en la puerta."""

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

        # Solo la pata syncify-flac-writer instala paquetes nativos y usa caché apt.
        flac_condition = "syncify-flac-writer"
        for idx in install_at:
            self.assertIn(
                flac_condition,
                str(steps[idx].get("if", "")),
                "scripts/install_native_deps.sh debe acotarse a syncify-flac-writer",
            )
        apt_cache_steps = [
            (i, step)
            for i, step in enumerate(steps)
            if str(step.get("uses", "")).startswith("actions/cache@")
            and (step.get("with") or {}).get("path") == "/var/cache/apt/archives"
        ]
        self.assertTrue(
            apt_cache_steps,
            "mutants.yml debe cachear /var/cache/apt/archives para syncify-flac-writer",
        )
        apt_cache_idx, apt_cache_step = apt_cache_steps[0]
        self.assertIn(flac_condition, str(apt_cache_step.get("if", "")))
        self.assertLess(apt_cache_idx, min(install_at))

        chown_indices = [
            i
            for i, run in enumerate(runs)
            if "chown" in run and "/var/cache/apt/archives" in run
        ]
        self.assertTrue(
            any(i < apt_cache_idx for i in chown_indices),
            "falta el paso de permisos pre-restore antes de actions/cache",
        )
        self.assertTrue(
            any(i > min(install_at) for i in chown_indices),
            "falta el paso de permisos post-save tras instalar paquetes apt",
        )
        for idx in chown_indices:
            self.assertIn(flac_condition, str(steps[idx].get("if", "")))

    def test_matrix_workflow_structure_and_gate_job(self):
        workflow = yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))
        mutants_job = workflow["jobs"]["mutants"]

        strategy = mutants_job.get("strategy") or {}
        self.assertIs(strategy.get("fail-fast"), False)
        self.assertEqual(
            (strategy.get("matrix") or {}).get("crate"),
            EXPECTED_CRATES,
        )

        steps = mutants_job["steps"]
        rust_cache = next(
            (s for s in steps if str(s.get("uses", "")).startswith("Swatinem/rust-cache@")),
            None,
        )
        self.assertIsNotNone(rust_cache)
        rust_cache_with = rust_cache.get("with") or {}
        self.assertEqual(rust_cache_with.get("shared-key"), "mutants")
        self.assertIs(rust_cache_with.get("cache-targets"), False)
        self.assertEqual(
            rust_cache_with.get("save-if"),
            "${{ github.ref == 'refs/heads/main' }}",
        )

        mutants_run = next(
            (str(s.get("run", "")) for s in steps if "tools/mutants.sh" in str(s.get("run", ""))),
            "",
        )
        self.assertIn("--no-gate", mutants_run)
        self.assertIn("matrix.crate", mutants_run)

        upload_step = next(
            (s for s in steps if str(s.get("uses", "")).startswith("actions/upload-artifact@")),
            None,
        )
        self.assertIsNotNone(upload_step)
        self.assertIn(
            "matrix.crate",
            str((upload_step.get("with") or {}).get("name", "")),
            "cada pata de la matriz debe subir un artefacto con nombre distinto por crate",
        )

        gate_job = workflow["jobs"].get("mutants-gate")
        self.assertIsNotNone(gate_job, "mutants.yml debe definir el job de agregación mutants-gate")
        self.assertEqual(gate_job.get("needs"), "mutants")
        self.assertEqual(gate_job.get("if"), "always()")

        gate_steps = gate_job.get("steps") or []
        self.assertTrue(
            any(str(s.get("uses", "")).startswith("actions/download-artifact@") for s in gate_steps),
            "mutants-gate debe descargar los artefactos de los crates",
        )
        gate_runs = "\n".join(str(s.get("run", "")) for s in gate_steps)
        self.assertIn("scripts/ci/mutants_gate.py", gate_runs)
        self.assertIn("GITHUB_STEP_SUMMARY", gate_runs)
        for crate in EXPECTED_CRATES:
            self.assertIn(crate, gate_runs)

        gate_upload = next(
            (s for s in gate_steps if str(s.get("uses", "")).startswith("actions/upload-artifact@")),
            None,
        )
        self.assertIsNotNone(gate_upload)
        self.assertEqual((gate_upload.get("with") or {}).get("name"), "mutants")


if __name__ == "__main__":
    unittest.main()
