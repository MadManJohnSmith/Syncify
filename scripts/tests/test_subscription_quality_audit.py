#!/usr/bin/env python3
"""Q-17: evidencia offline de suscripción y calidad en los puentes Python.

Estas pruebas caracterizan la señal de entitlement y la lista de calidades que
sí produce cada servicio; no convierten calidad de catálogo en derecho de
cuenta. Los caminos de descarga Python se retiraron en D14 (#126): la descarga
es nativa (ADR-0009).
"""

import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

try:
    import aiohttp  # noqa: F401
except ModuleNotFoundError:
    sys.modules["aiohttp"] = MagicMock()

from services.deezer_service import DeezerService  # noqa: E402
from services.qobuz_service import QobuzService  # noqa: E402
from services.service_base import ServiceCredentials  # noqa: E402


class _AsyncContext:
    def __init__(self, value):
        self.value = value

    async def __aenter__(self):
        return self.value

    async def __aexit__(self, *_exc):
        return False


class _JsonResponse:
    def __init__(self, payload, *, status=200, ok=True):
        self.payload = payload
        self.status = status
        self.ok = ok

    async def json(self):
        return self.payload

    def raise_for_status(self):
        return None


class QobuzSubscriptionAuditTests(unittest.IsolatedAsyncioTestCase):
    async def test_direct_login_captures_the_provider_credential(self):
        credential = {
            "label": "Studio",
            "lossless_streaming": True,
            "hires_streaming": False,
        }
        service = QobuzService(
            ServiceCredentials(username="owner@example.test", password="secret"),
            enable_metadata_enrichment=False,
        )
        service.session = MagicMock()
        service.session.post.return_value = _AsyncContext(_JsonResponse({
            "user_auth_token": "offline-token",
            "user": {"id": 42, "display_name": "Owner", "credential": credential},
        }))

        self.assertTrue(await service.authenticate())
        self.assertEqual(service.subscription_credential, credential)


class DeezerSubscriptionAuditTests(unittest.IsolatedAsyncioTestCase):
    async def test_user_options_are_the_only_plan_signal(self):
        cases = (
            ({}, ["MP3_128"]),
            ({"web_hq": True}, ["MP3_128", "MP3_320"]),
            ({"web_hq": True, "web_lossless": True}, ["MP3_128", "MP3_320", "FLAC"]),
        )
        for options, expected in cases:
            with self.subTest(options=options):
                service = DeezerService(ServiceCredentials(token="offline-arl"))
                service.session = MagicMock()
                service.session.post.return_value = _AsyncContext(_JsonResponse({
                    "results": {
                        "checkForm": "api-token",
                        "COUNTRY": "US",
                        "USER": {
                            "USER_ID": "42",
                            "OPTIONS": {"license_token": "license-token", **options},
                        },
                    },
                }))

                await service._api_call("deezer.getUserData")

                self.assertEqual(service.available_formats, expected)


if __name__ == "__main__":
    unittest.main()
