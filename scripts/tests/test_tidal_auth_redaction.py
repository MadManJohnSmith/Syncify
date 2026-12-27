#!/usr/bin/env python3
"""Regression tests ensuring TidalAuth never logs raw access or refresh tokens."""

import asyncio
import io
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import MagicMock, patch

try:
    import aiohttp  # noqa: F401
except ImportError:
    sys.modules["aiohttp"] = MagicMock()

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.tidal_auth import TidalAuth  # noqa: E402


class _FakePostResponse:
    def __init__(self, payload: dict, status: int = 200):
        self._payload = payload
        self.status = status

    async def __aenter__(self):
        return self

    async def __aexit__(self, exc_type, exc, tb):
        return False

    async def json(self):
        return self._payload


class _FakeClientSession:
    def __init__(self, payload: dict, status: int = 200):
        self._payload = payload
        self._status = status

    async def __aenter__(self):
        return self

    async def __aexit__(self, exc_type, exc, tb):
        return False

    def post(self, *args, **kwargs):
        return _FakePostResponse(self._payload, self._status)


class TestTidalAuthTokenLogging(unittest.TestCase):
    """TidalAuth(verbose=True) must never emit raw token values on stdout or stderr."""

    def test_refresh_access_token_verbose_never_prints_tokens(self):
        old_access = "DUMMY_TIDAL_OLD_ACCESS_11111111"
        old_refresh = "DUMMY_TIDAL_OLD_REFRESH_22222222"
        new_access = "DUMMY_TIDAL_ACCESS_TOKEN_12345678"
        new_refresh = "DUMMY_TIDAL_REFRESH_TOKEN_87654321"

        auth = TidalAuth(verbose=True)
        auth.save_tokens({
            "access_token": old_access,
            "refresh_token": old_refresh,
        })

        fake_response = {
            "access_token": new_access,
            "refresh_token": new_refresh,
            "expires_in": 3600,
        }

        stdout = io.StringIO()
        stderr = io.StringIO()
        with patch(
            "services.tidal_auth.aiohttp.ClientSession",
            return_value=_FakeClientSession(fake_response, status=200),
        ), redirect_stdout(stdout), redirect_stderr(stderr):
            ok, msg = asyncio.run(auth.refresh_access_token())

        self.assertTrue(ok, msg)
        combined = stdout.getvalue() + stderr.getvalue()
        for secret in (old_access, old_refresh, new_access, new_refresh):
            self.assertNotIn(secret, combined)
        self.assertIn("status=200", combined)
        self.assertIn("has_access_token=True", combined)
        self.assertIn("has_refresh_token=True", combined)

        stored = auth.get_stored_tokens()
        self.assertEqual(stored["access_token"], new_access)
        self.assertEqual(stored["refresh_token"], new_refresh)

    def test_get_auth_status_verbose_never_prints_tokens(self):
        access_token = "DUMMY_TIDAL_AUTH_ACCESS_99999999"
        refresh_token = "DUMMY_TIDAL_AUTH_REFRESH_88888888"

        auth = TidalAuth(verbose=True)

        async def fake_api_post(_url, _data, _auth=None):
            return {
                "status": 200,
                "access_token": access_token,
                "refresh_token": refresh_token,
                "expires_in": 3600,
                "user": {"userId": 42, "countryCode": "US"},
            }

        auth._api_post = fake_api_post

        stdout = io.StringIO()
        stderr = io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            status, auth_info = asyncio.run(auth._get_auth_status("device-code-123"))

        self.assertEqual(status, 0)
        self.assertEqual(auth_info["access_token"], access_token)
        self.assertEqual(auth_info["refresh_token"], refresh_token)

        combined = stdout.getvalue() + stderr.getvalue()
        self.assertNotIn(access_token, combined)
        self.assertNotIn(refresh_token, combined)
        self.assertIn("status=200", combined)
        self.assertIn("has_access_token=True", combined)
        self.assertIn("has_refresh_token=True", combined)


if __name__ == "__main__":
    unittest.main()
