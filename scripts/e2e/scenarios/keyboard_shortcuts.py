"""Teclado: Ctrl+1…8 llevan a su vista, «?» abre y Escape cierra la ayuda de atajos, Ctrl+K abre la búsqueda con el foco en el campo."""

TAGS = {"smoke", "a11y"}
ROUTES = {"1": "/library", "2": "/downloads", "3": "/metadata", "4": "/lyrics",
          "5": "/accounts", "6": "/migration", "7": "/downloads", "8": "/settings"}


def run(session, app):
    app.dismiss_hints()
    app.goto("/dashboard")
    for key, route in ROUTES.items():
        app.goto("/dashboard")
        app.press(key, selector="body", ctrl=True)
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
