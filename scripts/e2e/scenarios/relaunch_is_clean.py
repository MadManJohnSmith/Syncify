"""Cerrar y volver a abrir: la app sale con código 0 y el segundo arranque no ve trabajo a medias."""

TAGS = {"smoke"}


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    app.click(selector="nav a[href='/settings']")
    app.wait_route("/settings")
    code = session.quit_app()
    assert code == 0, f"la app salió con código {code}"
    app = session.launch()
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral tras reabrir")
    app.settle()
    app.screenshot("second-launch")
    log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
    second = log.split("===== arranque 2")[-1]
    for marker in ("database is locked", "unclean shutdown", "recovering interrupted"):
        assert marker not in second.lower(), f"el segundo arranque registró «{marker}»"
