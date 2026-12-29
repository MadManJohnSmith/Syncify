#!/usr/bin/env python3
"""Contrato de scripts/services/bridge_protocol.py.

El protocolo es la única superficie que comparten los 15 puentes: si cambia,
cambia el contrato con Rust. Estos tests fijan los cuatro desenlaces:

* retorno normal      -> {"success": true, "data": <resultado>}, exit 0
* envelope explícito  -> se emite verbatim (auth/lyrics históricos), exit 0
* BridgeFailure       -> {"success": false, "error": <mensaje>}, exit 1
* excepción inesperada-> traceback a stderr, sin envelope, exit 1
"""

import builtins
import io
import json
import os
import subprocess
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stdout, redirect_stderr
from pathlib import Path
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services import bridge_protocol  # noqa: E402
from services.bridge_protocol import (  # noqa: E402
    BridgeFailure,
    FailureEnvelope,
    inject_venv_site_packages,
    load_dev_env,
    run,
    run_cli,
    write_ndjson_line,
)


def _capture(fn, *args, **kwargs):
    """Run fn, return (exit_code, parsed_envelope_or_None, stderr_text)."""
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = fn(*args, **kwargs)
    text = out.getvalue()
    envelope = None
    if text.strip():
        assert len(text.strip().splitlines()) == 1, f"unexpected extra lines: {text!r}"
        envelope = json.loads(text)
    return code, envelope, err.getvalue()


class RunModeTests(unittest.TestCase):
    def test_explicit_envelope_is_emitted_verbatim(self):
        payload = {"success": False, "service": "spotify", "message": "deprecated", "native": True}
        code, envelope, _ = _capture(run, lambda args: payload, argv=[])
        self.assertEqual(code, 0)
        self.assertEqual(envelope, payload)

    def test_bridge_failure_becomes_error_envelope_and_exit_1(self):
        def handler(args):
            raise BridgeFailure("No match found")

        code, envelope, _ = _capture(run, handler, argv=[])
        self.assertEqual(code, 1)
        self.assertEqual(envelope, {"success": False, "error": "No match found"})

    def test_unexpected_exception_writes_traceback_and_no_envelope(self):
        def handler(args):
            raise RuntimeError("boom")

        code, envelope, stderr = _capture(run, handler, argv=[])
        self.assertEqual(code, 1)
        self.assertIsNone(envelope, "a bug must not look like a domain failure")
        self.assertIn("RuntimeError: boom", stderr)

    def test_system_exit_from_parser_propagates(self):
        def parse(raw):
            raise SystemExit(2)

        out = io.StringIO()
        with redirect_stdout(out):
            with self.assertRaises(SystemExit) as ctx:
                run(lambda args: None, parse=parse, argv=[])
        self.assertEqual(ctx.exception.code, 2)
        self.assertEqual(out.getvalue(), "")

class FailureEnvelopeTests(unittest.TestCase):
    def test_failure_envelope_is_verbatim_and_exits_one(self):
        payload = {"success": False, "data": {"verification_url": "https://link.tidal.com/X"}}
        code, envelope, _ = _capture(run, lambda args: FailureEnvelope(payload), argv=[])
        self.assertEqual(code, 1)
        self.assertEqual(envelope, payload)

    def test_plain_failure_dict_keeps_historic_exit_zero(self):
        for payload in (
            {"success": False, "service": "spotify", "message": "deprecated"},
            {"success": False, "service": "spotify", "message": "deprecated", "native": True},
        ):
            with self.subTest(payload=payload):
                code, envelope, _ = _capture(run, lambda args: dict(payload), argv=[])
                self.assertEqual(code, 0)
                self.assertEqual(envelope, payload)


class CliModeTests(unittest.TestCase):
    def test_bridge_failure_prints_error_to_stderr(self):
        def handler(args):
            raise BridgeFailure("database not found")

        code, envelope, stderr = _capture(run_cli, handler, argv=[])
        self.assertEqual(code, 1)
        self.assertIsNone(envelope)
        self.assertIn("ERROR: database not found", stderr)

    def test_unexpected_exception_returns_one(self):
        def handler(args):
            raise RuntimeError("boom")

        code, envelope, stderr = _capture(run_cli, handler, argv=[])
        self.assertEqual(code, 1)
        self.assertIsNone(envelope)
        self.assertIn("RuntimeError: boom", stderr)


class _TrackingStream(io.StringIO):
    """StringIO subclass that records how many times flush() is called."""

    def __init__(self) -> None:
        super().__init__()
        self.flush_count = 0

    def flush(self) -> None:
        self.flush_count += 1
        super().flush()


class BootstrapAndNdjsonHelpersTests(unittest.TestCase):
    def test_public_exports_include_bootstrap_and_ndjson_helpers(self):
        for symbol in ("load_dev_env", "inject_venv_site_packages", "write_ndjson_line"):
            self.assertIn(symbol, bridge_protocol.__all__)

    def test_load_dev_env_skips_in_release_mode(self):
        loaded_paths: list[Path] = []
        fake_dotenv = types.ModuleType("dotenv")
        fake_dotenv.load_dotenv = lambda path: loaded_paths.append(Path(path)) or True  # type: ignore[attr-defined]

        for env_val in (None, "", "production", "release"):
            with self.subTest(syncify_env=env_val):
                env = dict(os.environ)
                if env_val is None:
                    env.pop("SYNCIFY_ENV", None)
                else:
                    env["SYNCIFY_ENV"] = env_val
                with (
                    patch.dict(os.environ, env, clear=True),
                    patch.dict(sys.modules, {"dotenv": fake_dotenv}),
                ):
                    self.assertFalse(load_dev_env(Path("/tmp/nonexistent-syncify")))
        self.assertEqual(loaded_paths, [])

    def test_load_dev_env_loads_in_dev_and_development_modes(self):
        for env_val in ("dev", "development", " Development "):
            with self.subTest(syncify_env=env_val):
                loaded_paths: list[Path] = []
                fake_dotenv = types.ModuleType("dotenv")
                fake_dotenv.load_dotenv = lambda path: loaded_paths.append(Path(path)) or True  # type: ignore[attr-defined]

                with tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    with (
                        patch.dict(os.environ, {"SYNCIFY_ENV": env_val}),
                        patch.dict(sys.modules, {"dotenv": fake_dotenv}),
                    ):
                        self.assertTrue(load_dev_env(root))
                    self.assertEqual(loaded_paths, [root / ".env"])

    def test_load_dev_env_ignores_missing_dotenv(self):
        real_import = builtins.__import__

        def _failing_import(name, *args, **kwargs):
            if name == "dotenv":
                raise ImportError("No module named 'dotenv'")
            return real_import(name, *args, **kwargs)

        with (
            patch.dict(os.environ, {"SYNCIFY_ENV": "development"}),
            patch.dict(sys.modules, {"dotenv": None}),
            patch.object(builtins, "__import__", side_effect=_failing_import),
        ):
            self.assertFalse(load_dev_env(Path("/tmp/nonexistent-syncify")))

    def test_inject_venv_site_packages_prepends_and_is_idempotent(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            site_dir = root / ".venv" / "lib" / "python3.11" / "site-packages"
            site_dir.mkdir(parents=True)
            original_sys_path = list(sys.path)
            try:
                first = inject_venv_site_packages(root)
                self.assertEqual(first, [site_dir])
                self.assertEqual(sys.path[0], str(site_dir))

                second = inject_venv_site_packages(root)
                self.assertEqual(second, [])
                self.assertEqual(sys.path.count(str(site_dir)), 1)
            finally:
                sys.path[:] = original_sys_path

    def test_write_ndjson_line_emits_utf8_and_flushes(self):
        stream = _TrackingStream()
        payload = {"title": "Canción 日本語", "path": Path("/tmp/track.flac")}
        write_ndjson_line(stream, payload)

        raw = stream.getvalue()
        self.assertTrue(raw.endswith("\n"))
        self.assertIn("Canción 日本語", raw)
        self.assertEqual(
            json.loads(raw),
            {"title": "Canción 日本語", "path": str(Path("/tmp/track.flac"))},
        )
        self.assertEqual(stream.flush_count, 1)

    def test_import_has_no_side_effects(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / ".env").write_text("SYNCIFY_IMPORT_SIDE_EFFECT_MARKER=leaked\n", encoding="utf-8")
            site_dir = root / ".venv" / "lib" / "python3.11" / "site-packages"
            site_dir.mkdir(parents=True)

            code = (
                "import json, os, sys; "
                f"sys.path.insert(0, {str(SCRIPTS_DIR)!r}); "
                "before = list(sys.path); "
                "import services.bridge_protocol; "
                "print(json.dumps({'path_changed': sys.path != before, "
                "'marker': os.getenv('SYNCIFY_IMPORT_SIDE_EFFECT_MARKER')}))"
            )
            env = dict(os.environ)
            env["SYNCIFY_ENV"] = "development"
            env.pop("SYNCIFY_IMPORT_SIDE_EFFECT_MARKER", None)
            proc = subprocess.run(
                [sys.executable, "-c", code],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
                check=True,
            )
            result = json.loads(proc.stdout)
            self.assertFalse(result["path_changed"])
            self.assertIsNone(result["marker"])


if __name__ == "__main__":
    unittest.main()
