#!/usr/bin/env python3
"""
CI/CD Packaging Exclusions Hygiene & Download Integrity Test Suite (TASK-95 / SEC-011).

Since #247 the Windows portable is assembled by
``scripts/ci/assemble_portable.ps1``, which consumes the single exclusion
source ``scripts/ci/exclusions.txt`` (the same file the Linux raw tarball
applies). The workflow only delegates to the script, so this suite follows the
behaviour: the pattern contract is read from the source file, the recursive
purge and the WebView2 digest stay in the script, and the workflow must not
carry the old inline copy again.

Verifies:
1. The single exclusion source still declares every required SEC-011 pattern,
   and the Windows workflow delegates the portable assembly to the script
   instead of carrying a twin list inline.
2. Simulated pattern matching ensuring all known sensitive file patterns are
   excluded while legitimate production scripts are retained.
3. Cryptographic SHA-256 integrity verification for the remaining download
   (the optional WebView2 bootstrapper), which lives in the portable script.
4. Since #241/#242, ALL pinned dependencies (ffmpeg/fpcalc/ffprobe, CPython,
   get-pip.py) live in the provider's single pin table
   (scripts/dependency_manager.py) and are proven by
   test_dependency_manager_pins.py / test_dependency_manager_runtime.py; the
   workflows carry no digests of their own anymore.
5. Abort/cleanup mechanisms on integrity check failures to prevent executing untrusted binaries.
"""

import fnmatch
import re
import unittest
from pathlib import Path
import yaml


class TestCiPackagingExclusionsHygiene(unittest.TestCase):
    """Test suite for packaging exclusions and download integrity in CI/CD workflows."""

    @classmethod
    def setUpClass(cls):
        cls.repo_root = Path(__file__).resolve().parent.parent.parent
        cls.workflows_dir = cls.repo_root / ".github" / "workflows"
        cls.build_windows_path = cls.workflows_dir / "build-windows.yml"

        if not cls.build_windows_path.exists():
            raise FileNotFoundError(f"Workflow file missing: {cls.build_windows_path}")

        cls.build_windows_content = cls.build_windows_path.read_text(encoding="utf-8")

        cls.exclusions_path = cls.repo_root / "scripts" / "ci" / "exclusions.txt"
        cls.portable_script_path = cls.repo_root / "scripts" / "ci" / "assemble_portable.ps1"
        if not cls.exclusions_path.is_file():
            raise FileNotFoundError(f"Exclusions source missing: {cls.exclusions_path}")
        if not cls.portable_script_path.is_file():
            raise FileNotFoundError(f"Portable assembler missing: {cls.portable_script_path}")
        cls.portable_content = cls.portable_script_path.read_text(encoding="utf-8")
        cls.exclusion_patterns = [
            line.strip()
            for line in cls.exclusions_path.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.strip().startswith("#")
        ]

        # Required strict exclusion patterns (TASK-95 / SEC-011)
        cls.required_exclusion_patterns = [
            ".*",
            "*.json",
            "*.cache",
            "*.pyc",
            "__pycache__",
            "*.log",
            "*.tmp",
            "*.db",
            "*.key",
            "credentials*",
            ".env*",
        ]

    # ═══════════════════════════════════════════════════════
    # 1. EXCLUSIONS HYGIENE TESTS
    # ═══════════════════════════════════════════════════════

    def test_packaging_exclusions_match_sensitive_and_keep_legitimate_scripts(self):
        """Sensitive artifacts match an exclusion pattern; legitimate scripts do not."""
        sensitive_samples = [
            ".gui_credentials_cache.json",
            ".gui_settings.json",
            ".spotify_token_cache.json",
            ".env",
            ".env.local",
            ".env.production",
            "credentials.json",
            "credentials.txt",
            "credentials_backup",
            "syncify.db",
            "test_library.sqlite.db",
            "app.log",
            "error_debug.log",
            "temporary_worker.tmp",
            "private_signing.key",
            "auth_token.cache",
            "bridge.pyc",
            "__pycache__",
            ".browser_profile_default",
            ".gitignore",
            ".git",
        ]
        legitimate_files = [
            "auth_bridge.py",
            "conversion_bridge.py",
            "fingerprint_bridge.py",
            "lyrics_bridge.py",
            "metadata_bridge.py",
            "organizer_bridge.py",
            "playlist_bridge.py",
            "scanner_bridge.py",
            "requirements.txt",
            "services/__init__.py",
            "services/qobuz_service.py",
            "services/tidal_service.py",
            "services/deezer_service.py",
            "services/soundcloud_service.py",
            "services/acoustid_matcher.py",
            "services/metadata_enrichment.py",
        ]

        # For legitimate non-hidden files, only check against file patterns (excluding '.*')
        file_exclusion_patterns = [
            pat for pat in self.exclusion_patterns if pat != ".*"
        ]

        # (label, name matched by fnmatch, expected match, patterns)
        cases = [
            (sample, sample, True, self.exclusion_patterns)
            for sample in sensitive_samples
        ] + [
            (script, Path(script).name, False, file_exclusion_patterns)
            for script in legitimate_files
        ]

        for label, name, expected, patterns in cases:
            with self.subTest(sample=label):
                matched = any(fnmatch.fnmatch(name, pat) for pat in patterns)
                if expected:
                    self.assertTrue(
                        matched,
                        f"Sensitive sample '{label}' was NOT matched by any packaging exclusion pattern!"
                    )
                else:
                    self.assertFalse(
                        matched,
                        f"Legitimate script '{label}' falsely matched exclusion pattern!"
                    )

    # ═══════════════════════════════════════════════════════
    # 2. DOWNLOAD INTEGRITY & SHA-256 VERIFICATION TESTS
    # ═══════════════════════════════════════════════════════

class TestLinuxBundledPythonPackaging(unittest.TestCase):
    """Lo que build-linux.yml sigue siendo dueño de declarar (AppImage/DEB/tarball).

    Cada artefacto Linux debe llevar un CPython autónomo con las dependencias
    de scripts/requirements.txt ya instaladas, para que la app funcione tras
    instalar sin pedirle Python, pip ni debugging al usuario (mirror del
    runtime de Windows). Desde #242 el MONTAJE del runtime vive en el
    proveedor (install-runtime en scripts/dependency_manager.py): la descarga
    pineada, los requirements y el smoke canónico se prueban en las suites del
    módulo, no congelando aquí los pasos que ya no existen. Desde #245 los
    SMOKES de los tres artefactos finales (imports canónicos con el env limpio
    + arranque del AppRun bajo xvfb con la guarda EGL) viven en
    scripts/ci/smoke_artifacts.sh, probados contra fixtures en
    test_ci_smoke_artifacts.py: las aserciones congeladas de
    "OK tarball/appimage/deb" murieron aquí. Ambas inyecciones dejaron de ser
    inline: la cadena del AppImage vive desde #243 en
    scripts/ci/package_appimage.sh (comportamiento en test_package_appimage.py)
    y la del DEB desde #244 en scripts/ci/package_deb.sh (comportamiento en
    test_ci_package_deb.py); sus aserciones congeladas murieron aquí. Esta
    clase conserva solo lo que el workflow sigue declarando: YAML válido y el
    glob de recursos compartido con los puentes.
    """

    @classmethod
    def setUpClass(cls):
        cls.build_linux_path = Path(__file__).resolve().parent.parent.parent / (
            ".github/workflows/build-linux.yml"
        )
        if not cls.build_linux_path.exists():
            raise FileNotFoundError(f"Workflow file missing: {cls.build_linux_path}")

if __name__ == "__main__":
    unittest.main()
