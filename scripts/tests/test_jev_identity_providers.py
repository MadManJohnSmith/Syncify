"""Clientes por proveedor del banco de identidad (addendum v3): adaptadores,
reintentos y comparación, todo contra servidores falsos en loopback o en memoria.

Sin red externa, sin claves reales y sin datos de la biblioteca.
"""

import copy
import json
import socket
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[2] / "tools"
if str(TOOLS) not in sys.path:
    sys.path.insert(0, str(TOOLS))

from jev_identity_bench import bench, compare, providers  # noqa: E402
from jev_identity_bench.pairs import Pair  # noqa: E402
from jev_identity_bench.questions import QUESTION_SPECS, build_questions, canonical_json, state_for  # noqa: E402

SYNTHETIC_LABELS = {
    1: "S", 2: "N", 3: "S", 4: "S", 5: "N", 6: "S", 7: "N", 8: "N",
    9: "N", 10: "S", 11: "N", 12: "N", 13: "N", 14: "N", 15: "S", 16: "S",
    17: "N", 18: "S", 19: "S", 20: "S", 21: "N", 22: "S", 23: "S", 24: "S",
}
KEY = "loopback-test-key"


def corpus() -> list[Pair]:
    """Pares sintéticos: los S duran igual, los N difieren (señal limpia)."""
    return [Pair(i, f"Track {i} ({3 + i % 3}:00)",
                 f"Track {i} ({3 + i % 3}:{'01' if label == 'S' else '40'})", label)
            for i, label in sorted(SYNTHETIC_LABELS.items())]


def answer_all(questions: dict, p_same: float = 0.9) -> dict:
    out = {}
    for qid, question in questions.items():
        if question["type"] == "noul":
            out[qid] = {"type": "noul", "noul": p_same, "confidence": 0.9}
        elif question["type"] == "score":
            out[qid] = {"type": "score", "score": 4 * p_same, "confidence": 0.9}
        else:
            positive = next(iter(question["criteria"]))
            out[qid] = {"type": "choice", "choice": positive, "confidence": 0.9}
    return out


class FakeServer:
    """Servidor falso en loopback; ``handler(body, n)`` -> ``(estado, carga)`` o ``None`` para cortar la conexión."""

    def __init__(self, test: unittest.TestCase, handler):
        self.seen: list[dict] = []
        self.lock = threading.Lock()
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                with outer.lock:
                    outer.seen.append({"auth": self.headers.get("Authorization"), "body": body})
                    n = len(outer.seen)
                result = handler(body, n)
                if result is None:
                    self.connection.shutdown(socket.SHUT_RDWR)
                    return
                status, payload = result
                data = json.dumps(payload).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        thread.start()
        test.addCleanup(lambda: (self.server.shutdown(), self.server.server_close(), thread.join()))
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/v1/systemone"


def ok(body):
    return 200, {"model": body["model"], "answers": answer_all(body["questions"]),
                 "usage": {"cost": 0}}


class AdapterTest(unittest.TestCase):
    def setUp(self):
        self.pair = corpus()[0]
        self.state = state_for(self.pair)
        self.questions = build_questions()

    def test_none_changes_nothing_and_copies(self):
        state, questions = providers.adapt_none(self.state, self.questions)
        self.assertEqual((state, questions), (self.state, self.questions))
        self.assertIsNot(questions, self.questions)

    def test_perplexity_keeps_the_frozen_wording_and_adds_no_criteria_to_noul(self):
        state, adapted = providers.adapt_perplexity(self.state, self.questions)
        self.assertEqual((state, adapted), (self.state, self.questions))
        only_criteria = {"y": {"type": "noul", "criteria": "Same take?"}}
        _, fixed = providers.adapt_perplexity(self.state, only_criteria)
        self.assertEqual(fixed["y"]["instructions"], "Same take?")

    def test_respan_serializes_state_and_leaves_the_questions_alone(self):
        state, adapted = providers.adapt_respan(self.state, self.questions)
        self.assertIsInstance(state, str)
        self.assertEqual(json.loads(state), self.state)
        self.assertEqual(adapted, self.questions)

    def test_only_respan_restricts_the_formulations(self):
        every = [spec["id"] for spec in QUESTION_SPECS]
        self.assertEqual(providers.supported_question_ids("none", QUESTION_SPECS), every)
        self.assertEqual(providers.supported_question_ids("perplexity", QUESTION_SPECS), every)
        self.assertEqual(providers.supported_question_ids("respan", QUESTION_SPECS), ["noul_same_v1"])

    def test_adapters_do_not_mutate_their_input(self):
        before = copy.deepcopy((self.state, self.questions))
        for adapter in providers.ADAPTERS.values():
            adapter(self.state, self.questions)
        self.assertEqual((self.state, self.questions), before)


class ClientLoopbackTest(unittest.TestCase):
    def client(self, server, adapter="none", model="vendor/model:free", sleeps=None):
        sleeps = sleeps if sleeps is not None else []
        return providers.ProviderClient(server.url, model, KEY, adapter, timeout=5, sleep=sleeps.append), sleeps

    def decide(self, client):
        pair = corpus()[0]
        return client.decide(state_for(pair), build_questions())

    def test_round_trip_sends_model_bearer_and_contract(self):
        server = FakeServer(self, lambda body, n: ok(body))
        client, _ = self.client(server)
        decision = self.decide(client)
        call = server.seen[0]
        self.assertEqual(call["auth"], f"Bearer {KEY}")
        self.assertEqual(call["body"]["model"], "vendor/model:free")
        self.assertEqual(set(call["body"]), {"model", "state", "questions"})
        self.assertEqual(set(decision.answers), {spec["id"] for spec in QUESTION_SPECS})
        self.assertEqual(decision.model, "vendor/model:free")

    def test_perplexity_style_server_accepts_the_frozen_questions_as_they_are(self):
        def strict(body, n):
            for question in body["questions"].values():
                if question["type"] == "noul" and not (question.get("criteria") or question.get("instructions")):
                    return 400, {"error": "Noul question must have criteria or instructions"}
                if question["type"] == "noul" and isinstance(question.get("criteria"), (str, list)):
                    return 400, {"error": "["}
            return ok(body)

        server = FakeServer(self, strict)
        client, _ = self.client(server, adapter="perplexity")
        with self.assertRaises(providers.ProviderUnavailable) as raised:
            client.decide({}, {"q": {"type": "noul"}})
        self.assertEqual(str(raised.exception), "HTTP 400")
        self.assertEqual(len(server.seen), 1)  # 400: sin reintento
        self.assertEqual(set(self.decide(client).answers), {spec["id"] for spec in QUESTION_SPECS})

    def test_respan_style_server_needs_string_state_and_text_noul_only(self):
        def strict(body, n):
            if not isinstance(body["state"], str):
                return 400, {"error": "state must be a string"}
            for question in body["questions"].values():
                if question["type"] != "noul" or not isinstance(question.get("instructions"), str) \
                        or "criteria" in question:
                    return 400, {"error": "Respan only accepts noul questions"}
            return ok(body)

        server = FakeServer(self, strict)
        plain, _ = self.client(server, adapter="none")
        with self.assertRaises(providers.ProviderUnavailable):
            self.decide(plain)
        client, _ = self.client(server, adapter="respan")
        only_noul = build_questions(providers.supported_question_ids("respan", QUESTION_SPECS))
        decision = client.decide(state_for(corpus()[0]), only_noul)
        self.assertEqual(set(decision.answers), {"noul_same_v1"})
        sent = server.seen[-1]["body"]
        self.assertEqual(json.loads(sent["state"]), state_for(corpus()[0]))
        self.assertEqual(sent["questions"]["noul_same_v1"]["instructions"],
                         only_noul["noul_same_v1"]["instructions"])

    def test_questions_text_is_identical_across_adapters(self):
        server = FakeServer(self, lambda body, n: ok(body))
        for adapter in providers.ADAPTERS:
            client, _ = self.client(server, adapter=adapter)
            self.decide(client)
        reference = build_questions()
        for call in server.seen:
            for qid, question in reference.items():
                self.assertEqual(call["body"]["questions"][qid]["instructions"], question["instructions"])

    def test_rate_limit_backs_off_then_succeeds(self):
        server = FakeServer(self, lambda body, n: (429, {"error": "slow down"}) if n <= 2 else ok(body))
        client, sleeps = self.client(server)
        self.decide(client)
        self.assertEqual(len(server.seen), 3)
        self.assertEqual(sleeps, [5.0, 10.0])
        self.assertEqual(client.stats.rate_limited, 2)

    def test_rate_limit_exhausted_is_http_429(self):
        server = FakeServer(self, lambda body, n: (429, {"error": "slow down"}))
        client, sleeps = self.client(server)
        with self.assertRaises(providers.ProviderUnavailable) as raised:
            self.decide(client)
        self.assertEqual(str(raised.exception), "HTTP 429")
        self.assertEqual(len(server.seen), 1 + len(providers.RATE_LIMIT_WAITS))
        self.assertEqual(sleeps, list(providers.RATE_LIMIT_WAITS))

    def test_daily_limit_429_fails_at_once_without_backoff(self):
        server = FakeServer(self, lambda body, n: (429, {"error": {"message": "Rate limit exceeded: free-models-per-day"}}))
        client, sleeps = self.client(server)
        with self.assertRaises(providers.ProviderUnavailable) as raised:
            self.decide(client)
        self.assertEqual(str(raised.exception), "HTTP 429 (límite diario)")
        self.assertEqual((len(server.seen), sleeps), (1, []))

    def test_network_error_is_retried_exactly_once(self):
        server = FakeServer(self, lambda body, n: None if n == 1 else ok(body))
        client, sleeps = self.client(server)
        self.decide(client)
        self.assertEqual(len(server.seen), 2)
        self.assertEqual(sleeps, [providers.NETWORK_RETRY_WAIT])

        always = FakeServer(self, lambda body, n: None)
        client, _ = self.client(always)
        with self.assertRaises(providers.ProviderUnavailable) as raised:
            self.decide(client)
        self.assertTrue(str(raised.exception).startswith("red: "))
        self.assertEqual(len(always.seen), 2)

    def test_server_error_is_not_retried(self):
        server = FakeServer(self, lambda body, n: (503, {"error": "down"}))
        client, sleeps = self.client(server)
        with self.assertRaises(providers.ProviderUnavailable) as raised:
            self.decide(client)
        self.assertEqual(str(raised.exception), "HTTP 503")
        self.assertEqual((len(server.seen), sleeps), (1, []))

    def test_unreadable_answers_are_needs_review(self):
        for payload in ({"answers": []}, {"nothing": 1}):
            server = FakeServer(self, lambda body, n, payload=payload: (200, payload))
            client, _ = self.client(server)
            with self.assertRaises(providers.ProviderUnavailable):
                self.decide(client)

    def test_key_never_reaches_the_outputs(self):
        server = FakeServer(self, lambda body, n: (500, {"error": f"echo {KEY}"}))
        client, _ = self.client(server)
        with tempfile.TemporaryDirectory() as tmp:
            config = bench.Config(pairs_path=Path(tmp) / "p.jsonl", out_dir=Path(tmp), bootstrap=50, concurrency=2)
            result = bench.run(config, client.decide, corpus()[:2])
            paths = bench.write_outputs(result)
            blob = "".join(path.read_text() for path in paths.values() if path.suffix in {".jsonl", ".json", ".md", ".csv"})
        self.assertNotIn(KEY, blob)
        self.assertTrue(all(row["needs_review"] and row["error"] == "ProviderUnavailable: HTTP 500"
                            for row in result.rows))

    def test_read_key_rejects_empty_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "key"
            path.write_text("  \n")
            with self.assertRaises(providers.ProviderUnavailable):
                providers.read_key(path)
            path.write_text(KEY + "\n")
            self.assertEqual(providers.read_key(path), KEY)


class CompareTest(unittest.TestCase):
    def config(self, tmp: str) -> bench.Config:
        return bench.Config(pairs_path=Path(tmp) / "pairs.jsonl", out_dir=Path(tmp), bootstrap=200, concurrency=2,
                            strata={"A": (1, 12), "B": (13, 24)}, development_stratum="A")

    def test_second_pass_retries_only_pairs_left_in_429(self):
        calls: dict[int, int] = {}

        def flaky(body, n):
            pair_id = body["state"]["pair_id"]
            calls[pair_id] = calls.get(pair_id, 0) + 1
            if pair_id in {3, 4} and calls[pair_id] <= 1 + len(providers.RATE_LIMIT_WAITS):
                return 429, {"error": "limit"}
            return ok(body)

        server = FakeServer(self, flaky)
        client = providers.ProviderClient(server.url, "m", KEY, "none", timeout=5, sleep=lambda s: None)
        with tempfile.TemporaryDirectory() as tmp:
            result = compare.run_model(self.config(tmp), client, corpus(), rate_limit_cooldown=0, sleep=lambda s: None)
        self.assertEqual(compare.failed_pair_ids(result), set())
        self.assertEqual(result.meta["second_pass_pairs"], 2)
        self.assertEqual(calls[1], 1)
        self.assertEqual(len(result.rows), 24 * len(QUESTION_SPECS))

    def test_respan_run_asks_only_the_formulation_it_supports(self):
        server = FakeServer(self, lambda body, n: ok(body))
        client = providers.ProviderClient(server.url, "m", KEY, "respan", timeout=5, sleep=lambda s: None)
        with tempfile.TemporaryDirectory() as tmp:
            result = compare.run_model(self.config(tmp), client, corpus()[:3], rate_limit_cooldown=0, sleep=lambda s: None)
        self.assertTrue(all(set(call["body"]["questions"]) == {"noul_same_v1"} for call in server.seen))
        self.assertEqual({row["question_id"] for row in result.rows}, {"noul_same_v1"})
        self.assertEqual(compare.summarize_model("m", result)["questions_evaluated"], ["noul_same_v1"])

    def test_other_failures_are_not_given_a_second_pass(self):
        server = FakeServer(self, lambda body, n: (400, {"error": "bad"}))
        client = providers.ProviderClient(server.url, "m", KEY, "none", timeout=5, sleep=lambda s: None)
        with tempfile.TemporaryDirectory() as tmp:
            result = compare.run_model(self.config(tmp), client, corpus()[:4], rate_limit_cooldown=0, sleep=lambda s: None)
        self.assertEqual(len(server.seen), 4)
        self.assertEqual(len(compare.failed_pair_ids(result)), 4)

    def run_with(self, tmp, p_for_pair, pairs=None):
        pairs = pairs or corpus()

        def decide(state, questions):
            return bench.ClientDecision(answers=answer_all(questions, p_for_pair(state["pair_id"])),
                                        latency_ms=10, cost=0.0, model="m")

        return bench.run(self.config(tmp), decide, pairs, run_id="t")

    def test_summary_and_best_model_are_deterministic(self):
        labels = SYNTHETIC_LABELS
        with tempfile.TemporaryDirectory() as tmp:
            perfect = self.run_with(tmp, lambda i: 0.95 if labels[i] == "S" else 0.05)
            noisy = self.run_with(tmp, lambda i: 0.6 if i % 2 else 0.4)
            summaries = [compare.summarize_model("perfect", perfect), compare.summarize_model("noisy", noisy)]
            best = compare.choose_best(summaries, perfect.config, perfect.pairs)
            again = compare.choose_best(summaries, perfect.config, perfect.pairs)
        self.assertEqual(best, again)
        self.assertEqual(best["leader"], "perfect")
        self.assertEqual(best["order"], ["perfect", "noisy"])
        self.assertAlmostEqual(summaries[0]["validation"]["auc"], 1.0)
        self.assertEqual(summaries[0]["candidate_coverage"], 1.0)
        self.assertEqual(summaries[0]["mean_latency_ms"], 10)

    def test_incomplete_model_cannot_be_best(self):
        labels = SYNTHETIC_LABELS
        with tempfile.TemporaryDirectory() as tmp:
            perfect = self.run_with(tmp, lambda i: 0.95 if labels[i] == "S" else 0.05)
            broken_rows = [dict(row, error="ProviderUnavailable: HTTP 429", needs_review=True,
                                p_same_effective=0.5) for row in perfect.rows]
            broken = bench.RunResult(rows=broken_rows, pairs=perfect.pairs, config=perfect.config,
                                     run_id="b", started_utc="x")
            noisy = self.run_with(tmp, lambda i: 0.6 if i % 2 else 0.4)
            summaries = [compare.summarize_model("broken", broken), compare.summarize_model("noisy", noisy)]
            self.assertFalse(summaries[0]["complete"])
            best = compare.choose_best(summaries, perfect.config, perfect.pairs)
            nobody = compare.choose_best(summaries[:1], perfect.config, perfect.pairs)
        self.assertEqual(best["leader"], "noisy")
        self.assertIsNone(nobody["leader"])

    def test_tie_goes_to_coverage_then_latency(self):
        labels = SYNTHETIC_LABELS
        with tempfile.TemporaryDirectory() as tmp:
            a = self.run_with(tmp, lambda i: 0.95 if labels[i] == "S" else 0.05)
            b = self.run_with(tmp, lambda i: 0.9 if labels[i] == "S" else 0.1)
            sa, sb = compare.summarize_model("a", a), compare.summarize_model("b", b)
            sb["mean_latency_ms"] = 1
            best = compare.choose_best([sa, sb], a.config, a.pairs)
            self.assertEqual(best["leader"], "b")  # AUC igual, misma cobertura: gana la latencia
            sa["candidate_coverage"], sb["candidate_coverage"] = 1.0, 0.5
            self.assertEqual(compare.choose_best([sa, sb], a.config, a.pairs)["leader"], "a")

    def test_reuse_refuses_a_run_from_another_corpus_or_wording(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self.run_with(tmp, lambda i: 0.5)
            result.meta.update({"pairs_sha256": "abc", "seed": 539, "simulated": False,
                                "question_hashes": {spec["id"]: compare.question_hash(spec) for spec in QUESTION_SPECS}})
            run_dir = Path(tmp) / "saved"
            run_dir.mkdir()
            (run_dir / "run_meta.json").write_text(json.dumps(result.meta))
            (run_dir / "scores.jsonl").write_text("\n".join(json.dumps(row) for row in result.rows))
            config = self.config(tmp)
            loaded = compare.load_result(run_dir, result.pairs, config, "abc")
            self.assertEqual(len(loaded.rows), len(result.rows))
            with self.assertRaisesRegex(ValueError, "otro corpus"):
                compare.load_result(run_dir, result.pairs, config, "different")
            result.meta["question_hashes"]["direct_v1"] = "0" * 64
            (run_dir / "run_meta.json").write_text(json.dumps(result.meta))
            with self.assertRaisesRegex(ValueError, "formulaciones"):
                compare.load_result(run_dir, result.pairs, config, "abc")
            result.meta["question_hashes"] = {spec["id"]: compare.question_hash(spec) for spec in QUESTION_SPECS}
            result.meta["simulated"] = True
            (run_dir / "run_meta.json").write_text(json.dumps(result.meta))
            with self.assertRaisesRegex(ValueError, "simulada"):
                compare.load_result(run_dir, result.pairs, config, "abc")

    def test_parse_model_arg(self):
        self.assertEqual(compare.parse_model_arg("openrouter/x/y-1.0:free=respan"), ("openrouter/x/y-1.0:free", "respan"))
        self.assertEqual(compare.parse_model_arg("plain=none"), ("plain", "none"))
        with self.assertRaises(ValueError):
            compare.parse_model_arg("m=unknown")
        self.assertEqual(compare.slug("openrouter/a/b:free"), "openrouter_a_b_free")

    def test_report_renders_without_titles(self):
        labels = SYNTHETIC_LABELS
        with tempfile.TemporaryDirectory() as tmp:
            run = self.run_with(tmp, lambda i: 0.95 if labels[i] == "S" else 0.05)
            summaries = [compare.summarize_model("m1", run)]
            best = compare.choose_best(summaries, run.config, run.pairs)
            text = compare.render_report(summaries, best, run.config, {"pairs_sha256": "abc", "pairs_count": 24})
        self.assertIn("| m1 | sí |", text)
        self.assertNotIn("Track", text)
        self.assertIn("líder: m1", text)


if __name__ == "__main__":
    unittest.main()
