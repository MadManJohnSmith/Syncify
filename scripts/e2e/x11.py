"""Utilidades X11 para conducir diálogos nativos desde un escenario.

Los avisos de arranque (BD dañada o disco lleno) son diálogos GTK que se pintan
en el Xvfb de la sesión antes de que exista el puente e2e. El escenario los
localiza por el título de la ventana y les envía teclas con XTest. Se usa
ctypes sobre libX11/libXtst, las mismas bibliotecas que GTK ya necesita: sin
dependencias externas ni herramientas del escritorio del usuario.
"""

import ctypes
import time

XK_ESCAPE = 0xFF1B
XK_SPACE = 0x0020
XK_RETURN = 0xFF0D

_IS_VIEWABLE = 2
_REVERT_TO_PARENT = 2
_CURRENT_TIME = 0
_ANY_PROPERTY_TYPE = 0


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
    x11.XGetInputFocus.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int)]
    x11.XGetInputFocus.restype = ctypes.c_int
    x11.XQueryKeymap.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ubyte)]
    x11.XQueryKeymap.restype = ctypes.c_int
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


def wait_dialog_window(display_name: str, title_fragment: str, timeout: float = 15.0) -> int:
    """Espera a que haya una ventana visible cuyo título contenga el fragmento."""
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


def _wait_focus(x11, dpy, window: int, timeout: float = 0.5) -> None:
    deadline = time.monotonic() + timeout
    focus_win = ctypes.c_ulong()
    revert = ctypes.c_int()
    while time.monotonic() < deadline:
        x11.XGetInputFocus(dpy, ctypes.byref(focus_win), ctypes.byref(revert))
        if focus_win.value == window:
            return
        time.sleep(0.02)


def _wait_key_state(x11, dpy, keycode: int, pressed: bool, timeout: float = 0.2) -> None:
    deadline = time.monotonic() + timeout
    keymap = (ctypes.c_ubyte * 32)()
    byte_idx = keycode // 8
    bit_mask = 1 << (keycode % 8)
    while time.monotonic() < deadline:
        x11.XQueryKeymap(dpy, keymap)
        if bool(keymap[byte_idx] & bit_mask) == pressed:
            return
        time.sleep(0.01)


def send_keys_to_window(display_name: str, window: int, keysyms: list[int]) -> None:
    """Enfoca la ventana y pulsa cada keysym con XTest."""
    x11, xtst = _load_x11()
    dpy = x11.XOpenDisplay(display_name.encode("ascii"))
    if not dpy:
        raise AssertionError(f"no se pudo abrir el display X11 {display_name}")
    try:
        x11.XRaiseWindow(dpy, window)
        x11.XSetInputFocus(dpy, window, _REVERT_TO_PARENT, _CURRENT_TIME)
        x11.XSync(dpy, 0)
        _wait_focus(x11, dpy, window)
        for keysym in keysyms:
            keycode = int(x11.XKeysymToKeycode(dpy, keysym))
            assert keycode != 0, f"keysym sin keycode en Xvfb: {hex(keysym)}"
            xtst.XTestFakeKeyEvent(dpy, keycode, 1, 0)
            x11.XSync(dpy, 0)
            _wait_key_state(x11, dpy, keycode, pressed=True)
            xtst.XTestFakeKeyEvent(dpy, keycode, 0, 0)
            x11.XSync(dpy, 0)
            _wait_key_state(x11, dpy, keycode, pressed=False)
    finally:
        x11.XCloseDisplay(dpy)
