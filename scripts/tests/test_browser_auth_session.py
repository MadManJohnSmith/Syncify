#!/usr/bin/env python3
"""Unit tests for the shared Playwright browser auth session context manager.

Verifies persistent and ephemeral launch modes, Chrome channel fallback to
``chrome_launch_kwargs()``, anti-detection init script injection, closed-window
event tracking, guaranteed teardown order, and provider-specific wiring without
requiring a live browser.
"""

from contextlib import asynccontextmanager
import os
import stat
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services._browser_auth_session import (  # noqa: E402
    BROWSER_PROFILES_DIR_ENV,
    DEFAULT_CHROME_ARGS,
    DEFAULT_CLOSED_MESSAGE,
    DEFAULT_USER_AGENT,
    DEFAULT_VIEWPORT,
    PLAYWRIGHT_MISSING_ERROR,
    WEBDRIVER_INIT_SCRIPT,
    BrowserAuthSession,
    PlaywrightNotInstalledError,
    open_browser_auth_session,
    resolve_browser_profiles_root,
)


class _FakePage:
    def __init__(self, events):
        self._events = events
        self.init_scripts = []
        self.listeners = {}
        self.goto_calls = []
        self.reload_calls = []
        self.url = "about:blank"

    async def add_init_script(self, script):
        self._events.append("page.add_init_script")
        self.init_scripts.append(script)

    def on(self, event, callback):
        self.listeners.setdefault(event, []).append(callback)

    async def goto(self, url, **kwargs):
        self._events.append(("page.goto", url))
        self.goto_calls.append((url, kwargs))

    async def reload(self, **kwargs):
        self._events.append("page.reload")
        self.reload_calls.append(kwargs)

    async def evaluate(self, _script):
        return None


class _FakeContext:
    def __init__(self, events, *, cookies=None, close_error=None):
        self._events = events
        self._cookies = list(cookies or [])
        self._close_error = close_error
        self.listeners = {}
        self.page = _FakePage(events)
        self.pages = [self.page]

    async def new_page(self):
        self._events.append("context.new_page")
        return self.page

    def on(self, event, callback):
        self.listeners.setdefault(event, []).append(callback)

    def emit(self, event, payload=None):
        for cb in self.listeners.get(event, []):
            cb(payload)

    async def cookies(self):
        return list(self._cookies)

    async def close(self):
        self._events.append("context.close")
        if self._close_error is not None:
            raise self._close_error


class _FakeBrowser:
    def __init__(self, events, *, context_close_error=None, browser_close_error=None):
        self._events = events
        self._context_close_error = context_close_error
        self._browser_close_error = browser_close_error
        self.listeners = {}
        self.new_context_calls = []
        self.context = _FakeContext(events, close_error=context_close_error)

    async def new_context(self, **kwargs):
        self._events.append("browser.new_context")
        self.new_context_calls.append(kwargs)
        return self.context

    def on(self, event, callback):
        self.listeners.setdefault(event, []).append(callback)

    def emit(self, event, payload=None):
        for cb in self.listeners.get(event, []):
            cb(payload)

    async def close(self):
        self._events.append("browser.close")
        if self._browser_close_error is not None:
            raise self._browser_close_error


class _FakeChromium:
    def __init__(
        self,
        events,
        *,
        fail_channel_persistent=False,
        fail_channel_ephemeral=False,
        cookies=None,
        context_close_error=None,
        browser_close_error=None,
    ):
        self._events = events
        self._fail_channel_persistent = fail_channel_persistent
        self._fail_channel_ephemeral = fail_channel_ephemeral
        self.persistent_calls = []
        self.launch_calls = []
        self.context = _FakeContext(events, cookies=cookies, close_error=context_close_error)
        self.browser = _FakeBrowser(
            events,
            context_close_error=context_close_error,
            browser_close_error=browser_close_error,
        )

    async def launch_persistent_context(self, **kwargs):
        self._events.append("chromium.launch_persistent_context")
        self.persistent_calls.append(kwargs)
        if self._fail_channel_persistent and kwargs.get("channel") == "chrome":
            raise RuntimeError("Chrome channel unavailable")
        return self.context

    async def launch(self, **kwargs):
        self._events.append("chromium.launch")
        self.launch_calls.append(kwargs)
        if self._fail_channel_ephemeral and kwargs.get("channel") == "chrome":
            raise RuntimeError("Chrome channel unavailable")
        return self.browser


def _make_fake_playwright_modules(chromium):
    playwright_pkg = types.ModuleType("playwright")
    async_api_mod = types.ModuleType("playwright.async_api")

    @asynccontextmanager
    async def fake_async_playwright():
        yield types.SimpleNamespace(chromium=chromium)

    async_api_mod.async_playwright = fake_async_playwright
    playwright_pkg.async_api = async_api_mod
    return {
        "playwright": playwright_pkg,
        "playwright.async_api": async_api_mod,
    }


class BrowserAuthSessionTests(unittest.IsolatedAsyncioTestCase):
    async def test_missing_playwright_raises_with_expected_error_text(self):
        with patch.dict(sys.modules, {"playwright": None, "playwright.async_api": None}):
            with self.assertRaises(PlaywrightNotInstalledError) as ctx:
                async with open_browser_auth_session():
                    pass

        self.assertEqual(str(ctx.exception), PLAYWRIGHT_MISSING_ERROR)

    async def test_persistent_launch_primary_channel_close_event_and_teardown(self):
        events = []
        logs = []
        chromium = _FakeChromium(events)

        with patch.dict(sys.modules, _make_fake_playwright_modules(chromium)):
            async with open_browser_auth_session(
                profile_name="apple",
                use_chrome_channel_fallback=True,
                ignore_default_args=["--enable-automation"],
                init_script=None,
                log_fn=logs.append,
            ) as session:
                self.assertIsInstance(session, BrowserAuthSession)
                self.assertIsNone(session.browser)
                self.assertIs(session.context, chromium.context)
                self.assertIs(session.page, chromium.context.page)
                self.assertEqual(session.closed_message, DEFAULT_CLOSED_MESSAGE)
                self.assertFalse(session.is_closed)

                chromium.context.emit("close", chromium.context)
                self.assertTrue(session.is_closed)

        self.assertEqual(len(chromium.persistent_calls), 1)
        call = chromium.persistent_calls[0]
        self.assertEqual(call["channel"], "chrome")
        self.assertFalse(call["headless"])
        self.assertEqual(call["args"], list(DEFAULT_CHROME_ARGS))
        self.assertEqual(call["viewport"], DEFAULT_VIEWPORT)
        self.assertEqual(call["ignore_default_args"], ["--enable-automation"])
        user_data_dir = Path(call["user_data_dir"])
        self.assertEqual(user_data_dir.parts[-3:], ("syncify", "browser_profiles", "apple"))
        self.assertFalse(
            user_data_dir.resolve().is_relative_to(Path(tempfile.gettempdir()).resolve())
        )
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(user_data_dir.stat().st_mode) & 0o077, 0)
            self.assertEqual(stat.S_IMODE(user_data_dir.parent.stat().st_mode) & 0o077, 0)
        self.assertEqual(chromium.context.page.init_scripts, [])
        self.assertIn("Launching Chrome...", logs)
        self.assertEqual(events[-1], "context.close")

    async def test_persistent_launch_falls_back_to_chrome_launch_kwargs(self):
        events = []
        logs = []
        chromium = _FakeChromium(events, fail_channel_persistent=True)

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch(
                "services.browser_launcher.chrome_launch_kwargs",
                return_value={"executable_path": "/usr/bin/chromium"},
            ) as mock_kwargs,
        ):
            async with open_browser_auth_session(
                profile_name="deezer",
                use_chrome_channel_fallback=True,
                ignore_default_args=["--enable-automation"],
                init_script=WEBDRIVER_INIT_SCRIPT,
                log_fn=logs.append,
            ) as session:
                self.assertIs(session.context, chromium.context)

        mock_kwargs.assert_called_once_with()
        self.assertEqual(len(chromium.persistent_calls), 2)
        self.assertEqual(chromium.persistent_calls[0]["channel"], "chrome")
        self.assertNotIn("channel", chromium.persistent_calls[1])
        self.assertEqual(chromium.persistent_calls[1]["executable_path"], "/usr/bin/chromium")
        self.assertEqual(chromium.context.page.init_scripts, [WEBDRIVER_INIT_SCRIPT])
        self.assertTrue(any("Chrome via channel failed" in msg for msg in logs))
        self.assertEqual(events[-1], "context.close")

    async def test_ephemeral_launch_with_extra_args_init_script_disconnect_and_teardown_order(self):
        events = []
        logs = []
        chromium = _FakeChromium(events)

        with patch.dict(sys.modules, _make_fake_playwright_modules(chromium)):
            async with open_browser_auth_session(
                profile_name=None,
                use_chrome_channel_fallback=True,
                extra_args=["--no-sandbox"],
                ignore_default_args=None,
                user_agent=DEFAULT_USER_AGENT,
                init_script=WEBDRIVER_INIT_SCRIPT,
                log_fn=logs.append,
            ) as session:
                self.assertIs(session.browser, chromium.browser)
                self.assertIs(session.context, chromium.browser.context)
                self.assertIs(session.page, chromium.browser.context.page)
                self.assertFalse(session.is_closed)

                chromium.browser.emit("disconnected", chromium.browser)
                self.assertTrue(session.is_closed)

        self.assertEqual(len(chromium.launch_calls), 1)
        call = chromium.launch_calls[0]
        self.assertEqual(call["channel"], "chrome")
        self.assertFalse(call["headless"])
        self.assertEqual(call["args"], [*DEFAULT_CHROME_ARGS, "--no-sandbox"])
        self.assertNotIn("ignore_default_args", call)
        self.assertEqual(
            chromium.browser.new_context_calls,
            [{"viewport": DEFAULT_VIEWPORT, "user_agent": DEFAULT_USER_AGENT}],
        )
        self.assertEqual(chromium.browser.context.page.init_scripts, [WEBDRIVER_INIT_SCRIPT])
        self.assertEqual(events[-2:], ["context.close", "browser.close"])

    async def test_ephemeral_launch_falls_back_to_chrome_launch_kwargs(self):
        events = []
        logs = []
        chromium = _FakeChromium(events, fail_channel_ephemeral=True)

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch(
                "services.browser_launcher.chrome_launch_kwargs",
                return_value={"executable_path": "/usr/bin/brave-browser"},
            ) as mock_kwargs,
        ):
            async with open_browser_auth_session(
                profile_name=None,
                use_chrome_channel_fallback=True,
                extra_args=["--no-sandbox"],
                log_fn=logs.append,
            ):
                pass

        mock_kwargs.assert_called_once_with()
        self.assertEqual(len(chromium.launch_calls), 2)
        self.assertEqual(chromium.launch_calls[0]["channel"], "chrome")
        self.assertNotIn("channel", chromium.launch_calls[1])
        self.assertEqual(chromium.launch_calls[1]["executable_path"], "/usr/bin/brave-browser")
        self.assertTrue(any("Chrome channel failed" in msg for msg in logs))
        self.assertEqual(events[-2:], ["context.close", "browser.close"])

    async def test_ephemeral_launch_skips_chrome_channel_when_fallback_disabled(self):
        events = []
        chromium = _FakeChromium(events)
        custom_script = "window.__stealth = true;"
        custom_message = "Custom close message."

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch(
                "services.browser_launcher.chrome_launch_kwargs",
                return_value={"executable_path": "/usr/bin/google-chrome"},
            ) as mock_kwargs,
        ):
            async with open_browser_auth_session(
                profile_name=None,
                use_chrome_channel_fallback=False,
                ignore_default_args=["--enable-automation"],
                user_agent=DEFAULT_USER_AGENT,
                init_script=custom_script,
                closed_message=custom_message,
            ) as session:
                self.assertEqual(session.closed_message, custom_message)

        mock_kwargs.assert_called_once_with()
        self.assertEqual(len(chromium.launch_calls), 1)
        call = chromium.launch_calls[0]
        self.assertNotIn("channel", call)
        self.assertEqual(call["executable_path"], "/usr/bin/google-chrome")
        self.assertEqual(call["ignore_default_args"], ["--enable-automation"])
        self.assertEqual(call["args"], list(DEFAULT_CHROME_ARGS))
        self.assertEqual(chromium.browser.context.page.init_scripts, [custom_script])

    async def test_teardown_runs_on_early_return_and_tolerates_already_closed_errors(self):
        events = []
        chromium = _FakeChromium(
            events,
            context_close_error=RuntimeError("context already closed"),
            browser_close_error=RuntimeError("browser already closed"),
        )

        async def _early_return():
            async with open_browser_auth_session(profile_name=None) as session:
                chromium.browser.emit("disconnected", chromium.browser)
                if session.is_closed:
                    return False, session.closed_message
            return True, "unexpected"

        with patch.dict(sys.modules, _make_fake_playwright_modules(chromium)):
            result = await _early_return()

        self.assertEqual(result, (False, DEFAULT_CLOSED_MESSAGE))
        self.assertEqual(events[-2:], ["context.close", "browser.close"])

    async def test_teardown_runs_on_exception_inside_context_block(self):
        events = []
        chromium = _FakeChromium(events)

        with patch.dict(sys.modules, _make_fake_playwright_modules(chromium)):
            with self.assertRaisesRegex(RuntimeError, "boom"):
                async with open_browser_auth_session(profile_name=None):
                    raise RuntimeError("boom")

        self.assertEqual(events[-2:], ["context.close", "browser.close"])

    @unittest.skipIf(os.name != "posix", "POSIX directory mode checks require POSIX")
    async def test_persistent_profile_enforces_0700_permissions_under_permissive_umask(self):
        events = []
        chromium = _FakeChromium(events)
        old_umask = os.umask(0o022)
        try:
            with tempfile.TemporaryDirectory() as tmp:
                profiles_root = Path(tmp) / "profiles"
                # Pre-create loose 0o755 parent and profile dirs to ensure tightening works too.
                profiles_root.mkdir(mode=0o755)
                os.chmod(profiles_root, 0o755)
                existing_profile = profiles_root / "apple"
                existing_profile.mkdir(mode=0o755)
                os.chmod(existing_profile, 0o755)

                with (
                    patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(profiles_root)}),
                    patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
                ):
                    async with open_browser_auth_session(profile_name="apple"):
                        pass
                    async with open_browser_auth_session(profile_name="deezer"):
                        pass

                for profile_name in ("apple", "deezer"):
                    profile_dir = profiles_root / profile_name
                    self.assertEqual(stat.S_IMODE(profile_dir.stat().st_mode), 0o700)
                    self.assertEqual(stat.S_IMODE(profile_dir.parent.stat().st_mode), 0o700)
        finally:
            os.umask(old_umask)

    @unittest.skipIf(os.name != "posix", "POSIX symlink checks require POSIX")
    async def test_persistent_profile_rejects_symlink_at_profile_or_parent_dir(self):
        events = []
        chromium = _FakeChromium(events)

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            target_dir = tmp_path / "attacker_target"
            target_dir.mkdir(mode=0o755)

            # Case 1: pre-existing symlink at the profile directory itself.
            profiles_root = tmp_path / "profiles"
            profiles_root.mkdir(mode=0o700)
            symlink_profile = profiles_root / "apple"
            os.symlink(target_dir, symlink_profile)

            with (
                patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(profiles_root)}),
                patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            ):
                with self.assertRaises(PermissionError):
                    async with open_browser_auth_session(profile_name="apple"):
                        pass

            # Case 2: pre-existing symlink at the profiles root directory.
            symlink_root = tmp_path / "profiles_link"
            os.symlink(target_dir, symlink_root)

            with (
                patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(symlink_root)}),
                patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            ):
                with self.assertRaises(PermissionError):
                    async with open_browser_auth_session(profile_name="apple"):
                        pass

        self.assertEqual(chromium.persistent_calls, [])

    async def test_persistent_profile_rejects_non_directory_path(self):
        events = []
        chromium = _FakeChromium(events)

        with tempfile.TemporaryDirectory() as tmp:
            profiles_root = Path(tmp) / "profiles"
            profiles_root.mkdir(mode=0o700)
            (profiles_root / "apple").write_text("not a dir", encoding="utf-8")

            with (
                patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(profiles_root)}),
                patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            ):
                with self.assertRaises(NotADirectoryError):
                    async with open_browser_auth_session(profile_name="apple"):
                        pass

        self.assertEqual(chromium.persistent_calls, [])

    @unittest.skipIf(os.name != "posix", "POSIX ownership checks require geteuid")
    async def test_persistent_profile_rejects_foreign_owner_on_posix(self):
        events = []
        chromium = _FakeChromium(events)

        with tempfile.TemporaryDirectory() as tmp:
            profiles_root = Path(tmp) / "profiles"
            profiles_root.mkdir(mode=0o700)
            foreign_uid = os.geteuid() + 1
            fake_stat = types.SimpleNamespace(
                st_mode=stat.S_IFDIR | 0o700,
                st_uid=foreign_uid,
            )

            with (
                patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(profiles_root)}),
                patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
                patch("services._browser_auth_session.os.lstat", return_value=fake_stat),
            ):
                with self.assertRaises(PermissionError):
                    async with open_browser_auth_session(profile_name="apple"):
                        pass

        self.assertEqual(chromium.persistent_calls, [])

    async def test_persistent_profile_rejects_invalid_profile_names(self):
        events = []
        chromium = _FakeChromium(events)
        invalid_names = [
            "",
            ".",
            "..",
            "../escape",
            "apple/sub",
            "apple\\sub",
            "apple\n",
            "apple profile",
            "apple.music",
        ]

        with tempfile.TemporaryDirectory() as tmp:
            with (
                patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: tmp}),
                patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            ):
                for bad_name in invalid_names:
                    with self.subTest(profile_name=bad_name):
                        with self.assertRaises(ValueError):
                            async with open_browser_auth_session(profile_name=bad_name):
                                pass

        self.assertEqual(chromium.persistent_calls, [])

    def test_profile_root_resolution_per_platform_and_env_override(self):
        base_abs = Path(tempfile.gettempdir()).resolve()
        fake_home = base_abs / "fake_home"
        fake_xdg = base_abs / "xdg_cache"
        fake_localappdata = base_abs / "localappdata"
        fake_override = base_abs / "custom_profiles"

        with patch.dict(os.environ, {BROWSER_PROFILES_DIR_ENV: str(fake_override)}, clear=True):
            self.assertEqual(resolve_browser_profiles_root(), fake_override)

        with (
            patch("services._browser_auth_session.sys.platform", "linux"),
            patch("services._browser_auth_session.Path.home", return_value=fake_home),
            patch.dict(os.environ, {"XDG_CACHE_HOME": str(fake_xdg)}, clear=True),
        ):
            self.assertEqual(
                resolve_browser_profiles_root(),
                fake_xdg / "syncify" / "browser_profiles",
            )

        with (
            patch("services._browser_auth_session.sys.platform", "linux"),
            patch("services._browser_auth_session.Path.home", return_value=fake_home),
            patch.dict(os.environ, {"XDG_CACHE_HOME": "relative/cache"}, clear=True),
        ):
            self.assertEqual(
                resolve_browser_profiles_root(),
                fake_home / ".cache" / "syncify" / "browser_profiles",
            )

        with (
            patch("services._browser_auth_session.sys.platform", "darwin"),
            patch("services._browser_auth_session.Path.home", return_value=fake_home),
            patch.dict(os.environ, {}, clear=True),
        ):
            self.assertEqual(
                resolve_browser_profiles_root(),
                fake_home / "Library" / "Caches" / "syncify" / "browser_profiles",
            )

        with (
            patch("services._browser_auth_session.sys.platform", "win32"),
            patch("services._browser_auth_session.Path.home", return_value=fake_home),
            patch.dict(os.environ, {"LOCALAPPDATA": str(fake_localappdata)}, clear=True),
        ):
            self.assertEqual(
                resolve_browser_profiles_root(),
                fake_localappdata / "syncify" / "browser_profiles",
            )

        with (
            patch("services._browser_auth_session.sys.platform", "win32"),
            patch("services._browser_auth_session.Path.home", return_value=fake_home),
            patch.dict(os.environ, {}, clear=True),
        ):
            self.assertEqual(
                resolve_browser_profiles_root(),
                fake_home / "AppData" / "Local" / "syncify" / "browser_profiles",
            )


class ProviderSessionWiringTests(unittest.IsolatedAsyncioTestCase):
    async def test_deezer_wiring_and_missing_playwright(self):
        from services.deezer_auth import DeezerAuth

        auth = DeezerAuth(verbose=False)
        with patch.dict(sys.modules, {"playwright": None, "playwright.async_api": None}):
            ok, msg = await auth.login_with_browser(timeout_seconds=1)
        self.assertEqual((ok, msg), (False, PLAYWRIGHT_MISSING_ERROR))

        recorded = {}
        events = []
        chromium = _FakeChromium(events)

        @asynccontextmanager
        async def spy_session(**kwargs):
            recorded.update(kwargs)
            async with open_browser_auth_session(**kwargs) as session:
                chromium.context.emit("close", chromium.context)
                yield session

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch("services.deezer_auth.open_browser_auth_session", side_effect=spy_session),
        ):
            ok, msg = await auth.login_with_browser(timeout_seconds=5)

        self.assertEqual((ok, msg), (False, DEFAULT_CLOSED_MESSAGE))
        self.assertEqual(recorded["profile_name"], "deezer")
        self.assertTrue(recorded["use_chrome_channel_fallback"])
        self.assertEqual(recorded["ignore_default_args"], ["--enable-automation"])
        self.assertEqual(recorded["init_script"], WEBDRIVER_INIT_SCRIPT)
        self.assertEqual(recorded["closed_message"], DEFAULT_CLOSED_MESSAGE)

    async def test_qobuz_wiring_and_missing_playwright(self):
        from services.qobuz_auth import QobuzAuth

        auth = QobuzAuth(verbose=False)
        with patch.dict(sys.modules, {"playwright": None, "playwright.async_api": None}):
            ok, msg = await auth.login_with_browser(timeout_seconds=1)
        self.assertEqual((ok, msg), (False, PLAYWRIGHT_MISSING_ERROR))

        recorded = {}
        events = []
        chromium = _FakeChromium(events)

        @asynccontextmanager
        async def spy_session(**kwargs):
            recorded.update(kwargs)
            async with open_browser_auth_session(**kwargs) as session:
                chromium.browser.emit("disconnected", chromium.browser)
                yield session

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch("services.qobuz_auth.open_browser_auth_session", side_effect=spy_session),
            patch("services.qobuz_auth.asyncio.sleep", return_value=None),
        ):
            ok, msg = await auth.login_with_browser(timeout_seconds=5)

        self.assertEqual((ok, msg), (False, DEFAULT_CLOSED_MESSAGE))
        self.assertIsNone(recorded["profile_name"])
        self.assertTrue(recorded["use_chrome_channel_fallback"])
        self.assertEqual(recorded["extra_args"], ["--no-sandbox"])
        self.assertIsNone(recorded["ignore_default_args"])
        self.assertEqual(recorded["user_agent"], DEFAULT_USER_AGENT)
        self.assertEqual(recorded["init_script"], WEBDRIVER_INIT_SCRIPT)
        self.assertEqual(recorded["closed_message"], DEFAULT_CLOSED_MESSAGE)

    async def test_soundcloud_wiring_and_custom_closed_message(self):
        from services.soundcloud_auth import SoundCloudAuth, _SOUNDCLOUD_CLOSED_MESSAGE, _SOUNDCLOUD_INIT_SCRIPT

        auth = SoundCloudAuth(verbose=False)
        with patch.dict(sys.modules, {"playwright": None, "playwright.async_api": None}):
            ok, msg = await auth.login_with_browser(timeout_seconds=1)
        self.assertEqual((ok, msg), (False, PLAYWRIGHT_MISSING_ERROR))

        recorded = {}
        events = []
        chromium = _FakeChromium(events)

        @asynccontextmanager
        async def spy_session(**kwargs):
            recorded.update(kwargs)
            async with open_browser_auth_session(**kwargs) as session:
                chromium.browser.emit("disconnected", chromium.browser)
                yield session

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch(
                "services.browser_launcher.chrome_launch_kwargs",
                return_value={"executable_path": "/usr/bin/chrome"},
            ),
            patch("services.soundcloud_auth.open_browser_auth_session", side_effect=spy_session),
        ):
            ok, msg = await auth.login_with_browser(timeout_seconds=5)

        self.assertEqual((ok, msg), (False, _SOUNDCLOUD_CLOSED_MESSAGE))
        self.assertIsNone(recorded["profile_name"])
        self.assertFalse(recorded["use_chrome_channel_fallback"])
        self.assertEqual(recorded["ignore_default_args"], ["--enable-automation"])
        self.assertEqual(recorded["user_agent"], DEFAULT_USER_AGENT)
        self.assertEqual(recorded["init_script"], _SOUNDCLOUD_INIT_SCRIPT)
        self.assertEqual(recorded["closed_message"], _SOUNDCLOUD_CLOSED_MESSAGE)

    async def test_apple_music_reloads_before_context_close(self):
        # Allow running even in minimal environments without `requests` installed.
        stub_requests = types.ModuleType("requests")
        with patch.dict(sys.modules, {"requests": sys.modules.get("requests", stub_requests)}):
            from services.apple_music_auth import AppleMusicAuth

        auth = AppleMusicAuth(verbose=False)
        events = []
        chromium = _FakeChromium(
            events,
            cookies=[{"name": "media-user-token", "value": "test-media-token"}],
        )

        # Simulate developer token arriving during reload so the post-reload wait exits immediately.
        orig_reload = chromium.context.page.reload

        async def _reload_emitting_dev_token(**kwargs):
            await orig_reload(**kwargs)
            fake_req = types.SimpleNamespace(
                headers={"authorization": "Bearer eyJfakeDevToken"}
            )
            for cb in chromium.context.page.listeners.get("request", []):
                await cb(fake_req)

        chromium.context.page.reload = _reload_emitting_dev_token

        recorded = {}

        @asynccontextmanager
        async def spy_session(**kwargs):
            recorded.update(kwargs)
            async with open_browser_auth_session(**kwargs) as session:
                yield session

        with (
            patch.dict(sys.modules, _make_fake_playwright_modules(chromium)),
            patch("services.apple_music_auth.open_browser_auth_session", side_effect=spy_session),
            patch.object(auth, "validate_token", return_value=(True, "us")),
            patch.object(auth, "save_token", return_value=True),
        ):
            ok, token = await auth.login_with_browser(timeout_seconds=5)

        self.assertTrue(ok)
        self.assertEqual(token, "test-media-token")
        self.assertEqual(auth._access_token, "eyJfakeDevToken")
        self.assertEqual(recorded["profile_name"], "apple")
        self.assertTrue(recorded["use_chrome_channel_fallback"])
        self.assertEqual(recorded["ignore_default_args"], ["--enable-automation"])
        self.assertIsNone(recorded["init_script"])
        self.assertEqual(recorded["closed_message"], DEFAULT_CLOSED_MESSAGE)
        self.assertIn("page.reload", events)
        self.assertIn("context.close", events)
        self.assertLess(events.index("page.reload"), events.index("context.close"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
