#!/usr/bin/env python3
"""Behavior tests for tools/nav-perf.sh.

Verifies setsid process-group isolation, process-group-only termination
(SIGTERM -> wait -> SIGKILL) without affecting unrelated vite/vitest/syncify-tauri
processes, and narrowed pre-flight conflict checks (port 5173 and same-target
syncify-tauri) using isolated fixtures and stubbed binaries.
"""

import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
NAV_PERF_SCRIPT = REPO_ROOT / "tools" / "nav-perf.sh"

POSIX_TOOLS = (
    "bash",
    "dirname",
    "env",
    "grep",
    "mkdir",
    "pgrep",
    "ps",
    "readlink",
    "rm",
    "seq",
    "setsid",
    "sh",
    "sleep",
)


def _write_executable(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(0o755)


def _seed_posix_bin(bin_dir: Path) -> None:
    bin_dir.mkdir(parents=True, exist_ok=True)
    for name in POSIX_TOOLS:
        resolved = shutil.which(name)
        if resolved is None:
            raise RuntimeError(f"Required POSIX utility not found on PATH: {name}")
        target = bin_dir / name
        if not target.exists():
            target.symlink_to(resolved)


def _is_pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _terminate_proc(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=3)


@unittest.skipIf(sys.platform.startswith("win"), "tools/nav-perf.sh es maquinaria POSIX")
class NavPerfScriptTest(unittest.TestCase):
    """Regresiones de aislamiento de procesos y pre-flight para tools/nav-perf.sh."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)

        self.fixture_repo = self.base / "repo"
        (self.fixture_repo / "tools").mkdir(parents=True)
        self.script = self.fixture_repo / "tools" / "nav-perf.sh"
        shutil.copy2(NAV_PERF_SCRIPT, self.script)
        self.script.chmod(0o755)

        self.fake_home = self.base / "home"
        self.fake_home.mkdir()
        self.state_dir = self.base / "state"
        self.target_dir = self.base / "target-active"
        self.target_dir.mkdir()

        self.fake_bin = self.base / "bin"
        _seed_posix_bin(self.fake_bin)

        # Default stubs: port 5173 free and node summary succeeds.
        _write_executable(self.fake_bin / "ss", "#!/usr/bin/env sh\nexit 0\n")
        _write_executable(self.fake_bin / "node", "#!/usr/bin/env sh\necho '[node-stub] ok'\n")

    def _run_nav_perf(self, label: str = "testrun") -> subprocess.CompletedProcess[str]:
        env = {
            "HOME": str(self.fake_home),
            "PATH": str(self.fake_bin),
            "DISPLAY": ":99",
            "SYNCIFY_NAVPERF_DIR": str(self.state_dir),
            "CARGO_TARGET_DIR": str(self.target_dir),
        }
        return subprocess.run(
            ["bash", str(self.script), label],
            cwd=self.fixture_repo,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )

    def _spawn_unrelated_process(self, marker_arg: str) -> subprocess.Popen[str]:
        proc = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(60)", marker_arg],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            text=True,
            start_new_session=True,
        )
        self.addCleanup(_terminate_proc, proc)
        return proc

    def test_setsid_cleanup_kills_child_tree_and_spares_unrelated_processes(self) -> None:
        sibling_vite = self._spawn_unrelated_process("vite --port 4173")
        sibling_syncify = self._spawn_unrelated_process(
            f"{self.base / 'other-target' / 'debug' / 'syncify-tauri'}"
        )

        meta_file = self.base / "npm-meta.txt"
        child_pid_file = self.base / "child-pid.txt"
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    "set -euo pipefail",
                    f'ps -o pid=,pgid=,sid= -p "$$" > "{meta_file}"',
                    "sleep 60 &",
                    f'echo "$!" > "{child_pid_file}"',
                    'printf \'%s\\n\' \'{"label":"testrun","finishedAt":"2026-01-01T00:00:00Z","summary":[],"ipc":{}}\' > "$VITE_NAVPERF_COLLECT"',
                    "wait",
                    "",
                ]
            ),
        )

        proc = self._run_nav_perf("testrun")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        pid_str, pgid_str, sid_str = meta_file.read_text(encoding="utf-8").split()
        app_pid = int(pid_str)
        self.assertEqual(
            app_pid,
            int(pgid_str),
            "APP_PID must lead its own process group via setsid",
        )
        self.assertEqual(
            app_pid,
            int(sid_str),
            "APP_PID must lead its own session via setsid",
        )

        child_pid = int(child_pid_file.read_text(encoding="utf-8").strip())
        self.assertFalse(_is_pid_alive(app_pid), "APP_PID should be terminated on exit")
        self.assertFalse(_is_pid_alive(child_pid), "Descendant process should be terminated on exit")

        # Give signals a brief moment to settle, then confirm unrelated siblings survived.
        time.sleep(0.1)
        self.assertIsNone(
            sibling_vite.poll(),
            "Unrelated vite process must not be killed by nav-perf.sh cleanup",
        )
        self.assertIsNone(
            sibling_syncify.poll(),
            "Unrelated syncify-tauri process from another target must not be killed",
        )

    def test_cleanup_escalates_to_sigkill_when_child_ignores_sigterm(self) -> None:
        stubborn_pid_file = self.base / "stubborn-pid.txt"
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    "set -euo pipefail",
                    'bash -c "trap \'\' TERM; sleep 60" &',
                    f'echo "$!" > "{stubborn_pid_file}"',
                    'printf \'%s\\n\' \'{"label":"sigkill","finishedAt":"2026-01-01T00:00:00Z","summary":[],"ipc":{}}\' > "$VITE_NAVPERF_COLLECT"',
                    "wait",
                    "",
                ]
            ),
        )

        proc = self._run_nav_perf("sigkill")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        stubborn_pid = int(stubborn_pid_file.read_text(encoding="utf-8").strip())
        self.assertFalse(
            _is_pid_alive(stubborn_pid),
            "SIGTERM-ignoring process in APP_PID group must be terminated with SIGKILL",
        )

    def test_preflight_allows_unrelated_vitest_process(self) -> None:
        sibling_vitest = self._spawn_unrelated_process("vitest --watch")
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    "set -euo pipefail",
                    'printf \'%s\\n\' \'{"label":"vitest-ok","finishedAt":"2026-01-01T00:00:00Z","summary":[],"ipc":{}}\' > "$VITE_NAVPERF_COLLECT"',
                    "sleep 60",
                    "",
                ]
            ),
        )

        proc = self._run_nav_perf("vitest-ok")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIsNone(
            sibling_vitest.poll(),
            "Unrelated vitest process must not block pre-flight or be terminated",
        )

    def test_preflight_blocks_when_port_5173_is_listening(self) -> None:
        _write_executable(
            self.fake_bin / "ss",
            '#!/usr/bin/env sh\necho "LISTEN 0 511 127.0.0.1:5173 0.0.0.0:*"\n',
        )
        _write_executable(self.fake_bin / "npm", "#!/usr/bin/env sh\nexit 99\n")

        proc = self._run_nav_perf("port-busy")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("5173", proc.stderr)

    def test_preflight_blocks_when_syncify_tauri_uses_same_target_dir(self) -> None:
        same_target_bin = self.target_dir / "debug" / "syncify-tauri"
        self._spawn_unrelated_process(str(same_target_bin))
        _write_executable(self.fake_bin / "npm", "#!/usr/bin/env sh\nexit 99\n")

        proc = self._run_nav_perf("same-target")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("syncify-tauri", proc.stderr)


if __name__ == "__main__":
    unittest.main()
