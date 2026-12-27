"""Sesión aislada para ejecutar la app real sin tocar nada del usuario.

Cada sesión tiene su propio HOME y XDG_*, un servidor X virtual (Xvfb), un bus
D-Bus de sesión privado y la app compilada con la feature `e2e`. La BD vive en
`<root>/home/.local/share/com.syncify.app/syncify.db`.
"""

from __future__ import annotations

import os
import secrets
import shutil
import sqlite3
import signal
import subprocess
import sys
import time
from contextlib import closing
from dataclasses import dataclass, field
from pathlib import Path

from .audio import AudioStack, env_with_runtime
from .client import App, Bridge, BridgeError, WAIT_EVAL_TIMEOUT_S

APP_ID = "com.syncify.app"
WINDOWS = sys.platform == "win32"
# Spawn en su propio grupo de procesos, para poder matar la app y sus hijos.
_GROUP = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if WINDOWS else {"start_new_session": True}


def kill_tree(proc: subprocess.Popen) -> None:
    """Mata la app y sus descendientes (WebKit/WebView2, puentes) sin esperar a nadie."""
    if WINDOWS:
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True)
    else:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
REPO = Path(__file__).resolve().parents[2]

# Bus de sesión sin directorios de servicios: nada se activa por D-Bus (ni
# portales ni keyring del sistema). Los escenarios que necesitan un servicio
# (Secret Service, StatusNotifierWatcher…) lo publican ellos mismos.
DBUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={socket}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


@dataclass
class SessionConfig:
    binary: Path
    artifacts: Path
    root: Path | None = None
    size: tuple[int, int] = (1600, 1000)
    rust_log: str = "syncify=debug"
    seed_db: Path | None = None
    env: dict[str, str] = field(default_factory=dict)
    boot_timeout: float = 90.0
    audio: bool = False
    desktop: bool = False
    data_tmpfs_kb: int | None = None


class SessionError(RuntimeError):
    pass


class Session:
    def __init__(self, config: SessionConfig) -> None:
        self.config = config
        self.root = config.root or Path(os.environ.get("TMPDIR", "/tmp")) / f"syncify-e2e-{secrets.token_hex(4)}"
        self.home = self.root / "home"
        self.runtime_dir = self.root / "run"
        # En Windows Tauri resuelve la carpeta con SHGetKnownFolderPath, que ignora
        # las variables de entorno: no hay HOME desechable (ver `prepare`).
        self.data_dir = (Path(os.environ["LOCALAPPDATA"]) / APP_ID) if WINDOWS else self.home / ".local/share" / APP_ID
        self.log_dir = config.artifacts / "logs"
        self.terminal_log = config.artifacts / "terminal.log"
        self.app: App | None = None
        self.audio: AudioStack | None = None
        self._xvfb: subprocess.Popen | None = None
        self._dbus: subprocess.Popen | None = None
        self._watcher: subprocess.Popen | None = None
        self._proc: subprocess.Popen | None = None
        self._bridge: Bridge | None = None
        self._display: str | None = None
        self._dbus_address: str | None = None
        self._token = secrets.token_urlsafe(24)
        self.launches = 0
        self._tmpfs_mounted = False
        self._windows_profile_reset = False
        self.timings: list[dict] = []
        self.onboarding_shown = False

    @property
    def db_path(self) -> Path:
        return self.data_dir / "syncify.db"

    def query(self, sql: str, params: tuple = ()) -> list[tuple]:
        """Consulta de solo lectura contra la BD de la sesión; cierra la conexión al salir."""
        with closing(sqlite3.connect(f"file:{self.db_path}?mode=ro", uri=True)) as conn:
            return conn.execute(sql, params).fetchall()

    # -- ciclo de vida ----------------------------------------------------
    def __enter__(self) -> "Session":
        self.start()
        return self

    def __exit__(self, *exc) -> None:
        self.stop()

    def prepare(self) -> None:
        """Crea el árbol desechable; un escenario puede sembrar la BD después."""
        if WINDOWS and not self._windows_profile_reset:
            # Sin HOME desechable la app usa el perfil real de la cuenta de Windows:
            # solo se permite en una máquina desechable (CI) o con permiso explícito.
            if not (os.environ.get("CI") or os.environ.get("SYNCIFY_E2E_ALLOW_REAL_PROFILE") == "1"):
                raise SessionError("en Windows el e2e usa el %LOCALAPPDATA% real: "
                                   "solo en CI o con SYNCIFY_E2E_ALLOW_REAL_PROFILE=1")
            shutil.rmtree(self.data_dir, ignore_errors=True)
            self._windows_profile_reset = True
        for d in (self.home, self.data_dir, self.log_dir, self.runtime_dir, self.config.artifacts):
            d.mkdir(parents=True, exist_ok=True)
        if not WINDOWS:
            self.runtime_dir.chmod(0o700)
        if self.config.data_tmpfs_kb and not self._tmpfs_mounted:
            # Disco lleno simulado: la carpeta de datos es un tmpfs diminuto. Exige un
            # namespace de montaje propio (tools/e2e.sh corre bajo `unshare -rnm`).
            done = subprocess.run(["mount", "-t", "tmpfs", "-o", f"size={self.config.data_tmpfs_kb}k",
                                   "tmpfs", str(self.data_dir)], capture_output=True, text=True)
            if done.returncode != 0:
                raise SessionError(f"no se pudo montar el tmpfs (¿sin `unshare -m`?): {done.stderr.strip()}")
            self._tmpfs_mounted = True
        if self.config.seed_db and not self.db_path.exists():
            shutil.copy2(self.config.seed_db, self.db_path)

    def start(self) -> App:
        self.prepare()
        if WINDOWS:
            return self.launch()  # escritorio real del runner; sin Xvfb, D-Bus ni audio privados
        self._start_xvfb()
        self._start_dbus()
        if self.config.audio:
            self.audio = AudioStack(env_with_runtime(self.base_env()), self.config.artifacts / "logs")
            self.audio.start()
        if self.config.desktop:
            self._start_tray_watcher()
        return self.launch()

    @property
    def tray_registrations(self) -> Path:
        return self.root / "status-notifier-items.json"

    def bus(self):
        """Cliente D-Bus del bus privado de la sesión (`e2e.desktop.Bus`)."""
        from .desktop import Bus
        return Bus(self._dbus_address or "")

    def _start_tray_watcher(self) -> None:
        log = open(self.config.artifacts / "logs" / "sni-watcher.log", "w", encoding="utf-8")
        self._watcher = subprocess.Popen(
            [sys.executable, "-m", "e2e.desktop", "watcher", "--address", self._dbus_address or "",
             "--out", str(self.tray_registrations)],
            cwd=Path(__file__).resolve().parents[1], stdout=log, stderr=subprocess.STDOUT,
        )
        log.close()
        deadline = time.monotonic() + 10
        while not self.tray_registrations.exists():
            if self._watcher.poll() is not None or time.monotonic() > deadline:
                raise SessionError("el StatusNotifierWatcher falso no arrancó; ver logs/sni-watcher.log")
            time.sleep(0.1)

    def base_env(self) -> dict[str, str]:
        if WINDOWS:
            # WebView2 necesita el entorno completo del sistema (SystemRoot, TEMP…).
            return {**os.environ, "CARGO_MANIFEST_DIR": str(REPO / "src-tauri"), **self.config.env}
        keep = {k: os.environ[k] for k in ("PATH", "LANG", "LC_ALL", "TZ", "PKG_CONFIG_PATH", "SYNCIFY_E2E_PORTABLE_EVAL")
                if k in os.environ}
        env = {
            **keep,
            "HOME": str(self.home),
            "XDG_DATA_HOME": str(self.home / ".local/share"),
            "XDG_CONFIG_HOME": str(self.home / ".config"),
            "XDG_CACHE_HOME": str(self.home / ".cache"),
            "XDG_STATE_HOME": str(self.home / ".local/state"),
            "XDG_RUNTIME_DIR": str(self.runtime_dir),
            "DISPLAY": self._display or "",
            "GDK_BACKEND": "x11",
            "DBUS_SESSION_BUS_ADDRESS": self._dbus_address or "",
            "NO_AT_BRIDGE": "1",
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
            # La raíz del proyecto (scripts/, .venv, bin/) se resuelve desde aquí
            # aunque el binario viva en un CARGO_TARGET_DIR fuera del repo.
            "CARGO_MANIFEST_DIR": str(REPO / "src-tauri"),
        }
        env.setdefault("LANG", "C.UTF-8")
        env.update(self.config.env)
        return env

    def launch(self) -> App:
        port_file = self.root / "bridge.port"
        port_file.unlink(missing_ok=True)
        env = {
            **self.base_env(),
            "RUST_LOG": self.config.rust_log,
            "RUST_BACKTRACE": "1",
            "SYNCIFY_LOG_DIR": str(self.log_dir),
            "SYNCIFY_E2E_TOKEN": self._token,
            "SYNCIFY_E2E_PORT_FILE": str(port_file),
        }
        self.launches += 1
        spawned = time.monotonic()
        log = open(self.terminal_log, "a", encoding="utf-8")
        log.write(f"\n===== arranque {self.launches} ({time.strftime('%H:%M:%S')}) =====\n")
        log.flush()
        self._proc = subprocess.Popen(
            [str(self.config.binary)], env=env, cwd=self.home,
            stdout=log, stderr=subprocess.STDOUT, **_GROUP,
        )
        log.close()
        deadline = time.monotonic() + self.config.boot_timeout
        while not port_file.exists() or not port_file.read_text().strip():
            if self._proc.poll() is not None:
                raise SessionError(f"la app terminó al arrancar (código {self._proc.returncode}); ver {self.terminal_log}")
            if time.monotonic() > deadline:
                raise SessionError(f"el puente no abrió en {self.config.boot_timeout:.0f} s; ver {self.terminal_log}")
            time.sleep(0.2)
        bridge_up = time.monotonic()
        self._bridge = Bridge(int(port_file.read_text()), self._token)
        self.app = App(self._bridge, self.config.artifacts)
        self._wait_ready(deadline)
        self.timings.append({"bridge_s": round(bridge_up - spawned, 3),
                             "ready_s": round(time.monotonic() - spawned, 3)})
        self._wait_interactive(deadline)
        width, height = self.config.size
        self.app.set_size(width, height)
        return self.app

    def start_unbridged(self) -> None:
        """Arranca la app sin el puente e2e.

        Para un arranque que se detiene antes de crearlo, como el diálogo
        nativo de una BD dañada (#559): el escenario observa el proceso y su
        log, no la vista web. Solo Linux, igual que los escenarios que lo usan.
        """
        self.prepare()
        if WINDOWS:
            raise SessionError("start_unbridged solo se usa en Linux")
        self._start_xvfb()
        self._start_dbus()
        self.launches += 1
        log = open(self.terminal_log, "a", encoding="utf-8")
        log.write(f"\n===== arranque {self.launches} sin puente ({time.strftime('%H:%M:%S')}) =====\n")
        log.flush()
        self._proc = subprocess.Popen(
            [str(self.config.binary)],
            env={
                **self.base_env(),
                "RUST_LOG": self.config.rust_log,
                "RUST_BACKTRACE": "1",
                "SYNCIFY_LOG_DIR": str(self.log_dir),
            },
            cwd=self.home, stdout=log, stderr=subprocess.STDOUT, **_GROUP,
        )
        log.close()

    def _wait_ready(self, deadline: float) -> None:
        assert self._bridge is not None and self.app is not None
        while True:
            remaining = deadline - time.monotonic()
            attempt_timeout = max(0.05, min(WAIT_EVAL_TIMEOUT_S, remaining))
            try:
                windows = self._bridge.call("windows")
                if any(w["label"] == "main" for w in windows) and self.app.eval(
                    "return document.readyState === 'complete' && !!document.querySelector('#app *')",
                    timeout=attempt_timeout,
                ):
                    return
            except BridgeError:
                pass
            if self._proc and self._proc.poll() is not None:
                raise SessionError(f"la app terminó antes de pintar; ver {self.terminal_log}")
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise SessionError("la ventana principal no llegó a pintar la UI")
            time.sleep(min(0.3, remaining))

    def _wait_interactive(self, deadline: float) -> None:
        """Espera a que la splash de arranque se retire de la vista.

        La splash es un overlay a pantalla completa: hasta que no se va, el
        usuario no puede pulsar la barra lateral y `App.vue` todavía puede
        lanzar la navegación de arranque (cero cuentas → `/accounts`). Esa
        navegación es síncrona justo después de ocultar la splash, así que una
        interacción posterior siempre gana; una anterior la pisa (#592).
        `_wait_ready` no basta: solo espera a que la vista pinte, y la barra
        lateral ya está en el DOM (tapada) desde el primer frame.
        """
        assert self._bridge is not None and self.app is not None
        while True:
            remaining = deadline - time.monotonic()
            attempt_timeout = max(0.05, min(WAIT_EVAL_TIMEOUT_S, remaining))
            try:
                state = self.app.eval("""
                  const splash = document.querySelector('.splash-screen');
                  if (!splash) return {ready: true};
                  const error = splash.querySelector('[data-testid="splash-error"]');
                  return error ? {error: error.innerText} : {ready: false};""",
                  timeout=attempt_timeout,
                )
                if state and state.get("ready"):
                    self._skip_onboarding()
                    return
                if state and state.get("error"):
                    raise SessionError(f"la inicialización de la app falló: {state['error']}; "
                                       f"ver {self.terminal_log}")
            except BridgeError:
                pass
            if self._proc and self._proc.poll() is not None:
                raise SessionError(f"la app terminó antes de retirar la splash; ver {self.terminal_log}")
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise SessionError("la splash de arranque no se retiró")
            time.sleep(min(0.3, remaining))

    def _skip_onboarding(self) -> None:
        """Salta el asistente de primer arranque (perfil sin cuentas): tapa toda la app.

        Saltarlo deja la app en `/accounts`; `onboarding_shown` lo recuerda para
        el escenario que quiera comprobar que salió.
        """
        assert self.app is not None
        self.onboarding_shown = bool(self.app.eval("""
          const skip = [...document.querySelectorAll('.onboarding-wizard button')]
            .find(b => b.textContent.trim() === 'Skip Setup');
          if (skip) skip.click();
          return !!skip;"""))

    def memory_mb(self) -> float:
        """RSS de la app y de sus descendientes (procesos de WebKit, puentes). Solo Linux."""
        if not self._proc or WINDOWS:
            return 0.0
        children: dict[int, list[int]] = {}
        rss: dict[int, int] = {}
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            try:
                stat = (entry / "stat").read_text()
                status = (entry / "status").read_text()
            except OSError:
                continue
            ppid = int(stat.rsplit(")", 1)[1].split()[1])
            children.setdefault(ppid, []).append(int(entry.name))
            for line in status.splitlines():
                if line.startswith("VmRSS:"):
                    rss[int(entry.name)] = int(line.split()[1])
        total, stack = 0, [self._proc.pid]
        while stack:
            pid = stack.pop()
            total += rss.get(pid, 0)
            stack.extend(children.get(pid, []))
        return round(total / 1024, 1)

    def kill_app(self) -> None:
        """SIGKILL a la app y a su grupo (WebKit, puentes): un corte de luz, sin cierre ordenado."""
        if self._proc:
            kill_tree(self._proc)
            self._proc.wait()
            self._proc = None
        if self._bridge:
            try:
                self._bridge.close()
            except OSError:
                pass
            self._bridge = None
        self.app = None

    def spawn_extra_instance(self, log_name: str = "second-instance.log") -> subprocess.Popen:
        """Lanza otra instancia de la app sobre el mismo HOME (sin puente)."""
        env = {**self.base_env(), "RUST_LOG": self.config.rust_log, "SYNCIFY_LOG_DIR": str(self.log_dir)}
        log = open(self.config.artifacts / log_name, "w", encoding="utf-8")
        proc = subprocess.Popen([str(self.config.binary)], env=env, cwd=self.home,
                                stdout=log, stderr=subprocess.STDOUT, **_GROUP)
        log.close()
        return proc

    def app_running(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def wait_exit(self, timeout: float = 15.0) -> int:
        """Espera a que la app salga por su cuenta (p. ej. «Quit» de la bandeja)."""
        assert self._proc is not None
        code = self._proc.wait(timeout)
        self._proc = None
        if self._bridge:
            self._bridge.close()
            self._bridge = None
        self.app = None
        return code

    def quit_app(self, timeout: float = 15.0) -> int | None:
        """Cierra la app como lo haría el usuario y espera a que salga."""
        if self._bridge:
            try:
                self._bridge.call("quit")
            except (BridgeError, OSError):
                pass
            self._bridge.close()
            self._bridge = None
        code = None
        if self._proc:
            try:
                code = self._proc.wait(timeout)
            except subprocess.TimeoutExpired:
                kill_tree(self._proc)
                code = self._proc.wait()
            self._proc = None
        self.app = None
        return code

    def restart(self) -> App:
        self.quit_app()
        return self.launch()

    def stop(self) -> None:
        """Desmonta la sesión entera aunque algún paso falle: nada debe quedar vivo."""
        try:
            self.quit_app()
        except Exception:  # noqa: BLE001 - el resto del desmontaje va igual
            if self._proc:
                kill_tree(self._proc)
                self._proc = None
        if self.audio:
            self.audio.stop()
            self.audio = None
        for proc in (self._watcher, self._dbus, self._xvfb):
            if proc and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
        self._watcher = self._dbus = self._xvfb = None
        if self._tmpfs_mounted:
            subprocess.run(["umount", "-l", str(self.data_dir)], capture_output=True)
            self._tmpfs_mounted = False

    # -- servicios de la sesión -------------------------------------------
    def _start_xvfb(self) -> None:
        read_fd, write_fd = os.pipe()
        self._xvfb = subprocess.Popen(
            ["Xvfb", "-displayfd", str(write_fd), "-screen", "0", "1920x1200x24", "-nolisten", "tcp"],
            pass_fds=(write_fd,), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        os.close(write_fd)
        with os.fdopen(read_fd) as reader:
            number = reader.readline().strip()
        if not number:
            raise SessionError("Xvfb no arrancó")
        self._display = f":{number}"

    def _start_dbus(self) -> None:
        env = {"PATH": os.environ.get("PATH", ""), "HOME": str(self.home)}
        config = self.root / "dbus-session.conf"
        config.write_text(DBUS_CONFIG.format(socket=self.runtime_dir / "bus"), encoding="utf-8")
        self._dbus = subprocess.Popen(
            ["dbus-daemon", f"--config-file={config}", "--nofork", "--nosyslog", "--print-address=1"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env,
        )
        assert self._dbus.stdout is not None
        address = self._dbus.stdout.readline().strip()
        if not address:
            raise SessionError("dbus-daemon no arrancó")
        self._dbus_address = address
