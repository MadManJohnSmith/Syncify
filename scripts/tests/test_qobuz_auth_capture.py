#!/usr/bin/env python3
"""S195(b): unit tests for the Qobuz connect-path token-capture navigation policy.

Reproduces (offline, simulated payloads) the owner-reported login loop:
credentials submitted -> post-login redirect starts -> auxiliary navigation
cancels the load -> bounce back to /login -> repeat.

Run with:
    python3 -m unittest scripts/tests/test_qobuz_auth_capture.py
    # or
    cd scripts && python -m pytest tests/test_qobuz_auth_capture.py -v
"""

import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).parent.parent
sys.path.insert(0, str(SCRIPTS_DIR))

from services.qobuz_auth import (  # noqa: E402
    cookie_names,
    should_attempt_token_capture_navigation,
)

MIN_STREAK = 2


class TestQobuzAuthCapture(unittest.TestCase):
    def test_policy_blocks_navigation_on_first_logged_in_observation(self):
        """The old code navigated on streak==1, cancelling Qobuz's post-login redirect."""
        self.assertFalse(
            should_attempt_token_capture_navigation(
                is_logged_in_page=True,
                has_viable_token=False,
                logged_in_streak=1,
                cooldown_polls_left=0,
                min_streak=MIN_STREAK,
            )
        )

    def test_policy_navigates_only_after_redirect_chain_settles(self):
        self.assertTrue(
            should_attempt_token_capture_navigation(
                is_logged_in_page=True,
                has_viable_token=False,
                logged_in_streak=2,
                cooldown_polls_left=0,
                min_streak=MIN_STREAK,
            )
        )


class QobuzCookieLogHygieneTests(unittest.TestCase):
    """Auditoría 66: el log de autenticación no puede llevar valores de cookie.

    `auth_token` y `uid` son credenciales reutilizables de sesión, y la
    redacción de Rust (`redact_auth_payload`) sólo cubre claves JSON, así que un
    valor —ni truncado a 50 caracteres— acababa en los logs del usuario.
    """

    SESSION_COOKIES = {
        "auth_token": "a" * 64,
        "uid": "1234567",
        "qobuz_user_token": "b" * 80,
        "sid": "c" * 40,
    }

    def test_no_cookie_value_can_appear_in_the_result(self):
        rendered = str(cookie_names(self.SESSION_COOKIES))
        for value in self.SESSION_COOKIES.values():
            self.assertNotIn(value, rendered)


if __name__ == "__main__":
    unittest.main()
