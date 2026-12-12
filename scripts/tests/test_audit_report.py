#!/usr/bin/env python3
"""Tests de comportamiento del informe del audit semanal (scripts/ci/audit_report.py, #259).

La politica es: solo una critica tumba el workflow; el resto va a un unico issue
agrupado. Cada test cruza el CLI como subproceso con JSON sinteticos de las tres
herramientas (sin red, sin OSV).
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = REPO_ROOT / "scripts" / "ci" / "audit_report.py"
sys.path.insert(0, str(SCRIPT.parent))
import audit_report  # noqa: E402

CRITICAL_VECTOR = "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"  # 9.8
MEDIUM_VECTOR = "CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N"  # 6.1

NPM_CLEAN = {"vulnerabilities": {}}
NPM_MIXED = {
    "vulnerabilities": {
        "lodash": {"severity": "critical", "via": [{"title": "Prototype pollution", "url": "https://x/1"}], "range": "<4.17.21", "fixAvailable": True},
        "postcss": {"severity": "moderate", "via": [{"title": "Parsing error", "url": "https://x/2"}], "range": "<8.4.31", "fixAvailable": False},
        "vite": {"severity": "high", "via": ["esbuild"], "range": "<6", "fixAvailable": True},
    }
}
PIP_ONE = {
    "dependencies": [
        {"name": "requests", "version": "2.0.0", "vulns": [{"id": "PYSEC-1", "aliases": ["CVE-1"], "fix_versions": ["2.31.0"], "description": "algo\nmas"}]},
        {"name": "yarl", "version": "1.9.0", "vulns": []},
    ]
}
CARGO_ONE = {
    "vulnerabilities": {
        "found": True,
        "count": 2,
        "list": [
            {"advisory": {"id": "RUSTSEC-1", "title": "Critica", "package": "a", "cvss": CRITICAL_VECTOR}, "package": {"name": "a", "version": "1.0.0"}, "versions": {"patched": [">=1.0.1"]}},
            {"advisory": {"id": "RUSTSEC-2", "title": "Media", "package": "b", "cvss": MEDIUM_VECTOR}, "package": {"name": "b", "version": "2.0.0"}, "versions": {"patched": []}},
        ],
    }
}


class AuditReportCLITest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def _write(self, name, payload):
        path = self.dir / name
        path.write_text(payload if isinstance(payload, str) else json.dumps(payload), encoding="utf-8")
        return str(path)

    def _run(self, *args):
        out = self.dir / "body.md"
        proc = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), "--week", "2026-W50", "--out", str(out), *args],
            capture_output=True,
            text=True,
            check=False,
        )
        body = out.read_text(encoding="utf-8") if out.exists() else None
        return proc, body

    def test_clean_audit_has_no_findings(self):
        proc, body = self._run("--npm", f"ui={self._write('npm.json', NPM_CLEAN)}", "--pip", self._write("pip.json", {"dependencies": []}))
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("critical=0", proc.stdout)
        self.assertIn("noncritical=0", proc.stdout)
        self.assertIn("Sin hallazgos", body)

    def test_counts_critical_and_noncritical_across_tools(self):
        proc, body = self._run(
            "--npm", f"ui={self._write('npm.json', NPM_MIXED)}",
            "--pip", self._write("pip.json", PIP_ONE),
            "--cargo", self._write("cargo.json", CARGO_ONE),
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        # criticas: lodash (npm) y RUSTSEC-1 (cargo). El resto, no criticas;
        # pip-audit sin severidad cuenta como `unknown`, no como critica.
        self.assertIn("critical=2", proc.stdout)
        self.assertIn("noncritical=4", proc.stdout)
        self.assertIn("CRITICA", body)
        self.assertIn("`requests`", body)
        self.assertIn("2026-W50", body)

    def test_github_output_receives_the_counts(self):
        out_file = self.dir / "github_output.txt"
        proc = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), "--week", "2026-W50", "--out", str(self.dir / "b.md"),
             "--cargo", self._write("cargo.json", CARGO_ONE)],
            capture_output=True, text=True, check=False, env={"GITHUB_OUTPUT": str(out_file)},
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(out_file.read_text(), "critical=1\nnoncritical=1\n")

    def test_unreadable_input_is_an_error_not_a_clean_audit(self):
        proc, body = self._run("--pip", str(self.dir / "no-existe.json"))
        self.assertEqual(proc.returncode, 2)
        self.assertIn("no puedo leer", proc.stderr)
        self.assertIsNone(body)

    def test_npm_error_payload_is_an_error(self):
        proc, _ = self._run("--npm", f"ui={self._write('npm.json', {'error': {'code': 'ENOLOCK'}})}")
        self.assertEqual(proc.returncode, 2)


class SeverityTest(unittest.TestCase):
    def test_cvss3_scores_match_the_spec_examples(self):
        self.assertEqual(audit_report.cvss3_base_score(CRITICAL_VECTOR), 9.8)
        self.assertEqual(audit_report.cvss3_base_score("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H"), 10.0)
        self.assertEqual(audit_report.cvss3_base_score(MEDIUM_VECTOR), 6.1)
        self.assertEqual(audit_report.cvss3_base_score("CVSS:3.1/AV:L/AC:L/PR:L/UI:N/S:U/C:H/I:N/A:N"), 5.5)

    def test_threshold_is_nine(self):
        self.assertEqual(audit_report.severity_from_score(9.0), "critical")
        self.assertEqual(audit_report.severity_from_score(8.9), "high")

    def test_other_cvss_versions_are_unknown_not_critical(self):
        self.assertEqual(audit_report.severity_from_cvss_vector("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N"), "unknown")
        self.assertEqual(audit_report.severity_from_cvss_vector(None), "unknown")
        self.assertEqual(audit_report.severity_from_cvss_vector("CVSS:3.1/AV:N"), "unknown")

    def test_osv_record_severity(self):
        self.assertEqual(audit_report.osv_severity({"database_specific": {"severity": "CRITICAL"}}), "critical")
        self.assertEqual(audit_report.osv_severity({"severity": [{"type": "CVSS_V3", "score": MEDIUM_VECTOR}]}), "moderate")
        self.assertEqual(audit_report.osv_severity({}), "unknown")

    def test_pip_severity_is_looked_up_through_aliases(self):
        records = {"CVE-1": {"database_specific": {"severity": "CRITICAL"}}}
        findings = audit_report.parse_pip(PIP_ONE, records.get)
        self.assertEqual([f.severity for f in findings], ["critical"])


if __name__ == "__main__":
    unittest.main()
