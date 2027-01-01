#!/usr/bin/env python3
"""Behavior tests for tools/lane-prune.sh.

Verifies missing/stale worktree handling, retained-worktree cache ownership
protection, exact basename precedence, delimiter-bounded numeric fallback,
ambiguous multi-match skipping, and dry-run vs --apply behavior using isolated
temporary git repositories and stubbed binaries.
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
    # Deterministic stub so a host `cargo` process never causes flaky failures.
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
    """Regresiones de seguridad para tools/lane-prune.sh."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)

        self.fake_home = self.base / "home"
        self.cache_dir = self.fake_home / ".cache"
        self.cache_dir.mkdir(parents=True)

        self.fake_bin = self.base / "bin"
        _seed_posix_bin(self.fake_bin)

        self.repo = self.base / "syncify-main"
        self.repo.mkdir()
        (self.repo / "tools").mkdir()
        self.script = self.repo / "tools" / "lane-prune.sh"
        shutil.copy2(LANE_PRUNE_SCRIPT, self.script)
        self.script.chmod(0o755)

        _git(self.repo, "init", "-q", "-b", "main")
        _git(self.repo, "config", "user.name", "Test User")
        _git(self.repo, "config", "user.email", "test@example.com")
        (self.repo / "README.md").write_text("seed\n", encoding="utf-8")
        _git(self.repo, "add", "README.md", "tools/lane-prune.sh")
        _git(self.repo, "commit", "-q", "-m", "initial")

        main_sha = _git(self.repo, "rev-parse", "HEAD").stdout.strip()
        _git(self.repo, "update-ref", "refs/remotes/origin/main", main_sha)

    def _add_worktree(
        self,
        name: str,
        branch: str,
        *,
        unmerged_commit: bool = False,
        dirty: bool = False,
    ) -> Path:
        wt_path = self.base / name
        _git(self.repo, "worktree", "add", "-q", "-b", branch, str(wt_path), "origin/main")
        if unmerged_commit:
            (wt_path / "wip.txt").write_text("wip\n", encoding="utf-8")
            _git(wt_path, "add", "wip.txt")
            _git(wt_path, "commit", "-q", "-m", "unmerged wip")
        if dirty:
            (wt_path / "uncommitted.txt").write_text("dirty\n", encoding="utf-8")
        return wt_path

    def _make_cache(self, name: str) -> Path:
        path = self.cache_dir / name
        path.mkdir(parents=True, exist_ok=True)
        (path / "marker").write_text(name, encoding="utf-8")
        return path

    def _run_prune(self, *args: str) -> subprocess.CompletedProcess[str]:
        env = {
            "HOME": str(self.fake_home),
            "PATH": str(self.fake_bin),
        }
        return subprocess.run(
            ["bash", str(self.script), *args],
            cwd=self.repo,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )

    def test_merged_branch_12_does_not_delete_retained_target_120(self) -> None:
        retained_wt = self._add_worktree("wt-120", "feat/120-active", unmerged_commit=True)
        merged_wt = self._add_worktree("wt-old-twelve", "fix/12-cleanup")

        retained_cache = self._make_cache("syncify-target-120")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(merged_wt.exists())
        self.assertTrue(retained_wt.exists())
        self.assertTrue(
            retained_cache.exists(),
            "Merged branch 12 must never delete syncify-target-120 owned by retained worktree",
        )

    def test_missing_stale_worktree_does_not_abort_and_prunes_valid_merged(self) -> None:
        stale_wt = self._add_worktree("wt-stale", "fix/30-stale")
        shutil.rmtree(stale_wt)

        merged_wt = self._add_worktree("wt-valid-merged", "fix/31-valid")
        merged_cache = self._make_cache("syncify-target-wt-valid-merged")

        dry = self._run_prune()
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertIn("wt-stale", dry.stderr)
        self.assertIn(str(merged_wt.resolve()), dry.stdout)
        self.assertTrue(merged_wt.exists())
        self.assertTrue(merged_cache.exists())

        applied = self._run_prune("--apply")
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertFalse(merged_wt.exists())
        self.assertFalse(merged_cache.exists())

        porcelain = _git(self.repo, "worktree", "list", "--porcelain").stdout
        self.assertNotIn("wt-stale", porcelain)

    def test_exact_basename_precedence_delimiter_fallback_and_ambiguous_skip(self) -> None:
        # 1. Exact basename takes precedence over numeric fallback.
        wt_exact = self._add_worktree("wt-exact", "fix/42-exact")
        exact_cache = self._make_cache("syncify-target-wt-exact")
        numeric_42 = self._make_cache("syncify-target-42")

        # 2. Delimiter-bounded fallback deletes syncify-target-55-foo, leaves syncify-target-550.
        wt_delim = self._add_worktree("wt-delim", "fix/55-delim")
        delim_cache = self._make_cache("syncify-target-55-foo")
        unrelated_550 = self._make_cache("syncify-target-550")

        # 3. Ambiguous multi-match skips both candidates with a warning.
        wt_ambig = self._add_worktree("wt-ambig", "fix/77-ambig")
        ambig_a = self._make_cache("syncify-target-77-a")
        ambig_b = self._make_cache("syncify-target-77_b")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        self.assertFalse(wt_exact.exists())
        self.assertFalse(exact_cache.exists())
        self.assertTrue(numeric_42.exists())

        self.assertFalse(wt_delim.exists())
        self.assertFalse(delim_cache.exists())
        self.assertTrue(unrelated_550.exists())

        self.assertFalse(wt_ambig.exists())
        self.assertTrue(ambig_a.exists())
        self.assertTrue(ambig_b.exists())
        self.assertIn("ambigüedad", proc.stderr)

    def test_dirty_worktree_cache_is_protected_from_same_issue_merged_worktree(self) -> None:
        dirty_wt = self._add_worktree("wt-dirty-lane", "fix/88-dirty", dirty=True)
        merged_wt = self._add_worktree("wt-clean-lane", "fix/88-done")
        shared_issue_cache = self._make_cache("syncify-target-88")

        proc = self._run_prune("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(dirty_wt.exists())
        self.assertFalse(merged_wt.exists())
        self.assertTrue(
            shared_issue_cache.exists(),
            "Cache owned by a dirty retained worktree must not be deleted",
        )

    def test_dry_run_default_leaves_worktrees_and_caches_intact(self) -> None:
        merged_wt = self._add_worktree("wt-dry", "fix/91-dry")
        merged_cache = self._make_cache("syncify-target-wt-dry")

        proc = self._run_prune()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("Dry-run", proc.stdout)
        self.assertIn(str(merged_cache.resolve()), proc.stdout)
        self.assertTrue(merged_wt.exists())
        self.assertTrue(merged_cache.exists())


if __name__ == "__main__":
    unittest.main()
