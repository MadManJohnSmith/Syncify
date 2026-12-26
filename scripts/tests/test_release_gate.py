#!/usr/bin/env python3
"""
Behavior tests for the publication gate CLI (scripts/ci/release_gate.py, #240).

The gate decides whether a release tag may exist, with three rules evaluated
in this order: tag format vX.Y.Z -> green CI for the exact SHA -> tag is not
movable (peeled `^{}` resolution for annotated tags).

Every test crosses the CLI seam: it runs the script as a subprocess with fake
`gh` and `git` executables injected via PATH, driven by a scenario file. No
network, no GitHub Actions. Assertions are observable behavior — exit codes
and `::error::` diagnostics — never the script's internal text or workflow
YAML.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
GATE_SCRIPT = REPO_ROOT / "scripts" / "ci" / "release_gate.py"

REPO = "MadManJohnSmith/Syncify"
SHA = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
OTHER_SHA = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"

# El fake de `gh` no se limita a responder: valida el contrato de la
# invocacion (listar corridas completadas de ci.yml y e2e.yml para el SHA y el
# repo pedidos) para que un cambio de contrato en el script falle aqui y no en
# Actions.
FAKE_GH = r"""#!/usr/bin/env python3
import json, os, sys

args = sys.argv[1:]
state = json.load(open(os.environ["RELEASE_GATE_FAKE_STATE"], encoding="utf-8"))
log = os.environ.get("RELEASE_GATE_FAKE_LOG")
if log:
    with open(log, "a", encoding="utf-8") as fh:
        fh.write(json.dumps({"tool": "gh", "args": args}) + "\n")

if args[:2] == ["run", "list"]:
    for flag in ("--repo", "--workflow", "--commit", "--status"):
        if flag not in args:
            sys.stderr.write(f"fake gh: missing {flag}\n")
            sys.exit(5)
    workflow = args[args.index("--workflow") + 1]
    if workflow not in ("ci.yml", "e2e.yml"):
        sys.stderr.write(f"fake gh: unexpected workflow {workflow}\n")
        sys.exit(5)
    if args[args.index("--status") + 1] != "completed":
        sys.stderr.write("fake gh: expected completed\n")
        sys.exit(5)
    repo = args[args.index("--repo") + 1]
    expected_repo = state.get("expect_repo")
    if expected_repo and repo != expected_repo:
        sys.stderr.write(f"fake gh: expected repo {expected_repo}, got {repo}\n")
        sys.exit(5)
    sha = args[args.index("--commit") + 1]
    runs = state.get("runs", {})
    workflow_runs = runs.get(workflow, {})
    for conclusion in workflow_runs.get(sha, []):
        print(conclusion)
    sys.exit(0)

sys.stderr.write(f"fake gh: unexpected invocation: {args}\n")
sys.exit(5)
"""

# El fake de `git` resuelve refs/tags/<TAG> y refs/tags/<TAG>^{} contra el
# escenario, igual que `git ls-remote --tags` contra el remoto real, y puede
# simular fallos no-cero de `git ls-remote` por patron. El rev-parse falla a
# proposito: el gate corre sin clone (asi lo hace el job gate en Actions) y
# debe caer al SHA como ref sugerida.
FAKE_GIT = r"""#!/usr/bin/env python3
import json, os, sys

args = sys.argv[1:]
state = json.load(open(os.environ["RELEASE_GATE_FAKE_STATE"], encoding="utf-8"))
log = os.environ.get("RELEASE_GATE_FAKE_LOG")
if log:
    with open(log, "a", encoding="utf-8") as fh:
        fh.write(json.dumps({"tool": "git", "args": args}) + "\n")

if args[:2] == ["rev-parse", "--abbrev-ref"]:
    sys.exit(1)

if args[:1] == ["ls-remote"]:
    pattern = args[-1]
    fail_patterns = state.get("ls_remote_fail", {})
    if pattern in fail_patterns:
        sys.stderr.write(f"fatal: unable to access remote for {pattern}\n")
        sys.exit(int(fail_patterns[pattern]))
    refs = state.get("remote_refs", {})
    sha = refs.get(pattern)
    if sha:
        print(f"{sha}\t{pattern}")
    sys.exit(0)

sys.stderr.write(f"fake git: unexpected invocation: {args}\n")
sys.exit(5)
"""


# The CLI seam injects fake gh/git as POSIX scripts on PATH. Windows cannot
# resolve them (CreateProcess only loads .exe from PATH), so the real gh runs
# and the scenarios never happen. The gate itself runs on ubuntu in both
# release workflows, which is the only platform that matters here.
@unittest.skipIf(sys.platform.startswith("win"), "fake gh/git are POSIX PATH shims")
class ReleaseGateCLITest(unittest.TestCase):
    """Exit codes and diagnostics of the gate CLI, with injected fakes."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.bin_dir = base / "bin"
        self.bin_dir.mkdir()
        for name, body in (("gh", FAKE_GH), ("git", FAKE_GIT)):
            fake = self.bin_dir / name
            fake.write_text(body, encoding="utf-8")
            fake.chmod(0o755)
        self.state_path = base / "scenario.json"
        self.log_path = base / "invocations.jsonl"
        self.state_path.write_text("{}", encoding="utf-8")
        self._write_state({})

    def tearDown(self):
        self.tmp.cleanup()

    # ── helpers ────────────────────────────────────────────────────────

    def _write_state(self, state: dict) -> None:
        self.state_path.write_text(json.dumps(state), encoding="utf-8")

    def _run_gate(self, *cli_args: str, github_repository: str | None = None) -> subprocess.CompletedProcess:
        env = {
            key: value
            for key, value in os.environ.items()
            if key not in ("GITHUB_REPOSITORY", "GH_TOKEN")
        }
        env["PATH"] = f"{self.bin_dir}{os.pathsep}{env.get('PATH', '')}"
        env["GH_TOKEN"] = "fake-token-for-tests"
        env["RELEASE_GATE_FAKE_STATE"] = str(self.state_path)
        env["RELEASE_GATE_FAKE_LOG"] = str(self.log_path)
        if github_repository is not None:
            env["GITHUB_REPOSITORY"] = github_repository
        return subprocess.run(
            [sys.executable, str(GATE_SCRIPT), *cli_args],
            capture_output=True,
            text=True,
            env=env,
            cwd=self.tmp.name,  # fuera del repo: sin clone, como en Actions
            timeout=60,
        )

    def _invocations(self) -> list[dict]:
        if not self.log_path.exists():
            return []
        return [
            json.loads(line)
            for line in self.log_path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]

    def _approved_scenario(self) -> dict:
        """Scenario that passes all three rules: green CI and E2E, tag nonexistent."""
        return {
            "runs": {
                "ci.yml": {SHA: ["success"]},
                "e2e.yml": {SHA: ["success"]},
            },
            "remote_refs": {},
        }

    def _assert_rejected(self, proc: subprocess.CompletedProcess) -> None:
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("::error::", proc.stdout)

    # ── regla 1: formato ───────────────────────────────────────────────

    # ── regla 2: workflows requeridos (ci.yml y e2e.yml) verdes ────────

    def test_no_completed_runs_rejects_with_paths_ignore_hint_and_relaunch_command(self):
        self._write_state({"runs": {}})
        proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
        self._assert_rejected(proc)
        self.assertIn(f"No hay ninguna corrida completada de ci.yml para {SHA}", proc.stdout)
        # Diagnosticos que la copia muerta conservaba y las copias vivas
        # habian perdido: la pista de paths-ignore y el comando de relanzo.
        self.assertIn("paths-ignore", proc.stdout)
        self.assertIn(f"gh workflow run ci.yml --ref {SHA}", proc.stdout)
        self.assertIn(f"gh workflow run e2e.yml --ref {SHA}", proc.stdout)

    def test_missing_e2e_run_rejects_with_relaunch_command(self):
        self._write_state({"runs": {"ci.yml": {SHA: ["success"]}, "e2e.yml": {}}})
        proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
        self._assert_rejected(proc)
        self.assertIn(f"No hay ninguna corrida completada de e2e.yml para {SHA}", proc.stdout)
        self.assertIn(f"gh workflow run e2e.yml --ref {SHA}", proc.stdout)

    def test_failed_ci_runs_reject(self):
        # Tabla de casos del gate: formato invalido (no se llega a consultar
        # nada) y ci.yml roja para el SHA.
        cases = [
            {
                "name": "formato invalido",
                "state": {},
                "tag": "1.2.3",
                "diagnostics": ["no tiene la forma vX.Y.Z"],
                "no_invocations": True,
            },
            {
                "name": "CI roja",
                "state": {
                    "runs": {
                        "ci.yml": {SHA: ["failure", "cancelled"]},
                        "e2e.yml": {SHA: ["success"]},
                    }
                },
                "tag": "v0.2.1",
                "diagnostics": [f"El workflow ci.yml de {SHA} no esta en verde", "failure"],
                "no_invocations": False,
            },
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                self._write_state(case["state"])
                proc = self._run_gate("--tag", case["tag"], "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                for expected in case["diagnostics"]:
                    self.assertIn(expected, proc.stdout)
                if case["no_invocations"]:
                    # El orden de la puerta es formato -> workflows -> tag: con
                    # formato invalido no se consulta ninguna corrida ni ref.
                    self.assertEqual(self._invocations(), [])

    def test_failed_or_cancelled_e2e_run_rejects(self):
        cases = [
            {"name": "E2E failure", "conclusions": ["failure"], "expected": "failure"},
            {"name": "E2E cancelled", "conclusions": ["cancelled"], "expected": "cancelled"},
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                self._write_state({
                    "runs": {
                        "ci.yml": {SHA: ["success"]},
                        "e2e.yml": {SHA: case["conclusions"]},
                    },
                    "remote_refs": {},
                })
                proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                self.assertIn(f"El workflow e2e.yml de {SHA} no esta en verde", proc.stdout)
                self.assertIn(case["expected"], proc.stdout)

    # ── exito / regla 3: tag no movible ────────────────────────────────

    def test_annotated_tag_peeled_at_other_sha_rejects(self):
        # Tabla: un tag anotado lista dos lineas (tag object y commit
        # peeled); la puerta resuelve por refs/tags/TAG^{}. Mismo commit ->
        # se permite; otro commit -> se rechaza.
        cases = [
            {"name": "peeled al mismo SHA permite", "peeled": SHA, "allowed": True},
            {"name": "peeled a otro SHA rechaza", "peeled": OTHER_SHA, "allowed": False},
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                self._write_state({
                    "runs": {
                        "ci.yml": {SHA: ["success"]},
                        "e2e.yml": {SHA: ["failure", "success"]},
                    },
                    "remote_refs": {
                        "refs/tags/v0.2.1": "cccccccccccccccccccccccccccccccccccccccc",
                        "refs/tags/v0.2.1^{}": case["peeled"],
                    },
                })
                proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
                if case["allowed"]:
                    self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                    self.assertIn(f"El tag v0.2.1 ya existe y apunta al mismo commit {SHA}.", proc.stdout)
                else:
                    self._assert_rejected(proc)
                    self.assertIn(f"El tag v0.2.1 ya existe y apunta a {OTHER_SHA}, no a {SHA}.", proc.stdout)

    def test_ls_remote_error_fails_closed(self):
        cases = [
            {
                "name": "fallo en consulta directa refs/tags/<tag>",
                "remote_refs": {},
                "ls_remote_fail": {"refs/tags/v0.2.1": 128},
                "expected": "refs/tags/v0.2.1",
            },
            {
                "name": "fallo en consulta peeled refs/tags/<tag>^{}",
                "remote_refs": {
                    "refs/tags/v0.2.1": "cccccccccccccccccccccccccccccccccccccccc",
                },
                "ls_remote_fail": {"refs/tags/v0.2.1^{}": 128},
                "expected": "refs/tags/v0.2.1^{}",
            },
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                self._write_state({
                    "runs": {
                        "ci.yml": {SHA: ["success"]},
                        "e2e.yml": {SHA: ["success"]},
                    },
                    "remote_refs": case["remote_refs"],
                    "ls_remote_fail": case["ls_remote_fail"],
                })
                proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                self.assertIn("git ls-remote fallo", proc.stdout)
                self.assertIn(case["expected"], proc.stdout)

    # ── interfaz: --repo por defecto desde GITHUB_REPOSITORY ──────────

    def test_repo_defaults_to_github_repository_env(self):
        self._write_state({**self._approved_scenario(), "expect_repo": REPO})
        proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, github_repository=REPO)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        # Las invocaciones registradas de gh llevan --repo con el valor exacto
        # del entorno y cubren ambos workflows requeridos.
        gh_calls = [inv["args"] for inv in self._invocations() if inv["tool"] == "gh"]
        run_lists = [args for args in gh_calls if args[:2] == ["run", "list"]]
        self.assertEqual(len(run_lists), 2, f"expected 2 gh run list calls, got {run_lists}")
        workflows_checked = [args[args.index("--workflow") + 1] for args in run_lists]
        self.assertEqual(workflows_checked, ["ci.yml", "e2e.yml"])
        for run_list in run_lists:
            self.assertIn("--repo", run_list)
            self.assertEqual(run_list[run_list.index("--repo") + 1], REPO)

if __name__ == "__main__":
    unittest.main()
