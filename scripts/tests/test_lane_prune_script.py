#!/usr/bin/env python3
"""Offline behavior tests for tools/lane-prune.sh.

Verifies stale worktree resilience, retained worktree cache protection,
exact-basename precedence, delimiter-bounded numeric fallback, ambiguous
multi-match skipping, and dry-run/apply semantics using isolated temporary
git repositories and stubbed binaries.
"""

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
LANE_PRUNE_SCRIPT = REPO_ROOT / "tools" / "lane-prune.sh"

POSIX_TOOLS = (
    "awk",
    "basename",
    "bash",
    "dirname",
    "env",
    "git",
    "grep",
    "head",
    "rm",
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
    # Deterministic pgrep stub: report no live cargo processes on the host.
    _write_executable(bin_dir / "pgrep", "#!/usr/bin/env sh\nexit 1\n")


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
    )


@unittest.skipIf(sys.platform.startswith("win"), "tools/lane-prune.sh es maquinaria POSIX")
class LanePruneScriptTest(unittest.TestCase):
    """Regresiones de seguridad y robustez para tools/lane-prune.sh."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()

        self.origin_repo = self.base / "origin.git"
        self.origin_repo.mkdir()
        _git(self.origin_repo, "init", "--bare", "-q", "-b", "main")

        self.main_repo = self.base / "syncify-main"
        self.main_repo.mkdir()
        _git(self.main_repo, "init", "-q", "-b", "main")
        _git(self.main_repo, "config", "user.name", "Test User")
        _git(self.main_repo, "config", "user.email", "test@example.com")
        _git(self.main_repo, "remote", "add", "origin", str(self.origin_repo))

        (self.main_repo / "README.md").write_text("seed\n", encoding="utf-8")
        (self.main_repo / "tools").mkdir()
        self.script = self.main_repo / "tools" / "lane-prune.sh"
        shutil.copy2(LANE_PRUNE_SCRIPT, self.script)
        self.script.chmod(0o755)

        _git(self.main_repo, "add", "README.md", "tools/lane-prune.sh")
        _git(self.main_repo, "commit", "-q", "-m", "initial")
        _git(self.main_repo, "push", "-q", "-u", "origin", "main")

        self.fake_home = self.base / "home"
        self.cache_dir = self.fake_home / ".cache"
        self.cache_dir.mkdir(parents=True)

        self.fake_bin = self.base / "bin"
        _seed_posix_bin(self.fake_bin)

    def _add_worktree(self, name: str, branch: str, *, unmerged: bool = False, dirty: bool = False) -> Path:
        wt_path = self.base / name
        _git(self.main_repo, "worktree", "add", "-q", "-b", branch, str(wt_path), "origin/main")
        if unmerged:
            (wt_path / "feature.txt").write_text("wip\n", encoding="utf-8")
            _git(wt_path, "add", "feature.txt")
            _git(wt_path, "commit", "-q", "-m", f"unmerged work on {branch}")
        if dirty:
            (wt_path / "dirty.txt").write_text("uncommitted\n", encoding="utf-8")
        return wt_path

    def _make_cache(self, dirname: str) -> Path:
        path = self.cache_dir / dirname
        path.mkdir(parents=True, exist_ok=True)
        (path / "marker").write_text("cache\n", encoding="utf-8")
        return path

    def _run_prune(self, *args: str) -> subprocess.CompletedProcess[str]:
        env = {
            "HOME": str(self.fake_home),
            "PATH": str(self.fake_bin),
        }
        return subprocess.run(
            ["bash", str(self.script), *args],
            cwd=self.main_repo,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )

    def test_merged_branch_12_does_not_delete_retained_target_120(self) -> None:
        retained_wt = self._add_worktree("120", "feat/120-active", unmerged=True)
        retained_cache = self._make_cache("syncify-target-120")

        merged_wt = self._add_worktree("work-twelve", "fix/12-cleanup")
        merged_cache = self._make_cache("syncify-target-12-cleanup")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(merged_wt.exists(), "merged worktree should be removed")
        self.assertFalse(merged_cache.exists(), "merged delimiter-bounded cache should be removed")
        self.assertTrue(retained_wt.exists(), "unmerged worktree must be retained")
        self.assertTrue(retained_cache.exists(), "syncify-target-120 must NOT be deleted")

    def test_merged_branch_12_without_own_cache_never_touches_target_120(self) -> None:
        retained_wt = self._add_worktree("lane-120", "feat/120-active", unmerged=True)
        retained_cache = self._make_cache("syncify-target-120")

        merged_wt = self._add_worktree("work-twelve", "fix/12-only")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(merged_wt.exists())
        self.assertTrue(retained_wt.exists())
        self.assertTrue(
            retained_cache.exists(),
            "numeric fallback for issue 12 must not match syncify-target-120",
        )

    def test_retained_worktree_exact_basename_cache_protected_from_numeric_fallback(self) -> None:
        retained_wt = self._add_worktree("12-wip", "chore/wip", dirty=True)
        retained_cache = self._make_cache("syncify-target-12-wip")

        merged_wt = self._add_worktree("work-twelve", "fix/12-done")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(merged_wt.exists())
        self.assertTrue(retained_wt.exists())
        self.assertTrue(
            retained_cache.exists(),
            "cache owned by retained dirty worktree 12-wip must not be deleted",
        )

    def test_ambiguous_numeric_multi_match_is_skipped(self) -> None:
        merged_wt = self._add_worktree("work-ambig", "fix/42-task")
        cache_a = self._make_cache("syncify-target-42-a")
        cache_b = self._make_cache("syncify-target-42-b")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(merged_wt.exists())
        self.assertIn("ambiguo", proc.stderr.lower())
        self.assertTrue(cache_a.exists(), "ambiguous candidate A must not be deleted")
        self.assertTrue(cache_b.exists(), "ambiguous candidate B must not be deleted")

    def test_missing_worktree_path_does_not_abort_dry_run_or_apply(self) -> None:
        stale_wt = self._add_worktree("stale-lane", "fix/77-stale")
        valid_wt = self._add_worktree("valid-lane", "fix/88-valid")
        valid_cache = self._make_cache("syncify-target-valid-lane")

        # Simulate manual deletion of the worktree directory without git worktree prune.
        shutil.rmtree(stale_wt)

        dry = self._run_prune()
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertIn("ausente", dry.stderr.lower())
        self.assertIn(str(valid_wt), dry.stdout)
        self.assertIn(str(valid_cache), dry.stdout)
        self.assertTrue(valid_wt.exists(), "dry-run must not remove worktrees")
        self.assertTrue(valid_cache.exists(), "dry-run must not remove caches")

        applied = self._run_prune("--apply")
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertFalse(valid_wt.exists())
        self.assertFalse(valid_cache.exists())

        porcelain = _git(self.main_repo, "worktree", "list", "--porcelain").stdout
        self.assertNotIn("stale-lane", porcelain, "git worktree prune should clean stale entry")


if __name__ == "__main__":
    unittest.main()
