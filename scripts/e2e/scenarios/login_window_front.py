"""#599/#600: el login de Qobuz abre su webview al frente y el eco del token llega al título nativo."""

import time

from e2e.client import App, StepFailure

TAGS = {"smoke"}
PLATFORMS = {"linux"}  # Xvfb + foco sin gestor de ventanas

# Token de fixture NO viable (menos de 16 caracteres): el eco llega al título
# nativo, pero la validación de la captura lo descarta y la ventana sigue
# abierta para observarlo. No hay red ni credenciales.
TOKEN = "short"


def _login_windows(app):
    return [w for w in app.bridge.call("windows") if w["label"].startswith("login-")]


def _wait_for(app, predicate, what, timeout=15.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        windows = _login_windows(app)
        last = windows[-1] if windows else None
        if last and predicate(last):
            return last
        time.sleep(0.1)
    raise StepFailure(f"tiempo agotado esperando {what}: {last}")


def run(session, app):
    started = app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('start_account_login', { service: 'qobuz' })"
    )
    assert started.get("service") == "qobuz", started
    label = f"login-{started['profile_key'][:12]}"

    # #600: la ventana se crea visible, sin minimizar y enfocada. Antes se abría
    # detrás de la app y el usuario creía que el botón no había hecho nada.
    info = _wait_for(app, lambda w: w["visible"], "la ventana de login visible")
    assert info["label"] == label, info
    assert not info["minimized"], info
    assert info["focused"], info

    # #599: el sondeo escribe el artefacto en `document.title`. Sin el manejador
    # `on_document_title_changed` ese eco nunca llegaba al título nativo que lee
    # `poll_js_artifact`, así que la captura no terminaba. Se usa un token de
    # fixture no viable para observar el canal sin guardar una cuenta falsa.
    target = App(app.bridge, app.artifacts, window=label)
    target.eval(
        "document.title = 'SYNCIFY_ARTIFACT::' + "
        f"JSON.stringify({{ user_auth_token: '{TOKEN}' }}); return document.title"
    )
    echoed = _wait_for(
        app, lambda w: TOKEN in (w["title"] or ""), "el eco del token en el título nativo"
    )
    assert echoed["title"].startswith("SYNCIFY_ARTIFACT::"), echoed

    app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('cancel_account_login', "
        f"{{ profileKey: '{started['profile_key']}' }})"
    )
