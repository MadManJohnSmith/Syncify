#!/usr/bin/env python3
"""Local sweep artifacts must not travel in the tree (SYNC-AUD-074).

The audit found 22 files of machine output committed by mistake: 13 `*.txt`
under `src-tauri/` and 9 under `ui/`, none of them ignored, none referenced
anywhere, ~240 KB that travelled in every checkout and every release. Their
content was also stale and actively misleading: `ui/build_output.txt` still
showed a `vue-tsc` error and `ui/tauri_dev_output.txt` a `tauri-cli` panic,
which reads as "the UI build is broken" to anyone who opens them.

The repair removes them from the tree and declares the families in
`.gitignore`. This module is the gate that keeps them from coming back. It is
hermetic: no network, no writes, and the git-backed assertions degrade to
`skipTest` outside a checkout instead of failing.
"""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent

# The 22 files that were tracked. Kept by name so a regression reports the
# exact path that came back instead of a count.
REMOVED_SWEEP_ARTIFACTS = (
    "src-tauri/check_err.txt",
    "src-tauri/current_tests.txt",
    "src-tauri/db_evidence.txt",
    "src-tauri/db_verification_output.txt",
    "src-tauri/full_test_results.txt",
    "src-tauri/run_out.txt",
    "src-tauri/test_err.txt",
    "src-tauri/test_list.txt",
    "src-tauri/test_out.txt",
    "src-tauri/test_out2.txt",
    "src-tauri/test_out_isolated.txt",
    "src-tauri/test_output.txt",
    "src-tauri/tests.txt",
    "ui/build_logs.txt",
    "ui/build_logs2.txt",
    "ui/build_logs3.txt",
    "ui/build_logs4.txt",
    "ui/build_logs5.txt",
    "ui/build_output.txt",
    "ui/build_output_2.txt",
    "ui/build_output_3.txt",
    "ui/tauri_dev_output.txt",
)

# The `*.txt` files the project legitimately versions. The requirements files
# are dependency manifests; the playlist-import fixture carries `.txt` because
# that extension IS the input format `parse_playlist_file` dispatches on, so
# renaming it would test a format the parser never sees.
ALLOWED_TRACKED_TXT = (
    "requirements.txt",
    "scripts/requirements.txt",
    "src-tauri/tests/fixtures/playlists_import/sample.txt",
    # Fuente única de las 11 globs SEC-011 (una por línea), consumida por los
    # dos ensamblados: Linux con rsync --exclude-from (#244) y Windows desde
    # #247 (assemble_portable.ps1).
    "scripts/ci/exclusions.txt",
    # Plantilla del LEEME que assemble_portable.ps1 copia tal cual a la raíz
    # del portable Windows (#247): el texto vive en fichero, no en un
    # here-string del workflow.
    "scripts/ci/portable/LEEME.txt",
    # Licencias OFL de las fuentes de marca (brand/fonts/): deben viajar
    # junto a los .woff2 que se distribuyen.
    "brand/fonts/OFL-Inter.txt",
    "brand/fonts/OFL-JetBrainsMono.txt",
    "brand/fonts/OFL-Unbounded.txt",
)

# Directories that are build output or dependencies, never repository content.
IGNORED_TREES = ("target", "node_modules", "dist", ".audit_tmp", "coverage")


def _git(*args):
    """Run a read-only git command, or return None outside a checkout."""
    if shutil.which("git") is None:
        return None
    try:
        completed = subprocess.run(
            ["git", *args],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if completed.returncode != 0:
        return None
    return completed.stdout


class SweepArtifactHygieneTests(unittest.TestCase):
    """The 22 sweep files stay out of the tree and stay ignored."""

    def test_removed_sweep_artifacts_stay_absent_and_ignored(self):
        """The removed sweep files do not come back, and git still ignores them."""
        for relative in REMOVED_SWEEP_ARTIFACTS:
            with self.subTest(path=relative):
                self.assertFalse(
                    (REPO_ROOT / relative).exists(),
                    f"local sweep output came back: {relative}",
                )
        if _git("rev-parse", "--is-inside-work-tree") is None:
            self.skipTest("not a git checkout; the ignore gate needs git")
        for relative in REMOVED_SWEEP_ARTIFACTS:
            with self.subTest(path=relative):
                completed = subprocess.run(
                    ["git", "check-ignore", "--no-index", "-q", "--", relative],
                    cwd=REPO_ROOT,
                    capture_output=True,
                    timeout=60,
                    check=False,
                )
                self.assertEqual(
                    completed.returncode,
                    0,
                    f"{relative} is not ignored any more",
                )

    def test_source_trees_carry_no_txt_artefacts(self):
        """Source trees hold no undeclared `.txt` files.

        This distinguishes local command output from a versioned `.txt` fixture
        whose extension is part of the playlist-parser contract.
        """
        leftovers = []
        for root in ("src-tauri", "ui"):
            for path in (REPO_ROOT / root).rglob("*.txt"):
                if any(part in IGNORED_TREES for part in path.parts):
                    continue
                relative = path.relative_to(REPO_ROOT).as_posix()
                if relative in ALLOWED_TRACKED_TXT:
                    continue
                leftovers.append(relative)
        self.assertEqual(
            leftovers, [], f"undeclared .txt output is back in the source trees: {leftovers}"
        )

    def test_gitignore_declares_the_sweep_families(self):
        """The families are declared, so a regenerated file is ignored."""
        gitignore = (REPO_ROOT / ".gitignore").read_text(encoding="utf-8")
        for pattern in (
            "src-tauri/test_out*.txt",
            "src-tauri/test_output.txt",
            "src-tauri/test_err.txt",
            "src-tauri/db_verification_output.txt",
            "ui/build_output*.txt",
            "ui/build_log*.txt",
            "ui/tauri_dev_output.txt",
        ):
            with self.subTest(pattern=pattern):
                self.assertIn(
                    pattern,
                    gitignore,
                    f".gitignore no longer declares {pattern!r}; regenerated "
                    f"sweep output would be committed again",
                )

    def test_only_declared_txt_files_are_tracked(self):
        """The allowlist is a permission list, not an inventory.

        Tracked `.txt` must be a subset of it — that is the invariant this
        module exists for. Equality is not the invariant: a fixture may be
        added to the tree and the allowlist before the workflow commits it, so
        the other direction is checked against the working tree instead.
        """
        tracked = _git("ls-files", "*.txt")
        if tracked is None:
            self.skipTest("not a git checkout; the tracked-txt gate needs git")
        declared = set(ALLOWED_TRACKED_TXT)
        undeclared = sorted(
            line for line in tracked.splitlines() if line and line not in declared
        )
        self.assertEqual(undeclared, [], f"tracked .txt outside the allowlist: {undeclared}")
        missing = sorted(path for path in declared if not (REPO_ROOT / path).exists())
        self.assertEqual(missing, [], f"allowlist entry no longer exists: {missing}")

    def test_the_allowed_playlist_fixture_is_still_used_by_the_parser_test(self):
        """The allowlist may not outlive the fixture that justifies it.

        A `.txt` allowed "for the tests" that no test reads is exactly the kind
        of leftover this module exists to catch, so the exemption is bound to
        the Rust test that consumes the file.
        """
        fixture = "src-tauri/tests/fixtures/playlists_import/sample.txt"
        self.assertIn(fixture, ALLOWED_TRACKED_TXT)
        self.assertTrue(
            (REPO_ROOT / fixture).is_file(), f"the allowlisted fixture is gone: {fixture}"
        )
        consumer = (REPO_ROOT / "src-tauri/tests/playlist_file_import_test.rs").read_text(
            encoding="utf-8"
        )
        self.assertIn(
            '"sample.txt"',
            consumer,
            "the allowlisted fixture is no longer read by the playlist parser test; "
            "drop it from the allowlist instead of keeping a dead exemption",
        )

    def test_the_allowed_packaging_exclusions_are_still_consumed_by_the_assembler(self):
        """The exclusions allowlist entry is bound to its consumer.

        A `.txt` allowed "for packaging" that no script reads is exactly the
        kind of leftover this module exists to catch, so the exemption is
        bound to the assembly script that applies it.
        """
        source = "scripts/ci/exclusions.txt"
        self.assertIn(source, ALLOWED_TRACKED_TXT)
        self.assertTrue(
            (REPO_ROOT / source).is_file(), f"the allowlisted source is gone: {source}"
        )
        linux_consumer = (REPO_ROOT / "scripts/ci/assemble_raw.sh").read_text(
            encoding="utf-8"
        )
        self.assertIn(
            "--exclude-from",
            linux_consumer,
            "the Linux assembler no longer applies the exclusions source; "
            "drop it from the allowlist instead of keeping a dead exemption",
        )
        windows_consumer = (REPO_ROOT / "scripts/ci/assemble_portable.ps1").read_text(
            encoding="utf-8"
        )
        self.assertIn(
            source,
            windows_consumer,
            "the Windows portable assembler no longer applies the exclusions source; "
            "drop it from the allowlist instead of keeping a dead exemption",
        )

    def test_environment_symlinks_and_directories_are_ignored(self):
        """`.gitignore` ignores both directory and symlink forms of env paths.

        `tools/lane-setup.sh` links `.venv`, `node_modules`, and
        `ui/node_modules` from the main checkout into lane worktrees. Trailing
        slashes on `.gitignore` patterns only match real directories and leave
        symlinks untracked in `git status`.
        """
        if shutil.which("git") is None:
            self.skipTest("git is not available; the ignore gate needs git")

        env_paths = (".venv", "node_modules", "ui/node_modules")

        def run_git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                ["git", "-c", "core.excludesfile=", *args],
                cwd=repo,
                capture_output=True,
                text=True,
                timeout=60,
                check=False,
            )

        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            repo = tmp_root / "repo"
            repo.mkdir()

            init = run_git(repo, "init", "-q")
            self.assertEqual(init.returncode, 0, init.stderr)

            shutil.copyfile(REPO_ROOT / ".gitignore", repo / ".gitignore")
            add = run_git(repo, "add", ".gitignore")
            self.assertEqual(add.returncode, 0, add.stderr)
            commit = run_git(
                repo,
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            )
            self.assertEqual(commit.returncode, 0, commit.stderr)

            # 1. Real directories (with nested files) must stay ignored.
            for relative in env_paths:
                target_dir = repo / relative
                target_dir.mkdir(parents=True, exist_ok=True)
                (target_dir / "marker.txt").write_text("ok\n", encoding="utf-8")

            status_dirs = run_git(repo, "status", "--porcelain")
            self.assertEqual(status_dirs.returncode, 0, status_dirs.stderr)
            self.assertEqual(
                status_dirs.stdout.strip(),
                "",
                f"environment directories showed up in git status: {status_dirs.stdout!r}",
            )
            for relative in env_paths:
                with self.subTest(kind="directory", path=relative):
                    ignored = run_git(repo, "check-ignore", "-q", "--", relative)
                    self.assertEqual(
                        ignored.returncode,
                        0,
                        f"directory {relative} is not ignored by .gitignore",
                    )

            # Remove directory forms before creating symlinks at the same paths.
            for relative in env_paths:
                shutil.rmtree(repo / relative)

            # 2. Symlinks (as created by tools/lane-setup.sh) must also stay ignored.
            external = tmp_root / "main_checkout"
            for idx, relative in enumerate(env_paths):
                source_dir = external / f"env_{idx}"
                source_dir.mkdir(parents=True, exist_ok=True)
                (source_dir / "marker.txt").write_text("ok\n", encoding="utf-8")
                link_path = repo / relative
                link_path.parent.mkdir(parents=True, exist_ok=True)
                try:
                    os.symlink(source_dir, link_path, target_is_directory=True)
                except OSError as exc:
                    self.skipTest(f"symlinks are not supported in this environment: {exc}")

            status_links = run_git(repo, "status", "--porcelain")
            self.assertEqual(status_links.returncode, 0, status_links.stderr)
            self.assertEqual(
                status_links.stdout.strip(),
                "",
                f"environment symlinks showed up in git status: {status_links.stdout!r}",
            )
            for relative in env_paths:
                with self.subTest(kind="symlink", path=relative):
                    ignored = run_git(repo, "check-ignore", "-q", "--", relative)
                    self.assertEqual(
                        ignored.returncode,
                        0,
                        f"symlink {relative} is not ignored by .gitignore",
                    )


if __name__ == "__main__":
    unittest.main()
