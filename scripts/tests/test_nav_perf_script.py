#!/usr/bin/env python3
"""Offline behavior tests for tools/nav-perf.sh.

Verifies setsid process-group isolation, scoped process-group termination
(SIGTERM -> SIGKILL fallback) without signalling unrelated vite/syncify-tauri
siblings, and narrowed pre-flight checks for port 5173 and TARGET_DIR
collisions using stubbed binaries.
"""

import os
import shutil
import signal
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
    if path.is_symlink() or path.exists():
        path.unlink()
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
    # Deterministic stubs for ss (no port 5173 listener) and node (summary printer).
    _write_executable(bin_dir / "ss", "#!/usr/bin/env sh\nexit 0\n")
    _write_executable(bin_dir / "node", "#!/usr/bin/env sh\nexit 0\n")


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    # Treat zombie processes as no longer alive.
    stat_path = Path(f"/proc/{pid}/stat")
    if stat_path.exists():
        try:
            fields = stat_path.read_text(encoding="utf-8").rsplit(")", 1)[1].split()
            if fields and fields[0] == "Z":
                return False
        except OSError:
            return False
    return True


def _wait_for_exit(pid: int, timeout: float = 3.0) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not _pid_alive(pid):
            return True
        time.sleep(0.05)
    return not _pid_alive(pid)


@unittest.skipIf(sys.platform.startswith("win"), "tools/nav-perf.sh es maquinaria POSIX")
class NavPerfScriptTest(unittest.TestCase):
    """Regresiones de aislamiento de procesos y pre-flight para tools/nav-perf.sh."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()

        self.fixture_repo = self.base / "syncify-fixture"
        (self.fixture_repo / "tools").mkdir(parents=True)
        self.script = self.fixture_repo / "tools" / "nav-perf.sh"
        shutil.copy2(NAV_PERF_SCRIPT, self.script)
        self.script.chmod(0o755)

        self.fake_home = self.base / "home"
        self.fake_home.mkdir()
        self.state_dir = self.base / "state"
        self.target_dir = self.base / "target-navperf"
        self.target_dir.mkdir()

        self.fake_bin = self.base / "bin"
        _seed_posix_bin(self.fake_bin)

    def _spawn_unrelated_sibling(self, *marker_args: str) -> subprocess.Popen[str]:
        proc = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(60)", *marker_args],
            start_new_session=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            text=True,
        )

        def _cleanup() -> None:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait(timeout=5)

        self.addCleanup(_cleanup)
        return proc

    def _run_nav_perf(self, label: str) -> subprocess.CompletedProcess[str]:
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

    def test_setsid_process_group_isolation_preserves_unrelated_siblings(self) -> None:
        sibling_vite = self._spawn_unrelated_sibling("vite", "--port", "4173")
        sibling_tauri = self._spawn_unrelated_sibling("/unrelated/target/debug/syncify-tauri")

        info_file = self.base / "npm-info.txt"
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    "set -euo pipefail",
                    "sleep 60 &",
                    "child_pid=$!",
                    'pgid="$(ps -o pgid= -p $$ | tr -d " ")"',
                    'child_pgid="$(ps -o pgid= -p "$child_pid" | tr -d " ")"',
                    f'printf "pid=%s\\npgid=%s\\nchild_pid=%s\\nchild_pgid=%s\\n" "$$" "$pgid" "$child_pid" "$child_pgid" > "{info_file}"',
                    'printf \'{"label":"before","finishedAt":"2026-12-31T00:00:00Z","summary":[],"ipc":{}}\\n\' > "$VITE_NAVPERF_COLLECT"',
                    "wait",
                    "",
                ]
            ),
        )
        # Ensure `tr` is available in fake_bin for the stub above.
        tr_path = shutil.which("tr")
        assert tr_path is not None
        (self.fake_bin / "tr").symlink_to(tr_path)

        proc = self._run_nav_perf("before")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        info = dict(
            line.split("=", 1)
            for line in info_file.read_text(encoding="utf-8").strip().splitlines()
        )
        npm_pid = int(info["pid"])
        npm_pgid = int(info["pgid"])
        child_pid = int(info["child_pid"])
        child_pgid = int(info["child_pgid"])

        self.assertEqual(npm_pid, npm_pgid, "npm must lead its own process group via setsid")
        self.assertEqual(child_pgid, npm_pgid, "grandchild must inherit npm process group")
        self.assertTrue(_wait_for_exit(npm_pid), "npm process must be terminated on cleanup")
        self.assertTrue(_wait_for_exit(child_pid), "grandchild process must be terminated on cleanup")

        self.assertIsNone(sibling_vite.poll(), "unrelated vite sibling must remain running")
        self.assertIsNone(
            sibling_tauri.poll(),
            "unrelated syncify-tauri sibling from another target dir must remain running",
        )

    def test_cleanup_falls_back_to_sigkill_when_child_ignores_sigterm(self) -> None:
        info_file = self.base / "sigkill-info.txt"
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    "trap '' TERM",
                    "bash -c \"trap '' TERM; sleep 60\" &",
                    "child_pid=$!",
                    f'printf "pid=%s\\nchild_pid=%s\\n" "$$" "$child_pid" > "{info_file}"',
                    'printf \'{"label":"kill","finishedAt":"2026-12-31T00:00:00Z","summary":[],"ipc":{}}\\n\' > "$VITE_NAVPERF_COLLECT"',
                    "sleep 60",
                    "",
                ]
            ),
        )

        proc = self._run_nav_perf("kill")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        info = dict(
            line.split("=", 1)
            for line in info_file.read_text(encoding="utf-8").strip().splitlines()
        )
        self.assertTrue(_wait_for_exit(int(info["pid"])), "SIGTERM-ignoring leader must be SIGKILLed")
        self.assertTrue(
            _wait_for_exit(int(info["child_pid"])),
            "SIGTERM-ignoring grandchild must be SIGKILLed",
        )

    def test_preflight_allows_unrelated_vitest_process(self) -> None:
        sibling_vitest = self._spawn_unrelated_sibling("vitest", "run")
        _write_executable(
            self.fake_bin / "npm",
            "\n".join(
                [
                    "#!/usr/bin/env bash",
                    'printf \'{"label":"vitest","finishedAt":"2026-12-31T00:00:00Z","summary":[],"ipc":{}}\\n\' > "$VITE_NAVPERF_COLLECT"',
                    "sleep 60",
                    "",
                ]
            ),
        )

        proc = self._run_nav_perf("vitest")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIsNone(sibling_vitest.poll(), "unrelated vitest process must not be killed")

    def test_preflight_blocks_on_port_5173_listener(self) -> None:
        npm_called = self.base / "npm-called"
        _write_executable(
            self.fake_bin / "ss",
            '#!/usr/bin/env sh\necho "LISTEN 0 511 127.0.0.1:5173 0.0.0.0:*"\n',
        )
        _write_executable(
            self.fake_bin / "npm",
            f'#!/usr/bin/env sh\necho called > "{npm_called}"\n',
        )

        proc = self._run_nav_perf("port-busy")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("5173", proc.stderr)
        self.assertFalse(npm_called.exists(), "npm must not start when port 5173 is occupied")

    def test_preflight_blocks_on_syncify_tauri_using_same_target_dir(self) -> None:
        npm_called = self.base / "npm-called"
        _write_executable(
            self.fake_bin / "pgrep",
            f'#!/usr/bin/env sh\necho "99999 {self.target_dir}/debug/syncify-tauri"\n',
        )
        _write_executable(
            self.fake_bin / "npm",
            f'#!/usr/bin/env sh\necho called > "{npm_called}"\n',
        )

        proc = self._run_nav_perf("target-busy")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("syncify-tauri", proc.stderr)
        self.assertIn(str(self.target_dir), proc.stderr)
        self.assertFalse(npm_called.exists(), "npm must not start on same-target syncify-tauri")


if __name__ == "__main__":
    unittest.main()
