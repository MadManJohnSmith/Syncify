"""Tests sin app ni red del harness e2e (scripts/e2e/).

El cliente se prueba contra un puente falso que habla el mismo protocolo; los
fixtures, contra las migraciones del árbol; el runner, en su selección de
escenarios y su lectura de logs.
"""

import hashlib
from contextlib import closing
import json
import re
import select
import socket
import struct
import sqlite3
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import shutil  # noqa: E402
import subprocess  # noqa: E402

import math  # noqa: E402
import wave  # noqa: E402

from e2e import a11y, audio, client, explore, fixtures, perf, runner, session, visual_diff  # noqa: E402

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

    def test_wait_for_bounds_per_attempt_eval_timeout_and_retries_after_timeout(self):
        timeouts_ms = []
        responses = [
            client.BridgeError("eval: eval superó 2000 ms"),
            False,
            "ready",
        ]

        class StubBridge:
            def call(self, cmd, **args):
                assert cmd == "eval"
                timeouts_ms.append(args["timeout_ms"])
                nxt = responses.pop(0)
                if isinstance(nxt, Exception):
                    raise nxt
                return nxt

        app = client.App(StubBridge(), Path(tempfile.gettempdir()))
        result = app.wait_for("return true", timeout=5.0, interval=0.01, what="test")
        self.assertEqual(result, "ready")
        self.assertEqual(len(timeouts_ms), 3)
        self.assertTrue(all(0 < ms <= int(client.WAIT_EVAL_TIMEOUT_S * 1000) for ms in timeouts_ms), timeouts_ms)

    def test_wait_for_caps_eval_timeout_to_remaining_deadline(self):
        timeouts_ms = []

        class StubBridge:
            def call(self, cmd, **args):
                assert cmd == "eval"
                timeouts_ms.append(args["timeout_ms"])
                raise client.BridgeError("eval: timeout simulado")

        app = client.App(StubBridge(), Path(tempfile.gettempdir()))
        with self.assertRaises(client.StepFailure) as ctx:
            app.wait_for("return false", timeout=0.3, interval=0.02, what="never")
        self.assertIn("timeout simulado", str(ctx.exception))
        self.assertGreaterEqual(len(timeouts_ms), 1)
        self.assertTrue(all(0 < ms <= 350 for ms in timeouts_ms), timeouts_ms)

    def test_set_size_retries_after_dropped_eval_callback(self):
        calls = []
        eval_attempts = 0

        class StubBridge:
            def call(self, cmd, **args):
                nonlocal eval_attempts
                calls.append((cmd, args))
                if cmd == "set_size":
                    return True
                eval_attempts += 1
                if eval_attempts == 1:
                    raise client.BridgeError("eval: eval superó 2000 ms")
                return True

        app = client.App(StubBridge(), Path(tempfile.gettempdir()))
        app.set_size(1280, 800)
        self.assertEqual(calls[0][0], "set_size")
        eval_timeouts = [args["timeout_ms"] for cmd, args in calls if cmd == "eval"]
        self.assertEqual(len(eval_timeouts), 2)
        self.assertTrue(all(0 < ms <= int(client.WAIT_EVAL_TIMEOUT_S * 1000) for ms in eval_timeouts), eval_timeouts)


class SessionLaunchTest(unittest.TestCase):
    def test_launch_returns_only_after_the_startup_splash_is_gone(self):
        """#592: con la splash aún en el DOM, la navegación de arranque pisaba la del escenario."""
        from unittest import mock

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = root / "artifacts"
            artifacts.mkdir()
            config = session.SessionConfig(binary=Path("syncify-tauri"), artifacts=artifacts,
                                           root=root / "run")
            launched = session.Session(config)
            launched.root.mkdir(parents=True)

            class FakeApp:
                def __init__(self, bridge, artifacts):
                    del bridge, artifacts
                    self.splash_polls = 0
                    self.splash_poll_had_timing = False
                    self.size = None

                def eval(self, body, timeout=30.0):
                    del timeout
                    if "splash-screen" not in body:
                        return True
                    self.splash_polls += 1
                    if self.splash_polls == 1:
                        self.splash_poll_had_timing = bool(launched.timings)
                    return {"ready": self.splash_polls > 1}

                def set_size(self, width, height):
                    self.size = (width, height)

            class FakeBridge:
                def __init__(self, port, token):
                    del port, token

                def call(self, cmd, **kwargs):
                    del cmd, kwargs
                    return [{"label": "main", "visible": True}]

            class FakeProc:
                returncode = None
                pid = 1

                def poll(self):
                    return None

            def fake_popen(*args, **kwargs):
                del args, kwargs
                (launched.root / "bridge.port").write_text("1234", encoding="utf-8")
                return FakeProc()

            with mock.patch.object(session.subprocess, "Popen", side_effect=fake_popen), \
                    mock.patch.object(session, "Bridge", FakeBridge), \
                    mock.patch.object(session, "App", FakeApp):
                app = launched.launch()

        self.assertIsInstance(app, FakeApp)
        self.assertEqual(app.splash_polls, 2)
        self.assertTrue(app.splash_poll_had_timing, "la métrica ready_s cambió de significado")
        self.assertEqual(app.size, config.size)

    def test_wait_ready_and_wait_interactive_bound_eval_timeout_and_retry_bridge_errors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = root / "artifacts"
            artifacts.mkdir()
            config = session.SessionConfig(binary=Path("syncify-tauri"), artifacts=artifacts, root=root / "run")
            sess = session.Session(config)
            recorded_timeouts = []
            ready_attempts = 0
            interactive_attempts = 0

            class StubBridge:
                def call(self, cmd, **kwargs):
                    del kwargs
                    assert cmd == "windows"
                    return [{"label": "main", "visible": True}]

            class StubApp:
                def eval(self, body, timeout=30.0):
                    nonlocal ready_attempts, interactive_attempts
                    recorded_timeouts.append(timeout)
                    if "document.readyState" in body:
                        ready_attempts += 1
                        if ready_attempts == 1:
                            raise client.BridgeError("eval: eval superó 600 ms")
                        return True
                    if "splash-screen" in body:
                        interactive_attempts += 1
                        if interactive_attempts == 1:
                            raise client.BridgeError("eval: eval superó 600 ms")
                        return {"ready": True}
                    return False

            sess._bridge = StubBridge()
            sess.app = StubApp()
            sess._wait_ready(time.monotonic() + 0.8)
            sess._wait_interactive(time.monotonic() + 0.8)

        self.assertEqual(ready_attempts, 2)
        self.assertEqual(interactive_attempts, 2)
        # Los dos intentos de _wait_ready y los dos de _wait_interactive deben quedar acotados (< 1 s, nunca 30 s).
        poll_timeouts = recorded_timeouts[:4]
        self.assertTrue(all(0 < t <= 0.85 for t in poll_timeouts), poll_timeouts)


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

    def test_build_db_caches_isolated_templates_respects_max_version_and_matches_direct_replay(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            db_a = root / "a.db"
            db_b = root / "b.db"
            db_old = root / "old.db"

            applied_a = fixtures.build_db(db_a)
            applied_b = fixtures.build_db(db_b)
            applied_old = fixtures.build_db(db_old, max_version=158)

            self.assertEqual(applied_a, applied_b)
            self.assertLess(len(applied_old), len(applied_a))
            self.assertEqual(applied_old[-1].version, 158)
            self.assertFalse(Path(f"{db_a}-wal").exists())
            self.assertFalse(Path(f"{db_a}-shm").exists())

            with closing(sqlite3.connect(db_a)) as conn_a:
                self.assertEqual(conn_a.execute("PRAGMA journal_mode").fetchone()[0].lower(), "delete")
                schema_a = conn_a.execute(
                    "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name"
                ).fetchall()
                migrations_a = conn_a.execute(
                    "SELECT version, description, success, checksum, execution_time"
                    " FROM _sqlx_migrations ORDER BY version"
                ).fetchall()
                conn_a.execute("INSERT INTO tracks (id, title) VALUES (1, 'Isolated')")
                conn_a.commit()

            with closing(sqlite3.connect(db_b)) as conn_b:
                self.assertEqual(conn_b.execute("SELECT COUNT(*) FROM tracks").fetchone()[0], 0)

            with closing(sqlite3.connect(db_old)) as conn_old:
                old_versions = [
                    r[0] for r in conn_old.execute("SELECT version FROM _sqlx_migrations ORDER BY version")
                ]
                old_tables = {
                    r[0] for r in conn_old.execute("SELECT name FROM sqlite_master WHERE type = 'table'")
                }
            self.assertEqual(old_versions, [m.version for m in applied_old])
            self.assertNotIn("decision_log", old_tables)

            with closing(sqlite3.connect(":memory:")) as direct:
                direct.executescript(
                    """CREATE TABLE IF NOT EXISTS _sqlx_migrations (
                        version BIGINT PRIMARY KEY,
                        description TEXT NOT NULL,
                        installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
                        success BOOLEAN NOT NULL,
                        checksum BLOB NOT NULL,
                        execution_time BIGINT NOT NULL
                    );"""
                )
                for m in applied_a:
                    direct.executescript(m.sql.decode("utf-8"))
                    direct.execute(
                        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)"
                        " VALUES (?, ?, 1, ?, 0)",
                        (m.version, m.description, hashlib.sha384(m.sql).digest()),
                    )
                direct.commit()
                direct_schema = direct.execute(
                    "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name"
                ).fetchall()
                direct_migrations = direct.execute(
                    "SELECT version, description, success, checksum, execution_time"
                    " FROM _sqlx_migrations ORDER BY version"
                ).fetchall()

            self.assertEqual(schema_a, direct_schema)
            self.assertEqual(migrations_a, direct_migrations)

class RunnerTest(unittest.TestCase):
    def test_a_skipped_scenario_is_not_judged_against_its_perf_budget(self):
        """library_real_data se salta en CI (sin copia de BD) y el runner lo daba por fallido: «falta la medida»."""
        import types
        from unittest import mock

        def skipping_run(session, app):
            raise client.Skip("SYNCIFY_E2E_LIBRARY_DB no apunta a una copia de BD")

        module = types.SimpleNamespace(__doc__="Biblioteca con datos reales.", PERF=True, run=skipping_run)
        self.assertIn("library_real_data", perf.budgets())
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(runner, "Session") as session_cls, \
                mock.patch.object(runner, "log_errors", return_value=[]):
            session_cls.return_value.app = None
            result = runner.run_one("library_real_data", module, Path("bin"), Path(tmp), (1280, 800))
        self.assertEqual(result.status, "skipped", result.error)

    def test_a_measured_scenario_is_still_judged_against_its_perf_budget(self):
        import types
        from unittest import mock

        def silent_run(session, app):
            return None  # no registra ninguna medida

        module = types.SimpleNamespace(__doc__="Biblioteca con datos reales.", PERF=True, run=silent_run)
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(runner, "Session") as session_cls, \
                mock.patch.object(runner, "log_errors", return_value=[]):
            session_cls.return_value.app = None
            result = runner.run_one("library_real_data", module, Path("bin"), Path(tmp), (1280, 800))
        self.assertEqual(result.status, "failed")
        self.assertIn("falta la medida", result.error)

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


class AudioAnalysisTest(unittest.TestCase):
    def _wav(self, path, parts, rate=48_000):
        frames = bytearray()
        for freq, seconds in parts:
            for i in range(int(rate * seconds)):
                v = int(12000 * math.sin(2 * math.pi * freq * i / rate)) if freq else 0
                frames += struct.pack("<hh", v, v)
        with wave.open(str(path), "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(2)
            w.setframerate(rate)
            w.writeframes(bytes(frames))

    def test_timeline_of_tones_and_silence(self):
        with tempfile.TemporaryDirectory() as tmp:
            wav = Path(tmp) / "t.wav"
            self._wav(wav, [(0, 0.2), (440, 0.5), (0, 0.3), (660, 0.4)])
            segments = audio.merge_short(audio.analyze(wav, {"A": 440.0, "B": 660.0}))
        self.assertEqual([s.label for s in segments], ["silence", "A", "silence", "B"])
        self.assertAlmostEqual(segments[1].start, 0.2, delta=0.03)
        self.assertAlmostEqual(segments[1].duration, 0.5, delta=0.04)
        self.assertAlmostEqual(segments[2].duration, 0.3, delta=0.04)
        self.assertEqual(audio.first(segments, "B").label, "B")

    def test_live_wait_for_tone_detects_tone_without_finalized_header(self):
        with tempfile.TemporaryDirectory() as tmp:
            wav = Path(tmp) / "live.wav"
            self._wav(wav, [(0, 0.2), (440, 0.4), (660, 0.4)])
            # Simula un WAV abierto por pw-record cuyo tamaño en cabecera aún es 0.
            raw = bytearray(wav.read_bytes())
            data_idx = raw.find(b"data")
            raw[data_idx + 4:data_idx + 8] = struct.pack("<I", 0)
            wav.write_bytes(raw)
            stack = audio.AudioStack({}, Path(tmp))
            stack.recording = wav
            self.assertAlmostEqual(stack.captured_seconds(), 1.0, delta=0.02)
            seg = stack.wait_for_tone({"A": 440.0, "B": 660.0}, "B", after=0.5, min_duration=0.2, timeout=2.0)
            self.assertEqual(seg.label, "B")
            self.assertGreaterEqual(seg.end - max(seg.start, 0.5), 0.2)


def _has_jeepney():
    try:
        import jeepney  # noqa: F401
    except ImportError:
        return False
    return True


class ExploreTest(unittest.TestCase):
    SNAP = {"route": "/library", "title": "Library", "dialog": False,
            "candidates": [{"id": f"c{i}", "role": "button", "label": f"B{i}"} for i in range(1, 8)]}

    def test_expected_command_errors_and_known_findings(self):
        self.assertTrue(explore.EXPECTED_COMMAND_ERRORS.search(
            '[Tauri] Command "sync_service" failed: RequiresAuth: spotify account authentication required'))
        self.assertFalse(explore.EXPECTED_COMMAND_ERRORS.search(
            '[Tauri] Command "player_seek" failed: no track is loaded'))
        # #843: sin `AUDIO = True` el sandbox no tiene salida de audio.
        self.assertTrue(explore.EXPECTED_COMMAND_ERRORS.search(
            '[Tauri] Command "player_load_track" failed: no default audio output available: x'))
        # Un hallazgo conocido se anota y la exploración sigue; lo nuevo la para.
        known = [(re.compile(r"hallazgo conocido"), "#999")]
        new, issues = explore.classify(
            ["consola: hallazgo conocido", "log: boom"], known)
        self.assertEqual(issues, ["#999"])
        self.assertEqual(new, ["log: boom"])

    def test_jev_request_offers_only_observed_controls_plus_escape_and_blocked(self):
        state, questions = explore.JevChooser("Open an album.").request(self.SNAP, [])
        allowed = state["allowed_actions"]
        self.assertEqual(set(allowed), {f"c{i}" for i in range(1, 8)} | {"escape", "blocked"})
        self.assertEqual(set(questions["action"]["criteria"]), set(allowed))

    def test_denylist_blocks_destructive_and_exit_actions(self):
        for label in ("Quit Syncify", "Delete account", "Reset to Defaults", "Clear All", "Disconnect"):
            self.assertTrue(explore.DENY.search(label), label)
        self.assertFalse(explore.DENY.search("Play Album"))
        # #843: «Browse...» y los import/export abren un diálogo nativo del SO
        # (GTK FileChooser) que bloquea el hilo principal.
        for label in ("Browse...", "Examinar", "Export library", "Importar playlist"):
            self.assertTrue(explore.DENY.search(label), label)
        self.assertFalse(explore.DENY.search("Open album"))

    def test_explore_random_resolve_seed_deterministic_on_push_and_pr(self):
        from e2e.scenarios import explore_random

        self.assertEqual(
            explore_random.resolve_seed({"GITHUB_EVENT_NAME": "push"}),
            explore_random.DEFAULT_DETERMINISTIC_SEED,
        )
        self.assertEqual(
            explore_random.resolve_seed({"GITHUB_EVENT_NAME": "pull_request"}),
            explore_random.DEFAULT_DETERMINISTIC_SEED,
        )
        self.assertEqual(
            explore_random.resolve_seed({"GITHUB_EVENT_NAME": "push", "SYNCIFY_EXPLORE_SEED": "42"}),
            42,
        )
        self.assertEqual(
            explore_random.resolve_seed({"GITHUB_EVENT_NAME": "schedule"}),
            int(time.strftime("%Y%m%d")),
        )


class A11yTest(unittest.TestCase):
    def _found(self, **nodes):
        return {rule: {"nodes": n, "impact": "serious", "help": "h", "sample": ["x"]} for rule, n in nodes.items()}

    def test_new_rule_or_more_nodes_is_worse_fewer_is_better(self):
        baseline = {"/v": {"color-contrast": 5, "select-name": 2}}
        worse, better = a11y.check("/v", self._found(**{"color-contrast": 6, "label": 1}), baseline)
        self.assertEqual(len(worse), 2)
        self.assertEqual(sorted(better), ["/v: select-name 2 → 0"])

    def test_lower_baseline_keeps_ceilings_of_unmeasured_views(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp) / "run"
            (run / "accessibility_views").mkdir(parents=True)
            (run / "accessibility_views" / "a11y.json").write_text(
                json.dumps({"/a": self._found(**{"label": 1})}), encoding="utf-8")
            base = Path(tmp) / "a11y_baseline.json"
            base.write_text(json.dumps({"/a": {"label": 3}, "/b": {"color-contrast": 4}}), encoding="utf-8")
            original = a11y.BASELINE
            a11y.BASELINE = base
            try:
                a11y.lower_baseline(run)
            finally:
                a11y.BASELINE = original
            self.assertEqual(json.loads(base.read_text(encoding="utf-8")),
                             {"/a": {"label": 1}, "/b": {"color-contrast": 4}})

    def test_run_axe_switches_to_riso_and_restores_previous_theme(self):
        calls: list[str] = []

        class FakeApp:
            def eval(self, script: str, timeout: float = 30.0):
                calls.append(script)
                if script == "return !!window.axe":
                    return True
                return [{"id": "color-contrast", "impact": "serious", "help": "h", "nodes": 1, "sample": [".x"]}]

        found = a11y.run_axe(FakeApp(), theme="riso")
        self.assertEqual(found["color-contrast"]["nodes"], 1)
        axe_call = calls[-1]
        self.assertIn('document.documentElement.dataset.theme = "riso"', axe_call)
        self.assertIn("finally {", axe_call)
        self.assertIn("document.documentElement.dataset.theme = __prevTheme", axe_call)

    def test_check_with_theme_tags_regression_against_view_baseline(self):
        baseline = {"/logs": {"color-contrast": 1}}
        worse, _ = a11y.check("/logs", self._found(**{"color-contrast": 2}), baseline, theme="riso")
        self.assertEqual(len(worse), 1)
        self.assertTrue(worse[0].startswith("/logs [riso]: color-contrast"))

    def test_merge_violations_keeps_worst_count_across_themes(self):
        merged = a11y.merge_violations(
            self._found(**{"color-contrast": 0}),
            self._found(**{"color-contrast": 2, "label": 1}),
        )
        self.assertEqual(merged["color-contrast"]["nodes"], 2)
        self.assertEqual(merged["label"]["nodes"], 1)

    def test_tags_include_wcag22aa_and_run_axe_supports_context(self):
        self.assertIn("wcag22aa", a11y.TAGS)
        self.assertNotIn("best-practice", a11y.TAGS)
        self.assertEqual(
            a11y.LANDMARK_RULES,
            ["landmark-no-duplicate-main", "landmark-main-is-top-level", "landmark-unique"],
        )
        calls = []

        class FakeApp:
            def eval(self, body, timeout=30.0):
                del timeout
                calls.append(body)
                if body == "return !!window.axe":
                    return True
                return []

        a11y.run_axe(FakeApp(), context="[data-testid='fullscreen-player']", tags=a11y.OVERLAY_TAGS)
        self.assertTrue(any('"wcag22aa"' in c and "fullscreen-player" in c for c in calls))
        self.assertTrue(any('"wcag2a"' not in c and "fullscreen-player" in c for c in calls))

        calls.clear()
        a11y.run_axe(FakeApp())
        axe_call = calls[-1]
        for rule in a11y.LANDMARK_RULES:
            self.assertIn(f'"{rule}"', axe_call)
        self.assertNotIn('"best-practice"', axe_call)

    def test_accessibility_views_evaluates_default_and_riso_themes_and_overlays(self):
        from unittest import mock
        from e2e.scenarios import accessibility_views

        themes_seen: list[tuple[str, str | None]] = []
        scanned_calls: list[tuple[str | None, list[str] | None]] = []

        class FakeApp:
            def __init__(self, artifacts: Path):
                self.artifacts = artifacts
                self.current = ""

            def dismiss_hints(self):
                return 0

            def nav_links(self):
                return [{"href": "/dashboard", "label": "Dashboard"}]

            def goto(self, href: str):
                self.current = href

            def exists(self, selector=None, text=None, exact=False):
                del selector, text, exact
                return True

            def click(self, text=None, selector=None, exact=False, within=None, timeout=10.0):
                del text, selector, exact, within, timeout
                return {}

            def wait_for(self, body, timeout=15.0, interval=0.2, what=None):
                del body, timeout, interval, what
                return True

            def settle(self, seconds=0.5):
                del seconds

            def eval(self, body, timeout=30.0):
                del body, timeout
                return True

        def fake_run(a, theme=None, context=None, tags=None):
            if context is None:
                themes_seen.append((a.current, theme))
            scanned_calls.append((context, tags))
            return self._found(**{"color-contrast": 2}) if theme == "riso" else {}

        with tempfile.TemporaryDirectory() as tmp:
            app = FakeApp(Path(tmp))
            with mock.patch.object(a11y, "load_baseline", return_value={"/dashboard": {"color-contrast": 1}}), \
                    mock.patch.object(a11y, "run_axe", side_effect=fake_run):
                with self.assertRaises(AssertionError) as ctx:
                    accessibility_views.run(None, app)
            self.assertEqual(themes_seen, [("/dashboard", None), ("/dashboard", "riso")])
            self.assertIn("/dashboard [riso]: color-contrast", str(ctx.exception))
            self.assertTrue((Path(tmp) / "a11y-riso.json").is_file())
            self.assertIn((".status-popover", a11y.OVERLAY_TAGS), scanned_calls)
            self.assertIn(("[data-testid='fullscreen-player']", a11y.OVERLAY_TAGS), scanned_calls)

class PerfTest(unittest.TestCase):
    def test_over_budget_reports_excess_and_missing(self):
        table = {"s": {"a_ms": 100, "b_mb": 50, "missing_s": 1}}
        out = perf.over_budget("s", {"a_ms": 150, "b_mb": 10}, table)
        self.assertEqual(len(out), 2)
        self.assertIn("a_ms = 150 > presupuesto 100", out)
        self.assertTrue(any("missing_s" in line for line in out))

    def test_compare_needs_relative_and_absolute_worsening(self):
        with tempfile.TemporaryDirectory() as tmp:
            base, cur = Path(tmp) / "b", Path(tmp) / "c"
            for root, values in ((base, {"x_ms": 100, "y_ms": 1000, "z_mb": 10}),
                                 (cur, {"x_ms": 140, "y_ms": 1500, "z_mb": 20})):
                (root / "perf_s").mkdir(parents=True)
                perf.record(root / "perf_s", values)
            regressions, compared = perf.compare(base, cur, tolerance=0.3)
        # x: +40 % pero +40 ms (< 50 ms mínimo); z: +100 % pero +10 MB (< 25 MB): ruido.
        self.assertEqual([r.metric for r in regressions], ["y_ms"])
        self.assertEqual(len(compared), 3)


class DesktopTest(unittest.TestCase):
    @unittest.skipUnless(_has_jeepney() and shutil.which("dbus-daemon") and sys.platform.startswith("linux"),
                         "necesita jeepney y dbus-daemon")
    def test_fake_watcher_records_a_registration(self):
        from e2e import desktop
        from e2e.session import DBUS_CONFIG
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "bus.conf").write_text(DBUS_CONFIG.format(socket=tmp / "bus"), encoding="utf-8")
            daemon = subprocess.Popen(["dbus-daemon", f"--config-file={tmp / 'bus.conf'}", "--nofork",
                                       "--print-address=1"], stdout=subprocess.PIPE, text=True)
            address = daemon.stdout.readline().strip()
            out = tmp / "items.json"
            watcher = subprocess.Popen([sys.executable, "-m", "e2e.desktop", "watcher", "--address", address,
                                        "--out", str(out)], cwd=Path(__file__).resolve().parents[1])
            try:
                # El watcher publica su registro en `out`: se espera con select
                # (bloqueante, sin dormir) hasta que aparezca o venza el plazo.
                deadline = time.monotonic() + 10
                while not out.exists():
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        break
                    select.select([], [], [], min(remaining, 0.05))
                bus = desktop.Bus(address)
                registered = bus.get(desktop.WATCHER_NAME, desktop.WATCHER_PATH, desktop.WATCHER_NAME,
                                     "IsStatusNotifierHostRegistered")
                bus.call(desktop.WATCHER_NAME, desktop.WATCHER_PATH, desktop.WATCHER_NAME,
                         "RegisterStatusNotifierItem", "s", ("/org/ayatana/NotificationItem/test",))
                item = desktop.wait_registration(out, timeout=5)
                bus.close()
            finally:
                watcher.terminate()
                daemon.terminate()
                watcher.wait(5)
                daemon.wait(5)
                daemon.stdout.close()
        self.assertTrue(registered)
        self.assertEqual(item["service"], "/org/ayatana/NotificationItem/test")
        self.assertTrue(item["sender"].startswith(":"))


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
