#!/usr/bin/env python3
"""R2: el login de Tidal tiene que abrir el navegador, y si no, decirlo.

`login_with_device_code` ignoraba el valor de retorno de `webbrowser.open()`.
Esa función devuelve False —sin excepción— cuando no encuentra `BROWSER` ni
`xdg-open`, así que el fallo se traducía en 120 s de silencio y un timeout
genérico de Rust (R2, auditoría 37). Aquí se fija el contrato roto:

1. Se comprueba si el navegador se abrió de verdad; si no, el flujo lo dice y
   devuelve la URL de verificación en vez de quedarse sondeando en silencio.
2. La URL de verificación viaja en la respuesta del puente (éxito y fallo), que
   es el único canal por el que el usuario puede terminar la conexión a mano.
3. `open_in_system_browser` degrada por plataforma cuando `webbrowser` falla.
"""

import asyncio
import io
import sys
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import AsyncMock, MagicMock, patch

try:
    import aiohttp  # noqa: F401
except ImportError:
    # El device code flow sólo necesita aiohttp para hablar con auth.tidal.com;
    # estas pruebas sustituyen la sesión, así que un stub basta.
    sys.modules["aiohttp"] = MagicMock()

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import auth_bridge
from services.bridge_protocol import FailureEnvelope  # noqa: E402
from services import browser_launcher  # noqa: E402
from services.tidal_auth import TidalAuth  # noqa: E402

VERIFICATION_URL = "https://link.tidal.com/ABC123"
DEVICE_CODE = "device-code-abc123"


class _FakeSession:
    """Sesión aiohttp mínima: `close()` es lo único que el flujo necesita."""

    def __init__(self):
        self.closed = False

    async def close(self):
        self.closed = True


class TidalLoginBrowserTests(unittest.TestCase):
    """R2: el device code flow tiene que abrir el navegador o declararlo."""

    def _auth_with_device_code(self):
        auth = TidalAuth(verbose=False)

        async def fake_device_code():
            return DEVICE_CODE, VERIFICATION_URL

        auth._get_device_code = fake_device_code
        return auth

    def _run_login(self, auth, open_result, opener_side_effect=None):
        # `login_with_device_code` abre su propia ClientSession, así que el
        # doble de aiohttp debe devolver la falsa para que `close()` sea
        # esperable.
        with (
            patch(
                "services.tidal_auth.aiohttp.ClientSession",
                return_value=_FakeSession(),
            ),
            patch("services.tidal_auth.asyncio.sleep", AsyncMock()),
            patch.object(
                browser_launcher,
                "open_in_system_browser",
                side_effect=opener_side_effect,
                return_value=open_result,
            ),
        ):
            stderr = io.StringIO()
            with redirect_stderr(stderr):
                success, message, device_info = asyncio.run(
                    auth.login_with_device_code(timeout_seconds=4)
                )
        return success, message, device_info, stderr.getvalue()

    def test_browser_opened_keeps_polling(self):
        """Con el navegador abierto se sondea; sin él, se devuelve la URL y no se espera.

        En ambos casos la URL de verificación queda en stderr: se anuncia antes de
        intentar abrir el navegador, así que sobrevive a cualquier desenlace.
        """
        for opened in (True, False):
            with self.subTest(opened=opened):
                auth = self._auth_with_device_code()
                polled = []

                async def status(device_code):
                    # 2 = pending: el usuario todavía no confirmó en el navegador.
                    await asyncio.sleep(0)
                    polled.append(device_code)
                    return 2, {}

                auth._get_auth_status = status

                success, message, device_info, stderr = self._run_login(auth, opened)

                self.assertFalse(success, "sin confirmación del usuario el flujo no puede tener éxito")
                self.assertEqual(device_info["verification_url"], VERIFICATION_URL)
                self.assertIn(VERIFICATION_URL, stderr, "la URL debe quedar en stderr aunque el flujo no termine aquí")
                if opened:
                    self.assertNotEqual(polled, [], "con pestaña abierta se sigue sondeando")
                else:
                    self.assertIn(VERIFICATION_URL, message, "el error debe decir qué URL abrir")
                    self.assertEqual(polled, [], "sin pestaña abierta no hay nada que sondear")

    def test_browser_exception_is_surfaced_not_swallowed(self):
        """Una excepción al abrir el navegador tampoco puede volverse silencio."""
        auth = self._auth_with_device_code()

        success, message, device_info, _stderr = self._run_login(
            auth, False, opener_side_effect=RuntimeError("no hay navegador")
        )

        self.assertFalse(success)
        self.assertIn(VERIFICATION_URL, message)
        self.assertEqual(device_info["verification_url"], VERIFICATION_URL)

    def test_get_device_code_accepts_valid_tidal_urls_and_normalizes_bare_path(self):
        cases = [
            ("https://link.tidal.com/ABC123", "https://link.tidal.com/ABC123"),
            ("https://tidal.com/ABC123", "https://tidal.com/ABC123"),
            ("https://LINK.TIDAL.COM./ABC123", "https://LINK.TIDAL.COM./ABC123"),
            ("link.tidal.com/ABC123", "https://link.tidal.com/ABC123"),
        ]
        for raw_url, expected_url in cases:
            with self.subTest(raw_url=raw_url):
                auth = TidalAuth(verbose=False)

                async def fake_api_post(_url, _data, auth=None):
                    return {
                        "status": 200,
                        "deviceCode": DEVICE_CODE,
                        "verificationUriComplete": raw_url,
                    }

                auth._api_post = fake_api_post
                device_code, verification_url = asyncio.run(auth._get_device_code())
                self.assertEqual(device_code, DEVICE_CODE)
                self.assertEqual(verification_url, expected_url)

    def test_get_device_code_rejects_untrusted_or_non_https_urls(self):
        bad_urls = [
            "https://example.invalid/inert-check",
            "http://link.tidal.com/ABC123",
            "http-custom:inert-marker",
            "file:///tmp/test",
            "javascript:alert(1)//link.tidal.com",
            "https://user:pass@link.tidal.com/ABC123",
            "https://@link.tidal.com/ABC123",
            "https://evil-tidal.com/ABC123",
            "https://tidal.com.evil.com/ABC123",
            "https://evil.com\\link.tidal.com/ABC123",
            "example.invalid/ABC123",
            "",
        ]
        for bad_url in bad_urls:
            with self.subTest(bad_url=bad_url):
                auth = TidalAuth(verbose=False)

                async def fake_api_post(_url, _data, auth=None):
                    return {
                        "status": 200,
                        "deviceCode": DEVICE_CODE,
                        "verificationUriComplete": bad_url,
                    }

                auth._api_post = fake_api_post
                with self.assertRaises(ValueError):
                    asyncio.run(auth._get_device_code())

    def test_login_with_device_code_rejects_bad_urls_before_opening_browser(self):
        bad_urls = [
            "https://example.invalid/inert-check",
            "http://link.tidal.com/ABC123",
            "http-custom:inert-marker",
        ]
        for bad_url in bad_urls:
            with self.subTest(bad_url=bad_url):
                auth = TidalAuth(verbose=False)

                async def fake_device_code():
                    return DEVICE_CODE, bad_url

                auth._get_device_code = fake_device_code
                session = _FakeSession()
                with patch(
                    "services.tidal_auth.aiohttp.ClientSession",
                    return_value=session,
                ), patch.object(
                    browser_launcher,
                    "open_in_system_browser",
                ) as mock_open, patch("webbrowser.open") as mock_webbrowser:
                    stderr = io.StringIO()
                    with redirect_stderr(stderr):
                        success, message, device_info = asyncio.run(
                            auth.login_with_device_code(timeout_seconds=4)
                        )

                self.assertFalse(success)
                self.assertIn("Invalid Tidal verification URL", message)
                self.assertEqual(device_info, {})
                self.assertTrue(session.closed)
                mock_open.assert_not_called()
                mock_webbrowser.assert_not_called()
                self.assertNotIn(bad_url, stderr.getvalue())


class OpenInSystemBrowserTests(unittest.TestCase):
    """El lanzador comprueba el resultado en vez de asumirlo."""

    def test_falls_back_to_platform_opener_when_webbrowser_returns_false(self):
        completed = type("Completed", (), {"returncode": 0})()

        def fake_run(argv, **kwargs):
            self.assertEqual(argv[-1], "https://example.test")
            return completed

        with patch("webbrowser.open", return_value=False), patch.object(
            browser_launcher.shutil, "which", side_effect=lambda name: f"/usr/bin/{name}"
        ), patch.object(browser_launcher.subprocess, "run", fake_run):
            self.assertTrue(browser_launcher.open_in_system_browser("https://example.test"))

    def test_rejects_non_https_and_hostless_urls_without_launching_anything(self):
        bad_urls = [
            "http-custom:inert-marker",
            "file:///tmp/test",
            "http://link.tidal.com/ABC123",
            "javascript:alert(1)",
            "https:///only-path",
            "",
        ]
        for bad_url in bad_urls:
            with self.subTest(bad_url=bad_url):
                with patch("webbrowser.open") as mock_webbrowser, patch.object(
                    browser_launcher.subprocess, "run"
                ) as mock_run:
                    self.assertFalse(browser_launcher.open_in_system_browser(bad_url))
                    mock_webbrowser.assert_not_called()
                    mock_run.assert_not_called()

class TidalBridgeReportsVerificationUrlTests(unittest.TestCase):
    """auth_bridge.py debe devolver la URL aunque el login no se complete."""

    def _capture_response(self, tidal_login_result):
        with patch(
            "services.tidal_auth.tidal_login", return_value=tidal_login_result
        ), patch("services.tidal_auth.TidalAuth.get_stored_tokens", return_value=None):
            result = auth_bridge.handle_tidal("login")
        if isinstance(result, FailureEnvelope):
            return dict(result), 1
        return {"success": True, "data": result}, 0

    def test_failed_login_still_returns_verification_url(self):
        failure_messages = [
            f"No se pudo abrir el navegador automáticamente. Abre esta URL: {VERIFICATION_URL}",
            f"Could not open the browser automatically. Open this URL to connect Tidal: {VERIFICATION_URL}",
        ]
        for message in failure_messages:
            with self.subTest(message=message):
                result = {
                    "status": "error",
                    "message": message,
                    "device_info": {"verification_url": VERIFICATION_URL},
                    "tokens": None,
                }

                payload, code = self._capture_response(result)

                self.assertEqual(code, 1)
                self.assertFalse(payload["success"])
                self.assertEqual(payload["data"]["verification_url"], VERIFICATION_URL)
                self.assertIn(VERIFICATION_URL, payload["error"])

if __name__ == "__main__":
    unittest.main()
