"""Banco DT-M de identidad: parser, preguntas, estadística y corrida simulada.

Todo offline y determinista: sin red, sin claves y sin tocar la app.
"""

import contextlib
import copy
import csv
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[2] / "tools"
if str(TOOLS) not in sys.path:
    sys.path.insert(0, str(TOOLS))

from jev_identity_bench import bench, stats  # noqa: E402
from jev_identity_bench.pairs import (  # noqa: E402
    VARIANT_KEYWORDS,
    Pair,
    duration_seconds,
    load_pairs,
    parse_pairs_markdown,
    redact,
    variant_keywords,
)
from jev_identity_bench.questions import (  # noqa: E402
    SPEC_BY_ID,
    build_questions,
    question_hash,
    state_for,
    state_hash,
)

FIXTURE = """# Pares sintéticos de prueba
1 Track A (6:16) vs Track A (3:00)
2 Track B (3:48) vs Track B (7:09)
3 Track C (4:52) vs Track C (4:52)
4 Track D vs entrega Track D
## Respuestas (provisionales)
1N 2N 3N 4N
## ETIQUETAS FINALES
1S 2N 3S 4S
"""

#: Corpus sintético de 24 pares que reproduce la partición fija del
#: pre-registro (13 S / 11 N, ids y validación en el documento DT-M).
SYNTHETIC_LABELS = {
    1: "S", 2: "N", 3: "S", 4: "S", 5: "N", 6: "S", 7: "N", 8: "N",
    9: "N", 10: "S", 11: "N", 12: "N", 13: "N", 14: "N", 15: "S", 16: "S",
    17: "N", 18: "S", 19: "S", 20: "S", 21: "N", 22: "S", 23: "S", 24: "S",
}


def labeled_corpus() -> list[Pair]:
    return [Pair(pair_id, f"left {pair_id}", f"right {pair_id}", label)
            for pair_id, label in sorted(SYNTHETIC_LABELS.items())]


def config(pairs: list[Pair], out: Path) -> bench.Config:
    return bench.Config(pairs_path=out / "pairs.md", out_dir=out, bootstrap=200, concurrency=4)


class PairsTest(unittest.TestCase):
    def test_final_label_line_supersedes_earlier_rounds(self):
        pairs = {pair.pair_id: pair for pair in parse_pairs_markdown(FIXTURE)}
        self.assertEqual([pairs[i].label for i in (1, 2, 3, 4)], ["S", "N", "S", "S"])

    def test_durations_and_difference(self):
        pair = parse_pairs_markdown(FIXTURE)[0]
        self.assertEqual(pair.left_duration_s, 376)
        self.assertEqual(pair.right_duration_s, 180)
        self.assertEqual(pair.duration_difference_s, 196)
        self.assertIsNone(duration_seconds("sin duración"))

    def test_variant_keywords(self):
        self.assertEqual(variant_keywords("Live, Acoustic"), ["acoustic", "live"])
        self.assertEqual(variant_keywords("Remastered 2011"), [])
        self.assertEqual(variant_keywords(" ".join(VARIANT_KEYWORDS)), sorted(VARIANT_KEYWORDS))
        self.assertEqual(variant_keywords("Track A - Single Version"), [])

    def test_redaction_removes_accounts_and_paths(self):
        text = redact("cuenta @someone /home/user/Music/a.m4a mail a@b.com")
        self.assertNotIn("@someone", text)
        self.assertNotIn("/home/user", text)
        self.assertNotIn("a@b.com", text)

    def test_jsonl_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "pairs.jsonl"
            path.write_text(json.dumps({"id": 1, "left": "A", "right": "B", "label": "N"}) + "\n")
            self.assertEqual(load_pairs(path)[0].label, "N")


class QuestionsTest(unittest.TestCase):
    def test_hash_is_stable_and_wording_sensitive(self):
        spec = SPEC_BY_ID["direct_v1"]
        self.assertEqual(question_hash(spec), question_hash(copy.deepcopy(spec)))
        self.assertEqual(len(question_hash(spec)), 64)
        changed = copy.deepcopy(spec)
        changed["question"]["instructions"] += " Cambio."
        self.assertNotEqual(question_hash(spec), question_hash(changed))
        relabeled = copy.deepcopy(spec)
        relabeled["positive_labels"] = ("different_recording",)
        self.assertNotEqual(question_hash(spec), question_hash(relabeled))

    def test_state_carries_derived_arithmetic_not_raw_text(self):
        pair = parse_pairs_markdown(FIXTURE)[0]
        state = state_for(pair)
        self.assertEqual(state["evidence"]["derived"]["duration_difference_s"], 196.0)
        self.assertTrue(state["evidence"]["derived"]["durations_known"])
        self.assertNotIn("instructions", json.dumps(state))
        self.assertEqual(state_hash(state), state_hash(state_for(pair)))
        self.assertEqual(len(state_hash(state)), 64)

    def test_build_questions_rejects_unknown(self):
        with self.assertRaises(KeyError):
            build_questions(["no_existe"])


class ExtractionTest(unittest.TestCase):
    def test_choice_noul_and_score(self):
        choice_spec = SPEC_BY_ID["direct_v1"]
        answer = {"type": "choice", "choice": "same_recording", "confidence": 0.7,
                  "probabilities": {"same_recording": 0.7, "different_recording": 0.3}}
        self.assertAlmostEqual(bench.extract_p_same(answer, choice_spec), 0.7)
        self.assertAlmostEqual(
            bench.extract_p_same({"type": "choice", "choice": "different_recording", "confidence": 0.8}, choice_spec),
            0.2,
        )
        self.assertAlmostEqual(bench.extract_p_same({"type": "noul", "noul": 0.42}, SPEC_BY_ID["noul_same_v1"]), 0.42)
        self.assertAlmostEqual(bench.extract_p_same({"type": "score", "score": 3}, SPEC_BY_ID["score_same_v1"]), 0.75)
        self.assertIsNone(bench.extract_p_same(None, choice_spec))

    def test_needs_review(self):
        spec = SPEC_BY_ID["direct_v1"]
        self.assertTrue(bench.is_needs_review(None, spec))
        self.assertTrue(bench.is_needs_review({"type": "choice", "choice": "unknown", "confidence": 0.9}, spec))
        self.assertTrue(bench.is_needs_review({"type": "choice", "choice": "same_recording", "confidence": 0.2}, spec))
        self.assertFalse(bench.is_needs_review({"type": "choice", "choice": "same_recording", "confidence": 0.9}, spec))


class StatsTest(unittest.TestCase):
    def test_auc_perfect_ties_and_single_class(self):
        self.assertEqual(stats.auc([0.1, 0.2, 0.8, 0.9], [0, 0, 1, 1]), 1.0)
        self.assertEqual(stats.auc([0.5, 0.5, 0.5, 0.5], [0, 0, 1, 1]), 0.5)
        self.assertIsNone(stats.auc([0.1, 0.2], [1, 1]))

    def test_bootstrap_is_seeded(self):
        scores = [0.1, 0.4, 0.35, 0.8, 0.9, 0.2]
        labels = [0, 0, 1, 1, 1, 0]
        first = stats.bootstrap_auc_ci(scores, labels, resamples=200, seed=539)
        second = stats.bootstrap_auc_ci(scores, labels, resamples=200, seed=539)
        self.assertEqual(first, second)
        self.assertLessEqual(first[0], first[1])

    def test_needed_sample_size_shrinks_with_width(self):
        self.assertGreater(stats.needed_sample_size(24, 0.5, 0.2), 24)
        self.assertEqual(stats.needed_sample_size(24, 0.1, 0.2), 0)


class RunTest(unittest.TestCase):
    def test_split_matches_preregistration(self):
        split = bench.split_ids(labeled_corpus())
        self.assertEqual(split["validation"], [3, 7, 8, 11, 16, 19, 20, 21, 22])
        self.assertEqual(split["training"], [1, 2, 4, 5, 6, 9, 10, 12, 13, 14, 15, 17, 18, 23, 24])
        self.assertEqual(split["by_class"]["S"]["validation"], [3, 16, 19, 20, 22])
        self.assertEqual(split["by_class"]["N"]["validation"], [7, 8, 11, 21])
        self.assertEqual(split["by_class"]["S"]["training"], [1, 4, 6, 10, 15, 18, 23, 24])
        self.assertEqual(split["by_class"]["N"]["training"], [2, 5, 9, 12, 13, 14, 17])

    def test_simulated_run_writes_provenance(self):
        corpus = labeled_corpus()[:6]
        with tempfile.TemporaryDirectory() as tmp:
            result = bench.run(config(corpus, Path(tmp)), bench.simulated_client, corpus,
                               run_id="test-run", clock=lambda: "2026-12-08T00:00:00+00:00")
            paths = bench.write_outputs(result)
            rows = [json.loads(line) for line in paths["scores"].read_text().splitlines()]
            self.assertEqual(len(rows), len(corpus) * len(SPEC_BY_ID))
            for key in ("run_id", "timestamp_utc", "pair_id", "question_id", "question_hash",
                        "state_hash", "simulated", "model_requested", "p_same", "needs_review",
                        "latency_ms"):
                self.assertIn(key, rows[0])
            self.assertEqual(rows[0]["run_id"], "test-run")
            self.assertTrue(rows[0]["simulated"])
            self.assertEqual(rows[0]["model_requested"], "simulated")
            self.assertEqual(rows[0]["model_resolved"], "simulated")
            self.assertTrue(result.meta["simulated"])
            self.assertEqual(result.meta["model_requested"], "simulated")
            self.assertNotIn("left 1", paths["scores"].read_text())
            with paths["queue"].open() as handle:
                queue = list(csv.DictReader(handle))
            self.assertEqual(len(queue), len(corpus))
            self.assertIn("priority_reason", queue[0])
            climb = bench.hill_climb(result)
            report = paths["report"].read_text()
            self.assertFalse(climb["applicable"])
            self.assertIn("no procede", report)
            self.assertIn(str(climb["counts"]), report)

    def test_simulated_cli_run_cannot_be_read_as_real(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pairs_path = root / "pairs.md"
            pairs_path.write_text(FIXTURE, encoding="utf-8")
            out = root / "out"
            with contextlib.redirect_stdout(io.StringIO()):
                code = bench.main([
                    "--pairs", str(pairs_path), "--out", str(out), "--client", "simulated",
                    "--bootstrap", "50",
                ])
            self.assertEqual(code, 0)
            rows = [json.loads(line) for line in (out / "scores.jsonl").read_text().splitlines()]
            meta = json.loads((out / "run_meta.json").read_text(encoding="utf-8"))
            self.assertTrue(all(row["simulated"] for row in rows))
            self.assertTrue(all(row["model_requested"] == "simulated" for row in rows))
            self.assertTrue(all(row["model_resolved"] == "simulated" for row in rows))
            self.assertTrue(meta["simulated"])
            self.assertEqual(meta["model_requested"], "simulated")
            self.assertIn("modelo pedido: simulated", (out / "REPORT.md").read_text(encoding="utf-8"))

    def test_client_failure_becomes_needs_review(self):
        def failing(state, questions):
            raise RuntimeError("HTTP 402")

        corpus = labeled_corpus()[:2]
        with tempfile.TemporaryDirectory() as tmp:
            result = bench.run(config(corpus, Path(tmp)), failing, corpus, run_id="fail")
        self.assertTrue(all(row["needs_review"] for row in result.rows))
        self.assertTrue(all(row["p_same_effective"] == 0.5 for row in result.rows))
        self.assertIn("HTTP 402", result.rows[0]["error"])

    def test_hill_climb_not_applicable_with_24_pairs(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = bench.RunResult(rows=[], pairs=labeled_corpus(),
                                     config=config(labeled_corpus(), Path(tmp)),
                                     run_id="gate", started_utc="2026-12-08T00:00:00+00:00")
        climb = bench.hill_climb(result)
        self.assertFalse(climb["applicable"])
        self.assertIn("no procede", climb["reason"])
        self.assertEqual(climb["counts"], {"train_S": 8, "train_N": 7, "val_S": 5, "val_N": 4})

    def test_report_derives_adoption_floor_from_corpus(self):
        corpus = [Pair(i, f"l{i}", f"r{i}", "S") for i in range(1, 46)]
        corpus += [Pair(i, f"l{i}", f"r{i}", "N") for i in range(101, 146)]
        rows = [
            {"pair_id": pair.pair_id, "label": pair.label, "question_id": "direct_v1",
             "p_same": 0.9 if pair.label == "S" else 0.1,
             "p_same_effective": 0.9 if pair.label == "S" else 0.1,
             "confidence": 0.9, "needs_review": False}
            for pair in corpus
        ]
        with tempfile.TemporaryDirectory() as tmp:
            result = bench.RunResult(rows=rows, pairs=corpus, config=config(corpus, Path(tmp)),
                                     run_id="floor", started_utc="2026-12-08T00:00:00+00:00")
            gate = bench.adoption_gate(result)
            report = bench.build_report(result)
        self.assertTrue(gate["eligible"])
        self.assertEqual(gate["n_pairs"], 90)
        self.assertIn("90 pares", report)
        self.assertIn("se cumple el suelo de adopción", report)
        self.assertNotIn("ninguna formulación se adopta", report)

    def test_hill_climb_runs_once_the_gate_allows(self):
        corpus = [Pair(i, f"l{i}", f"r{i}", "S") for i in range(1, 61)]
        corpus += [Pair(i, f"l{i}", f"r{i}", "N") for i in range(101, 161)]
        rows = []
        for pair in corpus:
            rows.append({"pair_id": pair.pair_id, "label": pair.label, "question_id": "direct_v1",
                         "p_same_effective": 0.9 if pair.label == "S" else 0.1})
        with tempfile.TemporaryDirectory() as tmp:
            result = bench.RunResult(rows=rows, pairs=corpus, config=config(corpus, Path(tmp)),
                                     run_id="climb", started_utc="2026-12-08T00:00:00+00:00")
        climb = bench.hill_climb(result, "direct_v1")
        self.assertTrue(climb["applicable"])
        self.assertEqual(climb["balanced_accuracy_training"], 1.0)
        self.assertEqual(climb["balanced_accuracy_validation"], 1.0)


if __name__ == "__main__":
    unittest.main()
