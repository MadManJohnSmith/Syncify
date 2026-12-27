"""Teclado: los atajos de navegación llevan a su vista, «?» abre y Escape cierra la ayuda de atajos, Ctrl+K abre la búsqueda con el foco en el campo."""

TAGS = {"smoke", "a11y"}
ROUTES = [
    ("1", False, "/dashboard"),
    ("2", False, "/library"),
    ("3", False, "/playlists"),
    ("4", False, "/favorites"),
    ("5", False, "/reviews"),
    ("6", False, "/downloads"),
    ("7", False, "/migration"),
    ("8", False, "/accounts"),
    ("9", False, "/metadata"),
    ("0", False, "/lyrics"),
    ("l", True, "/logs"),
    (",", False, "/settings"),
]


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    for key, shift, route in ROUTES:
        app.goto("/library" if route == "/dashboard" else "/dashboard")
        app.press(key, selector="body", ctrl=True, shift=shift)
        app.wait_route(route, timeout=5)

    app.press("?", selector="body")
    app.wait_text("Keyboard Shortcuts", timeout=5)
    app.screenshot("shortcuts-help")
    app.press("Escape", selector="body")
    app.wait_for("return !__e2e.findAll({text: 'Keyboard Shortcuts', selector: 'h2'}).length",
                 what="que Escape cierre la ayuda", timeout=5)

    app.press("k", selector="body", ctrl=True)
    app.wait_for("const el = document.activeElement;"
                 " return !!el && el.tagName === 'INPUT' && __e2e.visible(el)",
                 what="Ctrl+K deja el foco en un campo de búsqueda", timeout=5)
    app.screenshot("command-search")
    app.press("Escape")
    app.wait_for("const el = document.activeElement; return !el || el.tagName !== 'INPUT' || !__e2e.visible(el)",
                 what="que Escape cierre la búsqueda", timeout=5)
