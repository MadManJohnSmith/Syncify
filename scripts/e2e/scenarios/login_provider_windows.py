"""#763/#764: lo que la app controla del webview de login, sobre el motor real.

SoundCloud no recibe ningún script nuestro y anuncia un user agent coherente
con WebKit; la ventana de Apple Music permite la emergente de autorización de
MusicKit (con `window.opener`) y niega las de otros dominios. Sin red.
"""

import time

from e2e.client import App, StepFailure

TAGS = {"smoke"}
PLATFORMS = {"linux"}  # user agent y emergentes de WebKitGTK


def _windows(app):
    return app.bridge.call("windows")


def _wait(check, what, timeout=15.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(0.2)
    raise StepFailure(f"tiempo agotado esperando {what}")


def _start(app, service):
    started = app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('start_account_login', "
        f"{{ service: '{service}' }})"
    )
    label = f"login-{started['profile_key'][:12]}"
    _wait(
        lambda: any(w["label"] == label for w in _windows(app)),
        f"la ventana de {service}",
    )
    page = App(app.bridge, app.artifacts, window=label)
    # La página (sin red: la de error) tiene que haber terminado de cargar.
    page.wait_for(
        "return document.readyState === 'complete'",
        timeout=10.0,
        what=f"carga de la ventana de {service}",
    )
    return started["profile_key"], label, page


def _cancel(app, profile_key, label):
    app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('cancel_account_login', "
        f"{{ profileKey: '{profile_key}' }})"
    )
    _wait(
        lambda: not any(w["label"].startswith(label) for w in _windows(app)),
        "que la ventana y sus emergentes se cierren",
    )


def run(session, app):
    key, label, page = _start(app, "soundcloud")
    seen = page.eval(
        "return { ua: navigator.userAgent, fetch: String(window.fetch), "
        "hook: typeof window.__syncifyCapture }"
    )
    assert "Version/26.0 Safari/605.1.15" in seen["ua"], seen
    assert "[native code]" in seen["fetch"], seen
    assert seen["hook"] == "undefined", seen
    _cancel(app, key, label)

    key, label, page = _start(app, "apple_music")
    denied = page.eval(
        "return window.open('https://example.com/x', 'otra') === null"
    )
    assert denied, "una emergente ajena a Apple debe negarse"
    opened = page.eval(
        "window.__popup = window.open('https://authorize.music.apple.com/woa', "
        "'apple-music-service-view', 'width=650,height=650'); "
        "return window.__popup !== null"
    )
    assert opened, "MusicKit necesita que window.open devuelva una ventana"
    _wait(
        lambda: [w for w in _windows(app) if w["label"].startswith(f"{label}-popup-")],
        "la ventana emergente de autorización",
    )
    _cancel(app, key, label)
