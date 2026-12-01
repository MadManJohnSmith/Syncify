"""Tests sin app ni red del harness e2e (scripts/e2e/).

El cliente se prueba contra un puente falso que habla el mismo protocolo; los
fixtures, contra las migraciones del árbol; el runner, en su selección de
escenarios y su lectura de logs.
"""

import hashlib
from contextlib import closing
import json
import socket
import sqlite3
import sys
import tempfile
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import shutil  # noqa: E402
import subprocess  # noqa: E402

from e2e import client, fixtures, runner, visual_diff  # noqa: E402

TOKEN = "t" * 24


class FakeBridge:
    """Puente mínimo: responde `ping`, hace eco de `eval` y falla lo demás."""

    def __init__(self):
        self.server = socket.socket()
        self.server.bind(("127.0.0.1", 0))
        self.server.listen(1)
        self.port = self.server.getsockname()[1]
        self.requests = []
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self.thread.start()

    def _serve(self):
        conn, _ = self.server.accept()
        with conn, conn.makefile("rw", encoding="utf-8") as f:
            for line in f:
                req = json.loads(line)
                self.requests.append(req)
                if req["token"] != TOKEN:
                    resp = {"id": req["id"], "ok": False, "error": "token inválido"}
                elif req["cmd"] == "ping":
                    resp = {"id": req["id"], "ok": True, "value": {"protocol": 1}}
                elif req["cmd"] == "eval":
                    resp = {"id": req["id"], "ok": True, "value": len(req["args"]["script"])}
                else:
                    resp = {"id": req["id"], "ok": False, "error": f"comando desconocido: {req['cmd']}"}
                f.write(json.dumps(resp) + "\n")
                f.flush()

    def close(self):
        self.server.close()


class BridgeClientTest(unittest.TestCase):
    def setUp(self):
        self.fake = FakeBridge()
        self.bridge = client.Bridge(self.fake.port, TOKEN, timeout=5)

    def tearDown(self):
        self.bridge.close()
        self.fake.close()

    def test_call_returns_value_and_sends_token(self):
        self.assertEqual(self.bridge.call("ping"), {"protocol": 1})
        self.assertEqual(self.fake.requests[0]["token"], TOKEN)

    def test_error_response_raises_bridge_error(self):
        with self.assertRaisesRegex(client.BridgeError, "desconocido"):
            self.bridge.call("nope")

    def test_eval_prepends_dom_helpers(self):
        app = client.App(self.bridge, Path(tempfile.gettempdir()))
        sent_length = app.eval("return 1")
        self.assertGreater(sent_length, len(client.DOM_HELPERS))
        script = self.fake.requests[-1]["args"]["script"]
        self.assertTrue(script.startswith(client.DOM_HELPERS))
        self.assertTrue(script.endswith("return 1"))

    def test_wait_for_times_out_with_step_failure(self):
        app = client.App(self.bridge, Path(tempfile.gettempdir()))
        app.eval = lambda body, timeout=30.0: False
        with self.assertRaisesRegex(client.StepFailure, "tiempo agotado esperando algo"):
            app.wait_for("return false", timeout=0.3, interval=0.05, what="algo")


class FixturesTest(unittest.TestCase):
    def test_build_db_records_sqlx_checksums_of_the_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "seed.db"
            applied = fixtures.build_db(db)
            # closing(): `with connect()` solo hace commit; en Windows la BD
            # abierta impide borrar el directorio temporal.
            with closing(sqlite3.connect(db)) as conn:
                rows = conn.execute("SELECT version, checksum FROM _sqlx_migrations ORDER BY version").fetchall()
        self.assertEqual([v for v, _ in rows], [m.version for m in applied])
        first = sorted((fixtures.REPO / fixtures.MIGRATIONS).glob("*.sql"))[0]
        self.assertEqual(rows[0][1], hashlib.sha384(first.read_bytes()).digest())
        self.assertEqual(rows[-1][0], fixtures.latest_version())

    def test_insert_fills_required_columns(self):
        with sqlite3.connect(":memory:") as conn:
            conn.execute("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT NOT NULL, n INTEGER NOT NULL,"
                         " d TEXT NOT NULL DEFAULT 'x', opt TEXT)")
            row_id = fixtures.insert(conn, "t", {"opt": "y"})
            self.assertEqual(conn.execute("SELECT a, n, d, opt FROM t WHERE id = ?", (row_id,)).fetchone(),
                             ("", 0, "x", "y"))


class RunnerTest(unittest.TestCase):
    def test_every_scenario_has_doc_tags_and_run(self):
        found = runner.discover()
        self.assertIn("boot_empty", found)
        for name, module in found.items():
            with self.subTest(name):
                self.assertTrue((module.__doc__ or "").strip(), "falta docstring")
                self.assertTrue(callable(getattr(module, "run", None)), "falta run()")
                self.assertIsInstance(getattr(module, "TAGS", None), set)

    def test_select_by_tag_and_rejects_unknown(self):
        found = runner.discover()
        smoke = runner.select(found, [], ["smoke"])
        self.assertTrue(smoke)
        self.assertTrue(all("smoke" in m.TAGS for m in smoke.values()))
        with self.assertRaises(SystemExit):
            runner.select(found, ["no_existe"], [])

    def test_log_errors_strips_ansi_and_honours_allowed(self):
        with tempfile.TemporaryDirectory() as tmp:
            artifacts = Path(tmp)
            (artifacts / "logs").mkdir()
            (artifacts / "terminal.log").write_text(
                "2026-12-01T00:00:00Z \x1b[31mERROR\x1b[0m db: boom\n2026-12-01T00:00:01Z  INFO fine\n"
                "2026-12-01T00:00:02Z ERROR expected: offline\n"
                "2026-12-01T00:00:03Z  WARN pip auto-install failed: ERROR: No matching distribution\n"
                "thread 'main' panicked at src/x.rs:1\n",
                encoding="utf-8",
            )

            class FakeSession:
                terminal_log = artifacts / "terminal.log"
                log_dir = artifacts / "logs"

            errors = runner.log_errors(FakeSession(), [r"expected: offline"])
        self.assertEqual(len(errors), 2)
        self.assertIn("ERROR db: boom", errors[0])
        self.assertIn("panicked at", errors[1])


@unittest.skipUnless(shutil.which("magick") or shutil.which("compare"), "sin ImageMagick")
class VisualDiffTest(unittest.TestCase):
    def _png(self, path, draw=None):
        path.parent.mkdir(parents=True, exist_ok=True)
        cmd = ["magick"] if shutil.which("magick") else ["convert"]
        cmd += ["-size", "100x100", "xc:black"]
        if draw:
            cmd += ["-fill", "white", "-draw", draw]
        subprocess.run([*cmd, str(path)], check=True)

    def test_identical_runs_are_same_and_a_changed_region_is_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            base, cur = Path(tmp) / "base", Path(tmp) / "cur"
            self._png(base / "s" / "01-a.png")
            self._png(cur / "s" / "01-a.png")
            self._png(base / "s" / "02-b.png")
            self._png(cur / "s" / "02-b.png", draw="rectangle 0,0 49,49")
            self._png(cur / "s" / "03-new.png")
            results = {r.name: r for r in visual_diff.diff_runs(base, cur, Path(tmp) / "out", threshold=0.5)}
        self.assertEqual(results["s/01-a.png"].status, "same")
        self.assertEqual(results["s/02-b.png"].status, "changed")
        self.assertAlmostEqual(results["s/02-b.png"].percent, 25.0, delta=0.5)
        self.assertEqual(results["s/03-new.png"].status, "new")
        self.assertEqual([r.name for r in visual_diff.failing(list(results.values()))], ["s/02-b.png"])


if __name__ == "__main__":
    unittest.main()
