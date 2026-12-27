"""Shared async context manager for Playwright-based provider auth sessions.

Centralizes browser launch fallbacks (Chrome channel -> system browser via
``browser_launcher.chrome_launch_kwargs()``), anti-detection flags and init
scripts, closed-window event tracking, and guaranteed resource teardown for
all Playwright-based login flows.
"""

from contextlib import asynccontextmanager
from dataclasses import dataclass, field
from pathlib import Path
import tempfile
from typing import Any, AsyncIterator, Callable, Dict, Optional, Sequence

from services import browser_launcher

PLAYWRIGHT_MISSING_ERROR = (
    "Playwright not installed. Run: pip install playwright && python -m playwright install chromium"
)

DEFAULT_CLOSED_MESSAGE = (
    "You closed the browser window before completing sign-in — please try connecting again."
)

DEFAULT_VIEWPORT: Dict[str, int] = {"width": 1280, "height": 800}

DEFAULT_CHROME_ARGS = (
    "--disable-blink-features=AutomationControlled",
    "--disable-infobars",
)

DEFAULT_USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"
)

WEBDRIVER_INIT_SCRIPT = """
                Object.defineProperty(navigator, 'webdriver', {get: () => undefined});
            """


class PlaywrightNotInstalledError(ImportError):
    """Raised when ``playwright.async_api`` is unavailable at runtime."""


@dataclass
class BrowserAuthSession:
    """Lightweight handle for an active Playwright auth browser session."""

    browser: Any
    context: Any
    page: Any
    closed_message: str = DEFAULT_CLOSED_MESSAGE
    _closed: bool = field(default=False, init=False, repr=False)

    @property
    def is_closed(self) -> bool:
        """Return True once the context ``close`` or browser ``disconnected`` event fires."""
        return self._closed

    def _mark_closed(self, *_args: Any) -> None:
        self._closed = True


def _emit_log(log_fn: Optional[Callable[[str], None]], message: str) -> None:
    if log_fn is not None:
        log_fn(message)


@asynccontextmanager
async def open_browser_auth_session(
    *,
    profile_name: Optional[str] = None,
    use_chrome_channel_fallback: bool = True,
    extra_args: Optional[Sequence[str]] = None,
    ignore_default_args: Optional[Sequence[str]] = None,
    user_agent: Optional[str] = None,
    init_script: Optional[str] = None,
    log_fn: Optional[Callable[[str], None]] = None,
    closed_message: str = DEFAULT_CLOSED_MESSAGE,
    viewport: Optional[Dict[str, int]] = None,
) -> AsyncIterator[BrowserAuthSession]:
    """Launch a Playwright browser session for provider login and ensure teardown.

    When ``profile_name`` is provided, launches a persistent context under
    ``<tempdir>/syncify_browser_profiles/<profile_name>`` and tracks window
    closure via ``context.on("close", ...)``.

    When ``profile_name`` is ``None``, launches an ephemeral browser + context
    and tracks window closure via ``browser.on("disconnected", ...)``.
    """
    try:
        from playwright.async_api import async_playwright
    except ImportError as exc:
        raise PlaywrightNotInstalledError(PLAYWRIGHT_MISSING_ERROR) from exc

    args = list(DEFAULT_CHROME_ARGS)
    if extra_args:
        args.extend(extra_args)

    effective_viewport = dict(viewport) if viewport is not None else dict(DEFAULT_VIEWPORT)

    async with async_playwright() as p:
        browser: Any = None
        context: Any = None
        try:
            if profile_name is not None:
                profile_dir = (
                    Path(tempfile.gettempdir()) / "syncify_browser_profiles" / profile_name
                )
                profile_dir.mkdir(parents=True, exist_ok=True)
                user_data_dir = str(profile_dir)

                launch_kwargs: Dict[str, Any] = {
                    "user_data_dir": user_data_dir,
                    "headless": False,
                    "args": args,
                    "viewport": effective_viewport,
                }
                if ignore_default_args is not None:
                    launch_kwargs["ignore_default_args"] = list(ignore_default_args)
                if user_agent is not None:
                    launch_kwargs["user_agent"] = user_agent

                _emit_log(log_fn, "Launching Chrome...")
                if use_chrome_channel_fallback:
                    try:
                        context = await p.chromium.launch_persistent_context(
                            channel="chrome",
                            **launch_kwargs,
                        )
                    except Exception as exc:
                        # System browser fallback: never use Playwright's managed Chromium.
                        _emit_log(
                            log_fn,
                            f"Chrome via channel failed ({exc}); using system browser",
                        )
                        context = await p.chromium.launch_persistent_context(
                            **browser_launcher.chrome_launch_kwargs(),
                            **launch_kwargs,
                        )
                else:
                    context = await p.chromium.launch_persistent_context(
                        **browser_launcher.chrome_launch_kwargs(),
                        **launch_kwargs,
                    )
            else:
                launch_kwargs = {
                    "headless": False,
                    "args": args,
                }
                if ignore_default_args is not None:
                    launch_kwargs["ignore_default_args"] = list(ignore_default_args)

                _emit_log(log_fn, "Launching browser...")
                if use_chrome_channel_fallback:
                    try:
                        browser = await p.chromium.launch(
                            channel="chrome",
                            **launch_kwargs,
                        )
                    except Exception as exc:
                        _emit_log(
                            log_fn,
                            f"Chrome channel failed ({exc}); using system browser",
                        )
                        browser = await p.chromium.launch(
                            **browser_launcher.chrome_launch_kwargs(),
                            **launch_kwargs,
                        )
                else:
                    browser = await p.chromium.launch(
                        **browser_launcher.chrome_launch_kwargs(),
                        **launch_kwargs,
                    )

                context_kwargs: Dict[str, Any] = {"viewport": effective_viewport}
                if user_agent is not None:
                    context_kwargs["user_agent"] = user_agent
                context = await browser.new_context(**context_kwargs)

            page = await context.new_page()

            if init_script:
                await page.add_init_script(init_script)

            session = BrowserAuthSession(
                browser=browser,
                context=context,
                page=page,
                closed_message=closed_message,
            )
            if browser is None:
                context.on("close", session._mark_closed)
            else:
                browser.on("disconnected", session._mark_closed)

            yield session
        finally:
            if context is not None:
                try:
                    await context.close()
                except Exception:
                    pass
            if browser is not None:
                try:
                    await browser.close()
                except Exception:
                    pass
