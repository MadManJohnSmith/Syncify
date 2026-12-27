"""#599/#600/#764: el login de Qobuz abre su webview al frente; el eco del token
llega a la captura sin aparecer nunca en el título nativo."""

import time

from e2e.client import App, StepFailure

TAGS = {"smoke"}
PLATFORMS = {"linux"}  # Xvfb + foco sin gestor de ventanas

# Fixtures, sin red ni credenciales. El NO viable (menos de 16 caracteres) lo
# descarta la validación de la captura y la ventana sigue abierta para mirar su
# título; el viable la completa, lo que prueba que el eco llegó a Rust.
SHORT_TOKEN = "short"
VIABLE_TOKEN = "e2e-fixture-token-0000000000"


def _echo(token):
    return (
        "document.title = 'SYNCIFY_ARTIFACT::' + "
        f"JSON.stringify({{ user_auth_token: '{token}' }})"
    )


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

    # #764: el eco se escribe en `document.title` (lo que hace el sondeo) y el
    # título nativo, visible en la barra de tareas, no puede cambiar.
    target = App(app.bridge, app.artifacts, window=label)
    target.wait_for(
        "return document.readyState === 'complete'",
        timeout=10.0,
        what="carga de la ventana de login",
    )
    written = target.wait_for(
        _echo(SHORT_TOKEN) + "; return document.title.startsWith('SYNCIFY_ARTIFACT::') && document.title",
        timeout=10.0,
        what="eco del token corto en document.title",
    )
    assert written.startswith("SYNCIFY_ARTIFACT::"), written
    app.settle(0.3)
    alive_after_short = app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('account_login_active', "
        f"{{ profileKey: '{started['profile_key']}' }})"
    )
    assert alive_after_short, "un token corto no debería completar el login"
    after = _wait_for(app, lambda w: w["label"] == label, "la ventana sigue abierta")
    assert "SYNCIFY_ARTIFACT" not in (after["title"] or ""), after
    assert after["title"] == "Connect Qobuz", after

    # #599: el eco sí llega a la captura. Con un token viable el intento
    # termina solo; sin el manejador de título seguiría vivo hasta el plazo.
    target.wait_for(
        f"requestAnimationFrame(() => {{ {_echo(VIABLE_TOKEN)} }}); return true",
        timeout=10.0,
        what="eco del token viable en document.title",
    )
    deadline = time.monotonic() + 20.0
    while time.monotonic() < deadline:
        alive = app.eval(
            "return await window.__TAURI_INTERNALS__.invoke('account_login_active', "
            f"{{ profileKey: '{started['profile_key']}' }})"
        )
        if not alive:
            return
        time.sleep(0.2)
    raise StepFailure("el eco del artefacto no llegó a la captura")
