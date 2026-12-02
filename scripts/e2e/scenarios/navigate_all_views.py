"""Recorre cada entrada de la barra lateral: la ruta cambia, la vista pinta sin errores y se captura."""

TAGS = {"smoke", "visual"}
ERROR_TEXTS = ("something went wrong", "algo salió mal", "unexpected error", "error inesperado")


def run(session, app):
    app.dismiss_hints()
    seen = []
    for link in app.nav_links():
        href = link["href"]
        if href in seen:
            continue
        seen.append(href)
        app.goto(href)
        body = app.text().lower()
        for bad in ERROR_TEXTS:
            assert bad not in body, f"{href} muestra «{bad}»"
        app.screenshot(href.strip("/").replace("/", "-") or "root")
    assert len(seen) >= 8, f"solo se recorrieron {len(seen)} vistas: {seen}"
