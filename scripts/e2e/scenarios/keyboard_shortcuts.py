"""Teclado: los atajos de navegación llevan a su vista, «?» abre y Escape cierra la ayuda de atajos, Ctrl+K abre la búsqueda con el foco en el campo, y Escape en el menú Tools de Playlists devuelve el foco al botón disparador."""

from contextlib import closing
import sqlite3

from e2e import fixtures

TAGS = {"smoke", "a11y"}
PLAYLIST_NAME = "E2E Focus Playlist"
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


def seed(session):
    fixtures.build_db(session.db_path)
    with closing(sqlite3.connect(session.db_path)) as conn:
        fixtures.insert(conn, "playlists", {
            "name": PLAYLIST_NAME,
            "local_uuid": "e2e-focus-playlist",
        })
        conn.commit()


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

    # PlaylistView: abrir el menú Tools y pulsar Escape devuelve el foco al botón disparador.
    app.goto("/playlists")
    app.wait_text(PLAYLIST_NAME, timeout=10)
    if not app.exists(selector="[data-testid='playlist-tools-button']"):
        app.click(text=PLAYLIST_NAME)
    app.click(selector="[data-testid='playlist-tools-button']")
    app.wait_for(
        "const menu = document.querySelector('[data-testid=\"playlist-tools-menu\"]');"
        " const trigger = document.querySelector('[data-testid=\"playlist-tools-button\"]');"
        " return !!menu && __e2e.visible(menu)"
        "   && trigger?.getAttribute('aria-expanded') === 'true'"
        "   && menu.contains(document.activeElement);",
        what="que el menú Tools de Playlists abra con el foco dentro",
        timeout=5,
    )
    app.screenshot("playlist-tools-menu-open")
    app.press("Escape")
    app.wait_for(
        "const menu = document.querySelector('[data-testid=\"playlist-tools-menu\"]');"
        " const trigger = document.querySelector('[data-testid=\"playlist-tools-button\"]');"
        " return !menu"
        "   && !!trigger"
        "   && trigger.getAttribute('aria-expanded') === 'false'"
        "   && document.activeElement === trigger;",
        what="que Escape cierre el menú Tools y devuelva el foco a playlist-tools-button",
        timeout=5,
    )
