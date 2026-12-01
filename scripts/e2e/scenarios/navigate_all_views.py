"""Recorre cada entrada de la barra lateral: la ruta cambia, la vista pinta sin errores y se captura."""

import json

TAGS = {"smoke", "visual"}
ERROR_TEXTS = ("something went wrong", "algo salió mal", "unexpected error", "error inesperado")


def run(session, app):
    links = app.wait_for(
        "const ls = [...document.querySelectorAll('nav a[href]')].filter(__e2e.visible)"
        ".map(a => ({href: new URL(a.href).pathname, label: __e2e.norm(a.innerText)}));"
        " return ls.length > 5 && ls",
        what="barra lateral",
    )
    layout = {}
    seen = set()
    for link in links:
        href = link["href"]
        if href in seen:
            continue
        seen.add(href)
        app.click(selector=f"nav a[href='{href}']")
        app.wait_route(href)
        app.settle()
        body = app.text().lower()
        for bad in ERROR_TEXTS:
            assert bad not in body, f"{href} muestra «{bad}»"
        slug = href.strip("/").replace("/", "-") or "root"
        app.screenshot(slug)
        layout[href] = app.layout_issues()
    (app.artifacts / "layout.json").write_text(json.dumps(layout, indent=2, ensure_ascii=False), encoding="utf-8")
    assert len(seen) >= 8, f"solo se recorrieron {len(seen)} vistas: {sorted(seen)}"
