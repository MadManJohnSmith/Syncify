#!/usr/bin/env python3
"""Tests de comportamiento del alcance de E2E (scripts/ci/e2e_scope.py).

El job `changed` de e2e.yml delega en este script dos decisiones: si hay algo
que probar (`areas`) y si corre la pata Windows (`run_windows`). E2E es check
requerido de main, asi que un error hacia "nada" deja un PR en verde sin
ejecutar nada, y uno hacia "todo" en un carril paga una pata que nadie exige.

El doble de dorny/paths-filter es su comportamiento real en Actions: habla por
variables de entorno y sus outputs son los STRINGS "true"/"false". Esa
naturaleza de string es la trampa (en las expresiones de GitHub "false" es
truthy), asi que se afirma como comportamiento: un "false" simulado no habilita
E2E por si solo.

Cada test cruza el CLI como subproceso con el evento simulado por entorno y,
cuando se pide, un fichero temporal en lugar de $GITHUB_OUTPUT. Sin red y sin
GitHub Actions; las aserciones miran la salida emitida, nunca el texto interno
del script ni el YAML del workflow.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCOPE_SCRIPT = REPO_ROOT / "scripts" / "ci" / "e2e_scope.py"

E2E = "e2e"


class E2EScopeCLITest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.output_file = Path(self.tmp.name) / "github_output.txt"

    # ── helpers ────────────────────────────────────────────────────────

    def _run(self, *, event_name=None, base_ref=None, ref=None, filter_app=None, github_output=False):
        """Ejecuta el script con el evento y dorny simulados por entorno.

        None significa que la variable no esta definida (dorny no dijo nada de
        esa area), distinto de "" que es un output vacio.
        """
        env = {
            key: value
            for key, value in os.environ.items()
            if key
            not in ("GITHUB_EVENT_NAME", "GITHUB_BASE_REF", "GITHUB_REF", "GITHUB_OUTPUT", "FILTER_APP")
        }
        for key, value in (
            ("GITHUB_EVENT_NAME", event_name),
            ("GITHUB_BASE_REF", base_ref),
            ("GITHUB_REF", ref),
            ("FILTER_APP", filter_app),
        ):
            if value is not None:
                env[key] = value
        if github_output:
            env["GITHUB_OUTPUT"] = str(self.output_file)
        return subprocess.run(
            [sys.executable, str(SCOPE_SCRIPT)],
            capture_output=True,
            text=True,
            env=env,
            cwd=self.tmp.name,
            timeout=60,
        )

    def _outputs(self, proc):
        """Los dos outputs emitidos en stdout, ya parseados."""
        emitted = {}
        for line in proc.stdout.splitlines():
            key, sep, value = line.partition("=")
            if sep and key in ("areas", "run_windows"):
                self.assertNotIn(key, emitted, f"output repetido {key}: {proc.stdout!r}")
                emitted[key] = value
        self.assertEqual(set(emitted), {"areas", "run_windows"}, proc.stdout + proc.stderr)
        return {"areas": json.loads(emitted["areas"]), "run_windows": emitted["run_windows"]}

    def _assert_scope(self, proc, *, areas, run_windows, notice=False):
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(self._outputs(proc), {"areas": areas, "run_windows": run_windows})
        self.assertEqual("::notice::" in proc.stdout, notice, proc.stdout)

    # ── pull_request: el filtro decide, con fallback fail-safe ────────

    def test_pull_request_with_app_changes_runs_e2e(self):
        # dorny dice "true": E2E corre. El areas es una lista JSON y la
        # pertenencia es por elementos completos, no substrings.
        proc = self._run(event_name="pull_request", base_ref="main", ref="refs/pull/1/merge", filter_app="true")
        self._assert_scope(proc, areas=[E2E], run_windows="true")
        self.assertIn(E2E, self._outputs(proc)["areas"])
        self.assertNotIn("e", self._outputs(proc)["areas"])

    def test_pull_request_without_app_changes_runs_nothing(self):
        # La trampa: el STRING "false" no habilita nada. Si se tratara como
        # truthy (como una expresion de GitHub), E2E correria de mas.
        proc = self._run(event_name="pull_request", base_ref="main", ref="refs/pull/2/merge", filter_app="false")
        self._assert_scope(proc, areas=[], run_windows="true")

    def test_pull_request_with_silent_filter_falls_back_to_e2e(self):
        # Sin output del filtro: no correr nada seria el bug; correr E2E, el
        # fallo seguro, con aviso en el log.
        proc = self._run(event_name="pull_request", base_ref="main", ref="refs/pull/3/merge")
        self._assert_scope(proc, areas=[E2E], run_windows="true", notice=True)

    def test_pull_request_with_unknown_filter_value_falls_back_to_e2e(self):
        # Un valor que no es "true" ni "false" tampoco se interpreta como
        # verdad: se cae al mismo fallback con aviso.
        proc = self._run(event_name="pull_request", base_ref="main", ref="refs/pull/4/merge", filter_app="maybe")
        self._assert_scope(proc, areas=[E2E], run_windows="true", notice=True)

    # ── pull_request: la base decide la pata Windows ──────────────────

    def test_pull_request_windows_leg_follows_the_base_branch(self):
        cases = [
            # main: las dos patas, que es lo que exige la proteccion.
            ("main", "true"),
            # carriles: solo Linux.
            ("wave/ola-0-batch-4", "false"),
        ]
        for base_ref, expected in cases:
            with self.subTest(base_ref=base_ref):
                proc = self._run(
                    event_name="pull_request", base_ref=base_ref, ref="refs/pull/5/merge", filter_app="true"
                )
                self._assert_scope(proc, areas=[E2E], run_windows=expected)

    # ── fuera de pull_request: siempre E2E y las dos patas ────────────

    def test_non_pull_request_events_run_e2e_and_both_legs(self):
        # push a main, schedule y workflow_dispatch no consultan el filtro:
        # el paso de dorny ni siquiera corre, asi que FILTER_APP llega vacio.
        cases = [
            {"event_name": "push", "ref": "refs/heads/main"},
            {"event_name": "schedule"},
            {"event_name": "workflow_dispatch", "ref": "refs/heads/main"},
        ]
        for event in cases:
            with self.subTest(event=event["event_name"]):
                proc = self._run(**event)
                self._assert_scope(proc, areas=[E2E], run_windows="true")

    # ── escritura en $GITHUB_OUTPUT ────────────────────────────────────

    def test_outputs_are_written_to_the_github_output_file(self):
        # Lo que el workflow lee son los outputs del fichero, no el log: las
        # dos lineas tienen que estar alli, una por output, y coincidir con
        # lo impreso.
        proc = self._run(event_name="pull_request", base_ref="main", ref="refs/pull/6/merge", filter_app="true", github_output=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        written = self.output_file.read_text(encoding="utf-8").splitlines()
        self.assertEqual(sorted(written), ["areas=[\"e2e\"]", "run_windows=true"])


if __name__ == "__main__":
    unittest.main()
