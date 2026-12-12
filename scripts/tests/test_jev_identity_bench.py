"""Banco DT-M de identidad: parser, preguntas, estadística y corrida simulada.

Todo offline y determinista: sin red, sin claves y sin tocar la app.
"""

import contextlib
import copy
import csv
import io
import json
import os
import sys
import tempfile
import threading
import unittest
import warnings
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest import mock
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

    def test_bracket_format_durations_and_title_only_variants(self):
        pair = Pair(1, "Track A [3:32, 2005, Live at Somewhere, pista 3]",
                    "Track A - Remastered [3:33, 2011, Remixed Hits, pista 1, recopilación]", "S")
        self.assertEqual(pair.left_duration_s, 212)
        self.assertEqual(pair.right_duration_s, 213)
        self.assertEqual(pair.duration_difference_s, 1.0)
        self.assertEqual(pair.variant_keywords, [])
        live = Pair(2, "Track B [3:00, 2005, X, pista 1]", "Track B (Live) [3:40, 2005, X, pista 1]", "N")
        self.assertEqual(live.variant_keywords, ["live"])
        self.assertEqual(duration_seconds("Plain (4:08)"), 248)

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


def decision_corpus() -> list[Pair]:
    """100 pares sintéticos: S con Δ de 1 s; N con Δ de 30 s; 10 N parecen S a la regla."""
    corpus = []
    for i in range(1, 51):
        corpus.append(Pair(i, f"T{i} (3:00)", f"- Remaster (3:01)", "S"))
    for i in range(51, 101):
        right = "(3:01)" if i > 90 else "(3:30)"
        corpus.append(Pair(i, f"T{i} (3:00)", f"- Take {right}", "N"))
    return corpus


def decision_result(corpus: list[Pair], score_for, out: Path, strata=None, development=None):
    rows = []
    for pair in corpus:
        for question_id, bias in (("direct_v1", 0.0), ("master_v2", 1.0)):
            value = score_for(pair, bias)
            rows.append({"pair_id": pair.pair_id, "label": pair.label, "question_id": question_id,
                         "p_same": value, "p_same_effective": value, "confidence": 0.9,
                         "needs_review": False})
    cfg = config(corpus, out)
    cfg.strata = strata or {}
    cfg.development_stratum = development
    return bench.RunResult(rows=rows, pairs=corpus, config=cfg, run_id="d", started_utc="2026-12-11T00:00:00+00:00")


class AdoptionDecisionTest(unittest.TestCase):
    def test_parse_strata(self):
        self.assertEqual(bench.parse_strata("A=1-24, B=25-54"), {"A": (1, 24), "B": (25, 54)})
        self.assertEqual(bench.parse_strata(""), {})

    def test_paired_diff_interval_is_seeded_and_signed(self):
        labels = [1, 1, 1, 0, 0, 0] * 5
        good = [0.9, 0.8, 0.7, 0.2, 0.1, 0.3] * 5
        flat = [0.5] * 30
        first = stats.bootstrap_auc_diff_ci(good, flat, labels, resamples=100, seed=7)
        self.assertEqual(first, stats.bootstrap_auc_diff_ci(good, flat, labels, resamples=100, seed=7))
        self.assertGreater(first[0], 0)
        self.assertIsNone(stats.bootstrap_auc_diff_ci([0.1], [0.2, 0.3], [1]))

    def test_perfect_candidate_is_adopted_and_beats_rule(self):
        corpus = decision_corpus()
        with tempfile.TemporaryDirectory() as tmp:
            result = decision_result(corpus, lambda p, bias: 0.95 if p.label == "S" else 0.05, Path(tmp),
                                     strata={"A": (1, 10)}, development="A")
            decision = bench.adoption_decision(result)
            report = bench.build_report(result)
        self.assertTrue(decision["gate"]["eligible"])
        self.assertEqual(decision["candidate"], "direct_v1")
        self.assertEqual(decision["validation"]["auc"], 1.0)
        self.assertLess(decision["validation"]["rule_auc"], 1.0)
        self.assertTrue(all(decision["checks"].values()))
        self.assertTrue(decision["adopt"])
        self.assertEqual(decision["sensitivity"]["excluded"], "A")
        self.assertIn("ADOPTAR (solo sombra)", report)
        self.assertIn("candidata (mayor AUC en entrenamiento): direct_v1", report)

    def test_candidate_is_picked_on_training_not_validation(self):
        corpus = decision_corpus()
        split = bench.split_ids(corpus)
        validation = set(split["validation"])

        def score(pair, bias):
            if bias:  # master_v2: perfecta en entrenamiento y mala en validación
                good = pair.label == "S"
                if pair.pair_id in validation:
                    good = not good
                return 0.95 if good else 0.05
            return 0.95 if pair.label == "S" else 0.05 if pair.pair_id % 2 else 0.97
        with tempfile.TemporaryDirectory() as tmp:
            decision = bench.adoption_decision(decision_result(corpus, score, Path(tmp)))
        self.assertEqual(decision["candidate"], "master_v2")
        self.assertEqual(decision["validation"]["auc"], 0.0)
        self.assertFalse(decision["adopt"])
        self.assertFalse(decision["checks"]["auc_ge_0.80"])

    def test_candidate_that_only_ties_the_rule_is_not_adopted(self):
        corpus = decision_corpus()
        with tempfile.TemporaryDirectory() as tmp:
            result = decision_result(corpus, lambda p, bias: bench.rule_score(p), Path(tmp))
            decision = bench.adoption_decision(result)
        self.assertFalse(decision["checks"]["beats_rule_v2"])
        self.assertFalse(decision["adopt"])

    def test_small_corpus_never_adopts(self):
        corpus = labeled_corpus()
        with tempfile.TemporaryDirectory() as tmp:
            result = decision_result(corpus, lambda p, bias: 0.95 if p.label == "S" else 0.05, Path(tmp))
            decision = bench.adoption_decision(result)
        self.assertFalse(decision["gate"]["eligible"])
        self.assertFalse(decision["adopt"])
        self.assertIn("NO se adopta", bench.build_report(result))

    def test_abstentions_stay_neutral_and_rule_abstains_without_durations(self):
        no_durations = Pair(1, "Artista A", "Artista B", "S")
        self.assertEqual(bench.rule_score(no_durations), 0.5)
        self.assertEqual(bench.rule_score(Pair(2, "T (3:00)", "- Mono (3:00)", "N")), 0.0)
        self.assertEqual(bench.rule_score(Pair(3, "T (3:00)", "- Remaster (3:04)", "S")), 1.0)


class LoopbackServerTest(unittest.TestCase):
    """El cliente real contra un servidor falso en loopback: sin red externa ni clave real."""

    def serve(self, handler_for):
        seen = []

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                seen.append({"auth": self.headers.get("Authorization"), "body": body})
                status, payload = handler_for(body)
                data = json.dumps(payload).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(lambda: (server.shutdown(), server.server_close(), thread.join()))
        return f"http://127.0.0.1:{server.server_address[1]}/v1/systemone", seen

    def run_bench(self, url: str, corpus: list[Pair]):
        env = {"OPENCODE_API_KEY": "loopback-test-key", "no_proxy": "127.0.0.1", "NO_PROXY": "127.0.0.1"}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.dict(os.environ, env), \
                warnings.catch_warnings():
            warnings.simplefilter("ignore", ResourceWarning)  # urllib deja el HTTPError del 500 sin cerrar
            decide = bench.real_client()
            import jev_systemone
            with mock.patch.object(jev_systemone, "URL", url):
                result = bench.run(config(corpus, Path(tmp)), decide, corpus, run_id="loopback")
            return result, bench.write_outputs(result)["scores"].read_text()

    def test_real_client_round_trip_records_resolved_model_and_hash(self):
        def answer(body):
            questions = body["questions"]
            return 200, {"model": "jev-1.13-free", "usage": {"cost": 0, "opencode": {"billing_source": "free"}},
                         "answers": {qid: {"type": "noul", "noul": 0.9, "confidence": 0.9}
                                     if question["type"] == "noul" else
                                     {"type": "choice", "choice": next(iter(question["criteria"])),
                                      "confidence": 0.9}
                                     if question["type"] == "choice" else
                                     {"type": "score", "score": 4, "confidence": 0.9}
                                     for qid, question in questions.items()}}

        url, seen = self.serve(answer)
        corpus = labeled_corpus()[:3]
        result, scores = self.run_bench(url, corpus)
        self.assertEqual(len(seen), 3)
        self.assertTrue(all(call["auth"] == "Bearer loopback-test-key" for call in seen))
        self.assertTrue(all(call["body"]["model"] == "jev-1.13-free" for call in seen))
        self.assertEqual(len(result.rows), 3 * len(SPEC_BY_ID))
        self.assertTrue(all(row["model_resolved"] == "jev-1.13-free" and not row["simulated"] for row in result.rows))
        self.assertTrue(all(row["question_hash"] and row["billing"] == "free" for row in result.rows))
        self.assertFalse(any(row["needs_review"] for row in result.rows))
        self.assertNotIn("loopback-test-key", scores)

    def test_http_failure_is_needs_review_without_retry(self):
        url, seen = self.serve(lambda body: (500, {"error": "boom"}))
        corpus = labeled_corpus()[:2]
        result, scores = self.run_bench(url, corpus)
        self.assertEqual(len(seen), 2)  # una sola llamada por par: sin reintento
        self.assertTrue(all(row["needs_review"] and row["p_same_effective"] == 0.5 for row in result.rows))
        self.assertTrue(all("HTTP 500" in row["error"] for row in result.rows))
        self.assertNotIn("loopback-test-key", scores)


if __name__ == "__main__":
    unittest.main()
