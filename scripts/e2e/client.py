"""Cliente del puente e2e (`src-tauri/src/e2e_bridge.rs`).

`Bridge` habla el protocolo de líneas JSON; `App` añade las operaciones que usa
un escenario (clic por texto, esperas, capturas, errores de consola).
"""

from __future__ import annotations

import itertools
import json
import socket
import time
from pathlib import Path
from typing import Any

DOM_HELPERS = (Path(__file__).with_name("dom.js")).read_text(encoding="utf-8")


WAIT_EVAL_TIMEOUT_S = 2.0


class BridgeError(RuntimeError):
    """El puente respondió con `ok: false` o la conexión se cortó."""


class Bridge:
    def __init__(self, port: int, token: str, timeout: float = 60.0) -> None:
        self._token = token
        self._ids = itertools.count(1)
        self._sock = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self._file = self._sock.makefile("rw", encoding="utf-8", newline="\n")

    def call(self, cmd: str, **args: Any) -> Any:
        request_id = next(self._ids)
        payload = {"id": request_id, "token": self._token, "cmd": cmd, "args": args}
        self._file.write(json.dumps(payload) + "\n")
        self._file.flush()
        line = self._file.readline()
        if not line:
            raise BridgeError(f"el puente cerró la conexión durante {cmd}")
        response = json.loads(line)
        if response.get("id") != request_id:
            raise BridgeError(f"respuesta desordenada: {response}")
        if not response.get("ok"):
            raise BridgeError(f"{cmd}: {response.get('error')}")
        return response.get("value")

    def close(self) -> None:
        # La app puede haber muerto (SIGKILL, disco lleno): cerrar nunca debe fallar.
        try:
            self._file.close()
        except OSError:
            pass
        finally:
            self._sock.close()


class Skip(Exception):
    """El escenario no puede correr aquí (falta una herramienta o una ruta configurada)."""


class StepFailure(AssertionError):
    """Un paso del escenario no se cumplió; el runner adjunta captura y DOM."""


class App:
    """Operaciones de alto nivel sobre la ventana `main` de la app."""

    def __init__(self, bridge: Bridge, artifacts: Path, window: str = "main") -> None:
        self.bridge = bridge
        self.artifacts = artifacts
        self.window = window
        self.screenshots: list[Path] = []

    # -- primitivas -------------------------------------------------------
    def eval(self, body: str, timeout: float = 30.0) -> Any:
        script = DOM_HELPERS + "\n" + body
        return self.bridge.call("eval", script=script, window=self.window, timeout_ms=max(1, int(timeout * 1000)))

    def wait_for(
        self,
        body: str,
        timeout: float = 15.0,
        interval: float = 0.2,
        what: str | None = None,
        eval_timeout: float = WAIT_EVAL_TIMEOUT_S,
    ) -> Any:
        """Repite `body` hasta que devuelva algo verdadero; devuelve ese valor."""
        deadline = time.monotonic() + timeout
        last_error: str | None = None
        while True:
            remaining = deadline - time.monotonic()
            attempt_timeout = max(0.05, min(eval_timeout, remaining))
            try:
                value = self.eval(body, timeout=attempt_timeout)
                if value:
                    return value
                last_error = None
            except BridgeError as exc:
                last_error = str(exc)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                detail = f" (último error: {last_error})" if last_error else ""
                raise StepFailure(f"tiempo agotado esperando {what or repr(body)}{detail}")
            time.sleep(min(interval, remaining))

    # -- consultas --------------------------------------------------------
    def route(self) -> str:
        return self.eval("return location.pathname")

    def text(self, selector: str = "body") -> str:
        return self.eval(f"const el = document.querySelector({json.dumps(selector)}); return el ? el.innerText : null") or ""

    def exists(self, selector: str | None = None, text: str | None = None, exact: bool = False) -> bool:
        query = json.dumps({"selector": selector, "text": text, "exact": exact})
        return bool(self.eval(f"return !!__e2e.find({query})"))

    def console_errors(self) -> list[str]:
        return self.eval("return __e2e.errors.slice()")

    def layout_issues(self) -> list[dict]:
        return self.eval("return __e2e.layoutIssues()")

    # -- acciones ---------------------------------------------------------
    def click(self, text: str | None = None, selector: str | None = None, exact: bool = False,
              within: str | None = None, timeout: float = 10.0) -> dict:
        query = json.dumps({"selector": selector, "text": text, "exact": exact, "within": within})
        self.wait_for(f"return !!__e2e.find({query})", timeout=timeout, what=f"elemento {query}")
        return self.eval(f"return __e2e.click({query})")

    def type(self, selector: str, value: str, clear: bool = True) -> dict:
        query = json.dumps({"selector": selector})
        self.wait_for(f"return !!__e2e.find({query})", what=f"campo {selector}")
        return self.eval(f"return __e2e.type({query}, {json.dumps(value)}, {{clear: {json.dumps(clear)}}})")

    def press(self, key: str, selector: str | None = None, ctrl: bool = False, shift: bool = False) -> dict:
        query = json.dumps({"selector": selector}) if selector else "undefined"
        mods = json.dumps({"ctrl": ctrl, "shift": shift})
        return self.eval(f"return __e2e.press({json.dumps(key)}, {query}, {mods})")

    def dblclick(self, selector: str, timeout: float = 10.0) -> dict:
        query = json.dumps({"selector": selector})
        self.wait_for(f"return !!__e2e.find({query})", timeout=timeout, what=f"elemento {selector}")
        return self.eval(f"return __e2e.dblclick({query})")

    def wait_text(self, text: str, timeout: float = 15.0, selector: str = "body") -> None:
        body = (f"const el = document.querySelector({json.dumps(selector)});"
                f" return !!el && __e2e.norm(el.innerText).toLowerCase().includes({json.dumps(text.lower())})")
        self.wait_for(body, timeout=timeout, what=f"texto {text!r}")

    def wait_route(self, prefix: str, timeout: float = 10.0) -> str:
        return self.wait_for(f"return location.pathname.startsWith({json.dumps(prefix)}) && location.pathname",
                             timeout=timeout, what=f"ruta {prefix}")

    def settle(self, seconds: float = 0.5) -> None:
        """Espera a que no haya peticiones pendientes de animación ni cambios en el DOM."""
        body = f"""
          return await new Promise((resolve) => {{
            let timer;
            const done = () => {{ obs.disconnect(); resolve(true); }};
            const obs = new MutationObserver(() => {{ clearTimeout(timer); timer = setTimeout(done, {int(seconds * 1000)}); }});
            obs.observe(document.body, {{subtree: true, childList: true, attributes: true, characterData: true}});
            timer = setTimeout(done, {int(seconds * 1000)});
            setTimeout(done, 8000);
          }});"""
        self.eval(body, timeout=15)

    def measure(self, action: str, until: str, timeout: float = 30.0) -> float:
        """Milisegundos (performance.now() en la página) desde `action` hasta que
        `until` es verdadero y el frame siguiente está pintado. Sin viajes por el
        puente dentro de la medida: es lo que vería el usuario."""
        body = f"""
          const t0 = performance.now();
          await (async () => {{ {action} }})();
          for (;;) {{
            if (await (async () => {{ {until} }})()) break;
            if (performance.now() - t0 > {int(timeout * 1000)}) throw new Error('measure: tiempo agotado');
            await new Promise(r => requestAnimationFrame(() => setTimeout(r, 0)));
          }}
          await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
          return performance.now() - t0;"""
        return round(self.eval(body, timeout=timeout + 5), 1)

    def dismiss_hints(self) -> int:
        """Cierra el «Pro tip» de atajos si está a la vista; devuelve cuántos cerró."""
        closed = self.eval("return __e2e.dismissHints()")
        if closed:
            self.settle(0.3)
        return closed

    def nav_links(self) -> list[dict]:
        """Entradas visibles de la barra lateral: [{href, label}]."""
        return self.wait_for(
            "const ls = [...document.querySelectorAll('nav a[href]')].filter(__e2e.visible)"
            ".map(a => ({href: new URL(a.href).pathname, label: __e2e.norm(a.innerText)}));"
            " return ls.length > 5 && ls",
            what="barra lateral",
        )

    def goto(self, href: str) -> None:
        """Navega como el usuario: clic en la entrada de la barra lateral y espera a que pinte."""
        self.click(selector=f"nav a[href='{href}']")
        self.wait_route(href)
        self.settle()

    def freeze_motion(self) -> None:
        """Quita animaciones, transiciones y el cursor de texto: capturas repetibles."""
        self.eval("""
          if (!document.getElementById('__e2e_freeze')) {
            const style = document.createElement('style');
            style.id = '__e2e_freeze';
            style.textContent = '*, *::before, *::after { animation: none !important;'
              + ' transition: none !important; caret-color: transparent !important; }';
            document.head.appendChild(style);
          }
          return true;""")

    def screenshot(self, name: str) -> Path | None:
        self.freeze_motion()
        path = self.artifacts / f"{len(self.screenshots) + 1:02d}-{name}.png"
        try:
            self.bridge.call("screenshot", path=str(path), window=self.window)
        except BridgeError as exc:
            if "no está implementado" not in str(exc):
                raise
            return None  # Windows: sin captura nativa todavía; el resto del escenario sigue
        self.screenshots.append(path)
        return path

    def close_window(self) -> None:
        """Cierra la ventana como el botón ✕ (pasa por `CloseRequested`)."""
        self.bridge.call("close", window=self.window)

    def window_visible(self) -> bool:
        return any(w["label"] == self.window and w["visible"] for w in self.bridge.call("windows"))

    def set_size(self, width: int, height: int) -> None:
        self.bridge.call("set_size", window=self.window, width=width, height=height)
        self.wait_for(f"return window.innerWidth === {width}", timeout=5, what=f"ancho {width}")
