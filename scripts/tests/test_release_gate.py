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
# invocacion (`gh api repos/{repo}/commits/{sha}/check-runs --paginate`)
# para que un cambio de contrato en el script falle aqui y no en Actions.
FAKE_GH = r"""#!/usr/bin/env python3
import json, os, re, sys

args = sys.argv[1:]
state = json.load(open(os.environ["RELEASE_GATE_FAKE_STATE"], encoding="utf-8"))
log = os.environ.get("RELEASE_GATE_FAKE_LOG")
if log:
    with open(log, "a", encoding="utf-8") as fh:
        fh.write(json.dumps({"tool": "gh", "args": args}) + "\n")

if args[:1] == ["api"]:
    if "--paginate" not in args:
        sys.stderr.write("fake gh: missing --paginate\n")
        sys.exit(5)
    endpoints = [a for a in args[1:] if not a.startswith("-")]
    if len(endpoints) != 1:
        sys.stderr.write(f"fake gh: expected single endpoint, got {endpoints}\n")
        sys.exit(5)
    match = re.fullmatch(r"repos/([^/]+/[^/]+)/commits/([0-9a-f]+)/check-runs", endpoints[0])
    if not match:
        sys.stderr.write(f"fake gh: unexpected endpoint {endpoints[0]}\n")
        sys.exit(5)
    repo, sha = match.groups()
    expected_repo = state.get("expect_repo")
    if expected_repo and repo != expected_repo:
        sys.stderr.write(f"fake gh: expected repo {expected_repo}, got {repo}\n")
        sys.exit(5)

    exit_code = state.get("gh_exit_code", 0)
    if exit_code != 0:
        sys.stderr.write(state.get("gh_stderr", "gh: HTTP 500 Internal Server Error\n"))
        sys.exit(exit_code)

    if "gh_raw_stdout" in state:
        sys.stdout.write(state["gh_raw_stdout"])
        sys.exit(0)

    pages = state.get("check_run_pages", {}).get(sha)
    if pages is not None:
        # `gh api --paginate` concatena cada pagina JSON emitida por la API.
        for page in pages:
            sys.stdout.write(json.dumps(page))
        sys.exit(0)

    runs = state.get("check_runs", {}).get(sha, [])
    sys.stdout.write(json.dumps({"total_count": len(runs), "check_runs": runs}))
    sys.exit(0)

sys.stderr.write(f"fake gh: unexpected invocation: {args}\n")
sys.exit(5)
"""

# El fake de `git` resuelve refs/tags/<TAG> y refs/tags/<TAG>^{} contra el
# escenario, igual que `git ls-remote --tags` contra el remoto real. El
# rev-parse falla a proposito: el gate corre sin clone (asi lo hace el job
# gate en Actions) y debe caer al SHA como ref sugerida.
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
    fail_patterns = state.get("git_fail_patterns", {})
    if pattern in fail_patterns or "*" in fail_patterns:
        code = fail_patterns.get(pattern, fail_patterns.get("*", 128))
        sys.stderr.write(state.get("git_stderr", "fatal: could not read from remote\n"))
        sys.exit(code)
    refs = state.get("remote_refs", {})
    sha = refs.get(pattern)
    if sha:
        print(f"{sha}\t{pattern}")
    sys.exit(0)

sys.stderr.write(f"fake git: unexpected invocation: {args}\n")
sys.exit(5)
"""

REQUIRED_CONTEXTS = (
    "Rust (src-tauri · check · test · clippy · fmt) (ubuntu-latest)",
    "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)",
    "Frontend (ui · vue-tsc · vitest) (ubuntu-latest)",
    "Frontend (ui · vue-tsc · vitest) (windows-latest)",
    "Python (bridges · tests unitarios) (ubuntu-latest)",
    "Python (bridges · tests unitarios) (windows-latest)",
    "E2E (Linux · Xvfb · sin red)",
    "E2E (Windows · WebView2)",
)


def _make_check_run(
    name: str,
    *,
    run_id: int = 100,
    status: str = "completed",
    conclusion: str | None = "success",
    started_at: str = "2026-12-26T10:00:00Z",
    completed_at: str | None = "2026-12-26T10:05:00Z",
) -> dict:
    return {
        "id": run_id,
        "name": name,
        "status": status,
        "conclusion": conclusion,
        "started_at": started_at,
        "completed_at": completed_at,
    }


def _all_green_check_runs() -> list[dict]:
    return [
        _make_check_run(name, run_id=1000 + idx)
        for idx, name in enumerate(REQUIRED_CONTEXTS)
    ]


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
        """Scenario that passes all three rules: all required checks green, tag nonexistent."""
        return {"check_runs": {SHA: _all_green_check_runs()}, "remote_refs": {}}

    def _assert_rejected(self, proc: subprocess.CompletedProcess) -> None:
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("::error::", proc.stdout)

    # ── regla 2: check runs requeridos ─────────────────────────────────

    def test_all_required_contexts_green_approves(self):
        runs = _all_green_check_runs()
        # Un check no requerido fallido (p. ej. mutation testing nocturno) no bloquea.
        runs.append(
            _make_check_run(
                "Mutation testing (crates de dominio)",
                run_id=9999,
                conclusion="failure",
            )
        )
        self._write_state({"check_runs": {SHA: runs}, "remote_refs": {}})
        proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_paginated_check_runs_across_multiple_pages(self):
        all_runs = _all_green_check_runs()
        with self.subTest(case="todas las paginas en verde aprueban"):
            pages = [
                {"total_count": len(all_runs), "check_runs": all_runs[:3]},
                {"total_count": len(all_runs), "check_runs": all_runs[3:6]},
                {"total_count": len(all_runs), "check_runs": all_runs[6:]},
            ]
            self._write_state({"check_run_pages": {SHA: pages}, "remote_refs": {}})
            proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

        with self.subTest(case="fallo en pagina posterior rechaza con el contexto"):
            failing_runs = list(all_runs[:-1]) + [
                _make_check_run("E2E (Windows · WebView2)", run_id=2000, conclusion="failure")
            ]
            pages = [
                {"total_count": len(failing_runs), "check_runs": failing_runs[:4]},
                {"total_count": len(failing_runs), "check_runs": failing_runs[4:]},
            ]
            self._write_state({"check_run_pages": {SHA: pages}, "remote_refs": {}})
            proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
            self._assert_rejected(proc)
            self.assertIn("E2E (Windows · WebView2)", proc.stdout)

    def test_rerun_attempts_on_same_sha_resolve_deterministically(self):
        target = "E2E (Linux · Xvfb · sin red)"
        base_others = [r for r in _all_green_check_runs() if r["name"] != target]

        cases = [
            (
                "re-run verde posterior (orden newest-first de GitHub API) aprueba",
                [
                    _make_check_run(
                        target,
                        run_id=200,
                        status="completed",
                        conclusion="success",
                        started_at="2026-12-26T11:00:00Z",
                        completed_at="2026-12-26T11:10:00Z",
                    ),
                    _make_check_run(
                        target,
                        run_id=100,
                        status="completed",
                        conclusion="failure",
                        started_at="2026-12-26T10:00:00Z",
                        completed_at="2026-12-26T10:10:00Z",
                    ),
                ],
                True,
            ),
            (
                "re-run verde posterior (orden oldest-first) aprueba",
                [
                    _make_check_run(
                        target,
                        run_id=100,
                        status="completed",
                        conclusion="failure",
                        started_at="2026-12-26T10:00:00Z",
                        completed_at="2026-12-26T10:10:00Z",
                    ),
                    _make_check_run(
                        target,
                        run_id=200,
                        status="completed",
                        conclusion="success",
                        started_at="2026-12-26T11:00:00Z",
                        completed_at="2026-12-26T11:10:00Z",
                    ),
                ],
                True,
            ),
            (
                "re-run fallido posterior rechaza aunque hubiera verde previo",
                [
                    _make_check_run(
                        target,
                        run_id=100,
                        status="completed",
                        conclusion="success",
                        started_at="2026-12-26T10:00:00Z",
                        completed_at="2026-12-26T10:10:00Z",
                    ),
                    _make_check_run(
                        target,
                        run_id=200,
                        status="completed",
                        conclusion="failure",
                        started_at="2026-12-26T11:00:00Z",
                        completed_at="2026-12-26T11:10:00Z",
                    ),
                ],
                False,
            ),
            (
                "re-run en curso posterior rechaza",
                [
                    _make_check_run(
                        target,
                        run_id=100,
                        status="completed",
                        conclusion="success",
                        started_at="2026-12-26T10:00:00Z",
                        completed_at="2026-12-26T10:10:00Z",
                    ),
                    _make_check_run(
                        target,
                        run_id=200,
                        status="in_progress",
                        conclusion=None,
                        started_at="2026-12-26T11:00:00Z",
                        completed_at=None,
                    ),
                ],
                False,
            ),
        ]

        for name, attempts, allowed in cases:
            with self.subTest(case=name):
                self._write_state({"check_runs": {SHA: base_others + attempts}, "remote_refs": {}})
                proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
                if allowed:
                    self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                else:
                    self._assert_rejected(proc)
                    self.assertIn(target, proc.stdout)

    def test_no_check_runs_rejects_with_all_contexts_paths_ignore_hint_and_relaunch_commands(self):
        self._write_state({"check_runs": {}})
        proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
        self._assert_rejected(proc)
        for context in REQUIRED_CONTEXTS:
            self.assertIn(context, proc.stdout)
        self.assertIn("paths-ignore", proc.stdout)
        self.assertIn(f"gh workflow run ci.yml --ref {SHA}", proc.stdout)
        self.assertIn(f"gh workflow run e2e.yml --ref {SHA}", proc.stdout)

    def test_missing_or_non_passing_contexts_reject(self):
        linux_only_runs = [
            r for r in _all_green_check_runs()
            if "windows-latest" not in r["name"] and "Windows" not in r["name"]
        ]
        failed_e2e_linux = [
            _make_check_run(r["name"], run_id=r["id"], conclusion="failure")
            if r["name"] == "E2E (Linux · Xvfb · sin red)"
            else r
            for r in _all_green_check_runs()
        ]
        in_progress_rust = [
            _make_check_run(
                r["name"], run_id=r["id"], status="in_progress", conclusion=None, completed_at=None
            )
            if r["name"] == "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)"
            else r
            for r in _all_green_check_runs()
        ]
        cases = [
            {
                "name": "formato invalido",
                "state": {},
                "tag": "1.2.3",
                "diagnostics": ["no tiene la forma vX.Y.Z"],
                "no_invocations": True,
            },
            {
                "name": "E2E Linux fallido aunque ci.yml este en verde (incidente v0.6.5)",
                "state": {"check_runs": {SHA: failed_e2e_linux}},
                "tag": "v0.6.5",
                "diagnostics": ["E2E (Linux · Xvfb · sin red)", "failure"],
                "no_invocations": False,
            },
            {
                "name": "rama de carril sin patas de Windows",
                "state": {"check_runs": {SHA: linux_only_runs}},
                "tag": "v0.6.6",
                "diagnostics": [
                    "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)",
                    "Frontend (ui · vue-tsc · vitest) (windows-latest)",
                    "Python (bridges · tests unitarios) (windows-latest)",
                    "E2E (Windows · WebView2)",
                ],
                "no_invocations": False,
            },
            {
                "name": "contexto en curso no aprueba",
                "state": {"check_runs": {SHA: in_progress_rust}},
                "tag": "v0.6.6",
                "diagnostics": [
                    "Rust (src-tauri · check · test · clippy · fmt) (windows-latest)",
                    "in_progress",
                ],
                "no_invocations": False,
            },
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                if self.log_path.exists():
                    self.log_path.unlink()
                self._write_state(case["state"])
                proc = self._run_gate("--tag", case["tag"], "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                for expected in case["diagnostics"]:
                    self.assertIn(expected, proc.stdout)
                if case["no_invocations"]:
                    # El orden de la puerta es formato -> checks -> tag: con
                    # formato invalido no se consulta ninguna API ni ref.
                    self.assertEqual(self._invocations(), [])

    def test_gh_api_errors_fail_closed(self):
        cases = [
            (
                "codigo de salida distinto de cero",
                {"gh_exit_code": 1, "gh_stderr": "HTTP 403 Resource not accessible by integration\n"},
                "gh api no pudo consultar los check runs",
            ),
            (
                "JSON malformado",
                {"gh_raw_stdout": "{not-json"},
                "Respuesta JSON invalida",
            ),
            (
                "salida vacia",
                {"gh_raw_stdout": ""},
                "Respuesta JSON invalida",
            ),
        ]
        for name, state, expected in cases:
            with self.subTest(case=name):
                self._write_state(state)
                proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                self.assertIn(expected, proc.stdout)

    # ── regla 3: tag no movible y fallo cerrado en git ls-remote ───────

    def test_tag_not_moved_and_annotated_peeled_resolution(self):
        cases = [
            {
                "name": "lightweight al mismo SHA permite",
                "refs": {"refs/tags/v0.2.1": SHA},
                "allowed": True,
            },
            {
                "name": "lightweight a otro SHA rechaza",
                "refs": {"refs/tags/v0.2.1": OTHER_SHA},
                "allowed": False,
            },
            {
                "name": "peeled al mismo SHA permite",
                "refs": {
                    "refs/tags/v0.2.1": "cccccccccccccccccccccccccccccccccccccccc",
                    "refs/tags/v0.2.1^{}": SHA,
                },
                "allowed": True,
            },
            {
                "name": "peeled a otro SHA rechaza",
                "refs": {
                    "refs/tags/v0.2.1": "cccccccccccccccccccccccccccccccccccccccc",
                    "refs/tags/v0.2.1^{}": OTHER_SHA,
                },
                "allowed": False,
            },
        ]
        for case in cases:
            with self.subTest(case=case["name"]):
                self._write_state({
                    "check_runs": {SHA: _all_green_check_runs()},
                    "remote_refs": case["refs"],
                })
                proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, "--repo", REPO)
                if case["allowed"]:
                    self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                    self.assertIn(f"El tag v0.2.1 ya existe y apunta al mismo commit {SHA}.", proc.stdout)
                else:
                    self._assert_rejected(proc)
                    self.assertIn(f"El tag v0.2.1 ya existe y apunta a {OTHER_SHA}, no a {SHA}.", proc.stdout)

    def test_git_ls_remote_errors_fail_closed(self):
        cases = [
            (
                "fallo en refs/tags/<tag>",
                {
                    "check_runs": {SHA: _all_green_check_runs()},
                    "git_fail_patterns": {"refs/tags/v0.6.6": 128},
                    "git_stderr": "fatal: unable to access remote\n",
                },
                "refs/tags/v0.6.6",
            ),
            (
                "fallo en refs/tags/<tag>^{} tras resolver el tag",
                {
                    "check_runs": {SHA: _all_green_check_runs()},
                    "remote_refs": {"refs/tags/v0.6.6": "cccccccccccccccccccccccccccccccccccccccc"},
                    "git_fail_patterns": {"refs/tags/v0.6.6^{}": 128},
                    "git_stderr": "fatal: transient network failure\n",
                },
                "refs/tags/v0.6.6^{}",
            ),
        ]
        for name, state, expected_ref in cases:
            with self.subTest(case=name):
                self._write_state(state)
                proc = self._run_gate("--tag", "v0.6.6", "--sha", SHA, "--repo", REPO)
                self._assert_rejected(proc)
                self.assertIn("git ls-remote fallo", proc.stdout)
                self.assertIn(expected_ref, proc.stdout)

    # ── interfaz: --repo por defecto desde GITHUB_REPOSITORY ──────────

    def test_repo_defaults_to_github_repository_env(self):
        self._write_state({**self._approved_scenario(), "expect_repo": REPO})
        proc = self._run_gate("--tag", "v0.2.1", "--sha", SHA, github_repository=REPO)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        # La invocacion registrada de gh lleva el repo exacto del entorno y --paginate.
        gh_calls = [inv["args"] for inv in self._invocations() if inv["tool"] == "gh"]
        self.assertTrue(gh_calls, "gh should have been invoked")
        api_call = next(args for args in gh_calls if args[:1] == ["api"])
        self.assertIn(f"repos/{REPO}/commits/{SHA}/check-runs", api_call)
        self.assertIn("--paginate", api_call)

if __name__ == "__main__":
    unittest.main()
