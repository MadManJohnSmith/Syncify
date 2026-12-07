"""BD corrupta al arrancar: el diálogo nativo funciona para «Salir» y «Empezar de cero», conservando la copia dañada intacta (#559)."""

import ctypes
import hashlib
import shutil
import sqlite3
import subprocess
import time
from contextlib import closing
from pathlib import Path

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
# El diálogo nativo se muestra antes de crear Tauri, así que el arranque inicial
# no puede esperar al puente: este escenario conduce el diálogo vía X11/XTest y
# ejercita ambas decisiones en sesiones sembradas independientes.
UNBRIDGED = True

_IS_VIEWABLE = 2
_REVERT_TO_PARENT = 2
_CURRENT_TIME = 0
_ANY_PROPERTY_TYPE = 0
_XK_ESCAPE = 0xFF1B
_XK_SPACE = 0x0020


class _XWindowAttributes(ctypes.Structure):
    _fields_ = [
        ("x", ctypes.c_int),
        ("y", ctypes.c_int),
        ("width", ctypes.c_int),
        ("height", ctypes.c_int),
        ("border_width", ctypes.c_int),
        ("depth", ctypes.c_int),
        ("visual", ctypes.c_void_p),
        ("root", ctypes.c_ulong),
        ("c_class", ctypes.c_int),
        ("bit_gravity", ctypes.c_int),
        ("win_gravity", ctypes.c_int),
        ("backing_store", ctypes.c_int),
        ("backing_planes", ctypes.c_ulong),
        ("backing_pixel", ctypes.c_ulong),
        ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong),
        ("map_installed", ctypes.c_int),
        ("map_state", ctypes.c_int),
        ("all_event_masks", ctypes.c_long),
        ("your_event_mask", ctypes.c_long),
        ("do_not_propagate_mask", ctypes.c_long),
        ("override_redirect", ctypes.c_int),
        ("screen", ctypes.c_void_p),
    ]


def _load_x11():
    x11 = ctypes.CDLL("libX11.so.6")
    xtst = ctypes.CDLL("libXtst.so.6")

    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    x11.XCloseDisplay.restype = ctypes.c_int
    x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x11.XDefaultRootWindow.restype = ctypes.c_ulong
    x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    x11.XInternAtom.restype = ctypes.c_ulong
    x11.XQueryTree.argtypes = [
        ctypes.c_void_p,
        ctypes.c_ulong,
        ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
        ctypes.POINTER(ctypes.c_uint),
    ]
    x11.XQueryTree.restype = ctypes.c_int
    x11.XGetWindowAttributes.argtypes = [
        ctypes.c_void_p,
        ctypes.c_ulong,
        ctypes.POINTER(_XWindowAttributes),
    ]
    x11.XGetWindowAttributes.restype = ctypes.c_int
    x11.XGetWindowProperty.argtypes = [
        ctypes.c_void_p,
        ctypes.c_ulong,
        ctypes.c_ulong,
        ctypes.c_long,
        ctypes.c_long,
        ctypes.c_int,
        ctypes.c_ulong,
        ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.c_int),
        ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.c_void_p),
    ]
    x11.XGetWindowProperty.restype = ctypes.c_int
    x11.XFree.argtypes = [ctypes.c_void_p]
    x11.XFree.restype = ctypes.c_int
    x11.XRaiseWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    x11.XRaiseWindow.restype = ctypes.c_int
    x11.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
    x11.XSetInputFocus.restype = ctypes.c_int
    x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    x11.XKeysymToKeycode.restype = ctypes.c_ubyte
    x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
    x11.XSync.restype = ctypes.c_int

    xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeKeyEvent.restype = ctypes.c_int
    return x11, xtst


def _window_title(x11, dpy, window: int, net_wm_name: int, wm_name: int) -> str:
    for prop in (net_wm_name, wm_name):
        actual_type = ctypes.c_ulong()
        actual_format = ctypes.c_int()
        nitems = ctypes.c_ulong()
        bytes_after = ctypes.c_ulong()
        data = ctypes.c_void_p()
        rc = x11.XGetWindowProperty(
            dpy, window, prop, 0, 1024, 0, _ANY_PROPERTY_TYPE,
            ctypes.byref(actual_type), ctypes.byref(actual_format),
            ctypes.byref(nitems), ctypes.byref(bytes_after), ctypes.byref(data),
        )
        if rc == 0 and data.value:
            try:
                raw = ctypes.string_at(data.value, nitems.value)
                title = raw.decode("utf-8", errors="replace").strip()
                if title:
                    return title
            finally:
                x11.XFree(data)
    return ""


def _wait_dialog_window(display_name: str, title_fragment: str, timeout: float = 15.0) -> int:
    x11, _ = _load_x11()
    dpy = x11.XOpenDisplay(display_name.encode("ascii"))
    if not dpy:
        raise AssertionError(f"no se pudo abrir el display X11 {display_name}")
    try:
        root = x11.XDefaultRootWindow(dpy)
        net_wm_name = x11.XInternAtom(dpy, b"_NET_WM_NAME", 0)
        wm_name = x11.XInternAtom(dpy, b"WM_NAME", 0)
        deadline = time.monotonic() + timeout
        last_titles: list[str] = []
        while time.monotonic() < deadline:
            ret_root = ctypes.c_ulong()
            ret_parent = ctypes.c_ulong()
            children = ctypes.POINTER(ctypes.c_ulong)()
            nchildren = ctypes.c_uint()
            if x11.XQueryTree(
                dpy, root, ctypes.byref(ret_root), ctypes.byref(ret_parent),
                ctypes.byref(children), ctypes.byref(nchildren),
            ):
                titles = []
                try:
                    for idx in range(nchildren.value):
                        win = int(children[idx])
                        attrs = _XWindowAttributes()
                        if not x11.XGetWindowAttributes(dpy, win, ctypes.byref(attrs)):
                            continue
                        if attrs.map_state != _IS_VIEWABLE or attrs.width < 10 or attrs.height < 10:
                            continue
                        title = _window_title(x11, dpy, win, net_wm_name, wm_name)
                        titles.append(title)
                        if title_fragment.lower() in title.lower():
                            return win
                finally:
                    if children:
                        x11.XFree(children)
                last_titles = titles
            time.sleep(0.1)
        raise AssertionError(
            f"no apareció la ventana de diálogo '{title_fragment}' en {timeout:.0f} s "
            f"(ventanas visibles: {last_titles})"
        )
    finally:
        x11.XCloseDisplay(dpy)


def _send_keys_to_window(display_name: str, window: int, keysyms: list[int]) -> None:
    x11, xtst = _load_x11()
    dpy = x11.XOpenDisplay(display_name.encode("ascii"))
    if not dpy:
        raise AssertionError(f"no se pudo abrir el display X11 {display_name}")
    try:
        x11.XRaiseWindow(dpy, window)
        x11.XSetInputFocus(dpy, window, _REVERT_TO_PARENT, _CURRENT_TIME)
        x11.XSync(dpy, 0)
        time.sleep(0.2)
        for keysym in keysyms:
            keycode = int(x11.XKeysymToKeycode(dpy, keysym))
            assert keycode != 0, f"keysym sin keycode en Xvfb: {hex(keysym)}"
            xtst.XTestFakeKeyEvent(dpy, keycode, 1, 0)
            x11.XSync(dpy, 0)
            time.sleep(0.05)
            xtst.XTestFakeKeyEvent(dpy, keycode, 0, 0)
            x11.XSync(dpy, 0)
            time.sleep(0.15)
    finally:
        x11.XCloseDisplay(dpy)


def _seed_corrupt_db(db_path: Path) -> tuple[int, str]:
    from e2e import fixtures

    fixtures.build_db(db_path)
    data = bytearray(db_path.read_bytes())
    # Páginas 3-6 (de 4096 bytes) con basura: el esquema queda dañado, la cabecera no.
    for i in range(4096 * 2, 4096 * 6):
        data[i] = (i * 31) & 0xFF
    raw = bytes(data)
    db_path.write_bytes(raw)
    return len(raw), hashlib.sha256(raw).hexdigest()


def _wait_corrupt_dialog_ready(session) -> tuple[str, int]:
    deadline = time.monotonic() + 30
    log = ""
    while time.monotonic() < deadline:
        log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
        if "base de datos está dañada" in log.lower():
            break
        if not session.app_running():
            break
        time.sleep(0.2)

    assert session.app_running(), f"la app terminó con la BD corrupta; log:\n{log[-2000:]}"
    assert "base de datos está dañada" in log.lower(), (
        f"no se avisó de la BD dañada; log:\n{log[-2000:]}"
    )
    assert str(session.db_path) in log, "el aviso debe incluir la ruta de la base de datos"
    assert "panicked at" not in log, "el arranque no puede hacer panic"
    assert session._display, "la sesión debe tener Xvfb activo"
    dialog_win = _wait_dialog_window(session._display, "base de datos dañada")
    return log, dialog_win


def _capture_root(session, path):
    """Captura el Xvfb entero con ImageMagick si está instalado.

    El PNG es un artefacto para quien revise el diálogo, no una comprobación: sin
    `import` (el runner de CI no lo trae) el escenario sigue y no falla.
    """
    if shutil.which("import") is None:
        return False
    subprocess.run(
        ["import", "-window", "root", str(path)],
        env=session.base_env(), check=False, capture_output=True,
    )
    return True


def seed(session):
    session.corrupt_size, session.corrupt_hash = _seed_corrupt_db(session.db_path)


def run(session, app):
    from e2e.client import App, Bridge
    from e2e.runner import log_errors
    from e2e.session import Session, SessionConfig

    assert app is None, "el arranque de este escenario no debe tener puente"

    # ── Caso 1: elegir «Salir» en el diálogo ────────────────────────────
    # La app debe salir con código 0 y dejar intacta la BD dañada (sin copias).
    _, dialog_win = _wait_corrupt_dialog_ready(session)
    _capture_root(session, session.config.artifacts / "corrupt-db-dialog.png")
    _send_keys_to_window(session._display, dialog_win, [_XK_ESCAPE])
    exit_code = session.wait_exit(timeout=15)
    quit_log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
    assert exit_code == 0, f"«Salir» debe terminar con código 0 (obtenido {exit_code}); log:\n{quit_log[-2000:]}"
    assert "se cierra sin tocar la base de datos dañada" in quit_log.lower(), (
        f"no se registró el cierre tras «Salir»; log:\n{quit_log[-2000:]}"
    )
    assert "panicked at" not in quit_log, "«Salir» no puede hacer panic"

    assert session.db_path.is_file(), "«Salir» no debe mover ni borrar la BD dañada"
    assert session.db_path.stat().st_size == session.corrupt_size
    assert hashlib.sha256(session.db_path.read_bytes()).hexdigest() == session.corrupt_hash
    damaged_copies = [p for p in session.data_dir.iterdir() if ".damaged-" in p.name]
    assert not damaged_copies, f"«Salir» no debe crear copias fechadas: {damaged_copies}"

    # ── Caso 2: elegir «Empezar con una base de datos nueva» en otra sesión ─
    # La copia dañada debe conservarse byte a byte y la app arranca con una BD nueva.
    fresh_artifacts = session.config.artifacts / "start-fresh"
    fresh_root = session.root / "start-fresh"
    fresh_port_file = fresh_root / "bridge.port"
    fresh_session = Session(
        SessionConfig(
            binary=session.config.binary,
            artifacts=fresh_artifacts,
            root=fresh_root,
            size=session.config.size,
            rust_log=session.config.rust_log,
            env=dict(session.config.env),
        )
    )
    try:
        fresh_session.prepare()
        corrupt_size, corrupt_hash = _seed_corrupt_db(fresh_session.db_path)
        fresh_session.config.env.update({
            "SYNCIFY_E2E_TOKEN": fresh_session._token,
            "SYNCIFY_E2E_PORT_FILE": str(fresh_port_file),
        })
        fresh_session.start_unbridged()

        _, fresh_dialog_win = _wait_corrupt_dialog_ready(fresh_session)
        # El primer botón añadido al diálogo GTK es «Empezar con una base de
        # datos nueva» y recibe el foco inicial; Espacio/Return lo activa.
        _send_keys_to_window(fresh_session._display, fresh_dialog_win, [_XK_SPACE])

        # Esperar a que la app continúe el arranque tras renombrar y abra el puente.
        deadline = time.monotonic() + fresh_session.config.boot_timeout
        while not fresh_port_file.exists() or not fresh_port_file.read_text().strip():
            if not fresh_session.app_running():
                fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
                raise AssertionError(
                    f"la app terminó tras elegir empezar de cero; log:\n{fresh_log[-2000:]}"
                )
            if time.monotonic() > deadline:
                fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
                raise AssertionError(
                    f"la app no llegó a abrir el puente tras empezar de cero; log:\n{fresh_log[-2000:]}"
                )
            time.sleep(0.2)

        fresh_session._bridge = Bridge(int(fresh_port_file.read_text()), fresh_session._token)
        fresh_session.app = App(fresh_session._bridge, fresh_artifacts)
        fresh_session._wait_ready(deadline)

        # Copia dañada preservada byte a byte.
        backups = [
            p for p in fresh_session.data_dir.iterdir()
            if p.is_file() and p.name.startswith("syncify.db.damaged-")
        ]
        assert len(backups) == 1, f"debe existir exactamente una copia fechada: {backups}"
        backup = backups[0]
        assert backup.stat().st_size == corrupt_size
        assert hashlib.sha256(backup.read_bytes()).hexdigest() == corrupt_hash, (
            "la copia fechada de la BD dañada no coincide byte a byte con el original"
        )

        # Nueva BD sana en la ruta principal con migraciones aplicadas.
        assert fresh_session.db_path.is_file(), "debe haberse creado una BD nueva"
        assert hashlib.sha256(fresh_session.db_path.read_bytes()).hexdigest() != corrupt_hash
        with closing(sqlite3.connect(f"file:{fresh_session.db_path}?mode=ro", uri=True)) as conn:
            check = conn.execute("PRAGMA quick_check").fetchall()
            assert check == [("ok",)], f"la BD nueva no pasó quick_check: {check}"
            migrations = conn.execute(
                "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1"
            ).fetchone()[0]
            assert migrations > 0, "la BD nueva debe tener migraciones aplicadas"

        fresh_console_errors = fresh_session.app.console_errors()
        assert not fresh_console_errors, (
            f"errores en la consola de la vista web tras empezar de cero: {fresh_console_errors}"
        )

        fresh_session.quit_app()
        fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
        assert "base de datos dañada conservada como" in fresh_log.lower()
        assert "panicked at" not in fresh_log
        fresh_errors = log_errors(fresh_session, [])
        assert not fresh_errors, f"errores en logs del arranque con BD nueva: {fresh_errors}"
    finally:
        fresh_session.stop()

