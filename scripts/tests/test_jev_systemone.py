"""Cliente de Jev (OpenCode System One) sin red: clave, contrato y needs_review."""

import io
import json
import os
import sys
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import jev_systemone  # noqa: E402


class FakeResponse(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


class JevSystemOneTest(unittest.TestCase):
    def setUp(self):
        self.env = mock.patch.dict(os.environ, {"OPENCODE_API_KEY": "test-key"}, clear=False)
        self.env.start()

    def tearDown(self):
        self.env.stop()

    def test_request_shape_and_answers(self):
        sent = {}

        def fake_urlopen(request, timeout):
            sent["url"] = request.full_url
            sent["headers"] = dict(request.header_items())
            sent["body"] = json.loads(request.data)
            body = {"answers": {"action": {"type": "choice", "choice": "c1", "confidence": 0.9}},
                    "usage": {"cost": 0, "opencode": {"billing_source": "free"}}}
            return FakeResponse(json.dumps(body).encode())

        with mock.patch("urllib.request.urlopen", fake_urlopen):
            decision = jev_systemone.decide({"goal": "g"}, {"action": {"type": "choice", "criteria": {"c1": "x"}}})
        self.assertEqual(sent["url"], jev_systemone.URL)
        self.assertEqual(sent["body"]["model"], "jev-1.13-free")
        self.assertEqual(sent["headers"]["Authorization"], "Bearer test-key")
        self.assertTrue(sent["headers"]["X-opencode-session"].startswith("ses_"))
        self.assertEqual(decision.cost, 0)
        self.assertEqual(decision.billing, "free")
        self.assertEqual(jev_systemone.choice(decision.answers["action"], {"c1", "c2"}), "c1")

    def test_http_errors_become_needs_review_without_body(self):
        err = urllib.error.HTTPError(jev_systemone.URL, 402, "Payment Required", {}, io.BytesIO(b"secret body"))
        with mock.patch("urllib.request.urlopen", side_effect=err):
            with self.assertRaises(jev_systemone.JevUnavailable) as ctx:
                jev_systemone.decide({}, {})
        self.assertEqual(str(ctx.exception), "HTTP 402")

    def test_choice_rejects_unknown_labels_and_low_confidence(self):
        allowed = {"a", "b"}
        self.assertIsNone(jev_systemone.choice({"type": "choice", "choice": "z", "confidence": 1}, allowed))
        self.assertIsNone(jev_systemone.choice({"type": "choice", "choice": "a", "confidence": 0.2}, allowed))
        self.assertIsNone(jev_systemone.choice({"type": "noul", "noul": 0.9}, allowed))

    def test_key_file_is_used_without_env_and_disable_switch(self):
        with tempfile.TemporaryDirectory() as tmp:
            key = Path(tmp) / "k.txt"
            key.write_text("file-key\n", encoding="utf-8")
            with mock.patch.dict(os.environ, {"SYNCIFY_JEV_KEY_FILE": str(key)}, clear=False):
                os.environ.pop("OPENCODE_API_KEY", None)
                self.assertEqual(jev_systemone.resolve_key(), "file-key")
                with mock.patch.dict(os.environ, {"SYNCIFY_JEV_DISABLE": "1"}):
                    self.assertFalse(jev_systemone.available())


if __name__ == "__main__":
    unittest.main()
