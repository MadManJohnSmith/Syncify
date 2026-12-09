"""Cliente de Jev (OpenCode System One) sin red: clave, contrato y needs_review."""

import io
import json
import os
import sys
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import jev_systemone  # noqa: E402


class _Response:
    def __init__(self, payload: bytes):
        self.payload = payload

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False

    def read(self):
        return self.payload


class JevSystemOneTest(unittest.TestCase):
    def setUp(self):
        self.env = mock.patch.dict(os.environ, {"OPENCODE_API_KEY": "test-key"}, clear=False)
        self.env.start()

    def tearDown(self):
        self.env.stop()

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

    def test_success_exposes_resolved_model_and_cost(self):
        payload = json.dumps({
            "answers": {"q": {"type": "noul", "noul": 0.7}},
            "model": "jev-1.13-free",
            "usage": {"cost": 0, "opencode": {"billing_source": "free"}},
        }).encode("utf-8")

        with mock.patch("urllib.request.urlopen", return_value=_Response(payload)):
            decision = jev_systemone.decide({}, {})
        self.assertEqual(decision.model, "jev-1.13-free")
        self.assertEqual(decision.cost, 0)
        self.assertEqual(decision.billing, "free")

    def test_answers_must_be_an_object(self):
        for answers in ([], "nope", None):
            payload = json.dumps({"answers": answers}).encode("utf-8")
            with mock.patch("urllib.request.urlopen", return_value=_Response(payload)):
                with self.assertRaises(jev_systemone.JevUnavailable):
                    jev_systemone.decide({}, {})


if __name__ == "__main__":
    unittest.main()
