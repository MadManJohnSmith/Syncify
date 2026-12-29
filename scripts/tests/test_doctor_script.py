#!/usr/bin/env python3
"""Behavior tests for tools/doctor.sh.

Verifies repo-root resolution from subdirectories (e.g., ui/), CI-parity
prerequisite checks (Rust 1.98.1 + clippy/rustfmt, flac, ffmpeg, ruff==0.17.7,
Node 20/npm, ui/dist, git core.hooksPath), and the informational exit-0
contract using isolated fixtures and stubbed binaries.
"""

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
DOCTOR_SCRIPT = REPO_ROOT / "tools" / "doctor.sh"

POSIX_TOOLS = (
    "awk",
    "basename",
    "bash",
    "dirname",
    "env",
    "git",
    "head",
    "sed",
    "sh",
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
    # Deterministic non-tmpfs filesystem type regardless of where tempfile lives.
    _write_executable(bin_dir / "stat", "#!/usr/bin/env sh\necho ext4\n")


def _install_complete_stubs(
    bin_dir: Path,
    *,
    rustc_version: str = "1.98.1",
    has_clippy: bool = True,
    has_rustfmt: bool = True,
    ruff_version: str | None = "0.17.7",
    node_version: str | None = "v20.18.0",
    has_npm: bool = True,
    has_flac: bool = True,
    has_ffmpeg: bool = True,
) -> None:
    clippy_case = (
        '  clippy) echo "clippy 0.1.98"; exit 0 ;;'
        if has_clippy
        else "  clippy) exit 1 ;;"
    )
    fmt_case = (
        '  fmt) echo "rustfmt 1.8.0-stable"; exit 0 ;;'
        if has_rustfmt
        else "  fmt) exit 1 ;;"
    )
    _write_executable(
        bin_dir / "cargo",
        "\n".join(
            [
                "#!/usr/bin/env sh",
                'case "${1:-}" in',
                '  --version) echo "cargo 1.98.1 (abc123 2026-01-01)"; exit 0 ;;',
                '  nextest) echo "cargo-nextest 0.9.151"; exit 0 ;;',
                clippy_case,
                fmt_case,
                "  *) exit 0 ;;",
                "esac",
                "",
            ]
        ),
    )
    _write_executable(
        bin_dir / "rustc",
        f'#!/usr/bin/env sh\necho "rustc {rustc_version} (abc123 2026-01-01)"\n',
    )
    _write_executable(
        bin_dir / "pkg-config",
        "\n".join(
            [
                "#!/usr/bin/env sh",
                'if [ "${1:-}" = "--exists" ]; then exit 0; fi',
                'if [ "${1:-}" = "--modversion" ] && [ "${2:-}" = "openssl" ]; then echo "3.2.1"; exit 0; fi',
                "exit 0",
                "",
            ]
        ),
    )
    if ruff_version is not None:
        _write_executable(
            bin_dir / "ruff",
            f'#!/usr/bin/env sh\necho "ruff {ruff_version}"\n',
        )
    if node_version is not None:
        _write_executable(
            bin_dir / "node",
            f'#!/usr/bin/env sh\necho "{node_version}"\n',
        )
    if has_npm:
        _write_executable(bin_dir / "npm", '#!/usr/bin/env sh\necho "10.8.2"\n')
    if has_flac:
        _write_executable(bin_dir / "flac", '#!/usr/bin/env sh\necho "flac 1.4.3"\n')
    if has_ffmpeg:
        _write_executable(
            bin_dir / "ffmpeg",
            '#!/usr/bin/env sh\necho "ffmpeg version 7.0.1"\n',
        )


@unittest.skipIf(sys.platform.startswith("win"), "tools/doctor.sh es maquinaria POSIX")
class DoctorScriptTest(unittest.TestCase):
    """Regresiones para tools/doctor.sh desde raiz y subdirectorios."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)

        self.fixture_repo = base / "syncify-fixture"
        self.fixture_repo.mkdir()
        (self.fixture_repo / "ui").mkdir()
        (self.fixture_repo / "tools").mkdir()

        self.script = self.fixture_repo / "tools" / "doctor.sh"
        shutil.copy2(DOCTOR_SCRIPT, self.script)
        self.script.chmod(0o755)

        (self.fixture_repo / "rust-toolchain.toml").write_text(
            '[toolchain]\nchannel = "1.98.1"\n',
            encoding="utf-8",
        )
        ruff_pin = self.fixture_repo / "scripts" / "ci" / "ruff-version"
        ruff_pin.parent.mkdir(parents=True, exist_ok=True)
        ruff_pin.write_text("0.17.7\n", encoding="utf-8")

        subprocess.run(
            ["git", "init", "-q"],
            cwd=self.fixture_repo,
            check=True,
            capture_output=True,
            text=True,
        )

        self.fake_home = base / "home"
        self.fake_home.mkdir()
        self.fake_bin = base / "bin"
        _seed_posix_bin(self.fake_bin)

    def _run_doctor(self, cwd: Path) -> subprocess.CompletedProcess[str]:
        env = {
            "HOME": str(self.fake_home),
            "PATH": str(self.fake_bin),
        }
        return subprocess.run(
            ["bash", str(self.script)],
            cwd=cwd,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )

    def test_root_and_ui_subdirectory_produce_identical_complete_output(self) -> None:
        for rel in (".venv", "node_modules", "ui/node_modules", "ui/dist"):
            (self.fixture_repo / rel).mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["git", "config", "core.hooksPath", ".githooks"],
            cwd=self.fixture_repo,
            check=True,
            capture_output=True,
            text=True,
        )
        _install_complete_stubs(self.fake_bin)

        root_proc = self._run_doctor(self.fixture_repo)
        ui_proc = self._run_doctor(self.fixture_repo / "ui")

        self.assertEqual(root_proc.returncode, 0, root_proc.stderr)
        self.assertEqual(ui_proc.returncode, 0, ui_proc.stderr)
        self.assertEqual(root_proc.stdout, ui_proc.stdout)

        output = ui_proc.stdout
        self.assertIn("syncify-target-syncify-fixture", output)
        self.assertNotIn("syncify-target-ui", output)
        self.assertNotIn("FALTA", output)
        self.assertIn("ok     .venv presente", output)
        self.assertIn("ok     node_modules de la raiz", output)
        self.assertIn("ok     ui/node_modules presente", output)
        self.assertIn("ok     ui/dist presente", output)
        self.assertIn("ok     rustc 1.98.1 coincide con rust-toolchain.toml (1.98.1)", output)
        self.assertIn("ok     clippy instalado", output)
        self.assertIn("ok     rustfmt instalado", output)
        self.assertIn("ok     flac en PATH", output)
        self.assertIn("ok     ffmpeg en PATH", output)
        self.assertIn("ok     ruff 0.17.7", output)
        self.assertIn("ok     node v20.18.0", output)
        self.assertIn("ok     npm en PATH", output)
        self.assertIn("ok     git core.hooksPath=.githooks", output)
        self.assertIn("Entorno completo", output)

    def test_missing_prerequisites_warn_and_exit_zero_from_subdirectory(self) -> None:
        # Leave .venv, node_modules, ui/node_modules, ui/dist, tools, and hooksPath missing.
        proc = self._run_doctor(self.fixture_repo / "ui")

        self.assertEqual(proc.returncode, 0, proc.stderr)
        output = proc.stdout
        self.assertIn("syncify-target-syncify-fixture", output)
        self.assertNotIn("syncify-target-ui", output)
        self.assertIn("FALTA  rustc no esta en PATH", output)
        self.assertIn("1.98.1", output)
        self.assertIn("FALTA  falta el componente clippy", output)
        self.assertIn("FALTA  falta el componente rustfmt", output)
        self.assertIn("FALTA  falta flac en PATH", output)
        self.assertIn("FALTA  falta ffmpeg en PATH", output)
        self.assertIn("FALTA  falta .venv", output)
        self.assertIn("FALTA  falta ruff (CI fija ruff==0.17.7)", output)
        self.assertIn("FALTA  falta node en PATH", output)
        self.assertIn("FALTA  falta npm en PATH", output)
        self.assertIn("FALTA  falta node_modules en la raiz", output)
        self.assertIn("FALTA  falta ui/node_modules", output)
        self.assertIn("FALTA  falta ui/dist", output)
        self.assertIn("git config core.hooksPath .githooks", output)
        self.assertIn("Entorno incompleto", output)

    def test_version_mismatches_and_venv_ruff_detection_warn_and_exit_zero(self) -> None:
        for rel in (".venv", "node_modules", "ui/node_modules", "ui/dist"):
            (self.fixture_repo / rel).mkdir(parents=True, exist_ok=True)
        # Provide ruff via .venv/bin/ruff with a non-CI version to verify .venv lookup order.
        _write_executable(
            self.fixture_repo / ".venv" / "bin" / "ruff",
            '#!/usr/bin/env sh\necho "ruff 0.16.0"\n',
        )
        subprocess.run(
            ["git", "config", "core.hooksPath", ".custom-hooks"],
            cwd=self.fixture_repo,
            check=True,
            capture_output=True,
            text=True,
        )
        _install_complete_stubs(
            self.fake_bin,
            rustc_version="1.97.0",
            has_clippy=False,
            has_rustfmt=False,
            ruff_version="0.17.7",  # Should be shadowed by .venv/bin/ruff
            node_version="v22.14.0",
        )

        proc = self._run_doctor(self.fixture_repo / "ui")

        self.assertEqual(proc.returncode, 0, proc.stderr)
        output = proc.stdout
        self.assertIn("FALTA  rustc activo es 1.97.0, pero rust-toolchain.toml fija 1.98.1", output)
        self.assertIn("FALTA  falta el componente clippy", output)
        self.assertIn("FALTA  falta el componente rustfmt", output)
        self.assertIn("FALTA  ruff 0.16.0 (.venv/bin/ruff), pero CI fija ruff==0.17.7", output)
        self.assertIn("FALTA  node v22.14.0 en PATH, pero CI usa Node 20", output)
        self.assertIn("FALTA  git core.hooksPath no apunta a .githooks (actual: .custom-hooks)", output)


if __name__ == "__main__":
    unittest.main()
