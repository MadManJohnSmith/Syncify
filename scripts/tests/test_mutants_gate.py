"""Puerta de mutation testing: puntuación, suelos que solo suben e informe."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci"))

import mutants_gate  # noqa: E402


def outcome(summary, file="crates/x/src/lib.rs", line=3, package="syncify-x"):
    return {"scenario": {"Mutant": {"package": package, "file": file, "span": {"start": {"line": line}},
                                    "function": {"function_name": "f"}, "replacement": "true", "genre": "FnValue"}},
            "summary": summary}


class MutantsGateTest(unittest.TestCase):
    def _run_dir(self, tmp, caught, missed):
        out = Path(tmp) / "mutants.out"
        out.mkdir()
        outcomes = [{"scenario": "Baseline", "summary": "Success"}]
        outcomes += [outcome("CaughtMutant") for _ in range(caught)]
        outcomes += [outcome("MissedMutant", line=10 + i) for i in range(missed)]
        outcomes += [outcome("Unviable"), outcome("Timeout")]
        (out / "outcomes.json").write_text(json.dumps({
            "outcomes": outcomes, "total_mutants": caught + missed + 2, "caught": caught, "missed": missed,
            "timeout": 1, "unviable": 1, "success": 0}), encoding="utf-8")
        return Path(tmp)

    def test_score_ignores_timeouts_and_unviable(self):
        with tempfile.TemporaryDirectory() as tmp:
            package, data, missed = mutants_gate.read_run(self._run_dir(tmp, 3, 1))
        self.assertEqual(package, "syncify-x")
        self.assertEqual(mutants_gate.score(data), 75.0)
        self.assertEqual([m["line"] for m in missed], [10])

    def test_run_without_scored_mutants_is_rejected(self):
        data = {"caught": 0, "missed": 0, "timeout": 4, "unviable": 2}
        with self.assertRaises(SystemExit):
            mutants_gate.score(data)

    def test_below_floor_fails_and_above_is_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = mutants_gate.read_run(self._run_dir(tmp, 3, 1))
        below, above = mutants_gate.evaluate([run], {"syncify-x": 80.0})
        self.assertEqual(len(below), 1)
        below, above = mutants_gate.evaluate([run], {"syncify-x": 70.0})
        self.assertEqual((below, len(above)), ([], 1))

    def test_baseline_covers_the_domain_crates(self):
        floors = json.loads(mutants_gate.BASELINE.read_text(encoding="utf-8"))
        for crate in ("syncify-core-domain", "syncify-lyrics-domain", "syncify-metadata-domain"):
            self.assertIn(crate, floors)
            self.assertTrue(0 < floors[crate] <= 100)


if __name__ == "__main__":
    unittest.main()
